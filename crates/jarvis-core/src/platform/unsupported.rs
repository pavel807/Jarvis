//! Прочие ОС (BSD и т.п.): честное «не поддерживается» вместо паники или
//! тихой лжи. Всё, что не завязано на систему, продолжает работать: wake
//! word, STT, LLM, файлы, веб — они платформенно-нейтральны.

pub fn alias(_word: &str) -> Option<&'static str> {
    None
}

pub fn app_running(_name: &str) -> bool {
    false
}

pub fn app_resolve(name: &str) -> String {
    name.to_string()
}

pub fn app_lookup(_name: &str) -> Option<String> {
    None
}

pub fn app_open(_name: &str) -> Result<String, String> {
    Err("Управление приложениями поддерживается на macOS, Linux и Windows".to_string())
}

pub fn app_quit(_name: &str) -> bool {
    false
}

pub fn window_control(_action: &str, _app: Option<&str>) -> String {
    "Управление окнами поддерживается на macOS, Linux и Windows".to_string()
}

/// Категорий .desktop на этой ОС нет: терминал ищется по именам.
pub fn terminal_category_names() -> Vec<String> {
    Vec::new()
}

pub fn window_control_checked(
    action: &str,
    app: Option<&str>,
) -> crate::platform::WindowControlOutcome {
    crate::platform::WindowControlOutcome::Done(window_control(action, app))
}

pub fn window_control_target(action: &str, app: &str, _title: &str) -> String {
    window_control(action, Some(app))
}

/// Выполнить JavaScript на активной вкладке браузера.
pub fn browser_js(
    _code: &str,
    _app: Option<&str>,
    _expect: Option<&str>,
    _goal: crate::platform::PlaybackGoal,
) -> Result<super::BrowserJsOutcome, String> {
    Err("Выполнение JavaScript в браузере поддерживается только на macOS".to_string())
}

/// Прочитать отрисованную страницу из браузера. Здесь браузерного слоя нет;
/// вызывающий код возьмёт HTTP-версию.
pub fn read_browser_page(_url: &str) -> Result<Option<(String, String)>, String> {
    Ok(None)
}

/// Нужен ли ручной вход в аккаунт: вне macOS браузерного слоя нет —
/// проверять нечего, поэтому и останавливать нечего.
pub fn login_required() -> Option<String> {
    None
}


pub fn music_control(_action: &str, _app: Option<&str>) -> Result<String, String> {
    Err("Управление музыкой поддерживается на macOS, Linux и Windows".to_string())
}

/// Играет ли сейчас звук: проверить нечем — честный отказ.
pub fn music_playing(_app: Option<&str>) -> Option<bool> {
    None
}

/// Проверка «не угадывай адрес»: вне macOS браузерного слоя нет.
pub fn check_navigable_url(_url: &str) -> Result<(), String> {
    Ok(())
}

pub fn set_volume(_percent: u8) -> bool {
    false
}

pub fn get_volume() -> Option<u8> {
    None
}

pub fn set_brightness(_percent: u8) -> bool {
    false
}

pub fn screenshot() -> Option<String> {
    None
}

pub fn lock_screen() -> bool {
    false
}

pub fn sleep_now() -> bool {
    false
}

pub fn notify(_title: &str, _body: &str) -> bool {
    false
}

pub fn clipboard_read() -> Option<String> {
    None
}

pub fn clipboard_write(_text: &str) -> bool {
    false
}

pub fn system_info() -> String {
    "Информация недоступна".to_string()
}

pub fn send_message(_to: &str, _text: &str) -> Result<String, String> {
    Err("Отправка сообщений поддерживается только на macOS".to_string())
}

/// Системных контактов на этой платформе нет: писать можно только в Telegram.
pub fn known_contacts() -> Vec<String> {
    Vec::new()
}

pub fn add_note(_title: &str, _body: &str) -> Result<String, String> {
    Err("Заметки поддерживаются только на macOS".to_string())
}

pub fn create_event(_title: &str, _date: &str, _time: &str) -> Result<String, String> {
    Err("Календарь поддерживается только на macOS".to_string())
}

pub fn active_window() -> Option<(String, String)> {
    None
}

pub fn music_status() -> Option<String> {
    None
}

/// Записи базы приложений: на этой платформе пока каталог не собирается.
pub fn app_db_entries() -> Vec<(String, String, String)> {
    Vec::new()
}

pub fn app_catalog() -> Vec<String> {
    Vec::new()
}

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
