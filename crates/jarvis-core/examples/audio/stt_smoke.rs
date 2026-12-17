//! Диагностика STT на этой машине: грузит GigaAM-v4 RNN-T и расшифровывает
//! wav-файлы (16 кГц mono или любой, который hound прочитает — приводится
//! к 16 кГц mono f32, как микрофонный поток).
//!
//! Запуск:
//!   cargo run -p jarvis-core --example stt_smoke -- файл.wav ...
//!   cargo run -p jarvis-core --example stt_smoke            # весь resources/tts_cache
//!
//! Печатает обе головы: e2e (рабочая, с пунктуацией) и raw (дословно,
//! для сравнения) — плюс время декода, чтобы видеть, успевает ли модель за
//! реальным временем.
//! Модель ищется в системной папке моделей (JARVIS_MODELS_DIR переопределяет).

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Прочитать wav любого формата и привести к моно 16 кГц f32.
fn read_wav_16k(path: &Path) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(path)
        .with_context(|| format!("не удалось открыть {}", path.display()))?;
    let spec = reader.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().map(|s| s.unwrap_or(0.0)).collect(),
        hound::SampleFormat::Int => reader
            .samples::<i32>()
            .map(|s| s.unwrap_or(0) as f32 / (1i32 << (spec.bits_per_sample - 1)) as f32)
            .collect(),
    };
    let mono: Vec<f32> = if spec.channels == 1 {
        raw
    } else {
        raw.chunks(spec.channels as usize)
            .map(|c| c.iter().sum::<f32>() / spec.channels as f32)
            .collect()
    };
    Ok(jarvis_core::audio::resample_audio(
        &mono,
        spec.sample_rate as usize,
        16_000,
    ))
}

/// Собрать список wav-файлов: аргументы командной строки или каталог кэша.
fn inputs() -> Result<Vec<PathBuf>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        return Ok(args.into_iter().map(PathBuf::from).collect());
    }
    let dir = jarvis_core::paths::resources_dir().join("tts_cache");
    let mut out: Vec<PathBuf> = std::fs::read_dir(&dir)
        .with_context(|| format!("не открыть {}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")))
        .collect();
    out.sort();
    Ok(out)
}

fn main() -> Result<()> {
    jarvis_core::init_tuning();
    let files = inputs()?;
    if files.is_empty() {
        println!("Нет wav-файлов для расшифровки");
        return Ok(());
    }
    let started = std::time::Instant::now();
    let mut stt = jarvis_core::stt::Stt::load(&jarvis_core::paths::models_dir())?;
    println!(
        "✅ GigaAM-v4 (audio.cpp) загружен за {:.1?}",
        started.elapsed()
    );

    let mut total_audio = 0.0f32;
    let mut total_time = 0.0f32;
    for path in &files {
        let audio = read_wav_16k(path)?;
        let secs = audio.len() as f32 / 16_000.0;
        let t0 = std::time::Instant::now();
        let raw = stt.transcribe_raw(&audio)?;
        let raw_ms = t0.elapsed().as_secs_f32() * 1000.0;
        let t1 = std::time::Instant::now();
        let e2e = stt.transcribe(&audio)?;
        let e2e_ms = t1.elapsed().as_secs_f32() * 1000.0;
        total_audio += secs;
        total_time += (raw_ms + e2e_ms) / 1000.0;
        println!(
            "🎙 {} ({secs:.2} с, raw {raw_ms:.0} мс, e2e {e2e_ms:.0} мс)\n     raw: «{raw}»\n     e2e: «{e2e}»",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
    }
    println!(
        "\n⏱ всего {:.1} с звука за {:.1} с ({:.1}x реального времени)",
        total_audio,
        total_time,
        total_audio / total_time.max(1e-6)
    );
    Ok(())
}
