use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, StreamTrait};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use crate::audio::devices::{find_output_device, find_virtual_mic_output};
use crate::audio::dsp::resample_pcm16_to_f32;

/// Pure sample mixing step extracted for deterministic unit testing.
pub fn mix_virtual_mic_sample(
    mic_sample: Option<f32>,
    tts_sample: Option<f32>,
    dubbing_active: bool,
    mic_gain: &mut f32,
) -> f32 {
    let target_mic_gain = if dubbing_active || tts_sample.is_some() {
        0.0
    } else {
        1.0
    };
    // Smooth 5ms ramp (@48kHz ~ 240 samples -> 0.005 step) to avoid pops/clicks
    let step = 0.005;
    if *mic_gain < target_mic_gain {
        *mic_gain = (*mic_gain + step).min(1.0);
    } else if *mic_gain > target_mic_gain {
        *mic_gain = (*mic_gain - step).max(0.0);
    }

    let mic_part = mic_sample.unwrap_or(0.0) * (*mic_gain);
    let tts_part = tts_sample.unwrap_or(0.0);
    (mic_part + tts_part).clamp(-1.0, 1.0)
}

pub struct VirtualMicMixer {
    pub device_name: String,
    pub sample_rate: u32,
    tts_producer: Mutex<Producer<f32>>,
    dubbing_active: Arc<AtomicBool>,
    stop_tx: Option<std::sync::mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl VirtualMicMixer {
    pub fn start(
        preferred_device: Option<String>,
        mut passthrough_consumer: Consumer<f32>,
    ) -> Result<Self> {
        let (tts_producer, mut tts_consumer) = RingBuffer::<f32>::new(48_000 * 30);
        let dubbing_active = Arc::new(AtomicBool::new(false));
        let dubbing_flag = dubbing_active.clone();

        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<(u32, String)>>();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();

        let join = std::thread::Builder::new()
            .name("virtual-mic-mixer".into())
            .spawn(move || {
                let setup = (|| -> Result<(cpal::Stream, u32, String)> {
                    let device = find_virtual_mic_output(preferred_device.as_deref())
                        .ok_or_else(|| anyhow!("No VB-CABLE / Virtual Mic device found"))?;
                    let device_name = device.name().unwrap_or_else(|_| "Virtual Mic".into());
                    let supported = device.default_output_config()?;
                    let sample_rate = supported.sample_rate().0;
                    let channels = supported.channels() as usize;
                    let sample_format = supported.sample_format();
                    let config: cpal::StreamConfig = supported.into();

                    let mut mic_gain = 1.0f32;
                    let stream = match sample_format {
                        cpal::SampleFormat::F32 => device.build_output_stream(
                            &config,
                            move |data: &mut [f32], _| {
                                let dub = dubbing_flag.load(Ordering::Relaxed);
                                for frame in data.chunks_exact_mut(channels) {
                                    let mic_s = passthrough_consumer.pop().ok();
                                    let tts_s = tts_consumer.pop().ok();
                                    let mixed = mix_virtual_mic_sample(
                                        mic_s,
                                        tts_s,
                                        dub,
                                        &mut mic_gain,
                                    );
                                    for ch in frame.iter_mut() {
                                        *ch = mixed;
                                    }
                                }
                            },
                            |err| tracing::error!("VirtualMicMixer output error: {err}"),
                            None,
                        )?,
                        cpal::SampleFormat::I16 => device.build_output_stream(
                            &config,
                            move |data: &mut [i16], _| {
                                let dub = dubbing_flag.load(Ordering::Relaxed);
                                for frame in data.chunks_exact_mut(channels) {
                                    let mic_s = passthrough_consumer.pop().ok();
                                    let tts_s = tts_consumer.pop().ok();
                                    let mixed = mix_virtual_mic_sample(
                                        mic_s,
                                        tts_s,
                                        dub,
                                        &mut mic_gain,
                                    );
                                    let sample_i16 = (mixed * 32767.0) as i16;
                                    for ch in frame.iter_mut() {
                                        *ch = sample_i16;
                                    }
                                }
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
            dubbing_active,
            stop_tx: Some(stop_tx),
            join: Some(join),
        })
    }

    pub fn set_dubbing_active(&self, active: bool) {
        self.dubbing_active.store(active, Ordering::Relaxed);
    }

    pub fn enqueue_pcm16(&self, pcm: &[i16], src_rate: u32) {
        let samples = resample_pcm16_to_f32(pcm, src_rate, self.sample_rate);
        if let Ok(mut prod) = self.tts_producer.lock() {
            for s in samples {
                let _ = prod.push(s);
            }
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
    stop_tx: Option<std::sync::mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl HeadphonePlayer {
    pub fn start(preferred_device: Option<String>) -> Result<Self> {
        let (tts_producer, mut tts_consumer) = RingBuffer::<f32>::new(48_000 * 30);
        let clear_flag = Arc::new(AtomicBool::new(false));
        let clear_flag_cb = clear_flag.clone();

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
                                if clear_flag_cb.swap(false, Ordering::Relaxed) {
                                    while tts_consumer.pop().is_ok() {}
                                }
                                for frame in data.chunks_exact_mut(channels) {
                                    let s = tts_consumer.pop().unwrap_or(0.0);
                                    for ch in frame.iter_mut() {
                                        *ch = s;
                                    }
                                }
                            },
                            |err| tracing::error!("Headphone output error: {err}"),
                            None,
                        )?,
                        cpal::SampleFormat::I16 => device.build_output_stream(
                            &config,
                            move |data: &mut [i16], _| {
                                if clear_flag_cb.swap(false, Ordering::Relaxed) {
                                    while tts_consumer.pop().is_ok() {}
                                }
                                for frame in data.chunks_exact_mut(channels) {
                                    let s = (tts_consumer.pop().unwrap_or(0.0) * 32767.0) as i16;
                                    for ch in frame.iter_mut() {
                                        *ch = s;
                                    }
                                }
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
            stop_tx: Some(stop_tx),
            join: Some(join),
        })
    }

    pub fn enqueue_pcm16(&self, pcm: &[i16], src_rate: u32) {
        let samples = resample_pcm16_to_f32(pcm, src_rate, self.sample_rate);
        if let Ok(mut prod) = self.tts_producer.lock() {
            for s in samples {
                let _ = prod.push(s);
            }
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
        let out_bypass = mix_virtual_mic_sample(Some(0.42), None, false, &mut gain);
        assert!((out_bypass - 0.42).abs() < 1e-4);

        // Dubbing mode: ramps mic gain down to 0 and outputs TTS cleanly
        for _ in 0..250 {
            let _ = mix_virtual_mic_sample(Some(0.8), Some(-0.35), true, &mut gain);
        }
        assert!(gain < 0.01);
        let out_dub = mix_virtual_mic_sample(Some(0.8), Some(-0.35), true, &mut gain);
        assert!((out_dub - (-0.35)).abs() < 0.01);
    }
}
