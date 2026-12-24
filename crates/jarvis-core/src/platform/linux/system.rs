//! Системные действия Linux: звук, медиа, буфер, сеть.
use super::apps::in_wayland_session;
use super::apps::run;
use super::apps::run_ok;
use crate::platform::command_exists;
use std::path::Path;
use std::process::Command;
use std::process::Stdio;

pub(super) fn playerctl_status() -> Option<String> {
    let out = run("playerctl", &["status"]).ok()?;
    // У нескольких плееров — по строке на каждого: считаем играющим, если
    // хоть один играет.
    if out.lines().any(|l| l.trim() == "Playing") {
        Some("Playing".to_string())
    } else {
        out.lines().next().map(|l| l.trim().to_string())
    }
}

/// Совместимость с сохранёнными командами. Скрипты не исполняются.
pub fn browser_js(
    _code: &str,
    _app: Option<&str>,
    _expect: Option<&str>,
    _goal: crate::platform::PlaybackGoal,
) -> Result<crate::platform::BrowserJsOutcome, String> {
    Err("Скрипты на страницах отключены.".to_string())
}

/// Прочитать отрисованную страницу из браузера. На Linux — нет; вызывающий
/// код возьмёт HTTP-версию.
pub fn read_browser_page(_url: &str) -> Result<Option<(String, String)>, String> {
    Ok(None)
}

/// Нужен ли ручной вход в аккаунт: вне macOS браузерного слоя нет —
/// проверять нечего, поэтому и останавливать нечего.
pub fn login_required() -> Option<String> {
    None
}

/// Играет ли сейчас звук: состояние плеера читается через MPRIS.
pub fn music_playing(_app: Option<&str>) -> Option<bool> {
    if !command_exists("playerctl") {
        return None;
    }
    let out = std::process::Command::new("playerctl")
        .arg("status")
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
    if text.contains("playing") {
        Some(true)
    } else if text.contains("paused") || text.contains("stopped") {
        Some(false)
    } else {
        None
    }
}

/// Проверка «не угадывай адрес»: вне macOS браузерного слоя нет.
pub fn check_navigable_url(_url: &str) -> Result<(), String> {
    Ok(())
}

/// Управление текущим плеером через MPRIS: работает и с браузерами
/// (YouTube, Яндекс Музыка во вкладке), и с нативными плеерами.
pub fn music_control(action: &str, _app: Option<&str>) -> Result<String, String> {
    if !command_exists("playerctl") {
        return Err(
            "Управление музыкой требует playerctl — sudo apt install playerctl".to_string(),
        );
    }
    let verb = match action {
        "play" => "play",
        "pause" | "stop" => "pause",
        "next" => "next",
        "previous" => "previous",
        other => return Err(format!("Не понимаю действие плеера: {other}")),
    };

    let before = match playerctl_status() {
        Some(status) => status,
        None => {
            return Err("Сейчас ничего не играет — управлять нечем".to_string());
        }
    };
    if matches!(action, "pause" | "stop") && before == "Paused" {
        return Err("Музыка уже на паузе".to_string());
    }
    if action == "play" && before == "Playing" {
        return Err("Музыка уже играет".to_string());
    }

    if let Err(e) = run("playerctl", &[verb]) {
        return Err(format!("Не удалось управлять плеером: {e}"));
    }

    // Состояние после команды: успешный код playerctl ещё не значит, что
    // плеер действительно остановился.
    let after = playerctl_status().unwrap_or_else(|| "неизвестно".to_string());
    let expected_change = match action {
        "play" => before != "Playing",
        "pause" | "stop" => before == "Playing",
        _ => true,
    };
    if !expected_change || (after == before && !matches!(action, "next" | "previous")) {
        return Err(format!(
            "Команда ушла в плеер, но состояние не изменилось ({after})"
        ));
    }

    let said = match action {
        "play" => "Включаю музыку",
        "pause" => "Поставил на паузу",
        "stop" => "Остановил музыку",
        "next" => "Следующий трек",
        _ => "Предыдущий трек",
    };
    Ok(said.to_string())
}
/// Статус плеера («Playing»/«Paused») без попытки управления — для наблюдения.
pub fn music_status() -> Option<String> {
    playerctl_status()
}

// =========================================================================
// Системные действия
// =========================================================================

pub fn set_volume(percent: u8) -> bool {
    if command_exists("pactl") {
        // Unmute обязателен: иначе «громкость 50» не даёт звука, если канал
        // был заглушён.
        return run_ok(
            "pactl",
            &["set-sink-volume", "@DEFAULT_SINK@", &format!("{percent}%")],
        ) && run_ok("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "0"]);
    }
    if command_exists("amixer") {
        // Имя канала различается между звуковыми картами: Master, потом PCM.
        return run_ok(
            "amixer",
            &["-q", "sset", "Master", &format!("{percent}%"), "unmute"],
        ) || run_ok(
            "amixer",
            &["-q", "sset", "PCM", &format!("{percent}%"), "unmute"],
        );
    }
    false
}

/// Имя подключённого выхода в `xrandr --query` (строка «…connected …»).
pub(super) fn parse_xrandr_connected(out: &str) -> Option<String> {
    out.lines()
        .find(|l| l.contains(" connected"))
        .and_then(|l| l.split_whitespace().next())
        .map(|s| s.to_string())
}

pub fn set_brightness(percent: u8) -> bool {
    if command_exists("brightnessctl") {
        return run_ok("brightnessctl", &["-q", "set", &format!("{percent}%")]);
    }
    if command_exists("xrandr") {
        if let Ok(out) = run("xrandr", &["--query"])
            && let Some(output) = parse_xrandr_connected(&out)
        {
            let v = (percent as f32 / 100.0).clamp(0.05, 1.0);
            return run_ok(
                "xrandr",
                &["--output", &output, "--brightness", &format!("{v}")],
            );
        }
    }
    false
}

/// Фактическое значение громкости (0..100) — постусловие set_volume.
/// Нет pactl/amixer или не разобрались — None (честное «не проверено»).
pub fn get_volume() -> Option<u8> {
    if command_exists("pactl") {
        let out = run("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]);
        if let Ok(text) = out {
            // «Volume: front-left: 42949 / 65536 = 66% ...»
            if let Some(idx) = text.find('=') {
                let tail = &text[idx + 1..];
                let pct: String = tail
                    .chars()
                    .skip_while(|c| !c.is_ascii_digit())
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(v) = pct.parse::<u8>() {
                    return Some(v.min(100));
                }
            }
        }
        return None;
    }
    if command_exists("amixer") {
        let out = run("amixer", &["get", "Master"]);
        if let Ok(text) = out {
            // «[playback 66%]» — берём первый процент в скобках
            if let Some(start) = text.find('[') {
                let tail = &text[start + 1..];
                let pct: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(v) = pct.parse::<u8>() {
                    return Some(v.min(100));
                }
            }
        }
    }
    None
}

pub fn screenshot() -> Option<String> {
    capture_screen(crate::io::paths::temp_path("jarvis_screenshot.png"), false)
}
pub(crate) fn capture_screen(path: String, _primary: bool) -> Option<String> {
    // Старый файл от прошлого раза не должен сойти за свежий снимок:
    // иначе проверка «файл существует» прошла бы даже при неудаче утилиты.
    let _ = std::fs::remove_file(&path);
    let wayland = in_wayland_session();
    // Порядок: сначала то, что соответствует сессии, затем остальное.
    let mut candidates: Vec<(&str, Vec<&str>)> = Vec::new();
    if wayland && command_exists("grim") {
        candidates.push(("grim", vec![&path]));
    }
    if command_exists("gnome-screenshot") {
        candidates.push(("gnome-screenshot", vec!["-f", &path]));
    }
    if command_exists("spectacle") {
        candidates.push(("spectacle", vec!["-b", "-n", "-o", &path]));
    }
    if command_exists("scrot") {
        candidates.push(("scrot", vec![&path]));
    }
    if command_exists("grim") && !wayland {
        candidates.push(("grim", vec![&path]));
    }
    if command_exists("import") {
        candidates.push(("import", vec!["-window", "root", &path]));
    }

    for (bin, args) in candidates {
        if run_ok(bin, &args) && Path::new(&path).exists() {
            return Some(path);
        }
    }
    None
}

pub fn lock_screen() -> bool {
    if command_exists("loginctl") && run_ok("loginctl", &["lock-session"]) {
        return true;
    }
    if command_exists("xdg-screensaver") && run_ok("xdg-screensaver", &["lock"]) {
        return true;
    }
    command_exists("gnome-screensaver-command") && run_ok("gnome-screensaver-command", &["-l"])
}

pub fn sleep_now() -> bool {
    command_exists("systemctl") && run_ok("systemctl", &["suspend"])
}

pub fn notify(title: &str, body: &str) -> bool {
    if !command_exists("notify-send") {
        return false;
    }
    run_ok(
        "notify-send",
        &[
            "--app-name=Jarvis",
            "--icon=dialog-information",
            title,
            body,
        ],
    )
}

pub fn clipboard_read() -> Option<String> {
    if in_wayland_session()
        && command_exists("wl-paste")
        && let Ok(out) = run("wl-paste", &["--no-newline"])
    {
        return Some(out);
    }
    if command_exists("xclip")
        && let Ok(out) = run("xclip", &["-selection", "clipboard", "-o"])
    {
        return Some(out);
    }
    if command_exists("xsel")
        && let Ok(out) = run("xsel", &["-ob"])
    {
        return Some(out);
    }
    None
}

pub fn clipboard_write(text: &str) -> bool {
    use std::io::Write;
    let write_via = |bin: &str, args: &[&str]| -> bool {
        if let Ok(mut child) = Command::new(bin)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(stdin) = child.stdin.as_mut() {
                let _ = stdin.write_all(text.as_bytes());
            }
            return child.wait().map(|s| s.success()).unwrap_or(false);
        }
        false
    };
    if in_wayland_session() && command_exists("wl-copy") && write_via("wl-copy", &[]) {
        return true;
    }
    if command_exists("xclip") && write_via("xclip", &["-selection", "clipboard"]) {
        return true;
    }
    command_exists("xsel") && write_via("xsel", &["-ib"])
}

pub fn system_info() -> String {
    let mut info = Vec::new();
    if let Ok(release) = std::fs::read_to_string("/etc/os-release") {
        for line in release.lines() {
            if let Some(name) = line.strip_prefix("PRETTY_NAME=") {
                info.push(format!("OS:{}", name.trim_matches('"')));
                break;
            }
        }
    }
    if let Ok(out) = Command::new("uname").arg("-rm").output() {
        info.push(format!(
            "Kernel:{}",
            String::from_utf8_lossy(&out.stdout).trim()
        ));
    }
    if info.is_empty() {
        "Информация недоступна".to_string()
    } else {
        info.join(", ")
    }
}

// =========================================================================
// Нативные приложения Apple-экосистемы на Linux не существуют — честно
// =========================================================================

pub fn send_message(to: &str, _text: &str) -> Result<String, String> {
    Err(format!(
        "Отправка сообщений через системное приложение не поддерживается на Linux ({to})"
    ))
}

/// Контактов, которым можно написать, на Linux нет: «Сообщения» — это
/// macOS. Писать можно только в Telegram.
pub fn known_contacts() -> Vec<String> {
    Vec::new()
}

pub fn add_note(_title: &str, _body: &str) -> Result<String, String> {
    Err("Заметки системного приложения не поддерживаются на Linux".to_string())
}

pub fn create_event(_title: &str, _date: &str, _time: &str) -> Result<String, String> {
    Err("Календарь системного приложения не поддерживается на Linux".to_string())
}
