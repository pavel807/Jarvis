//! Диагностика TTS на этой машине: загружается ли OmniVoice (audio.cpp)
//! и синтезирует ли звук (RMS > 0 = не тишина). Модель и бинарник ищутся
//! в системной папке моделей, путь можно переопределить:
//! JARVIS_MODELS_DIR=/path/to/models. Запись кладётся в
//! /tmp/jarvis_tts_smoke.wav — можно послушать.
//! Запуск: cargo run -p jarvis-core --example tts_smoke

use anyhow::Result;
use jarvis_core::tts::SpeechEngine;
use std::sync::Arc;

fn main() -> Result<()> {
    jarvis_core::init_tuning();
    let started = std::time::Instant::now();
    let voice = std::env::var("JARVIS_SMOKE_VOICE").unwrap_or_else(|_| "jarvis".into());
    let engine: Arc<dyn SpeechEngine> = jarvis_core::tts::open_omnivoice_voice(&voice)?;
    println!("✅ OmniVoice готов за {:.1?}", started.elapsed());

    // Число шагов диффузии: в приложении берётся из настроек (12),
    // здесь — из переменной окружения для замеров.
    if let Ok(steps) = std::env::var("JARVIS_TTS_STEPS")
        && let Ok(steps) = steps.parse::<u32>()
    {
        engine.set_steps(Some(steps));
        println!("⚙️ шагов диффузии: {steps}");
    }

    let text = std::env::var("JARVIS_SMOKE_TEXT")
        .unwrap_or_else(|_| "Привет! Проверка синтеза речи на этой машине.".into());
    let started = std::time::Instant::now();
    let audio = engine.speak(&text, 1.0)?;
    let secs = audio.len() as f32 / engine.sample_rate() as f32;
    let rms = (audio.iter().map(|s| s * s).sum::<f32>() / audio.len() as f32).sqrt();
    println!(
        "✅ Синтез: {:.1} сек звука за {:.1?}, RMS {:.4}{}",
        secs,
        started.elapsed(),
        rms,
        if rms > 0.001 {
            ""
        } else {
            " ⚠️ тишина!"
        }
    );

    // Потоковый синтез (JARVIS_TTS_STREAM=1): замер времени до первого
    // блока и до конца, запись для сравнения с классическим путём.
    if std::env::var("JARVIS_TTS_STREAM")
        .map(|v| v != "0")
        .unwrap_or(false)
    {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let started = std::time::Instant::now();
        let mut blocks = 0usize;
        let mut total: Vec<f32> = Vec::new();
        let mut first_at = None;
        engine.speak_streaming(&text, 1.0, &cancel, &mut |block, last| {
            if first_at.is_none() {
                first_at = Some(started.elapsed());
            }
            blocks += 1;
            total.extend_from_slice(&block);
            if last {
                let secs = total.len() as f32 / engine.sample_rate() as f32;
                println!(
                    "✅ Стрим: первый блок через {:?}, блоков {}, {:.1} сек звука за {:?}",
                    first_at.unwrap(),
                    blocks,
                    secs,
                    started.elapsed()
                );
            }
        })?;
        let path = "/tmp/jarvis_tts_stream.wav";
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: engine.sample_rate(),
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec)?;
        for s in &total {
            writer.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
        }
        writer.finalize()?;
        println!("📂 Стрим-запись: {path}");
    }

    // Замер задержки: холодный/тёплый вызов и пофразовый синтез.
    // Именно от этого зависит, когда пользователь услышит первый звук.
    if std::env::var("JARVIS_TTS_BENCH")
        .map(|v| v != "0")
        .unwrap_or(false)
    {
        let long = "Привет. Это тестовая проверка скорости синтеза речи в длинном тексте. Второе предложение добавляет объём работы. Третье предложение — тоже. И ещё одно предложение в конце, чтобы текст был длиннее.";
        // 1) Три одинаковых вызова: первый — холодный (компиляция пайплайнов
        //    Metal и аллокации), дальше — тёплые.
        for i in 0..3 {
            let t0 = std::time::Instant::now();
            let audio = engine.speak(long, 1.0)?;
            let secs = audio.len() as f32 / engine.sample_rate() as f32;
            println!(
                "⏱ вызов #{i}: {:.1} с звука за {:?} (RTF {:.2})",
                secs,
                t0.elapsed(),
                t0.elapsed().as_secs_f32() / secs.max(0.001)
            );
        }
        // 2) Тот же текст по предложениям: сколько стоит вызов целиком и
        //    когда готов первый кусок.
        let sentences: Vec<&str> = long
            .split(|c| c == '.' || c == '!' || c == '?')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        let t0 = std::time::Instant::now();
        let mut first = None;
        let mut total_secs = 0.0f32;
        for (i, s) in sentences.iter().enumerate() {
            let t1 = std::time::Instant::now();
            let audio = engine.speak(s, 1.0)?;
            let secs = audio.len() as f32 / engine.sample_rate() as f32;
            total_secs += secs;
            if first.is_none() {
                first = Some(t1.elapsed());
            }
            println!(
                "   фраза {} ({:.1} с звука) — {:?}",
                i + 1,
                secs,
                t1.elapsed()
            );
        }
        println!(
            "⏱ пофразово: {:.1} с звука за {:?}, первый кусок через {:?}",
            total_secs,
            t0.elapsed(),
            first.unwrap_or_default()
        );

        // 3) Число шагов диффузии: скорость против разборчивости.
        //    Разборчивость проверяем РАСПОЗНАВАНИЕМ (GigaAM): что услышано
        //    — то и сказано. Меньше шагов — быстрее первый звук.
        let mut stt = jarvis_core::stt::Stt::load(&jarvis_core::paths::models_dir()).ok();
        let sentence = "Привет, это проверка скорости синтеза речи в движке Джарвис.";
        for steps in [32u32, 16, 12, 8] {
            engine.set_steps(Some(steps));
            let t0 = std::time::Instant::now();
            let audio = engine.speak(sentence, 1.0)?;
            let secs = audio.len() as f32 / engine.sample_rate() as f32;
            let heard = stt
                .as_mut()
                .map(|s| {
                    let mono16 = jarvis_core::audio::resample_audio(
                        &audio,
                        engine.sample_rate() as usize,
                        16_000,
                    );
                    s.transcribe(&mono16).unwrap_or_default()
                })
                .unwrap_or_default();
            println!(
                "⏱ шагов {steps}: {:.1} с звука за {:?} | ASR: «{heard}»",
                secs,
                t0.elapsed()
            );
        }
        engine.set_steps(None);
    }

    // Конверт речи: огибающая по 100-мс окнам — шум плоский, речь неровная.
    let win = engine.sample_rate() as usize / 10;
    let env: Vec<f32> = audio
        .chunks(win)
        .map(|c| (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt())
        .collect();
    println!(
        "🔇 Огибающая ({} окон по 100 мс): {:?}",
        env.len(),
        env.iter().map(|v| format!("{v:.2}")).collect::<Vec<_>>()
    );

    let path = "/tmp/jarvis_tts_smoke.wav";
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: engine.sample_rate(),
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for s in &audio {
        writer.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
    }
    writer.finalize()?;
    println!("📂 Запись: {path}");
    Ok(())
}
