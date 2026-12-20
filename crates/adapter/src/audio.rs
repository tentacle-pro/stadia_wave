use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};

const TARGET_SAMPLE_RATE: u32 = 16_000;
const MAX_RECORDING_SECS: f64 = 60.0;
/// 100 ms of 16 kHz mono 16-bit PCM = 1600 samples = 3200 bytes.
const STREAM_CHUNK_BYTES: usize = 3200;

/// Return the friendly name of the current OS default audio output device,
/// if available (e.g. `"StadiaWave Headphone"` or `"MacBook Pro Speakers"`).
pub fn default_output_device_name() -> Option<String> {
    let host = cpal::default_host();
    let dev = host.default_output_device()?;
    dev.name().ok()
}

/// Return deduplicated friendly names of all available OS audio input devices,
/// with any `"StadiaWave*"` device sorted first and remaining devices sorted
/// case-insensitively.
pub fn list_input_device_names() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devs) = host.input_devices() else {
        return Vec::new();
    };
    let mut names: Vec<String> = Vec::new();
    for dev in devs {
        if let Ok(name) = dev.name() {
            let trimmed = name.trim();
            if !trimmed.is_empty() && !names.iter().any(|existing| existing == trimmed) {
                names.push(trimmed.to_owned());
            }
        }
    }
    names.sort_by(|a, b| {
        let a_stadia = a.to_ascii_lowercase().contains("stadiawave");
        let b_stadia = b.to_ascii_lowercase().contains("stadiawave");
        b_stadia
            .cmp(&a_stadia)
            .then_with(|| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()))
    });
    names
}

/// Incremental linear resampler from `source_rate` f32 mono samples to
/// 16 kHz mono 16-bit little-endian PCM chunks of `STREAM_CHUNK_BYTES`.
struct LivePcmStreamer {
    ratio: f64,
    phase: f64,
    prev: f32,
    has_prev: bool,
    pending: Vec<u8>,
    on_chunk: Box<dyn FnMut(Vec<u8>) + Send + 'static>,
}

impl LivePcmStreamer {
    fn new(source_rate: u32, on_chunk: Box<dyn FnMut(Vec<u8>) + Send + 'static>) -> Self {
        Self {
            ratio: source_rate as f64 / TARGET_SAMPLE_RATE as f64,
            phase: 0.0,
            prev: 0.0,
            has_prev: false,
            pending: Vec::with_capacity(STREAM_CHUNK_BYTES * 2),
            on_chunk,
        }
    }

    fn push_sample(&mut self, sample: f32) {
        if !self.has_prev {
            self.prev = sample;
            self.has_prev = true;
            self.emit_i16(float_to_i16(sample));
            self.phase = self.ratio;
            return;
        }
        // Step forward by 1 source sample; emit any output samples whose
        // position falls in [0, 1) between `prev` and `sample`.
        while self.phase <= 1.0 {
            let frac = self.phase as f32;
            let interp = self.prev + (sample - self.prev) * frac;
            self.emit_i16(float_to_i16(interp));
            self.phase += self.ratio;
        }
        self.phase -= 1.0;
        self.prev = sample;
    }

    fn emit_i16(&mut self, s: i16) {
        self.pending.extend_from_slice(&s.to_le_bytes());
        if self.pending.len() >= STREAM_CHUNK_BYTES {
            let chunk = self.pending.drain(..STREAM_CHUNK_BYTES).collect();
            (self.on_chunk)(chunk);
        }
    }

    fn flush(&mut self) {
        if !self.pending.is_empty() {
            let chunk = std::mem::take(&mut self.pending);
            (self.on_chunk)(chunk);
        }
    }
}

impl Drop for LivePcmStreamer {
    fn drop(&mut self) {
        self.flush();
    }
}

pub struct ActiveRecording {
    _stream: Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    source_rate: u32,
    started_at: Instant,
    device_name: String,
}

impl ActiveRecording {
    /// Start capturing audio from the `StadiaWave Mic` UAC input device
    /// (falling back to the system default input device if not found).
    pub fn start() -> Result<Self> {
        Self::start_for_device(None, None)
    }

    /// Start capturing audio while optionally emitting real-time 16 kHz mono
    /// 16-bit little-endian PCM chunks (100 ms / 3200 bytes each) to `on_pcm`.
    /// When `ActiveRecording` is stopped or dropped, any trailing PCM bytes are
    /// flushed and `on_pcm` is dropped (closing any captured channel sender).
    pub fn start_with_stream(
        on_pcm: Option<Box<dyn FnMut(Vec<u8>) + Send + 'static>>,
    ) -> Result<Self> {
        Self::start_for_device(None, on_pcm)
    }

    /// Start capturing audio from a preferred input device name (exact match,
    /// then case-insensitive substring match), falling back to `StadiaWave Mic`
    /// and finally the OS default input device.
    pub fn start_for_device(
        preferred_device: Option<&str>,
        on_pcm: Option<Box<dyn FnMut(Vec<u8>) + Send + 'static>>,
    ) -> Result<Self> {
        let host = cpal::default_host();
        let preferred = preferred_device
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let all_inputs: Vec<cpal::Device> = host
            .input_devices()
            .ok()
            .map(|devs| devs.collect())
            .unwrap_or_default();

        let device = preferred
            .and_then(|query| {
                let q_lower = query.to_ascii_lowercase();
                all_inputs
                    .iter()
                    .find(|d| {
                        d.name()
                            .map(|n| n.eq_ignore_ascii_case(query))
                            .unwrap_or(false)
                    })
                    .or_else(|| {
                        all_inputs.iter().find(|d| {
                            d.name()
                                .map(|n| n.to_ascii_lowercase().contains(&q_lower))
                                .unwrap_or(false)
                        })
                    })
                    .cloned()
            })
            .or_else(|| {
                all_inputs
                    .iter()
                    .find(|d| {
                        d.name()
                            .map(|n| n.to_ascii_lowercase().contains("stadiawave"))
                            .unwrap_or(false)
                    })
                    .cloned()
            })
            .or_else(|| host.default_input_device())
            .context("未找到可用的音频输入设备（请确认 StadiaWave Mic 已连接）")?;

        let device_name = device.name().unwrap_or_else(|_| "Unknown Mic".to_owned());
        let supported = device
            .default_input_config()
            .context("获取 StadiaWave Mic 默认录音格式失败")?;
        let source_rate = supported.sample_rate().0;
        let channels = supported.channels() as usize;
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();

        let samples: Arc<Mutex<Vec<f32>>> =
            Arc::new(Mutex::new(Vec::with_capacity((source_rate as usize) * 8)));
        let max_samples = (source_rate as f64 * MAX_RECORDING_SECS) as usize;
        let buf = samples.clone();
        let mut streamer = on_pcm.map(|cb| LivePcmStreamer::new(source_rate, cb));

        let err_fn = |err| log::warn!("StadiaWave Mic capture error: {err}");

        let stream = match sample_format {
            SampleFormat::F32 => device.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    push_downmixed(&buf, &mut streamer, data, channels, max_samples, |s| s)
                },
                err_fn,
                None,
            )?,
            SampleFormat::I16 => device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    push_downmixed(&buf, &mut streamer, data, channels, max_samples, |s| {
                        s as f32 / 32768.0
                    })
                },
                err_fn,
                None,
            )?,
            SampleFormat::U16 => device.build_input_stream(
                &config,
                move |data: &[u16], _| {
                    push_downmixed(&buf, &mut streamer, data, channels, max_samples, |s| {
                        (s as f32 - 32768.0) / 32768.0
                    })
                },
                err_fn,
                None,
            )?,
            other => bail!("不支持的音频采样格式: {other:?}"),
        };

        stream.play().context("启动 StadiaWave Mic 录音流失败")?;
        log::info!(
            "Started local mic recording on '{}' ({} Hz, {} ch)",
            device_name,
            source_rate,
            channels
        );

        Ok(Self {
            _stream: stream,
            samples,
            source_rate,
            started_at: Instant::now(),
            device_name,
        })
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Stop capturing, resample to 16 kHz mono 16-bit PCM WAV, and save under `dir`.
    pub fn stop_and_save(self, dir: &Path, recording_id: &str) -> Result<(PathBuf, f64)> {
        drop(self._stream);
        let raw = self.samples.lock().unwrap().clone();
        if raw.is_empty() {
            bail!("未采集到任何音频数据（请检查系统麦克风权限与 StadiaWave Mic）");
        }
        let duration_secs = raw.len() as f64 / self.source_rate as f64;
        if duration_secs < 0.15 {
            bail!("录音过短（{:.2} 秒）", duration_secs);
        }

        let resampled = resample_to_16k(&raw, self.source_rate);
        fs::create_dir_all(dir)?;
        let path = dir.join(format!("{recording_id}.wav"));
        write_wav_16bit_mono(&path, TARGET_SAMPLE_RATE, &resampled)?;
        log::info!(
            "Saved local mic recording {:?} ({:.2}s, elapsed={:.2}s)",
            path,
            duration_secs,
            self.started_at.elapsed().as_secs_f64()
        );
        Ok((path, duration_secs))
    }
}

fn push_downmixed<T: Copy>(
    buf: &Arc<Mutex<Vec<f32>>>,
    streamer: &mut Option<LivePcmStreamer>,
    data: &[T],
    channels: usize,
    max_samples: usize,
    to_f32: impl Fn(T) -> f32,
) {
    let Ok(mut guard) = buf.lock() else { return };
    if guard.len() >= max_samples {
        return;
    }
    let ch = channels.max(1);
    for frame in data.chunks_exact(ch) {
        if guard.len() >= max_samples {
            break;
        }
        let mut sum = 0.0f32;
        for &s in frame {
            sum += to_f32(s);
        }
        let mono = sum / ch as f32;
        guard.push(mono);
        if let Some(s) = streamer.as_mut() {
            s.push_sample(mono);
        }
    }
}

fn resample_to_16k(input: &[f32], source_rate: u32) -> Vec<i16> {
    if source_rate == TARGET_SAMPLE_RATE {
        return input.iter().map(|&s| float_to_i16(s)).collect();
    }
    let ratio = source_rate as f64 / TARGET_SAMPLE_RATE as f64;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = i as f64 * ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - idx as f64) as f32;
        let s0 = input.get(idx).copied().unwrap_or(0.0);
        let s1 = input.get(idx + 1).copied().unwrap_or(s0);
        out.push(float_to_i16(s0 + (s1 - s0) * frac));
    }
    out
}

fn float_to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0) as i16
}

fn write_wav_16bit_mono(path: &Path, sample_rate: u32, samples: &[i16]) -> Result<()> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * 2;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // Mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // Block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // Bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    fs::write(path, wav).context("写入 WAV 录音文件失败")
}

/// Play a gentle 3-note ascending chime (C5 -> E5 -> G5) on the OS default output device.
/// Gracefully no-ops if no audio output device is available.
pub fn play_ready_chime() {
    use std::f32::consts::TAU;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        log::debug!("play_ready_chime: no default output device");
        return;
    };
    let config = match device.default_output_config() {
        Ok(c) => c,
        Err(err) => {
            log::debug!("play_ready_chime: default_output_config failed: {err}");
            return;
        }
    };

    let sample_rate = config.sample_rate().0 as f32;
    let channels = config.channels() as usize;
    let notes: [f32; 3] = [523.25, 659.25, 783.99];
    let note_frames = (sample_rate * 0.110) as usize;
    let gap_frames = (sample_rate * 0.015) as usize;
    let stride = note_frames + gap_frames;
    let total_frames = notes.len() * stride;
    let peak = 0.22f32;

    let mut pcm = Vec::with_capacity(total_frames);
    for &freq in &notes {
        for i in 0..note_frames {
            let t = i as f32 / sample_rate;
            let env = 0.5 - 0.5 * ((TAU * i as f32) / note_frames as f32).cos();
            pcm.push((TAU * freq * t).sin() * env * peak);
        }
        pcm.extend(std::iter::repeat_n(0.0f32, gap_frames));
    }
    let pcm = Arc::new(pcm);
    let cursor = Arc::new(AtomicUsize::new(0));
    let stream_cfg = config.clone().into();
    let err_fn = |err| log::debug!("play_ready_chime stream error: {err}");

    let stream = match config.sample_format() {
        SampleFormat::F32 => {
            let pcm = Arc::clone(&pcm);
            let cursor = Arc::clone(&cursor);
            device.build_output_stream(
                &stream_cfg,
                move |data: &mut [f32], _| {
                    for frame in data.chunks_mut(channels) {
                        let idx = cursor.fetch_add(1, Ordering::Relaxed);
                        let s = pcm.get(idx).copied().unwrap_or(0.0);
                        frame.fill(s);
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let pcm = Arc::clone(&pcm);
            let cursor = Arc::clone(&cursor);
            device.build_output_stream(
                &stream_cfg,
                move |data: &mut [i16], _| {
                    for frame in data.chunks_mut(channels) {
                        let idx = cursor.fetch_add(1, Ordering::Relaxed);
                        let s = float_to_i16(pcm.get(idx).copied().unwrap_or(0.0));
                        frame.fill(s);
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let pcm = Arc::clone(&pcm);
            let cursor = Arc::clone(&cursor);
            device.build_output_stream(
                &stream_cfg,
                move |data: &mut [u16], _| {
                    for frame in data.chunks_mut(channels) {
                        let idx = cursor.fetch_add(1, Ordering::Relaxed);
                        let s = pcm.get(idx).copied().unwrap_or(0.0);
                        let u = ((s.clamp(-1.0, 1.0) * 0.5 + 0.5) * 65535.0) as u16;
                        frame.fill(u);
                    }
                },
                err_fn,
                None,
            )
        }
        other => {
            log::debug!("play_ready_chime: unsupported sample format {other:?}");
            return;
        }
    };

    let Ok(stream) = stream else {
        log::debug!("play_ready_chime: failed to build output stream");
        return;
    };
    if let Err(err) = stream.play() {
        log::debug!("play_ready_chime: failed to play stream: {err}");
        return;
    }
    std::thread::sleep(Duration::from_millis(480));
}
