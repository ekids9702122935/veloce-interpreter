use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, StreamTrait};
use rtrb::Producer;

use crate::audio::devices::find_input_device;

// Manage cpal::Stream inside a dedicated thread for 100% Send safety across Tokio tasks.
pub struct ThreadedMicCapture {
    pub sample_rate: u32,
    pub device_name: String,
    stop_tx: Option<std::sync::mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl ThreadedMicCapture {
    pub fn start(
        preferred_device: Option<String>,
        mut dsp_producer: Producer<f32>,
        mut passthrough_producer: Option<Producer<f32>>,
    ) -> Result<Self> {
        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<(u32, String)>>();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();

        let join = std::thread::Builder::new()
            .name("mic-capture".into())
            .spawn(move || {
                let setup = (|| -> Result<(cpal::Stream, u32, String)> {
                    let device = find_input_device(preferred_device.as_deref())
                        .ok_or_else(|| anyhow!("No physical microphone input device found"))?;
                    let device_name = device.name().unwrap_or_else(|_| "Default Mic".into());
                    let supported = device.default_input_config()?;
                    let sample_rate = supported.sample_rate().0;
                    let channels = supported.channels() as usize;
                    let sample_format = supported.sample_format();
                    let config: cpal::StreamConfig = supported.into();

                    let stream = match sample_format {
                        cpal::SampleFormat::F32 => device.build_input_stream(
                            &config,
                            move |data: &[f32], _| {
                                for frame in data.chunks_exact(channels) {
                                    let mono = frame.iter().sum::<f32>() / channels as f32;
                                    let _ = dsp_producer.push(mono);
                                    if let Some(pt) = passthrough_producer.as_mut() {
                                        let _ = pt.push(mono);
                                    }
                                }
                            },
                            |err| tracing::error!("Mic stream error: {err}"),
                            None,
                        )?,
                        cpal::SampleFormat::I16 => device.build_input_stream(
                            &config,
                            move |data: &[i16], _| {
                                for frame in data.chunks_exact(channels) {
                                    let mono = frame.iter().map(|&s| s as f32 / 32768.0).sum::<f32>()
                                        / channels as f32;
                                    let _ = dsp_producer.push(mono);
                                    if let Some(pt) = passthrough_producer.as_mut() {
                                        let _ = pt.push(mono);
                                    }
                                }
                            },
                            |err| tracing::error!("Mic stream error: {err}"),
                            None,
                        )?,
                        other => {
                            return Err(anyhow!("Unsupported mic sample format: {other:?}"));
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
            .map_err(|_| anyhow!("Mic capture thread terminated unexpectedly"))??;

        Ok(Self {
            sample_rate,
            device_name,
            stop_tx: Some(stop_tx),
            join: Some(join),
        })
    }
}

impl Drop for ThreadedMicCapture {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}
