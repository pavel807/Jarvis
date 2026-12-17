//! Голосовой контур: wake-слово, захват микрофона, загрузка моделей и
//! мобильный движок iOS.

pub mod mic_access;
#[cfg(target_os = "ios")]
pub mod mobile;
pub mod model_fetch;
#[cfg(not(target_os = "ios"))]
pub mod wake;
#[cfg(not(target_os = "ios"))]
pub mod wake_ctc;
pub mod wake_train;
#[cfg(not(target_os = "ios"))]
pub mod wake_worker;
