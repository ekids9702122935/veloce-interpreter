mod audio;
mod pipeline;
mod protocol;
mod usage;
mod providers;

use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use std::{
    collections::VecDeque,
    io::Write,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio::{
    net::TcpListener,
    sync::{broadcast, mpsc, Mutex, RwLock},
};
use tokio_tungstenite::{accept_async, tungstenite::Message};

use crate::audio::{
    devices::enumerate_devices,
    output_mixer::{HeadphonePlayer, OriginalMode, VirtualMicMixer},
};
use crate::pipeline::dubbing::{self, DubSink, DubbingQueue};
use crate::pipeline::session::{start_session, LiveContextState, SessionHandle};
use crate::protocol::{ClientCommand, EngineConfig, EngineEvent, TranscriptEntry};
use crate::providers::{
    generate_meeting_review, run_copilot_stream, test_provider,
};
use chrono::Utc;

struct AppState {
    config: Arc<RwLock<EngineConfig>>,
    ptt_active: Arc<AtomicBool>,
    history: Arc<RwLock<VecDeque<TranscriptEntry>>>,
    live_context: Arc<RwLock<LiveContextState>>,
    session: Mutex<Option<SessionHandle>>,
    recorder: Mutex<Option<crate::audio::voice_recorder::VoiceRecorder>>,
    http: reqwest::Client,
    events_tx: broadcast::Sender<EngineEvent>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "engine=info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let requested_port = parse_port_arg().unwrap_or(0);
    let listener = TcpListener::bind(("127.0.0.1", requested_port)).await?;
    let actual_port = listener.local_addr()?.port();

    // Signal Electron sidecar manager immediately
    println!("ENGINE_READY port={actual_port}");
    std::io::stdout().flush()?;

    let (events_tx, _) = broadcast::channel::<EngineEvent>(256);
    let http = reqwest::Client::builder()
        .tcp_nodelay(true)
        .pool_idle_timeout(std::time::Duration::from_secs(90))
        .timeout(std::time::Duration::from_secs(30))
        .build()?;

    {
        // Forward locally metered provider usage to the app as small deltas.
        let tx = events_tx.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(3));
            loop {
                tick.tick().await;
                let items: Vec<protocol::UsageItem> = usage::take()
                    .into_iter()
                    .map(|(provider, kind, amount)| protocol::UsageItem { provider, kind, amount })
                    .collect();
                if !items.is_empty() {
                    let summary: Vec<String> = items
                        .iter()
                        .map(|i| format!("{}|{}={:.1}", i.provider, i.kind, i.amount))
                        .collect();
                    tracing::info!(target: "usage", "usage delta: {}", summary.join(", "));
                    let _ = tx.send(EngineEvent::UsageDelta { items });
                }
            }
        });
    }

    let state = Arc::new(AppState {
        config: Arc::new(RwLock::new(EngineConfig::with_defaults())),
        ptt_active: Arc::new(AtomicBool::new(false)),
        history: Arc::new(RwLock::new(VecDeque::with_capacity(48))),
        live_context: Arc::new(RwLock::new(LiveContextState::default())),
        session: Mutex::new(None),
        recorder: Mutex::new(None),
        http,
        events_tx,
    });

    while let Ok((stream, _addr)) = listener.accept().await {
        let st = state.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_ws_client(stream, st).await {
                tracing::debug!("WS client closed: {e}");
            }
        });
    }

    Ok(())
}

fn parse_port_arg() -> Option<u16> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--port" {
            if let Some(val) = args.next() {
                return val.parse::<u16>().ok();
            }
        }
    }
    None
}

async fn handle_ws_client(stream: tokio::net::TcpStream, state: Arc<AppState>) -> Result<()> {
    let ws = accept_async(stream).await?;
    let (mut write, mut read) = ws.split();
    let mut rx = state.events_tx.subscribe();

    // Send initial status & devices snapshot on connect
    let _ = state.events_tx.send(EngineEvent::EngineStatus {
        state: if state.session.lock().await.is_some() {
            "running".into()
        } else {
            "idle".into()
        },
        loopback_mode: "ready".into(),
        message: None,
    });
    if let Ok((inputs, outputs, vb)) = enumerate_devices() {
        let _ = state.events_tx.send(EngineEvent::DevicesList {
            inputs,
            outputs,
            vb_cable_detected: vb.is_some(),
            vb_cable_name: vb,
        });
    }

    let writer = tokio::spawn(async move {
        while let Ok(evt) = rx.recv().await {
            if let Ok(json) = serde_json::to_string(&evt) {
                if write.send(Message::Text(json.into())).await.is_err() {
                    break;
                }
            }
        }
    });

    while let Some(msg) = read.next().await {
        match msg {
            Ok(Message::Text(txt)) => {
                match serde_json::from_str::<ClientCommand>(&txt) {
                    Ok(cmd) => handle_command(cmd, state.clone()).await,
                    Err(e) => {
                        tracing::warn!("Invalid command JSON: {e}");
                    }
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            _ => {}
        }
    }

    writer.abort();
    Ok(())
}

fn clone_event(action: &str, provider: &str, ok: bool, code: &str, voice_id: Option<String>, detail: Option<String>) -> EngineEvent {
    EngineEvent::VoiceCloneResult {
        action: action.into(),
        provider: provider.into(),
        ok,
        code: code.into(),
        voice_id,
        detail,
    }
}

async fn handle_command(cmd: ClientCommand, state: Arc<AppState>) {
    match cmd {
        ClientCommand::GetDevices => match enumerate_devices() {
            Ok((inputs, outputs, vb)) => {
                let _ = state.events_tx.send(EngineEvent::DevicesList {
                    inputs,
                    outputs,
                    vb_cable_detected: vb.is_some(),
                    vb_cable_name: vb,
                });
            }
            Err(e) => {
                let _ = state.events_tx.send(EngineEvent::EngineStatus {
                    state: "error".into(),
                    loopback_mode: "unknown".into(),
                    message: Some(format!("Failed to list audio devices: {e}")),
                });
            }
        },
        ClientCommand::UpdateConfig { config } => {
            *state.config.write().await = config.clone();
            if let Some(sess) = state.session.lock().await.as_ref() {
                sess.update_runtime_config(&config, state.ptt_active.load(Ordering::Relaxed));
            }
        }
        ClientCommand::SetPtt { active } => {
            state.ptt_active.store(active, Ordering::Relaxed);
            dubbing::note_ptt(active);
            let cfg = state.config.read().await.clone();
            if let Some(sess) = state.session.lock().await.as_ref() {
                sess.update_runtime_config(&cfg, active);
                if !active && cfg.ptt_mode {
                    // Keep the original voice muted while the last sentence is still being translated.
                    if let Some(vm) = &sess.virtual_mic {
                        vm.hold_dubbing(2500);
                    }
                }
            }
        }
        ClientCommand::StartSession => {
            let mut guard = state.session.lock().await;
            if guard.is_some() {
                return;
            }
            state.history.write().await.clear();
            state.live_context.write().await.clear();
            let cfg_lock = state.config.clone();
            let ptt = state.ptt_active.clone();
            let hist = state.history.clone();
            let lctx = state.live_context.clone();
            let http = state.http.clone();
            let tx = state.events_tx.clone();

            let res = tokio::task::spawn_blocking(move || {
                start_session(cfg_lock, ptt, hist, lctx, http, tx)
            })
            .await;

            match res {
                Ok(Ok(handle)) => {
                    *guard = Some(handle);
                }
                Ok(Err(e)) => {
                    let _ = state.events_tx.send(EngineEvent::EngineStatus {
                        state: "error".into(),
                        loopback_mode: "failed".into(),
                        message: Some(protocol::i18n_msg("無法啟動音訊引擎: {0}", &[e.to_string()])),
                    });
                }
                Err(e) => {
                    let _ = state.events_tx.send(EngineEvent::EngineStatus {
                        state: "error".into(),
                        loopback_mode: "failed".into(),
                        message: Some(format!("Session task panic: {e}")),
                    });
                }
            }
        }
        ClientCommand::StopSession => {
            if let Some(handle) = state.session.lock().await.take() {
                handle.stop();
                drop(handle);
            }
            let _ = state.events_tx.send(EngineEvent::EngineStatus {
                state: "idle".into(),
                loopback_mode: "ready".into(),
                message: Some("Session stopped".into()),
            });
        }
        ClientCommand::TestProvider { provider } => {
            let cfg = state.config.read().await.clone();
            let http = state.http.clone();
            let tx = state.events_tx.clone();
            tokio::spawn(async move {
                let (ok, message) = test_provider(&http, &cfg, &provider).await;
                let _ = tx.send(EngineEvent::ProviderTestResult {
                    provider,
                    ok,
                    message,
                });
            });
        }
        ClientCommand::TriggerCopilot {
            request_id,
            mode,
            rag_context,
            custom_question,
            action,
            stance,
            target_utterance,
        } => {
            let cfg = state.config.read().await.clone();
            let history: Vec<TranscriptEntry> =
                state.history.read().await.iter().cloned().collect();
            let rolling_summary = {
                let s = state.live_context.read().await.rolling_summary.clone();
                if s.trim().is_empty() {
                    None
                } else {
                    Some(s)
                }
            };
            let live_ctx_c = state.live_context.clone();
            let http = state.http.clone();
            let events = state.events_tx.clone();

            tokio::spawn(async move {
                let (delta_tx, mut delta_rx) = mpsc::unbounded_channel::<String>();
                let rid_stream = request_id.clone();
                let events_stream = events.clone();
                let is_summary_action = action == "summary";
                let acc_summary = Arc::new(Mutex::new(String::new()));
                let acc_summary_c = acc_summary.clone();

                let forwarder = tokio::spawn(async move {
                    while let Some(delta) = delta_rx.recv().await {
                        if is_summary_action {
                            acc_summary_c.lock().await.push_str(&delta);
                        }
                        let _ = events_stream.send(EngineEvent::CopilotChunk {
                            request_id: rid_stream.clone(),
                            delta,
                            done: false,
                            error: None,
                        });
                    }
                });

                let res = run_copilot_stream(
                    &http,
                    &cfg,
                    &mode,
                    &action,
                    stance.as_deref(),
                    target_utterance.as_deref(),
                    &history,
                    &rag_context,
                    custom_question.as_deref(),
                    rolling_summary.as_deref(),
                    delta_tx,
                )
                .await;

                let _ = forwarder.await;
                match res {
                    Ok(()) => {
                        if is_summary_action {
                            let full_md = acc_summary.lock().await.trim().to_string();
                            if !full_md.is_empty() {
                                let mut guard = live_ctx_c.write().await;
                                guard.rolling_summary = full_md.clone();
                                let _ = events.send(EngineEvent::LiveSummary {
                                    summary_markdown: full_md,
                                    glossary: guard.glossary.clone(),
                                    updated_at_ms: Utc::now().timestamp_millis(),
                                });
                            }
                        }
                        let _ = events.send(EngineEvent::CopilotChunk {
                            request_id,
                            delta: String::new(),
                            done: true,
                            error: None,
                        });
                    }
                    Err(e) => {
                        let _ = events.send(EngineEvent::CopilotChunk {
                            request_id,
                            delta: String::new(),
                            done: true,
                            error: Some(e.to_string()),
                        });
                    }
                }
            });
        }
        ClientCommand::GenerateReview {
            request_id,
            utterances,
            mode,
            report_lang,
        } => {
            let cfg = state.config.read().await.clone();
            let http = state.http.clone();
            let events = state.events_tx.clone();
            tokio::spawn(async move {
                match generate_meeting_review(&http, &cfg, &utterances, &mode, &report_lang).await {
                    Ok(report) => {
                        let _ = events.send(EngineEvent::ReviewResult {
                            request_id,
                            report: Some(report),
                            error: None,
                        });
                    }
                    Err(e) => {
                        let _ = events.send(EngineEvent::ReviewResult {
                            request_id,
                            report: None,
                            error: Some(e.to_string()),
                        });
                    }
                }
            });
        }
        ClientCommand::SpeakTest { direction, text, provider } => {
            let mut cfg = state.config.read().await.clone();
            if let Some(p) = provider.filter(|p| !p.trim().is_empty()) {
                cfg.tts_provider = p;
            }
            let http = state.http.clone();
            let events = state.events_tx.clone();
            let outgoing = direction == "outgoing";
            let lang = if outgoing {
                cfg.outgoing_target_lang.clone()
            } else {
                cfg.target_lang.clone()
            };
            // Use the running session's queue when there is one, so the test goes through exactly
            // the same ordered, streaming path as real speech.
            {
                let guard = state.session.lock().await;
                if let Some(sess) = guard.as_ref() {
                    let q = if outgoing { &sess.outgoing_q } else { &sess.incoming_q };
                    if let Some(q) = q {
                        q.push(&text, &lang, &cfg, Some(std::time::Instant::now()));
                        return;
                    }
                }
            }
            tokio::spawn(async move {
                let started = std::time::Instant::now();
                let sink = if outgoing {
                    let (_pt_p, pt_c) = rtrb::RingBuffer::<f32>::new(4096);
                    match VirtualMicMixer::start(cfg.virtual_mic_device.clone(), pt_c) {
                        Ok(vm) => {
                            vm.set_dubbing_active(true);
                            vm.set_original_mode(OriginalMode::parse(&cfg.outgoing_original_mode));
                            let monitor = if cfg.self_monitor_enabled {
                                HeadphonePlayer::start(cfg.headphone_device.clone()).ok().map(Arc::new)
                            } else {
                                None
                            };
                            Ok(DubSink::VirtualMic { mixer: Arc::new(vm), monitor })
                        }
                        Err(e) => Err(e),
                    }
                } else {
                    HeadphonePlayer::start(cfg.headphone_device.clone())
                        .map(|hp| DubSink::Headphones(Arc::new(hp)))
                };
                match sink {
                    Ok(sink) => {
                        let dir: &'static str = if outgoing { "outgoing" } else { "incoming" };
                        let q = DubbingQueue::spawn(dir, sink, http, events);
                        q.push(&text, &lang, &cfg, Some(started));
                        // Keep the temporary device open until the audio has been played.
                        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                        for _ in 0..120 {
                            if q.backlog_ms() == 0 && started.elapsed().as_secs() > 2 {
                                break;
                            }
                            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                    }
                    Err(e) => {
                        let _ = events.send(EngineEvent::DubbingStatus {
                            direction,
                            state: "error".into(),
                            text: Some(e.to_string()),
                        });
                    }
                }
            });
        }
        ClientCommand::VoiceRecordStart => {
            let mut guard = state.recorder.lock().await;
            if guard.is_some() {
                return;
            }
            let dev = state.config.read().await.mic_device.clone();
            match tokio::task::spawn_blocking(move || {
                crate::audio::voice_recorder::VoiceRecorder::start(dev)
            })
            .await
            {
                Ok(Ok(rec)) => *guard = Some(rec),
                Ok(Err(e)) => {
                    let _ = state.events_tx.send(clone_event("clone", "", false, "error", None, Some(e.to_string())));
                    return;
                }
                Err(_) => return,
            }
            drop(guard);
            // Level meter for the recording UI, until the recorder is stopped or cancelled.
            let st = state.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    let guard = st.recorder.lock().await;
                    let Some(rec) = guard.as_ref() else { break };
                    let (level, seconds) = rec.meter();
                    let _ = st.events_tx.send(EngineEvent::VoiceRecordLevel { level, seconds });
                    if rec.elapsed_secs() > crate::audio::voice_recorder::MAX_SECONDS as f32 + 1.0 {
                        break;
                    }
                }
            });
        }
        ClientCommand::VoiceRecordCancel => {
            state.recorder.lock().await.take();
        }
        ClientCommand::VoiceRecordStop { consent, language, provider } => {
            let rec = state.recorder.lock().await.take();
            let events = state.events_tx.clone();
            let provider = if provider == "elevenlabs" { "elevenlabs" } else { "cartesia" };
            let Some(rec) = rec else {
                let _ = events.send(clone_event("clone", provider, false, "not_recording", None, None));
                return;
            };
            let cfg = state.config.read().await.clone();
            let http = state.http.clone();
            tokio::spawn(async move {
                if !consent {
                    drop(rec);
                    let _ = events.send(clone_event("clone", provider, false, "no_consent", None, None));
                    return;
                }
                let key = if provider == "elevenlabs" {
                    cfg.elevenlabs_api_key.clone()
                } else {
                    cfg.cartesia_api_key.clone()
                };
                if key.trim().is_empty() {
                    drop(rec);
                    let _ = events.send(clone_event("clone", provider, false, "no_key", None, None));
                    return;
                }
                let (wav, secs) = tokio::task::spawn_blocking(move || rec.finish_wav())
                    .await
                    .unwrap_or_default();
                // ElevenLabs instant clones need noticeably more audio than Cartesia to sound like you.
                let min_secs = if provider == "elevenlabs" { 30.0 } else { 8.0 };
                if secs < min_secs {
                    let _ = events.send(clone_event("clone", provider, false, "too_short", None, None));
                    return;
                }
                let name = format!("Veloce voice {}", Utc::now().format("%Y-%m-%d"));
                // The recording is moved into the request and dropped afterwards; only the id is kept.
                let res = if provider == "elevenlabs" {
                    crate::providers::elevenlabs::clone_voice(&http, &key, wav, &name).await
                } else {
                    let lang = crate::providers::tts_stream::cartesia_lang(&language);
                    crate::providers::cartesia::clone_voice(&http, &key, wav, lang, &name).await
                };
                let evt = match res {
                    Ok(id) => clone_event("clone", provider, true, "ok", Some(id), None),
                    Err(e) => {
                        let msg = e.to_string();
                        if let Some(id) = msg.strip_prefix("REQUIRES_VERIFICATION:") {
                            clone_event("clone", provider, false, "needs_verification", Some(id.to_string()), None)
                        } else {
                            clone_event("clone", provider, false, "error", None, Some(msg))
                        }
                    }
                };
                let _ = events.send(evt);
            });
        }
        ClientCommand::DeleteClonedVoice { voice_id, provider } => {
            let cfg = state.config.read().await.clone();
            let provider = if provider == "elevenlabs" { "elevenlabs" } else { "cartesia" };
            let key = if provider == "elevenlabs" {
                cfg.elevenlabs_api_key.clone()
            } else {
                cfg.cartesia_api_key.clone()
            };
            let http = state.http.clone();
            let events = state.events_tx.clone();
            tokio::spawn(async move {
                let evt = if key.trim().is_empty() {
                    clone_event("delete", provider, false, "no_key", None, None)
                } else {
                    let res = if provider == "elevenlabs" {
                        crate::providers::elevenlabs::delete_voice(&http, &key, &voice_id).await
                    } else {
                        crate::providers::cartesia::delete_voice(&http, &key, &voice_id).await
                    };
                    match res {
                        Ok(()) => clone_event("delete", provider, true, "ok", Some(voice_id), None),
                        Err(e) => clone_event("delete", provider, false, "error", Some(voice_id), Some(e.to_string())),
                    }
                };
                let _ = events.send(evt);
            });
        }
        ClientCommand::ClearDubbing => {
            if let Some(sess) = state.session.lock().await.as_ref() {
                sess.clear_dubbing();
            }
        }
        ClientCommand::TestVirtualMic => {
            let cfg = state.config.read().await.clone();
            let events = state.events_tx.clone();
            // A running session already owns the device; the test must not fight it for the stream.
            let running = state.session.lock().await.is_some();
            tokio::spawn(async move {
                let evt = if running {
                    EngineEvent::VirtualMicTestResult {
                        ok: false,
                        device: None,
                        paired_input: None,
                        peak: 0.0,
                        code: "session_running".into(),
                        detail: None,
                    }
                } else {
                    tokio::task::spawn_blocking(move || {
                        crate::audio::vmic_test::run(cfg.virtual_mic_device.clone())
                    })
                    .await
                    .unwrap_or(EngineEvent::VirtualMicTestResult {
                        ok: false,
                        device: None,
                        paired_input: None,
                        peak: 0.0,
                        code: "error".into(),
                        detail: Some("test task failed".into()),
                    })
                };
                let _ = events.send(evt);
            });
        }
    }
}
