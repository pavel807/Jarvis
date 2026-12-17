//! Самопроверка wake-детектора на записях из train-каталога: каждая запись
//! прогоняется через боевой CTC-детектор, печатается счёт и декод.
//!
//! Запуск: cargo run -p jarvis-core --example wake_check

use anyhow::{Context, Result};

fn main() -> Result<()> {
    jarvis_core::init_tuning();
    let stt = std::sync::Arc::new(std::sync::Mutex::new(jarvis_core::stt::Stt::load(
        &jarvis_core::paths::models_dir(),
    )?));
    let (word, window_ms, ctc_threshold) =
        jarvis_core::settings::Settings::load(&jarvis_core::paths::settings_file())
            .map(|s| (s.wake_word, s.wake_window_ms, s.wake_ctc_threshold))
            .unwrap_or_else(|_| ("эй джарвис".to_string(), 2000, -0.5));
    let mut det = jarvis_core::wake::create_engine(&stt, &word, ctc_threshold, window_ms)?;
    println!("✅ Движок wake word создан (слово «{word}»)");

    // Записи из train-каталога: позитивы должны давать счёт выше порога.
    let (train_dir, _) = jarvis_core::wake_train::sample_dirs();
    if !train_dir.exists() {
        println!(
            "ℹ️ Записей для самопроверки нет ({}) — запиши сэмплы в приложении",
            train_dir.display()
        );
        return Ok(());
    }
    let read_window = |path: &std::path::Path| -> Result<Vec<f32>> {
        let mut reader = hound::WavReader::open(path)?;
        let spec = reader.spec();
        let raw: Vec<f32> = reader
            .samples::<i32>()
            .map(|s| s.unwrap() as f32 / (1 << (spec.bits_per_sample - 1)) as f32)
            .collect();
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
    };

    for entry in std::fs::read_dir(&train_dir)?.flatten() {
        let path = entry.path();
        if path
            .extension()
            .is_none_or(|e| !e.eq_ignore_ascii_case("wav"))
        {
            continue;
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let label = jarvis_core::tts::label_of_sample(&name);
        let audio = read_window(&path).with_context(|| name.clone())?;
        let hit = det.process_16k(&audio);
        let score = det.last_score().unwrap_or(f32::NEG_INFINITY);
        match hit {
            Some(h) => println!(
                "   [{label}] {name}: СРАБОТАЛ (счёт {score:.3}, «{}»)",
                h.name
            ),
            None => println!("   [{label}] {name}: мимо (счёт {score:.3})"),
        }
        det.reset();
    }
    Ok(())
}
