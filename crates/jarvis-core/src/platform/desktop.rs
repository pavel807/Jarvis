//! Общий интерфейс управления клавиатурой и мышью.
//!
//! macOS использует Core Graphics, Windows — Win32 SendInput.
//! На Linux нужны xdotool (X11) либо ydotool + ydotoold (Wayland).

use serde::Serialize;
// Утилиты вывода процессов нужны только настольным ОС: на iOS до сюда
// не доходит (вся автоматизация — unsupported).
#[cfg(target_os = "linux")]
use std::process::{Command, Output};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DesktopAction {
    TypeText {
        text: String,
    },
    PressKey {
        key: String,
    },
    Hotkey {
        keys: Vec<String>,
    },
    Click {
        x: i32,
        y: i32,
        button: MouseButton,
        count: u8,
    },
    Move {
        x: i32,
        y: i32,
    },
    Scroll {
        direction: ScrollDirection,
        amount: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

/// Выполняет одно действие в текущем активном окне/на рабочем столе.
pub fn execute(action: &DesktopAction) -> Result<String, String> {
    validate(action)?;
    #[cfg(target_os = "macos")]
    {
        return execute_macos(action);
    }
    #[cfg(target_os = "linux")]
    {
        return execute_linux(action);
    }
    #[cfg(target_os = "windows")]
    {
        return execute_windows(action);
    }
    #[allow(unreachable_code)]
    Err("Управление вводом поддерживается на macOS, Linux и Windows".into())
}

fn validate(action: &DesktopAction) -> Result<(), String> {
    match action {
        DesktopAction::TypeText { text } => {
            if text.is_empty() {
                return Err("Текст для ввода пустой".into());
            }
            if text.len() > 20_000 {
                return Err("За один вызов можно ввести не более 20 000 байт текста".into());
            }
            if text.contains('\0') {
                return Err("Текст содержит недопустимый нулевой символ".into());
            }
        }
        DesktopAction::PressKey { key } => {
            let normalized =
                normalize_key(key).ok_or_else(|| format!("Неизвестная клавиша «{key}»"))?;
            if is_modifier(&normalized) {
                return Err(
                    "Модификатор нельзя нажать отдельно: используй hotkey с основной клавишей"
                        .into(),
                );
            }
        }
        DesktopAction::Hotkey { keys } => {
            if !(2..=6).contains(&keys.len()) {
                return Err("Для сочетания укажи от двух до шести клавиш".into());
            }
            for key in keys {
                if normalize_key(key).is_none() {
                    return Err(format!("Неизвестная клавиша в сочетании: «{key}»"));
                }
            }
            if keys.iter().filter(|k| !is_modifier(k)).count() != 1 {
                return Err(
                    "В сочетании должны быть модификаторы и ровно одна основная клавиша".into(),
                );
            }
        }
        DesktopAction::Click { x, y, count, .. } => {
            validate_coordinates(*x, *y)?;
            if !(1..=3).contains(count) {
                return Err("Число кликов должно быть от одного до трёх".into());
            }
        }
        DesktopAction::Move { x, y } => validate_coordinates(*x, *y)?,
        DesktopAction::Scroll { amount, .. } => {
            if !(1..=50).contains(amount) {
                return Err("Прокрутка должна быть от одного до пятидесяти шагов".into());
            }
        }
    }
    Ok(())
}

fn validate_coordinates(x: i32, y: i32) -> Result<(), String> {
    if !(-32_768..=32_768).contains(&x) || !(-32_768..=32_768).contains(&y) {
        return Err("Координаты должны быть в диапазоне от −32768 до 32768".into());
    }
    Ok(())
}

fn compact_key(key: &str) -> String {
    key.trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Общая нормализация названий клавиш для русских/английских вариантов.
fn normalize_key(key: &str) -> Option<String> {
    let raw = compact_key(key);
    if raw.is_empty() {
        return None;
    }
    let normalized = match raw.as_str() {
        "ctrl" | "control" | "контрол" | "контрл" => "ctrl",
        "shift" | "шифт" => "shift",
        "alt" | "option" | "опция" | "альт" => "alt",
        "cmd" | "command" | "meta" | "win" | "windows" | "super" | "команда" => "super",
        "enter" | "return" | "ввод" | "энтер" => "enter",
        "esc" | "escape" | "эскейп" => "esc",
        "tab" | "таб" => "tab",
        "space" | "пробел" => "space",
        "backspace" | "back" => "backspace",
        "delete" | "del" => "delete",
        "insert" | "ins" => "insert",
        "home" => "home",
        "end" => "end",
        "pageup" | "pgup" => "pageup",
        "pagedown" | "pgdn" => "pagedown",
        "up" | "arrowup" | "вверх" | "стрелкавверх" => "up",
        "down" | "arrowdown" | "вниз" | "стрелкавниз" => "down",
        "left" | "arrowleft" | "влево" | "стрелкавлево" => "left",
        "right" | "arrowright" | "вправо" | "стрелкавправо" => "right",
        "capslock" => "capslock",
        "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8" | "f9" | "f10" | "f11" | "f12" => {
            raw.as_str()
        }
        _ if raw.chars().count() == 1 && raw.chars().all(|c| c.is_ascii_alphanumeric()) => {
            return Some(raw);
        }
        _ => return None,
    };
    Some(normalized.to_string())
}

fn is_modifier(key: &str) -> bool {
    matches!(
        normalize_key(key).as_deref(),
        Some("ctrl" | "shift" | "alt" | "super")
    )
}

#[cfg(target_os = "linux")]
fn command_output(bin: &str, args: &[String]) -> Result<String, String> {
    let output = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| format!("Не удалось запустить {bin}: {e}"))?;
    output_text(bin, output)
}

#[cfg(target_os = "linux")]
fn output_text(bin: &str, output: Output) -> Result<String, String> {
    if output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if !stderr.is_empty()
            && (stderr.to_lowercase().contains("permission")
                || stderr.to_lowercase().contains("accessibility"))
        {
            return Err(format!("{bin}: {stderr}"));
        }
        Ok(if stdout.is_empty() {
            "Команда ввода отправлена системе".into()
        } else {
            stdout
        })
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let reason = if !stderr.is_empty() { stderr } else { stdout };
        Err(if reason.is_empty() {
            format!(
                "{bin} завершился с кодом {}",
                output.status.code().unwrap_or(-1)
            )
        } else {
            format!("{bin}: {}", reason.chars().take(240).collect::<String>())
        })
    }
}

#[cfg(target_os = "macos")]
fn execute_macos(action: &DesktopAction) -> Result<String, String> {
    use jarvis_dive_exp::drive::manual;
    let key_name =
        |key: &str| normalize_key(key).ok_or_else(|| format!("Неизвестная клавиша «{key}»"));
    match action {
        DesktopAction::TypeText { text } => manual::type_text(text)?,
        DesktopAction::PressKey { key } => manual::chord(&[key_name(key)?])?,
        DesktopAction::Hotkey { keys } => {
            let keys = keys
                .iter()
                .map(|k| key_name(k))
                .collect::<Result<Vec<_>, _>>()?;
            manual::chord(&keys)?;
        }
        DesktopAction::Move { x, y } => manual::point(*x, *y, 0, 0)?,
        DesktopAction::Click {
            x,
            y,
            button,
            count,
        } => {
            let button = match button {
                MouseButton::Left => 0,
                MouseButton::Right => 1,
                MouseButton::Middle => 2,
            };
            manual::point(*x, *y, button, *count)?;
        }
        DesktopAction::Scroll { direction, amount } => {
            let n = i32::from(*amount);
            let (v, h) = match direction {
                ScrollDirection::Up => (n, 0),
                ScrollDirection::Down => (-n, 0),
                ScrollDirection::Left => (0, n),
                ScrollDirection::Right => (0, -n),
            };
            manual::scroll(v, h)?;
        }
    }
    Ok("Команда ввода отправлена системе".into())
}

#[cfg(target_os = "linux")]
fn execute_linux(action: &DesktopAction) -> Result<String, String> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let ydotool = find_binary(&["ydotool", "/usr/bin/ydotool", "/usr/local/bin/ydotool"]);
    let xdotool = find_binary(&["xdotool", "/usr/bin/xdotool", "/usr/local/bin/xdotool"]);

    if wayland {
        // wtype — клавиатура через протокол композитора: без демона и
        // прав uinput (ydotoold их требует). Клавиатурные действия —
        // предпочтительный путь; мышь остаётся за ydotool.
        let keyboard = matches!(
            action,
            DesktopAction::Hotkey { .. } | DesktopAction::PressKey { .. }
        );
        if keyboard
            && let Some(bin) = find_binary(&["wtype", "/usr/bin/wtype", "/usr/local/bin/wtype"])
        {
            return execute_wtype(&bin, action);
        }
        if let Some(bin) = ydotool {
            return execute_ydotool(&bin, action);
        }
        return Err("Обнаружен Wayland. Для клавиатуры установи wtype, для мыши — ydotool + ydotoold (службе нужен доступ к /dev/uinput). xdotool в Wayland не управляет всем рабочим столом.".into());
    }
    if let Some(bin) = xdotool {
        return execute_xdotool(&bin, action);
    }
    if let Some(bin) = ydotool {
        return execute_ydotool(&bin, action);
    }
    Err("Не найдена утилита управления вводом. Для X11 установи xdotool; для Wayland — ydotool + ydotoold".into())
}

#[cfg(target_os = "linux")]
fn execute_xdotool(bin: &str, action: &DesktopAction) -> Result<String, String> {
    let mut args: Vec<String> = Vec::new();
    match action {
        DesktopAction::TypeText { text } => return paste_text_linux(bin, true, text),
        DesktopAction::PressKey { key } => {
            args.extend(["key".into(), "--clearmodifiers".into(), xdotool_key(key)?])
        }
        DesktopAction::Hotkey { keys } => {
            let joined = keys
                .iter()
                .map(|k| xdotool_key(k))
                .collect::<Result<Vec<_>, _>>()?
                .join("+");
            args.extend(["key".into(), "--clearmodifiers".into(), joined]);
        }
        DesktopAction::Click {
            x,
            y,
            button,
            count,
        } => {
            args.extend([
                "mousemove".into(),
                "--sync".into(),
                x.to_string(),
                y.to_string(),
            ]);
            let button = match button {
                MouseButton::Left => "1",
                MouseButton::Middle => "2",
                MouseButton::Right => "3",
            };
            args.extend([
                "click".into(),
                "--repeat".into(),
                count.to_string(),
                "--delay".into(),
                "100".into(),
                button.into(),
            ]);
        }
        DesktopAction::Move { x, y } => args.extend([
            "mousemove".into(),
            "--sync".into(),
            x.to_string(),
            y.to_string(),
        ]),
        DesktopAction::Scroll { direction, amount } => {
            let button = match direction {
                ScrollDirection::Up => "4",
                ScrollDirection::Down => "5",
                ScrollDirection::Left => "6",
                ScrollDirection::Right => "7",
            };
            args.extend([
                "click".into(),
                "--repeat".into(),
                amount.to_string(),
                "--delay".into(),
                "60".into(),
                button.into(),
            ]);
        }
    }
    command_output(bin, &args).map(|_| "Ввод отправлен активному окну".into())
}

/// Вставляет Unicode-текст через системный буфер, а не раскладко-зависимые
/// keycodes: `ydotool type` и `xdotool type` не могут гарантировать кириллицу
/// при произвольной раскладке. Предыдущее текстовое содержимое восстанавливаем.
#[cfg(target_os = "linux")]
fn paste_text_linux(bin: &str, x11: bool, text: &str) -> Result<String, String> {
    let previous = crate::platform::clipboard_read().ok_or_else(|| {
        "Для надёжного ввода Unicode на Linux нужен текстовый буфер обмена. Установи wl-clipboard (Wayland) либо xclip/xsel (X11); текущий буфер не удалось прочитать, поэтому ввод отменён без его перезаписи.".to_string()
    })?;
    if !crate::platform::clipboard_write(text) {
        return Err("Не удалось временно записать текст в буфер обмена; ввод не выполнен".into());
    }

    let paste_args: Vec<String> = if x11 {
        vec![
            "key".into(),
            "--clearmodifiers".into(),
            "shift+Insert".into(),
        ]
    } else {
        // KEY_LEFTSHIFT=42, KEY_INSERT=110. Shift+Insert — системная
        // клавиатурная комбинация вставки, не зависящая от раскладки букв.
        vec![
            "key".into(),
            "42:1".into(),
            "110:1".into(),
            "110:0".into(),
            "42:0".into(),
        ]
    };
    let paste = command_output(bin, &paste_args);
    if paste.is_ok() {
        // Даём приложению обработать запрос selection/clipboard, прежде
        // чем возвращать предыдущее содержимое.
        std::thread::sleep(std::time::Duration::from_millis(450));
    }
    let restored = crate::platform::clipboard_write(&previous);

    match (paste, restored) {
        (Ok(_), true) => Ok("Unicode-текст вставлен; предыдущее текстовое содержимое буфера восстановлено".into()),
        (Ok(_), false) => Ok("Unicode-текст вставлен, но не удалось восстановить предыдущее содержимое буфера обмена".into()),
        (Err(e), true) => Err(e),
        (Err(e), false) => Err(format!("Вставка не удалась ({e}); также не удалось восстановить буфер обмена")),
    }
}

#[cfg(target_os = "linux")]
fn xdotool_key(key: &str) -> Result<String, String> {
    let normalized = normalize_key(key).ok_or_else(|| format!("Неизвестная клавиша «{key}»"))?;
    let mapped = match normalized.as_str() {
        "ctrl" => "ctrl",
        "super" => "Super_L",
        "alt" => "alt",
        "esc" => "Escape",
        "enter" => "Return",
        "backspace" => "BackSpace",
        "delete" => "Delete",
        "pageup" => "Page_Up",
        "pagedown" => "Page_Down",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "capslock" => "Caps_Lock",
        other => other,
    };
    Ok(mapped.to_string())
}

#[cfg(target_os = "linux")]
fn execute_wtype(bin: &str, action: &DesktopAction) -> Result<String, String> {
    let wtype_mod = |key: &str| match compact_key(key).as_str() {
        "super" | "win" | "windows" | "meta" | "command" => "logo".to_string(),
        other => other.to_string(),
    };
    let mut args: Vec<String> = Vec::new();
    // Пауза 100 мс между событиями обязательна: без неё композитор
    // склеивает синтетическую последовательность, и приложения теряют
    // модификаторы (проверено живьём: ctrl+shift без -s не доходил,
    // с -s 100 работает).
    const PAUSE: &str = "100";
    match action {
        DesktopAction::Hotkey { keys } => {
            // wtype -M ctrl -M shift -P w -p w -m shift -m ctrl: зажать
            // модификаторы, нажать и отпустить основную клавишу,
            // отпустить модификаторы.
            for key in keys.iter().filter(|k| is_modifier(k)) {
                args.extend([
                    "-M".into(),
                    wtype_mod(key).into(),
                    "-s".into(),
                    PAUSE.into(),
                ]);
            }
            let primary = keys
                .iter()
                .find(|k| !is_modifier(k))
                .ok_or("В сочетании отсутствует основная клавиша")?;
            let keysym = xdotool_key(primary)?;
            args.extend([
                "-s".into(),
                PAUSE.into(),
                "-P".into(),
                keysym.clone(),
                "-s".into(),
                PAUSE.into(),
                "-p".into(),
                keysym,
            ]);
            for key in keys.iter().filter(|k| is_modifier(k)).rev() {
                args.extend([
                    "-s".into(),
                    PAUSE.into(),
                    "-m".into(),
                    wtype_mod(key).into(),
                ]);
            }
        }
        DesktopAction::PressKey { key } => {
            let keysym = xdotool_key(key)?;
            args.extend([
                "-s".into(),
                PAUSE.into(),
                "-P".into(),
                keysym.clone(),
                "-s".into(),
                PAUSE.into(),
                "-p".into(),
                keysym,
            ]);
        }
        _ => return Err("wtype отправляет клавиши; для мыши нужен ydotool".into()),
    }
    command_output(bin, &args).map(|_| "Ввод отправлен активному окну".into())
}

#[cfg(target_os = "linux")]
fn execute_ydotool(bin: &str, action: &DesktopAction) -> Result<String, String> {
    let mut args: Vec<String> = Vec::new();
    match action {
        DesktopAction::TypeText { text } => return paste_text_linux(bin, false, text),
        DesktopAction::PressKey { key } => {
            args.push("key".into());
            args.extend(ydotool_key_event(key)?.split_whitespace().map(str::to_string));
        }
        DesktopAction::Hotkey { keys } => {
            let primary = keys.iter().find(|k| !is_modifier(k)).ok_or("В сочетании отсутствует основная клавиша")?;
            for key in keys.iter().filter(|k| is_modifier(k)) {
                args.push(format!("{}:1", ydotool_keycode(key)?));
            }
            let code = ydotool_keycode(primary)?;
            args.extend([format!("{code}:1"), format!("{code}:0")]);
            for key in keys.iter().filter(|k| is_modifier(k)).rev() {
                args.push(format!("{}:0", ydotool_keycode(key)?));
            }
            let mut call = vec!["key".to_string()];
            call.extend(args);
            return command_output(bin, &call).map(|_| "Сочетание клавиш отправлено активному окну".into());
        }
        DesktopAction::Click { x, y, button, count } => {
            args.extend(["mousemove".into(), "--absolute".into(), x.to_string(), y.to_string()]);
            command_output(bin, &args)?;
            args.clear();
            let code = match button { MouseButton::Left => "0xC0", MouseButton::Right => "0xC1", MouseButton::Middle => "0xC2" };
            args.extend(["click".into(), "--repeat".into(), count.to_string(), code.into()]);
        }
        DesktopAction::Move { x, y } => args.extend(["mousemove".into(), "--absolute".into(), x.to_string(), y.to_string()]),
        DesktopAction::Scroll { .. } => return Err("Установленная ветка ydotool не предоставляет надёжную команду колёсика; используй X11/xdotool или Page Up/Page Down".into()),
    }
    command_output(bin, &args).map(|_| "Ввод отправлен виртуальному устройству".into()).map_err(|e| {
        if e.to_lowercase().contains("socket") || e.to_lowercase().contains("connect") {
            format!("Не удалось подключиться к ydotoold. Запусти службу ydotoold и проверь доступ к /dev/uinput: {e}")
        } else { e }
    })
}

#[cfg(target_os = "linux")]
fn ydotool_key_event(key: &str) -> Result<String, String> {
    let code = ydotool_keycode(key)?;
    Ok(format!("{code}:1 {code}:0"))
}

#[cfg(target_os = "linux")]
fn ydotool_keycode(key: &str) -> Result<u16, String> {
    let normalized = normalize_key(key).ok_or_else(|| format!("Неизвестная клавиша «{key}»"))?;
    let code = match normalized.as_str() {
        "esc" => 1,
        "enter" => 28,
        "ctrl" => 29,
        "shift" => 42,
        "alt" => 56,
        "super" => 125,
        "tab" => 15,
        "space" => 57,
        "backspace" => 14,
        "delete" => 111,
        "insert" => 110,
        "home" => 102,
        "end" => 107,
        "pageup" => 104,
        "pagedown" => 109,
        "up" => 103,
        "left" => 105,
        "right" => 106,
        "down" => 108,
        "capslock" => 58,
        "a" => 30,
        "b" => 48,
        "c" => 46,
        "d" => 32,
        "e" => 18,
        "f" => 33,
        "g" => 34,
        "h" => 35,
        "i" => 23,
        "j" => 36,
        "k" => 37,
        "l" => 38,
        "m" => 50,
        "n" => 49,
        "o" => 24,
        "p" => 25,
        "q" => 16,
        "r" => 19,
        "s" => 31,
        "t" => 20,
        "u" => 22,
        "v" => 47,
        "w" => 17,
        "x" => 45,
        "y" => 21,
        "z" => 44,
        "1" => 2,
        "2" => 3,
        "3" => 4,
        "4" => 5,
        "5" => 6,
        "6" => 7,
        "7" => 8,
        "8" => 9,
        "9" => 10,
        "0" => 11,
        "f1" => 59,
        "f2" => 60,
        "f3" => 61,
        "f4" => 62,
        "f5" => 63,
        "f6" => 64,
        "f7" => 65,
        "f8" => 66,
        "f9" => 67,
        "f10" => 68,
        "f11" => 87,
        "f12" => 88,
        _ => return Err(format!("Клавиша «{key}» не поддерживается ydotool")),
    };
    Ok(code)
}

#[cfg(target_os = "linux")]
fn find_binary(candidates: &[&str]) -> Option<String> {
    for candidate in candidates {
        if candidate.contains('/') {
            if std::path::Path::new(candidate).is_file() {
                return Some((*candidate).to_string());
            }
        } else if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                let full = dir.join(candidate);
                if full.is_file() {
                    return Some(full.to_string_lossy().to_string());
                }
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn execute_windows(action: &DesktopAction) -> Result<String, String> {
    use jarvis_endpoint::input;
    let key = |s: &String| normalize_key(s).ok_or_else(|| format!("Неизвестная клавиша «{s}»"));
    match action {
        DesktopAction::PressKey { key: k } => input::chord(&[key(k)?]),
        DesktopAction::Hotkey { keys } => {
            input::chord(&keys.iter().map(key).collect::<Result<Vec<_>, _>>()?)
        }
        DesktopAction::TypeText { text } => input::type_text(text),
        DesktopAction::Move { x, y } => input::point(*x, *y, 0, 0),
        DesktopAction::Click {
            x,
            y,
            button,
            count,
        } => input::point(
            *x,
            *y,
            match button {
                MouseButton::Left => 0,
                MouseButton::Right => 1,
                MouseButton::Middle => 2,
            },
            *count,
        ),
        DesktopAction::Scroll { direction, amount } => {
            let horizontal = matches!(direction, ScrollDirection::Left | ScrollDirection::Right);
            let sign = if matches!(direction, ScrollDirection::Down | ScrollDirection::Left) {
                -1
            } else {
                1
            };
            input::scroll(horizontal, sign * i32::from(*amount))
        }
    }
    .map(|_| "Ввод отправлен активному окну".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_common_key_names() {
        assert_eq!(normalize_key("CTRL"), Some("ctrl".into()));
        assert_eq!(normalize_key("Command"), Some("super".into()));
        assert_eq!(normalize_key("стрелка-вниз"), Some("down".into()));
        assert_eq!(normalize_key("F12"), Some("f12".into()));
        assert_eq!(normalize_key("unknown-key"), None);
    }

    #[test]
    fn rejects_invalid_hotkeys_and_text() {
        assert!(
            validate(&DesktopAction::Hotkey {
                keys: vec!["CTRL".into()]
            })
            .is_err()
        );
        assert!(
            validate(&DesktopAction::Hotkey {
                keys: vec!["CTRL".into(), "SHIFT".into()]
            })
            .is_err()
        );
        assert!(validate(&DesktopAction::TypeText { text: "".into() }).is_err());
    }

    #[test]
    fn accepts_a_typical_desktop_workflow_key_chord() {
        assert!(
            validate(&DesktopAction::Hotkey {
                keys: vec!["CTRL".into(), "SHIFT".into(), "S".into()]
            })
            .is_ok()
        );
    }
}
