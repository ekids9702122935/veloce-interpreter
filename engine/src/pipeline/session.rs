use anyhow::Result;
use chrono::Utc;
use rtrb::RingBuffer;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, Mutex as StdMutex,
    },
    time::Instant,
};
use tokio::sync::{broadcast, mpsc, Notify, RwLock};
use uuid::Uuid;

use crate::audio::{
    dsp::{
        compute_rms, encode_wav_16k_mono, extract_voice_signature, Resampler16k,
        SpeakerPitchTracker, SpeechSegmenter, VoiceSignature, TARGET_SAMPLE_RATE,
    },
    loopback_win::LoopbackCapture,
    mic_capture::ThreadedMicCapture,
    output_mixer::{HeadphonePlayer, VirtualMicMixer},
};
use crate::protocol::{EngineConfig, EngineEvent, TranscriptEntry};
use crate::providers::{
    assemblyai::spawn_assemblyai_stream,
    deepgram::{spawn_deepgram_stream, DeepgramTranscript},
    detect_utterance_intent, apply_glossary_aliases, extract_glossary_terms, merge_glossaries, parse_glossary,
    gemini_live::{is_asr_stutter_gibberish, spawn_gemini_live_stream},
    generate_incremental_summary, looks_incomplete, refine_coherent_merge, starts_as_continuation,
    stream_transcribe_and_translate_segment, stream_translate_text_with_options, synthesize_tts,
    StreamingAsrEvent,
};

#[derive(Debug, Default)]
pub struct LiveContextState {
    pub rolling_summary: String,
    pub glossary: Vec<String>,
    pub finalized_since_summary: usize,
    pub summary_inflight: bool,
    pub last_summary_at: Option<Instant>,
}

impl LiveContextState {
    pub fn clear(&mut self) {
        self.rolling_summary.clear();
        self.glossary.clear();
        self.finalized_since_summary = 0;
        self.summary_inflight = false;
        self.last_summary_at = None;
    }

    pub fn absorb_terms(&mut self, text: &str) {
        for term in extract_glossary_terms(text) {
            if !self
                .glossary
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&term))
            {
                if self.glossary.len() >= 28 {
                    self.glossary.remove(0);
                }
                self.glossary.push(term);
            }
        }
    }

    pub fn glossary_hint(&self) -> String {
        self.glossary.join(", ")
    }
}

#[derive(Debug, Clone)]
struct PendingUtterance {
    id: String,
    speaker_label: String,
    original: String,
    updated_at: Instant,
    is_complete: bool,
    was_rolling_cut: bool,
}

#[derive(Clone)]
struct SpeakerSegmentDispatch {
    final_tx: mpsc::UnboundedSender<(Vec<i16>, bool, Instant)>,
    interim_slot: Arc<StdMutex<Option<(Vec<i16>, Instant)>>>,
    interim_notify: Arc<Notify>,
    generation: Arc<AtomicU64>,
    inflight_interim_abort: Arc<StdMutex<Option<(tokio::task::AbortHandle, Instant)>>>,
}

impl SpeakerSegmentDispatch {
    fn push(&self, pcm_16k: Vec<i16>, is_interim: bool, is_rolling_cut: bool) {
        let now = Instant::now();
        if is_interim {
            // Latest-wins single-slot mailbox: NEVER abort an in-flight interim request before TTFT!
            // Let the active request finish (~350ms) so translations render continuously while coalescing newer audio here.
            if let Ok(mut slot) = self.interim_slot.lock() {
                *slot = Some((pcm_16k, now));
            }
            self.interim_notify.notify_one();
        } else {
            self.generation.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut slot) = self.interim_slot.lock() {
                *slot = None;
            }
            if let Ok(mut guard) = self.inflight_interim_abort.lock() {
                if let Some((handle, _)) = guard.take() {
                    handle.abort();
                }
            }
            let _ = self.final_tx.send((pcm_16k, is_rolling_cut, now));
        }
    }
}

pub struct SessionHandle {
    stop_flag: Arc<AtomicBool>,
    pub capture_system_enabled: Arc<AtomicBool>,
    pub capture_mic_enabled: Arc<AtomicBool>,
    pub vad_silence_ms: Arc<AtomicU64>,
    pub virtual_mic: Option<Arc<VirtualMicMixer>>,
    pub headphone_player: Option<Arc<HeadphonePlayer>>,
    _loopback: Option<LoopbackCapture>,
    _mic: Option<ThreadedMicCapture>,
}

impl SessionHandle {
    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(hp) = &self.headphone_player {
            hp.clear();
        }
    }

    pub fn update_runtime_config(&self, cfg: &EngineConfig, ptt_active: bool) {
        self.capture_system_enabled
            .store(cfg.capture_system_enabled, Ordering::Relaxed);
        self.capture_mic_enabled
            .store(cfg.capture_mic_enabled, Ordering::Relaxed);
        self.vad_silence_ms
            .store(cfg.vad_silence_ms.clamp(250, 2500), Ordering::Relaxed);
        if let Some(vm) = &self.virtual_mic {
            let active = cfg.outgoing_dubbing_enabled
                && cfg.capture_mic_enabled
                && (!cfg.ptt_mode || ptt_active);
            vm.set_dubbing_active(active);
        }
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

async fn upsert_history(
    history_lock: &Arc<RwLock<VecDeque<TranscriptEntry>>>,
    entry: TranscriptEntry,
) {
    let mut hist = history_lock.write().await;
    if let Some(existing) = hist.iter_mut().find(|item| item.id == entry.id) {
        *existing = entry;
        return;
    }
    if hist.len() >= 40 {
        hist.pop_front();
    }
    hist.push_back(entry);
}

async fn remove_history(history_lock: &Arc<RwLock<VecDeque<TranscriptEntry>>>, id: &str) {
    let mut hist = history_lock.write().await;
    hist.retain(|item| item.id != id);
}

async fn build_recent_context(
    history_lock: &Arc<RwLock<VecDeque<TranscriptEntry>>>,
    exclude_id: Option<&str>,
) -> String {
    let hist = history_lock.read().await;
    let lines: Vec<String> = hist
        .iter()
        .rev()
        .filter(|e| exclude_id.map(|ex| ex != e.id).unwrap_or(true))
        .take(2)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|e| {
            let tag = e.speaker_label.as_deref().unwrap_or("A");
            format!("[{tag}]: {}", e.original)
        })
        .collect();
    lines.join(" | ")
}

async fn record_finalized_and_maybe_summarize(
    history_lock: &Arc<RwLock<VecDeque<TranscriptEntry>>>,
    live_ctx_lock: &Arc<RwLock<LiveContextState>>,
    cfg_lock: &Arc<RwLock<EngineConfig>>,
    http: &reqwest::Client,
    events_tx: &broadcast::Sender<EngineEvent>,
    entry: TranscriptEntry,
) {
    upsert_history(history_lock, entry.clone()).await;

    let maybe_job = {
        let mut lctx = live_ctx_lock.write().await;
        lctx.absorb_terms(&entry.original);
        lctx.finalized_since_summary += 1;

        let hist_len = history_lock.read().await.len();
        let cooldown_ok = lctx
            .last_summary_at
            .map(|t| t.elapsed().as_secs() >= 18)
            .unwrap_or(true);
        let should_run = !lctx.summary_inflight
            && ((lctx.rolling_summary.is_empty() && hist_len >= 3)
                || (lctx.finalized_since_summary >= 5 && cooldown_ok));

        if should_run {
            let count_to_take = if lctx.rolling_summary.is_empty() {
                hist_len.min(10)
            } else {
                lctx.finalized_since_summary.clamp(4, 10)
            };
            lctx.summary_inflight = true;
            lctx.finalized_since_summary = 0;
            Some((
                lctx.rolling_summary.clone(),
                lctx.glossary.clone(),
                count_to_take,
            ))
        } else {
            None
        }
    };

    if let Some((prev_sum, glossary_snap, take_n)) = maybe_job {
        let recent_entries: Vec<TranscriptEntry> = {
            let hist = history_lock.read().await;
            hist.iter()
                .rev()
                .take(take_n)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect()
        };
        let cfg = cfg_lock.read().await.clone();
        let http_c = http.clone();
        let live_ctx_c = live_ctx_lock.clone();
        let events_c = events_tx.clone();

        tokio::spawn(async move {
            let res = generate_incremental_summary(
                &http_c,
                &cfg,
                &prev_sum,
                &recent_entries,
                &glossary_snap,
            )
            .await;

            let mut guard = live_ctx_c.write().await;
            guard.summary_inflight = false;
            if let Ok(summary_md) = res {
                if !summary_md.trim().is_empty() {
                    guard.rolling_summary = summary_md.clone();
                    guard.last_summary_at = Some(Instant::now());
                    let _ = events_c.send(EngineEvent::LiveSummary {
                        summary_markdown: summary_md,
                        glossary: guard.glossary.clone(),
                        updated_at_ms: Utc::now().timestamp_millis(),
                    });
                }
            }
        });
    }
}

pub fn start_session(
    cfg_lock: Arc<RwLock<EngineConfig>>,
    ptt_active: Arc<AtomicBool>,
    history_lock: Arc<RwLock<VecDeque<TranscriptEntry>>>,
    live_ctx_lock: Arc<RwLock<LiveContextState>>,
    http: reqwest::Client,
    events_tx: broadcast::Sender<EngineEvent>,
) -> Result<SessionHandle> {
    let cfg = cfg_lock.blocking_read().clone();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let capture_system_enabled = Arc::new(AtomicBool::new(cfg.capture_system_enabled));
    let capture_mic_enabled = Arc::new(AtomicBool::new(cfg.capture_mic_enabled));
    let vad_silence_ms = Arc::new(AtomicU64::new(cfg.vad_silence_ms.clamp(250, 2500)));

    let (sys_prod, mut sys_cons) = RingBuffer::<f32>::new(48_000 * 4);
    let (mic_dsp_prod, mut mic_dsp_cons) = RingBuffer::<f32>::new(48_000 * 4);
    let (mic_pt_prod, mic_pt_cons) = RingBuffer::<f32>::new(48_000 * 2);

    let virtual_mic = match VirtualMicMixer::start(cfg.virtual_mic_device.clone(), mic_pt_cons) {
        Ok(mixer) => {
            tracing::info!("VirtualMicMixer active on {}", mixer.device_name);
            let active = cfg.outgoing_dubbing_enabled
                && cfg.capture_mic_enabled
                && (!cfg.ptt_mode || ptt_active.load(Ordering::Relaxed));
            mixer.set_dubbing_active(active);
            Some(Arc::new(mixer))
        }
        Err(e) => {
            tracing::info!("VirtualMicMixer not active ({e}) — continuing without virtual mic");
            None
        }
    };

    let headphone_player = match HeadphonePlayer::start(cfg.headphone_device.clone()) {
        Ok(hp) => {
            tracing::info!("HeadphonePlayer active on {}", hp.device_name);
            Some(Arc::new(hp))
        }
        Err(e) => {
            tracing::warn!("HeadphonePlayer unavailable ({e})");
            None
        }
    };

    let (loopback, sys_rate, loopback_mode) =
        match LoopbackCapture::start(sys_prod, cfg.system_audio_source.clone()) {
            Ok(cap) => {
                let r = cap.sample_rate;
                let m = cap.mode.clone();
                (Some(cap), r, m)
            }
            Err(e) if !cfg.capture_system_enabled => {
                tracing::warn!("System loopback skipped because system capture is disabled: {e}");
                (None, 48_000, "disabled".into())
            }
            Err(e) => return Err(e),
        };

    let mic_pt_opt = if virtual_mic.is_some() {
        Some(mic_pt_prod)
    } else {
        None
    };
    let (mic, mic_rate, mic_name) =
        match ThreadedMicCapture::start(cfg.mic_device.clone(), mic_dsp_prod, mic_pt_opt) {
            Ok(m) => {
                let r = m.sample_rate;
                let n = m.device_name.clone();
                (Some(m), r, n)
            }
            Err(e) if !cfg.capture_mic_enabled => {
                tracing::warn!("Mic capture skipped because mic capture is disabled: {e}");
                (None, 48_000, "Disabled".into())
            }
            Err(e) => return Err(e),
        };

    let _ = events_tx.send(EngineEvent::EngineStatus {
        state: "running".into(),
        loopback_mode: loopback_mode.clone(),
        message: Some(format!(
            "Session started (Loopback: {loopback_mode}, Mic: {mic_name})"
        )),
    });

    let remote_rms = Arc::new(AtomicU32::new(0));
    let user_rms = Arc::new(AtomicU32::new(0));
    let remote_vad = Arc::new(AtomicBool::new(false));
    let user_vad = Arc::new(AtomicBool::new(false));
    let remote_pitch_hz = Arc::new(AtomicU32::new(0));
    let user_pitch_hz = Arc::new(AtomicU32::new(0));
    let remote_voice_sig = Arc::new(StdMutex::new(None::<VoiceSignature>));
    let user_voice_sig = Arc::new(StdMutex::new(None::<VoiceSignature>));
    let remote_voice_seq = Arc::new(AtomicU64::new(0));
    let user_voice_seq = Arc::new(AtomicU64::new(0));
    let live_fallback = Arc::new(AtomicBool::new(false));

    {
        let stop = stop_flag.clone();
        let tx = events_tx.clone();
        let rr = remote_rms.clone();
        let ur = user_rms.clone();
        let rv = remote_vad.clone();
        let uv = user_vad.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(60));
            while !stop.load(Ordering::Relaxed) {
                interval.tick().await;
                let _ = tx.send(EngineEvent::AudioLevels {
                    remote_rms: f32::from_bits(rr.load(Ordering::Relaxed)),
                    user_rms: f32::from_bits(ur.load(Ordering::Relaxed)),
                    remote_vad: rv.load(Ordering::Relaxed),
                    user_vad: uv.load(Ordering::Relaxed),
                });
            }
        });
    }

    let remote_dispatch = spawn_segment_speaker_worker(
        "remote",
        stop_flag.clone(),
        live_fallback.clone(),
        cfg_lock.clone(),
        history_lock.clone(),
        live_ctx_lock.clone(),
        http.clone(),
        events_tx.clone(),
        headphone_player.clone(),
        virtual_mic.clone(),
        ptt_active.clone(),
    );

    let user_dispatch = spawn_segment_speaker_worker(
        "user",
        stop_flag.clone(),
        live_fallback.clone(),
        cfg_lock.clone(),
        history_lock.clone(),
        live_ctx_lock.clone(),
        http.clone(),
        events_tx.clone(),
        headphone_player.clone(),
        virtual_mic.clone(),
        ptt_active.clone(),
    );

    let use_deepgram =
        cfg.asr_provider == "deepgram" && !cfg.deepgram_api_key.trim().is_empty();
    let use_assemblyai =
        cfg.asr_provider == "assemblyai" && !cfg.assemblyai_api_key.trim().is_empty();
    let use_gemini_live =
        cfg.asr_provider == "gemini_live" && !cfg.gemini_api_key.trim().is_empty();

    let mut stream_remote_tx_opt: Option<mpsc::Sender<Vec<u8>>> = None;
    let mut stream_user_tx_opt: Option<mpsc::Sender<Vec<u8>>> = None;

    if use_assemblyai {
        if loopback.is_some() {
            let (r_tx, r_rx) = mpsc::channel::<Vec<u8>>(96);
            let (out_tx, out_rx) = mpsc::unbounded_channel::<StreamingAsrEvent>();
            stream_remote_tx_opt = Some(r_tx);

            let key = cfg.assemblyai_api_key.clone();
            let glossary = cfg.user_glossary.clone();
            let diarize = cfg.multi_speaker_enabled;
            let events_c = events_tx.clone();
            let lb_mode = loopback_mode.clone();
            tokio::spawn(async move {
                if let Err(e) = spawn_assemblyai_stream(key, glossary, diarize, r_rx, out_tx).await {
                    tracing::warn!("AssemblyAI stream (remote) ended: {e}");
                    let _ = events_c.send(EngineEvent::EngineStatus {
                        state: "running".into(),
                        loopback_mode: lb_mode,
                        message: Some(format!("AssemblyAI 連線失敗：{e}")),
                    });
                }
            });
            spawn_streaming_asr_track(
                "remote",
                "assemblyai",
                out_rx,
                remote_pitch_hz.clone(),
                remote_voice_sig.clone(),
                remote_voice_seq.clone(),
                remote_vad.clone(),
                cfg_lock.clone(),
                history_lock.clone(),
                live_ctx_lock.clone(),
                http.clone(),
                events_tx.clone(),
                headphone_player.clone(),
                virtual_mic.clone(),
                ptt_active.clone(),
                stop_flag.clone(),
            );
        }
        if mic.is_some() {
            let (u_tx, u_rx) = mpsc::channel::<Vec<u8>>(96);
            let (out_tx, out_rx) = mpsc::unbounded_channel::<StreamingAsrEvent>();
            stream_user_tx_opt = Some(u_tx);

            let key = cfg.assemblyai_api_key.clone();
            let glossary = cfg.user_glossary.clone();
            tokio::spawn(async move {
                if let Err(e) = spawn_assemblyai_stream(key, glossary, false, u_rx, out_tx).await {
                    tracing::warn!("AssemblyAI stream (user) ended: {e}");
                }
            });
            spawn_streaming_asr_track(
                "user",
                "assemblyai",
                out_rx,
                user_pitch_hz.clone(),
                user_voice_sig.clone(),
                user_voice_seq.clone(),
                user_vad.clone(),
                cfg_lock.clone(),
                history_lock.clone(),
                live_ctx_lock.clone(),
                http.clone(),
                events_tx.clone(),
                headphone_player.clone(),
                virtual_mic.clone(),
                ptt_active.clone(),
                stop_flag.clone(),
            );
        }
    } else if use_deepgram {
        if loopback.is_some() {
            let (r_tx, r_rx) = mpsc::channel::<Vec<u8>>(96);
            let (dg_tx, mut dg_rx) = mpsc::unbounded_channel::<DeepgramTranscript>();
            let (out_tx, out_rx) = mpsc::unbounded_channel::<StreamingAsrEvent>();
            stream_remote_tx_opt = Some(r_tx);

            let key = cfg.deepgram_api_key.clone();
            let lang = cfg.source_lang.clone();
            let glossary = cfg.user_glossary.clone();
            let diarize = cfg.multi_speaker_enabled;
            let events_c = events_tx.clone();
            let lb_mode = loopback_mode.clone();
            tokio::spawn(async move {
                if let Err(e) = spawn_deepgram_stream(key, lang, glossary, diarize, r_rx, dg_tx).await {
                    tracing::warn!("Deepgram stream (remote) ended: {e}");
                    let _ = events_c.send(EngineEvent::EngineStatus {
                        state: "running".into(),
                        loopback_mode: lb_mode,
                        message: Some(format!("Deepgram 連線失敗：{e}")),
                    });
                }
            });
            tokio::spawn(async move {
                while let Some(ev) = dg_rx.recv().await {
                    let _ = out_tx.send(ev.into());
                }
            });
            spawn_streaming_asr_track(
                "remote",
                "deepgram",
                out_rx,
                remote_pitch_hz.clone(),
                remote_voice_sig.clone(),
                remote_voice_seq.clone(),
                remote_vad.clone(),
                cfg_lock.clone(),
                history_lock.clone(),
                live_ctx_lock.clone(),
                http.clone(),
                events_tx.clone(),
                headphone_player.clone(),
                virtual_mic.clone(),
                ptt_active.clone(),
                stop_flag.clone(),
            );
        }
        if mic.is_some() {
            let (u_tx, u_rx) = mpsc::channel::<Vec<u8>>(96);
            let (dg_tx, mut dg_rx) = mpsc::unbounded_channel::<DeepgramTranscript>();
            let (out_tx, out_rx) = mpsc::unbounded_channel::<StreamingAsrEvent>();
            stream_user_tx_opt = Some(u_tx);

            let key = cfg.deepgram_api_key.clone();
            let lang = cfg.user_lang.clone();
            let glossary = cfg.user_glossary.clone();
            tokio::spawn(async move {
                if let Err(e) = spawn_deepgram_stream(key, lang, glossary, false, u_rx, dg_tx).await {
                    tracing::warn!("Deepgram stream (user) ended: {e}");
                }
            });
            tokio::spawn(async move {
                while let Some(ev) = dg_rx.recv().await {
                    let _ = out_tx.send(ev.into());
                }
            });
            spawn_streaming_asr_track(
                "user",
                "deepgram",
                out_rx,
                user_pitch_hz.clone(),
                user_voice_sig.clone(),
                user_voice_seq.clone(),
                user_vad.clone(),
                cfg_lock.clone(),
                history_lock.clone(),
                live_ctx_lock.clone(),
                http.clone(),
                events_tx.clone(),
                headphone_player.clone(),
                virtual_mic.clone(),
                ptt_active.clone(),
                stop_flag.clone(),
            );
        }
    } else if use_gemini_live {
        if loopback.is_some() {
            let (r_tx, r_rx) = mpsc::channel::<Vec<u8>>(96);
            let (out_tx, out_rx) = mpsc::unbounded_channel::<StreamingAsrEvent>();
            stream_remote_tx_opt = Some(r_tx);

            let key = cfg.gemini_api_key.clone();
            let model = cfg.gemini_live_model.clone();
            let vad_ms = cfg.vad_silence_ms;
            let live_glossary = merge_glossaries(&cfg.user_glossary, "");
            let sys_en = capture_system_enabled.clone();
            let r_vad = remote_vad.clone();
            let stop_c = stop_flag.clone();
            let fb_c = live_fallback.clone();
            let events_c = events_tx.clone();
            let lb_mode = loopback_mode.clone();

            tokio::spawn(async move {
                if let Err(e) = spawn_gemini_live_stream(
                    key, model, vad_ms, live_glossary, sys_en, r_vad, r_rx, out_tx, stop_c,
                )
                .await
                {
                    tracing::warn!("Gemini Live (remote) fallback triggered: {e}");
                    fb_c.store(true, Ordering::Relaxed);
                    let _ = events_c.send(EngineEvent::EngineStatus {
                        state: "running".into(),
                        loopback_mode: lb_mode,
                        message: Some(format!(
                            "Gemini Live 串流連線失敗，已自動切換為高速分段模式 ({e})"
                        )),
                    });
                }
            });

            spawn_streaming_asr_track(
                "remote",
                "gemini_live",
                out_rx,
                remote_pitch_hz.clone(),
                remote_voice_sig.clone(),
                remote_voice_seq.clone(),
                remote_vad.clone(),
                cfg_lock.clone(),
                history_lock.clone(),
                live_ctx_lock.clone(),
                http.clone(),
                events_tx.clone(),
                headphone_player.clone(),
                virtual_mic.clone(),
                ptt_active.clone(),
                stop_flag.clone(),
            );
        }

        if mic.is_some() {
            let (u_tx, u_rx) = mpsc::channel::<Vec<u8>>(96);
            let (out_tx, out_rx) = mpsc::unbounded_channel::<StreamingAsrEvent>();
            stream_user_tx_opt = Some(u_tx);

            let key = cfg.gemini_api_key.clone();
            let model = cfg.gemini_live_model.clone();
            let vad_ms = cfg.vad_silence_ms;
            let live_glossary = merge_glossaries(&cfg.user_glossary, "");
            let mic_en = capture_mic_enabled.clone();
            let u_vad = user_vad.clone();
            let stop_c = stop_flag.clone();
            let fb_c = live_fallback.clone();

            tokio::spawn(async move {
                if let Err(e) = spawn_gemini_live_stream(
                    key, model, vad_ms, live_glossary, mic_en, u_vad, u_rx, out_tx, stop_c,
                )
                .await
                {
                    tracing::warn!("Gemini Live (user) fallback triggered: {e}");
                    fb_c.store(true, Ordering::Relaxed);
                }
            });

            spawn_streaming_asr_track(
                "user",
                "gemini_live",
                out_rx,
                user_pitch_hz.clone(),
                user_voice_sig.clone(),
                user_voice_seq.clone(),
                user_vad.clone(),
                cfg_lock.clone(),
                history_lock.clone(),
                live_ctx_lock.clone(),
                http.clone(),
                events_tx.clone(),
                headphone_player.clone(),
                virtual_mic.clone(),
                ptt_active.clone(),
                stop_flag.clone(),
            );
        }
    }

    if loopback.is_some() {
        let stop = stop_flag.clone();
        let dispatch = remote_dispatch.clone();
        let rr = remote_rms.clone();
        let rv = remote_vad.clone();
        let pitch_out = remote_pitch_hz.clone();
        let voice_sig_out = remote_voice_sig.clone();
        let voice_seq_out = remote_voice_seq.clone();
        let sys_enabled = capture_system_enabled.clone();
        let vad_ms = vad_silence_ms.clone();
        let fb = live_fallback.clone();
        let stream_tx = stream_remote_tx_opt.clone();

        std::thread::Builder::new()
            .name("dsp-remote".into())
            .spawn(move || {
                let Ok(mut resampler) = Resampler16k::new(sys_rate) else {
                    return;
                };
                let mut segmenter = SpeechSegmenter::new();
                let mut raw_buf = Vec::with_capacity(512);
                // 2.0-second voiced window prevents single-syllable vowel/emphasis spikes from misidentifying speakers
                let mut pitch_ring: VecDeque<i16> = VecDeque::with_capacity(TARGET_SAMPLE_RATE * 2);
                let mut pitch_tick_samples = 0usize;
                let mut silence_clear_samples = 0usize;
                let mut stream_pre_roll: VecDeque<u8> = VecDeque::with_capacity(6_400);
                let mut stream_silence_samples = 0usize;
                let mut stream_gated = false;

                while !stop.load(Ordering::Relaxed) {
                    segmenter.set_hangover_ms(vad_ms.load(Ordering::Relaxed));
                    raw_buf.clear();
                    while raw_buf.len() < 256 {
                        if let Ok(s) = sys_cons.pop() {
                            raw_buf.push(s);
                        } else {
                            break;
                        }
                    }
                    if !sys_enabled.load(Ordering::Relaxed) {
                        if segmenter.is_in_speech() {
                            segmenter.reset();
                        }
                        pitch_ring.clear();
                        silence_clear_samples = 0;
                        rr.store(0.0f32.to_bits(), Ordering::Relaxed);
                        rv.store(false, Ordering::Relaxed);
                        std::thread::sleep(std::time::Duration::from_millis(12));
                        continue;
                    }
                    if raw_buf.is_empty() {
                        std::thread::sleep(std::time::Duration::from_millis(3));
                        continue;
                    }
                    let pcm16k_f32 = resampler.process(&raw_buf);
                    if pcm16k_f32.is_empty() {
                        continue;
                    }
                    let (rms, segs) = segmenter.push_16k(&pcm16k_f32);
                    let display_rms = compute_rms(&pcm16k_f32).max(rms);
                    let in_speech = segmenter.is_in_speech();
                    rr.store(display_rms.to_bits(), Ordering::Relaxed);
                    rv.store(in_speech, Ordering::Relaxed);

                    if in_speech {
                        silence_clear_samples = 0;
                        for &s in &pcm16k_f32 {
                            if pitch_ring.len() >= TARGET_SAMPLE_RATE * 2 {
                                pitch_ring.pop_front();
                            }
                            pitch_ring.push_back((s.clamp(-1.0, 1.0) * 32767.0) as i16);
                        }
                        pitch_tick_samples += pcm16k_f32.len();
                        if pitch_ring.len() >= 12_800 && pitch_tick_samples >= 6_400 {
                            pitch_tick_samples = 0;
                            let slice: Vec<i16> = pitch_ring.iter().copied().collect();
                            if let Some(sig) = extract_voice_signature(&slice) {
                                pitch_out.store(sig.pitch_hz.to_bits(), Ordering::Relaxed);
                                if let Ok(mut g) = voice_sig_out.lock() {
                                    *g = Some(sig);
                                }
                                voice_seq_out.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    } else if !pitch_ring.is_empty() {
                        silence_clear_samples += pcm16k_f32.len();
                        // Only reset rolling voice window after >= 1.0s of real silence between turns
                        if silence_clear_samples >= TARGET_SAMPLE_RATE {
                            pitch_ring.clear();
                            pitch_tick_samples = 0;
                            silence_clear_samples = 0;
                        }
                    }

                    let streaming_active = stream_tx.is_some() && !fb.load(Ordering::Relaxed);
                    if streaming_active {
                        if let Some(tx) = &stream_tx {
                            let bytes: Vec<u8> = pcm16k_f32
                                .iter()
                                .flat_map(|&s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
                                .collect();
                            if in_speech {
                                stream_silence_samples = 0;
                                if stream_gated && !stream_pre_roll.is_empty() {
                                    let onset: Vec<u8> = stream_pre_roll.drain(..).collect();
                                    let _ = tx.try_send(onset);
                                }
                                stream_gated = false;
                                let _ = tx.try_send(bytes);
                            } else {
                                stream_silence_samples += pcm16k_f32.len();
                                // Stream 1.3s of trailing silence so server VAD triggers TurnComplete cleanly,
                                // then gate dead silence so Live session context doesn't fill with empty noise!
                                if stream_silence_samples <= TARGET_SAMPLE_RATE + TARGET_SAMPLE_RATE / 3 {
                                    let _ = tx.try_send(bytes);
                                } else {
                                    stream_gated = true;
                                    for &b in &bytes {
                                        if stream_pre_roll.len() >= 6_400 {
                                            stream_pre_roll.pop_front();
                                        }
                                        stream_pre_roll.push_back(b);
                                    }
                                }
                            }
                        }
                    } else {
                        for s in segs {
                            dispatch.push(s.pcm_16k, s.is_interim, s.is_rolling_cut);
                        }
                    }
                }
                let streaming_active = stream_tx.is_some() && !fb.load(Ordering::Relaxed);
                if !streaming_active && sys_enabled.load(Ordering::Relaxed) {
                    if let Some(last) = segmenter.flush() {
                        dispatch.push(last.pcm_16k, false, last.is_rolling_cut);
                    }
                }
            })?;
    }

    if mic.is_some() {
        let stop = stop_flag.clone();
        let dispatch = user_dispatch.clone();
        let ur = user_rms.clone();
        let uv = user_vad.clone();
        let pitch_out = user_pitch_hz.clone();
        let voice_sig_out = user_voice_sig.clone();
        let voice_seq_out = user_voice_seq.clone();
        let mic_enabled = capture_mic_enabled.clone();
        let vad_ms = vad_silence_ms.clone();
        let fb = live_fallback.clone();
        let stream_tx = stream_user_tx_opt.clone();

        std::thread::Builder::new()
            .name("dsp-user".into())
            .spawn(move || {
                let Ok(mut resampler) = Resampler16k::new(mic_rate) else {
                    return;
                };
                let mut segmenter = SpeechSegmenter::new();
                let mut raw_buf = Vec::with_capacity(512);
                let mut pitch_ring: VecDeque<i16> = VecDeque::with_capacity(TARGET_SAMPLE_RATE / 2);
                let mut pitch_tick_samples = 0usize;
                let mut stream_pre_roll: VecDeque<u8> = VecDeque::with_capacity(6_400);
                let mut stream_silence_samples = 0usize;
                let mut stream_gated = false;

                while !stop.load(Ordering::Relaxed) {
                    segmenter.set_hangover_ms(vad_ms.load(Ordering::Relaxed));
                    raw_buf.clear();
                    while raw_buf.len() < 256 {
                        if let Ok(s) = mic_dsp_cons.pop() {
                            raw_buf.push(s);
                        } else {
                            break;
                        }
                    }
                    if !mic_enabled.load(Ordering::Relaxed) {
                        if segmenter.is_in_speech() {
                            segmenter.reset();
                        }
                        pitch_ring.clear();
                        ur.store(0.0f32.to_bits(), Ordering::Relaxed);
                        uv.store(false, Ordering::Relaxed);
                        std::thread::sleep(std::time::Duration::from_millis(12));
                        continue;
                    }
                    if raw_buf.is_empty() {
                        std::thread::sleep(std::time::Duration::from_millis(3));
                        continue;
                    }
                    let pcm16k_f32 = resampler.process(&raw_buf);
                    if pcm16k_f32.is_empty() {
                        continue;
                    }
                    let (rms, segs) = segmenter.push_16k(&pcm16k_f32);
                    let display_rms = compute_rms(&pcm16k_f32).max(rms);
                    let in_speech = segmenter.is_in_speech();
                    ur.store(display_rms.to_bits(), Ordering::Relaxed);
                    uv.store(in_speech, Ordering::Relaxed);

                    if in_speech {
                        for &s in &pcm16k_f32 {
                            if pitch_ring.len() >= TARGET_SAMPLE_RATE / 2 {
                                pitch_ring.pop_front();
                            }
                            pitch_ring.push_back((s.clamp(-1.0, 1.0) * 32767.0) as i16);
                        }
                        pitch_tick_samples += pcm16k_f32.len();
                        if pitch_ring.len() >= 3_200 && pitch_tick_samples >= 2_880 {
                            pitch_tick_samples = 0;
                            let slice: Vec<i16> = pitch_ring.iter().copied().collect();
                            if let Some(sig) = extract_voice_signature(&slice) {
                                pitch_out.store(sig.pitch_hz.to_bits(), Ordering::Relaxed);
                                if let Ok(mut g) = voice_sig_out.lock() {
                                    *g = Some(sig);
                                }
                                voice_seq_out.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    } else if !pitch_ring.is_empty() {
                        pitch_ring.clear();
                        pitch_tick_samples = 0;
                    }

                    let streaming_active = stream_tx.is_some() && !fb.load(Ordering::Relaxed);
                    if streaming_active {
                        if let Some(tx) = &stream_tx {
                            let bytes: Vec<u8> = pcm16k_f32
                                .iter()
                                .flat_map(|&s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
                                .collect();
                            if in_speech {
                                stream_silence_samples = 0;
                                if stream_gated && !stream_pre_roll.is_empty() {
                                    let onset: Vec<u8> = stream_pre_roll.drain(..).collect();
                                    let _ = tx.try_send(onset);
                                }
                                stream_gated = false;
                                let _ = tx.try_send(bytes);
                            } else {
                                stream_silence_samples += pcm16k_f32.len();
                                // Stream 1.3s of trailing silence so server VAD triggers TurnComplete cleanly,
                                // then gate dead silence so Live session context doesn't fill with empty noise!
                                if stream_silence_samples <= TARGET_SAMPLE_RATE + TARGET_SAMPLE_RATE / 3 {
                                    let _ = tx.try_send(bytes);
                                } else {
                                    stream_gated = true;
                                    for &b in &bytes {
                                        if stream_pre_roll.len() >= 6_400 {
                                            stream_pre_roll.pop_front();
                                        }
                                        stream_pre_roll.push_back(b);
                                    }
                                }
                            }
                        }
                    } else {
                        for s in segs {
                            dispatch.push(s.pcm_16k, s.is_interim, s.is_rolling_cut);
                        }
                    }
                }
                let streaming_active = stream_tx.is_some() && !fb.load(Ordering::Relaxed);
                if !streaming_active && mic_enabled.load(Ordering::Relaxed) {
                    if let Some(last) = segmenter.flush() {
                        dispatch.push(last.pcm_16k, false, last.is_rolling_cut);
                    }
                }
            })?;
    }

    Ok(SessionHandle {
        stop_flag,
        capture_system_enabled,
        capture_mic_enabled,
        vad_silence_ms,
        virtual_mic,
        headphone_player,
        _loopback: loopback,
        _mic: mic,
    })
}

fn turn_id_for_index(base_id: &str, idx: usize) -> String {
    if idx == 0 {
        base_id.to_string()
    } else {
        format!("{base_id}_{idx}")
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_segment_speaker_worker(
    speaker: &'static str,
    stop_flag: Arc<AtomicBool>,
    live_fallback: Arc<AtomicBool>,
    cfg_lock: Arc<RwLock<EngineConfig>>,
    history_lock: Arc<RwLock<VecDeque<TranscriptEntry>>>,
    live_ctx_lock: Arc<RwLock<LiveContextState>>,
    http: reqwest::Client,
    events_tx: broadcast::Sender<EngineEvent>,
    hp: Option<Arc<HeadphonePlayer>>,
    vm: Option<Arc<VirtualMicMixer>>,
    ptt: Arc<AtomicBool>,
) -> SpeakerSegmentDispatch {
    let (final_tx, mut final_rx) = mpsc::unbounded_channel::<(Vec<i16>, bool, Instant)>();
    let interim_slot = Arc::new(StdMutex::new(None::<(Vec<i16>, Instant)>));
    let interim_notify = Arc::new(Notify::new());
    let generation = Arc::new(AtomicU64::new(0));

    let active_id = Arc::new(tokio::sync::Mutex::new(Uuid::new_v4().to_string()));
    let pending_state = Arc::new(tokio::sync::Mutex::new(None::<PendingUtterance>));
    let pitch_tracker = Arc::new(tokio::sync::Mutex::new(SpeakerPitchTracker::new()));
    let inflight_interim_abort =
        Arc::new(StdMutex::new(None::<(tokio::task::AbortHandle, Instant)>));

    // Task A: Finalized utterances (translation-first SSE + coherent retroactive merging)
    {
        let stop = stop_flag.clone();
        let fb = live_fallback.clone();
        let cfg_lock = cfg_lock.clone();
        let history_lock = history_lock.clone();
        let live_ctx_lock = live_ctx_lock.clone();
        let http = http.clone();
        let events_tx = events_tx.clone();
        let active_id = active_id.clone();
        let pending_state = pending_state.clone();
        let pitch_tracker = pitch_tracker.clone();
        let abort_slot = inflight_interim_abort.clone();

        tokio::spawn(async move {
            let mut last_final_at: Option<Instant> = None;

            while let Some((pcm16k, is_rolling_cut, captured_at)) = final_rx.recv().await {
                if let Ok(mut guard) = abort_slot.lock() {
                    if let Some((handle, _)) = guard.take() {
                        handle.abort();
                    }
                }
                if stop.load(Ordering::Relaxed) && pcm16k.is_empty() {
                    continue;
                }
                let current_cfg = cfg_lock.read().await.clone();
                let handled_by_stream = (current_cfg.asr_provider == "deepgram"
                    && !current_cfg.deepgram_api_key.trim().is_empty())
                    || (current_cfg.asr_provider == "assemblyai"
                        && !current_cfg.assemblyai_api_key.trim().is_empty())
                    || (current_cfg.asr_provider == "gemini_live"
                        && !current_cfg.gemini_api_key.trim().is_empty()
                        && !fb.load(Ordering::Relaxed));
                if handled_by_stream {
                    continue;
                }

                let voice_sig = extract_voice_signature(&pcm16k);
                let pitch_hz = voice_sig.as_ref().map(|s| s.pitch_hz);
                let (current_speaker, default_tag, roster_hint) = if speaker == "remote" {
                    if !current_cfg.multi_speaker_enabled {
                        ("A".to_string(), "A".to_string(), String::new())
                    } else {
                        let tr = pitch_tracker.lock().await;
                        (
                            tr.current_speaker(),
                            tr.suggest_label_with_voice(voice_sig.as_ref(), pitch_hz),
                            tr.format_roster_hint(),
                        )
                    }
                } else {
                    ("ME".to_string(), "ME".to_string(), String::new())
                };

                let (merge_ctx, retro_candidate) = {
                    let guard = pending_state.lock().await;
                    if current_cfg.smart_sentence_merge {
                        let direct = guard.as_ref().and_then(|p| {
                            if (!p.is_complete || p.was_rolling_cut)
                                && p.speaker_label == default_tag
                                && p.updated_at.elapsed().as_secs() < 8
                                && p.original.len() < 450
                            {
                                Some((p.id.clone(), p.original.clone()))
                            } else {
                                None
                            }
                        });
                        let retro = if direct.is_none() {
                            guard.as_ref().and_then(|p| {
                                if p.speaker_label == default_tag
                                    && p.updated_at.elapsed().as_secs() < 4
                                    && p.original.len() < 320
                                {
                                    Some((
                                        p.id.clone(),
                                        p.speaker_label.clone(),
                                        p.original.clone(),
                                    ))
                                } else {
                                    None
                                }
                            })
                        } else {
                            None
                        };
                        (direct, retro)
                    } else {
                        (None, None)
                    }
                };

                let base_id = {
                    let mut id_guard = active_id.lock().await;
                    let resolved = if let Some((prev_id, _)) = &merge_ctx {
                        prev_id.clone()
                    } else {
                        id_guard.clone()
                    };
                    *id_guard = Uuid::new_v4().to_string();
                    resolved
                };

                let recent_context =
                    build_recent_context(&history_lock, merge_ctx.as_ref().map(|(id, _)| id.as_str()))
                        .await;

                let wav = encode_wav_16k_mono(&pcm16k);
                let (src_lang, tgt_lang, role) = if speaker == "remote" {
                    (
                        current_cfg.source_lang.clone(),
                        current_cfg.target_lang.clone(),
                        "remote meeting speaker",
                    )
                } else {
                    (
                        current_cfg.user_lang.clone(),
                        current_cfg.outgoing_target_lang.clone(),
                        "local user microphone",
                    )
                };

                let base_id_stream = base_id.clone();
                let events_stream = events_tx.clone();
                let res = stream_transcribe_and_translate_segment(
                    &http,
                    &current_cfg,
                    &wav,
                    &src_lang,
                    &tgt_lang,
                    role,
                    &default_tag,
                    &roster_hint,
                    pitch_hz,
                    merge_ctx.as_ref().map(|(_, prev)| prev.as_str()),
                    &recent_context,
                    false,
                    current_cfg.multi_speaker_enabled,
                    |partial_turns| {
                        let lat = captured_at.elapsed().as_millis() as u64;
                        for (idx, turn) in partial_turns.into_iter().enumerate() {
                            let lbl = if speaker == "remote" && !current_cfg.multi_speaker_enabled {
                                "A".to_string()
                            } else if merge_ctx.is_some() {
                                default_tag.clone()
                            } else {
                                turn.speaker_label
                            };
                            let entry = TranscriptEntry {
                                id: turn_id_for_index(&base_id_stream, idx),
                                speaker: speaker.to_string(),
                                speaker_label: Some(lbl),
                                pitch_hz,
                                intent: None,
                                original: turn.original,
                                translated: turn.translated,
                                timestamp_ms: Utc::now().timestamp_millis(),
                            };
                            let _ = events_stream.send(EngineEvent::Transcript {
                                entry,
                                is_final: false,
                                latency_ms: lat,
                            });
                        }
                    },
                )
                .await;

                match res {
                    Ok(mut turns) if !turns.is_empty() => {
                        let latency_ms = captured_at.elapsed().as_millis() as u64;
                        let turn_count = turns.len();

                        // Enforce single speaker or anti-flicker stability on short continuous clips
                        for turn in &mut turns {
                            if speaker == "remote" && !current_cfg.multi_speaker_enabled {
                                turn.speaker_label = "A".to_string();
                            } else if merge_ctx.is_some() {
                                turn.speaker_label = default_tag.clone();
                            } else if speaker == "remote"
                                && turn_count == 1
                                && turn.speaker_label != current_speaker
                                && pcm16k.len() < 20_800
                                && last_final_at
                                    .map(|t| t.elapsed().as_millis() < 1_500)
                                    .unwrap_or(false)
                                && pitch_tracker.lock().await.is_consistent_with_voice(
                                    &current_speaker,
                                    voice_sig.as_ref(),
                                    pitch_hz,
                                )
                            {
                                turn.speaker_label = current_speaker.clone();
                            }
                        }
                        last_final_at = Some(Instant::now());

                        let mut last_turn_summary: Option<(String, String, String, bool)> = None;

                        for (idx, turn) in turns.into_iter().enumerate() {
                            let tid = turn_id_for_index(&base_id, idx);
                            if speaker == "remote" && current_cfg.multi_speaker_enabled {
                                pitch_tracker.lock().await.observe_voice(
                                    &turn.speaker_label,
                                    voice_sig.as_ref(),
                                    pitch_hz,
                                    &turn.original,
                                    pcm16k.len(),
                                );
                            }
                            let is_last = idx + 1 == turn_count;
                            let effective_complete =
                                turn.is_complete && !(is_rolling_cut && is_last);
                            let intent = if speaker == "remote" {
                                detect_utterance_intent(&turn.original, &turn.translated)
                            } else {
                                None
                            };

                            let entry = TranscriptEntry {
                                id: tid.clone(),
                                speaker: speaker.to_string(),
                                speaker_label: Some(turn.speaker_label.clone()),
                                pitch_hz,
                                intent,
                                original: turn.original.clone(),
                                translated: turn.translated.clone(),
                                timestamp_ms: Utc::now().timestamp_millis(),
                            };

                            let _ = events_tx.send(EngineEvent::Transcript {
                                entry: entry.clone(),
                                is_final: true,
                                latency_ms,
                            });
                            record_finalized_and_maybe_summarize(
                                &history_lock,
                                &live_ctx_lock,
                                &cfg_lock,
                                &http,
                                &events_tx,
                                entry,
                            )
                            .await;

                            if effective_complete || !current_cfg.smart_sentence_merge {
                                maybe_dispatch_tts(
                                    speaker,
                                    &turn.translated,
                                    &current_cfg,
                                    &http,
                                    &events_tx,
                                    &hp,
                                    &vm,
                                    &ptt,
                                )
                                .await;
                            }

                            last_turn_summary = Some((
                                tid,
                                turn.speaker_label,
                                turn.original,
                                effective_complete,
                            ));
                        }

                        // Case B: Non-blocking retroactive continuation merge
                        if merge_ctx.is_none() && turn_count == 1 {
                            if let (
                                Some((prev_id, prev_lbl, prev_orig)),
                                Some((new_tid, new_lbl, new_orig, new_comp)),
                            ) = (retro_candidate, last_turn_summary.as_ref())
                            {
                                if prev_lbl == *new_lbl
                                    && prev_orig.len() + new_orig.len() < 360
                                    && starts_as_continuation(new_orig)
                                {
                                    let http_m = http.clone();
                                    let cfg_m = current_cfg.clone();
                                    let new_orig_m = new_orig.clone();
                                    let new_tid_m = new_tid.clone();
                                    let new_lbl_m = new_lbl.clone();
                                    let new_comp_m = *new_comp;
                                    let src_m = src_lang.clone();
                                    let tgt_m = tgt_lang.clone();
                                    let events_m = events_tx.clone();
                                    let hist_m = history_lock.clone();
                                    let pending_m = pending_state.clone();

                                    tokio::spawn(async move {
                                        if let Ok((merged_orig, merged_trans)) = refine_coherent_merge(
                                            &http_m,
                                            &cfg_m,
                                            &prev_orig,
                                            &new_orig_m,
                                            &src_m,
                                            &tgt_m,
                                        )
                                        .await
                                        {
                                            let intent = if speaker == "remote" {
                                                detect_utterance_intent(&merged_orig, &merged_trans)
                                            } else {
                                                None
                                            };
                                            let refined = TranscriptEntry {
                                                id: prev_id.clone(),
                                                speaker: speaker.to_string(),
                                                speaker_label: Some(prev_lbl),
                                                pitch_hz,
                                                intent,
                                                original: merged_orig.clone(),
                                                translated: merged_trans.clone(),
                                                timestamp_ms: Utc::now().timestamp_millis(),
                                            };
                                            let _ = events_m.send(EngineEvent::Transcript {
                                                entry: refined.clone(),
                                                is_final: true,
                                                latency_ms: captured_at.elapsed().as_millis() as u64,
                                            });
                                            upsert_history(&hist_m, refined).await;
                                            remove_history(&hist_m, &new_tid_m).await;
                                            let _ = events_m.send(EngineEvent::TranscriptRemove {
                                                id: new_tid_m,
                                            });

                                            let mut p_guard = pending_m.lock().await;
                                            *p_guard = Some(PendingUtterance {
                                                id: prev_id,
                                                speaker_label: new_lbl_m,
                                                original: merged_orig,
                                                updated_at: Instant::now(),
                                                is_complete: new_comp_m,
                                                was_rolling_cut: is_rolling_cut,
                                            });
                                        }
                                    });
                                }
                            }
                        }

                        if let Some((tid, lbl, orig, comp)) = last_turn_summary {
                            let mut p_guard = pending_state.lock().await;
                            if current_cfg.smart_sentence_merge {
                                *p_guard = Some(PendingUtterance {
                                    id: tid,
                                    speaker_label: lbl,
                                    original: orig,
                                    updated_at: Instant::now(),
                                    is_complete: comp,
                                    was_rolling_cut: is_rolling_cut,
                                });
                            } else {
                                *p_guard = None;
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        tracing::warn!("Final ASR/Translate error ({speaker}): {e}");
                        let _ = events_tx.send(EngineEvent::EngineStatus {
                            state: "running".into(),
                            loopback_mode: "active".into(),
                            message: Some(format!("AI 辨識提示: {e}")),
                        });
                    }
                }
            }
        });
    }

    // Task B: Latest-wins Interim SSE preview worker (ultra-fast translation-first streaming)
    {
        let stop = stop_flag;
        let slot = interim_slot.clone();
        let notify = interim_notify.clone();
        let generation = generation.clone();
        let cfg_lock = cfg_lock;
        let history_lock = history_lock;
        let http = http;
        let events_tx = events_tx;
        let active_id = active_id;
        let pending_state = pending_state;
        let pitch_tracker = pitch_tracker;
        let abort_slot = inflight_interim_abort.clone();

        tokio::spawn(async move {
            loop {
                while let Some((pcm16k, captured_at)) = slot.lock().ok().and_then(|mut g| g.take()) {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let current_cfg = cfg_lock.read().await.clone();
                    let handled_by_stream = (current_cfg.asr_provider == "deepgram"
                        && !current_cfg.deepgram_api_key.trim().is_empty())
                        || (current_cfg.asr_provider == "assemblyai"
                            && !current_cfg.assemblyai_api_key.trim().is_empty())
                        || (current_cfg.asr_provider == "gemini_live"
                            && !current_cfg.gemini_api_key.trim().is_empty()
                            && !live_fallback.load(Ordering::Relaxed));
                    if handled_by_stream {
                        continue;
                    }

                    let gen_snapshot = generation.load(Ordering::SeqCst);
                    let http_c = http.clone();
                    let events_c = events_tx.clone();
                    let active_id_c = active_id.clone();
                    let pending_c = pending_state.clone();
                    let tracker_c = pitch_tracker.clone();
                    let hist_c = history_lock.clone();
                    let gen_c = generation.clone();

                    let join_handle = tokio::spawn(async move {
                        let voice_sig = extract_voice_signature(&pcm16k);
                        let pitch_hz = voice_sig.as_ref().map(|s| s.pitch_hz);
                        let (default_tag, roster_hint) = if speaker == "remote" {
                            if !current_cfg.multi_speaker_enabled {
                                ("A".to_string(), String::new())
                            } else {
                                let tr = tracker_c.lock().await;
                                (
                                    tr.suggest_label_with_voice(voice_sig.as_ref(), pitch_hz),
                                    tr.format_roster_hint(),
                                )
                            }
                        } else {
                            ("ME".to_string(), String::new())
                        };

                        let merge_ctx = {
                            let guard = pending_c.lock().await;
                            if current_cfg.smart_sentence_merge {
                                guard.as_ref().and_then(|p| {
                                    if (!p.is_complete || p.was_rolling_cut)
                                        && p.speaker_label == default_tag
                                        && p.updated_at.elapsed().as_secs() < 8
                                        && p.original.len() < 450
                                    {
                                        Some((p.id.clone(), p.original.clone()))
                                    } else {
                                        None
                                    }
                                })
                            } else {
                                None
                            }
                        };

                        let base_id = if let Some((prev_id, _)) = &merge_ctx {
                            prev_id.clone()
                        } else {
                            active_id_c.lock().await.clone()
                        };

                        let recent_ctx = build_recent_context(
                            &hist_c,
                            merge_ctx.as_ref().map(|(id, _)| id.as_str()),
                        )
                        .await;

                        let wav = encode_wav_16k_mono(&pcm16k);
                        let (src_lang, tgt_lang, role) = if speaker == "remote" {
                            (
                                current_cfg.source_lang.clone(),
                                current_cfg.target_lang.clone(),
                                "remote meeting speaker",
                            )
                        } else {
                            (
                                current_cfg.user_lang.clone(),
                                current_cfg.outgoing_target_lang.clone(),
                                "local user microphone",
                            )
                        };

                        let base_id_s = base_id.clone();
                        let events_s = events_c.clone();
                        let gen_s = gen_c.clone();

                        let res = stream_transcribe_and_translate_segment(
                            &http_c,
                            &current_cfg,
                            &wav,
                            &src_lang,
                            &tgt_lang,
                            role,
                            &default_tag,
                            &roster_hint,
                            pitch_hz,
                            merge_ctx.as_ref().map(|(_, prev)| prev.as_str()),
                            &recent_ctx,
                            true,
                            current_cfg.multi_speaker_enabled,
                            |partial_turns| {
                                if gen_s.load(Ordering::SeqCst) != gen_snapshot {
                                    return;
                                }
                                let lat = captured_at.elapsed().as_millis() as u64;
                                for (idx, turn) in partial_turns.into_iter().enumerate() {
                                    let lbl =
                                        if speaker == "remote" && !current_cfg.multi_speaker_enabled
                                        {
                                            "A".to_string()
                                        } else if merge_ctx.is_some() {
                                            default_tag.clone()
                                        } else {
                                            turn.speaker_label
                                        };
                                    let entry = TranscriptEntry {
                                        id: turn_id_for_index(&base_id_s, idx),
                                        speaker: speaker.to_string(),
                                        speaker_label: Some(lbl),
                                        pitch_hz,
                                        intent: None,
                                        original: turn.original,
                                        translated: turn.translated,
                                        timestamp_ms: Utc::now().timestamp_millis(),
                                    };
                                    let _ = events_s.send(EngineEvent::Transcript {
                                        entry,
                                        is_final: false,
                                        latency_ms: lat,
                                    });
                                }
                            },
                        )
                        .await;

                        if let Err(e) = res {
                            tracing::debug!("Interim SSE skipped/errored ({speaker}): {e}");
                        }
                    });

                    if let Ok(mut guard) = abort_slot.lock() {
                        *guard = Some((join_handle.abort_handle(), Instant::now()));
                    }
                    let _ = join_handle.await;
                    if let Ok(mut guard) = abort_slot.lock() {
                        *guard = None;
                    }
                }
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                notify.notified().await;
            }
        });
    }

    SpeakerSegmentDispatch {
        final_tx,
        interim_slot,
        interim_notify,
        generation,
        inflight_interim_abort,
    }
}

struct InterimTransJob {
    id: String,
    original: String,
    speaker_label: String,
    pitch_hz: Option<f32>,
    src_lang: String,
    tgt_lang: String,
    recent_context: String,
    draft_prefix: Option<String>,
    glossary_hint: String,
    gen_snapshot: u64,
}

struct FinalizeTurnJob {
    id: String,
    original: String,
    speaker_label: String,
    pitch_hz: Option<f32>,
    started_at: Instant,
    /// When the last ASR text for this turn arrived (≈ end of the speaker's words); used for latency logging.
    last_asr_at: Instant,
}

pub fn append_transcript_delta(acc: &mut String, delta: &str) {
    if delta.is_empty() {
        return;
    }
    if acc.is_empty() {
        // A turn never starts with stray sentence punctuation (it belongs to the previous sentence).
        let lead = delta
            .trim_start()
            .trim_start_matches(|c: char| {
                matches!(c, '.' | ',' | ';' | ':' | '?' | '!' | '。' | '，' | '、' | '；' | '：' | '？' | '！')
            })
            .trim_start();
        acc.push_str(lead);
        return;
    }
    let last_ch = acc.chars().last();
    let first_ch = delta.chars().next();
    let needs_space = match (last_ch, first_ch) {
        (Some(l), Some(f)) => {
            !l.is_whitespace()
                && !f.is_whitespace()
                && matches!(l, ',' | '.' | '?' | '!' | ':' | ';')
                && f.is_ascii_alphanumeric()
        }
        _ => false,
    };
    if needs_space {
        acc.push(' ');
    }
    acc.push_str(delta);
}

fn join_utterance_text(prev: &str, next: &str) -> String {
    let p = prev.trim();
    let n = next.trim();
    if p.is_empty() {
        return n.to_string();
    }
    if n.is_empty() {
        return p.to_string();
    }
    let mut out = p.to_string();
    let needs_space = match (p.chars().last(), n.chars().next()) {
        (Some(l), Some(f)) => {
            !l.is_whitespace()
                && !f.is_whitespace()
                && (l.is_ascii_alphanumeric() || matches!(l, ',' | '.' | '?' | '!' | ':' | ';'))
                && f.is_ascii_alphanumeric()
        }
        _ => false,
    };
    if needs_space {
        out.push(' ');
    }
    out.push_str(n);
    out
}

fn is_cjk_char(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x30FF | 0xAC00..=0xD7AF)
}

fn is_abbreviation_before_dot(prefix_without_dot: &str) -> bool {
    let last_word = prefix_without_dot
        .split_whitespace()
        .last()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphabetic() && c != '.');
    if last_word.is_empty() {
        return false;
    }
    // Single initial ("A.", "U.S.")
    if last_word.len() == 1 || last_word.contains('.') {
        return true;
    }
    const ABBREVS: &[&str] = &[
        "mr", "mrs", "ms", "dr", "prof", "sr", "jr", "st", "vs", "etc", "eg", "ie", "fig", "no",
        "inc", "ltd", "corp", "co", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep", "sept",
        "oct", "nov", "dec", "est", "approx", "dept",
    ];
    ABBREVS.iter().any(|&a| a.eq_ignore_ascii_case(last_word))
}

fn ends_with_complete_sentence(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Some(last_ch) = trimmed.chars().last() else {
        return false;
    };
    if !matches!(last_ch, '.' | '?' | '!' | '。' | '？' | '！') {
        return false;
    }
    if last_ch == '.' {
        let without_dot = &trimmed[..trimmed.len() - 1];
        if is_abbreviation_before_dot(without_dot) {
            return false;
        }
    }
    true
}

/// Splits continuous live transcript ONLY at complete semantic sentence boundaries (or long conjunction clauses):
/// - Preserves full 1-2 sentence meaning (>= 60 chars for statements, >= 24 chars for questions)
/// - Waits until the next sentence has clearly begun (>= 10 chars) so words/abbreviations are NEVER sliced in half!
pub fn split_completed_sentence_prefix(text: &str) -> Option<(String, String)> {
    let trimmed_start = text.trim_start();
    if trimmed_start.is_empty() {
        return None;
    }

    let cjk_count = |s: &str| s.chars().filter(|&c| is_cjk_char(c)).count();
    let indices: Vec<(usize, char)> = trimmed_start.char_indices().collect();

    // Rule A: Scan forward for the first cohesive, semantically complete sentence (>= 60 chars / 20 CJK, or >= 24 chars for '?')
    // once the following sentence has clearly started (>= 10 chars / 4 CJK)
    for pos in 0..indices.len() {
        let (byte_idx, ch) = indices[pos];
        if !matches!(ch, '.' | '?' | '!' | '。' | '？' | '！') {
            continue;
        }
        let next_pos = pos + 1;
        if next_pos >= indices.len() {
            continue;
        }
        let prev_ch = if pos > 0 { Some(indices[pos - 1].1) } else { None };
        let next_ch = indices[next_pos].1;

        if ch == '.' {
            if prev_ch.map(|c| c.is_ascii_digit()).unwrap_or(false) && next_ch.is_ascii_digit() {
                continue;
            }
            if !next_ch.is_whitespace() {
                continue;
            }
            if is_abbreviation_before_dot(&trimmed_start[..byte_idx]) {
                continue;
            }
        } else if matches!(ch, '?' | '!') && !next_ch.is_whitespace() && !is_cjk_char(next_ch) {
            continue;
        }

        let end_byte = byte_idx + ch.len_utf8();
        let prefix = trimmed_start[..end_byte].trim();
        let remainder = trimmed_start[end_byte..].trim_start();
        if remainder.chars().count() < 8 && cjk_count(remainder) < 3 {
            continue;
        }

        let is_question = matches!(ch, '?' | '？');
        let enough_prefix = if is_question {
            prefix.chars().count() >= 20 || cjk_count(prefix) >= 7
        } else {
            prefix.chars().count() >= 38 || cjk_count(prefix) >= 14
        };
        if enough_prefix {
            return Some((prefix.to_string(), remainder.to_string()));
        }
    }

    // Rule B: Completed single/double sentence right at trailing sentence terminator
    let trimmed = trimmed_start.trim_end();
    if ends_with_complete_sentence(trimmed)
        && (trimmed.chars().count() >= 95 || cjk_count(trimmed) >= 32)
    {
        return Some((trimmed.to_string(), String::new()));
    }

    // Rule C: Unpunctuated long monologue (>= 185 chars) -> split ONLY at a major conjunction clause boundary
    let total_chars = trimmed_start.chars().count();
    if total_chars >= 185 || cjk_count(trimmed_start) >= 58 {
        const CLAUSE_STARTERS: &[&str] = &[
            "and ", "but ", "so ", "because ", "which ", "while ", "although ", "however ",
            "whereas ", "而且", "所以", "但是", "不過", "然後", "同時", "另外",
        ];
        for pos in (0..indices.len()).rev() {
            if pos < 85 && cjk_count(&trimmed_start[..indices[pos].0]) < 25 {
                break;
            }
            let (byte_idx, ch) = indices[pos];
            if !matches!(ch, ',' | ';' | '，' | '；') {
                continue;
            }
            if pos + 1 >= indices.len() {
                continue;
            }
            let prev_ch = indices[pos - 1].1;
            let next_ch = indices[pos + 1].1;
            if ch == ',' && prev_ch.is_ascii_digit() && next_ch.is_ascii_digit() {
                continue;
            }
            let end_byte = byte_idx + ch.len_utf8();
            let prefix = trimmed_start[..end_byte].trim();
            let remainder = trimmed_start[end_byte..].trim_start();
            let rem_lower = remainder.to_lowercase();
            if remainder.chars().count() >= 16
                && CLAUSE_STARTERS.iter().any(|s| rem_lower.starts_with(s))
            {
                return Some((prefix.to_string(), remainder.to_string()));
            }
        }
    }

    // Rule D: Safety valve for very long unpunctuated run-on (>= 240 chars) on comma/semicolon
    if total_chars >= 240 || cjk_count(trimmed_start) >= 75 {
        for pos in (0..indices.len()).rev() {
            if pos < 110 && cjk_count(&trimmed_start[..indices[pos].0]) < 35 {
                break;
            }
            let (byte_idx, ch) = indices[pos];
            if !matches!(ch, ',' | ';' | '，' | '、' | '；') {
                continue;
            }
            if pos + 1 >= indices.len() {
                continue;
            }
            let prev_ch = indices[pos - 1].1;
            let next_ch = indices[pos + 1].1;
            if ch == ',' && prev_ch.is_ascii_digit() && next_ch.is_ascii_digit() {
                continue;
            }
            let end_byte = byte_idx + ch.len_utf8();
            let prefix = trimmed_start[..end_byte].trim();
            let remainder = trimmed_start[end_byte..].trim_start();
            if remainder.chars().count() >= 15 || cjk_count(remainder) >= 6 {
                return Some((prefix.to_string(), remainder.to_string()));
            }
        }
    }

    None
}

#[allow(clippy::too_many_arguments)]
fn spawn_streaming_asr_track(
    speaker: &'static str,
    provider_kind: &'static str,
    mut out_rx: mpsc::UnboundedReceiver<StreamingAsrEvent>,
    latest_pitch: Arc<AtomicU32>,
    latest_voice_sig: Arc<StdMutex<Option<VoiceSignature>>>,
    _latest_voice_seq: Arc<AtomicU64>,
    vad_active: Arc<AtomicBool>,
    cfg_lock: Arc<RwLock<EngineConfig>>,
    history_lock: Arc<RwLock<VecDeque<TranscriptEntry>>>,
    live_ctx_lock: Arc<RwLock<LiveContextState>>,
    http: reqwest::Client,
    events_tx: broadcast::Sender<EngineEvent>,
    hp: Option<Arc<HeadphonePlayer>>,
    vm: Option<Arc<VirtualMicMixer>>,
    ptt: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
) {
    // Cache maps turn_id -> (source_text_translated, translated_text, is_stream_complete)
    // Only `is_stream_complete == true` qualifies for 0ms skip-HTTP finalization so mid-SSE partials never truncate!
    let trans_cache: Arc<StdMutex<HashMap<String, (String, String, bool)>>> =
        Arc::new(StdMutex::new(HashMap::new()));
    let trans_slot: Arc<StdMutex<Option<InterimTransJob>>> = Arc::new(StdMutex::new(None));
    let trans_notify = Arc::new(Notify::new());
    let trans_gen = Arc::new(AtomicU64::new(0));
    let (final_job_tx, mut final_job_rx) = mpsc::unbounded_channel::<FinalizeTurnJob>();

    // Worker 1: Uninterrupted Latest-Wins Incremental SSE Translation
    // Runs each ~350ms request to completion WITHOUT premature abort so Chinese tokens appear immediately!
    {
        let stop = stop_flag.clone();
        let slot = trans_slot.clone();
        let notify = trans_notify.clone();
        let gen = trans_gen.clone();
        let cache = trans_cache.clone();
        let cfg_c = cfg_lock.clone();
        let http_c = http.clone();
        let events_c = events_tx.clone();

        tokio::spawn(async move {
            loop {
                while let Some(job) = slot.lock().ok().and_then(|mut g| g.take()) {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if gen.load(Ordering::SeqCst) != job.gen_snapshot {
                        continue;
                    }
                    let cfg = cfg_c.read().await.clone();
                    let id_s = job.id.clone();
                    let orig_s = job.original.clone();
                    let lbl_s = job.speaker_label.clone();
                    let pitch = job.pitch_hz;
                    let req_started = Instant::now();
                    let gen_snap = job.gen_snapshot;
                    let cache_t = cache.clone();
                    let events_t = events_c.clone();
                    let gen_t = gen.clone();

                    let cache_done = cache.clone();
                    if let Ok(full_trans) = stream_translate_text_with_options(
                        &http_c,
                        &cfg,
                        &job.original,
                        &job.src_lang,
                        &job.tgt_lang,
                        &job.recent_context,
                        job.draft_prefix.as_deref(),
                        &job.glossary_hint,
                        false,
                        |partial_trans| {
                            if let Ok(mut map) = cache_t.lock() {
                                if map.len() > 48 {
                                    map.clear();
                                }
                                map.insert(
                                    id_s.clone(),
                                    (orig_s.clone(), partial_trans.to_string(), false),
                                );
                            }
                            if gen_t.load(Ordering::SeqCst) != gen_snap {
                                return;
                            }
                            let _ = events_t.send(EngineEvent::Transcript {
                                entry: TranscriptEntry {
                                    id: id_s.clone(),
                                    speaker: speaker.to_string(),
                                    speaker_label: Some(lbl_s.clone()),
                                    pitch_hz: pitch,
                                    intent: None,
                                    original: orig_s.clone(),
                                    translated: partial_trans.to_string(),
                                    timestamp_ms: Utc::now().timestamp_millis(),
                                },
                                is_final: false,
                                latency_ms: req_started.elapsed().as_millis() as u64,
                            });
                        },
                    )
                    .await
                    {
                        if !full_trans.is_empty() {
                            if let Ok(mut map) = cache_done.lock() {
                                map.insert(job.id, (job.original, full_trans, true));
                            }
                        }
                    }
                }
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                notify.notified().await;
            }
        });
    }

    // Worker 2: Parallel 4-Way Finalization Pool (Zero Head-of-Line Blocking + 0ms Cache Hit)
    {
        let stop = stop_flag.clone();
        let cfg_c = cfg_lock.clone();
        let hist_c = history_lock.clone();
        let live_ctx_c = live_ctx_lock.clone();
        let http_c = http.clone();
        let events_c = events_tx.clone();
        let cache_c = trans_cache.clone();
        let sem = Arc::new(tokio::sync::Semaphore::new(4));
        // Finals are translated in parallel but PUBLISHED strictly in spoken order (job sequence number).
        let emit_next = Arc::new(AtomicU64::new(0));
        let emit_notify = Arc::new(Notify::new());
        let mut next_seq: u64 = 0;

        tokio::spawn(async move {
            while let Some(job) = final_job_rx.recv().await {
                if stop.load(Ordering::Relaxed) && job.original.is_empty() {
                    continue;
                }
                let my_seq = next_seq;
                next_seq += 1;

                let (cached_src, cached_trans, cached_complete) = cache_c
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&job.id).cloned())
                    .unwrap_or_default();

                // Create the bubble now, in spoken order (even before any translation exists), so parallel
                // translations can never reorder the conversation on screen.
                {
                    let _ = events_c.send(EngineEvent::Transcript {
                        entry: TranscriptEntry {
                            id: job.id.clone(),
                            speaker: speaker.to_string(),
                            speaker_label: Some(job.speaker_label.clone()),
                            pitch_hz: job.pitch_hz,
                            intent: None,
                            original: job.original.clone(),
                            translated: cached_trans.clone(),
                            timestamp_ms: Utc::now().timestamp_millis(),
                        },
                        is_final: false,
                        latency_ms: job.started_at.elapsed().as_millis() as u64,
                    });
                }

                // Take the permit here (in order) so an earlier sentence can never starve behind later ones.
                let Ok(permit) = sem.clone().acquire_owned().await else {
                    continue;
                };
                let emit_next_task = emit_next.clone();
                let emit_notify_task = emit_notify.clone();
                let cfg_task = cfg_c.clone();
                let hist_task = hist_c.clone();
                let live_ctx_task = live_ctx_c.clone();
                let http_task = http_c.clone();
                let events_task = events_c.clone();
                let hp_task = hp.clone();
                let vm_task = vm.clone();
                let ptt_task = ptt.clone();

                tokio::spawn(async move {
                    let _permit = permit;
                    let cfg = cfg_task.read().await.clone();

                    let req_started = Instant::now();
                    // FINAL PASS: the live draft (already on screen, dimmed) was produced from a still-growing
                    // transcript. Re-translate the finished sentence with the previous 1-2 sentences as context and
                    // replace the draft in one shot. Partials are NOT streamed here so the draft never flickers back
                    // to a half-finished sentence. If the final pass fails, the completed draft is kept.
                    let (src_lang, tgt_lang) = if speaker == "remote" {
                        (cfg.source_lang.clone(), cfg.target_lang.clone())
                    } else {
                        (cfg.user_lang.clone(), cfg.outgoing_target_lang.clone())
                    };
                    let recent_ctx = build_recent_context(&hist_task, Some(&job.id)).await;
                    let glossary_hint = merge_glossaries(
                        &cfg.user_glossary,
                        &live_ctx_task.read().await.glossary_hint(),
                    );
                    let draft_ok = cached_complete
                        && !cached_trans.trim().is_empty()
                        && cached_src.trim() == job.original.trim();
                    // A translation far shorter than its source is almost always a truncated stream:
                    // retry once, and only fall back to the draft when that draft is a COMPLETE translation
                    // of this exact text (never promote a half-streamed partial to "final").
                    let src_chars = job.original.chars().count();
                    let looks_truncated = |t: &str| {
                        src_chars >= 60 && (t.chars().count() as f32) < (src_chars as f32) * 0.22
                    };
                    let mut best: Option<String> = None;
                    for _attempt in 0..2 {
                        let r = stream_translate_text_with_options(
                            &http_task,
                            &cfg,
                            &job.original,
                            &src_lang,
                            &tgt_lang,
                            &recent_ctx,
                            None,
                            &glossary_hint,
                            true,
                            |_partial| {},
                        )
                        .await;
                        match r {
                            Ok(t) if !t.trim().is_empty() => {
                                let ok = !looks_truncated(&t);
                                if best.as_ref().map(|b| t.chars().count() > b.chars().count()).unwrap_or(true) {
                                    best = Some(t);
                                }
                                if ok {
                                    break;
                                }
                                tracing::warn!("Final translation looks truncated, retrying (src={src_chars} chars)");
                            }
                            Ok(_) => {}
                            Err(e) => tracing::warn!("Final translation failed: {e}"),
                        }
                    }
                    let translated = match best {
                        Some(t) if !(looks_truncated(&t) && draft_ok && cached_trans.chars().count() > t.chars().count()) => t,
                        _ if draft_ok => cached_trans.clone(),
                        Some(t) => t,
                        None => job.original.clone(),
                    };
                    tracing::info!(
                        target: "latency",
                        "seg id={} speaker={} chars={} draft_ok={} final_pass_ms={} audio_end_to_final_ms={} turn_total_ms={} changed={}",
                        job.id,
                        speaker,
                        job.original.chars().count(),
                        draft_ok,
                        req_started.elapsed().as_millis(),
                        job.last_asr_at.elapsed().as_millis(),
                        job.started_at.elapsed().as_millis(),
                        translated.trim() != cached_trans.trim()
                    );

                    // Wait for every earlier sentence to be published first.
                    // (bounded, so one stuck sentence can never freeze the conversation)
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(20), async {
                        loop {
                            let notified = emit_notify_task.notified();
                            tokio::pin!(notified);
                            notified.as_mut().enable();
                            if emit_next_task.load(Ordering::Acquire) >= my_seq {
                                break;
                            }
                            notified.await;
                        }
                    })
                    .await;

                    let intent = if speaker == "remote" {
                        detect_utterance_intent(&job.original, &translated)
                    } else {
                        None
                    };

                    let final_entry = TranscriptEntry {
                        id: job.id.clone(),
                        speaker: speaker.to_string(),
                        speaker_label: Some(job.speaker_label.clone()),
                        pitch_hz: job.pitch_hz,
                        intent,
                        original: job.original.clone(),
                        translated: translated.clone(),
                        timestamp_ms: Utc::now().timestamp_millis(),
                    };
                    let _ = events_task.send(EngineEvent::Transcript {
                        entry: final_entry.clone(),
                        is_final: true,
                        // End-to-end: from the last recognized words to the verified translation being shown.
                        latency_ms: job.last_asr_at.elapsed().as_millis() as u64,
                    });
                    record_finalized_and_maybe_summarize(
                        &hist_task,
                        &live_ctx_task,
                        &cfg_task,
                        &http_task,
                        &events_task,
                        final_entry,
                    )
                    .await;

                    emit_next_task.fetch_max(my_seq + 1, Ordering::AcqRel);
                    emit_notify_task.notify_waiters();

                    maybe_dispatch_tts(
                        speaker,
                        &translated,
                        &cfg,
                        &http_task,
                        &events_task,
                        &hp_task,
                        &vm_task,
                        &ptt_task,
                    )
                    .await;
                });
            }
        });
    }

    // Worker 3: ASR Consumer + Complete-Sentence Semantic Endpointing + Conservative Turn-Boundary Speaker Tracking
    tokio::spawn(async move {
        // Deepgram sends whole words per message, so interim text must be joined with a space;
        // Gemini Live streams sub-word deltas where that would split words.
        let compose = move |committed: &str, interim: &str| -> String {
            if provider_kind == "deepgram" || provider_kind == "assemblyai" {
                if interim.is_empty() {
                    return committed.trim().to_string();
                }
                if committed.trim().is_empty() {
                    return interim.trim().to_string();
                }
                if interim.trim_start().starts_with(committed.trim()) {
                    return interim.trim().to_string();
                }
                join_utterance_text(committed, interim)
            } else {
                compose_turn_text(committed, interim)
            }
        };
        let mut turn_consumed_words: usize = 0;
        let mut active_id = Uuid::new_v4().to_string();
        let mut committed_delta = String::new();
        let mut speculative_interim = String::new();
        let mut turn_started_at: Option<Instant> = None;
        let mut last_turn_finalized_at: Option<Instant> = None;
        let mut last_asr_event_at = Instant::now();
        let mut last_trans_trigger_at = Instant::now();
        let mut last_trans_chars = 0usize;
        let mut last_trans_words = 0usize;
        let mut pitch_tracker = SpeakerPitchTracker::new();
        let mut seeded_voice = false;
        let mut turn_speaker_label: Option<String> = None;
        let mut candidate_turn_speaker: Option<(String, u8)> = None;
        let mut safety_tick = tokio::time::interval(std::time::Duration::from_millis(160));

        let clear_pending_interim = |gen_ref: &AtomicU64,
                                     slot_ref: &StdMutex<Option<InterimTransJob>>| {
            gen_ref.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut g) = slot_ref.lock() {
                *g = None;
            }
        };

        // Resolves acoustic speaker ONLY at the start of a fresh turn after a real silence pause (>= 950ms),
        // requiring 2 consecutive pause-separated turns before creating a new speaker B/C/D!
        let resolve_acoustic_turn_speaker = |tracker: &mut SpeakerPitchTracker,
                                             sig: Option<&VoiceSignature>,
                                             pitch: Option<f32>,
                                             silence_gap_ms: u128,
                                             cand: &mut Option<(String, u8)>|
         -> String {
            let cur = tracker.current_speaker();
            if silence_gap_ms < 950 {
                return cur;
            }
            let suggested = tracker.suggest_label_with_voice(sig, pitch);
            if suggested == cur {
                *cand = None;
                return cur;
            }
            // Require 2 distinct pause-separated turns before registering/switching to a different speaker in acoustic mode
            match cand {
                Some((prev_lbl, hits)) if prev_lbl == &suggested => {
                    *hits = hits.saturating_add(1);
                    if *hits >= 2 {
                        *cand = None;
                        suggested
                    } else {
                        cur
                    }
                }
                _ => {
                    *cand = Some((suggested, 1));
                    cur
                }
            }
        };

        loop {
            tokio::select! {
                _ = safety_tick.tick() => {
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    let combined_now = compose(&committed_delta, &speculative_interim);
                    let trimmed = combined_now.trim();
                    if !trimmed.is_empty() && !trimmed.chars().any(|c| c.is_alphanumeric()) {
                        // Punctuation-only leftovers ("." / "。") never get their own bubble.
                        committed_delta.clear();
                        speculative_interim.clear();
                    } else if !trimmed.is_empty() {
                        let in_vad_now = vad_active.load(Ordering::Relaxed);
                        let silence_elapsed = last_asr_event_at.elapsed().as_millis();
                        let ends_punct = ends_with_complete_sentence(trimmed);
                        // A sentence that stops mid-clause (ends in "it should", "and", ",") is HELD up to
                        // MID_SENTENCE_HOLD_MS so the continuation merges into the same bubble instead of
                        // producing two broken fragments. Everything else is force-finalized after at most
                        // FORCE_FINALIZE_MS of ASR silence, regardless of background music keeping local VAD
                        // active, so the last sentence of a recording is never left waiting.
                        const FORCE_FINALIZE_MS: u128 = 1_500;
                        const MID_SENTENCE_HOLD_MS: u128 = 2_600;
                        let required_silence_ms: u128 = if ends_punct {
                            520
                        } else if looks_incomplete(trimmed) {
                            MID_SENTENCE_HOLD_MS
                        } else if trimmed.chars().count() < 36 {
                            FORCE_FINALIZE_MS
                        } else {
                            1_050
                        };
                        let _ = in_vad_now;
                        // Deepgram turns its interim guess into a FINAL result a moment later; finalizing the
                        // interim text early would show the same sentence twice (once from the guess, once from the final).
                        let required_silence_ms = if (provider_kind == "deepgram" || provider_kind == "assemblyai")
                            && !speculative_interim.is_empty()
                        {
                            required_silence_ms.max(2_500)
                        } else {
                            required_silence_ms
                        };

                        // Proactive mid-pause translation: if speaker paused >= 380ms and trailing words haven't translated yet,
                        // start translating immediately during the pause so finalize hits 0ms cache!
                        let cur_chars = combined_now.chars().count();
                        if silence_elapsed >= 380
                            && silence_elapsed < required_silence_ms
                            && cur_chars > last_trans_chars
                            && cur_chars >= 8
                        {
                            last_trans_trigger_at = Instant::now();
                            last_trans_chars = cur_chars;
                            last_trans_words = combined_now.split_whitespace().count();
                            let cfg = cfg_lock.read().await.clone();
                            let (src_lang, tgt_lang) = if speaker == "remote" {
                                (cfg.source_lang.clone(), cfg.target_lang.clone())
                            } else {
                                (cfg.user_lang.clone(), cfg.outgoing_target_lang.clone())
                            };
                            let speaker_label = if speaker == "remote" {
                                if !cfg.multi_speaker_enabled {
                                    "A".to_string()
                                } else {
                                    turn_speaker_label
                                        .clone()
                                        .unwrap_or_else(|| pitch_tracker.current_speaker())
                                }
                            } else {
                                "ME".to_string()
                            };
                            let p_bits = latest_pitch.load(Ordering::Relaxed);
                            let pitch_hz = if p_bits == 0 { None } else { Some(f32::from_bits(p_bits)) };
                            let recent_ctx = build_recent_context(&history_lock, Some(&active_id)).await;
                            let glossary_hint = merge_glossaries(
                                &cfg.user_glossary,
                                &live_ctx_lock.read().await.glossary_hint(),
                            );
                            let cached_trans = trans_cache
                                .lock()
                                .ok()
                                .and_then(|m| m.get(&active_id).map(|(_, t, _)| t.clone()))
                                .unwrap_or_default();
                            let draft_prefix = if cached_trans.is_empty() {
                                None
                            } else {
                                Some(cached_trans)
                            };
                            let gen_snap = trans_gen.load(Ordering::SeqCst);
                            if let Ok(mut slot) = trans_slot.lock() {
                                *slot = Some(InterimTransJob {
                                    id: active_id.clone(),
                                    original: combined_now.clone(),
                                    speaker_label,
                                    pitch_hz,
                                    src_lang,
                                    tgt_lang,
                                    recent_context: recent_ctx,
                                    draft_prefix,
                                    glossary_hint,
                                    gen_snapshot: gen_snap,
                                });
                            }
                            trans_notify.notify_one();
                        }

                        if silence_elapsed >= required_silence_ms && !is_asr_stutter_gibberish(trimmed) {
                            let p_bits = latest_pitch.load(Ordering::Relaxed);
                            let pitch_hz = if p_bits == 0 { None } else { Some(f32::from_bits(p_bits)) };
                            let voice_sig = latest_voice_sig.lock().ok().and_then(|g| *g);
                            let cfg = cfg_lock.read().await.clone();
                            let speaker_label = if speaker == "remote" {
                                if !cfg.multi_speaker_enabled {
                                    "A".to_string()
                                } else {
                                    turn_speaker_label.clone().unwrap_or_else(|| pitch_tracker.current_speaker())
                                }
                            } else {
                                "ME".to_string()
                            };
                            if speaker == "remote" && cfg.multi_speaker_enabled && combined_now.chars().count() >= 25 {
                                pitch_tracker.observe_voice(
                                    &speaker_label,
                                    voice_sig.as_ref(),
                                    pitch_hz,
                                    &combined_now,
                                    24_000,
                                );
                            }
                            clear_pending_interim(&trans_gen, &trans_slot);
                            let _ = final_job_tx.send(FinalizeTurnJob {
                                id: active_id.clone(),
                                original: combined_now,
                                speaker_label,
                                pitch_hz,
                                started_at: turn_started_at.unwrap_or_else(Instant::now),
                                last_asr_at: last_asr_event_at,
                            });
                            active_id = Uuid::new_v4().to_string();
                            committed_delta.clear();
                            speculative_interim.clear();
                            turn_started_at = None;
                            turn_speaker_label = None;
                            last_turn_finalized_at = Some(Instant::now());
                            last_trans_chars = 0;
                            last_trans_words = 0;
                        } else if silence_elapsed >= required_silence_ms && is_asr_stutter_gibberish(trimmed) {
                            // Drop poisoned stutter fragment cleanly without polluting UI
                            clear_pending_interim(&trans_gen, &trans_slot);
                            let _ = events_tx.send(EngineEvent::TranscriptRemove {
                                id: active_id.clone(),
                            });
                            active_id = Uuid::new_v4().to_string();
                            committed_delta.clear();
                            speculative_interim.clear();
                            turn_started_at = None;
                            turn_speaker_label = None;
                            last_trans_chars = 0;
                            last_trans_words = 0;
                        }
                    }
                }
                maybe_ev = out_rx.recv() => {
                    let Some(mut ev) = maybe_ev else {
                        break;
                    };
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    last_asr_event_at = Instant::now();
                    let cfg = cfg_lock.read().await.clone();
                    if provider_kind == "assemblyai" && !ev.text.is_empty() && turn_consumed_words > 0 {
                        // Part of this still-open turn was already committed as its own sentence: drop those words.
                        ev.text = ev
                            .text
                            .split_whitespace()
                            .skip(turn_consumed_words)
                            .collect::<Vec<_>>()
                            .join(" ");
                    }
                    if provider_kind == "assemblyai" && ev.is_final {
                        turn_consumed_words = 0;
                    }
                    if !ev.text.is_empty() && cfg.user_glossary.contains('=') {
                        // Rewrite the user's "heard as" spellings (Ruruki=Robert Lee|Ruraleaf) to the correct term.
                        ev.text = apply_glossary_aliases(&ev.text, &parse_glossary(&cfg.user_glossary));
                    }

                    let p_bits = latest_pitch.load(Ordering::Relaxed);
                    let pitch_hz = if p_bits == 0 { None } else { Some(f32::from_bits(p_bits)) };
                    let voice_sig = latest_voice_sig.lock().ok().and_then(|g| *g);

                    if speaker == "remote" && cfg.multi_speaker_enabled && !seeded_voice {
                        if let Some(sig) = &voice_sig {
                            if sig.voiced_frames >= 25 {
                                pitch_tracker.observe_voice("A", Some(sig), pitch_hz, "", 24_000);
                                seeded_voice = true;
                            }
                        }
                    }

                    // ONLY split mid-stream when an explicit neural speaker diarizer (Deepgram `ev.speaker_label`) reports a change!
                    // NEVER chop mid-sentence on acoustic pitch/timbre alone!
                    if speaker == "remote" && cfg.multi_speaker_enabled {
                        if let Some(ev_lbl) = &ev.speaker_label {
                            let existing_text = compose(&committed_delta, &speculative_interim);
                            if existing_text.trim().chars().count() >= 12 {
                                let cur_lbl = turn_speaker_label
                                    .clone()
                                    .unwrap_or_else(|| pitch_tracker.current_speaker());
                                if ev_lbl != &cur_lbl {
                                    clear_pending_interim(&trans_gen, &trans_slot);
                                    let _ = final_job_tx.send(FinalizeTurnJob {
                                        id: active_id.clone(),
                                        original: existing_text,
                                        speaker_label: cur_lbl,
                                        pitch_hz,
                                        started_at: turn_started_at.unwrap_or_else(Instant::now),
                                        last_asr_at: last_asr_event_at,
                                    });
                                    active_id = Uuid::new_v4().to_string();
                                    committed_delta.clear();
                                    speculative_interim.clear();
                                    turn_started_at = None;
                                    turn_speaker_label = Some(ev_lbl.clone());
                                    last_turn_finalized_at = Some(Instant::now());
                                    last_trans_chars = 0;
                                    last_trans_words = 0;
                                }
                            }
                        }
                    }

                    if ev.is_delta {
                        append_transcript_delta(&mut committed_delta, &ev.text);
                        speculative_interim.clear();
                    } else if !ev.text.is_empty() {
                        if provider_kind == "deepgram" {
                            if ev.is_final {
                                committed_delta = join_utterance_text(&committed_delta, &ev.text);
                                speculative_interim.clear();
                            } else {
                                speculative_interim = ev.text.clone();
                            }
                        } else if ev.is_final {
                            committed_delta = join_utterance_text(&committed_delta, &ev.text);
                            speculative_interim.clear();
                        } else {
                            speculative_interim = ev.text.clone();
                        }
                    }

                    // Assign speaker label ONCE at the start of a new bubble (never changing mid-bubble!)
                    let silence_since_prev_ms = last_turn_finalized_at
                        .map(|t| t.elapsed().as_millis())
                        .unwrap_or(0);
                    let speaker_label = if speaker == "remote" {
                        if !cfg.multi_speaker_enabled {
                            "A".to_string()
                        } else if let Some(lbl) = &ev.speaker_label {
                            turn_speaker_label = Some(lbl.clone());
                            lbl.clone()
                        } else if let Some(lbl) = &turn_speaker_label {
                            lbl.clone()
                        } else {
                            let lbl = resolve_acoustic_turn_speaker(
                                &mut pitch_tracker,
                                voice_sig.as_ref(),
                                pitch_hz,
                                silence_since_prev_ms,
                                &mut candidate_turn_speaker,
                            );
                            turn_speaker_label = Some(lbl.clone());
                            lbl
                        }
                    } else {
                        "ME".to_string()
                    };

                    // AssemblyAI keeps one long turn open until the speaker pauses; commit completed sentences from the
                    // partial transcript early so they are not held back (the words are skipped on later partials).
                    if provider_kind == "assemblyai"
                        && !ev.is_final
                        && speculative_interim.chars().count() >= 160
                    {
                        if split_completed_sentence_prefix(&speculative_interim).is_some() {
                            // Promote the whole partial to committed text and let the normal sentence splitter below
                            // finalize the completed sentence(s); later partials skip all of these words.
                            turn_consumed_words += speculative_interim.split_whitespace().count();
                            committed_delta = join_utterance_text(&committed_delta, &speculative_interim);
                            speculative_interim.clear();
                        }
                    }

                    // Extract any completed full sentences (>= 60 chars + period, or >= 24 chars + '?') first
                    while let Some((completed_part, remainder)) =
                        split_completed_sentence_prefix(&committed_delta)
                    {
                        if speaker == "remote" && cfg.multi_speaker_enabled && completed_part.chars().count() >= 30 {
                            pitch_tracker.observe_voice(
                                &speaker_label,
                                voice_sig.as_ref(),
                                pitch_hz,
                                &completed_part,
                                24_000,
                            );
                        }
                        clear_pending_interim(&trans_gen, &trans_slot);
                        let _ = final_job_tx.send(FinalizeTurnJob {
                            id: active_id.clone(),
                            original: completed_part,
                            speaker_label: speaker_label.clone(),
                            pitch_hz,
                            started_at: turn_started_at.unwrap_or_else(Instant::now),
                            last_asr_at: last_asr_event_at,
                        });
                        active_id = Uuid::new_v4().to_string();
                        committed_delta = remainder;
                        speculative_interim.clear();
                        turn_started_at = if committed_delta.trim().is_empty() {
                            None
                        } else {
                            Some(Instant::now())
                        };
                        turn_speaker_label = Some(speaker_label.clone());
                        last_turn_finalized_at = Some(Instant::now());
                        last_trans_chars = 0;
                        last_trans_words = 0;
                    }

                    let combined_now = compose(&committed_delta, &speculative_interim);
                    if combined_now.trim().is_empty() {
                        continue;
                    }
                    let started = *turn_started_at.get_or_insert_with(Instant::now);

                    // CRITICAL ANTI-FRAGMENTATION RULE:
                    // Even if Gemini Live / Deepgram sends `is_final` or `TurnComplete` on a brief breath pause,
                    // DO NOT chop the sentence into a new bubble unless it actually ends with `.` / `?` / `!`
                    // (or exceeds 165 chars)! Hold mid-sentence clauses open so the rest of the sentence joins seamlessly;
                    // if the speaker truly stops talking, `safety_tick` finalizes cleanly after ~1.05s-1.45s silence.
                    let is_complete_thought = ends_with_complete_sentence(&combined_now)
                        && (combined_now.chars().count() >= 28
                            || combined_now.ends_with('?')
                            || combined_now.ends_with('？'));
                    let should_finalize_turn = (ev.speech_final || ev.is_final)
                        && (is_complete_thought || combined_now.chars().count() >= 165);

                    if (ev.is_final || ev.speech_final) && !should_finalize_turn {
                        // Lock speculative interim into committed_delta across the breath pause without splitting the bubble!
                        committed_delta = combined_now.clone();
                        speculative_interim.clear();
                    }

                    if should_finalize_turn {
                        if speaker == "remote" && cfg.multi_speaker_enabled && combined_now.chars().count() >= 30 {
                            pitch_tracker.observe_voice(
                                &speaker_label,
                                voice_sig.as_ref(),
                                pitch_hz,
                                &combined_now,
                                24_000,
                            );
                        }
                        clear_pending_interim(&trans_gen, &trans_slot);
                        let _ = final_job_tx.send(FinalizeTurnJob {
                            id: active_id.clone(),
                            original: combined_now,
                            speaker_label,
                            pitch_hz,
                            started_at: started,
                            last_asr_at: last_asr_event_at,
                        });
                        active_id = Uuid::new_v4().to_string();
                        committed_delta.clear();
                        speculative_interim.clear();
                        turn_started_at = None;
                        turn_speaker_label = None;
                        last_turn_finalized_at = Some(Instant::now());
                        last_trans_chars = 0;
                        last_trans_words = 0;
                    } else {
                        let cached_trans = trans_cache
                            .lock()
                            .ok()
                            .and_then(|m| m.get(&active_id).map(|(_, t, _)| t.clone()))
                            .unwrap_or_default();

                        let _ = events_tx.send(EngineEvent::Transcript {
                            entry: TranscriptEntry {
                                id: active_id.clone(),
                                speaker: speaker.to_string(),
                                speaker_label: Some(speaker_label.clone()),
                                pitch_hz,
                                intent: None,
                                original: combined_now.clone(),
                                translated: cached_trans.clone(),
                                timestamp_ms: Utc::now().timestamp_millis(),
                            },
                            is_final: false,
                            latency_ms: started.elapsed().as_millis() as u64,
                        });

                        let char_count = combined_now.chars().count();
                        let word_count = combined_now.split_whitespace().count();
                        let ends_clause = combined_now
                            .trim_end()
                            .chars()
                            .last()
                            .map(|c| matches!(c, ',' | ';' | ':' | '，' | '；' | '、' | '.' | '?' | '!'))
                            .unwrap_or(false);
                        // Clause-paced interim cadence: fire immediately on first meaningful phrase (>= 3 words / >= 14 chars),
                        // then at natural clause boundaries or every ~5 new words (>= 650ms) so RPM quota is NEVER throttled!
                        let elapsed_ms = last_trans_trigger_at.elapsed().as_millis();
                        let should_translate = (char_count >= 12 || word_count >= 3)
                            && (last_trans_chars == 0
                                || (ends_clause
                                    && char_count >= last_trans_chars + 8
                                    && elapsed_ms >= 360)
                                || ((word_count >= last_trans_words + 5
                                    || char_count >= last_trans_chars + 22)
                                    && elapsed_ms >= 650));

                        if should_translate {
                            last_trans_trigger_at = Instant::now();
                            last_trans_chars = char_count;
                            last_trans_words = word_count;
                            let (src_lang, tgt_lang) = if speaker == "remote" {
                                (cfg.source_lang.clone(), cfg.target_lang.clone())
                            } else {
                                (cfg.user_lang.clone(), cfg.outgoing_target_lang.clone())
                            };
                            let recent_ctx = build_recent_context(&history_lock, Some(&active_id)).await;
                            let glossary_hint = merge_glossaries(
                                &cfg.user_glossary,
                                &live_ctx_lock.read().await.glossary_hint(),
                            );
                            let draft_prefix = if cached_trans.is_empty() {
                                None
                            } else {
                                Some(cached_trans)
                            };
                            let gen_snap = trans_gen.load(Ordering::SeqCst);
                            if let Ok(mut slot) = trans_slot.lock() {
                                *slot = Some(InterimTransJob {
                                    id: active_id.clone(),
                                    original: combined_now,
                                    speaker_label,
                                    pitch_hz,
                                    src_lang,
                                    tgt_lang,
                                    recent_context: recent_ctx,
                                    draft_prefix,
                                    glossary_hint,
                                    gen_snapshot: gen_snap,
                                });
                            }
                            trans_notify.notify_one();
                        }
                    }
                }
            }
        }
    });
}

fn compose_turn_text(committed: &str, interim: &str) -> String {
    if interim.is_empty() {
        return committed.trim().to_string();
    }
    if committed.is_empty() {
        return interim.trim().to_string();
    }
    if interim.starts_with(committed.trim()) {
        return interim.trim().to_string();
    }
    let mut out = committed.to_string();
    append_transcript_delta(&mut out, interim);
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_append_transcript_delta_en_and_cjk() {
        let mut s = String::new();
        append_transcript_delta(&mut s, "Got to give Ne");
        append_transcript_delta(&mut s, "il high five too.");
        append_transcript_delta(&mut s, "He");
        assert_eq!(s, "Got to give Neil high five too. He");

        let mut word_sub = String::new();
        append_transcript_delta(&mut word_sub, "ap");
        append_transcript_delta(&mut word_sub, "ologi");
        append_transcript_delta(&mut word_sub, "es");
        append_transcript_delta(&mut word_sub, " for the");
        append_transcript_delta(&mut word_sub, " noise");
        assert_eq!(word_sub, "apologies for the noise");

        let mut zh = String::new();
        append_transcript_delta(&mut zh, "大家好");
        append_transcript_delta(&mut zh, "歡迎參加會議");
        assert_eq!(zh, "大家好歡迎參加會議");
    }

    #[test]
    fn test_split_completed_sentence_prefix() {
        // Short single sentence + next word stays together as one cohesive bubble
        assert!(split_completed_sentence_prefix("Got to give Neil high five too. He").is_none());

        // Cohesive 2-sentence thought (>= 110 chars) splits cleanly right before sentence 3
        let two_sentences = "Got to give Neil high five too. He does half of the sec ops now and honestly he keeps things running smoothly for us. Let's move on";
        let (done, rem) = split_completed_sentence_prefix(two_sentences).unwrap();
        assert_eq!(
            done,
            "Got to give Neil high five too. He does half of the sec ops now and honestly he keeps things running smoothly for us."
        );
        assert_eq!(rem, "Let's move on");

        // Decimals & common abbreviations must not split
        assert!(
            split_completed_sentence_prefix("We updated version 2.5 right now").is_none()
        );
        assert!(
            split_completed_sentence_prefix("We met with Dr. Smith yesterday morning").is_none()
        );

        // Questions split immediately once >= 18 chars so Copilot triggers right away
        let q_split = split_completed_sentence_prefix(
            "What do you think about our Q3 latency? Let me show the dashboard",
        )
        .unwrap();
        assert_eq!(q_split.0, "What do you think about our Q3 latency?");
        assert_eq!(q_split.1, "Let me show the dashboard");

        // Real-world example: must NOT chop mid-sentence at commas; splits cleanly at the full sentence period
        assert!(
            split_completed_sentence_prefix(
                "With AI meeting notes, conversations are transcribed and summarized"
            )
            .is_none()
        );
        let clean_meeting_note = split_completed_sentence_prefix(
            "With AI meeting notes, conversations are transcribed and summarized automatically. Let me show you how",
        )
        .unwrap();
        assert_eq!(
            clean_meeting_note.0,
            "With AI meeting notes, conversations are transcribed and summarized automatically."
        );
        assert_eq!(clean_meeting_note.1, "Let me show you how");

        // Long run-on monologue without periods splits cleanly on semantic conjunction comma
        let long_runon = "And apologies for the noise if I keep asking for what is the story behind what is going on with reliability and latency metrics across the backend cluster, and also the security budget review that we discussed earlier this morning";
        let (c_done, c_rem) = split_completed_sentence_prefix(long_runon).unwrap();
        assert!(c_done.ends_with(','));
        assert!(c_rem.starts_with("and also the security"));
    }
}

#[allow(clippy::too_many_arguments)]
async fn maybe_dispatch_tts(
    speaker: &str,
    translated_text: &str,
    cfg: &EngineConfig,
    http: &reqwest::Client,
    events_tx: &broadcast::Sender<EngineEvent>,
    hp: &Option<Arc<HeadphonePlayer>>,
    vm: &Option<Arc<VirtualMicMixer>>,
    ptt: &Arc<AtomicBool>,
) {
    if translated_text.trim().is_empty() {
        return;
    }
    if speaker == "remote" && cfg.incoming_dubbing_enabled {
        if let Some(player) = hp {
            let http = http.clone();
            let cfg = cfg.clone();
            let text = translated_text.to_string();
            let events = events_tx.clone();
            let player = player.clone();
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::DubbingStatus {
                    direction: "incoming".into(),
                    state: "synthesizing".into(),
                    text: Some(text.clone()),
                });
                match synthesize_tts(&http, &cfg, &text, &cfg.target_lang).await {
                    Ok(audio) if !audio.pcm16.is_empty() => {
                        let _ = events.send(EngineEvent::DubbingStatus {
                            direction: "incoming".into(),
                            state: "playing".into(),
                            text: Some(text),
                        });
                        player.enqueue_pcm16(&audio.pcm16, audio.sample_rate);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        let _ = events.send(EngineEvent::DubbingStatus {
                            direction: "incoming".into(),
                            state: "error".into(),
                            text: Some(e.to_string()),
                        });
                    }
                }
            });
        }
    } else if speaker == "user" && cfg.outgoing_dubbing_enabled {
        let ptt_ok = !cfg.ptt_mode || ptt.load(Ordering::Relaxed);
        if ptt_ok {
            if let Some(mixer) = vm {
                let http = http.clone();
                let cfg = cfg.clone();
                let text = translated_text.to_string();
                let events = events_tx.clone();
                let mixer = mixer.clone();
                tokio::spawn(async move {
                    let _ = events.send(EngineEvent::DubbingStatus {
                        direction: "outgoing".into(),
                        state: "synthesizing".into(),
                        text: Some(text.clone()),
                    });
                    match synthesize_tts(&http, &cfg, &text, &cfg.outgoing_target_lang).await {
                        Ok(audio) if !audio.pcm16.is_empty() => {
                            let _ = events.send(EngineEvent::DubbingStatus {
                                direction: "outgoing".into(),
                                state: "playing".into(),
                                text: Some(text),
                            });
                            mixer.enqueue_pcm16(&audio.pcm16, audio.sample_rate);
                        }
                        Ok(_) => {}
                        Err(e) => {
                            let _ = events.send(EngineEvent::DubbingStatus {
                                direction: "outgoing".into(),
                                state: "error".into(),
                                text: Some(e.to_string()),
                            });
                        }
                    }
                });
            }
        }
    }
}
