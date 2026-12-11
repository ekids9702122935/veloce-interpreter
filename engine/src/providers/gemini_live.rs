use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::providers::StreamingAsrEvent;

const GEMINI_LIVE_WS_BASE: &str =
    "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

const CANDIDATE_LIVE_MODELS: &[&str] = &[
    "gemini-2.5-flash-native-audio-preview-12-2025",
    "gemini-2.5-flash-native-audio-preview-09-2025",
    "gemini-2.0-flash-live-001",
];

/// Batch ~30ms of 16kHz 16-bit mono PCM (16_000 * 2 * 0.03 = 960 bytes) per WebSocket frame for snappier first-word latency.
const LIVE_FRAME_TARGET_BYTES: usize = 960;
/// Keep 12.0s of recent 16kHz 16-bit mono PCM (64,000 bytes) for seamless hot-swap overlap & stall replay.
const PREROLL_RING_MAX_BYTES: usize = 384_000;
/// Overlap 1.25s (40,000 bytes) on hot-swaps so any sentence started during TurnComplete's 600ms server VAD window is replayed from its leading silence!
const HOTSWAP_OVERLAP_BYTES: usize = 40_000;
/// Pre-warm a fresh standby WebSocket at 38s (or 6 completed turns) and only swap during genuine local VAD silence (`!in_vad`) so active sentences are never clipped.
const PREWARM_AFTER_SECS: u64 = 28;
/// Sockets are only rotated rarely (every swap risks garbled words at the seam): the sliding-window context
/// compression keeps one socket healthy, and GoAway / stutter / stall detection still force a swap when needed.
const FORCE_ROTATE_AFTER_SECS: u64 = 44;
/// Live testing showed the native-audio ASR degrades into one-word garbage after ~50s on one socket, so sockets
/// are rotated at a natural pause (SWAP_QUIET_MS) before then, with a hard ceiling at FORCE_ROTATE_AFTER_SECS.
/// The retired socket keeps draining its not-yet-transcribed audio for DRAIN_MS so nothing in flight is lost.
const DRAIN_MS: u128 = 2_500;
const QUIET_SWAP_OVERLAP_BYTES: usize = 8_000;
const FORCE_SWAP_OVERLAP_BYTES: usize = 64_000;
/// Swapping is allowed at ANY detected pause (local VAD inactive) from this socket age on, giving many chances
/// to land between sentences before the hard ceiling forces a mid-speech swap.
const SWAP_WINDOW_OPENS_SECS: u64 = 30;
/// Swap sockets in a pause only after the speaker has been quiet this long, so the old socket's
/// not-yet-transcribed audio is never thrown away by a mid-sentence breath.
const SWAP_QUIET_MS: u128 = 400;
const STALL_WATCHDOG_MS: u128 = 6_000;
/// A fresh socket first digests a burst of replayed audio, so give it a longer leash before calling it stalled
/// (otherwise a recovery immediately triggers another recovery).
const STALL_GRACE_AFTER_SWAP_MS: u128 = 10_000;
const STALL_WATCHDOG_AFTER_SWAP_MS: u128 = 7_000;
/// On a stall recovery, replay everything the dead socket never answered (the whole stall window plus margin),
/// otherwise the first seconds of the stalled speech are lost for good.
const STALL_REPLAY_BYTES: usize = ((STALL_WATCHDOG_MS as usize + 1_500) * 32) as usize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeminiLiveMsg {
    SetupComplete,
    GoAway,
    InterimTranscript(String),
    InputTranscriptChunk { text: String, finished: bool },
    TurnComplete,
}

pub fn build_live_setup_payload(model: &str, vad_silence_ms: u64, glossary: &str) -> Value {
    let normalized_model = if model.starts_with("models/") {
        model.to_string()
    } else {
        format!("models/{model}")
    };
    // Keep silenceDurationMs >= 600ms with END_SENSITIVITY_LOW so server VAD never chops mid-sentence breathing pauses!
    let clamped_silence = vad_silence_ms.clamp(600, 1400);

    let mut instruction = String::from(
        "Remain strictly silent at all times. Never speak, never answer questions, and output minimal silence if a turn completes. You are used strictly for passive inputAudioTranscription.",
    );
    let glossary_terms: String = glossary.trim().chars().take(600).collect();
    if !glossary_terms.is_empty() {
        instruction.push_str(
            " The speakers may use these proper nouns / product names; when transcribing, spell them exactly like this if the audio sounds similar: ",
        );
        instruction.push_str(&glossary_terms);
        instruction.push('.');
    }

    json!({
        "setup": {
            "model": normalized_model,
            "generationConfig": {
                "responseModalities": ["AUDIO"],
                "temperature": 0.0
            },
            "systemInstruction": {
                "parts": [{
                    "text": instruction
                }]
            },
            "inputAudioTranscription": {},
            "realtimeInputConfig": {
                "automaticActivityDetection": {
                    "disabled": false,
                    "startOfSpeechSensitivity": "START_SENSITIVITY_HIGH",
                    "endOfSpeechSensitivity": "END_SENSITIVITY_LOW",
                    "prefixPaddingMs": 120,
                    "silenceDurationMs": clamped_silence
                }
            },
            "contextWindowCompression": {
                "slidingWindow": {}
            }
        }
    })
}

pub fn build_realtime_audio_payload(pcm16_le_bytes: &[u8]) -> String {
    crate::usage::record("gemini", "audio_sec", crate::usage::pcm16k_seconds(pcm16_le_bytes.len()));
    json!({
        "realtimeInput": {
            "audio": {
                "mimeType": "audio/pcm;rate=16000",
                "data": B64.encode(pcm16_le_bytes)
            }
        }
    })
    .to_string()
}

pub fn parse_gemini_live_message(raw: &str) -> Vec<GeminiLiveMsg> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let mut events = Vec::new();

    if val.get("setupComplete").is_some() || val.get("setup_complete").is_some() {
        events.push(GeminiLiveMsg::SetupComplete);
    }
    if val.get("goAway").is_some() || val.get("go_away").is_some() {
        events.push(GeminiLiveMsg::GoAway);
    }

    if let Some(sc) = val
        .get("serverContent")
        .or_else(|| val.get("server_content"))
    {
        if let Some(interim) = sc
            .get("interimInputTranscription")
            .or_else(|| sc.get("interim_input_transcription"))
        {
            if let Some(txt) = interim.get("text").and_then(|v| v.as_str()) {
                if !txt.trim().is_empty() {
                    events.push(GeminiLiveMsg::InterimTranscript(txt.to_string()));
                }
            }
        }

        if let Some(trans) = sc
            .get("inputTranscription")
            .or_else(|| sc.get("input_transcription"))
        {
            let txt = trans
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let finished = trans
                .get("finished")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if !txt.is_empty() || finished {
                events.push(GeminiLiveMsg::InputTranscriptChunk {
                    text: txt,
                    finished,
                });
            }
        }

        let turn_done = sc
            .get("turnComplete")
            .or_else(|| sc.get("turn_complete"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || sc
                .get("generationComplete")
                .or_else(|| sc.get("generation_complete"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        if turn_done {
            events.push(GeminiLiveMsg::TurnComplete);
        }
    }

    events
}

fn build_model_candidates(preferred: &str) -> Vec<String> {
    let mut out = Vec::new();
    let pref = preferred.trim();
    if !pref.is_empty() {
        out.push(pref.to_string());
    }
    for &m in CANDIDATE_LIVE_MODELS {
        if !out.iter().any(|existing| existing == m) {
            out.push(m.to_string());
        }
    }
    out
}

/// Detects native-audio BidiGenerateContent KV-cache degradation stutters
/// (e.g. `"I'm going to say 'em 120 m'sing ah ni- 's'm's 'n't as 'n't as 'em"`).
pub fn is_asr_stutter_gibberish(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.len() < 12 {
        return false;
    }
    let mut multi_apostrophe_tokens = 0usize;
    let mut broken_affix_tokens = 0usize;
    let mut total_tokens = 0usize;

    for tok in trimmed.split_whitespace() {
        total_tokens += 1;
        let apos_count = tok.chars().filter(|&c| c == '\'' || c == '’').count();
        if apos_count >= 2 {
            multi_apostrophe_tokens += 1;
        }
        if tok.starts_with('\'')
            || tok.starts_with('’')
            || (tok.ends_with('-') && tok.len() <= 5)
        {
            broken_affix_tokens += 1;
        }
    }

    if multi_apostrophe_tokens >= 1 && broken_affix_tokens >= 2 {
        return true;
    }
    total_tokens >= 5 && broken_affix_tokens >= 3
}

enum LiveSocketEvent {
    Msg(GeminiLiveMsg),
    Closed,
}

struct LiveSocketSession {
    audio_tx: mpsc::Sender<Vec<u8>>,
    events_rx: mpsc::UnboundedReceiver<LiveSocketEvent>,
    connected_at: Instant,
    turn_count: usize,
    writer_task: JoinHandle<()>,
    reader_task: JoinHandle<()>,
}

impl LiveSocketSession {
    fn shutdown(self) {
        drop(self.audio_tx);
        self.reader_task.abort();
        let writer = self.writer_task;
        tokio::spawn(async move {
            let _ = tokio::time::timeout(Duration::from_millis(400), writer).await;
        });
    }
}

async fn connect_ready_live_socket(
    api_key: &str,
    candidates: &[String],
    vad_silence_ms: u64,
    glossary: &str,
) -> Result<(LiveSocketSession, usize)> {
    let mut last_err = String::new();
    for (idx, model) in candidates.iter().enumerate() {
        let url = format!("{GEMINI_LIVE_WS_BASE}?key={api_key}");
        let (ws_stream, _) = match connect_async(&url).await {
            Ok(pair) => pair,
            Err(e) => {
                last_err = format!("WS connect failed ({model}): {e}");
                continue;
            }
        };

        let (mut write, mut read) = ws_stream.split();
        let setup_json = build_live_setup_payload(model, vad_silence_ms, glossary).to_string();
        if let Err(e) = write.send(Message::Text(setup_json.into())).await {
            last_err = format!("Setup send failed ({model}): {e}");
            continue;
        }

        let setup_deadline = tokio::time::Instant::now() + Duration::from_secs(7);
        let mut setup_ok = false;
        while tokio::time::Instant::now() < setup_deadline {
            tokio::select! {
                _ = tokio::time::sleep_until(setup_deadline) => {
                    last_err = format!("Timeout waiting for setupComplete ({model})");
                    break;
                }
                msg = read.next() => {
                    match msg {
                        Some(Ok(Message::Text(txt))) => {
                            if parse_gemini_live_message(&txt).contains(&GeminiLiveMsg::SetupComplete) {
                                setup_ok = true;
                                break;
                            }
                        }
                        Some(Ok(Message::Binary(bin))) => {
                            if let Ok(txt) = std::str::from_utf8(&bin) {
                                if parse_gemini_live_message(txt).contains(&GeminiLiveMsg::SetupComplete) {
                                    setup_ok = true;
                                    break;
                                }
                            }
                        }
                        Some(Ok(Message::Ping(p))) => {
                            let _ = write.send(Message::Pong(p)).await;
                        }
                        Some(Ok(Message::Close(frame))) => {
                            last_err = frame
                                .map(|f| format!("WS close {}: {}", f.code, f.reason))
                                .unwrap_or_else(|| "WS closed during setup".into());
                            break;
                        }
                        Some(Err(e)) => {
                            last_err = format!("WS error during setup: {e}");
                            break;
                        }
                        None => {
                            last_err = "WS EOF during setup".into();
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }

        if !setup_ok {
            tracing::warn!("Gemini Live candidate {model} rejected setup: {last_err}");
            continue;
        }

        let (audio_tx, mut audio_rx) = mpsc::channel::<Vec<u8>>(256);
        let (pong_tx, mut pong_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let (events_tx, events_rx) = mpsc::unbounded_channel::<LiveSocketEvent>();

        // Dedicated non-blocking Writer Task so large incoming server `modelTurn` audio NEVER blocks outgoing PCM!
        let writer_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    Some(p) = pong_rx.recv() => {
                        if write.send(Message::Pong(p.into())).await.is_err() {
                            break;
                        }
                    }
                    maybe_pcm = audio_rx.recv() => {
                        match maybe_pcm {
                            Some(pcm_bytes) => {
                                let payload = build_realtime_audio_payload(&pcm_bytes);
                                if write.send(Message::Text(payload.into())).await.is_err() {
                                    break;
                                }
                            }
                            None => {
                                let _ = write.send(Message::Close(None)).await;
                                break;
                            }
                        }
                    }
                }
            }
        });

        // Dedicated fast Reader Task drains & discards bulky `modelTurn` frames immediately at line speed
        let reader_task = tokio::spawn(async move {
            while let Some(msg) = read.next().await {
                match msg {
                    Ok(Message::Text(txt)) => {
                        for ev in parse_gemini_live_message(&txt) {
                            let _ = events_tx.send(LiveSocketEvent::Msg(ev));
                        }
                    }
                    Ok(Message::Binary(bin)) => {
                        if let Ok(txt) = std::str::from_utf8(&bin) {
                            for ev in parse_gemini_live_message(txt) {
                                let _ = events_tx.send(LiveSocketEvent::Msg(ev));
                            }
                        }
                    }
                    Ok(Message::Ping(p)) => {
                        let _ = pong_tx.send(p.to_vec());
                    }
                    Ok(Message::Close(_)) | Err(_) => break,
                    _ => {}
                }
            }
            let _ = events_tx.send(LiveSocketEvent::Closed);
        });

        tracing::info!("Gemini Live session ready on {model}");
        return Ok((
            LiveSocketSession {
                audio_tx,
                events_rx,
                connected_at: Instant::now(),
                turn_count: 0,
                writer_task,
                reader_task,
            },
            idx,
        ));
    }

    Err(anyhow!(
        "All Gemini Live candidate models failed handshake ({last_err})"
    ))
}

fn push_preroll(ring: &mut VecDeque<u8>, bytes: &[u8]) {
    let keep = bytes.len().min(PREROLL_RING_MAX_BYTES);
    let slice = &bytes[bytes.len() - keep..];
    while ring.len() + slice.len() > PREROLL_RING_MAX_BYTES {
        ring.pop_front();
    }
    ring.extend(slice.iter().copied());
}

fn replay_preroll_tail(ring: &VecDeque<u8>, tail_bytes: usize, tx: &mpsc::Sender<Vec<u8>>) {
    if ring.is_empty() || tail_bytes == 0 {
        return;
    }
    // Keep 16-bit sample alignment (even byte count)
    let mut take_n = ring.len().min(tail_bytes);
    take_n -= take_n % 2;
    if take_n == 0 {
        return;
    }
    let start = ring.len() - take_n;
    let replay_vec: Vec<u8> = ring.iter().skip(start).copied().collect();
    for chunk in replay_vec.chunks(LIVE_FRAME_TARGET_BYTES * 2) {
        if tx.try_send(chunk.to_vec()).is_err() {
            break;
        }
    }
}

#[allow(unused_assignments, unused_variables)]
pub async fn spawn_gemini_live_stream(
    api_key: String,
    preferred_model: String,
    vad_silence_ms: u64,
    glossary: String,
    capture_enabled: Arc<AtomicBool>,
    vad_active: Arc<AtomicBool>,
    mut pcm_rx: mpsc::Receiver<Vec<u8>>,
    out_tx: mpsc::UnboundedSender<StreamingAsrEvent>,
    stop_flag: Arc<AtomicBool>,
) -> Result<()> {
    let key = api_key.trim().to_string();
    if key.is_empty() {
        return Err(anyhow!("Gemini API key is empty"));
    }

    let mut candidates = build_model_candidates(&preferred_model);
    let mut ever_connected = false;
    let mut replay_bytes_on_connect: usize = 44_800;
    let mut preroll_ring: VecDeque<u8> = VecDeque::with_capacity(PREROLL_RING_MAX_BYTES + 2048);
    let mut audio_batch: Vec<u8> = Vec::with_capacity(LIVE_FRAME_TARGET_BYTES * 2);

    while !stop_flag.load(Ordering::Relaxed) {
        // Lazy connect: do NOT hog a concurrent Gemini Live WebSocket while mic/system capture is muted!
        if !capture_enabled.load(Ordering::Relaxed) {
            while pcm_rx.try_recv().is_ok() {}
            tokio::time::sleep(Duration::from_millis(120)).await;
            continue;
        }

        let (mut active_sock, winning_idx) =
            match connect_ready_live_socket(&key, &candidates, vad_silence_ms, &glossary).await {
                Ok(pair) => pair,
                Err(e) => {
                    if !ever_connected {
                        return Err(e);
                    }
                    tracing::warn!("Gemini Live reconnect failed, retrying: {e}");
                    tokio::time::sleep(Duration::from_millis(450)).await;
                    continue;
                }
            };

        ever_connected = true;
        if winning_idx != 0 {
            let working = candidates.remove(winning_idx);
            candidates.insert(0, working);
        }

        // If we reconnected after a stall/drop with recent speech in preroll_ring, replay 1.4s so words aren't lost!
        if vad_active.load(Ordering::Relaxed) && !preroll_ring.is_empty() {
            replay_preroll_tail(&preroll_ring, replay_bytes_on_connect, &active_sock.audio_tx);
        }
        replay_bytes_on_connect = 44_800;

        while pcm_rx.len() > 20 {
            if pcm_rx.try_recv().is_err() {
                break;
            }
        }
        audio_batch.clear();

        let mut standby_task: Option<JoinHandle<Result<(LiveSocketSession, usize)>>> = None;
        let mut standby_ready: Option<LiveSocketSession> = None;

        let mut flush_tick = tokio::time::interval(Duration::from_millis(25));
        let mut health_tick = tokio::time::interval(Duration::from_millis(250));
        let mut speech_unanswered_since: Option<Instant> = None;
        let mut last_transcript_ended_sentence = false;
        let mut muted_since: Option<Instant> = None;
        let mut stream_eof = false;
        // Loopback capture can stop delivering frames the moment playback goes quiet, so the server VAD never
        // sees the trailing silence and holds the last sentence for many seconds. Fill that gap with real
        // silence frames (bounded) so end-of-speech triggers promptly.
        let mut last_pcm_at = Instant::now();
        let mut audio_since_fill = false;
        let mut synthetic_silence_ms: u64 = 0;
        let mut quiet_since: Option<Instant> = Some(Instant::now());
        let mut draining: Option<(LiveSocketSession, Instant)> = None;
        let mut seen_sock_connected_at = active_sock.connected_at;
        let mut swap_seen_at = Instant::now();

        loop {
            if stop_flag.load(Ordering::Relaxed) {
                active_sock.shutdown();
                if let Some(sb) = standby_ready.take() {
                    sb.shutdown();
                }
                if let Some(t) = standby_task.take() {
                    t.abort();
                }
                return Ok(());
            }

            // Poll background standby connection completion without blocking
            if standby_task
                .as_ref()
                .map(|t| t.is_finished())
                .unwrap_or(false)
            {
                if let Some(t) = standby_task.take() {
                    if let Ok(Ok((sb_sock, _))) = t.await {
                        standby_ready = Some(sb_sock);
                    }
                }
            }

            tokio::select! {
                drained = async {
                    match draining.as_mut() {
                        Some((sock, _)) => sock.events_rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    match drained {
                        Some(LiveSocketEvent::Msg(GeminiLiveMsg::InterimTranscript(text))) => {
                            if !is_asr_stutter_gibberish(&text) {
                                let _ = out_tx.send(StreamingAsrEvent {
                                    text,
                                    is_delta: false,
                                    is_final: false,
                                    speech_final: false,
                                    speaker_label: None,
                                });
                            }
                        }
                        Some(LiveSocketEvent::Msg(GeminiLiveMsg::InputTranscriptChunk { text, finished })) => {
                            if !is_asr_stutter_gibberish(&text) {
                                let _ = out_tx.send(StreamingAsrEvent {
                                    text,
                                    is_delta: true,
                                    is_final: finished,
                                    speech_final: finished,
                                    speaker_label: None,
                                });
                            }
                        }
                        Some(LiveSocketEvent::Msg(_)) => {}
                        Some(LiveSocketEvent::Closed) | None => {
                            if let Some((old, _)) = draining.take() {
                                old.shutdown();
                            }
                        }
                    }
                }
                maybe_pcm = pcm_rx.recv() => {
                    match maybe_pcm {
                        Some(chunk) => {
                            if !capture_enabled.load(Ordering::Relaxed) {
                                continue;
                            }
                            last_pcm_at = Instant::now();
                            audio_since_fill = true;
                            synthetic_silence_ms = 0;
                            push_preroll(&mut preroll_ring, &chunk);
                            audio_batch.extend_from_slice(&chunk);
                            if audio_batch.len() >= LIVE_FRAME_TARGET_BYTES {
                                let frame = std::mem::take(&mut audio_batch);
                                if active_sock.audio_tx.try_send(frame).is_err() {
                                    // Active socket writer closed or backed up -> break or hot-swap
                                    if let Some(sb) = standby_ready.take() {
                                        replay_preroll_tail(&preroll_ring, HOTSWAP_OVERLAP_BYTES, &sb.audio_tx);
                                        let old = std::mem::replace(&mut active_sock, sb);
                                        old.shutdown();
                                        speech_unanswered_since = None;
                                    } else {
                                        active_sock.shutdown();
                                        break;
                                    }
                                }
                            }
                        }
                        None => {
                            stream_eof = true;
                            break;
                        }
                    }
                }
                _ = flush_tick.tick() => {
                    if !audio_batch.is_empty() {
                        let frame = std::mem::take(&mut audio_batch);
                        let _ = active_sock.audio_tx.try_send(frame);
                    } else if audio_since_fill
                        && capture_enabled.load(Ordering::Relaxed)
                        && last_pcm_at.elapsed() >= Duration::from_millis(350)
                    {
                        // 25ms of 16kHz 16-bit mono silence per tick (800 bytes), up to ~1.2s per quiet period.
                        if synthetic_silence_ms < 1_200 {
                            if active_sock.audio_tx.try_send(vec![0u8; 800]).is_ok() {
                                synthetic_silence_ms += 25;
                            }
                        } else {
                            audio_since_fill = false;
                        }
                    }
                }
                maybe_ev = active_sock.events_rx.recv() => {
                    match maybe_ev {
                        Some(LiveSocketEvent::Msg(msg)) => {
                            let mut force_swap_on_poison = false;
                            match msg {
                                GeminiLiveMsg::SetupComplete => {}
                                GeminiLiveMsg::GoAway => {
                                    force_swap_on_poison = true;
                                }
                                GeminiLiveMsg::InterimTranscript(text) => {
                                    speech_unanswered_since = None;
                                    if is_asr_stutter_gibberish(&text) {
                                        tracing::warn!("Gemini Live KV-cache stutter detected in interim, hot-swapping!");
                                        force_swap_on_poison = true;
                                    } else {
                                        let _ = out_tx.send(StreamingAsrEvent {
                                            text,
                                            is_delta: false,
                                            is_final: false,
                                            speech_final: false,
                                            speaker_label: None,
                                        });
                                    }
                                }
                                GeminiLiveMsg::InputTranscriptChunk { text, finished } => {
                                    speech_unanswered_since = None;
                                    if is_asr_stutter_gibberish(&text) {
                                        tracing::warn!("Gemini Live KV-cache stutter detected in chunk, hot-swapping!");
                                        force_swap_on_poison = true;
                                    } else {
                                        let trimmed = text.trim();
                                        tracing::debug!(target: "live", "transcript chunk finished={finished}: {trimmed}");
                                        if !trimmed.is_empty() {
                                            last_transcript_ended_sentence = trimmed
                                                .chars()
                                                .last()
                                                .map(|c| matches!(c, '.' | '?' | '!' | '。' | '？' | '！'))
                                                .unwrap_or(false);
                                        }
                                        let _ = out_tx.send(StreamingAsrEvent {
                                            text,
                                            is_delta: true,
                                            is_final: finished,
                                            speech_final: finished,
                                            speaker_label: None,
                                        });
                                    }
                                }
                                GeminiLiveMsg::TurnComplete => {
                                    tracing::info!(target: "live", "TurnComplete (turn #{}, socket age {}s)", active_sock.turn_count + 1, active_sock.connected_at.elapsed().as_secs());
                                    active_sock.turn_count += 1;
                                    speech_unanswered_since = None;
                                    let _ = out_tx.send(StreamingAsrEvent {
                                        text: String::new(),
                                        is_delta: false,
                                        is_final: true,
                                        speech_final: true,
                                        speaker_label: None,
                                    });
                                    // Only hot-swap at TurnComplete if the speaker is currently silent (`!vad_active`),
                                    // or replay full 1.25s overlap so words spoken during TurnComplete's 600ms latency are never lost!
                                    if !vad_active.load(Ordering::Relaxed)
                                        && quiet_since
                                            .map(|t| t.elapsed().as_millis() >= 700)
                                            .unwrap_or(false)
                                    {
                                        if let Some(sb) = standby_ready.take() {
                                            tracing::info!("Hot-swapping Gemini Live session cleanly during post-turn silence");
                                            replay_preroll_tail(&preroll_ring, QUIET_SWAP_OVERLAP_BYTES, &sb.audio_tx);
                                            let old = std::mem::replace(&mut active_sock, sb);
                                            if let Some((prev, _)) = draining.replace((old, Instant::now())) { prev.shutdown(); }
                                            last_transcript_ended_sentence = false;
                                        }
                                    }
                                }
                            }

                            if force_swap_on_poison {
                                if let Some(sb) = standby_ready.take() {
                                    replay_preroll_tail(&preroll_ring, 32_000, &sb.audio_tx);
                                    let old = std::mem::replace(&mut active_sock, sb);
                                    old.shutdown();
                                    speech_unanswered_since = None;
                                } else {
                                    active_sock.shutdown();
                                    break;
                                }
                            }
                        }
                        Some(LiveSocketEvent::Closed) | None => {
                            if let Some(sb) = standby_ready.take() {
                                tracing::info!("Active Gemini Live socket closed, promoting hot standby immediately");
                                replay_preroll_tail(&preroll_ring, 25_600, &sb.audio_tx);
                                let old = std::mem::replace(&mut active_sock, sb);
                                old.shutdown();
                                speech_unanswered_since = None;
                            } else {
                                active_sock.shutdown();
                                break;
                            }
                        }
                    }
                }
                _ = health_tick.tick() => {
                    // Release idle socket if capture was muted for > 4s
                    if !capture_enabled.load(Ordering::Relaxed) {
                        let m_since = *muted_since.get_or_insert_with(Instant::now);
                        if m_since.elapsed() >= Duration::from_secs(4) {
                            active_sock.shutdown();
                            if let Some(sb) = standby_ready.take() {
                                sb.shutdown();
                            }
                            if let Some(t) = standby_task.take() {
                                t.abort();
                            }
                            break;
                        }
                    } else {
                        muted_since = None;
                    }

                    if draining
                        .as_ref()
                        .map(|(_, t)| t.elapsed().as_millis() >= DRAIN_MS)
                        .unwrap_or(false)
                    {
                        if let Some((old, _)) = draining.take() {
                            old.shutdown();
                        }
                    }
                    if active_sock.connected_at != seen_sock_connected_at {
                        seen_sock_connected_at = active_sock.connected_at;
                        swap_seen_at = Instant::now();
                        speech_unanswered_since = None;
                    }
                    let age_secs = active_sock.connected_at.elapsed().as_secs();
                    let in_vad = vad_active.load(Ordering::Relaxed);
                    if in_vad {
                        quiet_since = None;
                    } else if quiet_since.is_none() {
                        quiet_since = Some(Instant::now());
                    }
                    let quiet_long_enough = quiet_since
                        .map(|t| t.elapsed().as_millis() >= SWAP_QUIET_MS)
                        .unwrap_or(false);

                    // 1. Pre-warm standby session in background at 38s (or 6 turns) before KV-cache fatigue
                    let needs_prewarm = age_secs >= PREWARM_AFTER_SECS || active_sock.turn_count >= 60;
                    if needs_prewarm && standby_ready.is_none() && standby_task.is_none() {
                        let key_bg = key.clone();
                        let cands_bg = candidates.clone();
                        let glossary_bg = glossary.clone();
                        standby_task = Some(tokio::spawn(async move {
                            connect_ready_live_socket(&key_bg, &cands_bg, vad_silence_ms, &glossary_bg).await
                        }));
                    }

                    // 2. Promote pre-warmed standby ONLY during quiet pause (`!in_vad`), or at hard ceiling (55s) with full 1.25s overlap replay
                    if standby_ready.is_some()
                        && ((!in_vad && age_secs >= SWAP_WINDOW_OPENS_SECS) || quiet_long_enough || age_secs >= FORCE_ROTATE_AFTER_SECS)
                    {
                        if let Some(sb) = standby_ready.take() {
                            tracing::info!("Hot-swapping Gemini Live session (age={}s, turns={})", age_secs, active_sock.turn_count);
                            let overlap = if !in_vad { QUIET_SWAP_OVERLAP_BYTES } else { FORCE_SWAP_OVERLAP_BYTES };
                            replay_preroll_tail(&preroll_ring, overlap, &sb.audio_tx);
                            let old = std::mem::replace(&mut active_sock, sb);
                            if let Some((prev, _)) = draining.replace((old, Instant::now())) {
                                prev.shutdown();
                            }
                            speech_unanswered_since = None;
                            last_transcript_ended_sentence = false;
                        }
                    }

                    // 3. Active Speech Stall Watchdog: if speaker is talking continuously for >= 2.6s
                    // with ZERO server transcription response, immediately self-heal & replay last 1.6s audio!
                    if in_vad {
                        let since = *speech_unanswered_since.get_or_insert_with(Instant::now);
                        let stall_limit = if swap_seen_at.elapsed().as_millis() < STALL_GRACE_AFTER_SWAP_MS {
                            STALL_WATCHDOG_AFTER_SWAP_MS
                        } else {
                            STALL_WATCHDOG_MS
                        };
                        if since.elapsed().as_millis() >= stall_limit {
                            tracing::warn!("Gemini Live stall detected ({}ms unanswered VAD), recovering with audio replay!", since.elapsed().as_millis());
                            speech_unanswered_since = None;
                            if let Some(sb) = standby_ready.take() {
                                replay_preroll_tail(&preroll_ring, STALL_REPLAY_BYTES, &sb.audio_tx);
                                let old = std::mem::replace(&mut active_sock, sb);
                                old.shutdown();
                            } else {
                                if let Some(t) = standby_task.take() {
                                    t.abort();
                                }
                                active_sock.shutdown();
                                replay_bytes_on_connect = STALL_REPLAY_BYTES;
                                break;
                            }
                        }
                    } else {
                        speech_unanswered_since = None;
                    }
                }
            }
        }

        if let Some(sb) = standby_ready.take() {
            sb.shutdown();
        }
        if let Some((old, _)) = draining.take() {
            old.shutdown();
        }
        if let Some(t) = standby_task.take() {
            t.abort();
        }
        if stream_eof || stop_flag.load(Ordering::Relaxed) {
            break;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_live_setup_payload() {
        let payload = build_live_setup_payload("gemini-2.5-flash-native-audio-preview-12-2025", 480, "Ruruki, Veloce");
        let setup = payload.get("setup").unwrap();
        assert_eq!(
            setup.get("model").and_then(|v| v.as_str()),
            Some("models/gemini-2.5-flash-native-audio-preview-12-2025")
        );
        assert!(setup.get("inputAudioTranscription").is_some());
        assert_eq!(
            setup["realtimeInputConfig"]["automaticActivityDetection"]["endOfSpeechSensitivity"]
                .as_str(),
            Some("END_SENSITIVITY_LOW")
        );
        assert_eq!(
            setup["realtimeInputConfig"]["automaticActivityDetection"]["silenceDurationMs"]
                .as_u64(),
            Some(600)
        );
        assert!(setup.get("contextWindowCompression").is_some());
        let instr = setup["systemInstruction"]["parts"][0]["text"].as_str().unwrap();
        assert!(instr.contains("Ruruki, Veloce"));
    }

    #[test]
    fn test_parse_gemini_live_setup_and_transcription() {
        assert_eq!(
            parse_gemini_live_message(r#"{"setupComplete":{}}"#),
            vec![GeminiLiveMsg::SetupComplete]
        );
        assert_eq!(
            parse_gemini_live_message(r#"{"goAway":{"timeLeft":"10s"}}"#),
            vec![GeminiLiveMsg::GoAway]
        );

        let interim = r#"{
            "serverContent": {
                "interimInputTranscription": { "text": "Hello every" }
            }
        }"#;
        assert_eq!(
            parse_gemini_live_message(interim),
            vec![GeminiLiveMsg::InterimTranscript("Hello every".into())]
        );

        let chunk = r#"{
            "serverContent": {
                "inputTranscription": { "text": "one, welcome.", "finished": true },
                "turnComplete": true
            }
        }"#;
        assert_eq!(
            parse_gemini_live_message(chunk),
            vec![
                GeminiLiveMsg::InputTranscriptChunk {
                    text: "one, welcome.".into(),
                    finished: true,
                },
                GeminiLiveMsg::TurnComplete,
            ]
        );

        // Model audio-only turn should produce no transcript events
        let model_audio = r#"{
            "serverContent": {
                "modelTurn": { "parts": [{ "inlineData": { "mimeType": "audio/pcm", "data": "AAAA" } }] }
            }
        }"#;
        assert!(parse_gemini_live_message(model_audio).is_empty());
    }

    #[test]
    fn test_is_asr_stutter_gibberish() {
        assert!(is_asr_stutter_gibberish(
            "I'm going to say 'em 120 m'sing ah ni- 's'm's 'n't as 'n't as 'em from some"
        ));
        assert!(!is_asr_stutter_gibberish(
            "I'm sure we don't have a problem, let's check what's next in Notion."
        ));
        assert!(!is_asr_stutter_gibberish("Hi, I'm Julia."));
    }
}
