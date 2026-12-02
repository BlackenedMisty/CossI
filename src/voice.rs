// SPDX-License-Identifier: MPL-2.0

//! Kokoro text-to-speech through the local Python Kokoro runtime.
//!
//! This machine's CPU has no AVX2, so ONNX Runtime's prebuilt Rust bindings
//! crash. The system Python environment already ships an ONNX Runtime build
//! that runs here, so Kokoro is driven as a local worker process. Fully
//! offline, no browser voice, no fallback engine.

use std::path::PathBuf;

pub const VOICES: [&str; 8] = [
    "af_heart",
    "af_bella",
    "af_nicole",
    "af_sarah",
    "am_michael",
    "am_adam",
    "bf_emma",
    "bm_george",
];

const MODEL_CANDIDATES: [&str; 3] = [
    "/mnt/fast-ssd-models/cache/kokoro/kokoro-v1.0.onnx",
    "/mnt/fast-ssd-models/cache/kokoro/model.onnx",
    "~/.local/share/cossi/kokoro/kokoro-v1.0.onnx",
];

const VOICES_CANDIDATES: [&str; 3] = [
    "/mnt/fast-ssd-models/cache/kokoro/voices-v1.0.bin",
    "/mnt/fast-ssd-models/cache/kokoro/voices.bin",
    "~/.local/share/cossi/kokoro/voices-v1.0.bin",
];

const PYTHON_CANDIDATES: [&str; 5] = [
    "/opt/dev/Nickys_AI/DevUI/backend/.venv/bin/python",
    "~/.venvs/kokoro/bin/python",
    "~/.local/share/cossi/kokoro/venv/bin/python",
    "python3",
    "python",
];

fn expand(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(path)
}

pub fn model_path() -> Option<PathBuf> {
    MODEL_CANDIDATES
        .iter()
        .map(|path| expand(path))
        .find(|path| path.is_file())
}

pub fn voices_path() -> Option<PathBuf> {
    VOICES_CANDIDATES
        .iter()
        .map(|path| expand(path))
        .find(|path| path.is_file())
}

pub fn python() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("COSSI_KOKORO_PYTHON") {
        let path = PathBuf::from(custom);
        if path.is_file() {
            return Some(path);
        }
    }
    PYTHON_CANDIDATES
        .iter()
        .map(|path| expand(path))
        .find(|path| path.is_file())
}

pub fn available() -> bool {
    model_path().is_some() && voices_path().is_some() && python().is_some()
}

pub fn voices() -> Vec<String> {
    VOICES.iter().map(|voice| (*voice).to_string()).collect()
}

const WORKER: &str = r#"
import sys
from kokoro_onnx import Kokoro

model, voices, text, voice, speed, out = sys.argv[1:7]
engine = Kokoro(model, voices)
samples, rate = engine.create(text, voice=voice, speed=float(speed), lang="en-us")

import wave, struct
with wave.open(out, "wb") as handle:
    handle.setnchannels(1)
    handle.setsampwidth(2)
    handle.setframerate(rate)
    frames = bytearray()
    for sample in samples:
        value = max(-1.0, min(1.0, float(sample)))
        frames += struct.pack("<h", int(value * 32767))
    handle.writeframes(bytes(frames))
print(len(samples), rate)
"#;

/// Synthesize to a WAV file. Returns the sample count.
pub async fn synth_to_file(
    text: String,
    voice: String,
    speed: f32,
    out: PathBuf,
) -> Result<(), String> {
    let model = model_path().ok_or("Kokoro model file not found")?;
    let voices = voices_path().ok_or("Kokoro voices file not found")?;
    let python = python().ok_or("No Python with kokoro_onnx found")?;

    let output = tokio::process::Command::new(python)
        .arg("-c")
        .arg(WORKER)
        .arg(&model)
        .arg(&voices)
        .arg(text)
        .arg(voice)
        .arg(format!("{speed:.2}"))
        .arg(&out)
        .output()
        .await
        .map_err(|why| why.to_string())?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let line = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("kokoro worker failed");
        return Err(line.trim().to_string());
    }

    if !out.is_file() {
        return Err("kokoro produced no audio".into());
    }

    Ok(())
}

/// Strip markdown code fences and links so speech stays readable.
pub fn speakable(text: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;

    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }

    let mut cleaned = String::with_capacity(out.len());
    let mut chars = out.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '`' | '*' | '_' | '#' | '>' => {}
            '[' => {}
            ']' => {
                if chars.peek() == Some(&'(') {
                    for next in chars.by_ref() {
                        if next == ')' {
                            break;
                        }
                    }
                }
            }
            _ => cleaned.push(character),
        }
    }

    cleaned.trim().chars().take(1200).collect()
}
