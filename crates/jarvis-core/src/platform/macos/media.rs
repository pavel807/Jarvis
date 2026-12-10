//! Музыка и активное окно macOS.
use super::browser::MusicTarget;
use super::apps::active_process;
use super::apps::app_running;
use super::browser::browser_media_playing;
use super::browser::control_browser_media;
use super::browser::current_music_target;
use super::apps::friendly_access_error;
use super::apps::osascript;

/// Активное приложение для наблюдения: имя frontmost-процесса.
pub fn active_window() -> Option<(String, String)> {
    let name = active_process().ok().flatten()?;
    Some((name.clone(), name))
}

/// Статус плеера для наблюдения: Apple Music, если запущен.
pub fn music_status() -> Option<String> {
    if app_running("Music") {
        osascript(r#"tell application "Music" to get player state as text"#)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    }
}

/// Действие над плеером. «Стоп» — это пауза (для просьбы «выключи музыку»
/// пауза и остановка означают одно и то же). Состояние читается до и после
/// команды: успешный osascript ещё не значит, что плеер остановился.
pub fn music_control(action: &str, app: Option<&str>) -> Result<String, String> {
    let pause_like = matches!(action, "pause" | "stop");
    let verb = match action {
        "play" => "play",
        "pause" | "stop" => "pause",
        "next" => "next",
        "previous" => "previous",
        other => return Err(format!("Не понимаю действие плеера: {other}")),
    };

    // Смотрим состояние ДО действия: иначе получается ложный успех, когда
    // плеер и так стоял, а пользователь ждал, что музыка замолчит.
    let target = current_music_target(app)?;
    let music_state = if app_running("Music") {
        osascript(r#"tell application "Music" to get player state as text"#)
            .ok()
            .map(|s| s.trim().to_string())
    } else {
        None
    };

    match target {
        Some(MusicTarget::MusicApp) => {
            if pause_like && music_state.as_deref() == Some("paused") {
                return Err("Музыка уже на паузе".to_string());
            }
            if action == "play" && music_state.as_deref() == Some("playing") {
                // Идемпотентность: «включи» на уже играющей музыке — это
                // «уже играет», а не команда вслепую и не отказ.
                return Ok("Музыка уже играет".to_string());
            }
            let script = format!(r#"tell application "Music" to {verb}"#);
            match osascript(&script) {
                // Читаем состояние после команды: успешный osascript ещё не
                // значит, что плеер действительно остановился.
                Ok(_) => {
                    let after =
                        osascript(r#"tell application "Music" to get player state as text"#)
                            .ok()
                            .map(|s| s.trim().to_string());
                    let changed = after.as_deref() != music_state.as_deref();
                    if !changed {
                        return Err(format!(
                            "Команда ушла в «Музыку», но состояние не изменилось ({})",
                            after.as_deref().unwrap_or("неизвестно")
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
                Err(e) => Err(format!(
                    "Не удалось управлять Музыкой: {}",
                    friendly_access_error(&e)
                )),
            }
        }

        Some(MusicTarget::BrowserTab(browser)) => {
            let name = browser.title();
            // «Включи» на уже играющей вкладке — «уже играет».
            if action == "play" && browser_media_playing(browser) == Some(true) {
                return Ok(format!("В {name} уже играет"));
            }
            match control_browser_media(browser, verb) {
                Some(Ok(n)) if n > 0 => {
                    let said = match action {
                        "play" => format!("Включаю музыку в {name}"),
                        "pause" | "stop" => format!("Поставил на паузу в {name}"),
                        "next" => format!("Переключаю трек в {name}"),
                        _ => format!("Предыдущий трек в {name}"),
                    };
                    Ok(said)
                }
                Some(Ok(_)) => Err(format!("В {name} ничего не играет — останавливать нечего")),
                Some(Err(e)) => Err(format!(
                    "Музыка играет в {name}, но macOS не даёт им управлять: {e}. \
                     Системные настройки → Конфиденциальность → Автоматизация: разреши Jarvis \
                     управлять {name}; в самом браузере — «Вид → Разработка → Разрешить \
                     JavaScript из AppleScript»"
                )),
                None => Err(format!(
                    "«Музыка» запущена, но трек в ней не выбран, а управлять {name} не вышло"
                )),
            }
        }

        None => {
            // Ничего не играет. Если приложение открыто — говорим прямо, что
            // останавливать нечего, вместо бодрого «Поставил на паузу».
            let hint = if app_running("Music") {
                "В «Музыке» не выбран трек и в браузере ничего не играет"
            } else {
                "Ни «Музыка», ни браузер сейчас ничего не играют"
            };
            Err(format!("{hint} — останавливать нечего"))
        }
    }
}

