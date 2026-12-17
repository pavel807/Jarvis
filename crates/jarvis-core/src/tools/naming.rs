//! Имена и сводки инструментов.
use super::helpers::UtilsTab;
/// Приводит действие над плеером к каноническому виду.
use crate::tools::tool_call::ToolCall;

/// Приводит действие над плеером к каноническому виду.
pub(super) fn normalize_music_action(raw: &str) -> String {
    let compact: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    match compact.as_str() {
        "play"
        | "playmusic"
        | "включи"
        | "включимузыку"
        | "играть"
        | "запуск"
        | "продолжи"
        | "продолжить"
        | "возобнови"
        | "дальшеиграй" => "play".into(),
        // «Останови» и «стоп» — это не то же, что пауза: трек уходит в начало.
        "stop" | "останови" | "стоп" | "выключи" | "выключимузыку" | "замолчи" => {
            "stop".into()
        }
        "pause" | "пауза" | "приостанови" | "напаузу" => "pause".into(),
        "next" | "nexttrack" | "дальше" | "следующий" | "следующая" | "вперед" => {
            "next".into()
        }
        "previous" | "previoustrack" | "назад" | "предыдущий" | "предыдущая" => {
            "previous".into()
        }
        _ => raw.trim().to_lowercase(),
    }
}

/// Приводит действие над окном к каноническому виду.
///
/// Модель пишет «на весь экран», «разверни», «fullscreen» — смысл один, а
/// строки разные. Без нормализации половина просьб уходила бы в ошибку.
pub(super) fn normalize_action(raw: &str) -> String {
    let raw = raw.trim().to_lowercase();
    let compact: String = raw.chars().filter(|c| c.is_alphanumeric()).collect();
    match compact.as_str() {
        "развернуть"
        | "навесьмаксимум"
        | "навесьэкран"
        | "развернутьокно"
        | "навсеэкран"
        | "навеськрана"
        | "maximize"
        | "zoom"
        | "expand" => "maximize",
        "наполныйэкран"
        | "полныйэкран"
        | "полноэкранный"
        | "фуллскрин"
        | "fullscreen"
        | "fullscreenокно"
        | "наполныйэкранрежим" => "fullscreen",
        "свернуть"
        | "свернутьокно"
        | "минимизировать"
        | "минимизироватьокно"
        | "minimize"
        | "свернутьвдок" => "minimize",
        "восстановить"
        | "вернутьразмер"
        | "развернутьобратно"
        | "восстановитьокно"
        | "restore"
        | "unmaximize"
        | "нормальныйразмер" => "restore",
        "закрыть" | "закрытьокно" | "close" => "close",
        "список"
        | "показать"
        | "показатьокна"
        | "какиеокна"
        | "списококон"
        | "list"
        | "listwindows"
        | "windows" => "list",
        "наперед" | "напереднийплан" | "вперед" | "focus" | "активировать" => {
            "focus"
        }
        _ => return raw,
    }
    .to_string()
}

/// Убирает tool-блок из текста, чтобы не озвучивать сырой JSON.
pub(super) fn strip_tool_block(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(s) = rest.find("<tool>") {
        out.push_str(&rest[..s]);
        let after = &rest[s + "<tool>".len()..];
        match after.find("</tool>") {
            Some(e) => rest = &after[e + "</tool>".len()..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out.replace("<tool>", " ")
        .replace("</tool>", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Что сказать вслух, когда tool-блок не разобрался. Сырой JSON пользователю
/// не озвучиваем: либо произносим оставшийся текст, либо короткое объяснение.
pub fn failure_speech(text: &str, reason: &str) -> String {
    let leftover = strip_tool_block(text);
    if leftover.chars().count() >= 3 {
        return leftover;
    }
    let short: String = reason.chars().take(120).collect();
    format!("Не смог разобрать команду: {short}")
}

/// Короткое имя инструмента для события ActionStarted.
pub(super) fn tool_name(call: &ToolCall) -> String {
    if let ToolCall::PluginRun { tool, .. } = call {
        return tool.clone();
    }
    match call {
        ToolCall::PluginRun { tool, .. } => tool.clone(),
        ToolCall::Shell { .. } => "shell".to_string(),
        ToolCall::OpenApp { .. } => "open_app".to_string(),
        ToolCall::QuitApp { .. } => "quit_app".to_string(),
        ToolCall::OpenUrl { .. } => "open_url".to_string(),
        ToolCall::OpenPath { .. } => "open_path".to_string(),
        ToolCall::WebSearch { .. } => "web_search".to_string(),
        ToolCall::ReadPage { .. } => "read_page".to_string(),
        ToolCall::Remember { .. } => "remember".to_string(),
        ToolCall::ScheduleAdd { .. } => "schedule_add".to_string(),
        ToolCall::ScheduleList => "schedule_list".to_string(),
        ToolCall::ScheduleRemove { .. } => "schedule_remove".to_string(),
        ToolCall::McpCall { .. } => "mcp_call".to_string(),
        ToolCall::TimerStop => "timer_stop".to_string(),
        ToolCall::AlarmStop => "alarm_stop".to_string(),
        ToolCall::OpenUtils { .. } => "open_utils".to_string(),
        ToolCall::CloseUtils => "close_utils".to_string(),
        ToolCall::PlayReactorIntro => "play_reactor_intro".to_string(),
        ToolCall::UiControl { .. } => "ui_control".to_string(),
        ToolCall::SetTimer { .. } => "set_timer".to_string(),
        ToolCall::SetAlarm { .. } => "set_alarm".to_string(),
        ToolCall::SetVolume { .. } => "set_volume".to_string(),
        ToolCall::SetBrightness { .. } => "set_brightness".to_string(),
        ToolCall::Screenshot => "screenshot".to_string(),
        ToolCall::LockScreen => "lock_screen".to_string(),
        ToolCall::Sleep => "sleep".to_string(),
        ToolCall::Notify { .. } => "notify".to_string(),
        ToolCall::Calc { .. } => "calc".to_string(),
        ToolCall::ClipboardRead => "clipboard_read".to_string(),
        ToolCall::ClipboardWrite { .. } => "clipboard_write".to_string(),
        ToolCall::AppleScript { .. } => "applescript".to_string(),
        ToolCall::SystemInfo => "system_info".to_string(),
        ToolCall::Window { .. } => "window".to_string(),
        ToolCall::DesktopInput { .. } => "desktop_input".to_string(),
        ToolCall::Wait { .. } => "wait".to_string(),
        ToolCall::FileRead { .. } => "file_read".to_string(),
        ToolCall::FileWrite { .. } => "file_write".to_string(),
        ToolCall::FileAppend { .. } => "file_append".to_string(),
        ToolCall::FileEdit { .. } => "file_edit".to_string(),
        ToolCall::FileList { .. } => "file_list".to_string(),
        ToolCall::FileSearch { .. } => "file_search".to_string(),
        ToolCall::FileGlob { .. } => "file_glob".to_string(),
        ToolCall::TaskAdd { .. } => "task_add".to_string(),
        ToolCall::TaskList => "task_list".to_string(),
        ToolCall::TaskDone { .. } => "task_done".to_string(),
        ToolCall::TaskRemove { .. } => "task_remove".to_string(),
        ToolCall::TaskRun { .. } => "task_run".to_string(),
        ToolCall::TaskOpen => "task_open".to_string(),
        ToolCall::RunCommand { .. } => "run_command".to_string(),
        ToolCall::SendMessage { .. } => "send_message".to_string(),
        ToolCall::ReadTelegramChannel { .. } => "read_telegram_channel".to_string(),
        ToolCall::AddNote { .. } => "add_note".to_string(),
        ToolCall::CreateEvent { .. } => "create_event".to_string(),
        ToolCall::MusicControl { .. } => "music_control".to_string(),
        ToolCall::UiRead => "ui_read".to_string(),
        ToolCall::ScreenRead => "screen_read".to_string(),
        ToolCall::UiClick { .. } => "ui_click".to_string(),
        ToolCall::UiType { .. } => "ui_type".to_string(),
        ToolCall::UiMenu { .. } => "ui_menu".to_string(),
        ToolCall::BrowserJs { .. } => "browser_js".to_string(),
    }
}

/// Каноническое имя вызова для диагностики цикла (публичная обёртка).
pub fn tool_name_public(call: &ToolCall) -> String {
    tool_name(call)
}

/// Действие → tool-блок: нужно обучаемой памяти команд, чтобы сохранить
/// САМ ВЫЗОВ (а не текст модели) и потом воспроизвести его без LLM.
///
/// Сериализуются только обратимые локальные действия — те, что память
/// кеширует. Остальное возвращает None: shell, файлы, отправка наружу,
/// клики по экрану и плагины в память не попадают никогда.
pub fn tool_call_to_block(call: &ToolCall) -> Option<String> {
    use serde_json::json;
    let (name, args) = match call {
        ToolCall::OpenApp { name } => ("open_app", json!({ "name": name })),
        ToolCall::OpenUrl { url, browser } => {
            ("open_url", json!({ "url": url, "browser": browser }))
        }
        ToolCall::OpenPath { path } => ("open_path", json!({ "path": path })),
        ToolCall::Window {
            action,
            app,
            desktop,
        } => (
            "window",
            json!({ "action": action, "app": app, "desktop": desktop }),
        ),
        ToolCall::SetVolume { percent } => ("set_volume", json!({ "percent": percent })),
        ToolCall::SetBrightness { percent } => ("set_brightness", json!({ "percent": percent })),
        ToolCall::SetTimer { seconds, label } => {
            ("set_timer", json!({ "seconds": seconds, "label": label }))
        }
        ToolCall::SetAlarm {
            seconds_from_now,
            label,
        } => (
            "set_alarm",
            json!({ "seconds": seconds_from_now, "label": label }),
        ),
        ToolCall::AlarmStop => ("alarm_stop", json!({})),
        ToolCall::Screenshot => ("screenshot", json!({})),
        ToolCall::LockScreen => ("lock_screen", json!({})),
        ToolCall::Sleep => ("sleep", json!({})),
        ToolCall::OpenUtils { tab } => ("open_utils", json!({ "tab": tab })),
        ToolCall::CloseUtils => ("close_utils", json!({})),
        ToolCall::UiControl { action, target } => {
            ("ui_control", json!({ "action": action, "target": target }))
        }
        ToolCall::Wait { seconds } => ("wait", json!({ "seconds": seconds })),
        ToolCall::Notify { title, body } => ("notify", json!({ "title": title, "body": body })),
        ToolCall::MusicControl { action, app } => {
            ("music_control", json!({ "action": action, "app": app }))
        }
        _ => return None,
    };
    Some(format!(
        "<tool>{}</tool>",
        json!({ "name": name, "args": args })
    ))
}

/// Человекочитаемая сводка вызова для события ActionStarted.
pub(super) fn tool_summary(call: &ToolCall) -> String {
    match call {
        ToolCall::Shell { cmd } => cmd.chars().take(120).collect(),
        ToolCall::Calc { expr } => expr.chars().take(80).collect(),
        ToolCall::Remember { text } => text.chars().take(80).collect(),
        ToolCall::ScheduleAdd { prompt, .. } => prompt.chars().take(80).collect(),
        ToolCall::ScheduleList => String::new(),
        ToolCall::ScheduleRemove { id } => format!("№{id}"),
        ToolCall::McpCall { server, tool, .. } => format!("{server}/{tool}"),
        ToolCall::PluginRun { tool, .. } => tool.clone(),
        ToolCall::OpenApp { name } => name.clone(),
        ToolCall::QuitApp { name } => name.clone(),
        ToolCall::OpenUrl { url, .. } => url.chars().take(120).collect(),
        ToolCall::OpenPath { path } => path.clone(),
        ToolCall::WebSearch { query } => query.chars().take(120).collect(),
        ToolCall::ReadPage { url } => url.chars().take(120).collect(),
        ToolCall::TimerStop => "остановить таймер".to_string(),
        ToolCall::AlarmStop => "остановить будильник".to_string(),
        ToolCall::OpenUtils { tab } => match tab.as_deref() {
            Some(t) => format!("открыть утилиты: {}", UtilsTab::parse(t).title()),
            None => "открыть утилиты".to_string(),
        },
        ToolCall::CloseUtils => "закрыть утилиты".to_string(),
        ToolCall::PlayReactorIntro => "проиграть анимацию реактора".to_string(),
        ToolCall::UiControl { action, target } => match target.as_deref() {
            Some(t) => format!("{action}: {t}"),
            None => action.clone(),
        },
        ToolCall::SetTimer { seconds, label } => match label {
            Some(l) => format!("{seconds} с — {l}"),
            None => format!("{seconds} с"),
        },
        ToolCall::SetAlarm {
            seconds_from_now,
            label,
        } => match label {
            Some(l) => format!("через {seconds_from_now} с — {l}"),
            None => format!("через {seconds_from_now} с"),
        },
        ToolCall::SetVolume { percent } => format!("{percent}%"),
        ToolCall::SetBrightness { percent } => format!("{percent}%"),
        ToolCall::Screenshot | ToolCall::LockScreen | ToolCall::Sleep | ToolCall::SystemInfo => {
            String::new()
        }
        ToolCall::Notify { title, body } => format!("{title}: {body}"),
        ToolCall::ClipboardRead => String::new(),
        ToolCall::ClipboardWrite { text } => text.chars().take(120).collect(),
        ToolCall::AppleScript { script } => script.chars().take(120).collect(),
        ToolCall::Window { action, app, .. } => app
            .as_deref()
            .map(|a| format!("{action} {a}"))
            .unwrap_or_else(|| action.clone()),
        ToolCall::DesktopInput { action } => format!("{action:?}"),
        ToolCall::Wait { seconds } => format!("{seconds} с"),
        ToolCall::FileRead { path, .. }
        | ToolCall::FileWrite { path, .. }
        | ToolCall::FileAppend { path, .. }
        | ToolCall::FileEdit { path, .. }
        | ToolCall::FileList { path } => path.clone(),
        ToolCall::FileSearch { query, path, .. } => match path {
            Some(p) => format!("{query} в {p}"),
            None => query.chars().take(120).collect(),
        },
        ToolCall::FileGlob { pattern, path } => match path {
            Some(p) => format!("{pattern} в {p}"),
            None => pattern.clone(),
        },
        ToolCall::TaskAdd { text } => text.chars().take(120).collect(),
        ToolCall::TaskList | ToolCall::TaskOpen => String::new(),
        ToolCall::TaskDone { id } | ToolCall::TaskRemove { id } => id.to_string(),
        ToolCall::TaskRun { id } => id
            .map(|n| format!("задача {n}"))
            .unwrap_or_else(|| "следующая".into()),
        ToolCall::RunCommand { name, args } => {
            if args.is_empty() {
                name.clone()
            } else {
                let mut keys: Vec<&String> = args.keys().collect();
                keys.sort();
                let list: Vec<String> = keys
                    .iter()
                    .filter_map(|k| args.get(*k).map(|v| format!("{k}={v}")))
                    .collect();
                format!("{name} ({})", list.join(", "))
            }
        }
        ToolCall::SendMessage { to, text, .. } => {
            format!("{}: {}", to, text.chars().take(80).collect::<String>())
        }
        ToolCall::ReadTelegramChannel { channel, .. } => {
            format!("канал {channel}")
        }
        ToolCall::AddNote { title, body } => {
            format!("{title}: {}", body.chars().take(80).collect::<String>())
        }
        ToolCall::CreateEvent { title, date, time } => {
            if date.is_empty() && time.is_empty() {
                title.clone()
            } else if time.is_empty() {
                format!("{title} — {date}")
            } else {
                format!("{title} — {date} {time}")
            }
        }
        ToolCall::MusicControl { action, .. } => action.clone(),
        ToolCall::UiRead => "прочитать экран".to_string(),
        ToolCall::ScreenRead => "считать текст с экрана (OCR)".to_string(),
        ToolCall::UiClick { role, name, .. } => format!("{role} «{name}»"),
        ToolCall::UiType { name, text, .. } => format!(
            "в поле «{name}»: {}",
            text.chars().take(60).collect::<String>()
        ),
        ToolCall::UiMenu { path, .. } => path.join(" → "),
        ToolCall::BrowserJs { code, .. } => {
            format!("JS: {}", code.chars().take(40).collect::<String>())
        }
    }
}
