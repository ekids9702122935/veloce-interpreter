use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, StreamTrait};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
    Arc, Mutex, OnceLock,
};
use std::time::Instant;

use crate::audio::devices::{find_output_device, find_virtual_mic_output};

/// How the user's real voice is treated on the virtual mic while dubbing is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginalMode {
    /// Only the translated voice is sent; the original is muted (default).
    Replace,
    /// The original stays audible underneath the translation at about -20 dB.
    Duck,
    /// Original and translation are both sent at full volume.
    Mix,
}

impl OriginalMode {
    pub fn parse(s: &str) -> Self {
        match s {
            "duck" => OriginalMode::Duck,
            "mix" => OriginalMode::Mix,
            _ => OriginalMode::Replace,
        }
    }
    fn to_u8(self) -> u8 {
        match self {
            OriginalMode::Replace => 0,
            OriginalMode::Duck => 1,
            OriginalMode::Mix => 2,
        }
    }
    fn from_u8(v: u8) -> Self {
        match v {
            1 => OriginalMode::Duck,
            2 => OriginalMode::Mix,
            _ => OriginalMode::Replace,
        }
    }
}

/// -20 dB
pub const DUCK_GAIN: f32 = 0.1;

pub fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Which gain the real microphone should ramp towards.
pub fn target_mic_gain(
    mode: OriginalMode,
    dubbing_active: bool,
    tts_present: bool,
    fallback: bool,
) -> f32 {
    if fallback || (!dubbing_active && !tts_present) {
        return 1.0;
    }
    match mode {
        OriginalMode::Replace => 0.0,
        OriginalMode::Duck => DUCK_GAIN,
        OriginalMode::Mix => 1.0,
    }
}

/// Pure sample mixing step extracted for deterministic unit testing.
pub fn mix_virtual_mic_sample(
    mic_sample: Option<f32>,
    tts_sample: Option<f32>,
    target_mic_gain: f32,
    mic_gain: &mut f32,
) -> f32 {
    // Smooth ~5ms ramp (@48kHz ~ 200 samples -> 0.005 step) to avoid pops/clicks
    let step = 0.005;
    if *mic_gain < target_mic_gain {
        *mic_gain = (*mic_gain + step).min(target_mic_gain);
    } else if *mic_gain > target_mic_gain {
        *mic_gain = (*mic_gain - step).max(target_mic_gain);
    }

    let mic_part = mic_sample.unwrap_or(0.0) * (*mic_gain);
    let tts_part = tts_sample.unwrap_or(0.0);
    (mic_part + tts_part).clamp(-1.0, 1.0)
}

/// Streaming linear resampler that keeps its phase between chunks, so TTS audio can be pushed
/// as it arrives without clicks at chunk borders. `speed` > 1.0 plays faster (used for backlog catch-up).
pub struct StreamResampler {
    base_step: f64,
    pos: f64,
    prev: f32,
}

impl StreamResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            base_step: src_rate as f64 / dst_rate.max(1) as f64,
            pos: 0.0,
            prev: 0.0,
        }
    }

    pub fn process(&mut self, input: &[i16], speed: f32, out: &mut Vec<f32>) {
        let n = input.len();
        if n == 0 {
            return;
        }
        let step = self.base_step * speed.clamp(0.5, 2.0) as f64;
        let sample = |i: isize, prev: f32| -> f32 {
            if i < 0 {
                prev
            } else {
                input[i as usize] as f32 / 32768.0
            }
        };
        while self.pos < n as f64 - 1.0 {
            let i = self.pos.floor();
            let frac = (self.pos - i) as f32;
            let i = i as isize;
            let a = sample(i, self.prev);
            let b = sample(i + 1, self.prev);
            out.push(a + (b - a) * frac);
            self.pos += step;
        }
        self.pos -= n as f64;
        self.prev = input[n - 1] as f32 / 32768.0;
    }
}

struct MixShared {
    dubbing_active: AtomicBool,
    mode: AtomicU8,
    fallback_until_ms: AtomicU64,
    hold_until_ms: AtomicU64,
    clear: AtomicBool,
    produced: AtomicU64,
    consumed: AtomicU64,
}

struct MixerCore {
    passthrough: Consumer<f32>,
    tts: Consumer<f32>,
    shared: Arc<MixShared>,
    mic_gain: f32,
    dub: bool,
    mode: OriginalMode,
    fallback: bool,
    popped: u64,
}

impl MixerCore {
    fn begin(&mut self) {
        self.dub = self.shared.dubbing_active.load(Ordering::Relaxed)
            || now_ms() < self.shared.hold_until_ms.load(Ordering::Relaxed);
        self.mode = OriginalMode::from_u8(self.shared.mode.load(Ordering::Relaxed));
        self.fallback = now_ms() < self.shared.fallback_until_ms.load(Ordering::Relaxed);
        if self.shared.clear.swap(false, Ordering::Relaxed) {
            while self.tts.pop().is_ok() {
                self.popped += 1;
            }
        }
    }

    fn next(&mut self) -> f32 {
        let mic_s = self.passthrough.pop().ok();
        let tts_s = self.tts.pop().ok();
        if tts_s.is_some() {
            self.popped += 1;
        }
        let target = target_mic_gain(self.mode, self.dub, tts_s.is_some(), self.fallback);
        mix_virtual_mic_sample(mic_s, tts_s, target, &mut self.mic_gain)
    }

    fn end(&mut self) {
        if self.popped > 0 {
            self.shared.consumed.fetch_add(self.popped, Ordering::Relaxed);
            self.popped = 0;
        }
    }
}

pub struct VirtualMicMixer {
    pub device_name: String,
    pub sample_rate: u32,
    tts_producer: Mutex<Producer<f32>>,
    shared: Arc<MixShared>,
    stop_tx: Option<std::sync::mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl VirtualMicMixer {
    pub fn start(
        preferred_device: Option<String>,
        passthrough_consumer: Consumer<f32>,
    ) -> Result<Self> {
        let (tts_producer, tts_consumer) = RingBuffer::<f32>::new(48_000 * 30);
        let shared = Arc::new(MixShared {
            dubbing_active: AtomicBool::new(false),
            mode: AtomicU8::new(OriginalMode::Replace.to_u8()),
            fallback_until_ms: AtomicU64::new(0),
            hold_until_ms: AtomicU64::new(0),
            clear: AtomicBool::new(false),
            produced: AtomicU64::new(0),
            consumed: AtomicU64::new(0),
        });
        let shared_cb = shared.clone();

        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<(u32, String)>>();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();

        let join = std::thread::Builder::new()
            .name("virtual-mic-mixer".into())
            .spawn(move || {
                let setup = (|| -> Result<(cpal::Stream, u32, String)> {
                    let device = find_virtual_mic_output(preferred_device.as_deref())
                        .ok_or_else(|| anyhow!("No virtual microphone device found (VB-CABLE, Voicemeeter or similar)"))?;
                    let device_name = device.name().unwrap_or_else(|_| "Virtual Mic".into());
                    let supported = device.default_output_config()?;
                    let sample_rate = supported.sample_rate().0;
                    let channels = supported.channels() as usize;
                    let sample_format = supported.sample_format();
                    let config: cpal::StreamConfig = supported.into();

                    let mut core = MixerCore {
                        passthrough: passthrough_consumer,
                        tts: tts_consumer,
                        shared: shared_cb,
                        mic_gain: 1.0,
                        dub: false,
                        mode: OriginalMode::Replace,
                        fallback: false,
                        popped: 0,
                    };
                    let stream = match sample_format {
                        cpal::SampleFormat::F32 => device.build_output_stream(
                            &config,
                            move |data: &mut [f32], _| {
                                core.begin();
                                for frame in data.chunks_exact_mut(channels) {
                                    let mixed = core.next();
                                    for ch in frame.iter_mut() {
                                        *ch = mixed;
                                    }
                                }
                                core.end();
                            },
                            |err| tracing::error!("VirtualMicMixer output error: {err}"),
                            None,
                        )?,
                        cpal::SampleFormat::I16 => device.build_output_stream(
                            &config,
                            move |data: &mut [i16], _| {
                                core.begin();
                                for frame in data.chunks_exact_mut(channels) {
                                    let sample_i16 = (core.next() * 32767.0) as i16;
                                    for ch in frame.iter_mut() {
                                        *ch = sample_i16;
                                    }
                                }
                                core.end();
                            },
                            |err| tracing::error!("VirtualMicMixer output error: {err}"),
                            None,
                        )?,
                        other => {
                            return Err(anyhow!("Unsupported virtual mic sample format: {other:?}"));
                        }
                    };
                    stream.play()?;
                    Ok((stream, sample_rate, device_name))
                })();

                match setup {
                    Ok((_stream, sample_rate, device_name)) => {
                        let _ = init_tx.send(Ok((sample_rate, device_name)));
                        let _ = stop_rx.recv();
                        drop(_stream);
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                    }
                }
            })?;

        let (sample_rate, device_name) = init_rx
            .recv()
            .map_err(|_| anyhow!("Virtual mic mixer thread terminated"))??;

        Ok(Self {
            device_name,
            sample_rate,
            tts_producer: Mutex::new(tts_producer),
            shared,
            stop_tx: Some(stop_tx),
            join: Some(join),
        })
    }

    pub fn set_dubbing_active(&self, active: bool) {
        self.shared.dubbing_active.store(active, Ordering::Relaxed);
    }

    pub fn set_original_mode(&self, mode: OriginalMode) {
        self.shared.mode.store(mode.to_u8(), Ordering::Relaxed);
    }

    /// Let the real microphone through for `ms` milliseconds regardless of mode (TTS failed).
    pub fn engage_fallback(&self, ms: u64) {
        self.shared
            .fallback_until_ms
            .store(now_ms() + ms, Ordering::Relaxed);
    }

    /// Keep treating dubbing as active for `ms` after it was switched off (push-to-talk release),
    /// so the tail of what was just said is not leaked in the original voice.
    pub fn hold_dubbing(&self, ms: u64) {
        self.shared
            .hold_until_ms
            .store(now_ms() + ms, Ordering::Relaxed);
    }

    /// Drop every queued translated sample (interrupt).
    pub fn clear(&self) {
        self.shared.clear.store(true, Ordering::Relaxed);
    }

    /// How much translated audio is still waiting to be played, in milliseconds.
    pub fn backlog_ms(&self) -> u64 {
        let p = self.shared.produced.load(Ordering::Relaxed);
        let c = self.shared.consumed.load(Ordering::Relaxed);
        p.saturating_sub(c) * 1000 / self.sample_rate.max(1) as u64
    }

    pub fn enqueue_f32(&self, samples: &[f32]) {
        if let Ok(mut prod) = self.tts_producer.lock() {
            let mut n = 0u64;
            for &s in samples {
                if prod.push(s).is_ok() {
                    n += 1;
                }
            }
            self.shared.produced.fetch_add(n, Ordering::Relaxed);
        }
    }

}

impl Drop for VirtualMicMixer {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

pub struct HeadphonePlayer {
    pub device_name: String,
    pub sample_rate: u32,
    tts_producer: Mutex<Producer<f32>>,
    clear_flag: Arc<AtomicBool>,
    produced: Arc<AtomicU64>,
    consumed: Arc<AtomicU64>,
    stop_tx: Option<std::sync::mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl HeadphonePlayer {
    pub fn start(preferred_device: Option<String>) -> Result<Self> {
        let (tts_producer, mut tts_consumer) = RingBuffer::<f32>::new(48_000 * 30);
        let clear_flag = Arc::new(AtomicBool::new(false));
        let clear_flag_cb = clear_flag.clone();
        let produced = Arc::new(AtomicU64::new(0));
        let consumed = Arc::new(AtomicU64::new(0));
        let consumed_cb = consumed.clone();

        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<(u32, String)>>();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();

        let join = std::thread::Builder::new()
            .name("headphone-player".into())
            .spawn(move || {
                let setup = (|| -> Result<(cpal::Stream, u32, String)> {
                    let device = find_output_device(preferred_device.as_deref())
                        .ok_or_else(|| anyhow!("No headphone/speaker output device found"))?;
                    let device_name = device.name().unwrap_or_else(|_| "Default Output".into());
                    let supported = device.default_output_config()?;
                    let sample_rate = supported.sample_rate().0;
                    let channels = supported.channels() as usize;
                    let sample_format = supported.sample_format();
                    let config: cpal::StreamConfig = supported.into();

                    let stream = match sample_format {
                        cpal::SampleFormat::F32 => device.build_output_stream(
                            &config,
                            move |data: &mut [f32], _| {
                                let mut popped = 0u64;
                                if clear_flag_cb.swap(false, Ordering::Relaxed) {
                                    while tts_consumer.pop().is_ok() {
                                        popped += 1;
                                    }
                                }
                                for frame in data.chunks_exact_mut(channels) {
                                    let s = match tts_consumer.pop() {
                                        Ok(v) => {
                                            popped += 1;
                                            v
                                        }
                                        Err(_) => 0.0,
                                    };
                                    for ch in frame.iter_mut() {
                                        *ch = s;
                                    }
                                }
                                consumed_cb.fetch_add(popped, Ordering::Relaxed);
                            },
                            |err| tracing::error!("Headphone output error: {err}"),
                            None,
                        )?,
                        cpal::SampleFormat::I16 => device.build_output_stream(
                            &config,
                            move |data: &mut [i16], _| {
                                let mut popped = 0u64;
                                if clear_flag_cb.swap(false, Ordering::Relaxed) {
                                    while tts_consumer.pop().is_ok() {
                                        popped += 1;
                                    }
                                }
                                for frame in data.chunks_exact_mut(channels) {
                                    let v = match tts_consumer.pop() {
                                        Ok(v) => {
                                            popped += 1;
                                            v
                                        }
                                        Err(_) => 0.0,
                                    };
                                    let s = (v * 32767.0) as i16;
                                    for ch in frame.iter_mut() {
                                        *ch = s;
                                    }
                                }
                                consumed_cb.fetch_add(popped, Ordering::Relaxed);
                            },
                            |err| tracing::error!("Headphone output error: {err}"),
                            None,
                        )?,
                        other => {
                            return Err(anyhow!("Unsupported headphone sample format: {other:?}"));
                        }
                    };
                    stream.play()?;
                    Ok((stream, sample_rate, device_name))
                })();

                match setup {
                    Ok((_stream, sample_rate, device_name)) => {
                        let _ = init_tx.send(Ok((sample_rate, device_name)));
                        let _ = stop_rx.recv();
                        drop(_stream);
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                    }
                }
            })?;

        let (sample_rate, device_name) = init_rx
            .recv()
            .map_err(|_| anyhow!("Headphone player thread terminated"))??;

        Ok(Self {
            device_name,
            sample_rate,
            tts_producer: Mutex::new(tts_producer),
            clear_flag,
            produced,
            consumed,
            stop_tx: Some(stop_tx),
            join: Some(join),
        })
    }

    pub fn backlog_ms(&self) -> u64 {
        let p = self.produced.load(Ordering::Relaxed);
        let c = self.consumed.load(Ordering::Relaxed);
        p.saturating_sub(c) * 1000 / self.sample_rate.max(1) as u64
    }

    pub fn enqueue_f32(&self, samples: &[f32], gain: f32) {
        if let Ok(mut prod) = self.tts_producer.lock() {
            let mut n = 0u64;
            for &s in samples {
                if prod.push((s * gain).clamp(-1.0, 1.0)).is_ok() {
                    n += 1;
                }
            }
            self.produced.fetch_add(n, Ordering::Relaxed);
        }
    }


    pub fn clear(&self) {
        self.clear_flag.store(true, Ordering::Relaxed);
    }
}

impl Drop for HeadphonePlayer {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_virtual_mic_bypass_vs_dubbing_muting() {
        let mut gain = 1.0f32;
        // Bypass mode: mic passes through cleanly
        let t = target_mic_gain(OriginalMode::Replace, false, false, false);
        let out_bypass = mix_virtual_mic_sample(Some(0.42), None, t, &mut gain);
        assert!((out_bypass - 0.42).abs() < 1e-4);

        // Dubbing mode: ramps mic gain down to 0 and outputs TTS cleanly
        let t = target_mic_gain(OriginalMode::Replace, true, true, false);
        for _ in 0..250 {
            let _ = mix_virtual_mic_sample(Some(0.8), Some(-0.35), t, &mut gain);
        }
        assert!(gain < 0.01);
        let out_dub = mix_virtual_mic_sample(Some(0.8), Some(-0.35), t, &mut gain);
        assert!((out_dub - (-0.35)).abs() < 0.01);
    }

    #[test]
    fn test_original_modes_and_fallback() {
        assert_eq!(target_mic_gain(OriginalMode::Replace, true, true, false), 0.0);
        assert_eq!(target_mic_gain(OriginalMode::Duck, true, true, false), DUCK_GAIN);
        assert_eq!(target_mic_gain(OriginalMode::Mix, true, true, false), 1.0);
        // Fallback to the original voice beats every mode
        assert_eq!(target_mic_gain(OriginalMode::Replace, true, false, true), 1.0);
        // Dubbing on but nothing synthesized and not in fallback: replace stays muted
        assert_eq!(target_mic_gain(OriginalMode::Replace, true, false, false), 0.0);
        // Dubbing fully off: always bypass
        assert_eq!(target_mic_gain(OriginalMode::Replace, false, false, false), 1.0);

        // Ducking settles at the duck level, not zero
        let mut gain = 1.0f32;
        for _ in 0..400 {
            mix_virtual_mic_sample(Some(0.5), None, DUCK_GAIN, &mut gain);
        }
        assert!((gain - DUCK_GAIN).abs() < 1e-4);
    }

    #[test]
    fn test_stream_resampler_is_continuous_across_chunks() {
        // A 24k -> 48k ramp split into uneven chunks must equal the unsplit result.
        let src: Vec<i16> = (0..1000).map(|i| (i * 20) as i16).collect();
        let mut whole = StreamResampler::new(24_000, 48_000);
        let mut a = Vec::new();
        whole.process(&src, 1.0, &mut a);

        let mut parts = StreamResampler::new(24_000, 48_000);
        let mut b = Vec::new();
        for chunk in [&src[..137], &src[137..600], &src[600..601], &src[601..]] {
            parts.process(chunk, 1.0, &mut b);
        }
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b.iter()) {
            assert!((x - y).abs() < 1e-5);
        }
        // roughly 2x samples
        assert!((a.len() as i64 - 1998).abs() <= 2);
    }

    #[test]
    fn test_stream_resampler_speedup_shortens_audio() {
        let src = vec![1000i16; 4800];
        let mut rs = StreamResampler::new(24_000, 48_000);
        let mut normal = Vec::new();
        rs.process(&src, 1.0, &mut normal);
        let mut rs2 = StreamResampler::new(24_000, 48_000);
        let mut fast = Vec::new();
        rs2.process(&src, 1.25, &mut fast);
        assert!(fast.len() < normal.len() * 85 / 100);
    }
}
