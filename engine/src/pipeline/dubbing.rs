//! Outgoing / incoming voice dubbing: an ordered queue of translated sentences that are split
//! into clauses, synthesized with streaming TTS and written to the virtual microphone or the
//! headphones while they are still being generated.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, mpsc};

use crate::audio::output_mixer::{now_ms, HeadphonePlayer, StreamResampler, VirtualMicMixer};
use crate::protocol::{EngineConfig, EngineEvent};
use crate::providers::tts_stream::{provider_ready, stream_tts};

/// How long the real voice is let through after TTS failed.
const FALLBACK_PASSTHROUGH_MS: u64 = 12_000;

// ---------------------------------------------------------------------------------------
// Push-to-talk grace
// ---------------------------------------------------------------------------------------

static PTT_RELEASED_AT_MS: AtomicU64 = AtomicU64::new(0);

/// Call whenever the push-to-talk state changes.
pub fn note_ptt(active: bool) {
    if !active {
        PTT_RELEASED_AT_MS.store(now_ms().max(1), Ordering::Relaxed);
    }
}

/// True if push-to-talk was released less than `grace_ms` ago. Speech said while the key was
/// held is still being translated for a moment after the key is let go.
pub fn ptt_recently_released(grace_ms: u64) -> bool {
    let t = PTT_RELEASED_AT_MS.load(Ordering::Relaxed);
    t != 0 && now_ms().saturating_sub(t) <= grace_ms
}

// ---------------------------------------------------------------------------------------
// Clause splitting
// ---------------------------------------------------------------------------------------

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xFF00..=0xFFEF)
}

/// Splits a translated text into speakable clauses so the first one can be spoken early.
/// Sentence enders always split once the piece is long enough to sound natural; commas split
/// only long pieces. Weights count a CJK character as two Latin characters.
pub fn split_clauses(text: &str) -> Vec<String> {
    const MIN_SENTENCE: usize = 10;
    const MIN_COMMA: usize = 36;
    const MAX_CLAUSE: usize = 160;

    let mut out: Vec<String> = Vec::new();
    let mut buf = String::new();
    let mut weight = 0usize;
    let chars: Vec<char> = text.trim().chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        buf.push(c);
        weight += if is_cjk(c) { 2 } else { 1 };
        let next_is_space_or_end = chars.get(i + 1).map(|n| n.is_whitespace()).unwrap_or(true);
        let sentence_end = matches!(c, '。' | '！' | '？' | '!' | '?' | '…' | '\n')
            || (c == '.' && next_is_space_or_end && !prev_is_digit(&chars, i));
        let comma = matches!(c, ',' | '，' | '、' | ';' | '；' | ':' | '：')
            && (c.is_ascii_punctuation() == false || next_is_space_or_end);
        let split = (sentence_end && weight >= MIN_SENTENCE)
            || (comma && weight >= MIN_COMMA)
            || (weight >= MAX_CLAUSE && c.is_whitespace());
        if split {
            let piece = buf.trim().to_string();
            if !piece.is_empty() {
                out.push(piece);
            }
            buf.clear();
            weight = 0;
        }
    }
    let tail = buf.trim();
    if !tail.is_empty() {
        if let Some(last) = out.last_mut() {
            if tail.chars().map(|c| if is_cjk(c) { 2 } else { 1 }).sum::<usize>() < 6 {
                last.push(' ');
                last.push_str(tail);
                return out;
            }
        }
        out.push(tail.to_string());
    }
    out
}

fn prev_is_digit(chars: &[char], i: usize) -> bool {
    i > 0 && chars[i - 1].is_ascii_digit() && chars.get(i + 1).map(|c| c.is_ascii_digit()).unwrap_or(false)
}

// ---------------------------------------------------------------------------------------
// Disclosure notice
// ---------------------------------------------------------------------------------------

/// Spoken once at the start so other participants know they are hearing an AI interpreter.
pub fn disclosure_text(cfg: &EngineConfig) -> String {
    let custom = cfg.disclosure_text.trim();
    if !custom.is_empty() {
        return custom.to_string();
    }
    builtin_disclosure(&cfg.outgoing_target_lang).to_string()
}

pub fn builtin_disclosure(lang: &str) -> &'static str {
    let l = lang.to_lowercase();
    if l == "zh-cn" || l == "zh-hans" || l.starts_with("zh-sg") {
        "提醒一下：我正在使用 AI 实时口译，你们听到的是翻译后的语音。"
    } else if l.starts_with("zh") {
        "提醒一下：我正在使用 AI 即時口譯，你們聽到的是翻譯後的語音。"
    } else if l.starts_with("ja") {
        "お知らせです。AI同時通訳を使っていますので、翻訳された音声が聞こえます。"
    } else if l.starts_with("ko") {
        "알려드립니다. 저는 AI 실시간 통역을 사용하고 있어서 번역된 음성이 들립니다."
    } else if l.starts_with("es") {
        "Aviso: estoy usando un intérprete de IA, por lo que escucharán una voz traducida."
    } else if l.starts_with("fr") {
        "Information : j'utilise un interprète IA, vous entendrez donc une voix traduite."
    } else if l.starts_with("de") {
        "Hinweis: Ich nutze einen KI-Dolmetscher, daher hören Sie eine übersetzte Stimme."
    } else {
        "Heads up: I'm using an AI interpreter, so you will hear a translated voice."
    }
}

// ---------------------------------------------------------------------------------------
// Queue
// ---------------------------------------------------------------------------------------

pub enum DubSink {
    /// Outgoing: the virtual microphone, optionally mirrored to the user's headphones.
    VirtualMic {
        mixer: Arc<VirtualMicMixer>,
        monitor: Option<Arc<HeadphonePlayer>>,
    },
    /// Incoming: the translated voice of the other participants in the user's headphones.
    Headphones(Arc<HeadphonePlayer>),
}

impl DubSink {
    fn backlog_ms(&self) -> u64 {
        match self {
            DubSink::VirtualMic { mixer, .. } => mixer.backlog_ms(),
            DubSink::Headphones(hp) => hp.backlog_ms(),
        }
    }

    fn clear(&self) {
        match self {
            DubSink::VirtualMic { mixer, monitor } => {
                mixer.clear();
                if let Some(m) = monitor {
                    m.clear();
                }
            }
            DubSink::Headphones(hp) => hp.clear(),
        }
    }

    fn main_rate(&self) -> u32 {
        match self {
            DubSink::VirtualMic { mixer, .. } => mixer.sample_rate,
            DubSink::Headphones(hp) => hp.sample_rate,
        }
    }
}

struct DubbingJob {
    text: String,
    lang: String,
    cfg: EngineConfig,
    speech_end: Option<Instant>,
    enqueued: Instant,
    generation: u64,
}

pub struct DubbingQueue {
    direction: &'static str,
    tx: mpsc::UnboundedSender<DubbingJob>,
    generation: Arc<AtomicU64>,
    pending: Arc<AtomicUsize>,
    sink: Arc<DubSink>,
    events: broadcast::Sender<EngineEvent>,
}

impl DubbingQueue {
    pub fn spawn(
        direction: &'static str,
        sink: DubSink,
        http: reqwest::Client,
        events: broadcast::Sender<EngineEvent>,
    ) -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        let generation = Arc::new(AtomicU64::new(0));
        let pending = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(sink);
        let q = Arc::new(Self {
            direction,
            tx,
            generation: generation.clone(),
            pending: pending.clone(),
            sink: sink.clone(),
            events: events.clone(),
        });
        tokio::spawn(worker(direction, rx, sink, http, events, generation, pending));
        q
    }

    /// Queue a translated text. Order of calls is the order of speech.
    pub fn push(&self, text: &str, lang: &str, cfg: &EngineConfig, speech_end: Option<Instant>) {
        if text.trim().is_empty() {
            return;
        }
        self.pending.fetch_add(1, Ordering::Relaxed);
        let job = DubbingJob {
            text: text.trim().to_string(),
            lang: lang.to_string(),
            cfg: cfg.clone(),
            speech_end,
            enqueued: Instant::now(),
            generation: self.generation.load(Ordering::SeqCst),
        };
        if self.tx.send(job).is_err() {
            self.pending.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Interrupt: forget everything queued and stop what is being synthesized or played.
    pub fn clear(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.sink.clear();
        let _ = self.events.send(EngineEvent::DubbingStatus {
            direction: self.direction.into(),
            state: "cleared".into(),
            text: None,
        });
    }

    pub fn backlog_ms(&self) -> u64 {
        self.sink.backlog_ms()
    }
}

fn status(
    events: &broadcast::Sender<EngineEvent>,
    direction: &str,
    state: &str,
    text: Option<String>,
) {
    let _ = events.send(EngineEvent::DubbingStatus {
        direction: direction.into(),
        state: state.into(),
        text,
    });
}

fn speed_for_backlog(backlog_ms: u64, max_ms: u64) -> f32 {
    let max = max_ms.max(1500);
    if backlog_ms > max {
        1.3
    } else if backlog_ms > max / 2 {
        1.15
    } else {
        1.0
    }
}

async fn worker(
    direction: &'static str,
    mut rx: mpsc::UnboundedReceiver<DubbingJob>,
    sink: Arc<DubSink>,
    http: reqwest::Client,
    events: broadcast::Sender<EngineEvent>,
    generation: Arc<AtomicU64>,
    pending: Arc<AtomicUsize>,
) {
    while let Some(job) = rx.recv().await {
        pending.fetch_sub(1, Ordering::Relaxed);
        if job.generation != generation.load(Ordering::SeqCst) {
            continue;
        }
        let max_backlog = job.cfg.dub_max_backlog_ms.max(1500);
        if job.enqueued.elapsed() > Duration::from_millis(max_backlog * 3) {
            status(&events, direction, "dropped", Some(job.text.clone()));
            continue;
        }
        status(&events, direction, "synthesizing", Some(job.text.clone()));
        run_job(direction, &job, &sink, &http, &events, &generation).await;

        if pending.load(Ordering::Relaxed) == 0 {
            // Report "idle" once the audio has actually finished playing.
            let wait = sink.backlog_ms() + 200;
            let sink = sink.clone();
            let events = events.clone();
            let pending = pending.clone();
            let generation = generation.clone();
            let gen_now = job.generation;
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                if pending.load(Ordering::Relaxed) == 0
                    && generation.load(Ordering::SeqCst) == gen_now
                    && sink.backlog_ms() < 100
                {
                    status(&events, direction, "idle", None);
                }
            });
        }
    }
}

async fn run_job(
    direction: &'static str,
    job: &DubbingJob,
    sink: &Arc<DubSink>,
    http: &reqwest::Client,
    events: &broadcast::Sender<EngineEvent>,
    generation: &Arc<AtomicU64>,
) {
    // The cloned voice is the user's own: it is never used to speak other people's words.
    let mut cfg_owned = job.cfg.clone();
    if direction == "incoming" {
        cfg_owned.use_cloned_voice = false;
    }
    let cfg = &cfg_owned;
    let timeout = Duration::from_millis(cfg.dub_first_audio_timeout_ms.clamp(1000, 20_000));

    let mut chain: Vec<String> = vec![cfg.tts_provider.clone()];
    let fb = cfg.tts_fallback_provider.trim();
    if !fb.is_empty() && fb != cfg.tts_provider && provider_ready(cfg, fb) {
        chain.push(fb.to_string());
    }

    let main_rate = sink.main_rate();
    let monitor = match (&**sink, cfg.self_monitor_enabled) {
        (DubSink::VirtualMic { monitor: Some(m), .. }, true) => Some(m.clone()),
        _ => None,
    };
    let monitor_gain = cfg.self_monitor_volume.clamp(0.0, 1.5);

    let mut announced_playing = false;
    let mut last_error: Option<String> = None;
    let mut total_audio = false;

    for clause in split_clauses(&job.text) {
        if job.generation != generation.load(Ordering::SeqCst) {
            return;
        }
        let mut clause_ok = false;
        // Each provider gets two attempts, so one empty/flaky reply does not silently drop a sentence.
        let attempts: Vec<&String> = chain.iter().flat_map(|p| [p, p]).collect();
        for provider in attempts {
            let started = Instant::now();
            let mut got_audio = false;
            let mut main_rs: Option<StreamResampler> = None;
            let mut mon_rs: Option<StreamResampler> = None;
            let mut scratch: Vec<f32> = Vec::new();
            let speed = speed_for_backlog(sink.backlog_ms(), cfg.dub_max_backlog_ms);
            let gen_check = generation.clone();
            let job_gen = job.generation;
            let sink_cb = sink.clone();
            let monitor_cb = monitor.clone();
            let events_cb = events.clone();
            let provider_cb = provider.clone();
            let speech_end = job.speech_end;
            let mut already_announced = announced_playing;
            let text_for_status = job.text.clone();
            let mut first_audio_flag = false;

            let mut on_chunk = |pcm: &[i16], rate: u32| -> bool {
                if gen_check.load(Ordering::SeqCst) != job_gen {
                    return false;
                }
                let rs = main_rs.get_or_insert_with(|| StreamResampler::new(rate, main_rate));
                scratch.clear();
                rs.process(pcm, speed, &mut scratch);
                match &*sink_cb {
                    DubSink::VirtualMic { mixer, .. } => mixer.enqueue_f32(&scratch),
                    DubSink::Headphones(hp) => hp.enqueue_f32(&scratch, 1.0),
                }
                if let Some(mon) = &monitor_cb {
                    let rs2 = mon_rs.get_or_insert_with(|| StreamResampler::new(rate, mon.sample_rate));
                    let mut mon_buf = Vec::with_capacity(pcm.len() * 2 + 8);
                    rs2.process(pcm, speed, &mut mon_buf);
                    mon.enqueue_f32(&mon_buf, monitor_gain);
                }
                if !got_audio {
                    got_audio = true;
                    first_audio_flag = true;
                    if !already_announced {
                        already_announced = true;
                        let _ = events_cb.send(EngineEvent::DubbingStatus {
                            direction: direction.into(),
                            state: "playing".into(),
                            text: Some(text_for_status.clone()),
                        });
                        let _ = events_cb.send(EngineEvent::DubbingLatency {
                            direction: direction.into(),
                            speech_to_audio_ms: speech_end.map(|t| t.elapsed().as_millis() as u64),
                            tts_first_audio_ms: started.elapsed().as_millis() as u64,
                            backlog_ms: sink_cb.backlog_ms(),
                            provider: provider_cb.clone(),
                        });
                    }
                }
                true
            };

            let res = stream_tts(http, cfg, provider, &clause, &job.lang, timeout, &mut on_chunk).await;
            if first_audio_flag {
                announced_playing = true;
            }
            match res {
                Ok(()) => {
                    clause_ok = true;
                    total_audio |= got_audio;
                    break;
                }
                Err(e) => {
                    tracing::warn!("{direction} TTS via {provider} failed: {e}");
                    last_error = Some(e.to_string());
                    if got_audio {
                        // Part of this clause was already played; do not repeat it.
                        total_audio = true;
                        clause_ok = true;
                        break;
                    }
                }
            }
        }
        if !clause_ok {
            tracing::warn!("{direction} dubbing skipped a clause after all providers failed: {clause}");
            status(events, direction, "error", Some(format!("Could not voice: {clause}")));
        }
    }

    if !total_audio {
        if let Some(err) = last_error {
            status(events, direction, "error", Some(err));
            if cfg.dub_fallback_original {
                if let DubSink::VirtualMic { mixer, .. } = &**sink {
                    mixer.engage_fallback(FALLBACK_PASSTHROUGH_MS);
                    status(events, direction, "fallback_original", None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_sentences_but_keeps_short_pieces_together() {
        let v = split_clauses("Hello. How are you doing today? I am fine, thanks.");
        assert_eq!(v, vec!["Hello. How are you doing today?", "I am fine, thanks."]);
    }

    #[test]
    fn splits_cjk_on_full_stops_and_long_commas() {
        let v = split_clauses("好的，我們開始。今天要討論第三季的營收預測、行銷預算與人力規劃，然後決定下一步。");
        // first sentence, then the long second sentence split once at its late comma
        assert_eq!(v.len(), 3);
        assert!(v[0].ends_with('。'));
        assert!(v[1].contains("營收預測") && v[1].ends_with('，'));
        assert!(v[2].ends_with('。'));
    }

    #[test]
    fn does_not_split_decimals_or_short_commas() {
        let v = split_clauses("The growth was 3.5 percent, roughly.");
        assert_eq!(v.len(), 1);
    }

    #[test]
    fn long_text_splits_on_commas_and_never_returns_empty() {
        let t = "We reviewed the quarterly numbers and found that revenue grew faster than expected, which means we can raise the hiring plan for the next two quarters without risk.";
        let v = split_clauses(t);
        assert!(v.len() >= 2);
        assert!(v.iter().all(|c| !c.trim().is_empty()));
        assert_eq!(v.join(" ").replace("  ", " "), t);
        assert!(split_clauses("   ").is_empty());
    }

    #[test]
    fn disclosure_uses_target_language_and_custom_text() {
        let mut cfg = EngineConfig::with_defaults();
        cfg.outgoing_target_lang = "ja".into();
        assert!(disclosure_text(&cfg).contains("AI"));
        assert!(disclosure_text(&cfg).contains("通訳"));
        cfg.disclosure_text = "  Custom line.  ".into();
        assert_eq!(disclosure_text(&cfg), "Custom line.");
        assert!(builtin_disclosure("en-US").starts_with("Heads up"));
        assert!(builtin_disclosure("zh-CN").contains("实时"));
    }

    #[test]
    fn cloned_voice_forces_the_disclosure_and_needs_cartesia() {
        let mut cfg = EngineConfig::with_defaults();
        cfg.use_cloned_voice = true;
        cfg.cloned_voice_id = "abc".into();
        cfg.tts_provider = "gemini".into();
        assert!(!cfg.cloned_voice_possible());
        cfg.tts_fallback_provider = "cartesia".into();
        assert!(cfg.cloned_voice_possible());
        // A voice owned by ElevenLabs is not spoken by Cartesia
        cfg.cloned_voice_provider = "elevenlabs".into();
        assert!(!cfg.cloned_voice_possible());
        cfg.tts_provider = "elevenlabs".into();
        assert!(cfg.cloned_voice_possible());
        cfg.cloned_voice_provider = String::new();
        cfg.tts_fallback_provider = String::new();
        cfg.tts_provider = "cartesia".into();
        cfg.cloned_voice_id = "  ".into();
        assert!(!cfg.cloned_voice_possible());
    }

    #[test]
    fn backlog_speed_tiers() {
        assert_eq!(speed_for_backlog(0, 6000), 1.0);
        assert_eq!(speed_for_backlog(3500, 6000), 1.15);
        assert_eq!(speed_for_backlog(7000, 6000), 1.3);
    }
}
