//! Проба детектора активационной фразы на реальном аудио и на синтезе.
//!
//! Детектор работает по эмиссиям GigaAM-v4 RNN-T: окно следует за речью,
//! фраза ищется нечётким выравниванием в тексте декода. Пример печатает
//! по каждой записи: что услышала модель, счёт совпадения, сработало ли и
//! **через сколько миллисекунд после конца фразы** — это и есть «мгновенно».
//!
//! Использование:
//!   cargo run -p jarvis-core --example wake_ctc_probe -- "эй джарвис" a.wav b.wav
//!   ... --synth      прогнать синтез фразы разными темпами (любой тон/интонация)
//!   ... --noise      негативы: тишина, белый шум, бытовой гул
//!
//! Записи подаются так же, как с микрофона: тишина вокруг, куски по ~85 мс.

use anyhow::{Context, Result};
use jarvis_core::wake_ctc::{CtcConfig, CtcWakeEngine};
use std::sync::{Arc, Mutex};

/// Прочитать WAV и привести к 16 кГц mono.
fn read_mono(path: &std::path::Path) -> Result<Vec<f32>> {
    let mut reader =
        hound::WavReader::open(path).with_context(|| format!("открыть {}", path.display()))?;
    let spec = reader.spec();
    let raw: Vec<f32> = reader
        .samples::<i32>()
        .map(|s| s.unwrap_or(0) as f32 / (1 << (spec.bits_per_sample - 1)) as f32)
        .collect();
    let mono: Vec<f32> = if spec.channels == 1 {
        raw
    } else {
        raw.chunks(spec.channels as usize)
            .map(|c| c.iter().sum::<f32>() / c.len() as f32)
            .collect()
    };
    Ok(jarvis_core::audio::resample_audio(
        &mono,
        spec.sample_rate as usize,
        16_000,
    ))
}

/// Результат прогона одной записи через боевой детектор.
struct Probe {
    /// Сработало ли.
    fired: bool,
    /// Время срабатывания в аудио-секундах от начала потока.
    fired_at: Option<f32>,
    /// Лучший счёт совпадения за прогон.
    best_score: Option<f32>,
    /// Что услышала модель в лучшем окне.
    decoded: String,
    /// Ошибка окна, если была.
    error: Option<String>,
}

/// Прогнать запись через детектор: тишина 1 с, запись, тишина 2 с.
fn probe(
    stt: &Arc<Mutex<jarvis_core::stt::Stt>>,
    word: &str,
    samples: &[f32],
    config: &CtcConfig,
) -> Probe {
    let mut det = CtcWakeEngine::new(Arc::clone(stt), word, config.clone());
    let mut stream = vec![0.0f32; 16_000];
    stream.extend_from_slice(samples);
    stream.extend(std::iter::repeat_n(0.0f32, 32_000));

    let mut fired = false;
    let mut fired_at = None;
    let mut best_score: Option<f32> = None;
    let mut decoded = String::new();
    let mut error: Option<String> = None;
    // Куски по 85 мс — как буфер микрофона.
    let mut consumed = 0usize;
    for chunk in stream.chunks(1360) {
        consumed += chunk.len();
        let at = det.process(chunk);
        if at.is_some() && !fired {
            fired = true;
            fired_at = Some(consumed as f32 / 16_000.0);
        }
        if let Some(diag) = det.last_diag() {
            if let Some(err) = &diag.error {
                error = Some(err.clone());
            }
            if diag.encoder_ran {
                // Текст берём из окна с ЛУЧШИМ счётом: последнее окно после
                // фразы обычно пустое («с», «да» — шум на тишине).
                if let Some(score) = diag.score
                    && best_score.is_none_or(|b| score > b)
                {
                    best_score = Some(score);
                    decoded = diag.decoded.clone();
                }
            }
        }
    }
    Probe {
        fired,
        fired_at,
        best_score,
        decoded,
        error,
    }
}

/// Синтез фразы разными темпами — проверка «любой интонации и тона».
fn synth_cases(word: &str) -> Result<Vec<(String, Vec<f32>)>> {
    let engine: Arc<dyn jarvis_core::tts::SpeechEngine> =
        jarvis_core::tts::open_omnivoice_voice("jarvis")?;
    let mut out = Vec::new();
    for speed in [0.85f32, 0.95, 1.0, 1.05, 1.2] {
        let Ok(audio) = engine.speak(word, speed) else {
            continue;
        };
        let mono = jarvis_core::audio::resample_audio(
            &audio,
            jarvis_core::tts_omnivoice::SAMPLE_RATE as usize,
            16_000,
        );
        out.push((format!("синтез, темп {speed}"), mono));
    }
    Ok(out)
}

/// Изменить темп и тон пере-sampling'ом (линейная интерполяция):
/// растяжение аудио замедляет речь и понижает тон, сжатие — наоборот.
/// Для проверки «любого тона» это самый близкий к реальности вариант.
fn resample(samples: &[f32], factor: f32) -> Vec<f32> {
    if factor <= 0.0 || samples.is_empty() {
        return samples.to_vec();
    }
    let out_len = (samples.len() as f32 / factor) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f32 * factor;
        let i0 = pos.floor() as usize;
        let i1 = (i0 + 1).min(samples.len() - 1);
        let f = pos - i0 as f32;
        out.push(samples[i0] * (1.0 - f) + samples[i1] * f);
    }
    out
}

/// Стресс-варианты речи: тихая, с шумом, с другим тоном и темпом.
fn stress_cases(samples: &[f32]) -> Vec<(String, Vec<f32>)> {
    let mut out = Vec::new();
    // Тихая речь: модель обучена на RMS ~0.09, поэтому поднимаем уровень
    // нормализацией окна — проверяем, что это работает.
    out.push((
        "тихо (×0.08)".to_string(),
        resample(samples, 1.0).iter().map(|s| s * 0.08).collect(),
    ));
    // Речь на фоне шума.
    let rms = (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut noisy = samples.to_vec();
    for s in noisy.iter_mut() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let n = (seed % 20_000) as f32 / 20_000.0 - 0.5;
        *s += n * rms * 0.2; // шум на 20 дБ ниже речи
    }
    out.push(("шум −20 дБ".to_string(), noisy));
    // Другие тембр и темп.
    out.push((
        "тон ниже, темп ниже (×1.15)".to_string(),
        resample(samples, 1.15),
    ));
    out.push((
        "тон выше, темп выше (×0.87)".to_string(),
        resample(samples, 0.87),
    ));
    out
}

/// Шумовые негативы: тишина, белый шум, бытовой гул.
fn noise_cases() -> Vec<(String, Vec<f32>)> {
    let n = 16_000 * 2;
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 20_000) as f32 / 20_000.0 - 0.5
    };
    vec![
        ("тишина".to_string(), vec![0.0f32; n]),
        ("белый шум".to_string(), (0..n).map(|_| rnd()).collect()),
        (
            "бытовой гул".to_string(),
            (0..n)
                .map(|i| 0.03 * ((i as f32 * 0.037).sin() + (i as f32 * 0.011).cos()))
                .collect(),
        ),
    ]
}

fn main() -> Result<()> {
    jarvis_core::init_tuning();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let word = args
        .iter()
        .find(|a| !a.starts_with("--") && !a.ends_with(".wav"))
        .cloned()
        .unwrap_or_else(|| "джарвис".to_string());
    let files: Vec<String> = args
        .iter()
        .filter(|a| a.ends_with(".wav"))
        .cloned()
        .collect();
    let want_synth = args.iter().any(|a| a == "--synth");
    let want_noise = args.iter().any(|a| a == "--noise");
    let want_stress = args.iter().any(|a| a == "--stress");

    let stt = Arc::new(Mutex::new(jarvis_core::stt::Stt::load(
        &jarvis_core::paths::models_dir(),
    )?));
    let config = CtcConfig::default();

    println!("🎯 фраза «{word}»");
    println!(
        "   пороги: уверенное {}/обычное {}, окно ≤ {} мс, шаг {} мс",
        config.strong_threshold, config.threshold, config.window_ms, config.hop_ms
    );

    let report = |name: &str, samples: &[f32], stt: &Arc<Mutex<jarvis_core::stt::Stt>>| {
        let p = probe(stt, &word, samples, &config);
        let score = p
            .best_score
            .map(|s| format!("{s:.3}"))
            .unwrap_or_else(|| "—".to_string());
        // Фраза в потоке идёт после 1 с тишины: отклик — от её конца.
        let dur = samples.len() as f32 / 16_000.0;
        let latency = p
            .fired_at
            .map(|at| format!("{:+.0} мс", (at - (1.0 + dur)) * 1000.0))
            .unwrap_or_else(|| "—".to_string());
        println!(
            "   {:<28} сработало: {:<5} счёт {score:>6} отклик {latency:>9} декод «{}»{}",
            name,
            if p.fired { "ДА" } else { "нет" },
            p.decoded,
            p.error
                .as_ref()
                .map(|e| format!(" [ошибка: {e}]"))
                .unwrap_or_default()
        );
        p.fired
    };

    let mut fired_total = 0usize;
    let mut total = 0usize;

    for f in &files {
        let samples = read_mono(std::path::Path::new(f))?;
        let dur = samples.len() as f32 / 16_000.0;
        total += 1;
        if report(&format!("{} ({dur:.2} с)", f), &samples, &stt) {
            fired_total += 1;
        }
    }

    if want_synth {
        for (name, samples) in synth_cases(&word)? {
            total += 1;
            if report(&name, &samples, &stt) {
                fired_total += 1;
            }
        }
    }

    if want_stress {
        for (name, samples) in synth_cases(&word)? {
            for (sname, stressed) in stress_cases(&samples) {
                total += 1;
                if report(&format!("{name} / {sname}"), &stressed, &stt) {
                    fired_total += 1;
                }
            }
        }
    }

    if want_noise {
        for (name, samples) in noise_cases() {
            total += 1;
            if report(&name, &samples, &stt) {
                fired_total += 1;
            }
        }
    }

    println!("\n🎚 итог: сработало {fired_total}/{total}");
    Ok(())
}
