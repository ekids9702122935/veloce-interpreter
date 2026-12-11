//! Records the user's microphone for voice cloning. The audio only lives in memory: it is encoded,
//! uploaded straight to the voice provider and dropped. Nothing is written to disk.

use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, StreamTrait};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::audio::devices::find_input_device;

pub const MAX_SECONDS: usize = 150;
/// Clips are uploaded at this rate (mono, 16-bit) to keep them small.
const UPLOAD_RATE: u32 = 24_000;

pub struct VoiceRecorder {
    pub sample_rate: u32,
    samples: Arc<Mutex<Vec<f32>>>,
    started: Instant,
    stop_tx: Option<std::sync::mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl VoiceRecorder {
    pub fn start(preferred_device: Option<String>) -> Result<Self> {
        let samples: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
        let samples_cb = samples.clone();
        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<u32>>();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();

        let join = std::thread::Builder::new()
            .name("voice-recorder".into())
            .spawn(move || {
                let setup = (|| -> Result<(cpal::Stream, u32)> {
                    let device = find_input_device(preferred_device.as_deref())
                        .ok_or_else(|| anyhow!("No microphone input device found"))?;
                    let supported = device.default_input_config()?;
                    let rate = supported.sample_rate().0;
                    let channels = supported.channels() as usize;
                    let format = supported.sample_format();
                    let config: cpal::StreamConfig = supported.into();
                    let cap = rate as usize * MAX_SECONDS;
                    let push = move |mono: f32| {
                        if let Ok(mut v) = samples_cb.lock() {
                            if v.len() < cap {
                                v.push(mono);
                            }
                        }
                    };
                    let stream = match format {
                        cpal::SampleFormat::F32 => device.build_input_stream(
                            &config,
                            move |data: &[f32], _| {
                                for f in data.chunks_exact(channels) {
                                    push(f.iter().sum::<f32>() / channels as f32);
                                }
                            },
                            |e| tracing::warn!("voice recorder error: {e}"),
                            None,
                        )?,
                        cpal::SampleFormat::I16 => device.build_input_stream(
                            &config,
                            move |data: &[i16], _| {
                                for f in data.chunks_exact(channels) {
                                    push(
                                        f.iter().map(|&s| s as f32 / 32768.0).sum::<f32>()
                                            / channels as f32,
                                    );
                                }
                            },
                            |e| tracing::warn!("voice recorder error: {e}"),
                            None,
                        )?,
                        other => return Err(anyhow!("Unsupported mic sample format: {other:?}")),
                    };
                    stream.play()?;
                    Ok((stream, rate))
                })();
                match setup {
                    Ok((_stream, rate)) => {
                        let _ = init_tx.send(Ok(rate));
                        let _ = stop_rx.recv();
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                    }
                }
            })?;

        let sample_rate = init_rx
            .recv()
            .map_err(|_| anyhow!("Voice recorder thread terminated"))??;
        Ok(Self {
            sample_rate,
            samples,
            started: Instant::now(),
            stop_tx: Some(stop_tx),
            join: Some(join),
        })
    }

    /// (recent level 0..1, seconds recorded so far)
    pub fn meter(&self) -> (f32, f32) {
        let Ok(v) = self.samples.lock() else { return (0.0, 0.0) };
        let secs = v.len() as f32 / self.sample_rate.max(1) as f32;
        let tail = &v[v.len().saturating_sub(self.sample_rate as usize / 8)..];
        let rms = if tail.is_empty() {
            0.0
        } else {
            (tail.iter().map(|s| s * s).sum::<f32>() / tail.len() as f32).sqrt()
        };
        (rms, secs)
    }

    pub fn elapsed_secs(&self) -> f32 {
        self.started.elapsed().as_secs_f32()
    }

    /// Stops recording and returns the audio as a 16-bit mono WAV file in memory.
    pub fn finish_wav(mut self) -> (Vec<u8>, f32) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        let v = self.samples.lock().map(|g| g.clone()).unwrap_or_default();
        let secs = v.len() as f32 / self.sample_rate.max(1) as f32;
        // Downsample to the upload rate (linear, stateful) so a long clip stays well under size limits.
        let pcm: Vec<i16> = v.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect();
        let mut rs = crate::audio::output_mixer::StreamResampler::new(self.sample_rate, UPLOAD_RATE);
        let mut out = Vec::with_capacity(pcm.len() * UPLOAD_RATE as usize / self.sample_rate.max(1) as usize + 8);
        rs.process(&pcm, 1.0, &mut out);
        (encode_wav(&out, UPLOAD_RATE), secs)
    }
}

impl Drop for VoiceRecorder {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        if let Ok(mut v) = self.samples.lock() {
            v.clear();
        }
    }
}

pub fn encode_wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_is_well_formed() {
        let w = encode_wav(&[0.0, 0.5, -0.5, 1.0], 16_000);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()), 8);
        assert_eq!(w.len(), 44 + 8);
        assert_eq!(i16::from_le_bytes([w[48], w[49]]), -16383);
    }
}
