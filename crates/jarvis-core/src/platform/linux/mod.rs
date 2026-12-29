//! Linux: реализация платформенного слоя поверх привычных утилит окружения.
//!
//! Принцип тот же, что на macOS: успех подтверждается делом (существование
//! файла скриншота, изменение состояния playerctl, появление процесса после
//! запуска), а невозможность честно объясняется — чего не хватает и что
//! установить (`wmctrl`, `playerctl`, `brightnessctl`…).
//!
//! Окна: wmctrl/xdotool живут в мире X11. В сессии Wayland ими видны только
//! X11-окна (XWayland); для этого в сообщении об отсутствии окна есть
//! отдельная подсказка, чтобы «не нашёл» не выглядело поломкой.

// =========================================================================
// Словарь русских названий приложений (Linux)
// =========================================================================

mod apps;
#[cfg(test)]
mod hypr_tests;
mod stubs;
mod system;
#[cfg(test)]
mod tests;

pub use apps::{
    active_window, alias, app_catalog, app_db_entries, app_lookup, app_open, app_quit, app_resolve,
    app_running, terminal_category_names, window_control, window_control_checked,
    window_control_target,
};
pub use stubs::{
    bluetooth_enabled, dark_mode_enabled, is_muted, media_key, power_action, set_bluetooth,
    set_dark_mode, set_mute, set_wifi, switch_input_source, toggle_focus_mode, wifi_enabled,
};
pub use system::{
    add_note, browser_js, check_navigable_url, clipboard_read, clipboard_write, create_event,
    get_volume, known_contacts, lock_screen, login_required, music_control, music_playing,
    music_status, notify, read_browser_page, screenshot, send_message, set_brightness, set_volume,
    sleep_now, system_info,
};

#[cfg(target_os = "linux")]
pub(crate) use system::capture_screen;
