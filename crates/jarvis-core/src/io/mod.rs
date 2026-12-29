//! Ввод-вывод и локальное состояние: пути, настройки, планировщик, задачи,
//! таймеры, разбор запроса и выполнение команд оболочки.

pub use crate::paths;
pub mod prompt_budget;
pub mod provision;
pub use crate::net::request;
pub mod request_types;
pub mod schedule;
pub mod settings;
pub mod shell;
pub mod site_cache;
pub mod tasks;
pub mod timers;
