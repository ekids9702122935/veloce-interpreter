//! Setup check for the virtual microphone: play a tone into it and listen on its capture side.

use cpal::traits::{DeviceTrait, StreamTrait};
use rtrb::RingBuffer;
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};
use std::time::Duration;

use crate::audio::devices::find_paired_capture_device;
use crate::audio::output_mixer::VirtualMicMixer;
use crate::protocol::EngineEvent;

const AUDIBLE_PEAK: f32 = 0.02;

fn tone(rate: u32, seconds: f32) -> Vec<f32> {
    let n = (rate as f32 * seconds) as usize;
    let fade = (rate as f32 * 0.03) as usize;
    (0..n)
        .map(|i| {
            let env = (i.min(n - 1 - i) as f32 / fade.max(1) as f32).min(1.0);
            0.25 * env * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin()
        })
        .collect()
}

fn store_peak(peak: &AtomicU32, v: f32) {
    let mut cur = f32::from_bits(peak.load(Ordering::Relaxed));
    while v > cur {
        match peak.compare_exchange(cur.to_bits(), v.to_bits(), Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(actual) => cur = f32::from_bits(actual),
        }
    }
}

/// Blocking; run it from `spawn_blocking`.
pub fn run(preferred_device: Option<String>) -> EngineEvent {
    let fail = |code: &str, detail: String, device: Option<String>| EngineEvent::VirtualMicTestResult {
        ok: false,
        device,
        paired_input: None,
        peak: 0.0,
        code: code.into(),
        detail: Some(detail),
    };

    let (_pt_prod, pt_cons) = RingBuffer::<f32>::new(1024);
    let mixer = match VirtualMicMixer::start(preferred_device, pt_cons) {
        Ok(m) => m,
        Err(e) => return fail("no_device", e.to_string(), None),
    };
    mixer.set_dubbing_active(true);
    let device_name = mixer.device_name.clone();

    let Some(capture) = find_paired_capture_device(&device_name) else {
        mixer.enqueue_f32(&tone(mixer.sample_rate, 1.2));
        std::thread::sleep(Duration::from_millis(1500));
        return EngineEvent::VirtualMicTestResult {
            ok: false,
            device: Some(device_name),
            paired_input: None,
            peak: 0.0,
            code: "no_pair".into(),
            detail: None,
        };
    };
    let paired_name = capture.name().ok();

    let peak = Arc::new(AtomicU32::new(0f32.to_bits()));
    let stream = (|| -> anyhow::Result<cpal::Stream> {
        let supported = capture.default_input_config()?;
        let channels = supported.channels() as usize;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let p = peak.clone();
        let stream = match format {
            cpal::SampleFormat::F32 => capture.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    for frame in data.chunks_exact(channels) {
                        let m = frame.iter().fold(0f32, |a, &s| a.max(s.abs()));
                        store_peak(&p, m);
                    }
                },
                |e| tracing::warn!("vmic test capture error: {e}"),
                None,
            )?,
            cpal::SampleFormat::I16 => capture.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    for frame in data.chunks_exact(channels) {
                        let m = frame.iter().fold(0f32, |a, &s| a.max((s as f32 / 32768.0).abs()));
                        store_peak(&p, m);
                    }
                },
                |e| tracing::warn!("vmic test capture error: {e}"),
                None,
            )?,
            other => anyhow::bail!("Unsupported capture sample format: {other:?}"),
        };
        stream.play()?;
        Ok(stream)
    })();
    let stream = match stream {
        Ok(s) => s,
        Err(e) => return fail("error", e.to_string(), Some(device_name)),
    };

    std::thread::sleep(Duration::from_millis(200));
    mixer.enqueue_f32(&tone(mixer.sample_rate, 1.2));
    std::thread::sleep(Duration::from_millis(1700));
    drop(stream);

    let peak = f32::from_bits(peak.load(Ordering::Relaxed));
    let ok = peak >= AUDIBLE_PEAK;
    EngineEvent::VirtualMicTestResult {
        ok,
        device: Some(device_name),
        paired_input: paired_name,
        peak,
        code: if ok { "ok" } else { "silent" }.into(),
        detail: None,
    }
}
