//! Freefall: open-source, model-agnostic voice-and-screen computer-use agent.
//!
//! Экспериментальный крейт для Jarvis_GPUI. Работает **только** с локальными
//! моделями, подключёнными в `jarvis-core` (burn / uzu / api) — без URL,
//! Ollama и внешних провайдеров.
//!
//! Включается фичей `freefall`:
//! ```toml
//! [features]
//! freefall = ["dep:jarvis-core", "dep:serde_json", "dep:tokio"]
//! ```
//!
//! Архитектура повторяет Python-Freefall:
//! - [`types`] — общие типы (Message, Frame, Command, …)
//! - [`commands`] — грамматика строк-команд и парсер
//! - [`brain`] — планировщик (цикл, промпт, стриминг)
//! - [`act`] — исполнение действий (события, фокус, маппинг)
//! - [`capture`] — захват экрана
//! - [`decide`] — решающее устройство (decider)
//! - [`providers`] — провайдеры моделей (обёртка над `jarvis-core::llm`)
//! - [`safety`] — предохранительный шлюз (gate, killswitch)
//! - [`tasks`] — хранилище задач
//! - [`draw`] — рисование на оверлее
//! - [`svg`] — кастомные SVG-иконки

#![cfg_attr(not(feature = "freefall"), allow(dead_code, unreachable_pub))]
#![deny(unsafe_code)]

#[cfg(feature = "freefall")]
pub mod act;
#[cfg(feature = "freefall")]
pub mod brain;
#[cfg(feature = "freefall")]
pub mod capture;
#[cfg(feature = "freefall")]
pub mod clock;
#[cfg(feature = "freefall")]
pub mod commands;
#[cfg(feature = "freefall")]
pub mod config;
#[cfg(feature = "freefall")]
pub mod decide;
#[cfg(feature = "freefall")]
pub mod ui;
#[cfg(feature = "freefall")]
pub mod providers;
#[cfg(feature = "freefall")]
pub mod redact;
#[cfg(feature = "freefall")]
pub mod safety;
#[cfg(feature = "freefall")]
pub mod tasks;
#[cfg(feature = "freefall")]
#[cfg(feature = "freefall")]
pub mod types;

/// Версия крейта.
/// Ре-экспорт старых имён плоских draw/elements/svg (переехали в ui::) для совместимости путей `crate::draw`/`crate::elements`/`crate::svg`.
#[cfg(feature = "freefall")]
pub use ui::{draw, elements, svg, telemetry};

pub const VERSION: &str = "0.2.0";

/// Экспериментальная фича: включена ли Freefall-функциональность.
#[cfg(feature = "freefall")]
pub const ENABLED: bool = true;
#[cfg(not(feature = "freefall"))]
pub const ENABLED: bool = false;