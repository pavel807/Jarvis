//! ASR: GigaAM-v4 через audio.cpp (C API).
//!
//! Модель — GigaAM-v4 RNN-T (ai-sage/GigaAM-v4, MIT): Zapformer-энкодер и
//! две RNN-T-головы (e2e — форматированный текст, рабочая; raw — дословный,
//! только для диагностики) в одном GGUF-пакете. Декодирование офлайн,
//! движок — библиотека audio.cpp, линкованная в процесс (см. build.rs).
//!
//! Состав:
//! - [`audiocpp`] — офлайн-сессия ASR: реестр → модель → сессия (голова
//!   raw/e2e) → запрос с аудио → текст;
//! - [`stream_worker`] — потоковое распознавание в отдельном потоке;
//! - [`stt`] — фасад [`stt::Stt`] для движка;
//! - [`gguf_convert`] — конвертация чекпоинта GigaAM-v4 в GGUF;
//! - [`audiocpp_ffi`] — FFI-привязки к C API audio.cpp (когда библиотека
//!   прилинкована);
//! - [`audiocpp_log`] — тихий приём логов audio.cpp.

pub mod audiocpp;
#[cfg(audiocpp_linked)]
pub mod audiocpp_ffi;
pub mod audiocpp_log;
pub mod gguf_convert;
pub mod model_fetch;
pub mod stream_worker;
pub mod stt;
pub mod voice;
