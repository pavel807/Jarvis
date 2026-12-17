//! Контракт движка синтеза речи.
//!
//! Живёт отдельно от реализации и от состояния: OmniVoice подставляет себя
//! в плеер, и плеер не должен знать, чей это движок.

use crate::audio::tts_state::set_inference_steps;
use anyhow::Result;
use std::sync::atomic::AtomicBool;

/// Движок синтеза речи. Сигнатуры не привязаны к конкретному движку:
/// плеер в этом файле работает с любым `Arc<dyn SpeechEngine>`.
pub trait SpeechEngine: Send + Sync {
    /// Частота дискретизации, на которой движок отдаёт сэмплы.
    fn sample_rate(&self) -> u32;

    /// Синтез голосом по умолчанию.
    fn speak(&self, text: &str, speed: f32) -> Result<Vec<f32>>;

    /// Синтез указанным голосом.
    fn speak_with(&self, voice: &str, text: &str, speed: f32) -> Result<Vec<f32>>;

    /// Имя движка (в логи и метки).
    fn engine_name(&self) -> &'static str;

    /// Число шагов диффузии: None — умолчание модели (32 шага). Меньше
    /// шагов — быстрее синтез (и раньше первый звук), но грубее голос.
    /// Движки без такой настройки значение игнорируют.
    fn set_steps(&self, steps: Option<u32>) {
        set_inference_steps(steps.unwrap_or(0));
    }

    /// Прогрев движка (компиляция пайплайнов, первые аллокации): вызывается
    /// сразу после загрузки, чтобы первый боевой ответ не ждал этого.
    fn warm_up(&self) {}

    /// Потоковая озвучка: блоки аудио с флагом последнего. Дефолт —
    /// синтез целиком одним блоком.
    fn speak_streaming(
        &self,
        text: &str,
        speed: f32,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(Vec<f32>, bool),
    ) -> Result<()> {
        let _cancel = cancel;
        let audio = self.speak(text, speed)?;
        if !audio.is_empty() {
            emit(audio, true);
        }
        Ok(())
    }
}
