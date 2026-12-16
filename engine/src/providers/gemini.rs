use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::json;

use crate::providers::{extract_json_object, looks_incomplete, AsrTranslateResult, SpeakerTurn, TtsAudio};

const GEMINI_BASE: &str = "https://generativelanguage.googleapis.com/v1beta/models";

#[derive(Debug, Deserialize)]
struct GeminiAsrJson {
    #[serde(default)]
    original: String,
    #[serde(default)]
    translated: String,
    #[serde(default = "default_true")]
    is_speech: bool,
    #[serde(default = "default_true")]
    is_complete: bool,
}

fn default_true() -> bool {
    true
}

fn supports_thinking_budget(model: &str) -> bool {
    model.contains("2.5")
}

pub fn build_asr_request_body(model: &str, prompt: &str, audio_b64: &str) -> serde_json::Value {
    let mut gen_cfg = json!({
        "temperature": 0.0,
        "maxOutputTokens": 1024,
        "responseMimeType": "application/json"
    });
    if supports_thinking_budget(model) {
        gen_cfg["thinkingConfig"] = json!({ "thinkingBudget": 0 });
    }
    json!({
        "contents": [{
            "role": "user",
            "parts": [
                { "text": prompt },
                { "inlineData": { "mimeType": "audio/wav", "data": audio_b64 } }
            ]
        }],
        "generationConfig": gen_cfg
    })
}

pub fn build_streaming_asr_request_body(
    model: &str,
    prompt: &str,
    audio_b64: &str,
    max_tokens: u32,
) -> serde_json::Value {
    let mut gen_cfg = json!({
        "temperature": 0.0,
        "maxOutputTokens": max_tokens
    });
    if supports_thinking_budget(model) {
        gen_cfg["thinkingConfig"] = json!({ "thinkingBudget": 0 });
    }
    json!({
        "contents": [{
            "role": "user",
            "parts": [
                { "text": prompt },
                { "inlineData": { "mimeType": "audio/wav", "data": audio_b64 } }
            ]
        }],
        "generationConfig": gen_cfg
    })
}

/// Network errors from reqwest embed the request URL; strip it so nothing sensitive reaches logs or the UI.
fn redact_req_err(e: reqwest::Error) -> anyhow::Error {
    anyhow!("{}", crate::protocol::i18n_msg("Gemini 請求失敗（網路或連線問題）: {0}", &[e.without_url().to_string()]))
}

pub async fn test_connection(
    http: &reqwest::Client,
    api_key: &str,
    model: &str,
) -> Result<String> {
    if api_key.trim().is_empty() {
        return Err(anyhow!("Gemini API key is empty"));
    }
    let m = if model.trim().is_empty() {
        "gemini-2.5-flash-lite"
    } else {
        model.trim()
    };
    let started = std::time::Instant::now();
    let url = format!("{GEMINI_BASE}/{m}");
    let resp = http.get(&url).header("x-goog-api-key", api_key.trim()).send().await.map_err(redact_req_err)?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(anyhow!("Gemini HTTP {status}: {body}"));
    }
    let ms = started.elapsed().as_millis();
    Ok(crate::protocol::i18n_msg("Gemini ({0}) 連線成功 ({1}ms)", &[m.to_string(), ms.to_string()]))
}

pub async fn transcribe_and_translate(
    http: &reqwest::Client,
    api_key: &str,
    model: &str,
    wav_bytes: &[u8],
    source_lang: &str,
    target_lang: &str,
    speaker_label: &str,
    previous_fragment: Option<&str>,
) -> Result<AsrTranslateResult> {
    let m = if model.trim().is_empty() {
        "gemini-2.5-flash-lite"
    } else {
        model.trim()
    };
    let url = format!("{GEMINI_BASE}/{m}:generateContent");
    let audio_b64 = B64.encode(wav_bytes);

    let continuation_hint = match previous_fragment {
        Some(prev) if !prev.trim().is_empty() => {
            format!(" Previous unfinished fragment: \"{prev}\". Merge if continuing.")
        }
        _ => String::new(),
    };

    let prompt = format!(
        "Live {speaker_label} audio ({source_lang}->{target_lang}).{continuation_hint} \
If no speech, return {{\"is_speech\":false,\"is_complete\":true,\"original\":\"\",\"translated\":\"\"}}. \
Else return JSON {{is_speech:true, is_complete:(false if trailing mid-sentence else true), original, translated (natural {target_lang})}}."
    );

    let body = build_asr_request_body(m, &prompt, &audio_b64);

    let resp = http.post(&url).header("x-goog-api-key", api_key.trim()).json(&body).send().await.map_err(redact_req_err)?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        return Err(anyhow!("Gemini ASR/Translate HTTP {status}: {text}"));
    }

    parse_gemini_asr_response(&text)
}

/// Resilient Translation-First line parser for SSE streaming ASR+Translation.
/// Line format: `[S:A|Y] translated ||| original` (also handles partial mid-stream lines).
pub fn parse_streaming_asr_lines(raw_text: &str, default_label: &str) -> Vec<SpeakerTurn> {
    let mut turns = Vec::new();
    for raw_line in raw_text.lines() {
        let line = raw_line.trim();
        if line.is_empty()
            || line.starts_with("```")
            || line.eq_ignore_ascii_case("NONE")
            || line.eq_ignore_ascii_case("NO_SPEECH")
        {
            continue;
        }

        let mut speaker_label = default_label.to_string();
        let mut is_complete_tag: Option<bool> = None;
        let mut rest = line;

        if let Some(after_prefix) = line.strip_prefix("[S:") {
            if let Some(end_bracket) = after_prefix.find(']') {
                let tag_body = &after_prefix[..end_bracket];
                let mut parts = tag_body.split('|');
                if let Some(lbl) = parts.next() {
                    let clean_lbl = lbl.trim().to_uppercase();
                    if !clean_lbl.is_empty() {
                        speaker_label = clean_lbl;
                    }
                }
                if let Some(comp) = parts.next() {
                    let c = comp.trim().to_uppercase();
                    if c == "N" || c == "FALSE" {
                        is_complete_tag = Some(false);
                    } else if c == "Y" || c == "TRUE" {
                        is_complete_tag = Some(true);
                    }
                }
                rest = after_prefix[end_bracket + 1..].trim();
            } else {
                // Still streaming the `[S:...]` header itself; wait for `]`
                continue;
            }
        } else if line.starts_with('[') && !line.contains(']') {
            continue;
        }

        if rest.is_empty() || rest.eq_ignore_ascii_case("NONE") {
            continue;
        }

        // Translation FIRST (`translated ||| original`) so target translation renders immediately!
        let (trans, orig) = if let Some((l, r)) = rest.split_once("|||") {
            (l.trim().to_string(), r.trim().to_string())
        } else {
            // Mid-stream before `|||`: show streaming translation immediately while original streams next
            let cleaned = rest.trim_end_matches('|').trim().to_string();
            (cleaned, String::new())
        };

        if trans.is_empty() && orig.is_empty() {
            continue;
        }

        let complete = is_complete_tag.unwrap_or(true)
            && (orig.is_empty() || !looks_incomplete(&orig));
        turns.push(SpeakerTurn {
            speaker_label,
            original: orig,
            translated: trans,
            is_complete: complete,
        });
    }
    turns
}

#[allow(clippy::too_many_arguments)]
pub async fn stream_transcribe_and_translate<F>(
    http: &reqwest::Client,
    api_key: &str,
    model: &str,
    wav_bytes: &[u8],
    source_lang: &str,
    target_lang: &str,
    speaker_role: &str,
    default_tag: &str,
    roster_hint: &str,
    pitch_hz: Option<f32>,
    previous_fragment: Option<&str>,
    recent_context: &str,
    is_interim_mode: bool,
    multi_speaker_enabled: bool,
    mut on_update: F,
) -> Result<Vec<SpeakerTurn>>
where
    F: FnMut(Vec<SpeakerTurn>) + Send,
{
    let m = if model.trim().is_empty() {
        "gemini-2.5-flash-lite"
    } else {
        model.trim()
    };
    let url = format!("{GEMINI_BASE}/{m}:streamGenerateContent?alt=sse");
    let audio_b64 = B64.encode(wav_bytes);

    let prompt = if is_interim_mode || !multi_speaker_enabled {
        let cont = match previous_fragment {
            Some(prev) if !prev.trim().is_empty() => format!(" Continues \"{prev}\"."),
            _ => String::new(),
        };
        let completeness_char = if is_interim_mode { "N" } else { "Y_OR_N" };
        format!(
            "Live {speaker_role} audio ({source_lang}->{target_lang}), speaker tag {default_tag}.{cont} \
If no speech output NONE. Else output ONLY ONE line:\n\
[S:{default_tag}|{completeness_char}] fluent {target_lang} translation ||| exact transcript"
        )
    } else {
        let pitch_note = match pitch_hz {
            Some(hz) => format!(" Pitch ~{hz:.0}Hz (current speaker: {default_tag})."),
            None => format!(" Current speaker: {default_tag}."),
        };
        let roster_note = if roster_hint.is_empty() {
            String::new()
        } else {
            format!(" Known voices: {roster_hint}.")
        };
        let ctx_note = if recent_context.trim().is_empty() {
            String::new()
        } else {
            format!(" Prior context (terminology/coherence only, do NOT repeat): {recent_context}")
        };
        let cont_note = match previous_fragment {
            Some(prev) if !prev.trim().is_empty() => {
                format!(
                    " Previous unfinished fragment by {default_tag}: \"{prev}\". \
Merge seamlessly, deduplicate any overlapping boundary words, and rewrite into ONE natural, coherent {target_lang} sentence."
                )
            }
            _ => String::new(),
        };

        format!(
            "Live {speaker_role} audio ({source_lang}->{target_lang}).{pitch_note}{roster_note}{ctx_note}{cont_note}\n\
If no speech, output ONLY: NONE\n\
Otherwise output ONE line per speaker turn in exact format:\n\
[S:TAG|Y_OR_N] fluent, natural {target_lang} translation ||| exact transcript\n\
Rules: Output natural {target_lang} FIRST before |||. DEFAULT to keeping current speaker [{default_tag}]. \
Intonation, excitement, questioning tone, volume, or brief pauses by the SAME person MUST stay [{default_tag}]. \
ONLY switch to another tag (A/B/C/D) when a clearly DIFFERENT human voice identity (different gender, timbre, accent, or two people conversing) speaks. \
Y_OR_N is N if trailing mid-sentence else Y. No markdown."
        )
    };

    let max_tokens = if is_interim_mode { 180 } else { 1024 };
    let body = build_streaming_asr_request_body(m, &prompt, &audio_b64, max_tokens);
    let resp = http.post(&url).header("x-goog-api-key", api_key.trim()).json(&body).send().await.map_err(redact_req_err)?;
    let status = resp.status();
    if !status.is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        return Err(anyhow!("Gemini stream ASR HTTP {status}: {err_body}"));
    }

    let mut stream = resp.bytes_stream();
    let mut sse_buf = String::new();
    let mut acc_text = String::new();
    let mut last_emitted = String::new();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(redact_req_err)?;
        sse_buf.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(pos) = sse_buf.find('\n') {
            let line = sse_buf[..pos].trim().to_string();
            sse_buf.drain(..=pos);
            if let Some(data) = line.strip_prefix("data:") {
                let data = data.trim();
                if data.is_empty() || data == "[DONE]" {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(data) {
                    if let Some(parts) = val["candidates"][0]["content"]["parts"].as_array() {
                        let mut changed = false;
                        for p in parts {
                            if p.get("thought").and_then(|v| v.as_bool()).unwrap_or(false) {
                                continue;
                            }
                            if let Some(t) = p["text"].as_str() {
                                if !t.is_empty() {
                                    acc_text.push_str(t);
                                    changed = true;
                                }
                            }
                        }
                        if changed && acc_text != last_emitted {
                            let parsed = parse_streaming_asr_lines(&acc_text, default_tag);
                            if !parsed.is_empty() {
                                last_emitted = acc_text.clone();
                                on_update(parsed);
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(parse_streaming_asr_lines(&acc_text, default_tag))
}

pub fn parse_gemini_asr_response(raw_body: &str) -> Result<AsrTranslateResult> {
    let val: serde_json::Value = serde_json::from_str(raw_body)?;
    let text = val["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()
        .unwrap_or("");
    if text.trim().is_empty() {
        return Ok(AsrTranslateResult {
            original: String::new(),
            translated: String::new(),
            is_speech: false,
            is_complete: true,
        });
    }
    let parsed: GeminiAsrJson = match serde_json::from_str(extract_json_object(text)) {
        Ok(p) => p,
        Err(_) => {
            // Resilient fallback if JSON was truncated
            return Ok(AsrTranslateResult {
                original: String::new(),
                translated: String::new(),
                is_speech: false,
                is_complete: true,
            });
        }
    };
    let orig = parsed.original.trim().to_string();
    let trans = parsed.translated.trim().to_string();
    let is_speech = parsed.is_speech && !orig.is_empty();
    let is_complete = parsed.is_complete && !crate::providers::looks_incomplete(&orig);
    Ok(AsrTranslateResult {
        original: orig,
        translated: trans,
        is_speech,
        is_complete,
    })
}

pub async fn stream_chat<F>(
    http: &reqwest::Client,
    api_key: &str,
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
    on_delta: F,
) -> Result<()>
where
    F: FnMut(String) + Send,
{
    stream_chat_with_budget(http, api_key, model, system_prompt, user_prompt, 0.25, None, on_delta)
        .await
}

#[allow(clippy::too_many_arguments)]
pub async fn stream_chat_with_budget<F>(
    http: &reqwest::Client,
    api_key: &str,
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
    temperature: f32,
    max_output_tokens: Option<u32>,
    mut on_delta: F,
) -> Result<()>
where
    F: FnMut(String) + Send,
{
    let m = if model.trim().is_empty() {
        "gemini-2.5-flash-lite"
    } else {
        model.trim()
    };
    let url = format!("{GEMINI_BASE}/{m}:streamGenerateContent?alt=sse");

    let mut gen_cfg = json!({
        "temperature": temperature
    });
    if let Some(max_tok) = max_output_tokens {
        gen_cfg["maxOutputTokens"] = json!(max_tok);
    }
    if supports_thinking_budget(m) {
        gen_cfg["thinkingConfig"] = json!({ "thinkingBudget": 0 });
    }

    let body = json!({
        "systemInstruction": {
            "parts": [{ "text": system_prompt }]
        },
        "contents": [{
            "role": "user",
            "parts": [{ "text": user_prompt }]
        }],
        "generationConfig": gen_cfg
    });

    let resp = http.post(&url).header("x-goog-api-key", api_key.trim()).json(&body).send().await.map_err(redact_req_err)?;
    let status = resp.status();
    if !status.is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        return Err(anyhow!("Gemini stream HTTP {status}: {err_body}"));
    }

    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();
    let mut stream_done = false;
    loop {
        if !stream_done {
            match stream.next().await {
                Some(chunk) => {
                    let bytes = chunk.map_err(redact_req_err)?;
                    buffer.push_str(&String::from_utf8_lossy(&bytes));
                }
                None => {
                    stream_done = true;
                    // Flush a final SSE line that arrived without a trailing newline so the tail is never lost.
                    if !buffer.is_empty() && !buffer.ends_with('\n') {
                        buffer.push('\n');
                    }
                }
            }
        }
        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos].trim().to_string();
            buffer.drain(..=pos);
            if let Some(data) = line.strip_prefix("data:") {
                let data = data.trim();
                if data.is_empty() || data == "[DONE]" {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(data) {
                    if let Some(reason) = val["candidates"][0]["finishReason"].as_str() {
                        if reason != "STOP" {
                            tracing::warn!("Gemini stream ({m}) finished with reason {reason}");
                        }
                    }
                    if let Some(parts) = val["candidates"][0]["content"]["parts"].as_array() {
                        for p in parts {
                            // Never emit internal model thinking traces into live translations or copilot text!
                            if p.get("thought").and_then(|v| v.as_bool()).unwrap_or(false) {
                                continue;
                            }
                            if let Some(t) = p["text"].as_str() {
                                if !t.is_empty() {
                                    on_delta(t.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
        if stream_done {
            break;
        }
    }
    Ok(())
}

const TTS_FALLBACK_MODELS: [&str; 2] = ["gemini-2.5-flash-preview-tts", "gemini-3.1-flash-tts-preview"];

/// Remembers which (configured -> working) TTS model name succeeded, so a wrong name costs only one 404.
static TTS_MODEL_OVERRIDE: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);

/// The model name to use first for `configured` (a previously discovered working replacement, if any).
pub fn effective_tts_model(configured: &str) -> String {
    let c = configured.trim();
    let c = if c.is_empty() { TTS_FALLBACK_MODELS[0] } else { c };
    if let Ok(g) = TTS_MODEL_OVERRIDE.lock() {
        if let Some((from, to)) = g.as_ref() {
            if from == c {
                return to.clone();
            }
        }
    }
    c.to_string()
}

pub async fn synthesize_tts(
    http: &reqwest::Client,
    api_key: &str,
    tts_model: &str,
    voice: &str,
    text: &str,
    target_lang: &str,
) -> Result<TtsAudio> {
    let configured = {
        let t = tts_model.trim();
        if t.is_empty() { TTS_FALLBACK_MODELS[0] } else { t }
    };
    let first = effective_tts_model(configured);
    let mut candidates = vec![first];
    for f in TTS_FALLBACK_MODELS {
        if !candidates.iter().any(|c| c == f) {
            candidates.push(f.to_string());
        }
    }
    let mut last_err = anyhow!("Gemini TTS: no model available");
    for m in candidates {
        match synthesize_tts_with(http, api_key, &m, voice, text, target_lang).await {
            Ok(a) => {
                if m != configured {
                    tracing::warn!("Gemini TTS model '{configured}' unavailable; using '{m}'");
                    if let Ok(mut g) = TTS_MODEL_OVERRIDE.lock() {
                        *g = Some((configured.to_string(), m));
                    }
                }
                return Ok(a);
            }
            // Wrong/retired model name: try the next known-good one. Anything else is final.
            Err(e) if e.to_string().contains("HTTP 404") => last_err = e,
            Err(e) => return Err(e),
        }
    }
    Err(last_err)
}

async fn synthesize_tts_with(
    http: &reqwest::Client,
    api_key: &str,
    m: &str,
    voice: &str,
    text: &str,
    target_lang: &str,
) -> Result<TtsAudio> {
    let v = if voice.trim().is_empty() {
        "Kore"
    } else {
        voice.trim()
    };
    let url = format!("{GEMINI_BASE}/{m}:generateContent");

    let prompt = format!(
        "Speak the following {target_lang} sentence naturally and clearly for a live meeting: {text}"
    );

    let body = json!({
        "contents": [{
            "role": "user",
            "parts": [{ "text": prompt }]
        }],
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "speechConfig": {
                "voiceConfig": {
                    "prebuiltVoiceConfig": {
                        "voiceName": v
                    }
                }
            }
        }
    });

    let resp = http.post(&url).header("x-goog-api-key", api_key.trim()).json(&body).send().await.map_err(redact_req_err)?;
    let status = resp.status();
    let raw = resp.text().await?;
    if !status.is_success() {
        return Err(anyhow!("Gemini TTS HTTP {status}: {raw}"));
    }
    parse_gemini_tts_response(&raw)
}

pub fn parse_gemini_tts_response(raw: &str) -> Result<TtsAudio> {
    let val: serde_json::Value = serde_json::from_str(raw)?;
    let parts = val["candidates"][0]["content"]["parts"]
        .as_array()
        .ok_or_else(|| anyhow!("Gemini TTS returned no parts"))?;

    for p in parts {
        if let Some(inline) = p.get("inlineData") {
            let mime = inline["mimeType"].as_str().unwrap_or("audio/L16;rate=24000");
            let data_b64 = inline["data"]
                .as_str()
                .ok_or_else(|| anyhow!("Missing inlineData.data"))?;
            let bytes = B64.decode(data_b64)?;
            let sample_rate = parse_rate_from_mime(mime).unwrap_or(24_000);
            let mut pcm16 = Vec::with_capacity(bytes.len() / 2);
            for pair in bytes.chunks_exact(2) {
                pcm16.push(i16::from_le_bytes([pair[0], pair[1]]));
            }
            return Ok(TtsAudio { pcm16, sample_rate });
        }
    }
    Err(anyhow!("Gemini TTS response contained no inline audio"))
}

fn parse_rate_from_mime(mime: &str) -> Option<u32> {
    for part in mime.split(';') {
        let p = part.trim();
        if let Some(val) = p.strip_prefix("rate=") {
            if let Ok(r) = val.trim().parse::<u32>() {
                return Some(r);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_gemini_asr_response() {
        let mock = r#"{
          "candidates": [{
            "content": {
              "parts": [{
                "text": "{\"is_speech\": true, \"original\": \"Tell me about your recent project.\", \"translated\": \"請分享一下你最近的專案經驗。\"}"
              }]
            }
          }]
        }"#;
        let res = parse_gemini_asr_response(mock).unwrap();
        assert!(res.is_speech);
        assert!(res.is_complete);
        assert_eq!(res.original, "Tell me about your recent project.");
        assert_eq!(res.translated, "請分享一下你最近的專案經驗。");
    }

    #[test]
    fn test_parse_gemini_asr_incomplete() {
        let mock = r#"{
          "candidates": [{
            "content": {
              "parts": [{
                "text": "{\"is_speech\": true, \"is_complete\": false, \"original\": \"So when we deployed the service,\", \"translated\": \"所以當我們部署服務的時候，\"}"
              }]
            }
          }]
        }"#;
        let res = parse_gemini_asr_response(mock).unwrap();
        assert!(res.is_speech);
        assert!(!res.is_complete);
    }

    #[test]
    fn test_parse_gemini_tts_pcm() {
        let pcm_bytes: Vec<u8> = [100i16, -200i16]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let b64 = B64.encode(&pcm_bytes);
        let mock = format!(
            "{{\"candidates\":[{{\"content\":{{\"parts\":[{{\"inlineData\":{{\"mimeType\":\"audio/L16;codec=pcm;rate=24000\",\"data\":\"{b64}\"}}}}]}}}}]}}"
        );
        let audio = parse_gemini_tts_response(&mock).unwrap();
        assert_eq!(audio.sample_rate, 24_000);
        assert_eq!(audio.pcm16, vec![100, -200]);
    }

    #[test]
    fn test_gemini_disables_thinking_for_25_models() {
        let lite = build_asr_request_body("gemini-2.5-flash-lite", "p", "a");
        assert_eq!(lite["generationConfig"]["thinkingConfig"]["thinkingBudget"], 0);

        let flash25 = build_asr_request_body("gemini-2.5-flash", "p", "a");
        assert_eq!(flash25["generationConfig"]["thinkingConfig"]["thinkingBudget"], 0);

        let flash20 = build_asr_request_body("gemini-2.0-flash", "p", "a");
        assert!(flash20["generationConfig"].get("thinkingConfig").is_none());
    }

    #[test]
    fn test_parse_streaming_asr_multi_speaker() {
        let raw = "[S:A|Y] 歡迎大家，我們開始吧。 ||| Welcome everyone, let's start.\n\
                   [S:B|N] 謝謝，我想問一下是否 ||| Thanks, I wanted to ask if";
        let turns = parse_streaming_asr_lines(raw, "A");
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].speaker_label, "A");
        assert!(turns[0].is_complete);
        assert_eq!(turns[0].original, "Welcome everyone, let's start.");
        assert_eq!(turns[1].speaker_label, "B");
        assert!(!turns[1].is_complete);
        assert_eq!(turns[1].translated, "謝謝，我想問一下是否");
        assert_eq!(turns[1].original, "Thanks, I wanted to ask if");
    }

    #[test]
    fn test_parse_streaming_asr_partial_mid_stream() {
        let partial = "[S:B|Y] 你能清楚聽到我嗎？";
        let turns = parse_streaming_asr_lines(partial, "A");
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].speaker_label, "B");
        assert_eq!(turns[0].translated, "你能清楚聽到我嗎？");
        assert_eq!(turns[0].original, "");
    }

    #[test]
    fn test_parse_streaming_asr_none() {
        assert!(parse_streaming_asr_lines("NONE\n", "A").is_empty());
    }
}
