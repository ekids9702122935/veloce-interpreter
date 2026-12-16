//! Streaming text-to-speech: audio is handed to the caller chunk by chunk while the provider
//! is still generating it, so playback can start after the first chunk instead of after the
//! whole sentence.

use anyhow::{anyhow, Result};
use futures_util::StreamExt;
use serde_json::json;
use std::time::{Duration, Instant};

use crate::protocol::EngineConfig;

/// Called for every decoded chunk (mono PCM16, sample rate). Return `false` to stop the stream.
pub type ChunkFn<'a> = &'a mut (dyn FnMut(&[i16], u32) -> bool + Send);

/// True when the provider has a key configured and can be used.
pub fn provider_ready(cfg: &EngineConfig, provider: &str) -> bool {
    match provider {
        "gemini" => !cfg.gemini_api_key.trim().is_empty(),
        "cartesia" => !cfg.cartesia_api_key.trim().is_empty(),
        "elevenlabs" => !cfg.elevenlabs_api_key.trim().is_empty(),
        "openai" => !cfg.openai_api_key.trim().is_empty(),
        _ => false,
    }
}

pub async fn stream_tts(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    provider: &str,
    text: &str,
    lang: &str,
    first_audio_timeout: Duration,
    on_chunk: ChunkFn<'_>,
) -> Result<()> {
    if text.trim().is_empty() {
        return Ok(());
    }
    crate::usage::record(provider, "tts_chars", text.chars().count() as f64);
    match provider {
        "cartesia" => stream_cartesia(http, cfg, text, lang, first_audio_timeout, on_chunk).await,
        "elevenlabs" => stream_elevenlabs(http, cfg, text, lang, first_audio_timeout, on_chunk).await,
        "gemini" => stream_gemini(http, cfg, text, lang, first_audio_timeout, on_chunk).await,
        "openai" => stream_openai(http, cfg, text, first_audio_timeout, on_chunk).await,
        other => Err(anyhow!("Unsupported TTS provider: {other}")),
    }
}

fn pcm_from_bytes(carry: &mut Option<u8>, bytes: &[u8], out: &mut Vec<i16>) {
    out.clear();
    let mut i = 0;
    if let Some(lo) = carry.take() {
        if let Some(&hi) = bytes.first() {
            out.push(i16::from_le_bytes([lo, hi]));
            i = 1;
        } else {
            *carry = Some(lo);
            return;
        }
    }
    while i + 1 < bytes.len() {
        out.push(i16::from_le_bytes([bytes[i], bytes[i + 1]]));
        i += 2;
    }
    if i < bytes.len() {
        *carry = Some(bytes[i]);
    }
}

/// Reads a raw PCM16 body, applying the first-audio deadline to the first chunk only.
async fn pump_raw_pcm(
    resp: reqwest::Response,
    rate: u32,
    started: Instant,
    first_audio_timeout: Duration,
    on_chunk: ChunkFn<'_>,
) -> Result<()> {
    let mut stream = resp.bytes_stream();
    let mut carry: Option<u8> = None;
    let mut samples: Vec<i16> = Vec::new();
    let mut got_audio = false;
    loop {
        let wait = if got_audio {
            Duration::from_secs(8)
        } else {
            first_audio_timeout.saturating_sub(started.elapsed()).max(Duration::from_millis(200))
        };
        let next = tokio::time::timeout(wait, stream.next())
            .await
            .map_err(|_| anyhow!("TTS timed out waiting for audio"))?;
        let Some(chunk) = next else { break };
        let bytes = chunk?;
        pcm_from_bytes(&mut carry, &bytes, &mut samples);
        if samples.is_empty() {
            continue;
        }
        got_audio = true;
        if !on_chunk(&samples, rate) {
            return Ok(());
        }
    }
    if !got_audio {
        return Err(anyhow!("TTS returned no audio"));
    }
    Ok(())
}

async fn gemini_whole(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    text: &str,
    lang: &str,
    first_audio_timeout: Duration,
    on_chunk: ChunkFn<'_>,
) -> Result<()> {
    let audio = tokio::time::timeout(
        first_audio_timeout.max(Duration::from_secs(8)),
        crate::providers::gemini::synthesize_tts(
            http,
            &cfg.gemini_api_key,
            &cfg.gemini_tts_model,
            &cfg.gemini_voice,
            text,
            lang,
        ),
    )
    .await
    .map_err(|_| anyhow!("Gemini TTS timed out"))??;
    if audio.pcm16.is_empty() {
        return Err(anyhow!("TTS returned no audio"));
    }
    on_chunk(&audio.pcm16, audio.sample_rate);
    Ok(())
}

async fn send_with_timeout(
    req: reqwest::RequestBuilder,
    timeout: Duration,
    label: &str,
) -> Result<reqwest::Response> {
    let resp = tokio::time::timeout(timeout, req.send())
        .await
        .map_err(|_| anyhow!("{label} TTS request timed out"))?
        .map_err(|e| anyhow!("{label} TTS network error: {}", e.without_url()))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let body: String = body.chars().take(300).collect();
        return Err(anyhow!("{label} TTS HTTP {status}: {body}"));
    }
    Ok(resp)
}

pub fn cartesia_lang(target_lang: &str) -> &'static str {
    let l = target_lang.to_lowercase();
    for code in [
        "zh", "ja", "ko", "fr", "de", "es", "pt", "it", "nl", "pl", "ru", "sv", "tr", "hi",
    ] {
        if l.starts_with(code) {
            return code;
        }
    }
    "en"
}

async fn stream_cartesia(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    text: &str,
    lang: &str,
    first_audio_timeout: Duration,
    on_chunk: ChunkFn<'_>,
) -> Result<()> {
    if cfg.cartesia_api_key.trim().is_empty() {
        return Err(anyhow!("Cartesia API key is not configured"));
    }
    let vid = if cfg.use_cloned_voice
        && cfg.cloned_voice_owner() == "cartesia"
        && !cfg.cloned_voice_id.trim().is_empty()
    {
        cfg.cloned_voice_id.trim()
    } else if cfg.cartesia_voice_id.trim().is_empty() {
        "a0e99841-438c-4a64-b679-ae501e7d6091"
    } else {
        cfg.cartesia_voice_id.trim()
    };
    let body = json!({
        "model_id": "sonic-2",
        "transcript": text,
        "voice": { "mode": "id", "id": vid },
        "language": cartesia_lang(lang),
        "output_format": { "container": "raw", "encoding": "pcm_s16le", "sample_rate": 24000 }
    });
    let started = Instant::now();
    let req = http
        .post("https://api.cartesia.ai/tts/bytes")
        .header("X-API-Key", cfg.cartesia_api_key.trim())
        .header("Cartesia-Version", "2024-06-10")
        .json(&body);
    let resp = send_with_timeout(req, first_audio_timeout, "Cartesia").await?;
    pump_raw_pcm(resp, 24_000, started, first_audio_timeout, on_chunk).await
}

async fn stream_elevenlabs(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    text: &str,
    lang: &str,
    first_audio_timeout: Duration,
    on_chunk: ChunkFn<'_>,
) -> Result<()> {
    if cfg.elevenlabs_api_key.trim().is_empty() {
        return Err(anyhow!("ElevenLabs API key is not configured"));
    }
    let voice = if cfg.use_cloned_voice
        && cfg.cloned_voice_owner() == "elevenlabs"
        && !cfg.cloned_voice_id.trim().is_empty()
    {
        cfg.cloned_voice_id.trim()
    } else {
        cfg.elevenlabs_voice_id.trim()
    };
    if !crate::providers::elevenlabs::is_valid_voice_id(voice) {
        return Err(anyhow!("ElevenLabs voice id is missing or invalid"));
    }
    let model = if cfg.elevenlabs_model.trim().is_empty() {
        "eleven_v4_turbo"
    } else {
        cfg.elevenlabs_model.trim()
    };
    let mut body = json!({ "text": text, "model_id": model });
    // language_code is not accepted by the older multilingual_v2 model.
    if model != "eleven_multilingual_v2" {
        let code: String = lang.chars().take(2).collect::<String>().to_lowercase();
        if code.len() == 2 {
            body["language_code"] = json!(code);
        }
    }
    let started = Instant::now();
    let req = http
        .post(format!(
            "https://api.elevenlabs.io/v1/text-to-speech/{voice}/stream?output_format=pcm_24000"
        ))
        .header("xi-api-key", cfg.elevenlabs_api_key.trim())
        .json(&body);
    let resp = send_with_timeout(req, first_audio_timeout, "ElevenLabs").await?;
    pump_raw_pcm(resp, 24_000, started, first_audio_timeout, on_chunk).await
}

async fn stream_openai(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    text: &str,
    first_audio_timeout: Duration,
    on_chunk: ChunkFn<'_>,
) -> Result<()> {
    if cfg.openai_api_key.trim().is_empty() {
        return Err(anyhow!("OpenAI API key is not configured"));
    }
    let base = cfg.openai_base_url.trim_end_matches('/');
    let model = if cfg.openai_tts_model.trim().is_empty() {
        "gpt-4o-mini-tts"
    } else {
        cfg.openai_tts_model.trim()
    };
    let voice = if cfg.openai_tts_voice.trim().is_empty() {
        "alloy"
    } else {
        cfg.openai_tts_voice.trim()
    };
    let body = json!({ "model": model, "input": text, "voice": voice, "response_format": "pcm" });
    let started = Instant::now();
    let req = http
        .post(format!("{base}/audio/speech"))
        .header("Authorization", format!("Bearer {}", cfg.openai_api_key.trim()))
        .json(&body);
    let resp = send_with_timeout(req, first_audio_timeout, "OpenAI").await?;
    pump_raw_pcm(resp, 24_000, started, first_audio_timeout, on_chunk).await
}

async fn stream_gemini(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    text: &str,
    lang: &str,
    first_audio_timeout: Duration,
    on_chunk: ChunkFn<'_>,
) -> Result<()> {
    if cfg.gemini_api_key.trim().is_empty() {
        return Err(anyhow!("Gemini API key is not configured"));
    }
    let model = crate::providers::gemini::effective_tts_model(&cfg.gemini_tts_model);
    let voice = if cfg.gemini_voice.trim().is_empty() {
        "Kore"
    } else {
        cfg.gemini_voice.trim()
    };
    let prompt = format!("Speak the following {lang} sentence naturally and clearly for a live meeting: {text}");
    let body = json!({
        "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "speechConfig": { "voiceConfig": { "prebuiltVoiceConfig": { "voiceName": voice } } }
        }
    });
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{model}:streamGenerateContent?alt=sse"
    );
    let started = Instant::now();
    let req = http
        .post(&url)
        .header("x-goog-api-key", cfg.gemini_api_key.trim())
        .json(&body);
    let resp = match send_with_timeout(req, first_audio_timeout, "Gemini").await {
        Ok(r) => r,
        Err(e) if e.to_string().contains("HTTP 4") => {
            // This model may not offer streaming; fall back to one whole-sentence request.
            tracing::debug!("Gemini streaming TTS unavailable ({e}); using non-streaming request");
            return gemini_whole(http, cfg, text, lang, first_audio_timeout, on_chunk).await;
        }
        Err(e) => return Err(e),
    };

    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    let mut got_audio = false;
    loop {
        let wait = if got_audio {
            Duration::from_secs(8)
        } else {
            first_audio_timeout.saturating_sub(started.elapsed()).max(Duration::from_millis(200))
        };
        let next = tokio::time::timeout(wait, stream.next())
            .await
            .map_err(|_| anyhow!("TTS timed out waiting for audio"))?;
        let Some(chunk) = next else { break };
        buf.push_str(&String::from_utf8_lossy(&chunk?));
        while let Some(nl) = buf.find('\n') {
            let line: String = buf.drain(..=nl).collect();
            let Some(data) = line.trim().strip_prefix("data:") else { continue };
            if let Ok(audio) = crate::providers::gemini::parse_gemini_tts_response(data.trim()) {
                if audio.pcm16.is_empty() {
                    continue;
                }
                got_audio = true;
                if !on_chunk(&audio.pcm16, audio.sample_rate) {
                    return Ok(());
                }
            }
        }
    }
    if !got_audio {
        // The model sometimes answers a stream with text only; a whole-sentence request usually works.
        tracing::debug!("Gemini streaming returned no audio; retrying as a whole-sentence request");
        return gemini_whole(http, cfg, text, lang, first_audio_timeout, on_chunk).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_byte_boundaries_are_stitched() {
        let all: Vec<u8> = (0..20u8).collect(); // 10 samples
        let expect: Vec<i16> = all.chunks(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect();
        let mut carry = None;
        let mut got = Vec::new();
        let mut tmp = Vec::new();
        for part in [&all[..3], &all[3..4], &all[4..11], &all[11..]] {
            pcm_from_bytes(&mut carry, part, &mut tmp);
            got.extend_from_slice(&tmp);
        }
        assert_eq!(got, expect);
        assert!(carry.is_none());
    }

    #[test]
    fn cartesia_language_codes() {
        assert_eq!(cartesia_lang("zh-TW"), "zh");
        assert_eq!(cartesia_lang("ko"), "ko");
        assert_eq!(cartesia_lang("xx"), "en");
    }
}
