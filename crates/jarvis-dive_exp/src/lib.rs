//! Jarvis Dive. The native drive module is available without a model.
//! The freefall feature adds the existing planner, review panel, and simulation tools.

#![cfg_attr(not(feature = "freefall"), allow(dead_code, unreachable_pub))]
#![deny(unsafe_code, unsafe_op_in_unsafe_fn)]
pub mod drive;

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
pub mod providers;
#[cfg(feature = "freefall")]
pub mod redact;
#[cfg(feature = "freefall")]
pub mod safety;
#[cfg(feature = "freefall")]
pub mod tasks;
#[cfg(feature = "freefall")]
pub mod types;
#[cfg(feature = "freefall")]
pub mod ui;

/// Версия крейта.
/// Ре-экспорт старых имён плоских draw/elements/svg (переехали в ui::) для совместимости путей `crate::draw`/`crate::elements`/`crate::svg`.
#[cfg(feature = "freefall")]
pub use ui::{draw, elements, svg, telemetry};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Экспериментальная фича: включена ли Freefall-функциональность.
#[cfg(feature = "freefall")]
pub const ENABLED: bool = true;
#[cfg(not(feature = "freefall"))]
pub const ENABLED: bool = false;

#[cfg(feature="freefall")]
pub mod review;
