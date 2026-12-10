//! Живое потоковое распознавание: так работает движок во время речи.
//!
//! Проба повторяет путь движка: сессия открыта, аудио уходит чанками по
//! 85 мс (как приходит из микрофона), промежуточный текст печатается по
//! ходу, в конце — итог фразы.
//!
//! Запуск:
//!   cargo run -p jarvis-core --example gigaam_live -- файл.wav ...
//!
//! Для сравнения печатается и офлайн-текст: он эталон, от которого
//! отступает поток.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Размер чанка микрофона: примерно столько же, сколько приходит в движок.
const CHUNK_MS: usize = 85;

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

/// Файлы из аргументов или все wav из каталога ресурсов.
fn inputs() -> Result<Vec<PathBuf>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        return Ok(args.into_iter().map(PathBuf::from).collect());
    }
    // Образцы лежат в репозитории: пример запускают из каталога крейта,
    // поэтому путь строим от него вверх.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/audio");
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

    let started = Instant::now();
    let mut stt = jarvis_core::stt::Stt::load(&jarvis_core::paths::models_dir())?;
    println!("✅ GigaAM-v4 загружен за {:.1?}", started.elapsed());

    // Контекст по умолчанию — как в апстриме: 640 мс.
    let ctx: u32 = std::env::var("JARVIS_ASR_STREAM_CONTEXT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(640);
    let mut stream = stt.open_stream(ctx)?;
    println!("🔌 Живая сессия открыта (контекст {ctx} мс)");

    let chunk = CHUNK_MS * 16;
    for path in &files {
        let audio = read_wav_16k(path)?;
        let secs = audio.len() as f32 / 16_000.0;
        let name = path.file_name().unwrap_or_default().to_string_lossy();

        let t0 = Instant::now();
        let offline = stt.transcribe(&audio)?;
        let offline_ms = t0.elapsed().as_secs_f32() * 1000.0;
        println!("🎙 {name} ({secs:.2} с)");
        println!("   офлайн ({offline_ms:.0} мс): «{offline}»");

        // Живой проход: ровно как в движке.
        stream.start()?;
        let t1 = Instant::now();
        let mut last = String::new();
        let mut parts = 0usize;
        for block in audio.chunks(chunk) {
            if let Some(text) = stream.push(block)? {
                if text != last {
                    parts += 1;
                    let at = t1.elapsed().as_secs_f32() * 1000.0;
                    println!("   [{at:>6.0} мс] частичный: «{text}»");
                    last = text.clone();
                }
            }
        }
        let final_text = stream.finish()?;
        let live_ms = t1.elapsed().as_secs_f32() * 1000.0;
        println!(
            "   итог ({live_ms:.0} мс, обновлений {parts}): «{final_text}»"
        );
        if final_text.trim() == offline.trim() {
            println!("   ✅ совпадает с офлайном");
        } else {
            println!("   ⚠️ отличается от офлайна");
        }
    }
    Ok(())
}
