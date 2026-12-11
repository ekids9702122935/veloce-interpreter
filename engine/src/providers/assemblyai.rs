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
        .map_err(|e| anyhow!("AssemblyAI 請求失敗（網路或連線問題）: {}", e.without_url()))?;
    let status = resp.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(anyhow!("AssemblyAI 拒絕此 API Key（HTTP {status}）"));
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

fn build_url(model: Option<&str>, terms: &[String], speaker_labels: bool) -> String {
    let mut url = format!("{WS_BASE}?sample_rate=16000&encoding=pcm_s16le");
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
}

#[derive(Debug, PartialEq)]
pub enum AaiParsed {
    Event(StreamingAsrEvent),
    Error(String),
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
        Some("Error") => AaiParsed::Error(m.error.unwrap_or_else(|| raw.chars().take(200).collect())),
        _ => AaiParsed::Ignore,
    }
}

async fn connect(api_key: &str, glossary: &str, diarize: bool) -> Result<AaiSocket> {
    let terms = keyterms(glossary);
    let attempts: Vec<(Option<&str>, Vec<String>, bool)> = vec![
        (Some(SPEECH_MODEL), terms.clone(), diarize),
        (Some(SPEECH_MODEL), Vec::new(), false),
        (None, Vec::new(), false),
    ];
    let mut last_err = String::new();
    for (idx, (model, t, spk)) in attempts.iter().enumerate() {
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
                    return Err(anyhow!("AssemblyAI 拒絕此 API Key（HTTP {status}），請確認金鑰是否正確"));
                }
                let body = resp
                    .body()
                    .as_ref()
                    .map(|b| String::from_utf8_lossy(b).chars().take(160).collect::<String>())
                    .unwrap_or_default();
                last_err = format!("AssemblyAI HTTP {status} {body}");
            }
            Err(e) => {
                last_err = format!("AssemblyAI 連線失敗: {e}");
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
    let mut pending: Vec<u8> = Vec::with_capacity(MAX_SEND_BYTES);
    loop {
        let ws = match connect(&api_key, &glossary, diarize).await {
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
        tracing::info!("AssemblyAI streaming session connected");
        let (mut write, mut read) = ws.split();
        let mut flush_tick = tokio::time::interval(std::time::Duration::from_millis(100));
        let mut input_closed = false;

        loop {
            tokio::select! {
                maybe_pcm = pcm_rx.recv() => {
                    match maybe_pcm {
                        Some(bytes) => {
                            pending.extend_from_slice(&bytes);
                            if pending.len() >= MIN_SEND_BYTES {
                                let n = pending.len().min(MAX_SEND_BYTES) & !1;
                                let frame: Vec<u8> = pending.drain(..n).collect();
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
                    if pending.len() >= MIN_FLUSH_BYTES {
                        let n = pending.len().min(MAX_SEND_BYTES) & !1;
                        let frame: Vec<u8> = pending.drain(..n).collect();
                        if write.send(Message::Binary(frame.into())).await.is_err() {
                            break;
                        }
                    }
                }
                msg = read.next() => {
                    match msg {
                        Some(Ok(Message::Text(txt))) => match parse_message(&txt) {
                            AaiParsed::Event(ev) => { let _ = out_tx.send(ev); }
                            AaiParsed::Error(e) => {
                                tracing::warn!("AssemblyAI error: {e}");
                            }
                            AaiParsed::Termination => break,
                            AaiParsed::Ignore => {}
                        },
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                        _ => {}
                    }
                }
            }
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
            AaiParsed::Error("bad".into())
        );
        assert_eq!(
            parse_message(r#"{"type":"Turn","end_of_turn":true,"turn_is_formatted":true,"transcript":"  "}"#),
            AaiParsed::Ignore
        );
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
