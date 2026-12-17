//! Состояние синтеза речи: скорость, голос, число шагов диффузии.
//!
//! Отдельно от движка: состояние переживает смену движка и одинаково нужно
//! настройкам, `tts` и OmniVoice.

use anyhow::{Context, Result};
use hound::WavReader;
use std::fs;
use std::path::Path;
use std::sync::RwLock;
use std::sync::atomic::Ordering;

static TTS_SPEED: RwLock<f32> = RwLock::new(1.0);

pub fn set_current_speed(speed: f32) {
    *TTS_SPEED.write().unwrap_or_else(|e| e.into_inner()) = speed.clamp(0.5, 1.5);
}

pub fn current_speed() -> f32 {
    *TTS_SPEED.read().unwrap_or_else(|e| e.into_inner())
}

static TTS_VOICE: RwLock<String> = RwLock::new(String::new());

/// Голос Джарвиса — единственный, и он не переключается.
///
/// Это тембр ассистента, а не настройка: смена голоса в интерфейсе или в
/// settings.toml приводила к тому, что Джарвис начинал говорить чужим
/// голосом (в том числе «загруженным тобой», которого вовсе нет на диске).
/// Любой путь смены голоса сведён к одному значению.
pub const VOICE: &str = "jarvis";

pub fn set_current_voice(_voice: String) {
    *TTS_VOICE.write().unwrap_or_else(|e| e.into_inner()) = VOICE.to_string();
}

/// Число шагов диффузии OmniVoice: 0 — умолчание модели (32).
///
/// 20 шагов — баланс разборчивости и скорости: синтез заметно чётче, чем
/// на 12 шагах, но всё ещё быстрее полного качества. Меньше 8 — голос
/// начинает «заикаться», больше 32 — медленно и без выигрыша.
static TTS_STEPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Задать число шагов диффузии (0 — умолчание модели).
pub fn set_inference_steps(steps: u32) {
    TTS_STEPS.store(steps, Ordering::SeqCst);
}

/// Текущее число шагов диффузии (0 — умолчание модели).
pub fn current_inference_steps() -> u32 {
    TTS_STEPS.load(Ordering::SeqCst)
}

/// Открыть WAV на чтение (нужно и движку omnivoice).
pub fn read_wav_file(path: &Path) -> Result<WavReader<std::io::BufReader<fs::File>>> {
    WavReader::open(path).with_context(|| format!("Не открыть {:?}", path))
}
