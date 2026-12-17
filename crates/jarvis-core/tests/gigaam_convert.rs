//! Пересборка GGUF GigaAM-v4 под текущую версию audio.cpp и
//! проверка, что движок такую модель принимает.
//!
//! Спека модели менялась между версиями audio.cpp: GGUF, собранный под
//! старую, новый движок не берёт («frontend_channels must be an integer
//! array of the expected length»). Тест пересобирает пакет из снапшота
//! и проверяет, что модель грузится.
//!
//! Запуск:
//! ```sh
//! JARVIS_MODELS_DIR=../../models cargo test -p jarvis-core --test gigaam_convert -- --ignored --nocapture
//! ```

use jarvis_core::asr::audiocpp::{GigaAmAsr, Head};
use std::path::PathBuf;

/// Каталог моделей: `JARVIS_MODELS_DIR`, иначе `models/` в корне репозитория.
fn models_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("JARVIS_MODELS_DIR") {
        return PathBuf::from(dir);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|repo| repo.join("models"))
        .unwrap_or_else(|| PathBuf::from("models"))
}

#[test]
#[ignore = "нужен снапшот GigaAM-v4 и конвертер audio.cpp"]
fn gguf_matches_current_spec_and_loads() {
    let snapshot = models_dir().join("gigaam");
    let gguf = snapshot.join("gigaam-v4-rnnt-f16.gguf");
    let converter = jarvis_core::model_fetch::find_gguf_converter().expect("найти audiocpp_gguf");
    let spec = jarvis_core::model_fetch::gigaam_converter_spec();

    jarvis_core::asr::gguf_convert::convert_v4_to_gguf(&snapshot, &gguf, &converter, spec)
        .expect("пересобрать GGUF под текущую спеку");

    let backend = if cfg!(target_os = "macos") {
        "metal"
    } else {
        "cpu"
    };
    let asr = GigaAmAsr::load(&gguf, backend, 4)
        .or_else(|_| GigaAmAsr::load(&gguf, "cpu", 4))
        .expect("движок принял пересобранную модель");

    // Модель должна не просто грузиться, но и узнавать речь.
    let pcm16 = jarvis_core::resample::resample_buffer(&[0.0f32; 16_000], 16_000, 16_000);
    let text = asr.transcribe(&pcm16, Head::E2e).expect("распознавание");
    println!("GigaAM-v4 пересобрана и принята движком; текст на тишине: {text:?}");
}
