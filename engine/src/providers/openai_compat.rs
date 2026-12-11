//! OpenAI and OpenAI-compatible servers (Groq, Ollama, ...): chat, transcription, speech and connection tests.
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use futures_util::StreamExt;
use reqwest::multipart::{Form, Part};
use serde_json::{json, Value};

use crate::protocol::{i18n_msg, EngineConfig};
use crate::providers::{parse_glossary, TtsAudio};

const TEST_TIMEOUT: Duration = Duration::from_secs(90);

fn with_auth(req: reqwest::RequestBuilder, api_key: &str) -> reqwest::RequestBuilder {
    let key = api_key.trim();
    if key.is_empty() || key == "ollama" {
        req
    } else {
        req.header("Authorization", format!("Bearer {key}"))
    }
}

/// Ollama's OpenAI-compatible API lives under /v1; accept a bare host:port from the user.
pub fn normalize_ollama_base(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if b.is_empty() {
        "http://127.0.0.1:11434/v1".to_string()
    } else if b.ends_with("/v1") {
        b.to_string()
    } else {
        format!("{b}/v1")
    }
}

/// Models OpenAI has announced shutdown dates for (from its deprecations page): (id prefix, shutdown date,
/// replacement). The check is advisory only and never blocks a request.
const DEPRECATED_MODELS: &[(&str, &str, &str)] = &[
    ("gpt-4o-mini-tts", "2027-01-06", ""),
    ("tts-1", "2027-01-06", ""),
    ("gpt-4o-mini-transcribe", "2027-02-26", "gpt-transcribe"),
    ("gpt-4o-transcribe", "2027-02-26", "gpt-transcribe"),
    ("whisper-1", "2027-02-26", "gpt-transcribe"),
    ("gpt-4o-mini", "2027-01-14", "gpt-6-luna"),
    ("gpt-4o", "2027-01-14", "gpt-6-luna"),
    ("gpt-4.1", "2027-01-14", "gpt-6-luna"),
    ("gpt-5.1", "2027-04-01", "gpt-6.2-sol"),
    ("gpt-5.4-nano", "2027-04-01", "gpt-6-luna"),
];

pub fn deprecation_warning(model: &str) -> Option<String> {
    let m = model.trim().to_lowercase();
    // Longest matching prefix wins ("gpt-4o-mini-tts" before "gpt-4o-mini" before "gpt-4o").
    let hit = DEPRECATED_MODELS
        .iter()
        .filter(|(p, _, _)| m == *p || m.starts_with(&format!("{p}-")))
        .max_by_key(|(p, _, _)| p.len())?;
    let (_, date, replacement) = hit;
    Some(if replacement.is_empty() {
        i18n_msg(
            "⚠ OpenAI 語音合成模型 {0} 將於 {1} 停用，官方改用 Realtime API（Veloce 尚未支援），屆時請改用 Gemini 或 Cartesia 語音合成",
            &[model.to_string(), (*date).to_string()],
        )
    } else {
        i18n_msg(
            "⚠ 模型 {0} 將於 {1} 停用，建議改用 {2}",
            &[model.to_string(), (*date).to_string(), (*replacement).to_string()],
        )
    })
}

fn http_error(status: reqwest::StatusCode, body: &str) -> anyhow::Error {
    let short: String = body.chars().take(300).collect();
    anyhow!(
        "{}",
        i18n_msg("服務回應 HTTP {0}：{1}", &[status.as_u16().to_string(), short])
    )
}

fn auth_error(label: &str, status: reqwest::StatusCode) -> anyhow::Error {
    anyhow!(
        "{}",
        i18n_msg(
            "{0} 拒絕此 API Key（HTTP {1}），請確認金鑰是否正確",
            &[label.to_string(), status.as_u16().to_string()]
        )
    )
}

fn net_error(label: &str, e: reqwest::Error) -> anyhow::Error {
    anyhow!(
        "{}",
        i18n_msg(
            "{0} 請求失敗（網路或連線問題）: {1}",
            &[label.to_string(), e.without_url().to_string()]
        )
    )
}

/// Lists model ids from `GET {base}/models` (works for OpenAI, Groq and Ollama's /v1 API).
/// `Ok(None)` means the server does not offer a usable list (so the check is skipped).
async fn list_models(
    http: &reqwest::Client,
    base: &str,
    api_key: &str,
    label: &str,
) -> Result<Option<Vec<String>>> {
    let resp = with_auth(http.get(format!("{}/models", base.trim_end_matches('/'))), api_key)
        .timeout(TEST_TIMEOUT)
        .send()
        .await
        .map_err(|e| net_error(label, e))?;
    let status = resp.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(auth_error(label, status));
    }
    if !status.is_success() {
        return Ok(None);
    }
    let val: Value = resp.json().await.unwrap_or(Value::Null);
    let ids: Vec<String> = val["data"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["id"].as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    Ok(if ids.is_empty() { None } else { Some(ids) })
}

fn model_listed(models: &[String], wanted: &str) -> bool {
    let w = wanted.trim();
    models.iter().any(|m| m == w || *m == format!("{w}:latest"))
}

/// POSTs a chat request. Newer models reject some sampling/reasoning parameters, so when the server answers 400
/// naming one of the optional parameters, it is dropped and the request is retried.
async fn post_chat(
    http: &reqwest::Client,
    url: &str,
    api_key: &str,
    mut body: Value,
    timeout: Option<Duration>,
    label: &str,
) -> Result<reqwest::Response> {
    for _ in 0..3 {
        let mut req = with_auth(http.post(url).json(&body), api_key);
        if let Some(t) = timeout {
            req = req.timeout(t);
        }
        let resp = req.send().await.map_err(|e| net_error(label, e))?;
        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(auth_error(label, status));
        }
        if status.as_u16() == 400 {
            let text = resp.text().await.unwrap_or_default();
            let lower = text.to_lowercase();
            let mut changed = false;
            for p in ["temperature", "reasoning_effort"] {
                if lower.contains(p) {
                    if let Some(obj) = body.as_object_mut() {
                        if obj.remove(p).is_some() {
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                continue;
            }
            return Err(http_error(status, &text));
        }
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(http_error(status, &text));
        }
        return Ok(resp);
    }
    Err(anyhow!("{}", i18n_msg("服務回應 HTTP {0}：{1}", &["400".to_string(), "unsupported parameters".to_string()])))
}

fn chat_body(model: &str, system_prompt: Option<&str>, user_prompt: &str, stream: bool) -> Value {
    let mut messages = Vec::new();
    if let Some(s) = system_prompt {
        messages.push(json!({ "role": "system", "content": s }));
    }
    messages.push(json!({ "role": "user", "content": user_prompt }));
    let mut body = json!({
        "model": model,
        "stream": stream,
        "temperature": 0.35,
        "messages": messages
    });
    // GPT-5/6 models reason by default; live translation wants the answer straight away.
    let m = model.to_lowercase();
    if m.starts_with("gpt-5") || m.starts_with("gpt-6") {
        body["reasoning_effort"] = json!("none");
    }
    body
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
    let body = chat_body(model, Some(system_prompt), user_prompt, true);
    let resp = post_chat(http, &url, api_key, body, None, "OpenAI").await?;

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
                if let Ok(val) = serde_json::from_str::<Value>(data) {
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

/// Short prompt that nudges the transcriber toward the user's glossary spellings.
fn transcription_prompt(glossary: &str) -> String {
    let terms: Vec<String> = parse_glossary(glossary).into_iter().map(|e| e.canonical).take(40).collect();
    if terms.is_empty() {
        return String::new();
    }
    let joined = terms.join(", ");
    let short: String = joined.chars().take(400).collect();
    format!("Names and terms that may appear: {short}.")
}

pub async fn transcribe_wav(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    model: &str,
    wav_bytes: &[u8],
    language: &str,
    glossary: &str,
) -> Result<String> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/audio/transcriptions");
    let model = if model.trim().is_empty() { "gpt-transcribe" } else { model.trim() };
    let file_part = Part::bytes(wav_bytes.to_vec())
        .file_name("audio.wav")
        .mime_str("audio/wav")?;

    let mut form = Form::new().part("file", file_part).text("model", model.to_string());
    // The older Whisper-style models take a single `language`; gpt-transcribe detects the language itself.
    let legacy = model.starts_with("whisper") || model.starts_with("gpt-4o");
    if legacy && !language.trim().is_empty() && language != "auto" {
        let short_lang = language.split('-').next().unwrap_or(language).to_string();
        form = form.text("language", short_lang);
    }
    let prompt = transcription_prompt(glossary);
    if !prompt.is_empty() {
        form = form.text("prompt", prompt);
    }

    let resp = http
        .post(&url)
        .header("Authorization", format!("Bearer {}", api_key.trim()))
        .multipart(form)
        .send()
        .await
        .map_err(|e| net_error("OpenAI", e))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| net_error("OpenAI", e))?;
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(auth_error("OpenAI", status));
    }
    if !status.is_success() {
        return Err(http_error(status, &text));
    }
    let val: Value = serde_json::from_str(&text)?;
    Ok(val["text"].as_str().unwrap_or("").trim().to_string())
}

pub async fn synthesize_tts(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    model: &str,
    voice: &str,
    text: &str,
) -> Result<TtsAudio> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/audio/speech");
    let v = if voice.trim().is_empty() { "alloy" } else { voice.trim() };
    let model = if model.trim().is_empty() { "gpt-4o-mini-tts" } else { model.trim() };

    let body = json!({
        "model": model,
        "input": text,
        "voice": v,
        "response_format": "pcm"
    });

    let resp = http
        .post(&url)
        .header("Authorization", format!("Bearer {}", api_key.trim()))
        .json(&body)
        .send()
        .await
        .map_err(|e| net_error("OpenAI", e))?;
    let status = resp.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(auth_error("OpenAI", status));
    }
    if !status.is_success() {
        let err = resp.text().await.unwrap_or_default();
        return Err(http_error(status, &err));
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

/// A real, minimal chat completion (not just GET /models): proves the key, the endpoint and the chosen model.
async fn tiny_completion(
    http: &reqwest::Client,
    base: &str,
    api_key: &str,
    model: &str,
    label: &str,
) -> Result<u128> {
    let started = Instant::now();
    let body = chat_body(model, None, "Reply with the single word OK.", false);
    let url = format!("{}/chat/completions", base.trim_end_matches('/'));
    let resp = post_chat(http, &url, api_key, body, Some(TEST_TIMEOUT), label).await?;
    let val: Value = resp.json().await.map_err(|e| net_error(label, e))?;
    if val["choices"][0]["message"].is_null() {
        return Err(anyhow!("{}", i18n_msg("服務回應格式不符預期，請確認 Base URL 是否為 OpenAI 相容的 /v1 位址", &[])));
    }
    Ok(started.elapsed().as_millis())
}

fn missing_model_error(label: &str, model: &str, models: &[String], ollama: bool) -> anyhow::Error {
    let shown: Vec<String> = models.iter().take(12).cloned().collect();
    let list = shown.join(", ");
    if ollama {
        anyhow!(
            "{}",
            i18n_msg(
                "Ollama 找不到模型 {0}。請先執行 ollama pull {0}；目前已安裝：{1}",
                &[model.to_string(), list]
            )
        )
    } else {
        anyhow!(
            "{}",
            i18n_msg(
                "{0} 帳號下找不到模型 {1}。可用模型（部分）：{2}",
                &[label.to_string(), model.to_string(), list]
            )
        )
    }
}

fn join_messages(parts: Vec<String>) -> String {
    match parts.len() {
        0 => String::new(),
        1 => parts.into_iter().next().unwrap_or_default(),
        _ => {
            let placeholders: Vec<String> = (0..parts.len()).map(|i| format!("{{{i}}}")).collect();
            i18n_msg(&placeholders.join("\n"), &parts)
        }
    }
}

/// Test for Groq and Ollama (chat only): server reachable, model present, one tiny completion works.
pub async fn test_chat_provider(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    model: &str,
    label: &str,
    ollama: bool,
) -> Result<String> {
    let base = if ollama { normalize_ollama_base(base_url) } else { base_url.trim_end_matches('/').to_string() };
    if let Some(models) = list_models(http, &base, api_key, label).await? {
        if !model_listed(&models, model) {
            return Err(missing_model_error(label, model, &models, ollama));
        }
    }
    let ms = tiny_completion(http, &base, api_key, model, label).await?;
    Ok(i18n_msg(
        "{0} 連線成功，模型 {1} 可用 ({2}ms)",
        &[label.to_string(), model.to_string(), ms.to_string()],
    ))
}

/// Test for OpenAI: key + model list, then a tiny real call for each role that is set to OpenAI.
pub async fn test_openai(http: &reqwest::Client, cfg: &EngineConfig) -> Result<String> {
    let base = cfg.openai_base_url.trim_end_matches('/').to_string();
    let key = cfg.openai_api_key.trim();
    if key.is_empty() {
        return Err(anyhow!("{}", i18n_msg("尚未設定 OpenAI API Key", &[])));
    }
    let models = list_models(http, &base, key, "OpenAI").await?;
    let check = |m: &str| -> Result<()> {
        if let Some(list) = &models {
            if !model_listed(list, m) {
                return Err(missing_model_error("OpenAI", m, list, false));
            }
        }
        Ok(())
    };

    let use_llm = cfg.llm_provider == "openai";
    let use_asr = cfg.asr_provider == "openai";
    let use_tts = cfg.tts_provider == "openai";
    let mut parts: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    // With no role pointing at OpenAI yet, still verify the chat model so the test says something useful.
    if use_llm || !(use_asr || use_tts) {
        check(&cfg.openai_model)?;
        let ms = tiny_completion(http, &base, key, &cfg.openai_model, "OpenAI").await?;
        parts.push(i18n_msg(
            "OpenAI 翻譯／AI 模型 {0} 可用 ({1}ms)",
            &[cfg.openai_model.clone(), ms.to_string()],
        ));
        warnings.extend(deprecation_warning(&cfg.openai_model));
    }
    if use_asr {
        check(&cfg.openai_asr_model)?;
        // Half a second of silence: enough to prove the model and endpoint accept audio.
        let silence = crate::audio::dsp::encode_wav_16k_mono(&vec![0i16; 8_000]);
        transcribe_wav(http, &base, key, &cfg.openai_asr_model, &silence, "auto", "").await?;
        parts.push(i18n_msg("OpenAI 語音辨識模型 {0} 可用", &[cfg.openai_asr_model.clone()]));
        warnings.extend(deprecation_warning(&cfg.openai_asr_model));
    }
    if use_tts {
        check(&cfg.openai_tts_model)?;
        synthesize_tts(http, &base, key, &cfg.openai_tts_model, &cfg.openai_tts_voice, "OK").await?;
        parts.push(i18n_msg(
            "OpenAI 語音合成模型 {0} 可用",
            &[cfg.openai_tts_model.clone()],
        ));
        warnings.extend(deprecation_warning(&cfg.openai_tts_model));
    }
    parts.extend(warnings);
    Ok(join_messages(parts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_ollama_base() {
        assert_eq!(normalize_ollama_base("http://127.0.0.1:11434"), "http://127.0.0.1:11434/v1");
        assert_eq!(normalize_ollama_base("http://127.0.0.1:11434/v1/"), "http://127.0.0.1:11434/v1");
        assert_eq!(normalize_ollama_base(""), "http://127.0.0.1:11434/v1");
    }

    #[test]
    fn test_deprecation_warning_matches_longest_prefix() {
        let w = deprecation_warning("gpt-4o-mini").unwrap();
        assert!(w.contains("gpt-6-luna"));
        assert!(deprecation_warning("gpt-4o-mini-tts").unwrap().contains("Realtime"));
        assert!(deprecation_warning("whisper-1").unwrap().contains("gpt-transcribe"));
        assert!(deprecation_warning("gpt-6-luna").is_none());
        assert!(deprecation_warning("gpt-transcribe").is_none());
        assert!(deprecation_warning("qwen2.5:7b").is_none());
    }

    #[test]
    fn test_chat_body_params() {
        let b = chat_body("gpt-6-luna", Some("sys"), "hi", true);
        assert_eq!(b["reasoning_effort"], "none");
        assert_eq!(b["messages"].as_array().unwrap().len(), 2);
        let o = chat_body("qwen2.5:7b", None, "hi", false);
        assert!(o.get("reasoning_effort").is_none());
        assert_eq!(o["stream"], false);
    }

    #[test]
    fn test_model_listed_accepts_latest_tag() {
        let list = vec!["qwen2.5:7b".to_string(), "llama3:latest".to_string()];
        assert!(model_listed(&list, "qwen2.5:7b"));
        assert!(model_listed(&list, "llama3"));
        assert!(!model_listed(&list, "qwen2.5"));
    }

    #[test]
    fn test_transcription_prompt_uses_canonical_terms() {
        let p = transcription_prompt("Veloce\nRuruki=Rorelief|Ruraleaf");
        assert!(p.contains("Veloce") && p.contains("Ruruki") && !p.contains("Rorelief"));
        assert!(transcription_prompt("").is_empty());
    }
}
