use anyhow::Result;
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use std::collections::VecDeque;

pub const TARGET_SAMPLE_RATE: usize = 16_000;
const CHUNK_SIZE_IN: usize = 256;
const PRE_ROLL_SAMPLES: usize = 3_200; // 200ms @ 16kHz
const DEFAULT_HANGOVER_MS: u64 = 450;
const FIRST_INTERIM_SAMPLES: usize = 3_200; // 200ms into speech -> fire first preview immediately!
const INTERIM_INTERVAL_MS: u64 = 280;
const MAX_UTTERANCE_SAMPLES: usize = TARGET_SAMPLE_RATE * 7; // 7s rolling commit for continuous speech
const MAX_INTERIM_SAMPLES: usize = TARGET_SAMPLE_RATE * 4 + TARGET_SAMPLE_RATE / 2; // 4.5s max interim upload

pub struct Resampler16k {
    src_rate: u32,
    resampler: Option<SincFixedIn<f32>>,
    pending: Vec<f32>,
}

impl Resampler16k {
    pub fn new(src_rate: u32) -> Result<Self> {
        if src_rate as usize == TARGET_SAMPLE_RATE {
            return Ok(Self {
                src_rate,
                resampler: None,
                pending: Vec::new(),
            });
        }
        let ratio = TARGET_SAMPLE_RATE as f64 / src_rate as f64;
        let params = SincInterpolationParameters {
            sinc_len: 128,
            f_cutoff: 0.95,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let resampler = SincFixedIn::<f32>::new(ratio, 2.0, params, CHUNK_SIZE_IN, 1)?;
        Ok(Self {
            src_rate,
            resampler: Some(resampler),
            pending: Vec::with_capacity(CHUNK_SIZE_IN * 2),
        })
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if self.src_rate as usize == TARGET_SAMPLE_RATE {
            return input.to_vec();
        }
        self.pending.extend_from_slice(input);
        let mut out = Vec::new();
        if let Some(resampler) = &mut self.resampler {
            while self.pending.len() >= CHUNK_SIZE_IN {
                let block: Vec<f32> = self.pending.drain(..CHUNK_SIZE_IN).collect();
                if let Ok(mut resampled) = resampler.process(&[block], None) {
                    if let Some(ch0) = resampled.pop() {
                        out.extend(ch0);
                    }
                }
            }
        }
        out
    }
}

#[allow(dead_code)]
pub fn resample_pcm16_to_f32(pcm: &[i16], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if pcm.is_empty() {
        return Vec::new();
    }
    let floats: Vec<f32> = pcm.iter().map(|&s| s as f32 / 32768.0).collect();
    if src_rate == dst_rate {
        return floats;
    }
    let ratio = dst_rate as f64 / src_rate as f64;
    let params = SincInterpolationParameters {
        sinc_len: 96,
        f_cutoff: 0.95,
        interpolation: SincInterpolationType::Linear,
        oversampling_factor: 64,
        window: WindowFunction::BlackmanHarris2,
    };
    let chunk_size = 512usize;
    let Ok(mut resampler) = SincFixedIn::<f32>::new(ratio, 2.0, params, chunk_size, 1) else {
        return floats;
    };
    let mut padded = floats;
    let rem = padded.len() % chunk_size;
    if rem != 0 {
        padded.resize(padded.len() + (chunk_size - rem), 0.0);
    }
    let mut out = Vec::with_capacity((padded.len() as f64 * ratio) as usize + 64);
    for chunk in padded.chunks_exact(chunk_size) {
        if let Ok(mut res) = resampler.process(&[chunk.to_vec()], None) {
            if let Some(ch0) = res.pop() {
                out.extend(ch0);
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct AudioSegment {
    pub pcm_16k: Vec<i16>,
    pub is_interim: bool,
    pub is_rolling_cut: bool,
}

/// Pure-Rust adaptive voice-band energy + zero-crossing VAD segmenter with 85Hz rumble filter & 200ms pre-roll.
pub struct SpeechSegmenter {
    noise_floor: f32,
    hangover_ms: u64,
    pre_roll: VecDeque<i16>,
    active_buffer: Vec<i16>,
    in_speech: bool,
    emitted_first_interim: bool,
    silence_samples: usize,
    samples_since_interim: usize,
    onset_streak: u8,
    hp_prev_in: f32,
    hp_prev_out: f32,
}

impl SpeechSegmenter {
    pub fn new() -> Self {
        Self {
            noise_floor: 0.003,
            hangover_ms: DEFAULT_HANGOVER_MS,
            pre_roll: VecDeque::with_capacity(PRE_ROLL_SAMPLES + 512),
            active_buffer: Vec::with_capacity(TARGET_SAMPLE_RATE * 10),
            in_speech: false,
            emitted_first_interim: false,
            silence_samples: 0,
            samples_since_interim: 0,
            onset_streak: 0,
            hp_prev_in: 0.0,
            hp_prev_out: 0.0,
        }
    }

    pub fn set_hangover_ms(&mut self, ms: u64) {
        self.hangover_ms = ms.clamp(220, 2_500);
    }

    pub fn reset(&mut self) {
        self.pre_roll.clear();
        self.active_buffer.clear();
        self.in_speech = false;
        self.emitted_first_interim = false;
        self.silence_samples = 0;
        self.samples_since_interim = 0;
        self.onset_streak = 0;
        self.hp_prev_in = 0.0;
        self.hp_prev_out = 0.0;
    }

    pub fn is_in_speech(&self) -> bool {
        self.in_speech
    }

    pub fn push_16k(&mut self, samples: &[f32]) -> (f32, Vec<AudioSegment>) {
        let mut emitted = Vec::new();
        if samples.is_empty() {
            return (0.0, emitted);
        }

        // Process in 10ms (160 sample) frames with 85Hz high-pass filter so AC rumble/desk bumps don't stick VAD open
        let alpha_hp = 0.967f32;
        let mut filtered_frame = [0.0f32; 160];
        let mut latest_rms = 0.0f32;
        for frame in samples.chunks(160) {
            let flen = frame.len();
            for (idx, &x) in frame.iter().enumerate() {
                let y = alpha_hp * (self.hp_prev_out + x - self.hp_prev_in);
                self.hp_prev_in = x;
                self.hp_prev_out = y;
                filtered_frame[idx] = y;
            }
            let voice_slice = &filtered_frame[..flen];
            let rms = compute_rms(voice_slice);
            latest_rms = rms;
            let zcr = compute_zcr(voice_slice);

            // Adaptive threshold with hysteresis: softer threshold once inside speech so trailing syllables aren't clipped
            let entry_threshold = (self.noise_floor * 3.1).clamp(0.0075, 0.055);
            let active_threshold = if self.in_speech {
                entry_threshold * 0.62
            } else {
                entry_threshold
            };
            // Human voice ZCR sits well below 0.42 (filters out pure high-frequency hiss/clicks)
            let frame_has_speech = rms > active_threshold && zcr < 0.44;

            if !self.in_speech {
                if !frame_has_speech {
                    self.noise_floor = self.noise_floor * 0.985 + rms.min(0.02) * 0.015;
                    self.onset_streak = 0;
                } else {
                    self.onset_streak = self.onset_streak.saturating_add(1);
                }
                for &s in frame {
                    if self.pre_roll.len() >= PRE_ROLL_SAMPLES {
                        self.pre_roll.pop_front();
                    }
                    self.pre_roll.push_back(f32_to_i16(s));
                }

                // Require 2 consecutive 10ms speech frames (20ms) to reject isolated keyboard/mouse clicks
                if self.onset_streak >= 2 {
                    self.in_speech = true;
                    self.onset_streak = 0;
                    self.emitted_first_interim = false;
                    self.silence_samples = 0;
                    self.samples_since_interim = 0;
                    self.active_buffer.clear();
                    self.active_buffer.extend(self.pre_roll.iter().copied());
                    self.pre_roll.clear();
                }
            } else {
                for &s in frame {
                    self.active_buffer.push(f32_to_i16(s));
                }
                self.samples_since_interim += frame.len();

                if frame_has_speech {
                    self.silence_samples = 0;
                } else {
                    self.silence_samples += frame.len();
                }

                let hangover_samples =
                    (TARGET_SAMPLE_RATE as u64 * self.hangover_ms / 1000) as usize;
                let interim_samples =
                    (TARGET_SAMPLE_RATE as u64 * INTERIM_INTERVAL_MS / 1000) as usize;

                let max_hit = self.active_buffer.len() >= MAX_UTTERANCE_SAMPLES;
                if self.silence_samples >= hangover_samples || max_hit {
                    // Trim trailing silence down to ~120ms
                    let keep_tail = TARGET_SAMPLE_RATE / 8;
                    if self.silence_samples > keep_tail && self.active_buffer.len() > keep_tail {
                        let trim = (self.silence_samples - keep_tail)
                            .min(self.active_buffer.len().saturating_sub(TARGET_SAMPLE_RATE / 4));
                        self.active_buffer.truncate(self.active_buffer.len() - trim);
                    }
                    if max_hit && self.active_buffer.len() > PRE_ROLL_SAMPLES {
                        // Retain 200ms overlap in pre_roll so rolling commit doesn't clip continuous syllables
                        self.pre_roll.clear();
                        let tail_start = self.active_buffer.len() - PRE_ROLL_SAMPLES;
                        self.pre_roll
                            .extend(self.active_buffer[tail_start..].iter().copied());
                    }
                    if self.active_buffer.len() >= TARGET_SAMPLE_RATE / 3 {
                        emitted.push(AudioSegment {
                            pcm_16k: std::mem::take(&mut self.active_buffer),
                            is_interim: false,
                            is_rolling_cut: max_hit,
                        });
                    } else {
                        self.active_buffer.clear();
                    }
                    self.in_speech = false;
                    self.emitted_first_interim = false;
                    self.silence_samples = 0;
                    self.samples_since_interim = 0;
                } else if !self.emitted_first_interim
                    && self.samples_since_interim >= FIRST_INTERIM_SAMPLES
                {
                    self.emitted_first_interim = true;
                    self.samples_since_interim = 0;
                    let start = self.active_buffer.len().saturating_sub(MAX_INTERIM_SAMPLES);
                    emitted.push(AudioSegment {
                        pcm_16k: self.active_buffer[start..].to_vec(),
                        is_interim: true,
                        is_rolling_cut: false,
                    });
                } else if self.emitted_first_interim
                    && self.samples_since_interim >= interim_samples
                    && self.active_buffer.len() >= TARGET_SAMPLE_RATE / 2
                {
                    self.samples_since_interim = 0;
                    let start = self.active_buffer.len().saturating_sub(MAX_INTERIM_SAMPLES);
                    emitted.push(AudioSegment {
                        pcm_16k: self.active_buffer[start..].to_vec(),
                        is_interim: true,
                        is_rolling_cut: false,
                    });
                }
            }
        }

        (latest_rms, emitted)
    }

    pub fn flush(&mut self) -> Option<AudioSegment> {
        if self.in_speech && self.active_buffer.len() >= TARGET_SAMPLE_RATE / 3 {
            self.in_speech = false;
            self.emitted_first_interim = false;
            self.silence_samples = 0;
            return Some(AudioSegment {
                pcm_16k: std::mem::take(&mut self.active_buffer),
                is_interim: false,
                is_rolling_cut: false,
            });
        }
        self.active_buffer.clear();
        self.in_speech = false;
        self.emitted_first_interim = false;
        None
    }
}

#[inline]
pub fn f32_to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0) as i16
}

pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

fn compute_zcr(samples: &[f32]) -> f32 {
    if samples.len() < 2 {
        return 0.0;
    }
    let mut crossings = 0usize;
    for w in samples.windows(2) {
        if (w[0] >= 0.0 && w[1] < 0.0) || (w[0] < 0.0 && w[1] >= 0.0) {
            crossings += 1;
        }
    }
    crossings as f32 / (samples.len() - 1) as f32
}

pub fn encode_wav_16k_mono(samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&(TARGET_SAMPLE_RATE as u32).to_le_bytes());
    wav.extend_from_slice(&((TARGET_SAMPLE_RATE as u32) * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

/// Estimates fundamental vocal pitch (Hz) in 75Hz-360Hz range via normalized autocorrelation
/// with strict voiced-periodicity gating (>=0.62) and outlier trimming to prevent octave spikes on sibilants.
pub fn estimate_pitch_hz(pcm_16k: &[i16]) -> Option<f32> {
    const FRAME_LEN: usize = 480; // 30ms @ 16kHz
    const MIN_LAG: usize = 44; // ~363 Hz
    const MAX_LAG: usize = 213; // ~75 Hz

    if pcm_16k.len() < FRAME_LEN + MAX_LAG {
        return None;
    }

    let mut pitches = Vec::new();
    let step = FRAME_LEN;
    let mut idx = 0usize;
    while idx + FRAME_LEN + MAX_LAG <= pcm_16k.len() {
        let frame = &pcm_16k[idx..idx + FRAME_LEN];
        let mut energy = 0.0f64;
        let mut crossings = 0usize;
        for i in 0..FRAME_LEN {
            let v = frame[i] as f64;
            energy += v * v;
            if i > 0 && ((frame[i - 1] >= 0 && frame[i] < 0) || (frame[i - 1] < 0 && frame[i] >= 0))
            {
                crossings += 1;
            }
        }
        let zcr = crossings as f64 / FRAME_LEN as f64;
        // Skip silent frames and pure unvoiced high-frequency hiss ("s", "sh", ZCR >= 0.43)
        if energy > (FRAME_LEN as f64) * 260.0 * 260.0 && zcr < 0.43 {
            let mut corrs = [0.0f64; MAX_LAG + 1];
            let mut best_corr = 0.0f64;
            for lag in MIN_LAG..=MAX_LAG {
                let mut num = 0.0f64;
                let mut e1 = 0.0f64;
                let mut e2 = 0.0f64;
                for i in 0..FRAME_LEN {
                    let a = pcm_16k[idx + i] as f64;
                    let b = pcm_16k[idx + i + lag] as f64;
                    num += a * b;
                    e1 += a * a;
                    e2 += b * b;
                }
                let denom = (e1 * e2).sqrt();
                if denom > 1e-6 {
                    let corr = num / denom;
                    corrs[lag] = corr;
                    if corr > best_corr {
                        best_corr = corr;
                    }
                }
            }
            // Require strong periodic voicing (>= 0.62) so consonant transitions aren't misread as pitch shifts
            if best_corr >= 0.62 {
                // Pick the smallest-lag (fundamental period T0) local peak >= 90% of global max to prevent octave-halving (2*T0)
                let cutoff = best_corr * 0.90;
                let mut chosen_lag = 0usize;
                for lag in (MIN_LAG + 1)..MAX_LAG {
                    if corrs[lag] >= cutoff
                        && corrs[lag] >= corrs[lag - 1]
                        && corrs[lag] >= corrs[lag + 1]
                    {
                        chosen_lag = lag;
                        break;
                    }
                }
                if chosen_lag == 0 {
                    chosen_lag = (MIN_LAG..=MAX_LAG)
                        .max_by(|&a, &b| {
                            corrs[a]
                                .partial_cmp(&corrs[b])
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .unwrap_or(0);
                }
                if chosen_lag > 0 {
                    pitches.push(TARGET_SAMPLE_RATE as f32 / chosen_lag as f32);
                }
            }
        }
        idx += step;
    }

    if pitches.len() < 3 {
        return None;
    }
    pitches.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    // Interquartile trimmed mean/median rejects emphatic syllable spikes
    if pitches.len() >= 8 {
        let trim = pitches.len() / 4;
        let core = &pitches[trim..(pitches.len() - trim)];
        let sum: f32 = core.iter().sum();
        Some(sum / core.len() as f32)
    } else {
        Some(pitches[pitches.len() / 2])
    }
}

const TIMBRE_BANDS: usize = 12;

/// Multi-dimensional acoustic voiceprint combining fundamental pitch (F0),
/// 12-band Mel-spaced vocal tract formant timbre (gain-invariant L2 normalized),
/// spectral centroid, and harmonic richness.
#[derive(Debug, Clone, Copy)]
pub struct VoiceSignature {
    pub pitch_hz: f32,
    pub timbre: [f32; TIMBRE_BANDS],
    pub centroid_hz: f32,
    pub harmonic_richness: f32,
    pub voiced_frames: usize,
}

fn fft_512_power(real_in: &[f32; 512]) -> [f32; 257] {
    let mut re = *real_in;
    let mut im = [0.0f32; 512];

    // Bit-reversal permutation for N = 512 (9 bits)
    for i in 1..512usize {
        let j = i.reverse_bits() >> (usize::BITS - 9);
        if i < j {
            re.swap(i, j);
        }
    }

    let mut len = 2usize;
    while len <= 512 {
        let half = len / 2;
        let angle = -2.0 * std::f32::consts::PI / (len as f32);
        let w_len_re = angle.cos();
        let w_len_im = angle.sin();
        let mut start = 0usize;
        while start < 512 {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..half {
                let u_re = re[start + k];
                let u_im = im[start + k];
                let v_re = re[start + k + half] * w_re - im[start + k + half] * w_im;
                let v_im = re[start + k + half] * w_im + im[start + k + half] * w_re;
                re[start + k] = u_re + v_re;
                im[start + k] = u_im + v_im;
                re[start + k + half] = u_re - v_re;
                im[start + k + half] = u_im - v_im;
                let next_w_re = w_re * w_len_re - w_im * w_len_im;
                w_im = w_re * w_len_im + w_im * w_len_re;
                w_re = next_w_re;
            }
            start += len;
        }
        len <<= 1;
    }

    let mut power = [0.0f32; 257];
    for k in 0..=256 {
        power[k] = re[k] * re[k] + im[k] * im[k];
    }
    power
}

/// Extracts a 12-band formant/timbre + pitch voiceprint from 16kHz mono PCM.
/// Distinguishes same-gender speakers with similar F0 by vocal tract resonance (F1-F4).
pub fn extract_voice_signature(pcm_16k: &[i16]) -> Option<VoiceSignature> {
    let pitch_hz = estimate_pitch_hz(pcm_16k)?;
    if pcm_16k.len() < 512 {
        return Some(VoiceSignature {
            pitch_hz,
            timbre: [0.0; TIMBRE_BANDS],
            centroid_hz: pitch_hz,
            harmonic_richness: 0.0,
            voiced_frames: 0,
        });
    }

    // 12 Mel-like frequency band bin edges for 512-pt FFT @ 16kHz (31.25 Hz/bin, covering ~125Hz..6500Hz)
    const BAND_BINS: [(usize, usize); TIMBRE_BANDS] = [
        (4, 7),     // 125 - 219 Hz (fundamental / low chest)
        (7, 11),    // 219 - 344 Hz (low F1)
        (11, 16),   // 344 - 500 Hz (mid F1)
        (16, 23),   // 500 - 719 Hz (high F1)
        (23, 32),   // 719 - 1000 Hz (low F2)
        (32, 44),   // 1000 - 1375 Hz (mid F2)
        (44, 60),   // 1375 - 1875 Hz (upper F2)
        (60, 80),   // 1875 - 2500 Hz (F2/F3 transition)
        (80, 106),  // 2500 - 3312 Hz (F3 speaker identity resonance!)
        (106, 138), // 3312 - 4312 Hz (F4 vocal tract length / brightness)
        (138, 176), // 4312 - 5500 Hz (upper presence)
        (176, 216), // 5500 - 6750 Hz (air / sibilant tilt)
    ];

    let mut accum_bands = [0.0f64; TIMBRE_BANDS];
    let mut centroid_acc = 0.0f64;
    let mut richness_acc = 0.0f64;
    let mut frame_count = 0usize;
    let harmonic_cutoff_bin = (((pitch_hz * 1.65) / 31.25).round() as usize).clamp(4, 120);

    let step = 320usize; // 20ms hop
    let mut idx = 0usize;
    while idx + 512 <= pcm_16k.len() {
        let slice = &pcm_16k[idx..idx + 512];
        let mut energy = 0.0f64;
        for &s in slice {
            let v = s as f64;
            energy += v * v;
        }
        if energy > 512.0 * 220.0 * 220.0 {
            let mut windowed = [0.0f32; 512];
            let mut prev = slice[0] as f32 / 32768.0;
            for n in 0..512 {
                let cur = slice[n] as f32 / 32768.0;
                // Pre-emphasis (0.95) highlights vocal tract formants over glottal slope
                let pre = if n == 0 { cur * 0.05 } else { cur - 0.95 * prev };
                prev = cur;
                let hann =
                    0.5 * (1.0 - (2.0 * std::f32::consts::PI * n as f32 / 511.0).cos());
                windowed[n] = pre * hann;
            }
            let power = fft_512_power(&windowed);

            let mut total_p = 0.0f64;
            let mut upper_p = 0.0f64;
            let mut weighted_freq = 0.0f64;
            for k in 3..=216 {
                let p = power[k] as f64;
                total_p += p;
                weighted_freq += p * (k as f64 * 31.25);
                if k >= harmonic_cutoff_bin {
                    upper_p += p;
                }
            }

            if total_p > 1e-8 {
                let mut log_bands = [0.0f64; TIMBRE_BANDS];
                let mut mean_log = 0.0f64;
                for (b, &(lo, hi)) in BAND_BINS.iter().enumerate() {
                    let sum_b: f64 = power[lo..hi].iter().map(|&v| v as f64).sum();
                    let avg_b = (sum_b / ((hi - lo) as f64)).max(1e-10);
                    log_bands[b] = avg_b.ln();
                    mean_log += log_bands[b];
                }
                mean_log /= TIMBRE_BANDS as f64;
                // Gain-invariant zero-mean log-Mel profile
                for b in 0..TIMBRE_BANDS {
                    accum_bands[b] += log_bands[b] - mean_log;
                }
                centroid_acc += weighted_freq / total_p;
                richness_acc += upper_p / total_p;
                frame_count += 1;
            }
        }
        idx += step;
    }

    if frame_count == 0 {
        return Some(VoiceSignature {
            pitch_hz,
            timbre: [0.0; TIMBRE_BANDS],
            centroid_hz: pitch_hz,
            harmonic_richness: 0.0,
            voiced_frames: 0,
        });
    }

    let inv = 1.0 / frame_count as f64;
    let mut timbre = [0.0f32; TIMBRE_BANDS];
    let mut norm_sq = 0.0f32;
    for b in 0..TIMBRE_BANDS {
        let v = (accum_bands[b] * inv) as f32;
        timbre[b] = v;
        norm_sq += v * v;
    }
    let norm = norm_sq.sqrt();
    if norm > 1e-5 {
        for v in &mut timbre {
            *v /= norm;
        }
    }

    Some(VoiceSignature {
        pitch_hz,
        timbre,
        centroid_hz: (centroid_acc * inv) as f32,
        harmonic_richness: (richness_acc * inv) as f32,
        voiced_frames: frame_count,
    })
}

fn timbre_cosine_distance(a: &[f32; TIMBRE_BANDS], b: &[f32; TIMBRE_BANDS]) -> f32 {
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for i in 0..TIMBRE_BANDS {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    let denom = (na * nb).sqrt();
    if denom < 1e-5 {
        return 0.0;
    }
    (1.0 - (dot / denom).clamp(-1.0, 1.0)).max(0.0)
}

#[derive(Debug, Clone)]
struct SpeakerProfile {
    label: String,
    avg_pitch_hz: f32,
    timbre: [f32; TIMBRE_BANDS],
    has_timbre: bool,
    avg_centroid_hz: f32,
    last_snippet: String,
    observations: u32,
}

fn semitone_diff(a: f32, b: f32) -> f32 {
    if a <= 1.0 || b <= 1.0 {
        return 0.0;
    }
    12.0 * (a / b).abs().log2().abs()
}

/// Tracks up to 4 remote vocal profiles ("A".."D") across a meeting using BOTH
/// vocal tract formant timbre (12-band log-Mel cosine distance) and F0 pitch hysteresis.
pub struct SpeakerPitchTracker {
    profiles: Vec<SpeakerProfile>,
    last_speaker: String,
}

impl SpeakerPitchTracker {
    pub fn new() -> Self {
        Self {
            profiles: Vec::new(),
            last_speaker: "A".to_string(),
        }
    }

    pub fn current_speaker(&self) -> String {
        self.last_speaker.clone()
    }

    fn profile_distance(
        &self,
        prof: &SpeakerProfile,
        sig: Option<&VoiceSignature>,
        pitch_hz: Option<f32>,
    ) -> f32 {
        let p = sig.map(|s| s.pitch_hz).or(pitch_hz);
        let semi = p.map(|hz| semitone_diff(hz, prof.avg_pitch_hz)).unwrap_or(0.0);

        // IMPORTANT: Short speech clips (< ~0.95s voiced frames, i.e. < 45 frames) are dominated by
        // individual vowel formants ("ee" vs "oh") rather than long-term speaker identity!
        // Only apply gentle timbre weighting when BOTH profile and clip have long multi-word voiced averages (>= 45 frames),
        // and require extreme timbre divergence (> 0.36) before adding distance so single speakers NEVER split into A/B/C/D!
        if let Some(s) = sig {
            if s.voiced_frames >= 45 && s.harmonic_richness > 0.10 && prof.has_timbre {
                let t_dist = timbre_cosine_distance(&s.timbre, &prof.timbre);
                let excess_timbre = (t_dist - 0.34).max(0.0);
                let timbre_equiv = (excess_timbre * 11.5).min(7.5);
                return semi * 0.82 + timbre_equiv;
            }
        }
        semi
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_consistent_with(&self, label: &str, pitch_hz: Option<f32>) -> bool {
        self.is_consistent_with_voice(label, None, pitch_hz)
    }

    pub fn is_consistent_with_voice(
        &self,
        label: &str,
        sig: Option<&VoiceSignature>,
        pitch_hz: Option<f32>,
    ) -> bool {
        let Some(prof) = self.profiles.iter().find(|pr| pr.label == label) else {
            return true;
        };
        if sig.is_none() && pitch_hz.is_none() {
            return true;
        }
        self.profile_distance(prof, sig, pitch_hz) <= 5.5
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn suggest_label(&self, pitch_hz: Option<f32>) -> String {
        self.suggest_label_with_voice(None, pitch_hz)
    }

    pub fn suggest_label_with_voice(
        &self,
        sig: Option<&VoiceSignature>,
        pitch_hz: Option<f32>,
    ) -> String {
        if sig.is_none() && pitch_hz.is_none() {
            return self.last_speaker.clone();
        }
        if self.profiles.is_empty() {
            return "A".to_string();
        }
        let mut best_idx = None;
        let mut best_dist = f32::MAX;
        for (i, prof) in self.profiles.iter().enumerate() {
            let dist = self.profile_distance(prof, sig, pitch_hz);
            if dist < best_dist {
                best_dist = dist;
                best_idx = Some(i);
            }
        }

        let has_long_timbre = sig
            .map(|s| s.voiced_frames >= 45 && s.harmonic_richness > 0.10)
            .unwrap_or(false);
        // Single energetic speakers naturally vary +/- 6.0 semitones during emphasis.
        // Stay strongly locked to known speaker unless separation clearly exceeds 6.5 units!
        let match_threshold = if has_long_timbre { 6.0 } else { 6.4 };
        let new_speaker_threshold = if has_long_timbre { 6.3 } else { 6.8 };

        if let Some(i) = best_idx {
            if best_dist <= match_threshold {
                // Strong continuity bias: stay on last_speaker unless another known profile is >= 2.0 units closer
                if let Some(last_prof) =
                    self.profiles.iter().find(|pr| pr.label == self.last_speaker)
                {
                    let last_dist = self.profile_distance(last_prof, sig, pitch_hz);
                    if (last_dist - best_dist).abs() <= 2.0 && last_dist <= match_threshold + 0.5 {
                        return self.last_speaker.clone();
                    }
                }
                return self.profiles[i].label.clone();
            }
        }

        if best_dist > new_speaker_threshold {
            let labels = ["A", "B", "C", "D"];
            if self.profiles.len() < labels.len() {
                return labels[self.profiles.len()].to_string();
            } else if let Some(i) = best_idx {
                return self.profiles[i].label.clone();
            }
        }
        self.last_speaker.clone()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn observe(
        &mut self,
        label: &str,
        pitch_hz: Option<f32>,
        snippet: &str,
        audio_len_samples: usize,
    ) {
        self.observe_voice(label, None, pitch_hz, snippet, audio_len_samples);
    }

    pub fn observe_voice(
        &mut self,
        label: &str,
        sig: Option<&VoiceSignature>,
        pitch_hz: Option<f32>,
        snippet: &str,
        audio_len_samples: usize,
    ) {
        let clean_label = label.trim().to_uppercase();
        if clean_label.is_empty() || clean_label == "ME" {
            return;
        }
        let eff_pitch = sig.map(|s| s.pitch_hz).or(pitch_hz);
        let short: String = snippet.chars().take(60).collect();

        if let Some(existing) = self.profiles.iter_mut().find(|p| p.label == clean_label) {
            if let Some(p) = eff_pitch {
                existing.avg_pitch_hz = existing.avg_pitch_hz * 0.84 + p * 0.16;
            }
            if let Some(s) = sig {
                if s.voiced_frames >= 45 && s.harmonic_richness > 0.10 {
                    if existing.has_timbre {
                        let mut norm_sq = 0.0f32;
                        for b in 0..TIMBRE_BANDS {
                            existing.timbre[b] = existing.timbre[b] * 0.80 + s.timbre[b] * 0.20;
                            norm_sq += existing.timbre[b] * existing.timbre[b];
                        }
                        let norm = norm_sq.sqrt();
                        if norm > 1e-5 {
                            for b in 0..TIMBRE_BANDS {
                                existing.timbre[b] /= norm;
                            }
                        }
                        existing.avg_centroid_hz =
                            existing.avg_centroid_hz * 0.82 + s.centroid_hz * 0.18;
                    } else {
                        existing.timbre = s.timbre;
                        existing.avg_centroid_hz = s.centroid_hz;
                        existing.has_timbre = true;
                    }
                }
            }
            if !short.is_empty() {
                existing.last_snippet = short;
            }
            existing.observations += 1;
            self.last_speaker = clean_label;
            return;
        }

        // Register brand-new speaker profile only when clip has substantial speech (>= 1.5s or first speaker)
        if self.profiles.len() < 4 && (self.profiles.is_empty() || audio_len_samples >= 24_000) {
            let (timbre, has_timbre, centroid) = match sig {
                Some(s) if s.voiced_frames >= 45 && s.harmonic_richness > 0.10 => {
                    (s.timbre, true, s.centroid_hz)
                }
                _ => ([0.0; TIMBRE_BANDS], false, eff_pitch.unwrap_or(160.0)),
            };
            self.profiles.push(SpeakerProfile {
                label: clean_label.clone(),
                avg_pitch_hz: eff_pitch.unwrap_or(160.0),
                timbre,
                has_timbre,
                avg_centroid_hz: centroid,
                last_snippet: short,
                observations: 1,
            });
            self.last_speaker = clean_label;
        }
    }

    pub fn format_roster_hint(&self) -> String {
        if self.profiles.is_empty() {
            return String::new();
        }
        self.profiles
            .iter()
            .map(|p| {
                if p.has_timbre {
                    let tone = if p.avg_centroid_hz > 1800.0 {
                        "bright"
                    } else if p.avg_centroid_hz < 1050.0 {
                        "warm"
                    } else {
                        "mid"
                    };
                    format!("{}(~{:.0}Hz,{tone})", p.label, p.avg_pitch_hz)
                } else {
                    format!("{}(~{:.0}Hz)", p.label, p.avg_pitch_hz)
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resampler_48k_to_16k() {
        let mut resampler = Resampler16k::new(48_000).unwrap();
        let input = vec![0.25f32; 4_800]; // 100ms @ 48kHz
        let out = resampler.process(&input);
        assert!(!out.is_empty());
        // ~1600 samples for 100ms @ 16kHz (minus filter priming)
        assert!(out.len() > 1_000 && out.len() <= 1_700);
    }

    #[test]
    fn test_vad_silence_vs_speech() {
        let mut seg = SpeechSegmenter::new();
        // 1 second of near-silence
        let silence = vec![0.0005f32; 16_000];
        let (_rms, segs) = seg.push_16k(&silence);
        assert!(segs.is_empty());
        assert!(!seg.is_in_speech());

        // 0.8 second of 220Hz sine wave speech-like signal
        let speech: Vec<f32> = (0..12_800)
            .map(|i| 0.25 * (2.0 * std::f32::consts::PI * 220.0 * (i as f32 / 16_000.0)).sin())
            .collect();
        let (_rms, _segs) = seg.push_16k(&speech);
        assert!(seg.is_in_speech());

        // Follow with 0.65 second of silence (> 500ms default hangover) to close utterance
        let trailing = vec![0.0001f32; 10_400];
        let (_rms, final_segs) = seg.push_16k(&trailing);
        let finals: Vec<_> = final_segs.into_iter().filter(|s| !s.is_interim).collect();
        assert_eq!(finals.len(), 1);
        assert!(!finals[0].is_rolling_cut);
        assert!(finals[0].pcm_16k.len() >= 10_000);
    }

    #[test]
    fn test_vad_first_interim_fast() {
        let mut seg = SpeechSegmenter::new();
        let tone: Vec<f32> = (0..7_200) // 0.45s
            .map(|i| 0.25 * (2.0 * std::f32::consts::PI * 220.0 * (i as f32 / 16_000.0)).sin())
            .collect();
        let (_rms, segs) = seg.push_16k(&tone);
        assert!(segs.iter().any(|s| s.is_interim));
    }

    #[test]
    fn test_vad_preserves_mid_sentence_pause() {
        let mut seg = SpeechSegmenter::new();
        seg.set_hangover_ms(1_150);
        let tone = |len: usize| -> Vec<f32> {
            (0..len)
                .map(|i| 0.25 * (2.0 * std::f32::consts::PI * 220.0 * (i as f32 / 16_000.0)).sin())
                .collect()
        };

        // 0.6s speech -> 0.65s mid-sentence pause -> 0.6s speech
        let (_r1, s1) = seg.push_16k(&tone(9_600));
        assert!(s1.iter().all(|s| s.is_interim));
        let (_r2, s2) = seg.push_16k(&vec![0.0001f32; 10_400]);
        assert!(s2.iter().all(|s| s.is_interim)); // must NOT finalize on 650ms pause!
        assert!(seg.is_in_speech());

        let (_r3, _s3) = seg.push_16k(&tone(9_600));
        assert!(seg.is_in_speech());

        // Now 1.3s silence closes the single complete utterance
        let (_r4, final_segs) = seg.push_16k(&vec![0.0001f32; 20_800]);
        let finals: Vec<_> = final_segs.into_iter().filter(|s| !s.is_interim).collect();
        assert_eq!(finals.len(), 1);
        assert!(finals[0].pcm_16k.len() >= 25_000);
    }

    #[test]
    fn test_encode_wav_header() {
        let samples = vec![100i16, -100i16, 32767i16];
        let wav = encode_wav_16k_mono(&samples);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 6);
        let rate = u32::from_le_bytes(wav[24..28].try_into().unwrap());
        assert_eq!(rate, 16_000);
    }

    #[test]
    fn test_estimate_pitch_hz_male_vs_female() {
        let make_tone = |hz: f32| -> Vec<i16> {
            (0..8_000)
                .map(|i| {
                    (12_000.0 * (2.0 * std::f32::consts::PI * hz * (i as f32 / 16_000.0)).sin())
                        as i16
                })
                .collect()
        };
        let p_male = estimate_pitch_hz(&make_tone(120.0)).unwrap();
        let p_female = estimate_pitch_hz(&make_tone(230.0)).unwrap();
        assert!((p_male - 120.0).abs() < 8.0, "got {p_male}");
        assert!((p_female - 230.0).abs() < 10.0, "got {p_female}");
    }

    #[test]
    fn test_speaker_pitch_tracker_separates_voices() {
        let mut tracker = SpeakerPitchTracker::new();
        let l1 = tracker.suggest_label(Some(115.0));
        assert_eq!(l1, "A");
        tracker.observe(&l1, Some(115.0), "Hello everyone", 24_000);

        let l2 = tracker.suggest_label(Some(230.0));
        assert_eq!(l2, "B");
        tracker.observe(&l2, Some(230.0), "Hi, nice to meet you", 24_000);

        let l3 = tracker.suggest_label(Some(125.0));
        assert_eq!(l3, "A");
    }

    #[test]
    fn test_speaker_pitch_tracker_same_speaker_intonation() {
        let mut tracker = SpeakerPitchTracker::new();
        tracker.observe("A", Some(120.0), "Let me explain this design.", 24_000);

        // Rising question (+4.4 semitones) and low falling statement (-2.3 semitones) from same speaker
        assert_eq!(tracker.suggest_label(Some(155.0)), "A");
        assert_eq!(tracker.suggest_label(Some(105.0)), "A");
        assert!(tracker.is_consistent_with("A", Some(155.0)));
    }

    #[test]
    fn test_voice_signature_separates_same_pitch_different_timbre() {
        // Two male speakers BOTH at ~125Hz fundamental pitch across 1.5s (24,000 samples),
        // with starkly different long-term vocal tract resonances!
        let voice_a: Vec<i16> = (0..24_000)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                let s = 0.55 * (2.0 * std::f32::consts::PI * 125.0 * t).sin()
                    + 0.45 * (2.0 * std::f32::consts::PI * 375.0 * t).sin()
                    + 0.35 * (2.0 * std::f32::consts::PI * 625.0 * t).sin();
                (s * 12_000.0) as i16
            })
            .collect();

        let voice_b: Vec<i16> = (0..24_000)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                let s = 0.45 * (2.0 * std::f32::consts::PI * 128.0 * t).sin()
                    + 0.45 * (2.0 * std::f32::consts::PI * 2300.0 * t).sin()
                    + 0.42 * (2.0 * std::f32::consts::PI * 3450.0 * t).sin();
                (s * 12_000.0) as i16
            })
            .collect();

        let sig_a = extract_voice_signature(&voice_a).unwrap();
        let sig_b = extract_voice_signature(&voice_b).unwrap();

        let mut tracker = SpeakerPitchTracker::new();
        let l1 = tracker.suggest_label_with_voice(Some(&sig_a), Some(sig_a.pitch_hz));
        assert_eq!(l1, "A");
        tracker.observe_voice(&l1, Some(&sig_a), Some(sig_a.pitch_hz), "First male colleague", 24_000);

        // Short 0.35s vowel variation from Speaker A or similar F0 MUST NOT spawn Speaker B!
        let short_clip_b = &voice_b[..5_600];
        let short_sig = extract_voice_signature(short_clip_b).unwrap();
        assert_eq!(
            tracker.suggest_label_with_voice(Some(&short_sig), Some(short_sig.pitch_hz)),
            "A",
            "Short vowel clip must stay on Speaker A and never hallucinate Speaker B"
        );

        // Sustained 1.5s distinct vocal tract timbre separates cleanly
        let l2 = tracker.suggest_label_with_voice(Some(&sig_b), Some(sig_b.pitch_hz));
        assert_eq!(l2, "B");
        tracker.observe_voice(&l2, Some(&sig_b), Some(sig_b.pitch_hz), "Second male colleague", 24_000);

        let l3 = tracker.suggest_label_with_voice(Some(&sig_a), Some(sig_a.pitch_hz));
        assert_eq!(l3, "A");
    }
}
