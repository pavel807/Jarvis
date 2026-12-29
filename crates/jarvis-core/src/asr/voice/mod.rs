//! Голосовой контур: wake-слово, захват микрофона, загрузка моделей и
//! мобильный движок iOS.

pub mod mic_access;
pub use crate::asr::model_fetch;
#[cfg(target_os = "ios")]
pub use crate::workflow::mobile;
#[cfg(not(target_os = "ios"))]
pub mod wake;
#[cfg(not(target_os = "ios"))]
pub mod wake_ctc;
pub mod wake_train;
#[cfg(not(target_os = "ios"))]
pub mod wake_worker;
