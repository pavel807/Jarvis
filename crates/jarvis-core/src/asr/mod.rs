//! ASR: GigaAM-v4 через audio.cpp (C API).
//!
//! Модель — GigaAM-v4 RNN-T (ai-sage/GigaAM-v4, MIT): Zapformer-энкодер и
//! две RNN-T-головы (e2e — форматированный текст, рабочая; raw — дословный,
//! только для диагностики) в одном GGUF-пакете. Декодирование офлайн,
//! движок — библиотека audio.cpp, линкованная в процесс (см. build.rs).
//!
//! Состав:
//! - [`audiocpp`] — офлайн-сессия ASR: реестр → модель → сессия (голова
//!   raw/e2e) → запрос с аудио → текст.

pub mod audiocpp;
pub mod gguf_convert;
pub mod stream_worker;
