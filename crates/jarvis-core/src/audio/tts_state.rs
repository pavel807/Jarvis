//! Состояние синтеза речи: скорость, голос.
//!
//! Отдельно от движка: состояние переживает смену движка и одинаково нужно
//! настройкам, `tts` и GigaEdge.

use anyhow::{Context, Result};
use hound::WavReader;
use std::fs;
use std::path::Path;
use std::sync::RwLock;

static TTS_SPEED: RwLock<f32> = RwLock::new(1.0);

pub fn set_current_speed(speed: f32) {
    *TTS_SPEED.write().unwrap_or_else(|e| e.into_inner()) = speed.clamp(0.5, 1.5);
}

pub fn current_speed() -> f32 {
    *TTS_SPEED.read().unwrap_or_else(|e| e.into_inner())
}

pub const VOICE: &str = "jarvis";

pub fn read_wav_file(path: &Path) -> Result<WavReader<std::io::BufReader<fs::File>>> {
    WavReader::open(path).with_context(|| format!("Не открыть {:?}", path))
}
