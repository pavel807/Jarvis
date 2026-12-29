//! Системные действия macOS: звук, оформление, сеть, питание, буфер.
use super::apps::applescript_escape;
use super::apps::friendly_access_error;
use std::process::Command;

// =========================================================================
// Системные действия
// =========================================================================
pub fn set_volume(percent: u8) -> bool {
    Command::new("osascript")
        .args(["-e", &format!("set volume output volume {percent}")])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Фактическое значение громкости из системы (0..100) — постусловие set_volume.
pub fn get_volume() -> Option<u8> {
    let out = Command::new("osascript")
        .args(["-e", "output volume of (get volume settings)"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    text.parse::<f64>()
        .ok()
        .map(|v| v.round().clamp(0.0, 100.0) as u8)
}

// Finder-launched applications may not inherit the user's shell PATH.
fn utility(name: &str) -> Option<std::path::PathBuf> {
    ["/opt/homebrew/bin", "/usr/local/bin"]
        .into_iter()
        .map(|dir| std::path::Path::new(dir).join(name))
        .find(|p| p.is_file())
        .or_else(|| crate::platform::command_exists(name).then(|| name.into()))
}
pub fn set_brightness(percent: u8) -> bool {
    let v = (percent as f32 / 100.0).clamp(0.0, 1.0);
    let Some(program) = utility("brightness") else {
        return false;
    };
    Command::new(program)
        .arg(format!("{v}"))
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

// =========================================================================
// Тонкие настройки системы: звук, медиа, оформление, сеть, питание
// =========================================================================

/// Заглушить или разглушить звук.
pub fn set_mute(muted: bool) -> Result<String, String> {
    let script = format!(
        "set volume output muted {}",
        if muted { "true" } else { "false" }
    );
    let out = Command::new("osascript")
        .args(["-e", &script])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(if muted {
            "Заглушил звук".to_string()
        } else {
            "Вернул звук".to_string()
        })
    } else {
        Err(system_error_text(&out.stderr))
    }
}

/// Заглушён ли звук сейчас — постусловие set_mute.
pub fn is_muted() -> Option<bool> {
    let out = Command::new("osascript")
        .args(["-e", "output muted of (get volume settings)"])
        .output()
        .ok()?;
    match String::from_utf8_lossy(&out.stdout)
        .trim()
        .to_lowercase()
        .as_str()
    {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Системные медиа-клавиши: пауза/воспроизведение, следующий и предыдущий
/// трек. Клавиши уходят в System Events, поэтому работают с любым
/// плеером — нативной «Музыкой», Яндекс Музыкой в браузере, Spotify.
pub fn media_key(action: &str) -> Result<String, String> {
    // Коды клавиш F7/F8/F9: 16 — play/pause, 17 — вперёд, 18 — назад.
    let (code, title) = match action {
        "play" | "pause" | "toggle" | "play_pause" => (16, "пауза/воспроизведение"),
        "next" => (17, "следующий трек"),
        "previous" | "prev" => (18, "предыдущий трек"),
        other => {
            return Err(format!(
                "Медиа-клавиша «{other}» в macOS не предусмотрена: есть пауза, следующий и предыдущий трек"
            ));
        }
    };
    let script = format!("tell application \"System Events\" to key code {code}");
    let out = Command::new("osascript")
        .args(["-e", &script])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(format!("Нажал медиа-клавишу: {title}"))
    } else {
        Err(system_error_text(&out.stderr))
    }
}

/// Тёмная тема оформления.
pub fn set_dark_mode(enabled: bool) -> Result<String, String> {
    let script = format!(
        "tell application \"System Events\" to tell appearance preferences to set dark mode to {enabled}"
    );
    let out = Command::new("osascript")
        .args(["-e", &script])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(if enabled {
            "Включил тёмную тему".to_string()
        } else {
            "Включил светлую тему".to_string()
        })
    } else {
        Err(system_error_text(&out.stderr))
    }
}

/// Тёмная ли тема сейчас — постусловие set_dark_mode.
pub fn dark_mode_enabled() -> Option<bool> {
    let out = Command::new("osascript")
        .args([
            "-e",
            "tell application \"System Events\" to get dark mode of appearance preferences",
        ])
        .output()
        .ok()?;
    match String::from_utf8_lossy(&out.stdout)
        .trim()
        .to_lowercase()
        .as_str()
    {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Режим «Не беспокоить». macOS не отдаёт его состояние наружу, поэтому
/// переключаем штатным сочетанием Центра управления (⌃⌘D) и честно
/// говорим, что состояние не проверяли.
pub fn toggle_focus_mode() -> Result<String, String> {
    let script =
        "tell application \"System Events\" to keystroke \"d\" using {control down, command down}";
    let out = Command::new("osascript")
        .args(["-e", script])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok("Переключил режим «Не беспокоить»".to_string())
    } else {
        Err(system_error_text(&out.stderr))
    }
}

/// Имя сетевого интерфейса Wi-Fi: networksetup перечисляет аппаратные
/// порты, и нужный блок — тот, где имя «Wi-Fi».
pub(super) fn wifi_device() -> Option<String> {
    let out = Command::new("networksetup")
        .args(["-listallhardwareports"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut in_wifi = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some((_, name)) = line.split_once(':') {
            let name = name.trim();
            if !name.is_empty() {
                in_wifi = name.eq_ignore_ascii_case("Wi-Fi")
                    || name.eq_ignore_ascii_case("AirPort")
                    || name.eq_ignore_ascii_case("802.11");
            }
            continue;
        }
        if in_wifi && let Some(device) = line.strip_prefix("Device: ") {
            let device = device.trim();
            if !device.is_empty() {
                return Some(device.to_string());
            }
        }
    }
    None
}

/// Включить или выключить Wi-Fi.
///
/// networksetup меняет питание интерфейса только с правами администратора.
/// Мы не спрашиваем пароль (это нельзя делать голосом вслепую), но если
/// sudo работает без пароля — переключаем.
pub fn set_wifi(enabled: bool) -> Result<String, String> {
    let Some(device) = wifi_device() else {
        return Err("Wi-Fi на этом Mac не найден: networksetup не показал интерфейс".into());
    };
    let onoff = if enabled { "on" } else { "off" };
    let plain = Command::new("networksetup")
        .args(["-setairportpower", &device, onoff])
        .output();
    let ok = match &plain {
        Ok(out) if out.status.success() => true,
        _ => Command::new("sudo")
            .args(["-n", "networksetup", "-setairportpower", &device, onoff])
            .output()
            .map(|out| out.status.success())
            .unwrap_or(false),
    };
    if ok {
        Ok(if enabled {
            "Включил Wi-Fi".to_string()
        } else {
            "Выключил Wi-Fi".to_string()
        })
    } else {
        let reason = plain
            .ok()
            .and_then(|out| {
                String::from_utf8_lossy(&out.stderr)
                    .lines()
                    .next()
                    .map(str::to_string)
            })
            .unwrap_or_default();
        Err(
            if reason.to_lowercase().contains("root")
                || reason.to_lowercase().contains("administrator")
            {
                "macOS требует прав администратора, чтобы переключить Wi-Fi. Включи sudo без пароля \
             или переключи сеть вручную в Центре управления"
                .to_string()
            } else {
                format!("Wi-Fi переключить не удалось: {reason}")
            },
        )
    }
}

/// Включён ли Wi-Fi сейчас — постусловие set_wifi.
pub fn wifi_enabled() -> Option<bool> {
    let device = wifi_device()?;
    let out = Command::new("networksetup")
        .args(["-getairportpower", &device])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
    if text.contains(": on") {
        Some(true)
    } else if text.contains(": off") {
        Some(false)
    } else {
        None
    }
}

/// Включить или выключить Bluetooth.
///
/// Управление питанием Bluetooth живёт в утилите blueutil из Homebrew:
/// brew install blueutil. Без неё честно говорим, что установить.
pub fn set_bluetooth(enabled: bool) -> Result<String, String> {
    let program = utility("blueutil")
        .ok_or("Для управления Bluetooth нужна утилита blueutil из Homebrew.")?;
    let power = if enabled { "1" } else { "0" };
    let out = Command::new(program)
        .args(["--power", power])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(if enabled {
            "Включил Bluetooth".to_string()
        } else {
            "Выключил Bluetooth".to_string()
        })
    } else {
        Err(system_error_text(&out.stderr))
    }
}

/// Включён ли Bluetooth сейчас — постусловие set_bluetooth.
pub fn bluetooth_enabled() -> Option<bool> {
    let out = Command::new(utility("blueutil")?)
        .args(["--power"])
        .output()
        .ok()?;
    match String::from_utf8_lossy(&out.stdout).trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// Питание и сеанс: сон, блокировка, перезагрузка, выключение, выход.
///
/// Перезагрузка, выключение и выход macOS показывают СВОЕ окно
/// подтверждения — голосом мы их только вызываем, решение остаётся за
/// пользователем.
pub fn power_action(action: &str) -> Result<String, String> {
    match action {
        "sleep" => {
            let ok = Command::new("pmset")
                .args(["sleepnow"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                Ok("Усыпляю компьютер".to_string())
            } else {
                Err("Не удалось усыпить компьютер".to_string())
            }
        }
        "lock" => {
            let ok = Command::new("pmset")
                .args(["displaysleepnow"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                Ok("Гашу экран".to_string())
            } else {
                Err("Не удалось погасить экран".to_string())
            }
        }
        "restart" => system_event_power("restart", "Перезагружаю компьютер"),
        "shutdown" => system_event_power("shut down", "Выключаю компьютер"),
        "logout" => system_event_power("log out", "Завершаю сеанс"),
        other => Err(format!("Неизвестное действие питания «{other}»")),
    }
}

/// Команда питания через System Events: macOS сама спросит подтверждение.
pub(super) fn system_event_power(command: &str, ok_text: &str) -> Result<String, String> {
    let script = format!("tell application \"System Events\" to {command}");
    let out = Command::new("osascript")
        .args(["-e", &script])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(format!("{ok_text} — macOS спросит подтверждение"))
    } else {
        Err(system_error_text(&out.stderr))
    }
}

/// Следующая раскладка клавиатуры (⌃⌥Space).
pub fn switch_input_source() -> Result<String, String> {
    let script =
        "tell application \"System Events\" to key code 49 using {control down, option down}";
    let out = Command::new("osascript")
        .args(["-e", script])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok("Переключил раскладку".to_string())
    } else {
        Err(system_error_text(&out.stderr))
    }
}

/// Причина отказа из stderr системной утилиты: первая строка — сам текст
/// ошибки, служебные префиксы только мешают.
pub(super) fn system_error_text(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        "система отклонила команду".to_string()
    } else {
        friendly_access_error(line)
    }
}

pub fn screenshot() -> Option<String> {
    capture_screen(crate::io::paths::temp_path("jarvis_screenshot.png"), false)
}
pub(crate) fn capture_screen(path: String, primary: bool) -> Option<String> {
    let mut capture = Command::new("screencapture");
    if primary {
        capture.arg("-m");
    }
    let ok = capture
        .args(["-x", &path])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    // Exit code screencapture — не доказательство: проверяем, что файл
    // реально создан и не пуст.
    let exists = ok
        && std::path::Path::new(&path)
            .metadata()
            .map(|m| m.len() > 0)
            .unwrap_or(false);
    exists.then_some(path)
}

pub fn lock_screen() -> bool {
    Command::new("pmset")
        .args(["displaysleepnow"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn sleep_now() -> bool {
    Command::new("pmset")
        .args(["sleepnow"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn notify(title: &str, body: &str) -> bool {
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        applescript_escape(body),
        applescript_escape(title),
    );
    Command::new("osascript")
        .args(["-e", &script])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn clipboard_read() -> Option<String> {
    if let Ok(out) = Command::new("pbpaste").output() {
        return Some(String::from_utf8_lossy(&out.stdout).to_string());
    }
    None
}

pub fn clipboard_write(text: &str) -> bool {
    use std::io::Write;
    if let Ok(mut child) = Command::new("pbcopy")
        .stdin(std::process::Stdio::piped())
        .spawn()
    {
        if let Some(stdin) = child.stdin.as_mut() {
            let _ = stdin.write_all(text.as_bytes());
        }
        return child.wait().map(|s| s.success()).unwrap_or(false);
    }
    false
}

pub fn system_info() -> String {
    let mut info = Vec::new();
    if let Ok(out) = Command::new("sw_vers").output() {
        let s = String::from_utf8_lossy(&out.stdout);
        for line in s.lines() {
            if let Some((k, v)) = line.split_once(':') {
                info.push(format!("{}:{}", k.trim(), v.trim()));
            }
        }
    }
    if let Ok(out) = Command::new("uname").arg("-m").output() {
        info.push(format!(
            "Arch:{}",
            String::from_utf8_lossy(&out.stdout).trim()
        ));
    }
    if info.is_empty() {
        "Информация недоступна".to_string()
    } else {
        info.join(", ")
    }
}
