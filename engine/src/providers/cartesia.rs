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
