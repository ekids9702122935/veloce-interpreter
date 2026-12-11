use anyhow::{anyhow, Result};
use serde_json::json;

use crate::providers::TtsAudio;

pub async fn test_connection(http: &reqwest::Client, api_key: &str) -> Result<String> {
    if api_key.trim().is_empty() {
        return Err(anyhow!("Cartesia API key is empty"));
    }
    let resp = http
        .get("https://api.cartesia.ai/voices")
        .header("X-API-Key", api_key.trim())
        .header("Cartesia-Version", "2024-06-10")
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(anyhow!("Cartesia HTTP {status}: {body}"));
    }
    Ok("Cartesia Sonic API key verified".into())
}

#[allow(dead_code)]
pub async fn synthesize_tts(
    http: &reqwest::Client,
    api_key: &str,
    voice_id: &str,
    text: &str,
    target_lang: &str,
) -> Result<TtsAudio> {
    let lang = if target_lang.starts_with("zh") {
        "zh"
    } else if target_lang.starts_with("ja") {
        "ja"
    } else {
        "en"
    };
    let vid = if voice_id.trim().is_empty() {
        "a0e99841-438c-4a64-b679-ae501e7d6091"
    } else {
        voice_id.trim()
    };

    let body = json!({
        "model_id": "sonic-2",
        "transcript": text,
        "voice": { "mode": "id", "id": vid },
        "language": lang,
        "output_format": {
            "container": "raw",
            "encoding": "pcm_s16le",
            "sample_rate": 24000
        }
    });

    let resp = http
        .post("https://api.cartesia.ai/tts/bytes")
        .header("X-API-Key", api_key.trim())
        .header("Cartesia-Version", "2024-06-10")
        .json(&body)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let err = resp.text().await.unwrap_or_default();
        return Err(anyhow!("Cartesia TTS HTTP {status}: {err}"));
    }
    let bytes = resp.bytes().await?;
    let mut pcm16 = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        pcm16.push(i16::from_le_bytes([pair[0], pair[1]]));
    }
    Ok(TtsAudio {
        pcm16,
        sample_rate: 24_000,
    })
}

const VOICES_API_VERSION: &str = "2026-08-14";

/// Creates a private cloned voice from a short clip of the user's own voice and returns its id.
/// The clip is sent straight to Cartesia; Veloce keeps only the returned id.
pub async fn clone_voice(
    http: &reqwest::Client,
    api_key: &str,
    wav: Vec<u8>,
    language: &str,
    name: &str,
) -> Result<String> {
    if api_key.trim().is_empty() {
        return Err(anyhow!("Cartesia API key is empty"));
    }
    let clip = reqwest::multipart::Part::bytes(wav)
        .file_name("voice.wav")
        .mime_str("audio/wav")?;
    let form = reqwest::multipart::Form::new()
        .part("clip", clip)
        .text("name", name.to_string())
        .text("language", language.to_string())
        .text("access", "private");
    let resp = http
        .post("https://api.cartesia.ai/voices/clone")
        .header("X-API-Key", api_key.trim())
        .header("Authorization", format!("Bearer {}", api_key.trim()))
        .header("Cartesia-Version", VOICES_API_VERSION)
        .multipart(form)
        .send()
        .await
        .map_err(|e| anyhow!("Cartesia network error: {}", e.without_url()))?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let body: String = body.chars().take(300).collect();
        return Err(anyhow!("Cartesia HTTP {status}: {body}"));
    }
    let v: serde_json::Value = serde_json::from_str(&body)?;
    v["id"]
        .as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| anyhow!("Cartesia did not return a voice id"))
}

/// Deletes a cloned voice at the provider. A voice that is already gone counts as deleted.
pub async fn delete_voice(http: &reqwest::Client, api_key: &str, voice_id: &str) -> Result<()> {
    if api_key.trim().is_empty() {
        return Err(anyhow!("Cartesia API key is empty"));
    }
    if voice_id.trim().is_empty() || !voice_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(anyhow!("Invalid voice id"));
    }
    let resp = http
        .delete(format!("https://api.cartesia.ai/voices/{}", voice_id.trim()))
        .header("X-API-Key", api_key.trim())
        .header("Authorization", format!("Bearer {}", api_key.trim()))
        .header("Cartesia-Version", VOICES_API_VERSION)
        .send()
        .await
        .map_err(|e| anyhow!("Cartesia network error: {}", e.without_url()))?;
    let status = resp.status();
    if status.is_success() || status.as_u16() == 404 {
        return Ok(());
    }
    let body = resp.text().await.unwrap_or_default();
    let body: String = body.chars().take(300).collect();
    Err(anyhow!("Cartesia HTTP {status}: {body}"))
}
