//! Действия, на Linux не поддерживаемые: честный отказ с причиной.

// =========================================================================
// Тонкие настройки системы: звук, медиа, оформление, сеть, питание
//
// Реализованы для macOS. На других ОС — честный отказ с причиной:
// лучше сказать «не поддерживается», чем сделать вид, что действие
// выполнено.
// =========================================================================

pub fn set_mute(_muted: bool) -> Result<String, String> {
    Err("Заглушение звука поддерживается только на macOS".to_string())
}

pub fn is_muted() -> Option<bool> {
    None
}

pub fn media_key(_action: &str) -> Result<String, String> {
    Err("Системные медиа-клавиши поддерживаются только на macOS".to_string())
}

pub fn set_dark_mode(_enabled: bool) -> Result<String, String> {
    Err("Переключение тёмной темы поддерживается только на macOS".to_string())
}

pub fn dark_mode_enabled() -> Option<bool> {
    None
}

pub fn toggle_focus_mode() -> Result<String, String> {
    Err("Режим «Не беспокоить» управляется только на macOS".to_string())
}

pub fn set_wifi(_enabled: bool) -> Result<String, String> {
    Err("Управление Wi-Fi поддерживается только на macOS".to_string())
}

pub fn wifi_enabled() -> Option<bool> {
    None
}

pub fn set_bluetooth(_enabled: bool) -> Result<String, String> {
    Err("Управление Bluetooth поддерживается только на macOS".to_string())
}

pub fn bluetooth_enabled() -> Option<bool> {
    None
}

pub fn power_action(_action: &str) -> Result<String, String> {
    Err("Управление питанием и сеансом поддерживается только на macOS".to_string())
}

pub fn switch_input_source() -> Result<String, String> {
    Err("Переключение раскладки поддерживается только на macOS".to_string())
}
