//! macOS: реализация платформенного слоя поверх AppleScript, System Events
//! и системных утилит (`pmset`, `screencapture`, `pbcopy`).
//!
//! Здесь же — всё, что в этом коде было выстрадано жизнью и запротоколировано:
//! запросы разрешений приходят от самого Джарвиса (in-process NSAppleScript,
//! см. `crate::net::applescript`), успех подтверждается делом (состояние плеера
//! до/после, появление процесса после `open`), а отказы системы превращаются
//! в человеческие подсказки «где включить».

// =========================================================================
// Словарь русских названий приложений (macOS)
// =========================================================================

mod apps;
mod browser;
mod messaging;
mod notes;
mod system;
#[cfg(test)]
mod tests;
mod windows;

pub use apps::alias;
pub use apps::app_catalog;
pub use apps::app_db_entries;
pub use apps::app_lookup;
pub use apps::app_open;
pub use apps::app_quit;
pub use apps::app_resolve;
pub use apps::app_running;
pub(crate) use apps::applescript_escape;
pub(crate) use apps::friendly_access_error;
pub(crate) use apps::osascript;
pub use browser::LOGIN_REQUIRED_PROMPT;
pub use browser::active_window;
pub use browser::browser_js;
pub use browser::check_navigable_url;
pub use browser::login_required;
pub use browser::music_control;
pub use browser::music_playing;
pub use browser::music_status;
pub use browser::read_browser_page;
pub use messaging::known_contacts;
pub use messaging::messages_buddies;
pub use messaging::send_message;
pub(crate) use messaging::unique_contact_number;
pub use notes::add_note;
pub use notes::create_event;
pub use system::bluetooth_enabled;
pub use system::clipboard_read;
pub use system::clipboard_write;
pub use system::dark_mode_enabled;
pub use system::get_volume;
pub use system::is_muted;
pub use system::lock_screen;
pub use system::media_key;
pub use system::notify;
pub use system::power_action;
pub use system::screenshot;
pub use system::set_bluetooth;
pub use system::set_brightness;
pub use system::set_dark_mode;
pub use system::set_mute;
pub use system::set_volume;
pub use system::set_wifi;
pub use system::sleep_now;
pub use system::switch_input_source;
pub use system::system_info;
pub use system::toggle_focus_mode;
pub use system::wifi_enabled;
pub use windows::terminal_category_names;
pub use windows::window_control;
pub use windows::window_control_checked;
pub use windows::window_control_target;

pub(crate) use system::capture_screen;
