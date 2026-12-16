use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct EngineConfig {
    pub source_lang: String,
    pub target_lang: String,
    pub user_lang: String,
    pub outgoing_target_lang: String,

    pub asr_provider: String, // "gemini_live" | "gemini" | "deepgram" | "assemblyai" | "openai"
    pub llm_provider: String, // "gemini" | "openai" | "groq" | "ollama"
    pub tts_provider: String, // "gemini" | "cartesia" | "elevenlabs" | "openai"

    pub gemini_api_key: String,
    pub gemini_model: String,
    #[serde(default = "default_gemini_live_model")]
    pub gemini_live_model: String,
    pub gemini_tts_model: String,
    pub gemini_voice: String,

    pub deepgram_api_key: String,
    #[serde(default)]
    pub assemblyai_api_key: String,

    pub openai_api_key: String,
    pub openai_base_url: String,
    pub openai_model: String,
    #[serde(default = "default_openai_asr_model")]
    pub openai_asr_model: String,
    #[serde(default = "default_openai_tts_model")]
    pub openai_tts_model: String,
    pub openai_tts_voice: String,

    pub groq_api_key: String,
    pub groq_model: String,

    pub ollama_base_url: String,
    pub ollama_model: String,

    pub cartesia_api_key: String,
    pub cartesia_voice_id: String,

    #[serde(default)]
    pub elevenlabs_api_key: String,
    #[serde(default = "default_elevenlabs_model")]
    pub elevenlabs_model: String,
    #[serde(default = "default_elevenlabs_voice")]
    pub elevenlabs_voice_id: String,

    pub mic_device: Option<String>,
    pub headphone_device: Option<String>,
    pub virtual_mic_device: Option<String>,
    pub system_audio_source: Option<String>,

    #[serde(default = "default_true")]
    pub capture_mic_enabled: bool,
    #[serde(default = "default_true")]
    pub capture_system_enabled: bool,
    #[serde(default = "default_vad_silence_ms")]
    pub vad_silence_ms: u64,
    #[serde(default = "default_true")]
    pub smart_sentence_merge: bool,
    #[serde(default = "default_true")]
    pub multi_speaker_enabled: bool,
    /// User-supplied proper nouns / terms (one per line or comma separated). Fed to the
    /// Gemini Live system instruction and to every translation request.
    #[serde(default)]
    pub user_glossary: String,

    pub outgoing_dubbing_enabled: bool,
    pub incoming_dubbing_enabled: bool,
    pub ptt_mode: bool,

    /// What happens to the user's real voice while dubbing is on: "replace" | "duck" | "mix".
    #[serde(default = "default_original_mode")]
    pub outgoing_original_mode: String,
    /// Also play the user's own translated voice in the headphones.
    #[serde(default)]
    pub self_monitor_enabled: bool,
    #[serde(default = "default_monitor_volume")]
    pub self_monitor_volume: f32,
    /// Say a short "AI interpreter" notice into the meeting when outgoing dubbing starts.
    #[serde(default = "default_true")]
    pub disclosure_enabled: bool,
    /// Custom disclosure sentence (spoken in the outgoing language). Empty = built-in text.
    #[serde(default)]
    pub disclosure_text: String,
    /// Second TTS provider tried when the main one fails ("" = none).
    #[serde(default)]
    pub tts_fallback_provider: String,
    /// If TTS fails entirely, let the user's own voice through for a while instead of silence.
    #[serde(default = "default_true")]
    pub dub_fallback_original: bool,
    /// Translated audio waiting longer than this is played faster / old items are dropped.
    #[serde(default = "default_dub_backlog_ms")]
    pub dub_max_backlog_ms: u64,
    /// Give up on a TTS request that produces no audio within this time.
    #[serde(default = "default_dub_timeout_ms")]
    pub dub_first_audio_timeout_ms: u64,

    /// Speak with the user's own cloned voice (Cartesia). Only for the outgoing direction.
    #[serde(default)]
    pub use_cloned_voice: bool,
    /// Provider-side id of the cloned voice. Veloce never keeps the recording itself.
    #[serde(default)]
    pub cloned_voice_id: String,
    /// Which provider owns the cloned voice: "cartesia" (also when empty) or "elevenlabs".
    #[serde(default)]
    pub cloned_voice_provider: String,

    pub auto_copilot_on_question: bool,
    pub copilot_mode: String, // "interview" | "meeting"
}

fn default_elevenlabs_model() -> String {
    "eleven_v4_turbo".into()
}

fn default_elevenlabs_voice() -> String {
    // "Rachel", one of ElevenLabs' stock voices.
    "21m00Tcm4TlvDq8ikWAM".into()
}

fn default_original_mode() -> String {
    "replace".into()
}

fn default_monitor_volume() -> f32 {
    0.6
}

fn default_dub_backlog_ms() -> u64 {
    6000
}

fn default_dub_timeout_ms() -> u64 {
    4000
}

fn default_true() -> bool {
    true
}

fn default_vad_silence_ms() -> u64 {
    450
}

fn default_reply_action() -> String {
    "reply".into()
}

fn default_gemini_live_model() -> String {
    "gemini-2.5-flash-native-audio-preview-12-2025".into()
}

impl EngineConfig {
    /// Provider that owns the cloned voice.
    pub fn cloned_voice_owner(&self) -> &str {
        if self.cloned_voice_provider == "elevenlabs" {
            "elevenlabs"
        } else {
            "cartesia"
        }
    }

    /// True when a cloned voice may be spoken by the configured provider (main or fallback).
    /// While this is true the "AI interpreter" notice cannot be switched off.
    pub fn cloned_voice_possible(&self) -> bool {
        let owner = self.cloned_voice_owner();
        self.use_cloned_voice
            && !self.cloned_voice_id.trim().is_empty()
            && (self.tts_provider == owner || self.tts_fallback_provider == owner)
    }

    pub fn with_defaults() -> Self {
        Self {
            source_lang: "en".into(),
            target_lang: "zh-TW".into(),
            user_lang: "zh-TW".into(),
            outgoing_target_lang: "en".into(),
            asr_provider: "gemini_live".into(),
            llm_provider: "gemini".into(),
            tts_provider: "gemini".into(),
            gemini_api_key: String::new(),
            gemini_model: "gemini-2.5-flash".into(),
            gemini_live_model: default_gemini_live_model(),
            gemini_tts_model: "gemini-2.5-flash-preview-tts".into(),
            gemini_voice: "Kore".into(),
            deepgram_api_key: String::new(),
            assemblyai_api_key: String::new(),
            openai_api_key: String::new(),
            openai_base_url: "https://api.openai.com/v1".into(),
            openai_model: "gpt-6-luna".into(),
            openai_asr_model: default_openai_asr_model(),
            openai_tts_model: default_openai_tts_model(),
            openai_tts_voice: "alloy".into(),
            groq_api_key: String::new(),
            groq_model: "llama-3.3-70b-versatile".into(),
            ollama_base_url: "http://127.0.0.1:11434/v1".into(),
            ollama_model: "qwen2.5:7b".into(),
            cartesia_api_key: String::new(),
            cartesia_voice_id: "a0e99841-438c-4a64-b679-ae501e7d6091".into(),
            elevenlabs_api_key: String::new(),
            elevenlabs_model: default_elevenlabs_model(),
            elevenlabs_voice_id: default_elevenlabs_voice(),
            mic_device: None,
            headphone_device: None,
            virtual_mic_device: None,
            system_audio_source: None,
            capture_mic_enabled: true,
            capture_system_enabled: true,
            vad_silence_ms: 450,
            smart_sentence_merge: true,
            multi_speaker_enabled: true,
            user_glossary: String::new(),
            outgoing_dubbing_enabled: false,
            incoming_dubbing_enabled: false,
            ptt_mode: false,
            outgoing_original_mode: default_original_mode(),
            self_monitor_enabled: false,
            self_monitor_volume: default_monitor_volume(),
            disclosure_enabled: true,
            disclosure_text: String::new(),
            tts_fallback_provider: String::new(),
            dub_fallback_original: true,
            dub_max_backlog_ms: default_dub_backlog_ms(),
            dub_first_audio_timeout_ms: default_dub_timeout_ms(),
            use_cloned_voice: false,
            cloned_voice_id: String::new(),
            cloned_voice_provider: String::new(),
            auto_copilot_on_question: true,
            copilot_mode: "interview".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub is_virtual_cable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RagSnippet {
    pub document_name: String,
    pub content: String,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptEntry {
    pub id: String,
    pub speaker: String, // "remote" | "user"
    #[serde(default)]
    pub speaker_label: Option<String>, // "A", "B", "C", "D", "ME"
    #[serde(default)]
    pub pitch_hz: Option<f32>,
    #[serde(default)]
    pub intent: Option<String>, // "question" | "objection" | "action"
    pub original: String,
    pub translated: String,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeakingReviewItem {
    pub original: String,
    pub corrected: String,
    pub natural_business: String,
    pub explanation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeetingReviewReport {
    #[serde(default)]
    pub summary_zh: String,
    #[serde(default)]
    pub summary_en: String,
    #[serde(default)]
    pub action_items: Vec<String>,
    #[serde(default)]
    pub speaking_review: Vec<SpeakingReviewItem>,
    /// Meeting mode only.
    #[serde(default)]
    pub key_points: Vec<String>,
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub open_questions: Vec<String>,
    #[serde(default)]
    pub minutes_md: String,
}

/// A user-facing message the UI translates: the zh-TW template is the i18n key, `{0}`, `{1}` are filled from
/// `params` (which may themselves be encoded messages). The UI decodes it with `tEngine`.
pub fn i18n_msg(template: &str, params: &[String]) -> String {
    format!("i18n:{}", serde_json::json!({ "k": template, "p": params }))
}

fn default_openai_asr_model() -> String {
    "gpt-transcribe".into()
}

fn default_openai_tts_model() -> String {
    "gpt-4o-mini-tts".into()
}

fn default_review_mode() -> String {
    "interview".into()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientCommand {
    GetDevices,
    UpdateConfig {
        config: EngineConfig,
    },
    StartSession,
    StopSession,
    SetPtt {
        active: bool,
    },
    TestProvider {
        provider: String,
    },
    TriggerCopilot {
        request_id: String,
        mode: String,
        rag_context: Vec<RagSnippet>,
        custom_question: Option<String>,
        #[serde(default = "default_reply_action")]
        action: String,
        #[serde(default)]
        stance: Option<String>,
        #[serde(default)]
        target_utterance: Option<String>,
    },
    GenerateReview {
        request_id: String,
        utterances: Vec<TranscriptEntry>,
        /// "meeting" = professional minutes only; "interview" = adds sentence-by-sentence speaking review.
        #[serde(default = "default_review_mode")]
        mode: String,
        /// Language name the report text should be written in (the user's UI language), e.g. "Japanese".
        #[serde(default)]
        report_lang: String,
    },
    SpeakTest {
        direction: String, // "incoming" (headphones) | "outgoing" (virtual mic)
        text: String,
        /// Preview with this TTS provider instead of the configured one (e.g. "gemini").
        #[serde(default)]
        provider: Option<String>,
    },
    /// Interrupt: drop everything queued for the virtual mic and the headphones.
    ClearDubbing,
    /// Start recording the microphone for voice cloning (audio stays in memory only).
    VoiceRecordStart,
    VoiceRecordCancel,
    /// Stop recording and, with the user's consent, create a cloned voice from the clip.
    VoiceRecordStop {
        /// The user confirmed this is their own voice and read the consent statement.
        consent: bool,
        /// Language the clip was spoken in (ISO code such as "zh-TW").
        language: String,
        /// "cartesia" | "elevenlabs"
        #[serde(default)]
        provider: String,
    },
    DeleteClonedVoice {
        voice_id: String,
        #[serde(default)]
        provider: String,
    },
    /// Play a tone into the virtual mic and listen on its capture side to prove the route works.
    TestVirtualMic,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsageItem {
    pub provider: String,
    pub kind: String,
    pub amount: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EngineEvent {
    UsageDelta {
        items: Vec<UsageItem>,
    },
    EngineStatus {
        state: String, // "idle" | "running" | "error"
        loopback_mode: String,
        message: Option<String>,
    },
    DevicesList {
        inputs: Vec<AudioDeviceInfo>,
        outputs: Vec<AudioDeviceInfo>,
        vb_cable_detected: bool,
        vb_cable_name: Option<String>,
    },
    AudioLevels {
        remote_rms: f32,
        user_rms: f32,
        remote_vad: bool,
        user_vad: bool,
    },
    Transcript {
        entry: TranscriptEntry,
        is_final: bool,
        latency_ms: u64,
    },
    TranscriptRemove {
        id: String,
    },
    CopilotChunk {
        request_id: String,
        delta: String,
        done: bool,
        error: Option<String>,
    },
    LiveSummary {
        summary_markdown: String,
        glossary: Vec<String>,
        updated_at_ms: i64,
    },
    ReviewResult {
        request_id: String,
        report: Option<MeetingReviewReport>,
        error: Option<String>,
    },
    DubbingStatus {
        direction: String,
        state: String, // "synthesizing" | "playing" | "idle" | "error" | "fallback_original" | "dropped" | "cleared"
        text: Option<String>,
    },
    VoiceRecordLevel {
        level: f32,
        seconds: f32,
    },
    VoiceCloneResult {
        /// "clone" | "delete"
        action: String,
        provider: String,
        ok: bool,
        /// "ok" | "no_consent" | "too_short" | "no_key" | "not_recording" | "needs_verification" | "error"
        code: String,
        voice_id: Option<String>,
        detail: Option<String>,
    },
    VirtualMicStatus {
        active: bool,
        device: Option<String>,
        /// "ok" | "not_found" | "error"
        code: String,
        detail: Option<String>,
    },
    DubbingLatency {
        direction: String,
        /// Time from the end of the speech to the first translated audio sample queued.
        speech_to_audio_ms: Option<u64>,
        /// Time from the translation being ready to the first audio sample.
        tts_first_audio_ms: u64,
        /// Translated audio still waiting to be played.
        backlog_ms: u64,
        provider: String,
    },
    VirtualMicTestResult {
        ok: bool,
        device: Option<String>,
        paired_input: Option<String>,
        peak: f32,
        /// "ok" | "silent" | "no_pair" | "no_device" | "error"
        code: String,
        detail: Option<String>,
    },
    ProviderTestResult {
        provider: String,
        ok: bool,
        message: String,
    },
}
