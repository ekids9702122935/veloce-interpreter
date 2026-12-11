use anyhow::{anyhow, Result};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::mpsc;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, http::HeaderValue, Message},
};

use crate::providers::{deepgram::url_encode, StreamingAsrEvent};

const WS_BASE: &str = "wss://streaming.assemblyai.com/v3/ws";
/// Notetaker / ambient transcription model with built-in keyterm support and speaker labels.
const SPEECH_MODEL: &str = "assemblyai-stt-3-7-realtime";
/// The streaming API wants 20ms-1000ms of audio per frame; 50-100ms is recommended.
const MIN_SEND_BYTES: usize = 1_600; // 50ms @ 16kHz, 16-bit mono
const MIN_FLUSH_BYTES: usize = 640; // 20ms, flushed by timer so the tail of speech is not held back
const MAX_SEND_BYTES: usize = 32_000; // 1s

type AaiSocket = tokio_tungstenite::WebSocketStream<
    tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
>;

pub async fn test_connection(http: &reqwest::Client, api_key: &str) -> Result<String> {
    if api_key.trim().is_empty() {
        return Err(anyhow!("AssemblyAI API key is empty"));
    }
    let resp = http
        .get("https://api.assemblyai.com/v2/transcript?limit=1")
        .header("Authorization", api_key.trim())
        .send()
        .await
        .map_err(|e| anyhow!("{}", crate::protocol::i18n_msg("AssemblyAI 請求失敗（網路或連線問題）: {0}", &[e.without_url().to_string()])))?;
    let status = resp.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(anyhow!("{}", crate::protocol::i18n_msg("AssemblyAI 拒絕此 API Key（HTTP {0}）", &[status.to_string()])));
    }
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(anyhow!("AssemblyAI HTTP {status}: {}", body.chars().take(200).collect::<String>()));
    }
    Ok("AssemblyAI API key verified".into())
}

/// Up to 100 keyterms taken from the user's glossary (canonical spellings only).
fn keyterms(glossary: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in crate::providers::parse_glossary(glossary) {
        let t = entry.canonical.trim().to_string();
        if t.is_empty() || t.chars().count() > 50 || out.iter().any(|e| e.eq_ignore_ascii_case(&t)) {
            continue;
        }
        out.push(t);
        if out.len() >= 100 {
            break;
        }
    }
    out
}

const FORCE_ENDPOINT_AFTER_MS: u64 = 5000;
const FORCE_STABLE_MS: u64 = 500;
/// Longest a turn may stay open when it already ends on a sentence, even if no clean silence was found.
const FORCE_ANYWAY_AFTER_MS: u64 = 12_000;
/// The audio must have been quiet for this long before a turn is cut, so no word spoken right after the cut is lost.
const FORCE_QUIET_MS: u64 = 250;

fn chunk_rms(bytes: &[u8]) -> f32 {
    let n = bytes.len() / 2;
    if n == 0 {
        return 0.0;
    }
    let mut sum = 0f64;
    for c in bytes.chunks_exact(2) {
        let v = i16::from_le_bytes([c[0], c[1]]) as f64;
        sum += v * v;
    }
    (sum / n as f64).sqrt() as f32
}

fn normalize_for_dedupe(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn build_url(model: Option<&str>, terms: &[String], speaker_labels: bool) -> String {
    // Short silence thresholds so a turn ends at natural pauses instead of growing for tens of seconds
    // (the finished, formatted turn is the only thing committed, so long turns mean long delays).
    let mut url = format!("{WS_BASE}?sample_rate=16000&encoding=pcm_s16le&min_turn_silence=320&max_turn_silence=800");
    if let Some(m) = model {
        url.push_str(&format!("&speech_model={}", url_encode(m)));
    }
    if speaker_labels {
        url.push_str("&speaker_labels=true");
    }
    if !terms.is_empty() {
        let json = serde_json::to_string(terms).unwrap_or_else(|_| "[]".into());
        url.push_str(&format!("&keyterms_prompt={}", url_encode(&json)));
    }
    url
}

#[derive(Debug, Deserialize)]
struct AaiMessage {
    #[serde(rename = "type")]
    msg_type: Option<String>,
    end_of_turn: Option<bool>,
    turn_is_formatted: Option<bool>,
    transcript: Option<String>,
    speaker_label: Option<String>,
    error: Option<String>,
    error_code: Option<i64>,
}

#[derive(Debug, PartialEq)]
pub enum AaiParsed {
    Event(StreamingAsrEvent),
    /// (error_code, message). The server reports bad credentials as a 101 upgrade followed by an Error message
    /// (code 1008), not as an HTTP 401, so this must be handled after connecting.
    Error(i64, String),
    Termination,
    Ignore,
}

impl PartialEq for StreamingAsrEvent {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
            && self.is_delta == other.is_delta
            && self.is_final == other.is_final
            && self.speech_final == other.speech_final
            && self.speaker_label == other.speaker_label
    }
}

fn speaker_label(raw: Option<&str>) -> Option<String> {
    let c = raw?.trim().chars().next()?.to_ascii_uppercase();
    matches!(c, 'A'..='D').then(|| c.to_string())
}

/// Maps one server message to an ASR event.
///
/// Each `Turn` message supersedes the previous one for the same turn, so partials are interim (replace) events.
/// A turn is only committed when `end_of_turn` AND `turn_is_formatted` are both true; an unformatted end-of-turn
/// message is still treated as interim, because the formatted version follows and committing both would duplicate it.
pub fn parse_message(raw: &str) -> AaiParsed {
    let Ok(m) = serde_json::from_str::<AaiMessage>(raw) else {
        return AaiParsed::Ignore;
    };
    match m.msg_type.as_deref() {
        Some("Turn") => {
            let text = m.transcript.unwrap_or_default().trim().to_string();
            if text.is_empty() {
                return AaiParsed::Ignore;
            }
            let committed = m.end_of_turn.unwrap_or(false) && m.turn_is_formatted.unwrap_or(false);
            AaiParsed::Event(StreamingAsrEvent {
                text,
                is_delta: false,
                is_final: committed,
                speech_final: committed,
                // Speaker guesses on partials flip around; only trust the label on committed turns.
                speaker_label: if committed { speaker_label(m.speaker_label.as_deref()) } else { None },
            })
        }
        Some("Termination") => AaiParsed::Termination,
        Some("Error") => AaiParsed::Error(
            m.error_code.unwrap_or(0),
            m.error.unwrap_or_else(|| raw.chars().take(200).collect()),
        ),
        _ => AaiParsed::Ignore,
    }
}

fn is_auth_error(code: i64, msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    code == 1008 || m.contains("unauthorized") || m.contains("authorization") || m.contains("invalid api key")
}

/// `level` 0 = full options, 1 = no keyterms / speaker labels, 2 = server default model.
async fn connect(api_key: &str, glossary: &str, diarize: bool, level: usize) -> Result<AaiSocket> {
    let terms = keyterms(glossary);
    let attempts: Vec<(Option<&str>, Vec<String>, bool)> = vec![
        (Some(SPEECH_MODEL), terms.clone(), diarize),
        (Some(SPEECH_MODEL), Vec::new(), false),
        (None, Vec::new(), false),
    ];
    let mut last_err = String::new();
    for (idx, (model, t, spk)) in attempts.iter().enumerate().skip(level.min(2)) {
        let mut req = build_url(*model, t, *spk).into_client_request()?;
        req.headers_mut()
            .insert("Authorization", HeaderValue::from_str(api_key.trim())?);
        match connect_async(req).await {
            Ok((ws, _)) => {
                if idx > 0 {
                    tracing::warn!(
                        "AssemblyAI connected with reduced options (model={:?}, keyterms={}, speaker_labels={})",
                        model,
                        !t.is_empty(),
                        spk
                    );
                }
                return Ok(ws);
            }
            Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
                let status = resp.status();
                if status.as_u16() == 401 || status.as_u16() == 403 {
                    return Err(anyhow!("{}", crate::protocol::i18n_msg("AssemblyAI 拒絕此 API Key（HTTP {0}），請確認金鑰是否正確", &[status.to_string()])));
                }
                let body = resp
                    .body()
                    .as_ref()
                    .map(|b| String::from_utf8_lossy(b).chars().take(160).collect::<String>())
                    .unwrap_or_default();
                last_err = format!("AssemblyAI HTTP {status} {body}");
            }
            Err(e) => {
                last_err = crate::protocol::i18n_msg("AssemblyAI 連線失敗: {0}", &[e.to_string()]);
            }
        }
    }
    Err(anyhow!("{last_err}"))
}

/// Streams 16 kHz PCM to AssemblyAI streaming v3 and forwards committed turns / partials.
/// Reconnects after drops; only the first connection failure is returned so the caller can tell the user.
pub async fn spawn_assemblyai_stream(
    api_key: String,
    glossary: String,
    diarize: bool,
    mut pcm_rx: mpsc::Receiver<Vec<u8>>,
    out_tx: mpsc::UnboundedSender<StreamingAsrEvent>,
) -> Result<()> {
    let mut ever_connected = false;
    let mut backoff_ms: u64 = 500;
    let mut level: usize = 0;
    let mut short_sessions: u32 = 0;
    let mut pending: Vec<u8> = Vec::with_capacity(MAX_SEND_BYTES);
    loop {
        let ws = match connect(&api_key, &glossary, diarize, level).await {
            Ok(ws) => ws,
            Err(e) => {
                if !ever_connected {
                    return Err(e);
                }
                tracing::warn!("AssemblyAI reconnect failed, retrying: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                backoff_ms = (backoff_ms * 2).min(8_000);
                if pcm_rx.is_closed() {
                    return Ok(());
                }
                continue;
            }
        };
        ever_connected = true;
        backoff_ms = 500;
        tracing::info!("AssemblyAI streaming session connected (options level {level})");
        let session_started = tokio::time::Instant::now();
        let mut fatal: Option<anyhow::Error> = None;
        let (mut write, mut read) = ws.split();
        let mut flush_tick = tokio::time::interval(std::time::Duration::from_millis(100));
        let mut input_closed = false;
        // A continuous speaker never leaves the silence needed to end a turn, so a turn can run for tens of seconds
        // before its formatted final arrives. When the open turn is already several seconds long and its latest
        // partial ends on sentence punctuation, ask the server to end the turn now (ForceEndpoint returns the
        // properly formatted final for exactly the audio heard so far).
        let mut turn_started: Option<tokio::time::Instant> = None;
        let mut last_partial_complete = false;
        let mut last_force = tokio::time::Instant::now();
        // The partial must stay unchanged for a moment before we cut the turn (a sentence that is still being
        // spoken, like "...idea notes." that later becomes "...idea capture.", must not be cut early).
        let mut last_loud_at = tokio::time::Instant::now();
        let mut noise_floor: f32 = 2000.0;
        let mut last_partial_text = String::new();
        let mut last_partial_changed = tokio::time::Instant::now();
        // Normalized text of the last committed turn, to drop partials/finals that only repeat its tail.
        let mut last_final_norm = String::new();
        let mut last_final_at: Option<tokio::time::Instant> = None;

        loop {
            tokio::select! {
                maybe_pcm = pcm_rx.recv() => {
                    match maybe_pcm {
                        Some(bytes) => {
                            // Quiet is judged against the stream's own noise floor, so background music or hiss
                            // does not make every moment look like speech.
                            let rms = chunk_rms(&bytes);
                            if rms < noise_floor {
                                noise_floor = rms;
                            } else {
                                noise_floor += (rms - noise_floor) * 0.003;
                            }
                            if rms > noise_floor * 2.2 + 80.0 {
                                last_loud_at = tokio::time::Instant::now();
                            }
                            pending.extend_from_slice(&bytes);
                            if pending.len() >= MIN_SEND_BYTES {
                                let n = pending.len().min(MAX_SEND_BYTES) & !1;
                                let frame: Vec<u8> = pending.drain(..n).collect();
                                crate::usage::record("assemblyai", "audio_sec", crate::usage::pcm16k_seconds(frame.len()));
                                if write.send(Message::Binary(frame.into())).await.is_err() {
                                    break;
                                }
                            }
                        }
                        None => {
                            input_closed = true;
                            break;
                        }
                    }
                }
                _ = flush_tick.tick() => {
                    if let Some(t0) = turn_started {
                        if last_partial_complete
                            && t0.elapsed() >= std::time::Duration::from_millis(FORCE_ENDPOINT_AFTER_MS)
                            && last_force.elapsed() >= std::time::Duration::from_millis(1500)
                            && last_partial_changed.elapsed() >= std::time::Duration::from_millis(FORCE_STABLE_MS)
                            && (last_loud_at.elapsed() >= std::time::Duration::from_millis(FORCE_QUIET_MS)
                                || t0.elapsed() >= std::time::Duration::from_millis(FORCE_ANYWAY_AFTER_MS))
                        {
                            last_force = tokio::time::Instant::now();
                            tracing::info!("AssemblyAI: ForceEndpoint sent");
                            turn_started = None;
                            last_partial_complete = false;
                            if write.send(Message::Text("{\"type\":\"ForceEndpoint\"}".into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    if pending.len() >= MIN_FLUSH_BYTES {
                        let n = pending.len().min(MAX_SEND_BYTES) & !1;
                        let frame: Vec<u8> = pending.drain(..n).collect();
                        crate::usage::record("assemblyai", "audio_sec", crate::usage::pcm16k_seconds(frame.len()));
                        if write.send(Message::Binary(frame.into())).await.is_err() {
                            break;
                        }
                    }
                }
                msg = read.next() => {
                    match msg {
                        Some(Ok(Message::Text(txt))) => {
                            if txt.contains("\"Begin\"") {
                                tracing::info!("AssemblyAI session begin: {}", txt.chars().take(600).collect::<String>());
                            }
                            match parse_message(&txt) {
                            AaiParsed::Event(ev) => {
                                let norm = normalize_for_dedupe(&ev.text);
                                let recent = last_final_at
                                    .map(|t| t.elapsed() < std::time::Duration::from_secs(20))
                                    .unwrap_or(false);
                                // Words that were just committed show up again as a trailing partial or a repeated
                                // final: drop them instead of producing a duplicate line.
                                if recent && norm.chars().count() >= 20 && last_final_norm.contains(&norm) {
                                    tracing::info!("AssemblyAI: dropped repeat of last committed turn ({} chars, final={})", norm.chars().count(), ev.is_final);
                                    continue;
                                }
                                if ev.is_final {
                                    tracing::info!("AssemblyAI final: {}", ev.text.chars().take(80).collect::<String>());
                                    tracing::debug!("AssemblyAI final (full): {}", ev.text);
                                    turn_started = None;
                                    last_partial_complete = false;
                                    last_final_norm = norm;
                                    last_final_at = Some(tokio::time::Instant::now());
                                    last_partial_text.clear();
                                } else {
                                    if turn_started.is_none() {
                                        turn_started = Some(tokio::time::Instant::now());
                                    }
                                    if ev.text != last_partial_text {
                                        last_partial_text = ev.text.clone();
                                        last_partial_changed = tokio::time::Instant::now();
                                    }
                                    last_partial_complete = ev
                                        .text
                                        .trim_end()
                                        .ends_with(|c| matches!(c, '.' | '?' | '!' | '。' | '？' | '！'));
                                }
                                let _ = out_tx.send(ev);
                            }
                            AaiParsed::Error(code, e) => {
                                tracing::warn!("AssemblyAI error {code}: {e}");
                                if is_auth_error(code, &e) {
                                    fatal = Some(anyhow!("{}", crate::protocol::i18n_msg("AssemblyAI 拒絕此 API Key，請確認金鑰是否正確（{0}）", &[e.clone()])));
                                } else if level < 2 {
                                    // Most likely an option the account/model does not accept: retry with simpler ones.
                                    level += 1;
                                }
                                break;
                            }
                            AaiParsed::Termination => break,
                            AaiParsed::Ignore => {}
                            }
                        },
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                        _ => {}
                    }
                }
            }
        }

        if let Some(e) = fatal {
            return Err(e);
        }
        if session_started.elapsed() < std::time::Duration::from_secs(3) {
            short_sessions += 1;
            if short_sessions >= 6 {
                return Err(anyhow!("{}", crate::protocol::i18n_msg("AssemblyAI 連線一直被中斷，請檢查網路或帳號額度", &[])));
            }
            tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
            backoff_ms = (backoff_ms * 2).min(8_000);
        } else {
            short_sessions = 0;
        }
        if input_closed {
            // Ask for the final turn and keep reading until Termination so the last sentence is not discarded.
            let _ = write.send(Message::Text("{\"type\":\"Terminate\"}".into())).await;
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
            while let Ok(Some(Ok(Message::Text(txt)))) =
                tokio::time::timeout_at(deadline, read.next()).await
            {
                match parse_message(&txt) {
                    AaiParsed::Event(ev) => {
                        let _ = out_tx.send(ev);
                    }
                    AaiParsed::Termination => break,
                    _ => {}
                }
            }
            return Ok(());
        }
        tracing::warn!("AssemblyAI stream dropped, reconnecting");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_partial_is_interim_and_final_commits_once() {
        let partial = r#"{"type":"Turn","turn_order":0,"turn_is_formatted":true,"end_of_turn":false,"transcript":"My name is","speaker_label":"B"}"#;
        match parse_message(partial) {
            AaiParsed::Event(ev) => {
                assert_eq!(ev.text, "My name is");
                assert!(!ev.is_final && !ev.speech_final);
                assert!(ev.speaker_label.is_none());
            }
            other => panic!("unexpected {other:?}"),
        }
        // Unformatted end-of-turn must NOT commit (the formatted copy follows).
        let unformatted = r#"{"type":"Turn","turn_is_formatted":false,"end_of_turn":true,"transcript":"my name is sonny"}"#;
        match parse_message(unformatted) {
            AaiParsed::Event(ev) => assert!(!ev.is_final),
            other => panic!("unexpected {other:?}"),
        }
        let fin = r#"{"type":"Turn","turn_is_formatted":true,"end_of_turn":true,"transcript":"My name is Sonny.","speaker_label":"B"}"#;
        match parse_message(fin) {
            AaiParsed::Event(ev) => {
                assert!(ev.is_final && ev.speech_final);
                assert_eq!(ev.text, "My name is Sonny.");
                assert_eq!(ev.speaker_label.as_deref(), Some("B"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn test_other_messages() {
        assert_eq!(parse_message(r#"{"type":"Begin","id":"x"}"#), AaiParsed::Ignore);
        assert_eq!(parse_message(r#"{"type":"Termination"}"#), AaiParsed::Termination);
        assert_eq!(
            parse_message(r#"{"type":"Error","error":"bad"}"#),
            AaiParsed::Error(0, "bad".into())
        );
        assert_eq!(
            parse_message(r#"{"type":"Turn","end_of_turn":true,"turn_is_formatted":true,"transcript":"  "}"#),
            AaiParsed::Ignore
        );
    }

    #[test]
    fn test_auth_error_detection() {
        let raw = r#"{"type":"Error","error_code":1008,"error":"Unauthorized Connection: Missing Authorization header"}"#;
        match parse_message(raw) {
            AaiParsed::Error(code, msg) => assert!(is_auth_error(code, &msg)),
            other => panic!("unexpected {other:?}"),
        }
        assert!(!is_auth_error(3005, "Audio too short"));
    }

    #[test]
    fn test_url_has_encoded_keyterms() {
        let terms = keyterms("Ruruki=Robert Lee\nVeloce, Q3 路線圖");
        assert_eq!(terms, vec!["Ruruki", "Veloce", "Q3 路線圖"]);
        let url = build_url(Some(SPEECH_MODEL), &terms, true);
        assert!(url.contains("speech_model=assemblyai-stt-3-7-realtime"));
        assert!(url.contains("speaker_labels=true"));
        assert!(url.contains("keyterms_prompt=%5B%22Ruruki%22"));
        assert!(!build_url(None, &[], false).contains("keyterms_prompt"));
    }
}
