//! Русский мужской голос GigaEdge через audio.cpp 0.9.9.
use super::tts_engine::SpeechEngine;
use anyhow::Result;
#[cfg(not(audiocpp_linked))]
use anyhow::bail;
pub const SAMPLE_RATE: u32 = 24_000;
#[cfg(audiocpp_linked)]
mod ffi;
#[cfg(audiocpp_linked)]
pub struct GigaEdgeEngine(std::sync::Mutex<ffi::AudioCppModel>);
#[cfg(audiocpp_linked)]
impl GigaEdgeEngine {
    pub fn load(_voice: &str) -> Result<Self> {
        use anyhow::Context;
        let path = crate::voice::model_fetch::gigaedge_model_path()
            .context("Установите GigaEdge TTS в настройках моделей")?;
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(4));
        let model = ffi::AudioCppModel::load(
            path.to_str().context("invalid TTS path")?,
            "cpu",
            i32::try_from(threads)?,
        )?;
        Ok(Self(std::sync::Mutex::new(model)))
    }
    fn session(&self) -> Result<std::sync::MutexGuard<'_, ffi::AudioCppModel>> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("GigaEdge session poisoned"))
    }
}
#[cfg(audiocpp_linked)]
impl SpeechEngine for GigaEdgeEngine {
    fn sample_rate(&self) -> u32 {
        SAMPLE_RATE
    }
    fn engine_name(&self) -> &'static str {
        "gigaedge_tts"
    }
    fn speak(&self, text: &str, speed: f32) -> Result<Vec<f32>> {
        self.session()?
            .synthesize(&ffi::SynthRequest { text, speed })
    }
    fn speak_with(&self, _voice: &str, text: &str, speed: f32) -> Result<Vec<f32>> {
        self.speak(text, speed)
    }
    fn speak_streaming(
        &self,
        text: &str,
        speed: f32,
        cancel: &std::sync::atomic::AtomicBool,
        emit: &mut dyn FnMut(Vec<f32>, bool),
    ) -> Result<()> {
        let mut session = self.session()?;
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(());
        }
        session.synthesize_streaming(&ffi::SynthRequest { text, speed }, cancel, emit)
    }
}
#[cfg(not(audiocpp_linked))]
mod stub {
    use super::*;

    /// Заглушка: сборка без библиотеки audio.cpp (нет готового ассета для
    /// платформы и не задан AUDIOCPP_LIB_DIR). Синтез недоступен, движок
    /// честно сообщает об этом, остальное приложение работает.
    pub struct GigaEdgeEngine;

    impl GigaEdgeEngine {
        pub fn load(_voice: &str) -> Result<Self> {
            bail!(
                "Библиотека audio.cpp не влинкована в эту сборку. \
                 Задай AUDIOCPP_LIB_DIR при сборке (см. tools/audiocpp/build_audiocpp.sh)"
            )
        }
    }

    impl SpeechEngine for GigaEdgeEngine {
        fn sample_rate(&self) -> u32 {
            SAMPLE_RATE
        }

        fn engine_name(&self) -> &'static str {
            "gigaedge_tts"
        }

        fn speak(&self, _text: &str, _speed: f32) -> Result<Vec<f32>> {
            bail!("Библиотека audio.cpp не влинкована — синтез недоступен")
        }

        fn speak_with(&self, _voice: &str, _text: &str, _speed: f32) -> Result<Vec<f32>> {
            bail!("Библиотека audio.cpp не влинкована — синтез недоступен")
        }
    }
}

#[cfg(not(audiocpp_linked))]
pub use stub::GigaEdgeEngine;
