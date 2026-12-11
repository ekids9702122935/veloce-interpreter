use anyhow::{anyhow, Result};
use std::time::Duration;

const BASE: &str = "https://api.elevenlabs.io";

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn is_valid_voice_id(id: &str) -> bool {
    valid_id(id)
}

pub async fn test_connection(http: &reqwest::Client, api_key: &str) -> Result<String> {
    if api_key.trim().is_empty() {
        return Err(anyhow!("ElevenLabs API key is empty"));
    }
    let resp = http
        .get(format!("{BASE}/v1/models"))
        .header("xi-api-key", api_key.trim())
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| anyhow!("ElevenLabs network error: {}", e.without_url()))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let body: String = body.chars().take(200).collect();
        return Err(anyhow!("ElevenLabs HTTP {status}: {body}"));
    }
    Ok("ElevenLabs API key verified".into())
}

/// Creates an Instant Voice Clone from a short clip of the user's own voice and returns its id.
/// The clip goes straight to ElevenLabs; Veloce keeps only the id.
pub async fn clone_voice(
    http: &reqwest::Client,
    api_key: &str,
    wav: Vec<u8>,
    name: &str,
) -> Result<String> {
    if api_key.trim().is_empty() {
        return Err(anyhow!("ElevenLabs API key is empty"));
    }
    let clip = reqwest::multipart::Part::bytes(wav)
        .file_name("voice.wav")
        .mime_str("audio/wav")?;
    let form = reqwest::multipart::Form::new()
        .text("name", name.to_string())
        .text("remove_background_noise", "false")
        .part("files", clip);
    let resp = http
        .post(format!("{BASE}/v1/voices/add"))
        .header("xi-api-key", api_key.trim())
        .multipart(form)
        .send()
        .await
        .map_err(|e| anyhow!("ElevenLabs network error: {}", e.without_url()))?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let body: String = body.chars().take(300).collect();
        return Err(anyhow!("ElevenLabs HTTP {status}: {body}"));
    }
    let v: serde_json::Value = serde_json::from_str(&body)?;
    let id = v["voice_id"]
        .as_str()
        .ok_or_else(|| anyhow!("ElevenLabs did not return a voice id"))?
        .to_string();
    if v["requires_verification"].as_bool().unwrap_or(false) {
        // Keep the id so the user can finish verification (or delete it) in ElevenLabs.
        return Err(anyhow!("REQUIRES_VERIFICATION:{id}"));
    }
    Ok(id)
}

/// Deletes a voice at the provider. A voice that is already gone counts as deleted.
pub async fn delete_voice(http: &reqwest::Client, api_key: &str, voice_id: &str) -> Result<()> {
    if api_key.trim().is_empty() {
        return Err(anyhow!("ElevenLabs API key is empty"));
    }
    if !valid_id(voice_id) {
        return Err(anyhow!("Invalid voice id"));
    }
    let resp = http
        .delete(format!("{BASE}/v1/voices/{}", voice_id.trim()))
        .header("xi-api-key", api_key.trim())
        .send()
        .await
        .map_err(|e| anyhow!("ElevenLabs network error: {}", e.without_url()))?;
    let status = resp.status();
    if status.is_success() || status.as_u16() == 404 {
        return Ok(());
    }
    let body = resp.text().await.unwrap_or_default();
    let body: String = body.chars().take(300).collect();
    Err(anyhow!("ElevenLabs HTTP {status}: {body}"))
}
