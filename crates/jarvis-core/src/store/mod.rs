//! Локальные данные и действия: база приложений, команды, события, темы,
//! калькулятор, шутки и открытие ссылок.

pub mod calc;
pub mod commands;
pub mod db;
pub use crate::foundation::events;
pub mod jokes;
pub mod open_actions;
pub mod topic;

pub mod choice;
pub mod memory;
