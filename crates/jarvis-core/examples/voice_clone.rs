//! Клонирование голоса для OmniVoice: опорная запись → voice-ref WAV
//! (моно, 24 кГц, ≤30 с) → `voices/<имя>.wav` в каталоге модели.
//!
//! Запуск: cargo run -p jarvis-core --example voice_clone -- <запись.wav> <имя>
//! Вход — WAV (любая частота и каналы) или MP3. Достаточно 5–30 секунд
//! чистой речи одного диктора: слишком короткая запись даст расплывчатый
//! тембр, слишком длинная обрезается до 30 с.

use anyhow::{Context, Result, bail};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let wav = args
        .next()
        .context("Укажи путь к опорной записи (WAV/MP3)")?;
    let name = args.next().unwrap_or_else(|| "jarvis".to_string());
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        bail!("Имя голоса — простое слово без разделителей пути");
    }

    jarvis_core::init_tuning();
    // Клонирование в новом движке — простая конвертация в voice-ref:
    // декод → моно 24 кГц → WAV в voices/. Ни эмбеддингов, ни энкодера.
    jarvis_core::tts::clone_voice_from_file(std::path::Path::new(&wav), &name)
        .with_context(|| format!("Не клонировать голос из {wav:?}"))?;

    let dir = jarvis_core::model_fetch::omnivoice_voices_dir();
    println!(
        "✅ Голос «{name}» → {}",
        dir.join(format!("{name}.wav")).display()
    );
    println!(
        "   Голос появится в настройках после перезагрузки TTS (переключи движок или перезапусти)."
    );
    Ok(())
}
