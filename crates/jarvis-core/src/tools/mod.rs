//! Инструменты для LLM: shell, приложения, файлы, система, таймеры.
//! Модель сама решает что вызвать, движок выполняет и озвучивает результат.
//!
//! Поддерживаются macOS, Linux и Windows. Каждая команда имеет ветку
//! под конкретную ОС через cfg. Опасные команды блокируются на уровне
//! парсера и чёрного списка подстрок.

pub use crate::io::shell::{cwd, expand_path, resolve_path, resolve_path_from, set_cwd};
pub use crate::net::permissions::{
    scripting_allowed, set_scripting_allowed, set_shell_allowed, shell_allowed,
};
pub use crate::platform::PlaybackGoal;
pub use crate::tools::tool_call::{ToolCall, ToolOutcome, ToolParse};

/// Возвращает имя ОС для использования в системном промпте.
pub fn os_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else {
        "Unknown"
    }
}

/// macOS: часть инструментов опирается на AppleScript, osascript и open -a.
/// Нужно, чтобы промпт не обещал модели того, чего в этой сборке нет.
pub const fn is_macos() -> bool {
    cfg!(target_os = "macos")
}

// =========================================================================
// Разбор tool-вызова
// =========================================================================

mod aliases;
mod args;
mod build;
pub(crate) mod desktop;
mod execute;
mod fs;
mod helpers;
mod naming;
mod parse;
#[cfg(test)]
mod tests;
pub use crate::agent::tool_call;
pub use crate::agent::tool_guard;
mod ui;

pub(crate) use crate::agent::policy;
pub use execute::execute;
pub(crate) use execute::execute_collect;
pub use execute::is_playback_attempt;
pub use execute::is_side_effect_call;
pub use execute::playback_goal;
pub use execute::spec_for;
pub use fs::apply_edit;
pub use fs::glob_in_path;
pub use fs::humanize_seconds;
pub use fs::read_lines;
pub use fs::search_in_path;
pub use helpers::UTILS_DEFAULT_TAB;
pub use helpers::UtilsTab;
pub use naming::failure_speech;
pub use naming::tool_call_to_block;
pub use naming::tool_name_public;
pub use parse::looks_like_call;
pub use parse::parse;
pub use parse::parse_bare;
pub(crate) use parse::parse_final;
pub use parse::parse_lenient;
pub use parse::raw_call;
pub use parse::strip_tool_blocks;
pub use ui::canonical_ui_action;
pub use ui::canonical_ui_target;
pub use ui::desktop_number_from_prompt;
pub use ui::minimize_all_from_prompt;
pub use ui::open_app_by_name;
pub use ui::reactor_intro_request;
pub use ui::tab_request_from_prompt;
pub use ui::try_open_app_from_prompt;
pub use ui::ui_action_from_prompt;
pub use ui::utils_tab_for_prompt;
pub use ui::utils_window_request;
pub use ui::window_control;
pub use ui::window_half_from_prompt;
pub use ui::window_request_from_prompt;
