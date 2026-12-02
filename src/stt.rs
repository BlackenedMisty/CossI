// SPDX-License-Identifier: MPL-2.0

//! Local speech-to-text: microphone capture plus the Whisper backend socket.
//!
//! The Super STT daemon's own recording path needs a Wayland keyboard
//! simulator, which this X11 session does not have. The backend it hosts is a
//! plain HTTP server on a Unix socket, so CossI records audio itself and posts
//! samples straight to it.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub struct Recorder {
    stop: Arc<AtomicBool>,
    samples: Arc<Mutex<Vec<f32>>>,
    rate: u32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Recorder {
    pub fn start() -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let samples = Arc::new(Mutex::new(Vec::new()));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<u32, String>>();

        let thread_stop = stop.clone();
        let thread_samples = samples.clone();
        let thread = std::thread::spawn(move || {
            let host = cpal::default_host();
            let Some(device) = host.default_input_device() else {
                let _ = ready_tx.send(Err("no microphone found".into()));
                return;
            };

            let config = match device.default_input_config() {
                Ok(config) => config,
                Err(why) => {
                    let _ = ready_tx.send(Err(why.to_string()));
                    return;
                }
            };

            let rate = config.sample_rate().0;
            let channels = config.channels() as usize;
            let stream_config: cpal::StreamConfig = config.clone().into();

            let error_cb = |why| eprintln!("microphone error: {why}");

            let stream = match config.sample_format() {
                cpal::SampleFormat::F32 => {
                    let sink = thread_samples.clone();
                    device.build_input_stream(
                        &stream_config,
                        move |data: &[f32], _| push(data, channels, &sink, |value| value),
                        error_cb,
                        None,
                    )
                }
                cpal::SampleFormat::I16 => {
                    let sink = thread_samples.clone();
                    device.build_input_stream(
                        &stream_config,
                        move |data: &[i16], _| {
                            push(data, channels, &sink, |value| value as f32 / 32768.0);
                        },
                        error_cb,
                        None,
                    )
                }
                cpal::SampleFormat::U16 => {
                    let sink = thread_samples.clone();
                    device.build_input_stream(
                        &stream_config,
                        move |data: &[u16], _| {
                            push(data, channels, &sink, |value| {
                                (value as f32 / 32768.0) - 1.0
                            });
                        },
                        error_cb,
                        None,
                    )
                }
                other => {
                    let _ = ready_tx.send(Err(format!("unsupported sample format: {other:?}")));
                    return;
                }
            };

            let Ok(stream) = stream else {
                let _ = ready_tx.send(Err("could not open the microphone".into()));
                return;
            };
            if let Err(why) = stream.play() {
                let _ = ready_tx.send(Err(why.to_string()));
                return;
            }

            let _ = ready_tx.send(Ok(rate));

            while !thread_stop.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            drop(stream);
        });

        match ready_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(rate)) => Ok(Self {
                stop,
                samples,
                rate,
                thread: Some(thread),
            }),
            Ok(Err(why)) => Err(why),
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                Err("microphone did not start".into())
            }
        }
    }

    /// Stop recording and return mono samples at the device rate.
    pub fn stop(mut self) -> Vec<f32> {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let samples = self
            .samples
            .lock()
            .map(|samples| samples.clone())
            .unwrap_or_default();
        samples
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }
}

fn push<T: Copy>(
    data: &[T],
    channels: usize,
    sink: &Arc<Mutex<Vec<f32>>>,
    convert: impl Fn(T) -> f32,
) {
    let Ok(mut sink) = sink.lock() else { return };
    for frame in data.chunks(channels) {
        let sum: f32 = frame.iter().map(|value| convert(*value)).sum();
        sink.push(sum / channels as f32);
    }
}

pub fn resample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || samples.is_empty() {
        return samples.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let length = (samples.len() as f64 / ratio) as usize;
    let mut out = Vec::with_capacity(length);
    for index in 0..length {
        let position = index as f64 * ratio;
        let low = position.floor() as usize;
        let high = (low + 1).min(samples.len() - 1);
        let fraction = (position - low as f64) as f32;
        out.push(samples[low] * (1.0 - fraction) + samples[high] * fraction);
    }
    out
}

/// Require at least 200 ms of frames loud enough to be speech, so room noise
/// and fan hum do not become hallucinations.
fn has_speech(samples: &[f32]) -> bool {
    const FRAME: usize = 320; // 20 ms at 16 kHz
    const THRESHOLD: f32 = 0.03;

    let mut voiced = 0usize;
    for frame in samples.chunks(FRAME) {
        let rms = (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt();
        if rms > THRESHOLD {
            voiced += 1;
        }
    }
    voiced >= 15
}

/// Trim leading and trailing near-silence, keeping a small margin.
fn trim_silence(samples: &[f32]) -> Vec<f32> {
    const THRESHOLD: f32 = 0.006;
    const MARGIN: usize = 1_600;

    let Some(first) = samples.iter().position(|sample| sample.abs() > THRESHOLD) else {
        return Vec::new();
    };
    let last = samples
        .iter()
        .rposition(|sample| sample.abs() > THRESHOLD)
        .unwrap_or(first);

    let start = first.saturating_sub(MARGIN);
    let end = (last + MARGIN).min(samples.len());
    samples[start..end].to_vec()
}

fn socket_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("SUPER_STT_BACKEND_SOCKET") {
        let path = PathBuf::from(path);
        if path.exists() {
            return Some(path);
        }
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let dir = PathBuf::from(runtime).join("stt").join("backends");
    let entries = std::fs::read_dir(dir).ok()?;
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "sock"))
}

pub fn available() -> bool {
    socket_path().is_some()
}

/// POST samples to the loaded Whisper backend and return the transcript.
pub async fn transcribe(samples: Vec<f32>, rate: u32) -> Result<String, String> {
    let socket = socket_path().ok_or("no Super STT backend socket found")?;
    let samples = trim_silence(&resample(&samples, rate, 16_000));

    if samples.len() < 1_600 {
        return Err("recording was too short".into());
    }

    if !has_speech(&samples) {
        return Err("heard nothing".into());
    }

    let body = serde_json::json!({
        "audio_data": samples,
        "sample_rate": 16_000,
        "language": "en",
    })
    .to_string();

    let response = unix_http_post(&socket, &body).await?;
    let value: serde_json::Value =
        serde_json::from_slice(&response).map_err(|why| format!("bad response: {why}"))?;

    if let Some(message) = value.get("message").and_then(|value| value.as_str()) {
        return Err(message.to_string());
    }

    value
        .get("transcription")
        .and_then(|value| value.as_str())
        .map(str::to_string)
        .ok_or_else(|| "backend returned no transcription".to_string())
}

async fn unix_http_post(socket: &std::path::Path, body: &str) -> Result<Vec<u8>, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut stream = tokio::net::UnixStream::connect(socket)
        .await
        .map_err(|why| why.to_string())?;

    let request = format!(
        "POST /v1/transcribe HTTP/1.1\r\nHost: backend.local\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );

    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|why| why.to_string())?;

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .map_err(|why| why.to_string())?;

    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or("malformed HTTP response")?;
    let headers = String::from_utf8_lossy(&raw[..split]).to_lowercase();
    let body = &raw[split + 4..];

    if headers.contains("transfer-encoding: chunked") {
        return Ok(decode_chunked(body));
    }
    Ok(body.to_vec())
}

fn decode_chunked(mut body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let Some(line_end) = body.windows(2).position(|window| window == b"\r\n") else {
            break;
        };
        let size_line = String::from_utf8_lossy(&body[..line_end]);
        let size = usize::from_str_radix(size_line.trim(), 16).unwrap_or(0);
        body = &body[line_end + 2..];
        if size == 0 || body.len() < size {
            break;
        }
        out.extend_from_slice(&body[..size]);
        body = &body[(size + 2).min(body.len())..];
    }
    out
}

/// Minimal 16-bit PCM WAV reader, used by `cossi transcribe`.
pub fn read_wav(path: &std::path::Path) -> Result<(Vec<f32>, u32), String> {
    let bytes = std::fs::read(path).map_err(|why| why.to_string())?;
    if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }

    let mut rate = 16_000u32;
    let mut offset = 12usize;
    let mut data: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let body = offset + 8;
        if id == b"fmt " && body + 16 <= bytes.len() {
            rate = u32::from_le_bytes([
                bytes[body + 4],
                bytes[body + 5],
                bytes[body + 6],
                bytes[body + 7],
            ]);
        } else if id == b"data" {
            let end = (body + size).min(bytes.len());
            data = Some(&bytes[body..end]);
        }
        offset = body + size + (size & 1);
    }

    let data = data.ok_or("WAV has no data chunk")?;
    let samples = data
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0)
        .collect();

    Ok((samples, rate))
}
