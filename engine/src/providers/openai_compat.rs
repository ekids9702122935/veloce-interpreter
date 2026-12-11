use anyhow::{anyhow, Result};
use futures_util::StreamExt;
use reqwest::multipart::{Form, Part};
use serde_json::json;

use crate::providers::TtsAudio;

pub async fn test_connection(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
) -> Result<String> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/models");
    let mut req = http.get(&url);
    if !api_key.trim().is_empty() && api_key != "ollama" {
        req = req.header("Authorization", format!("Bearer {}", api_key.trim()));
    }
    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(anyhow!("HTTP {status} from {base}: {body}"));
    }
    Ok(format!("Connected to {base}"))
}

pub async fn stream_chat<F>(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
    mut on_delta: F,
) -> Result<()>
where
    F: FnMut(String) + Send,
{
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/chat/completions");

    let body = json!({
        "model": model,
        "stream": true,
        "temperature": 0.35,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ]
    });

    let mut req = http.post(&url).json(&body);
    if !api_key.trim().is_empty() && api_key != "ollama" {
        req = req.header("Authorization", format!("Bearer {}", api_key.trim()));
    }
    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() {
        let err = resp.text().await.unwrap_or_default();
        return Err(anyhow!("OpenAI-compat chat HTTP {status}: {err}"));
    }

    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk?;
        buffer.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos].trim().to_string();
            buffer.drain(..=pos);
            if let Some(data) = line.strip_prefix("data:") {
                let data = data.trim();
                if data.is_empty() || data == "[DONE]" {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(data) {
                    if let Some(content) = val["choices"][0]["delta"]["content"].as_str() {
                        if !content.is_empty() {
                            on_delta(content.to_string());
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

pub async fn transcribe_wav(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    wav_bytes: &[u8],
    language: &str,
) -> Result<String> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/audio/transcriptions");
    let file_part = Part::bytes(wav_bytes.to_vec())
        .file_name("audio.wav")
        .mime_str("audio/wav")?;

    let mut form = Form::new()
        .part("file", file_part)
        .text("model", "whisper-1");
    if !language.trim().is_empty() && language != "auto" {
        let short_lang = language.split('-').next().unwrap_or(language).to_string();
        form = form.text("language", short_lang);
    }

    let resp = http
        .post(&url)
        .header("Authorization", format!("Bearer {}", api_key.trim()))
        .multipart(form)
        .send()
        .await?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        return Err(anyhow!("Whisper HTTP {status}: {text}"));
    }
    let val: serde_json::Value = serde_json::from_str(&text)?;
    Ok(val["text"].as_str().unwrap_or("").trim().to_string())
}

pub async fn synthesize_tts(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    voice: &str,
    text: &str,
) -> Result<TtsAudio> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/audio/speech");
    let v = if voice.trim().is_empty() { "alloy" } else { voice.trim() };

    let body = json!({
        "model": "gpt-4o-mini-tts",
        "input": text,
        "voice": v,
        "response_format": "pcm"
    });

    let resp = http
        .post(&url)
        .header("Authorization", format!("Bearer {}", api_key.trim()))
        .json(&body)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let err = resp.text().await.unwrap_or_default();
        return Err(anyhow!("OpenAI TTS HTTP {status}: {err}"));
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
