//! Окна macOS:.frontmost, AX-скрипты, список окон.
use super::apps::active_process;
use super::apps::find_process;
use super::apps::friendly_access_error;
use super::apps::osascript;
use super::apps::own_process_name;
use super::apps::screen_bounds;
use crate::platform::process_matches;
use std::time::Duration;

/// Действие над окном приложения.
///
/// `app = None` — окно самого Джарвиса: активным почти всегда является
/// приложение, которым человек прямо сейчас пользуется, и «сверни окно»,
/// применённое к нему, сворачивает Chrome посреди работы — неприятный
/// сюрприз. Явное «активное» адресует активное приложение.
///
/// Если у приложения несколько подходящих окон, функция не выбирает первое
/// молча: возвращается вопрос со списком. Инструмент превращает его в
/// интерактивный выбор (см. `choice`), а прямой вызов получает готовую фразу.
pub fn window_control(action: &str, app: Option<&str>) -> String {
    use crate::platform::WindowControlOutcome;
    match window_control_checked(action, app) {
        WindowControlOutcome::Done(text) => text,
        WindowControlOutcome::Ambiguous(targets) => ambiguous_window_speech(action, app, &targets),
    }
}

/// Заголовок переднего окна: для подтверждения вкладочных хоткеев.
/// Нет Универсального доступа — None, подтверждение честно отложится.
pub(super) fn mac_front_window_title() -> Option<String> {
    osascript(
        r#"tell application "System Events" to get name of front window of (first application process whose frontmost is true)"#,
    )
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
}

/// Оконная команда без молчаливого выбора первого окна.
/// Категорий .desktop на macOS нет: терминал ищется по именам (запасной
/// путь в mod.rs).
pub fn terminal_category_names() -> Vec<String> {
    Vec::new()
}

pub fn window_control_checked(
    action: &str,
    app: Option<&str>,
) -> crate::platform::WindowControlOutcome {
    use crate::platform::{WindowControlOutcome, WindowTarget};

    // Список окон не требует конкретного приложения: показываем все.
    if action == "list" {
        return WindowControlOutcome::Done(window_list());
    }

    // Вкладки браузера — клавиатура активному приложению (Cmd+W/T…),
    // оконная система не нужна: кроссплатформенно через хоткеи.
    let (verb, _) = action.trim().split_once(' ').unwrap_or((action.trim(), ""));
    if matches!(
        verb,
        "tab_close" | "tab_close_all" | "tab_restore" | "tab_next" | "tab_prev" | "tab_new"
    ) {
        return WindowControlOutcome::Done(crate::platform::tab_action_via_hotkey(
            verb,
            &mac_front_window_title,
        ));
    }

    // Столы и раскладка окон — пока только Hyprland на Linux.
    if matches!(
        verb,
        "desktop"
            | "minimizeall"
            | "movetodesktop"
            | "half_left"
            | "half_right"
            | "desktop_next"
            | "desktop_prev"
            | "window_next"
            | "window_prev"
    ) {
        return WindowControlOutcome::Done(
            "Столы и раскладку окон я пока умею только на Hyprland (Linux)".to_string(),
        );
    }

    let (process, display) = match app {
        // «Сверни окно голосового помощника» — это моё окно, а не чужой
        // процесс с именем «голосовой помощник».
        Some(wanted) if crate::platform::is_self_window_target(wanted) => {
            match own_process_name().and_then(|me| find_process(&me).ok().flatten()) {
                Some(me) => (me, "Джарвис".to_string()),
                None => {
                    return WindowControlOutcome::Done(
                        "Моё окно не запущено — я в фоне. Скажи, чьё окно свернуть".to_string(),
                    );
                }
            }
        }
        Some(wanted)
            if [
                "активное",
                "активную",
                "активный",
                "это",
                "текущее",
                "active",
            ]
            .contains(&wanted.trim().to_lowercase().as_str()) =>
        {
            return WindowControlOutcome::Done(match active_process() {
                Ok(Some(p)) => window_run_index(&p, &p, action, None),
                Ok(None) => "Не нашёл активное приложение с окном".to_string(),
                Err(e) => format!("Не могу управлять окнами: {e}"),
            });
        }
        Some(wanted) => match find_process(wanted) {
            Ok(Some(process)) => (process.clone(), process),
            Ok(None) => {
                return WindowControlOutcome::Done(format!(
                    "Приложение {wanted} не найдено среди открытых"
                ));
            }
            Err(e) => {
                return WindowControlOutcome::Done(format!("Не могу управлять окнами: {e}"));
            }
        },
        None => match own_process_name() {
            Some(me) => match find_process(&me) {
                Ok(Some(me)) => (me, "Джарвис".to_string()),
                Ok(None) => {
                    return WindowControlOutcome::Done(
                        "Моё окно не запущено — я в фоне. Скажи, чьё окно свернуть".to_string(),
                    );
                }
                Err(e) => {
                    return WindowControlOutcome::Done(format!("Не могу управлять окнами: {e}"));
                }
            },
            None => {
                return WindowControlOutcome::Done(
                    "Не могу управлять окнами: не понял имя своего процесса".to_string(),
                );
            }
        },
    };

    let windows = match window_targets(&process) {
        Ok(windows) => windows,
        Err(e) => {
            return WindowControlOutcome::Done(format!(
                "Не могу управлять окнами: {}",
                friendly_access_error(&e)
            ));
        }
    };
    if windows.is_empty() {
        return WindowControlOutcome::Done(format!("У {display} нет открытых окон"));
    }

    // «Верни окно» при нескольких окнах неоднозначно только тогда, когда
    // свёрнутых несколько. Одно свёрнутое — это уже конкретная цель.
    let candidates: Vec<WindowTarget> = if action == "restore" {
        windows.iter().filter(|w| w.minimized).cloned().collect()
    } else {
        windows.clone()
    };
    if candidates.len() > 1 {
        return WindowControlOutcome::Ambiguous(candidates);
    }

    let index = candidates.first().and_then(|target| {
        windows
            .iter()
            .position(|window| window.title == target.title)
            .map(|index| index + 1)
    });
    WindowControlOutcome::Done(window_run_index(&process, &display, action, index))
}

/// Действие над конкретным окном, выбранным пользователем. Окно ищется
/// заново по заголовку: индексы на macOS меняются после сворачивания, и
/// запомненный номер мог бы указать на другое окно.
pub fn window_control_target(action: &str, app: &str, title: &str) -> String {
    let process = match find_process(app) {
        Ok(Some(process)) => process,
        Ok(None) => return format!("Приложение {app} больше не открыто"),
        Err(e) => return format!("Не могу управлять окнами: {e}"),
    };
    let windows = match window_targets(&process) {
        Ok(windows) => windows,
        Err(e) => {
            return format!("Не могу управлять окнами: {}", friendly_access_error(&e));
        }
    };
    let index = windows
        .iter()
        .position(|window| window.title == title)
        .or_else(|| {
            windows.iter().position(|window| {
                !window.title.trim().is_empty()
                    && (window.title.contains(title) || title.contains(&window.title))
            })
        })
        .map(|index| index + 1);
    match index {
        Some(index) => {
            let name = if title.trim().is_empty() {
                process.as_str()
            } else {
                title
            };
            window_run_index(&process, name, action, Some(index))
        }
        None => format!("Окно «{title}» уже закрыто или переименовано"),
    }
}

/// Список окон процесса: заголовок и состояние «свёрнуто».
pub(super) fn window_targets(process: &str) -> Result<Vec<crate::platform::WindowTarget>, String> {
    let p = format!("\"{}\"", process.replace('\\', "\\\\").replace('"', "\\\""));
    let script = format!(
        r#"tell application "System Events" to tell process {p}
set out to ""
set sep to (ASCII character 31)
repeat with w in windows
  set wn to ""
  set mn to false
  try
    set wn to name of w
  end try
  try
    set mn to value of attribute "AXMinimized" of w
  end try
  set out to out & wn & sep & (mn as text) & linefeed
end repeat
return out
end tell"#
    );
    let out = osascript(&script)?;
    let mut windows = Vec::new();
    for line in out.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let (title, minimized) = line.split_once('\u{1f}').unwrap_or((line, "false"));
        windows.push(crate::platform::WindowTarget {
            app: process.to_string(),
            title: title.replace(['\n', '\r'], " ").trim().to_string(),
            minimized: minimized.trim().eq_ignore_ascii_case("true"),
        });
    }
    Ok(windows)
}

/// Человеческая фраза для прямого вызова `window_control`, когда окон
/// несколько. Интерактивный путь (`tools::Window`) использует `choice`.
pub(super) fn ambiguous_window_speech(
    action: &str,
    app: Option<&str>,
    targets: &[crate::platform::WindowTarget],
) -> String {
    let who = app.unwrap_or("приложения");
    let list = targets
        .iter()
        .enumerate()
        .map(|(index, target)| {
            let label = if target.title.trim().is_empty() {
                "без названия"
            } else {
                target.title.as_str()
            };
            format!("{} — {label}", index + 1)
        })
        .collect::<Vec<_>>()
        .join("; ");
    let verb = match action {
        "minimize" => "свернуть",
        "close" => "закрыть",
        "maximize" => "развернуть",
        "fullscreen" => "открыть на весь экран",
        "restore" => "вернуть",
        "focus" => "выбрать",
        _ => "выполнить действие с",
    };
    format!("У {who} несколько окон: {list}. Какое {verb}? Уточни номер или название.")
}

/// Выполнить действие над окном процесса и превратить ответ в человеческую
/// фразу. `target` — имя процесса как есть, без кавычек: кавычки и
/// экранирование добавляются здесь, в одном месте. Раньше вызывающий код
/// оборачивал имя в кавычки, а функция экранировала их повторно — в AppleScript
/// уходило `\"zoom.us\"`, команда валилась с «syntax error» (-2741), и окно
/// не сворачивалось. `name` нужен только для текста ответа.
///
/// `index` — номер окна в исходном списке `windows` (с единицы). `None` —
/// прежнее поведение для одиночного окна/активного приложения.
pub(super) fn window_run_index(
    target: &str,
    name: &str,
    action: &str,
    index: Option<usize>,
) -> String {
    let p = format!("\"{}\"", target.replace('\\', "\\\\").replace('"', "\\\""));
    // `set frontmost to true` — единственная валидная форма; `to frontmost
    // to true` давала -2740, которую никто не видел (ошибка активации
    // игнорировалась), и окно не поднималось перед действием.
    let tell =
        format!(r#"tell application "System Events" to tell process {p} to set frontmost to true"#);
    let _ = osascript(&tell);
    // Конкретное окно выбирается только тогда, когда пользователь его назвал.
    // Для одиночного окна и активного приложения поведение прежнее: window 1.
    let window = format!("window {}", index.unwrap_or(1));

    match action {
        "maximize" => {
            // Растягиваем на рабочую область экрана, но не включаем
            // полноэкранный режим: так остаётся видна панель меню и Dock —
            // обычно именно это и просят, говоря «разверни».
            let Some((x1, y1, x2, y2)) = screen_bounds() else {
                return "Не удалось узнать размер экрана".to_string();
            };
            let script = format!(
                r#"tell application "System Events" to tell process {p}
if (count of windows) = 0 then return "нет окон"
set value of attribute "AXFullScreen" of {window} to false
set value of attribute "AXMinimized" of {window} to false
set bounds of {window} to {{{x1}, {y1}, {x2}, {y2}}}
return "готово"
end tell"#
            );
            run_window_script(&script, name, "развернул")
        }
        "fullscreen" => {
            let script = format!(
                r#"tell application "System Events" to tell process {p}
if (count of windows) = 0 then return "нет окон"
set value of attribute "AXFullScreen" of {window} to true
return "готово"
end tell"#
            );
            run_window_script(&script, name, "включил полный экран")
        }
        "minimize" => {
            // Свёрнутое окно уезжает в конец списка windows. Проверять
            // «window 1» после действия нельзя: это уже следующее окно,
            // и честное сворачивание выглядело как неудача. Считаем
            // свёрнутые до и после — прирост и есть подтверждение.
            let script = format!(
                r#"tell application "System Events" to tell process {p}
if (count of windows) = 0 then return "нет окон"
try
  if value of attribute "AXMinimized" of {window} then return "already"
end try
set beforeMin to 0
repeat with w in windows
  try
    if value of attribute "AXMinimized" of w then set beforeMin to beforeMin + 1
  end try
end repeat
set value of attribute "AXMinimized" of {window} to true
delay 0.2
set afterMin to 0
repeat with w in windows
  try
    if value of attribute "AXMinimized" of w then set afterMin to afterMin + 1
  end try
end repeat
if afterMin > beforeMin then return "готово"
return "не подтвердил"
end tell"#
            );
            match osascript(&script) {
                Ok(out) if out.contains("нет окон") => format!("У {name} нет открытых окон"),
                Ok(out) if out.trim() == "already" => format!("Окно {name} уже свёрнуто"),
                Ok(out) if out.trim() == "готово" => format!("свернул окно {name}"),
                Ok(_) => {
                    format!("Не удалось свернуть окно {name}: macOS не подтвердил сворачивание")
                }
                Err(e) => format!("Ошибка: {}", friendly_access_error(&e)),
            }
        }
        "restore" => {
            // Свёрнутое окно — не «window 1»: оно в конце списка. Для
            // выбранного пользователем окна адресуем конкретный номер из
            // исходного списка; без выбора разворачиваем последнее свёрнутое.
            // В обоих случаях подтверждение — уменьшение числа свёрнутых.
            let script = match index {
                Some(target_index) => format!(
                    r#"tell application "System Events" to tell process {p}
if (count of windows) < {target_index} then return "нет окна"
set beforeMin to 0
repeat with w in windows
  try
    if value of attribute "AXMinimized" of w then set beforeMin to beforeMin + 1
  end try
end repeat
set wasMin to false
try
  set wasMin to value of attribute "AXMinimized" of window {target_index}
end try
if wasMin then
  try
    set value of attribute "AXFullScreen" of window {target_index} to false
  end try
  set value of attribute "AXMinimized" of window {target_index} to false
  delay 0.2
  set afterMin to 0
  repeat with w in windows
    try
      if value of attribute "AXMinimized" of w then set afterMin to afterMin + 1
    end try
  end repeat
  if afterMin < beforeMin then return "готово"
  return "не подтвердил"
end if
set wasFullscreen to false
try
  set wasFullscreen to value of attribute "AXFullScreen" of window {target_index}
end try
try
  set value of attribute "AXFullScreen" of window {target_index} to false
end try
if wasFullscreen then return "из полного экрана"
return "уже в обычном виде"
end tell"#
                ),
                None => format!(
                    r#"tell application "System Events" to tell process {p}
if (count of windows) = 0 then return "нет окон"
set beforeMin to 0
set targetIndex to 0
set idx to 0
repeat with w in windows
  set idx to idx + 1
  try
    if value of attribute "AXMinimized" of w then
      set beforeMin to beforeMin + 1
      set targetIndex to idx
    end if
  end try
end repeat
if targetIndex = 0 then
  set wasFullscreen to false
  try
    set wasFullscreen to value of attribute "AXFullScreen" of window 1
  end try
  try
    set value of attribute "AXFullScreen" of window 1 to false
  end try
  if wasFullscreen then return "из полного экрана"
  return "нет свёрнутых"
end if
try
  set value of attribute "AXFullScreen" of window targetIndex to false
end try
set value of attribute "AXMinimized" of window targetIndex to false
delay 0.2
set afterMin to 0
repeat with w in windows
  try
    if value of attribute "AXMinimized" of w then set afterMin to afterMin + 1
  end try
end repeat
if afterMin < beforeMin then return "готово"
return "не подтвердил"
end tell"#
                ),
            };
            match osascript(&script) {
                Ok(out) if out.contains("нет окон") => format!("У {name} нет открытых окон"),
                Ok(out) if out.contains("нет окна") => {
                    format!("Окно «{name}» уже закрыто")
                }
                Ok(out) if out.contains("из полного экрана") => {
                    format!("вернул окно {name} из полного экрана")
                }
                Ok(out) if out.contains("нет свёрнутых") => {
                    format!("У {name} нет свёрнутых окон")
                }
                Ok(out) if out.contains("уже в обычном виде") => {
                    format!("Окно {name} уже в обычном виде")
                }
                Ok(out) if out.trim() == "готово" => {
                    format!("вернул окно {name} из Dock")
                }
                Ok(_) => {
                    format!("Не удалось вернуть окно {name}: macOS не подтвердил разворачивание")
                }
                Err(e) => format!("Ошибка: {}", friendly_access_error(&e)),
            }
        }
        "close" => {
            let script = format!(
                r#"tell application "System Events" to tell process {p}
if (count of windows) = 0 then return "нет окон"
close {window}
return "готово"
end tell"#
            );
            run_window_script(&script, name, "закрыл")
        }
        "focus" => match osascript(&tell) {
            Ok(_) => {
                // При выборе конкретного окна одного frontmost мало: поднимаем
                // его над остальными окнами приложения.
                if let Some(target_index) = index {
                    let raise = format!(
                        r#"tell application "System Events" to tell process {p}
try
  perform action "AXRaise" of window {target_index}
end try
set frontmost to true
end tell"#
                    );
                    let _ = osascript(&raise);
                }
                // `set frontmost` не гарантирует, что система успела сменить
                // активное приложение. Проверяем фактического frontmost.
                for _ in 0..6 {
                    std::thread::sleep(Duration::from_millis(100));
                    if let Ok(Some(active)) = active_process()
                        && (active.eq_ignore_ascii_case(target) || process_matches(&active, target))
                    {
                        return format!("Переключился на {name}");
                    }
                }
                format!(
                    "Не удалось вывести {name} на передний план: macOS не подтвердил переключение"
                )
            }
            Err(e) => format!("Ошибка: {}", friendly_access_error(&e)),
        },
        other => format!("Не могу выполнить действие с окном: {other}"),
    }
}

/// Выполнить скрипт над окном и превратить ответ в человеческую фразу.
pub(super) fn run_window_script(script: &str, process: &str, done: &str) -> String {
    match osascript(script) {
        Ok(out) if out.contains("нет окон") => format!("У {process} нет открытых окон"),
        Ok(_) => format!("{done} окно {process}"),
        Err(e) => format!("Ошибка: {}", friendly_access_error(&e)),
    }
}

pub(super) fn window_list() -> String {
    let script = r#"tell application "System Events"
set out to ""
repeat with p in (every application process whose background only is false)
try
set wn to name of windows of p
if (count of wn) > 0 then set out to out & (name of p) & ": " & (my joinList(wn)) & linefeed
end try
end repeat
return out
end tell

on joinList(lst)
set AppleScript's text item delimiters to ", "
set s to lst as text
set AppleScript's text item delimiters to ""
return s
end joinList"#;
    match osascript(script) {
        Ok(out) if out.trim().is_empty() => "Открытых окон не нашёл".to_string(),
        Ok(out) => out
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(12)
            .collect::<Vec<_>>()
            .join("; "),
        Err(e) => format!("Ошибка: {e}"),
    }
}
