//! Захват экрана.
//!
//! Заглушка: реальная реализация использует `jarvis-core` / платформенный
//! слой (macOS — CGDisplayStream, Windows — IDXGIOutputDuplication).

pub mod screen;

pub use screen::{FrameSource, LiveSource, capture_frame};
