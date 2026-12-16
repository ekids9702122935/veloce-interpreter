pub mod cartesia;
pub mod assemblyai;
pub mod deepgram;
pub mod elevenlabs;
pub mod gemini;
pub mod gemini_live;
pub mod openai_compat;
pub mod tts_stream;

use anyhow::{anyhow, Result};
use tokio::sync::mpsc;

use crate::protocol::{EngineConfig, MeetingReviewReport, RagSnippet, TranscriptEntry};

#[derive(Debug, Clone)]
pub struct AsrTranslateResult {
    pub original: String,
    pub translated: String,
    pub is_speech: bool,
    pub is_complete: bool,
}

#[derive(Debug, Clone)]
pub struct SpeakerTurn {
    pub speaker_label: String,
    pub original: String,
    pub translated: String,
    pub is_complete: bool,
}

#[derive(Debug, Clone)]
pub struct TtsAudio {
    pub pcm16: Vec<i16>,
    pub sample_rate: u32,
}

#[derive(Debug, Clone)]
pub struct StreamingAsrEvent {
    pub text: String,
    pub is_delta: bool,
    pub is_final: bool,
    pub speech_final: bool,
    pub speaker_label: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub async fn stream_transcribe_and_translate_segment<F>(
    http: &reqwest::Client,
    cfg: &EngineConfig,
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
    on_update: F,
) -> Result<Vec<SpeakerTurn>>
where
    F: FnMut(Vec<SpeakerTurn>) + Send,
{
    crate::usage::record(
        if cfg.asr_provider == "gemini_live" { "gemini" } else { cfg.asr_provider.as_str() },
        "audio_sec",
        crate::usage::pcm16k_seconds(wav_bytes.len().saturating_sub(44)),
    );
    match cfg.asr_provider.as_str() {
        "gemini" | "gemini_live" => {
            if cfg.gemini_api_key.trim().is_empty() {
                return Err(anyhow!("Gemini API key is not configured"));
            }
            gemini::stream_transcribe_and_translate(
                http,
                &cfg.gemini_api_key,
                &cfg.gemini_model,
                wav_bytes,
                source_lang,
                target_lang,
                speaker_role,
                default_tag,
                roster_hint,
                pitch_hz,
                previous_fragment,
                recent_context,
                is_interim_mode,
                multi_speaker_enabled,
                on_update,
            )
            .await
        }
        "openai" => {
            let _ = on_update;
            let res = transcribe_and_translate_segment(
                http,
                cfg,
                wav_bytes,
                source_lang,
                target_lang,
                speaker_role,
                previous_fragment,
            )
            .await?;
            if !res.is_speech || res.original.is_empty() {
                return Ok(Vec::new());
            }
            Ok(vec![SpeakerTurn {
                speaker_label: default_tag.to_string(),
                original: res.original,
                translated: res.translated,
                is_complete: res.is_complete,
            }])
        }
        other => Err(anyhow!(
            "Segment ASR fallback does not handle provider '{other}' (use Deepgram WebSocket stream)"
        )),
    }
}

pub async fn transcribe_and_translate_segment(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    wav_bytes: &[u8],
    source_lang: &str,
    target_lang: &str,
    speaker_label: &str,
    previous_fragment: Option<&str>,
) -> Result<AsrTranslateResult> {
    match cfg.asr_provider.as_str() {
        "gemini" | "gemini_live" => {
            if cfg.gemini_api_key.trim().is_empty() {
                return Err(anyhow!("Gemini API key is not configured"));
            }
            gemini::transcribe_and_translate(
                http,
                &cfg.gemini_api_key,
                &cfg.gemini_model,
                wav_bytes,
                source_lang,
                target_lang,
                speaker_label,
                previous_fragment,
            )
            .await
        }
        "openai" => {
            if cfg.openai_api_key.trim().is_empty() {
                return Err(anyhow!("OpenAI API key is not configured"));
            }
            let text = openai_compat::transcribe_wav(
                http,
                &cfg.openai_base_url,
                &cfg.openai_api_key,
                &cfg.openai_asr_model,
                wav_bytes,
                source_lang,
                &cfg.user_glossary,
            )
            .await?;
            if text.trim().is_empty() {
                return Ok(AsrTranslateResult {
                    original: String::new(),
                    translated: String::new(),
                    is_speech: false,
                    is_complete: true,
                });
            }
            let combined = match previous_fragment {
                Some(prev) if !prev.trim().is_empty() => format!("{} {}", prev.trim(), text.trim()),
                _ => text,
            };
            let is_complete = !looks_incomplete(&combined);
            let translated =
                translate_text(http, cfg, &combined, source_lang, target_lang).await?;
            Ok(AsrTranslateResult {
                original: combined,
                translated,
                is_speech: true,
                is_complete,
            })
        }
        other => Err(anyhow!(
            "Segment ASR fallback does not handle provider '{other}' (use Deepgram WebSocket stream)"
        )),
    }
}

pub async fn translate_text(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    text: &str,
    source_lang: &str,
    target_lang: &str,
) -> Result<String> {
    if text.trim().is_empty() {
        return Ok(String::new());
    }
    let sys = format!(
        "You are a simultaneous meeting interpreter. Translate the user's utterance from {source_lang} into natural, concise {target_lang}. Output ONLY the translated text without quotes, explanations, or notes."
    );
    let mut out = String::new();
    stream_chat(http, cfg, &sys, text, |delta| {
        out.push_str(&delta);
    })
    .await?;
    Ok(out.trim().to_string())
}

#[allow(dead_code)]
pub async fn stream_translate_text<F>(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    text: &str,
    source_lang: &str,
    target_lang: &str,
    recent_context: &str,
    on_partial: F,
) -> Result<String>
where
    F: FnMut(&str) + Send,
{
    stream_translate_text_with_options(
        http,
        cfg,
        text,
        source_lang,
        target_lang,
        recent_context,
        None,
        "",
        false,
        on_partial,
    )
    .await
}

pub fn clean_translation_output(raw: &str) -> String {
    let mut s = raw
        .trim()
        .replace("<speech>", "")
        .replace("</speech>", "")
        .replace("<translation>", "")
        .replace("</translation>", "")
        .replace('`', "");
    s = s.trim().to_string();
    for prefix in ["翻譯：", "譯文：", "Translation:", "Translated:"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
        }
    }
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim().to_string();
    }
    s
}

#[allow(clippy::too_many_arguments)]
pub async fn stream_translate_text_with_options<F>(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    text: &str,
    source_lang: &str,
    target_lang: &str,
    recent_context: &str,
    _draft_prefix: Option<&str>,
    glossary_hint: &str,
    final_pass: bool,
    mut on_partial: F,
) -> Result<String>
where
    F: FnMut(&str) + Send,
{
    let clean_src = text.trim();
    if clean_src.is_empty() {
        return Ok(String::new());
    }

    let mut sys = format!(
        "You are an expert simultaneous conference interpreter translating live spoken {source_lang} into natural, accurate, idiomatic {target_lang}. \
Strict rules:\n\
1. Translate ONLY the utterance inside <speech>...</speech>. Output ONLY the {target_lang} translation.\n\
2. NEVER output quotes, bullets, asterisks, markdown, parentheses notes, or English explanations.\n\
3. Silently correct obvious speech-to-text homophone errors (e.g. 'in no books' -> notebooks, lowercase brand names like 'notion' -> Notion). Terms in <glossary> are the speaker's correct spellings: if a word in the speech sounds like a glossary term, use the glossary term (keep it in its original spelling).\n\
4. Use <prior_context> and <glossary> strictly as background reference; NEVER translate or repeat <prior_context>.\n\
5. NEVER complete, extend, or guess. If the speech stops mid-sentence, translate only what was actually said and stop at the same point; do not invent an ending or any content that is not in <speech>.\n\
6. If a part is garbled or you cannot tell what was said, write （聽不清） for that part instead of guessing; if the whole speech is unintelligible, output only （聽不清）."
    );
    if final_pass {
        sys.push_str(
            "\n7. This is the FINAL pass over a finished sentence: <prior_context> holds the previous sentences from the same conversation, so use it to resolve pronouns, product names and terminology consistently. Be faithful and precise rather than fast.",
        );
    }

    let ctx_cap = if final_pass { 360 } else { 180 };
    let mut user_payload = String::with_capacity(clean_src.len() + 520);
    if !glossary_hint.trim().is_empty() {
        let short_g: String = glossary_hint.chars().take(480).collect();
        user_payload.push_str("<glossary>");
        user_payload.push_str(&short_g);
        user_payload.push_str("</glossary>\n");
    }
    if !recent_context.trim().is_empty() {
        let short_ctx: String = recent_context.chars().take(ctx_cap).collect();
        user_payload.push_str("<prior_context>");
        user_payload.push_str(&short_ctx);
        user_payload.push_str("</prior_context>\n");
    }
    user_payload.push_str("<speech>");
    user_payload.push_str(clean_src);
    user_payload.push_str("</speech>");

    if cfg.llm_provider == "gemini" && !cfg.gemini_api_key.trim().is_empty() {
        crate::usage::record("gemini", "llm_in_chars", (sys.chars().count() + user_payload.chars().count()) as f64);
        let primary = if cfg.gemini_model.trim().is_empty() {
            "gemini-2.5-flash"
        } else {
            cfg.gemini_model.trim()
        };
        // Resilient fallback chain across distinct per-model quota buckets so HTTP 429 never drops a sentence!
        let fallbacks: [&str; 3] = [primary, "gemini-2.5-flash", "gemini-2.0-flash"];
        let mut tried: Vec<&str> = Vec::with_capacity(3);
        let mut last_err = None;

        for candidate in fallbacks {
            if tried.contains(&candidate) {
                continue;
            }
            tried.push(candidate);
            let mut acc = String::new();
            let res = gemini::stream_chat_with_budget(
                http,
                &cfg.gemini_api_key,
                candidate,
                &sys,
                &user_payload,
                0.1,
                // Models without a disable-thinking switch (e.g. gemini-3.x) spend output tokens on hidden
                // reasoning; a tight cap would cut the translation off (finishReason MAX_TOKENS).
                Some(if candidate.contains("2.5") || candidate.contains("2.0") { 512 } else { 4096 }),
                |delta| {
                    acc.push_str(&delta);
                    let cleaned = clean_translation_output(&acc);
                    if !cleaned.is_empty() {
                        on_partial(&cleaned);
                    }
                },
            )
            .await;

            match res {
                Ok(()) => {
                    let final_clean = clean_translation_output(&acc);
                    if !final_clean.is_empty() {
                        crate::usage::record("gemini", "llm_out_chars", final_clean.chars().count() as f64);
                        return Ok(final_clean);
                    }
                }
                Err(e) => {
                    tracing::warn!("Gemini translate ({candidate}) error, trying fallback: {e}");
                    last_err = Some(e);
                    tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                }
            }
        }
        return Err(last_err.unwrap_or_else(|| anyhow!("Gemini translation returned empty output")));
    }

    let mut acc = String::new();
    stream_chat(http, cfg, &sys, &user_payload, |delta| {
        acc.push_str(&delta);
        let cleaned = clean_translation_output(&acc);
        if !cleaned.is_empty() {
            on_partial(&cleaned);
        }
    })
    .await?;
    Ok(clean_translation_output(&acc))
}

pub async fn stream_chat<F>(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    system_prompt: &str,
    user_prompt: &str,
    mut on_delta: F,
) -> Result<()>
where
    F: FnMut(String) + Send,
{
    crate::usage::record(
        cfg.llm_provider.as_str(),
        "llm_in_chars",
        (system_prompt.chars().count() + user_prompt.chars().count()) as f64,
    );
    let usage_provider = cfg.llm_provider.clone();
    let on_delta = move |d: String| {
        crate::usage::record(&usage_provider, "llm_out_chars", d.chars().count() as f64);
        on_delta(d)
    };
    match cfg.llm_provider.as_str() {
        "gemini" => {
            if cfg.gemini_api_key.trim().is_empty() {
                return Err(anyhow!("Gemini API key is not configured"));
            }
            gemini::stream_chat(
                http,
                &cfg.gemini_api_key,
                &cfg.gemini_model,
                system_prompt,
                user_prompt,
                on_delta,
            )
            .await
        }
        "openai" => {
            if cfg.openai_api_key.trim().is_empty() {
                return Err(anyhow!("OpenAI API key is not configured"));
            }
            openai_compat::stream_chat(
                http,
                &cfg.openai_base_url,
                &cfg.openai_api_key,
                &cfg.openai_model,
                system_prompt,
                user_prompt,
                on_delta,
            )
            .await
        }
        "groq" => {
            if cfg.groq_api_key.trim().is_empty() {
                return Err(anyhow!("Groq API key is not configured"));
            }
            openai_compat::stream_chat(
                http,
                "https://api.groq.com/openai/v1",
                &cfg.groq_api_key,
                &cfg.groq_model,
                system_prompt,
                user_prompt,
                on_delta,
            )
            .await
        }
        "ollama" => {
            openai_compat::stream_chat(
                http,
                &openai_compat::normalize_ollama_base(&cfg.ollama_base_url),
                "ollama",
                &cfg.ollama_model,
                system_prompt,
                user_prompt,
                on_delta,
            )
            .await
        }
        other => {
            let _ = on_delta;
            Err(anyhow!("Unsupported LLM provider: {other}"))
        }
    }
}

#[allow(dead_code)]
pub async fn synthesize_tts(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    text: &str,
    target_lang: &str,
) -> Result<TtsAudio> {
    if text.trim().is_empty() {
        return Ok(TtsAudio {
            pcm16: Vec::new(),
            sample_rate: 24_000,
        });
    }
    crate::usage::record(cfg.tts_provider.as_str(), "tts_chars", text.chars().count() as f64);
    match cfg.tts_provider.as_str() {
        "gemini" => {
            if cfg.gemini_api_key.trim().is_empty() {
                return Err(anyhow!("Gemini API key is not configured"));
            }
            gemini::synthesize_tts(
                http,
                &cfg.gemini_api_key,
                &cfg.gemini_tts_model,
                &cfg.gemini_voice,
                text,
                target_lang,
            )
            .await
        }
        "cartesia" => {
            if cfg.cartesia_api_key.trim().is_empty() {
                return Err(anyhow!("Cartesia API key is not configured"));
            }
            cartesia::synthesize_tts(
                http,
                &cfg.cartesia_api_key,
                &cfg.cartesia_voice_id,
                text,
                target_lang,
            )
            .await
        }
        "openai" => {
            if cfg.openai_api_key.trim().is_empty() {
                return Err(anyhow!("OpenAI API key is not configured"));
            }
            openai_compat::synthesize_tts(
                http,
                &cfg.openai_base_url,
                &cfg.openai_api_key,
                &cfg.openai_tts_model,
                &cfg.openai_tts_voice,
                text,
            )
            .await
        }
        other => Err(anyhow!("Unsupported TTS provider: {other}")),
    }
}

pub async fn test_provider(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    provider: &str,
) -> (bool, String) {
    let res = match provider {
        "gemini" => gemini::test_connection(http, &cfg.gemini_api_key, &cfg.gemini_model).await,
        "deepgram" => deepgram::test_connection(http, &cfg.deepgram_api_key).await,
        "assemblyai" => assemblyai::test_connection(http, &cfg.assemblyai_api_key).await,
        "openai" => openai_compat::test_openai(http, cfg).await,
        "groq" => {
            openai_compat::test_chat_provider(
                http,
                "https://api.groq.com/openai/v1",
                &cfg.groq_api_key,
                &cfg.groq_model,
                "Groq",
                false,
            )
            .await
        }
        "ollama" => {
            openai_compat::test_chat_provider(
                http,
                &cfg.ollama_base_url,
                "ollama",
                &cfg.ollama_model,
                "Ollama",
                true,
            )
            .await
        }
        "cartesia" => cartesia::test_connection(http, &cfg.cartesia_api_key).await,
        "elevenlabs" => elevenlabs::test_connection(http, &cfg.elevenlabs_api_key).await,
        other => Err(anyhow!("Unknown provider: {other}")),
    };
    match res {
        Ok(msg) => (true, msg),
        Err(e) => (false, e.to_string()),
    }
}

pub fn stance_instruction(stance: Option<&str>) -> &'static str {
    match stance {
        Some("agree") => "Stance: AGREE & BUILD. Warmly endorse the point, confirm alignment, and add one concrete supporting insight.",
        Some("disagree") => "Stance: TACTFULLY PUSH BACK. Acknowledge their goal respectfully, then raise the key risk, trade-off, or alternative concisely.",
        Some("clarify") => "Stance: CLARIFY SCOPE. Confirm assumptions and ask one sharp clarifying question to remove ambiguity.",
        Some("followup") => "Stance: STRATEGIC FOLLOW-UP. Ask a crisp follow-up question uncovering timeline, ownership, metrics, or edge cases.",
        Some("buy_time") => "Stance: BUY THINKING TIME GRACEFULLY. Acknowledge the great question naturally, frame how you're approaching it in 1 calm bridge sentence, and pivot into a structured answer.",
        Some("example") => "Stance: CONCRETE CASE / METRIC EXAMPLE. Ground your response in a specific real-world project example, architecture trade-off, or measurable outcome (prioritize RAG facts if available).",
        _ => "Stance: SHARP & CONFIDENT. Give the most natural, high-impact spoken response suited to this exact moment.",
    }
}

/// Fast bilingual semantic intent detector so questions, objections, and action items
/// are flagged in 0ms even when ASR omits trailing question marks.
pub fn detect_utterance_intent(original: &str, translated: &str) -> Option<String> {
    let orig = original.trim();
    let trans = translated.trim();
    if orig.is_empty() && trans.is_empty() {
        return None;
    }

    if orig.ends_with('?')
        || orig.ends_with('？')
        || trans.ends_with('?')
        || trans.ends_with('？')
        || orig.contains('?')
        || trans.contains('？')
    {
        return Some("question".to_string());
    }

    let lower = orig.to_lowercase();

    // Direct & indirect interview/meeting prompts without '?'
    let en_question_prefixes = [
        "what ",
        "what's ",
        "how ",
        "how's ",
        "why ",
        "when ",
        "where ",
        "who ",
        "which ",
        "can you ",
        "could you ",
        "would you ",
        "will you ",
        "do you ",
        "did you ",
        "have you ",
        "are you ",
        "are we ",
        "should we ",
        "is there ",
        "tell me about ",
        "walk me through ",
        "talk me through ",
        "explain how ",
        "share your ",
        "help me understand ",
    ];
    let en_question_phrases = [
        "what do you think",
        "what's your take",
        "how would you",
        "how did you",
        "can you walk",
        "could you share",
        "could you explain",
        "tell us about",
        "any thoughts on",
        "your experience with",
    ];
    let zh_question_markers = [
        "請問",
        "能不能分享",
        "可以說明",
        "可以分享",
        "你覺得",
        "您覺得",
        "怎麼看",
        "如何處理",
        "怎麼解決",
        "有沒有經驗",
        "能否介紹",
        "嗎",
        "呢",
    ];

    if en_question_prefixes.iter().any(|p| lower.starts_with(p))
        || en_question_phrases.iter().any(|p| lower.contains(p))
        || zh_question_markers
            .iter()
            .any(|m| orig.contains(m) || trans.contains(m))
    {
        return Some("question".to_string());
    }

    let objection_markers_en = [
        "concerned about",
        "worried about",
        "not sure if",
        "not convinced",
        "push back",
        "bottleneck",
        "biggest risk",
        "won't scale",
        "too tight",
        "pushback",
    ];
    let objection_markers_zh = ["擔心", "顧慮", "風險", "恐怕來不及", "不太確定", "瓶頸"];
    if objection_markers_en.iter().any(|m| lower.contains(m))
        || objection_markers_zh
            .iter()
            .any(|m| orig.contains(m) || trans.contains(m))
    {
        return Some("objection".to_string());
    }

    let action_markers_en = [
        "action item",
        "follow up",
        "send over",
        "by friday",
        "by tomorrow",
        "next step is",
        "please share",
        "let's schedule",
    ];
    let action_markers_zh = ["待辦", "會後提供", "會後整理", "麻煩你", "下一步請"];
    if action_markers_en.iter().any(|m| lower.contains(m))
        || action_markers_zh
            .iter()
            .any(|m| orig.contains(m) || trans.contains(m))
    {
        return Some("action".to_string());
    }

    None
}

/// Extracts domain terminology, acronyms, and proper nouns (e.g. Kubernetes, Q3, GraphQL, SLA)
/// so live translation & summary stay terminology-consistent throughout a session.
/// Merges the user's own glossary (newline / comma separated) with auto-extracted terms.
/// User terms come first so they are never the ones truncated by a prompt length cap.
pub fn merge_glossaries(user_glossary: &str, auto_hint: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let user_terms: Vec<String> = parse_glossary(user_glossary)
        .into_iter()
        .map(|e| e.canonical)
        .collect();
    let auto_terms: Vec<String> = auto_hint
        .split(|c| matches!(c, '\n' | '\r' | ',' | '，' | '、' | ';' | '；'))
        .map(|s| s.trim().to_string())
        .collect();
    for t in user_terms.into_iter().chain(auto_terms) {
        if t.is_empty() || out.iter().any(|e| e.eq_ignore_ascii_case(&t)) {
            continue;
        }
        out.push(t);
    }
    out.join(", ")
}

/// One glossary entry: the correct spelling plus optional "heard as" spellings that get replaced after recognition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlossaryEntry {
    pub canonical: String,
    pub aliases: Vec<String>,
}

/// Parses the user glossary. One entry per line (commas also separate plain terms):
///   `Ruruki`                      -> a term to prefer
///   `Ruruki=Robert Lee|Ruraleaf`  -> also rewrite those misheard spellings to `Ruruki`
pub fn parse_glossary(glossary: &str) -> Vec<GlossaryEntry> {
    let mut out: Vec<GlossaryEntry> = Vec::new();
    for line in glossary.lines() {
        let pieces: Vec<&str> = if line.contains('=') {
            vec![line]
        } else {
            line.split(|c| matches!(c, ',' | '，' | '、' | ';' | '；')).collect()
        };
        for piece in pieces {
            let (canon, aliases) = match piece.split_once('=') {
                Some((c, a)) => (
                    c.trim(),
                    a.split('|').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>(),
                ),
                None => (piece.trim(), Vec::new()),
            };
            if canon.is_empty() {
                continue;
            }
            if let Some(existing) = out.iter_mut().find(|e| e.canonical.eq_ignore_ascii_case(canon)) {
                existing.aliases.extend(aliases);
            } else {
                out.push(GlossaryEntry { canonical: canon.to_string(), aliases });
            }
        }
    }
    out
}

/// Replaces misheard spellings with the glossary's canonical term (case-insensitive, whole words for Latin text).
pub fn apply_glossary_aliases(text: &str, entries: &[GlossaryEntry]) -> String {
    let mut current = text.to_string();
    for entry in entries {
        for alias in &entry.aliases {
            current = replace_alias(&current, alias, &entry.canonical);
        }
    }
    current
}

fn replace_alias(text: &str, alias: &str, canonical: &str) -> String {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let t: Vec<char> = text.chars().collect();
    let tl: Vec<char> = t.iter().copied().map(lower).collect();
    let a: Vec<char> = alias.chars().map(lower).collect();
    if a.is_empty() || t.len() < a.len() {
        return text.to_string();
    }
    let latin_edge = |c: char| c.is_ascii_alphanumeric();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < t.len() {
        if i + a.len() <= t.len() && tl[i..i + a.len()] == a[..] {
            let before_ok = i == 0 || !(latin_edge(a[0]) && latin_edge(t[i - 1]));
            let end = i + a.len();
            let after_ok = end == t.len() || !(latin_edge(a[a.len() - 1]) && latin_edge(t[end]));
            if before_ok && after_ok {
                out.push_str(canonical);
                i = end;
                continue;
            }
        }
        out.push(t[i]);
        i += 1;
    }
    out
}

pub fn extract_glossary_terms(text: &str) -> Vec<String> {
    const COMMON_STOP: &[&str] = &[
        "The", "This", "That", "These", "Those", "What", "When", "Where", "Which", "Who", "Why",
        "How", "Can", "Could", "Would", "Should", "Will", "Let", "Lets", "Yes", "Yeah", "Okay",
        "Well", "So", "And", "But", "For", "With", "From", "Into", "About", "Thanks", "Thank",
        "Hello", "Welcome", "Good", "Great", "Right", "Sure", "Actually", "Basically", "Maybe",
        "Today", "Tomorrow", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Remote",
        "User", "Speaker", "Just", "Also", "Then", "There", "Here", "They", "We", "You", "Our",
    ];

    let mut found = Vec::new();
    for (idx, raw_tok) in text.split_whitespace().enumerate() {
        let tok = raw_tok.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_');
        if tok.len() < 2 || tok.len() > 28 {
            continue;
        }
        if tok.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let upper_count = tok.chars().filter(|c| c.is_ascii_uppercase()).count();
        let has_digit = tok.chars().any(|c| c.is_ascii_digit());
        let is_acronym = upper_count >= 2 && tok.len() <= 10;
        let is_camel_or_tech = upper_count >= 1 && (tok.chars().skip(1).any(|c| c.is_ascii_uppercase()) || has_digit);
        let is_mid_sentence_proper = idx > 0
            && tok.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false)
            && tok.len() >= 4
            && !COMMON_STOP.iter().any(|&s| s.eq_ignore_ascii_case(tok));

        if (is_acronym || is_camel_or_tech || is_mid_sentence_proper)
            && !COMMON_STOP.iter().any(|&s| s.eq_ignore_ascii_case(tok))
            && !found.iter().any(|existing: &String| existing.eq_ignore_ascii_case(tok))
        {
            found.push(tok.to_string());
        }
    }
    found
}

pub async fn generate_incremental_summary(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    previous_summary: &str,
    recent_entries: &[TranscriptEntry],
    glossary: &[String],
) -> Result<String> {
    if recent_entries.is_empty() {
        return Ok(previous_summary.to_string());
    }
    let dialogue = recent_entries
        .iter()
        .map(|e| {
            let who = if e.speaker == "remote" {
                format!("講者 {}", e.speaker_label.as_deref().unwrap_or("A"))
            } else {
                "我方".to_string()
            };
            format!("[{who}] {} ({})", e.original, e.translated)
        })
        .collect::<Vec<_>>()
        .join("\n");

    let glossary_line = if glossary.is_empty() {
        String::new()
    } else {
        format!("\nKey Terms: {}", glossary.join(", "))
    };

    let sys = "你是極速即時會議摘要助手。請根據「先前摘要」與「最新對話」增量更新重點，使用繁體中文輸出以下三個精簡區塊（每點一短行，最新且最重要的放最上面，總長度控制在 10 行內）：\n\
### 📌 目前核心重點\n- ...\n\
### ✅ 已達成共識 / 決議\n- ...（若無寫「尚在討論中」）\n\
### ⚡ 待回應問題 / 下一步行動\n- ...";

    let usr = if previous_summary.trim().is_empty() {
        format!("## 最新對話{glossary_line}\n{dialogue}")
    } else {
        format!(
            "## 先前摘要\n{previous_summary}\n\n## 最新新增對話{glossary_line}\n{dialogue}"
        )
    };

    let mut out = String::new();
    stream_chat(http, cfg, sys, &usr, |d| {
        out.push_str(&d);
    })
    .await?;
    Ok(out.trim().to_string())
}

#[allow(clippy::too_many_arguments)]
pub async fn run_copilot_stream(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    mode: &str,
    action: &str,
    stance: Option<&str>,
    target_utterance: Option<&str>,
    history: &[TranscriptEntry],
    rag_context: &[RagSnippet],
    custom_question: Option<&str>,
    rolling_summary: Option<&str>,
    tx: mpsc::UnboundedSender<String>,
) -> Result<()> {
    let mut context_lines = Vec::new();
    for entry in history.iter().rev().take(20).rev() {
        let who = if entry.speaker == "remote" {
            format!("Remote {}", entry.speaker_label.as_deref().unwrap_or("A"))
        } else {
            "Me(User)".to_string()
        };
        context_lines.push(format!("[{who}] {} ({})", entry.original, entry.translated));
    }
    let transcript_block = if context_lines.is_empty() {
        "(No recent transcript yet)".to_string()
    } else {
        context_lines.join("\n")
    };

    let rag_block = if rag_context.is_empty() {
        "(No personal documents attached)".to_string()
    } else {
        rag_context
            .iter()
            .map(|r| format!("- [{}] {}", r.document_name, r.content))
            .collect::<Vec<_>>()
            .join("\n")
    };

    let stance_guide = stance_instruction(stance);
    let role_label = if mode == "interview" {
        "technical interview candidate"
    } else {
        "cross-border meeting participant"
    };

    let summary_block = match rolling_summary {
        Some(s) if !s.trim().is_empty() => format!("## Rolling Meeting Summary\n{}\n\n", s.trim()),
        _ => String::new(),
    };

    let (system_prompt, user_prompt) = match action {
        "translate" => {
            let sys = format!(
                "You are a bilingual executive speechwriter helping a {role_label} express their thought in natural, idiomatic spoken {} (target language). \
Output ONLY these four tagged sections in exact order so key points render in <300ms (no markdown headers, no code fences):\n\
[POINTS]\n- 2 to 3 ultra-short Traditional Chinese key talking-point anchors (max 10 chars each)\n\
[EN]\n1 to 2 natural, confident spoken sentences ready to read aloud verbatim in {} (no quotes).\n\
[ZH]\nOne concise Traditional Chinese line confirming tone & meaning.\n\
[NEXT]\n- Alternative phrasing or follow-up question (Traditional Chinese tip + English phrase)",
                cfg.outgoing_target_lang, cfg.outgoing_target_lang
            );
            let usr = format!(
                "{summary_block}## Recent Context\n{transcript_block}\n\n## User's Intended Message (translate & polish for live speech)\n{}\n\n## Tone / Stance\n{stance_guide}",
                custom_question.unwrap_or("(Respond naturally to the latest topic)")
            );
            (sys, usr)
        }
        "summary" => {
            let sys = "You are a crisp real-time meeting assistant. Summarize the live conversation so far in Traditional Chinese using concise structured bullets:\n\
### 📌 目前核心重點\n- 2-4 crisp bullets\n\
### ✅ 已達成共識 / 決議\n- bullets (or '尚在討論中')\n\
### ⚡ 待回應問題 / 下一步行動\n- 1-3 actionable items"
                .to_string();
            let usr = format!(
                "{summary_block}## Live Meeting Transcript\n{transcript_block}\n\n## Reference Knowledge\n{rag_block}"
            );
            (sys, usr)
        }
        "ask" => {
            let sys = format!(
                "You are an intelligent real-time {role_label} advisor. Answer the user's question directly and concisely in Traditional Chinese (with ready-to-use spoken {} phrases in quotes where helpful), grounded in the live transcript, rolling summary, and personal/project RAG documents.",
                cfg.outgoing_target_lang
            );
            let usr = format!(
                "{summary_block}## Live Transcript\n{transcript_block}\n\n## Personal/Project Knowledge (RAG)\n{rag_block}\n\n## User Question\n{}",
                custom_question.unwrap_or("What should I focus on or clarify right now?")
            );
            (sys, usr)
        }
        _ => {
            let sys = format!(
                "You are a real-time reply assistant helping a {role_label}. Generate an immediate, high-impact spoken response in {} grounded in the transcript and RAG context. \
Output ONLY these four tagged sections in exact order so the user sees instant bullet anchors first, then the verbatim spoken script (no markdown headers, no surrounding quotes):\n\
[POINTS]\n- 3 ultra-crisp Traditional Chinese talking-point anchors (4-10 chars each, e.g. '- 肯定延遲顧慮')\n\
[EN]\n1 to 2 natural, punchy, confident spoken sentences in {} ready to read aloud immediately.\n\
[ZH]\nOne crisp Traditional Chinese translation of your suggested script.\n\
[NEXT]\n- Follow-up angle 1 (short Chinese cue + English phrase)\n- Follow-up angle 2 (proactive question to ask back)",
                cfg.outgoing_target_lang, cfg.outgoing_target_lang
            );
            let target_block = target_utterance
                .map(|t| format!("\n\n## Specific Utterance Being Replied To\n{t}"))
                .unwrap_or_default();
            let usr = format!(
                "{summary_block}## Live Transcript\n{transcript_block}{target_block}\n\n## Relevant Personal/Project Knowledge (RAG)\n{rag_block}\n\n## Stance & Guidance\n{stance_guide}\n\n## Extra Focus / Note\n{}",
                custom_question.unwrap_or("Respond directly and naturally to the latest point from Remote.")
            );
            (sys, usr)
        }
    };

    stream_chat(http, cfg, &system_prompt, &user_prompt, move |delta| {
        let _ = tx.send(delta);
    })
    .await
}

pub async fn generate_meeting_review(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    utterances: &[TranscriptEntry],
    mode: &str,
    report_lang: &str,
) -> Result<MeetingReviewReport> {
    let lang = if report_lang.trim().is_empty() { "Traditional Chinese" } else { report_lang.trim() };
    if utterances.is_empty() {
        return Err(anyhow!("No utterances found for this meeting"));
    }
    let interview = mode != "meeting";
    let has_user_lines = utterances.iter().any(|u| u.speaker != "remote");
    let transcript_block = utterances
        .iter()
        .map(|u| {
            let role = if u.speaker == "remote" {
                match u.speaker_label.as_deref() {
                    None | Some("") => "Remote".to_string(),
                    Some(l) => format!("Remote {l}"),
                }
            } else {
                "User".to_string()
            };
            format!("[{role}] {}", u.original)
        })
        .collect::<Vec<_>>()
        .join("\n");

    let system_prompt = if interview {
        let review_rule = if has_user_lines {
            "Focus speaking_review on up to 12 substantive lines that start with [User] ONLY. Never review [Remote] lines."
        } else {
            "The transcript has no [User] lines, so speaking_review MUST be an empty array []."
        };
        format!(
            "You are a senior bilingual meeting analyst and English speaking coach. \
Analyze the transcript and return ONLY valid JSON matching this schema:\n\
{{\n\
  \"summary_zh\": \"executive summary written in {lang}\",\n\
  \"summary_en\": \"English executive summary\",\n\
  \"action_items\": [\"item 1\", \"item 2\"],\n\
  \"speaking_review\": [\n\
    {{\n\
      \"original\": \"exact sentence spoken by [User]\",\n\
      \"corrected\": \"grammatically corrected English version (or English translation if User spoke Chinese)\",\n\
      \"natural_business\": \"more idiomatic, polished workplace/interview English\",\n\
      \"explanation\": \"brief explanation written in {lang}\"\n\
    }}\n\
  ]\n\
}}\n\
{review_rule} Output raw JSON only, no markdown fences."
        )
    } else {
        format!(
        "You are a professional meeting secretary. Turn the transcript into meeting minutes. \
Use only what is actually said; never invent decisions, owners, deadlines or numbers. If something is not stated, omit it. \
Return ONLY valid JSON matching this schema (write all values in {lang}, keep names, product names and technical terms in their original spelling):\n\
{{\n\
  \"summary_zh\": \"3-5 sentence executive summary\",\n\
  \"summary_en\": \"the same summary in English\",\n\
  \"key_points\": [\"key discussion point\"],\n\
  \"decisions\": [\"decision that was made\"],\n\
  \"action_items\": [\"task - owner: X (only if stated) - due: Y (only if stated)\"],\n\
  \"open_questions\": [\"unresolved question or risk\"],\n\
  \"minutes_md\": \"structured minutes in Markdown: sections for topics, discussion points, decisions, action items and open questions, with headings written in {lang}; omit empty sections\"\n\
}}\n\
Do NOT include any speaking-correction or language-coaching content. Output raw JSON only, no markdown fences."
        )
    };

    let mut raw = String::new();
    stream_chat(http, cfg, &system_prompt, &transcript_block, |d| {
        raw.push_str(&d);
    })
    .await?;

    let cleaned = extract_json_object(&raw);
    let mut report: MeetingReviewReport = serde_json::from_str(cleaned)
        .map_err(|e| anyhow!("Failed to parse review JSON: {e}. Raw: {cleaned}"))?;
    if !interview || !has_user_lines {
        report.speaking_review.clear();
    }
    Ok(report)
}

pub fn extract_json_object(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if end >= start {
            return &trimmed[start..=end];
        }
    }
    trimmed
}

/// Heuristic check for mid-sentence pauses so fragments can be merged into complete sentences.
pub fn looks_incomplete(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    if t.ends_with(',')
        || t.ends_with('，')
        || t.ends_with('、')
        || t.ends_with("...")
        || t.ends_with("…")
        || t.ends_with('-')
        || t.ends_with(':')
        || t.ends_with('：')
    {
        return true;
    }
    if t.ends_with('.')
        || t.ends_with('。')
        || t.ends_with('?')
        || t.ends_with('？')
        || t.ends_with('!')
        || t.ends_with('！')
    {
        return false;
    }
    let lower = t.to_lowercase();
    let en_trailing_connectors = [
        " and", " but", " or", " so", " because", " that", " which", " who", " when", " while",
        " if", " to", " of", " in", " for", " with", " the", " a", " an", " my", " our", " your",
        " is", " are", " was", " were", " should", " will", " would", " can", " could", " must",
        " may", " might", " then", " also", " at", " on", " by", " from", " as", " than",
        " about", " just", " not",
    ];
    if en_trailing_connectors.iter().any(|suf| lower.ends_with(suf)) {
        return true;
    }
    let zh_trailing_connectors = [
        "因為", "所以", "但是", "不過", "而且", "然後", "如果", "當", "就是", "那個", "的", "了",
    ];
    if zh_trailing_connectors.iter().any(|suf| t.ends_with(suf)) {
        return true;
    }
    false
}

/// Detects when a new utterance begins like a dependent/continuation clause of the previous sentence.
pub fn starts_as_continuation(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    if let Some(first) = t.chars().next() {
        if first.is_ascii_lowercase() {
            return true;
        }
    }
    let lower = t.to_lowercase();
    let en_starters = [
        "and ", "but ", "or ", "so ", "because ", "which ", "that ", "although ", "though ",
        "while ", "however ", "also ", "then ", "plus ", "except ", "unless ", "to ", "for ",
    ];
    if en_starters.iter().any(|p| lower.starts_with(p)) {
        return true;
    }
    let zh_starters = [
        "因為", "所以", "但是", "不過", "而且", "然後", "或是", "或者", "另外", "同時", "也就是",
    ];
    zh_starters.iter().any(|p| t.starts_with(p))
}

pub async fn refine_coherent_merge(
    http: &reqwest::Client,
    cfg: &EngineConfig,
    prev_orig: &str,
    next_orig: &str,
    source_lang: &str,
    target_lang: &str,
) -> Result<(String, String)> {
    let sys = format!(
        "You merge two consecutive speech fragments ({source_lang}) from the same speaker into ONE fluent, natural sentence without repeating overlapping boundary words, and translate coherently into {target_lang}. Output ONLY:\ntranslated ||| merged_original"
    );
    let user = format!("Fragment 1: {prev_orig}\nFragment 2: {next_orig}");
    let mut out = String::new();
    stream_chat(http, cfg, &sys, &user, |d| {
        out.push_str(&d);
    })
    .await?;
    if let Some((trans, orig)) = out.trim().split_once("|||") {
        let t = trans.trim().to_string();
        let o = orig.trim().to_string();
        if !t.is_empty() && !o.is_empty() {
            return Ok((o, t));
        }
    }
    let combined = format!("{} {}", prev_orig.trim(), next_orig.trim());
    let trans = translate_text(http, cfg, &combined, source_lang, target_lang).await?;
    Ok((combined, trans))
}

#[cfg(test)]
mod tests {
    #[test]
    fn glossary_extraction_survives_cjk_tokens() {
        let _ = extract_glossary_terms("你好 世界 Hello 你的API 測試Veloce");
    }

    use super::*;

    #[test]
    fn test_looks_incomplete() {
        assert!(looks_incomplete("We built the pipeline because"));
        assert!(looks_incomplete("其實這個系統主要是，"));
        assert!(looks_incomplete("hold it for three seconds and it should"));
        assert!(!looks_incomplete("We built the pipeline in Rust."));
        assert!(!looks_incomplete("你今天過得怎麼樣？"));
    }

    #[test]
    fn test_starts_as_continuation() {
        assert!(starts_as_continuation("because we needed lower latency."));
        assert!(starts_as_continuation("And then we switched to Rust."));
        assert!(starts_as_continuation("所以我們才需要重新調整架構。"));
        assert!(!starts_as_continuation("Welcome everyone to the meeting."));
    }

    #[test]
    fn test_copilot_stance_instruction() {
        assert!(stance_instruction(Some("agree")).contains("AGREE"));
        assert!(stance_instruction(Some("disagree")).contains("PUSH BACK"));
        assert!(stance_instruction(Some("clarify")).contains("CLARIFY"));
        assert!(stance_instruction(Some("followup")).contains("FOLLOW-UP"));
        assert!(stance_instruction(Some("buy_time")).contains("BUY THINKING TIME"));
        assert!(stance_instruction(Some("example")).contains("CONCRETE CASE"));
        assert!(stance_instruction(None).contains("SHARP"));
    }

    #[test]
    fn test_detect_utterance_intent() {
        assert_eq!(
            detect_utterance_intent("Walk me through how you designed the Redis cache.", ""),
            Some("question".to_string())
        );
        assert_eq!(
            detect_utterance_intent("Could you share your thoughts on the Q3 timeline", ""),
            Some("question".to_string())
        );
        assert_eq!(
            detect_utterance_intent("I'm a bit concerned about the migration bottleneck.", ""),
            Some("objection".to_string())
        );
        assert_eq!(
            detect_utterance_intent("Let's follow up and send over the spec by Friday.", ""),
            Some("action".to_string())
        );
        assert_eq!(
            detect_utterance_intent("Sounds great, I agree with that direction.", "聽起來很棒。"),
            None
        );
    }

    #[test]
    fn test_glossary_aliases() {
        let entries = parse_glossary("Ruruki=Robert Lee|Ruraleaf\nVeloce, Notion");
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].aliases, vec!["Robert Lee", "Ruraleaf"]);
        assert_eq!(
            apply_glossary_aliases("With Robert Lee, the ruraleaf feature. Robert Leeds stays.", &entries),
            "With Ruruki, the Ruruki feature. Robert Leeds stays."
        );
        assert_eq!(merge_glossaries("Ruruki=Robert Lee\nVeloce", ""), "Ruruki, Veloce");
    }

    #[test]
    fn test_merge_glossaries() {
        let merged = merge_glossaries("Ruruki\nVeloce, notion", "Notion, Gemini");
        assert_eq!(merged, "Ruruki, Veloce, notion, Gemini");
        assert_eq!(merge_glossaries("", ""), "");
    }

    #[test]
    fn test_extract_glossary_terms() {
        let terms = extract_glossary_terms(
            "We migrated from PostgreSQL to Redis and GraphQL to meet our Q3 SLA.",
        );
        assert!(terms.iter().any(|t| t == "PostgreSQL"));
        assert!(terms.iter().any(|t| t == "Redis"));
        assert!(terms.iter().any(|t| t == "GraphQL"));
        assert!(terms.iter().any(|t| t == "Q3"));
        assert!(terms.iter().any(|t| t == "SLA"));
    }

    #[test]
    fn test_clean_translation_output() {
        assert_eq!(
            clean_translation_output("  <speech>現在，所有會議紀錄都集中在 Notion。</speech> "),
            "現在，所有會議紀錄都集中在 Notion。"
        );
        assert_eq!(
            clean_translation_output("\"透過 AI 會議筆記，對話會自動轉錄並整理摘要。\""),
            "透過 AI 會議筆記，對話會自動轉錄並整理摘要。"
        );
        assert_eq!(
            clean_translation_output("譯文：讓我示範給你看它是如何運作的。"),
            "讓我示範給你看它是如何運作的。"
        );
    }
}
