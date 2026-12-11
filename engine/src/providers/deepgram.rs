use anyhow::{anyhow, Result};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::mpsc;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, http::HeaderValue, Message},
};

use crate::providers::StreamingAsrEvent;

#[derive(Debug, Clone)]
pub struct DeepgramTranscript {
    pub text: String,
    pub is_final: bool,
    pub speech_final: bool,
    pub speaker_label: Option<String>,
}

impl From<DeepgramTranscript> for StreamingAsrEvent {
    fn from(d: DeepgramTranscript) -> Self {
        Self {
            text: d.text,
            is_delta: false,
            is_final: d.is_final,
            speech_final: d.speech_final,
            speaker_label: d.speaker_label,
        }
    }
}

#[derive(Debug, Deserialize)]
struct DgResponse {
    #[serde(rename = "type")]
    msg_type: Option<String>,
    is_final: Option<bool>,
    speech_final: Option<bool>,
    channel: Option<DgChannel>,
}

#[derive(Debug, Deserialize)]
struct DgChannel {
    alternatives: Option<Vec<DgAlternative>>,
}

#[derive(Debug, Deserialize)]
struct DgAlternative {
    transcript: Option<String>,
    words: Option<Vec<DgWord>>,
}

#[derive(Debug, Deserialize)]
struct DgWord {
    word: Option<String>,
    punctuated_word: Option<String>,
    speaker: Option<usize>,
}

fn speaker_idx_to_label(idx: usize) -> String {
    match idx % 4 {
        0 => "A".to_string(),
        1 => "B".to_string(),
        2 => "C".to_string(),
        _ => "D".to_string(),
    }
}

pub async fn test_connection(http: &reqwest::Client, api_key: &str) -> Result<String> {
    if api_key.trim().is_empty() {
        return Err(anyhow!("Deepgram API key is empty"));
    }
    let resp = http
        .get("https://api.deepgram.com/v1/projects")
        .header("Authorization", format!("Token {}", api_key.trim()))
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(anyhow!("Deepgram HTTP {status}: {body}"));
    }
    Ok("Deepgram Nova-3 API key verified".into())
}

pub fn parse_deepgram_messages(raw: &str) -> Vec<DeepgramTranscript> {
    let Ok(parsed) = serde_json::from_str::<DgResponse>(raw) else {
        return Vec::new();
    };
    match parsed.msg_type.as_deref() {
        Some("UtteranceEnd") => {
            return vec![DeepgramTranscript {
                text: String::new(),
                is_final: true,
                speech_final: true,
                speaker_label: None,
            }];
        }
        Some("Results") => {}
        _ => return Vec::new(),
    }

    let Some(alt) = parsed
        .channel
        .and_then(|c| c.alternatives)
        .and_then(|mut a| a.drain(..).next())
    else {
        return Vec::new();
    };
    let transcript = alt.transcript.unwrap_or_default().trim().to_string();
    if transcript.is_empty() {
        return Vec::new();
    }

    let is_final = parsed.is_final.unwrap_or(false);
    let speech_final = parsed.speech_final.unwrap_or(false);
    let words = alt.words.unwrap_or_default();

    // If word tokens carry actual word text AND multiple speakers appear in one chunk,
    // split cleanly at word-level speaker boundaries so A & B never merge into one bubble!
    let has_word_texts = words
        .iter()
        .any(|w| w.punctuated_word.is_some() || w.word.is_some());

    // Only FINAL results are split by speaker. Interim results are re-sent many times with changing speaker
    // guesses; splitting them committed the same words repeatedly (duplicated / overlapping lines).
    if has_word_texts && is_final {
        let mut segments: Vec<(Option<usize>, Vec<String>)> = Vec::new();
        for w in &words {
            let token = w
                .punctuated_word
                .as_deref()
                .or(w.word.as_deref())
                .unwrap_or("")
                .trim();
            if token.is_empty() {
                continue;
            }
            let spk = w.speaker.or_else(|| segments.last().and_then(|s| s.0));
            if let Some(last) = segments.last_mut() {
                if last.0 == spk || spk.is_none() {
                    if last.0.is_none() && spk.is_some() {
                        last.0 = spk;
                    }
                    last.1.push(token.to_string());
                    continue;
                }
            }
            segments.push((spk, vec![token.to_string()]));
        }

        if segments.len() > 1 {
            let total = segments.len();
            return segments
                .into_iter()
                .enumerate()
                .filter_map(|(idx, (spk, toks))| {
                    let joined = join_deepgram_tokens(&toks);
                    if joined.is_empty() {
                        return None;
                    }
                    let is_last = idx + 1 == total;
                    Some(DeepgramTranscript {
                        text: joined,
                        // Earlier speaker turns inside a finalized/multi-speaker frame are complete turns
                        is_final: if is_last { is_final } else { true },
                        speech_final: if is_last { speech_final } else { true },
                        speaker_label: spk.map(speaker_idx_to_label),
                    })
                })
                .collect();
        }
    }

    let speaker_label = words
        .into_iter()
        .find_map(|item| item.speaker)
        .map(speaker_idx_to_label);

    vec![DeepgramTranscript {
        text: transcript,
        is_final,
        speech_final,
        speaker_label,
    }]
}

fn join_deepgram_tokens(tokens: &[String]) -> String {
    let mut out = String::new();
    for tok in tokens {
        if out.is_empty() {
            out.push_str(tok);
            continue;
        }
        let prev_cjk = out
            .chars()
            .last()
            .map(|c| (c as u32) >= 0x3000)
            .unwrap_or(false);
        let next_cjk = tok
            .chars()
            .next()
            .map(|c| (c as u32) >= 0x3000)
            .unwrap_or(false);
        if !(prev_cjk && next_cjk) {
            out.push(' ');
        }
        out.push_str(tok);
    }
    out
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn parse_deepgram_message(raw: &str) -> Option<DeepgramTranscript> {
    parse_deepgram_messages(raw).into_iter().next()
}

/// Percent-encodes a query-string value (RFC 3986 unreserved characters pass through).
pub fn url_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 3);
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Maps Veloce language codes to Deepgram's `language` parameter ("multi" = automatic multilingual).
fn deepgram_language(language: &str) -> String {
    let l = language.trim();
    if l.is_empty() || l.eq_ignore_ascii_case("auto") {
        return "multi".into();
    }
    l.to_string()
}

/// Turns the user's glossary (newline / comma separated) into Nova-3 `keyterm` query parameters.
fn keyterm_params(glossary: &str) -> String {
    let mut seen: Vec<String> = Vec::new();
    for entry in crate::providers::parse_glossary(glossary) {
        let t = entry.canonical.trim();
        if t.is_empty() || t.chars().count() > 60 || seen.iter().any(|e| e.eq_ignore_ascii_case(t)) {
            continue;
        }
        seen.push(t.to_string());
        if seen.len() >= 50 {
            break;
        }
    }
    seen.iter()
        .map(|t| format!("&keyterm={}", url_encode(t)))
        .collect()
}

fn build_listen_url(language: &str, glossary: &str, diarize: bool) -> String {
    format!(
        "wss://api.deepgram.com/v1/listen?model=nova-3&encoding=linear16&sample_rate=16000&channels=1&interim_results=true&endpointing=280&utterance_end_ms=1000&vad_events=true&smart_format=true&punctuate=true&diarize={diarize}&language={}{}",
        url_encode(language),
        keyterm_params(glossary)
    )
}

type DgSocket = tokio_tungstenite::WebSocketStream<
    tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
>;

/// Connects with progressively simpler parameters so an unsupported language / keyterm combination
/// degrades gracefully instead of failing the whole session. Errors never contain the URL or key.
async fn connect_deepgram(api_key: &str, language: &str, glossary: &str, diarize: bool) -> Result<DgSocket> {
    let lang = deepgram_language(language);
    let attempts: Vec<(String, String)> = vec![
        (lang.clone(), glossary.to_string()),
        (lang.clone(), String::new()),
        ("multi".to_string(), String::new()),
    ];
    let mut last_err = String::new();
    for (idx, (l, g)) in attempts.iter().enumerate() {
        if idx > 0 && attempts[idx - 1] == (l.clone(), g.clone()) {
            continue;
        }
        let mut req = build_listen_url(l, g, diarize).into_client_request()?;
        req.headers_mut().insert(
            "Authorization",
            HeaderValue::from_str(&format!("Token {}", api_key.trim()))?,
        );
        match connect_async(req).await {
            Ok((ws, _)) => {
                if idx > 0 {
                    tracing::warn!("Deepgram connected with reduced options (language={l}, keyterms={})", !g.is_empty());
                }
                return Ok(ws);
            }
            Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
                let status = resp.status();
                if status.as_u16() == 401 || status.as_u16() == 403 {
                    return Err(anyhow!("{}", crate::protocol::i18n_msg("Deepgram 拒絕此 API Key（HTTP {0}），請確認金鑰是否正確", &[status.to_string()])));
                }
                last_err = format!("Deepgram HTTP {status}");
            }
            Err(e) => {
                last_err = crate::protocol::i18n_msg("Deepgram 連線失敗: {0}", &[e.to_string()]);
            }
        }
    }
    Err(anyhow!("{last_err}"))
}

/// Streams 16 kHz PCM to Deepgram Nova-3 and forwards transcripts. Reconnects automatically after drops;
/// only the very first connection failure is returned as an error (so the caller can tell the user).
pub async fn spawn_deepgram_stream(
    api_key: String,
    language: String,
    glossary: String,
    diarize: bool,
    mut pcm_rx: mpsc::Receiver<Vec<u8>>,
    out_tx: mpsc::UnboundedSender<DeepgramTranscript>,
) -> Result<()> {
    let mut ever_connected = false;
    let mut backoff_ms: u64 = 500;
    loop {
        let ws_stream = match connect_deepgram(&api_key, &language, &glossary, diarize).await {
            Ok(ws) => ws,
            Err(e) => {
                if !ever_connected {
                    return Err(e);
                }
                tracing::warn!("Deepgram reconnect failed, retrying: {e}");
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
        tracing::info!("Deepgram Nova-3 stream connected");
        let (mut write, mut read) = ws_stream.split();
        let mut keepalive = tokio::time::interval(std::time::Duration::from_secs(5));
        let mut input_closed = false;

        loop {
            tokio::select! {
                maybe_pcm = pcm_rx.recv() => {
                    match maybe_pcm {
                        Some(bytes) => {
                            crate::usage::record("deepgram", "audio_sec", crate::usage::pcm16k_seconds(bytes.len()));
                            if write.send(Message::Binary(bytes.into())).await.is_err() {
                                break;
                            }
                        }
                        None => {
                            let _ = write.send(Message::Text("{\"type\":\"CloseStream\"}".into())).await;
                            input_closed = true;
                            break;
                        }
                    }
                }
                _ = keepalive.tick() => {
                    if write.send(Message::Text("{\"type\":\"KeepAlive\"}".into())).await.is_err() {
                        break;
                    }
                }
                msg = read.next() => {
                    match msg {
                        Some(Ok(Message::Text(txt))) => {
                            for tr in parse_deepgram_messages(&txt) {
                                let _ = out_tx.send(tr);
                            }
                        }
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                        _ => {}
                    }
                }
            }
        }

        if input_closed {
            return Ok(());
        }
        tracing::warn!("Deepgram stream dropped, reconnecting");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_listen_url_keyterms_and_language() {
        let url = build_listen_url("zh-TW", "Ruruki=Robert Lee\nVeloce, Q3 路線圖", true);
        assert!(url.contains("language=zh-TW"));
        assert!(url.contains("&keyterm=Ruruki"));
        assert!(url.contains("&keyterm=Veloce"));
        assert!(url.contains("&keyterm=Q3%20%E8%B7%AF%E7%B7%9A%E5%9C%96"));
        assert_eq!(deepgram_language("auto"), "multi");
        assert_eq!(deepgram_language(""), "multi");
        assert_eq!(deepgram_language("en"), "en");
        assert!(!build_listen_url("en", "", false).contains("keyterm"));
    }

    #[test]
    fn test_parse_deepgram_results() {
        let payload = r#"{
          "type": "Results",
          "is_final": true,
          "speech_final": true,
          "channel": { "alternatives": [{ "transcript": "Let's align on the Q3 roadmap.", "words": [{ "speaker": 1 }] }] }
        }"#;
        let parsed = parse_deepgram_message(payload).unwrap();
        assert!(parsed.is_final);
        assert!(parsed.speech_final);
        assert_eq!(parsed.text, "Let's align on the Q3 roadmap.");
        assert_eq!(parsed.speaker_label.as_deref(), Some("B"));
    }

    #[test]
    fn test_parse_deepgram_multi_speaker_word_split() {
        let payload = r#"{
          "type": "Results",
          "is_final": true,
          "speech_final": true,
          "channel": {
            "alternatives": [{
              "transcript": "Sounds good to me. What about the Q4 budget?",
              "words": [
                { "word": "sounds", "punctuated_word": "Sounds", "speaker": 0 },
                { "word": "good", "punctuated_word": "good", "speaker": 0 },
                { "word": "to", "punctuated_word": "to", "speaker": 0 },
                { "word": "me", "punctuated_word": "me.", "speaker": 0 },
                { "word": "what", "punctuated_word": "What", "speaker": 1 },
                { "word": "about", "punctuated_word": "about", "speaker": 1 },
                { "word": "the", "punctuated_word": "the", "speaker": 1 },
                { "word": "q4", "punctuated_word": "Q4", "speaker": 1 },
                { "word": "budget", "punctuated_word": "budget?", "speaker": 1 }
              ]
            }]
          }
        }"#;
        let turns = parse_deepgram_messages(payload);
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].speaker_label.as_deref(), Some("A"));
        assert_eq!(turns[0].text, "Sounds good to me.");
        assert!(turns[0].is_final);
        assert_eq!(turns[1].speaker_label.as_deref(), Some("B"));
        assert_eq!(turns[1].text, "What about the Q4 budget?");
        assert!(turns[1].speech_final);
    }
}
