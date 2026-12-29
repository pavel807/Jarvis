//! Временная проверка: горячая смена фразы-активации (как в приложении).
use jarvis_core::stt::Stt;
use jarvis_core::wake_ctc::{CtcConfig, CtcWakeEngine};
use std::sync::{Arc, Mutex};

fn wav16k(path: &str) -> Vec<f32> {
    let mut r = hound::WavReader::open(path).unwrap();
    let spec = r.spec();
    let raw: Vec<f32> = r
        .samples::<i32>()
        .map(|s| s.unwrap_or(0) as f32 / (1i32 << (spec.bits_per_sample - 1)) as f32)
        .collect();
    let mono: Vec<f32> = if spec.channels == 1 {
        raw
    } else {
        raw.chunks(spec.channels as usize)
            .map(|c| c.iter().sum::<f32>() / c.len() as f32)
            .collect()
    };
    jarvis_core::audio::resample_audio(&mono, spec.sample_rate as usize, 16_000)
}

#[test]
fn swap_phrase() {
    jarvis_core::init_tuning();
    // Пробник ручной: нужен настоящий голос и скачанная модель STT. Без
    // них проверять нечего — пропускаем громко, а не падаем на missing file.
    const RECORDING: &str = "/tmp/jarvis_real_0.wav";
    if !std::path::Path::new(RECORDING).exists() {
        eprintln!("⚠️ Пробник пропущен: нет записи {RECORDING}");
        return;
    }
    let audio = wav16k(RECORDING);
    let Ok(model) = Stt::load(&jarvis_core::paths::models_dir()) else {
        eprintln!("⚠️ Пробник пропущен: модель STT не скачана");
        return;
    };
    let stt = Arc::new(Mutex::new(model));
    let cfg = CtcConfig {
        threshold: -0.13,
        ..Default::default()
    };

    // Горячая замена, как в приложении: новый детектор + предзаполнение
    // окна хвостом pre-roll (1 с истории).
    let mut det2 = CtcWakeEngine::new(Arc::clone(&stt), "компьютер", cfg.clone());
    det2.prefill(&vec![0.0f32; 16_000]);
    let mut fired_new = false;
    let mut decodes = Vec::new();
    for c in audio.chunks(1365) {
        if det2.process(c).is_some() {
            fired_new = true;
        }
        if let Some(d) = det2.last_diag()
            && d.encoder_ran
        {
            decodes.push(format!(
                "rms {:.4} «{}» счёт {:?}",
                d.rms, d.decoded, d.score
            ));
        }
    }
    eprintln!("после горячей замены сработало: {fired_new}");
    for d in decodes.iter().take(20) {
        eprintln!("  {d}");
    }
    assert!(fired_new, "фраза должна сработать и после горячей замены");
}
