//! Сборка ToolCall по имени инструмента и аргументам.
use super::aliases::normalize_name;
use super::args::arg_bool;
use super::args::arg_i32;
use super::args::arg_seconds;
use super::args::arg_str;
use super::args::arg_string_array_or_split;
use super::args::arg_u64;
use super::args::desktop_arg_from_args;
use super::helpers::UtilsTab;
use super::naming::normalize_action;
use super::naming::normalize_music_action;
use crate::core::text::fix_lookalikes;
use crate::io::shell::is_dangerous;
use crate::platform::PlaybackGoal;
use crate::tools::tool_call::ToolCall;
use serde_json::Value;

pub(super) fn build(name: &str, args: &Value) -> Result<ToolCall, String> {
    let get_str = |keys: &[&str]| -> Result<String, String> {
        match arg_str(args, keys) {
            Some(s) => Ok(s.to_string()),
            None => Err(format!("нет поля {}", keys.join("/"))),
        }
    };
    let get_seconds = || -> Result<u64, String> {
        match arg_seconds(args) {
            Some(s) => Ok(s),
            None => Err("нет поля seconds/minutes".into()),
        }
    };
    let get_percent = || -> Result<u8, String> {
        match arg_u64(
            args,
            &[
                "percent",
                "value",
                "level",
                "volume",
                "brightness",
                "процент",
            ],
        ) {
            Some(p) => Ok(p.min(100) as u8),
            None => Err("нет поля percent".into()),
        }
    };
    let get_label =
        || arg_str(args, &["label", "text", "note", "message", "комментарий"]).map(String::from);

    Ok(match name {
        "shell" => {
            let cmd = get_str(&["cmd", "command", "command_line", "команда", "script"])?;
            if is_dangerous(&cmd) {
                eprintln!("⚠️ Опасная shell-команда заблокирована: {cmd}");
                return Err("опасная команда заблокирована".into());
            }
            ToolCall::Shell { cmd }
        }
        "open_app" => {
            // Модель часто зовёт open_app, кладя путь в path («открой
            // ~/Desktop»). Это open_path, а не имя приложения: выполняем
            // намерение, а не отвечаем «нет поля name».
            if let Some(name) = arg_str(
                args,
                &[
                    "name",
                    "app",
                    "app_name",
                    "application",
                    "программа",
                    "приложение",
                ],
            ) {
                ToolCall::OpenApp {
                    name: name.to_string(),
                }
            } else if let Some(url) = arg_str(
                args,
                &["url", "link", "website", "site", "href", "адрес", "ссылка"],
            ) {
                ToolCall::OpenUrl {
                    url: url.to_string(),
                    browser: arg_str(args, &["browser", "браузер"])
                        .and_then(crate::tools::tool_guard::canonical_browser),
                }
            } else if let Some(path) = arg_str(
                args,
                &[
                    "path",
                    "folder",
                    "dir",
                    "directory",
                    "file",
                    "папка",
                    "файл",
                ],
            ) {
                ToolCall::OpenPath {
                    path: path.to_string(),
                }
            } else {
                return Err(
                    "не указано имя приложения: передай name (например {\"name\":\"Telegram\"}) \
                     или path (например {\"path\":\"~/Desktop\"})"
                        .to_string(),
                );
            }
        }
        "quit_app" => ToolCall::QuitApp {
            name: get_str(&[
                "name",
                "app",
                "app_name",
                "application",
                "программа",
                "приложение",
            ])?,
        },
        "open_url" => ToolCall::OpenUrl {
            url: get_str(&["url", "link", "website", "site", "href", "адрес", "ссылка"])?,
            browser: arg_str(args, &["browser", "браузер"])
                .and_then(crate::tools::tool_guard::canonical_browser),
        },
        "timer_stop" => ToolCall::TimerStop,
        "alarm_stop" => ToolCall::AlarmStop,
        "open_utils" => ToolCall::OpenUtils {
            tab: arg_str(args, &["tab", "вкладка", "window", "окно"])
                .map(|s| UtilsTab::parse(s).as_str().to_string()),
        },
        "close_utils" => ToolCall::CloseUtils,
        "play_reactor_intro" => ToolCall::PlayReactorIntro,
        "ui_control" => ToolCall::UiControl {
            action: get_str(&["action", "действие", "команда", "что"])?.to_lowercase(),
            target: arg_str(
                args,
                &[
                    "target",
                    "view",
                    "tab",
                    "group",
                    "value",
                    "вкладка",
                    "раздел",
                    "значение",
                ],
            )
            .map(|s| s.to_lowercase()),
        },
        "web_search" => ToolCall::WebSearch {
            // Пустой запрос — не ошибка: частый паттерн 2B («web_search {}»).
            // Живой движок подставит исходную фразу пользователя как запрос
            // (см. run_action); parse возвращает пустой query вместо Failed.
            query: get_str(&[
                "query",
                "q",
                "text",
                "search",
                "запрос",
                "поиск",
                "что_найти",
            ])
            .map(|q| q.to_string())
            .unwrap_or_default(),
        },
        "read_page" => ToolCall::ReadPage {
            url: get_str(&["url", "ссылка", "адрес", "page", "link"])
                .map(|u| u.to_string())
                .unwrap_or_default(),
        },
        "open_path" => {
            if let Some(path) = arg_str(
                args,
                &["path", "folder", "dir", "directory", "папка", "файл"],
            ) {
                ToolCall::OpenPath {
                    path: path.to_string(),
                }
            } else if let Some(name) = arg_str(
                args,
                &[
                    "name",
                    "app",
                    "app_name",
                    "application",
                    "программа",
                    "приложение",
                ],
            ) {
                // «open_path {"name":"Safari"}» — на самом деле приложение.
                ToolCall::OpenApp {
                    name: name.to_string(),
                }
            } else {
                return Err(
                    "не указан путь: передай path (например {\"path\":\"~/Desktop\"})".into(),
                );
            }
        }
        "set_timer" => ToolCall::SetTimer {
            seconds: get_seconds()?,
            label: get_label(),
        },
        "set_alarm" => ToolCall::SetAlarm {
            seconds_from_now: get_seconds()?,
            label: get_label(),
        },
        "remember" => ToolCall::Remember {
            text: get_str(&["text", "fact", "текст", "факт", "что_запомнить"])?.to_string(),
        },
        "schedule_add" => ToolCall::ScheduleAdd {
            prompt: get_str(&["prompt", "task", "промпт", "текст", "что_делать"])?.to_string(),
            daily_at: arg_str(args, &["daily_at", "at", "time", "время", "каждый_день"])
                .map(str::to_string),
            every_minutes: arg_u64(args, &["every_minutes", "interval", "каждые_минут"]),
        },
        "schedule_list" => ToolCall::ScheduleList,
        "schedule_remove" => ToolCall::ScheduleRemove {
            id: arg_u64(args, &["id", "номер"]).ok_or_else(|| "нет поля id".to_string())?,
        },
        "mcp_call" => ToolCall::McpCall {
            server: get_str(&["server", "сервер"])?.to_string(),
            tool: get_str(&["tool", "name", "инструмент"])?.to_string(),
            args: args
                .get("args")
                .cloned()
                .unwrap_or_else(|| Value::Object(serde_json::Map::new())),
        },
        "set_volume" => ToolCall::SetVolume {
            percent: get_percent()?,
        },
        "set_brightness" => ToolCall::SetBrightness {
            percent: get_percent()?,
        },
        "screenshot" => ToolCall::Screenshot,
        "lock_screen" => ToolCall::LockScreen,
        "sleep" => ToolCall::Sleep,
        "notify" => ToolCall::Notify {
            title: get_str(&["title", "heading", "заголовок"])?,
            body: get_str(&["body", "message", "text", "текст", "content"])?,
        },
        "calc" => ToolCall::Calc {
            expr: get_str(&["expr", "expression", "выражение"])?,
        },
        "clipboard_read" => ToolCall::ClipboardRead,
        "clipboard_write" => ToolCall::ClipboardWrite {
            text: get_str(&["text", "content", "data", "string", "текст"])?,
        },
        "applescript" => {
            let script = get_str(&["script", "code", "source", "команда"])?;
            if is_dangerous(&script) {
                return Err("опасный скрипт заблокирован".into());
            }
            ToolCall::AppleScript { script }
        }
        "system_info" => ToolCall::SystemInfo,
        "file_read" => {
            let limit =
                arg_u64(args, &["limit", "lines", "count", "сколько", "строк"]).map(|v| v as usize);
            let offset = arg_u64(args, &["offset", "from", "start", "line", "строка", "с"])
                .map(|v| v as usize);
            ToolCall::FileRead {
                path: get_str(&["path", "file", "filename", "файл"])?,
                offset,
                limit,
            }
        }
        "file_write" => ToolCall::FileWrite {
            path: get_str(&["path", "file", "filename", "файл"])?,
            content: get_str(&["content", "text", "data", "body", "содержимое"])?,
        },
        "file_append" => ToolCall::FileAppend {
            path: get_str(&["path", "file", "filename", "файл"])?,
            content: get_str(&["content", "text", "data", "body", "содержимое"])?,
        },
        "file_edit" => ToolCall::FileEdit {
            path: get_str(&["path", "file", "filename", "файл"])?,
            old: get_str(&["old", "old_string", "find", "from", "было", "найти"])?,
            // `new` обязателен ЯВНО, но пустая строка валидна (удаление
            // фрагмента): arg_str фильтрует пустые, поэтому сырое чтение.
            new: ["new", "new_string", "replace", "to", "стало", "заменить"]
                .iter()
                .find_map(|k| args.get(*k))
                .and_then(|x| x.as_str())
                .ok_or("не указано поле new (чем заменить; для удаления — пустая строка)")?
                .to_string(),
            all: arg_bool(args, &["all", "replace_all", "everywhere", "все"]),
        },
        "file_list" => ToolCall::FileList {
            path: arg_str(args, &["path", "dir", "directory", "folder", "папка"])
                .map(str::to_string)
                .unwrap_or_else(|| ".".to_string()),
        },
        "file_search" => ToolCall::FileSearch {
            query: get_str(&["query", "text", "pattern", "что", "найти", "search"])?,
            path: arg_str(args, &["path", "dir", "in", "где", "папка"]).map(str::to_string),
            context: arg_u64(args, &["context", "around", "контекст"]).map(|v| v as usize),
        },
        "file_glob" => ToolCall::FileGlob {
            pattern: get_str(&["pattern", "mask", "glob", "маска", "имя"])?,
            path: arg_str(args, &["path", "dir", "in", "где", "папка"]).map(str::to_string),
        },
        "task_add" => ToolCall::TaskAdd {
            text: get_str(&[
                "text",
                "task",
                "todo",
                "задача",
                "заметка",
                "content",
                "body",
            ])?,
        },
        "task_list" => ToolCall::TaskList,
        // id обязателен: молчаливый id=1 закрывал бы ЧУЖУЮ задачу.
        "task_done" => ToolCall::TaskDone {
            id: arg_u64(args, &["id", "number", "num", "index", "номер", "задача"])
                .ok_or("не указан номер задачи (id)")? as usize,
        },
        "task_remove" => ToolCall::TaskRemove {
            id: arg_u64(args, &["id", "number", "num", "index", "номер", "задача"])
                .ok_or("не указан номер задачи (id)")? as usize,
        },
        "task_run" => ToolCall::TaskRun {
            id: arg_u64(args, &["id", "number", "num", "index", "номер", "задача"])
                .map(|n| n as usize),
        },
        "task_open" => ToolCall::TaskOpen,
        "window" => ToolCall::Window {
            action: normalize_action(&get_str(&[
                "action",
                "op",
                "mode",
                "what",
                "команда",
                "действие",
                "операция",
            ])?),
            app: arg_str(
                args,
                &[
                    "app",
                    "name",
                    "application",
                    "program",
                    "target",
                    "приложение",
                    "программа",
                ],
            )
            .map(fix_lookalikes),
            desktop: arg_str(args, &["desktop", "workspace", "стол", "воркспейс"])
                .map(str::to_string),
        },
        "desktop_input" => {
            use crate::platform::desktop::{DesktopAction, MouseButton, ScrollDirection};
            let action = normalize_name(&get_str(&["action", "type", "operation", "действие"])?);
            let action = match action.as_str() {
                "type_text" | "type" | "text" | "write" | "ввести_текст" | "напечатать" => {
                    DesktopAction::TypeText {
                        text: get_str(&["text", "content", "value", "текст"])?,
                    }
                }
                "press_key" | "key" | "press" | "нажать_клавишу" => {
                    DesktopAction::PressKey {
                        key: get_str(&["key", "name", "клавиша"])?,
                    }
                }
                "hotkey" | "shortcut" | "chord" | "сочетание_клавиш" => {
                    DesktopAction::Hotkey {
                        keys: arg_string_array_or_split(
                            args,
                            &["keys", "key", "shortcut", "сочетание"],
                        )
                        .ok_or("укажи keys массивом или строкой, например CTRL+SHIFT+S")?,
                    }
                }
                "click"
                | "mouse_click"
                | "double_click"
                | "right_click"
                | "клик"
                | "нажать_мышью" => {
                    const CLICK_HINT: &str = "указывай x/y в координатах экрана либо кликай по элементу по имени через ui_click {\"name\":\"...\"}";
                    // Клик по описанию без координат: координаты наугад
                    // запрещены — модель должна смотреть ui_read и кликать
                    // по имени элемента.
                    if arg_i32(args, &["x", "left", "горизонталь"]).is_none()
                        && arg_i32(args, &["y", "top", "вертикаль"]).is_none()
                        && let Some(target) = arg_str(
                            args,
                            &[
                                "text",
                                "target",
                                "description",
                                "element",
                                "label",
                                "query",
                                "цель",
                                "описание",
                            ],
                        )
                    {
                        return Ok(ToolCall::UiClick {
                            app: None,
                            role: "button".into(),
                            name: target.to_string(),
                            window: None,
                        });
                    }
                    let x = arg_i32(args, &["x", "left", "горизонталь"]).ok_or_else(|| {
                        format!("для клика указаны не все координаты: {CLICK_HINT}")
                    })?;
                    let y = arg_i32(args, &["y", "top", "вертикаль"]).ok_or_else(|| {
                        format!("для клика указаны не все координаты: {CLICK_HINT}")
                    })?;
                    let button = match arg_str(args, &["button", "кнопка"])
                        .unwrap_or(if action == "right_click" {
                            "right"
                        } else {
                            "left"
                        })
                        .to_lowercase()
                        .as_str()
                    {
                        "left" | "левая" | "l" => MouseButton::Left,
                        "right" | "правая" | "r" => MouseButton::Right,
                        "middle" | "средняя" | "m" => MouseButton::Middle,
                        other => return Err(format!("неизвестная кнопка мыши: {other}")),
                    };
                    let count = if action == "double_click" {
                        2
                    } else {
                        arg_u64(args, &["count", "clicks", "раз"])
                            .unwrap_or(1)
                            .try_into()
                            .unwrap_or(255)
                    };
                    DesktopAction::Click {
                        x,
                        y,
                        button,
                        count,
                    }
                }
                "move" | "move_mouse" | "переместить_курсор" => {
                    // Модель упорно вызывает desktop_input.move для «перенеси
                    // окно на стол» (живой случай: {"action":"move",
                    // "target":"table_2"}). Курсор стол не двигает: если в
                    // аргументах назван стол/воркспейс — это window.
                    if let Some(desktop) = desktop_arg_from_args(args) {
                        // target вроде «терминал» — это приложение; но
                        // target вроде «table_2» — сам стол, его в app не
                        // берём.
                        let app = arg_str(
                            args,
                            &["app", "name", "application", "window", "окно", "приложение"],
                        )
                        .map(fix_lookalikes)
                        .or_else(|| {
                            arg_str(args, &["target"])
                                .filter(|t| {
                                    let low = t.to_lowercase();
                                    !["стол", "table", "воркспейс", "workspace", "desktop"]
                                        .iter()
                                        .any(|b| low.contains(b))
                                })
                                .map(fix_lookalikes)
                        });
                        return Ok(ToolCall::Window {
                            action: "movetodesktop".to_string(),
                            app: Some(app.unwrap_or_else(|| "активное".to_string())),
                            desktop: Some(desktop),
                        });
                    }
                    DesktopAction::Move {
                        x: arg_i32(args, &["x", "горизонталь"]).ok_or(
                            "desktop_input.move двигает только курсор мыши: укажи x и y. Окна и столы — инструментом window (movetodesktop, half_left, half_right), не desktop_input",
                        )?,
                        y: arg_i32(args, &["y", "вертикаль"]).ok_or("для перемещения укажи y")?,
                    }
                }
                "scroll" | "wheel" | "прокрутить" => {
                    let direction = match get_str(&["direction", "dir", "направление"])?
                        .to_lowercase()
                        .as_str()
                    {
                        "up" | "вверх" => ScrollDirection::Up,
                        "down" | "вниз" => ScrollDirection::Down,
                        "left" | "влево" => ScrollDirection::Left,
                        "right" | "вправо" => ScrollDirection::Right,
                        other => return Err(format!("неизвестное направление прокрутки: {other}")),
                    };
                    DesktopAction::Scroll {
                        direction,
                        amount: arg_u64(args, &["amount", "steps", "количество"])
                            .unwrap_or(3)
                            .min(50) as u8,
                    }
                }
                other => return Err(format!("неизвестное действие desktop_input: {other}")),
            };
            ToolCall::DesktopInput { action }
        }
        "wait" => {
            let seconds = get_seconds()?;
            if seconds == 0 || seconds > 30 {
                return Err("ожидание должно быть от 1 до 30 секунд".into());
            }
            ToolCall::Wait { seconds }
        }
        "run_command" => {
            let name = get_str(&["name", "command_name", "id", "название", "имя"])?;
            // Параметры команды: вложенный объект args/params/arguments.
            // Значения приводим к строкам — подставляются в {плейсхолдеры}.
            let call_args = args
                .get("args")
                .or_else(|| args.get("params"))
                .or_else(|| args.get("arguments"))
                .and_then(|v| v.as_object())
                .map(|obj| {
                    obj.iter()
                        .filter_map(|(k, v)| {
                            let val = match v {
                                Value::String(s) => s.clone(),
                                Value::Number(n) => n.to_string(),
                                Value::Bool(b) => b.to_string(),
                                _ => return None,
                            };
                            Some((k.clone(), val))
                        })
                        .collect::<std::collections::HashMap<String, String>>()
                })
                .unwrap_or_default();
            ToolCall::RunCommand {
                name,
                args: call_args,
            }
        }
        "send_message" => ToolCall::SendMessage {
            // Поля могут быть пустыми: недостающее Джарвис спросит голосом.
            to: arg_str(args, &["to", "contact", "recipient", "кому", "адресат"])
                .unwrap_or_default()
                .to_string(),
            text: arg_str(args, &["text", "message", "body", "сообщение", "текст"])
                .unwrap_or_default()
                .to_string(),
            channel: arg_str(args, &["channel", "канал", "service", "приложение"])
                .map(|s| s.to_string()),
        },
        "read_telegram_channel" => ToolCall::ReadTelegramChannel {
            channel: get_str(&["channel", "name", "канал", "имя", "источник"])?,
            query: arg_str(args, &["query", "question", "вопрос", "что"]).map(|s| s.to_string()),
        },
        "add_note" => ToolCall::AddNote {
            title: get_str(&["title", "name", "заголовок", "название"])?,
            body: arg_str(args, &["body", "text", "content", "текст", "содержимое"])
                .unwrap_or_default()
                .to_string(),
        },
        "create_event" => ToolCall::CreateEvent {
            title: get_str(&["title", "name", "название", "событие"])?,
            date: arg_str(args, &["date", "дата", "day"])
                .unwrap_or_default()
                .to_string(),
            time: arg_str(args, &["time", "время", "hour"])
                .unwrap_or_default()
                .to_string(),
        },
        "music_control" => ToolCall::MusicControl {
            action: normalize_music_action(&get_str(&["action", "what", "op", "действие"])?),
            app: arg_str(
                args,
                &["app", "browser", "application", "приложение", "браузер"],
            )
            .map(String::from),
        },
        "browser_js" => ToolCall::BrowserJs {
            code: get_str(&["code", "js", "script", "код", "команда"])?,
            app: arg_str(
                args,
                &["app", "browser", "application", "приложение", "браузер"],
            )
            .map(String::from),
            expect: arg_str(
                args,
                &[
                    "expect",
                    "проверка",
                    "ожидание",
                    "condition",
                    "проверь",
                    "verify",
                ],
            )
            .map(String::from),
            goal: PlaybackGoal::Unknown,
        },
        "ui_read" => ToolCall::UiRead,
        "screen_read" => ToolCall::ScreenRead,
        "ui_click" => ToolCall::UiClick {
            app: arg_str(args, &["app", "application", "приложение", "программа"])
                .map(String::from),
            role: arg_str(args, &["role", "тип", "вид"])
                .unwrap_or("button")
                .to_string(),
            name: get_str(&["name", "element", "label", "title", "имя", "название"])?,
            window: arg_str(args, &["window", "окно"]).map(String::from),
        },
        "ui_type" => ToolCall::UiType {
            app: arg_str(args, &["app", "application", "приложение", "программа"])
                .map(String::from),
            name: get_str(&["name", "field", "element", "имя", "поле"])?,
            text: get_str(&["text", "value", "content", "текст", "значение"])?,
            submit: arg_bool(args, &["submit", "enter", "отправить"]),
            window: arg_str(args, &["window", "окно"]).map(String::from),
        },
        "ui_menu" => ToolCall::UiMenu {
            app: arg_str(args, &["app", "application", "приложение", "программа"])
                .map(String::from),
            path: arg_string_array_or_split(args, &["path", "menu", "item", "путь", "пункт"])
                .ok_or("укажи path массивом (например [\"Файл\",\"Сохранить\"]) или строкой")?,
        },
        other => return Err(format!("инструмент {other} не поддерживается")),
    })
}
