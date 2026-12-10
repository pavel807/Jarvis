//! Проверка потокового распознавания GigaAM-v4 (audio.cpp 0.9.8).
//!
//! Стриминг появился в 0.9.8: сессия с mode "streaming" режет аудио на
//! чанки по future_context_ms (160/320/640 мс) и декодирует чанк, как
//! только его аудио дошло. Офлайн-путь ждёт конца записи.
//!
//! Запуск:
//!   cargo run -p jarvis-core --example gigaam_stream -- файл.wav ...
//!
//! Печатает офлайн-текст и потоковый для каждого контекста (160/320/640 мс),
//! плюс время: стриминг должен быть заметно быстрее офлайна на длинной
//! записи — он не ждёт конца.
//!
//! Модель ищется в системной папке моделей (JARVIS_MODELS_DIR переопределяет).

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Контексты стриминга: сколько будущего аудио ждёт модель перед разбором чанка.
const CONTEXTS_MS: &[u32] = &[160, 320, 640];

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

/// Файлы из аргументов или все wav из каталога кэша озвучки.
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

    for path in &files {
        let audio = read_wav_16k(path)?;
        let secs = audio.len() as f32 / 16_000.0;
        let name = path.file_name().unwrap_or_default().to_string_lossy();

        let t0 = std::time::Instant::now();
        let offline = stt.transcribe(&audio)?;
        let offline_ms = t0.elapsed().as_secs_f32() * 1000.0;
        println!("🎙 {name} ({secs:.2} с)");
        println!("   офлайн ({offline_ms:.0} мс): «{offline}»");

        for &ctx in CONTEXTS_MS {
            let t = std::time::Instant::now();
            let streamed = stt.transcribe_streaming(&audio, ctx)?;
            let ms = t.elapsed().as_secs_f32() * 1000.0;
            println!("   стрим {ctx} мс ({ms:.0} мс): «{streamed}»");
        }
    }
    Ok(())
}
