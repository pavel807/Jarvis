//! Временная диагностика: фраза на разных темпах, окно за окном.
use jarvis_core::stt::Stt;
use jarvis_core::wake_ctc::{CtcConfig, CtcWakeEngine};
use std::sync::{Arc, Mutex};

fn main() -> anyhow::Result<()> {
    jarvis_core::init_tuning();
    let word = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "компьютер".into());
    let engine: Arc<dyn jarvis_core::tts::SpeechEngine> =
        jarvis_core::tts::open_gigaedge_voice("jarvis")?;
    let stt = Arc::new(Mutex::new(Stt::load(&jarvis_core::paths::models_dir())?));
    let cfg = CtcConfig {
        window_ms: 3000,
        ..Default::default()
    };

    for speed in [0.7f32, 0.8, 0.9, 1.0] {
        let audio = match engine.speak(&word, speed) {
            Ok(a) if !a.is_empty() => a,
            Ok(_) => {
                println!("\n=== темп {speed}: пустое аудио");
                continue;
            }
            Err(e) => {
                println!("\n=== темп {speed}: ошибка {e}");
                continue;
            }
        };
        let mono = jarvis_core::audio::resample_audio(
            &audio,
            jarvis_core::tts_gigaedge::SAMPLE_RATE as usize,
            16_000,
        );
        let mut stream = vec![0.0f32; 16_000];
        stream.extend_from_slice(&mono);
        stream.extend(std::iter::repeat_n(0.0f32, 32_000));
        let mut det = CtcWakeEngine::new(Arc::clone(&stt), &word, cfg.clone());
        let mut fired = false;
        let mut lines = Vec::new();
        for c in stream.chunks(1365) {
            if det.process(c).is_some() {
                fired = true;
            }
            if let Some(d) = det.last_diag()
                && d.encoder_ran
            {
                lines.push(format!(
                    "rms {:.4} «{}» счёт {:?} правок {:?} допустимо {}",
                    d.rms, d.decoded, d.score, d.edits, d.admissible
                ));
            }
        }
        println!(
            "\n=== темп {speed}: {} с, сработало: {fired}",
            mono.len() as f32 / 16_000.0
        );
        for l in lines.iter().take(12) {
            println!("   {l}");
        }
    }
    Ok(())
}
