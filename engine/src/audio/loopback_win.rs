use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, StreamTrait};
use rtrb::Producer;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub struct LoopbackCapture {
    pub sample_rate: u32,
    pub mode: String, // "process_loopback" | "device_fallback"
    stop_flag: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl LoopbackCapture {
    pub fn start(producer: Producer<f32>, preferred_source: Option<String>) -> Result<Self> {
        if let Some(src) = preferred_source.as_deref() {
            if let Some(dev_name) = src.strip_prefix("device:") {
                return start_cpal_device_loopback(producer, Some(dev_name.to_string()));
            }
        }
        #[cfg(target_os = "windows")]
        {
            match start_wasapi_process_loopback(producer) {
                Ok(cap) => return Ok(cap),
                Err((err, recovered_producer)) => {
                    tracing::warn!(
                        "WASAPI Process Loopback unavailable ({err}); falling back to default device loopback"
                    );
                    if let Some(prod) = recovered_producer {
                        return start_cpal_device_loopback(prod, None);
                    }
                    return Err(err);
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            start_cpal_device_loopback(producer, None)
        }
    }
}

impl Drop for LoopbackCapture {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(target_os = "windows")]
fn start_wasapi_process_loopback(
    mut producer: Producer<f32>,
) -> std::result::Result<LoopbackCapture, (anyhow::Error, Option<Producer<f32>>)> {
    use std::collections::VecDeque;
    use wasapi::{initialize_mta, AudioClient, Direction, SampleType, ShareMode, WaveFormat};

    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_thread = stop_flag.clone();

    let (init_tx, init_rx) = std::sync::mpsc::channel::<
        std::result::Result<u32, (anyhow::Error, Producer<f32>)>,
    >();

    let join = match std::thread::Builder::new()
        .name("wasapi-process-loopback".into())
        .spawn(move || {
            let setup = (|| -> Result<(AudioClient, wasapi::AudioCaptureClient, wasapi::Handle, u32)> {
                let _ = initialize_mta();
                let pid = std::process::id();
                let desired_rate = 48_000u32;
                let channels = 2usize;
                let desired_format = WaveFormat::new(
                    32,
                    32,
                    &SampleType::Float,
                    desired_rate as usize,
                    channels,
                    None,
                );
                // include_tree = false => PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
                // Excludes engine.exe (and any TTS we play to headphones) from system capture!
                let mut audio_client = AudioClient::new_application_loopback_client(pid, false)
                    .map_err(|e| anyhow!("new_application_loopback_client failed: {e:?}"))?;

                audio_client
                    .initialize_client(
                        &desired_format,
                        200_000, // 20ms
                        &Direction::Capture,
                        &ShareMode::Shared,
                        true,
                    )
                    .map_err(|e| anyhow!("initialize_client failed: {e:?}"))?;

                let h_event = audio_client
                    .set_get_eventhandle()
                    .map_err(|e| anyhow!("set_get_eventhandle failed: {e:?}"))?;
                let capture_client = audio_client
                    .get_audiocaptureclient()
                    .map_err(|e| anyhow!("get_audiocaptureclient failed: {e:?}"))?;
                audio_client
                    .start_stream()
                    .map_err(|e| anyhow!("start_stream failed: {e:?}"))?;

                Ok((audio_client, capture_client, h_event, desired_rate))
            })();

            match setup {
                Ok((audio_client, capture_client, h_event, rate)) => {
                    let _ = init_tx.send(Ok(rate));
                    let mut byte_queue: VecDeque<u8> = VecDeque::with_capacity(16384);
                    let bytes_per_stereo_frame = 8; // 2 channels * 4-byte f32

                    while !stop_thread.load(Ordering::Relaxed) {
                        // Wait briefly for WASAPI audio packet event; timeout lets us check stop_flag
                        let _ = h_event.wait_for_event(100);
                        if stop_thread.load(Ordering::Relaxed) {
                            break;
                        }
                        while let Ok(Some(frames)) = capture_client.get_next_nbr_frames() {
                            if frames == 0 {
                                break;
                            }
                            if capture_client
                                .read_from_device_to_deque(&mut byte_queue)
                                .is_err()
                            {
                                break;
                            }
                            while byte_queue.len() >= bytes_per_stereo_frame {
                                let mut l_bytes = [0u8; 4];
                                let mut r_bytes = [0u8; 4];
                                for b in &mut l_bytes {
                                    *b = byte_queue.pop_front().unwrap_or(0);
                                }
                                for b in &mut r_bytes {
                                    *b = byte_queue.pop_front().unwrap_or(0);
                                }
                                let l = f32::from_le_bytes(l_bytes);
                                let r = f32::from_le_bytes(r_bytes);
                                let mono = (l + r) * 0.5;
                                let _ = producer.push(mono);
                            }
                        }
                    }

                    let _ = audio_client.stop_stream();
                }
                Err(e) => {
                    let _ = init_tx.send(Err((e, producer)));
                }
            }
        }) {
        Ok(j) => j,
        Err(e) => return Err((anyhow!("Failed to spawn loopback thread: {e}"), None)),
    };

    match init_rx.recv() {
        Ok(Ok(rate)) => Ok(LoopbackCapture {
            sample_rate: rate,
            mode: "process_loopback".into(),
            stop_flag,
            join: Some(join),
        }),
        Ok(Err((e, recovered_prod))) => {
            let _ = join.join();
            Err((e, Some(recovered_prod)))
        }
        Err(_) => {
            let _ = join.join();
            Err((anyhow!("Process loopback thread exited prematurely"), None))
        }
    }
}

fn start_cpal_device_loopback(
    mut producer: Producer<f32>,
    preferred_device: Option<String>,
) -> Result<LoopbackCapture> {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_thread = stop_flag.clone();
    let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<u32>>();

    let join = std::thread::Builder::new()
        .name("cpal-device-loopback".into())
        .spawn(move || {
            let setup = (|| -> Result<(cpal::Stream, u32)> {
                let device = crate::audio::devices::find_output_device(preferred_device.as_deref())
                    .ok_or_else(|| anyhow!("No output device found for loopback"))?;
                let supported = device.default_output_config()?;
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
                                let _ = producer.push(mono);
                            }
                        },
                        |err| tracing::error!("Device loopback error: {err}"),
                        None,
                    )?,
                    cpal::SampleFormat::I16 => device.build_input_stream(
                        &config,
                        move |data: &[i16], _| {
                            for frame in data.chunks_exact(channels) {
                                let mono = frame.iter().map(|&s| s as f32 / 32768.0).sum::<f32>()
                                    / channels as f32;
                                let _ = producer.push(mono);
                            }
                        },
                        |err| tracing::error!("Device loopback error: {err}"),
                        None,
                    )?,
                    other => return Err(anyhow!("Unsupported loopback format: {other:?}")),
                };
                stream.play()?;
                Ok((stream, sample_rate))
            })();

            match setup {
                Ok((_stream, rate)) => {
                    let _ = init_tx.send(Ok(rate));
                    while !stop_thread.load(Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(40));
                    }
                    drop(_stream);
                }
                Err(e) => {
                    let _ = init_tx.send(Err(e));
                }
            }
        })?;

    let sample_rate = init_rx
        .recv()
        .map_err(|_| anyhow!("Fallback loopback thread crashed"))??;

    Ok(LoopbackCapture {
        sample_rate,
        mode: "device_fallback".into(),
        stop_flag,
        join: Some(join),
    })
}
