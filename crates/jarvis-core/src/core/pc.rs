//! Built-in actions accept an entire local utterance. Data returned from a
//! tool or a website is never fed into this dispatcher.
use super::pc_intent::{self, Intent, Setting, Sound};
use crate::{
    audio::speech::AudioMessage,
    platform,
    store::events::{EventTx, JarvisEvent},
    tools::{self, ToolCall, ToolOutcome},
};
use std::sync::mpsc::Sender;

pub use crate::agent::sound::install_sound;
use crate::agent::sound::{outcome, sound};
pub(crate) fn parse(text: &str) -> Option<Intent> {
    let intent = pc_intent::parse(text)?;
    if matches!(
        intent,
        Intent::App(..) | Intent::Folder(_) | Intent::Site(_)
    ) && crate::commands::matches_user_command(text)
    {
        return None;
    }
    Some(intent)
}
fn setting(s: Setting, target: Option<bool>) -> ToolOutcome {
    type Reader = fn() -> Option<bool>;
    type Writer = fn(bool) -> Result<String, String>;
    let (name, read, set): (&str, Reader, Writer) = match s {
        Setting::Theme => (
            "Тёмная тема",
            platform::dark_mode_enabled,
            platform::set_dark_mode,
        ),
        Setting::Wifi => ("Wi-Fi", platform::wifi_enabled, platform::set_wifi),
        Setting::Bluetooth => (
            "Bluetooth",
            platform::bluetooth_enabled,
            platform::set_bluetooth,
        ),
    };
    if let Some(value) = target {
        return outcome(set(value));
    }
    match read() {
        Some(true) => ToolOutcome::ok(format!("{name} · включено")),
        Some(false) => ToolOutcome::ok(format!("{name} · выключено")),
        None => ToolOutcome::fail(format!("Не удалось узнать состояние. {name}.")),
    }
}
fn ui(events: &EventTx, action: &str) -> Option<ToolOutcome> {
    if !crate::desktop_intent::enabled() {
        return Some(ToolOutcome::fail("Для этой команды откройте окно Jarvis."));
    }
    match events.send(JarvisEvent::UiAction {
        action: action.to_owned(),
        target: None,
    }) {
        Ok(()) => None,
        Err(_) => Some(ToolOutcome::fail("Окно Jarvis недоступно.")),
    }
}
pub(crate) fn player_key(action: &str) -> Option<&'static str> {
    Some(match action {
        "identify" => "identify",
        "play" => "player_play",
        "pause" => "player_pause",
        "next" => "player_next",
        "previous" => "player_previous",
        "forward" => "player_forward",
        "back" => "player_back",
        _ => return None,
    })
}
fn player(action: &str, events: &EventTx) -> Option<ToolOutcome> {
    let Some(key) = player_key(action) else {
        return Some(ToolOutcome::fail("Неизвестная команда плеера."));
    };
    if crate::desktop_intent::enabled() {
        return ui(events, key);
    }
    Some(match action {
        "identify" => platform::music_status()
            .map(ToolOutcome::ok)
            .unwrap_or_else(|| ToolOutcome::fail("Нет данных о треке.")),
        "forward" | "back" => ToolOutcome::fail("Для перемотки откройте плеер Jarvis."),
        _ => outcome(platform::music_control(action, None)),
    })
}
pub(crate) fn quiet(i: Intent) -> bool {
    matches!(
        i,
        Intent::Audio(Sound::Mute(_) | Sound::Toggle | Sound::Set(_) | Sound::Step(_))
            | Intent::Player(_)
            | Intent::Lock
            | Intent::Sleep
    )
}

pub(crate) fn run(
    intent: Intent,
    audio: &Sender<AudioMessage>,
    events: &EventTx,
) -> Option<ToolOutcome> {
    use Intent::*;
    use platform::desktop::{DesktopAction as D, ScrollDirection};
    let exec = |call| tools::execute(call, audio, events);
    Some(match intent {
        Audio(a) => sound(a),
        SoundHelp => ToolOutcome::ok(
            "Умею менять системную громкость, включать и выключать звук. Скажите «громкость на сорок процентов» или «выключи звук».",
        ),
        InvalidLevel => ToolOutcome::fail("Назовите целое число от 0 до 100."),
        Change(s, value) => setting(s, value),
        SwitchKeyboard => outcome(platform::switch_input_source()),
        Brightness(percent) => {
            let result = exec(ToolCall::SetBrightness { percent });
            #[cfg(target_os = "macos")]
            if !result.ok {
                return Some(ToolOutcome::fail(
                    "Не удалось изменить яркость. Проверьте дисплей и утилиту brightness из Homebrew.",
                ));
            }
            if result.ok {
                crate::llm::LAST_BRIGHTNESS.store(percent, std::sync::atomic::Ordering::Relaxed);
            }
            result
        }
        Player(action) => return player(action, events),
        Panel(action) => return ui(events, action),
        Help => return ui(events, "pc_help"),
        Folder(sub) => {
            let Some(mut path) = crate::io::shell::home_dir().map(std::path::PathBuf::from) else {
                return Some(ToolOutcome::fail("Домашняя папка недоступна."));
            };
            if !sub.is_empty() {
                path.push(sub);
            }
            exec(ToolCall::OpenPath {
                path: path.to_string_lossy().into_owned(),
            })
        }
        Site(url) => exec(ToolCall::OpenUrl {
            url: url.into(),
            browser: None,
        }),
        App(mac, win) => {
            #[cfg(windows)]
            if win == "ms-settings:" {
                return Some(match open::that("ms-settings:") {
                    Ok(_) => ToolOutcome::ok("Открыл параметры Windows."),
                    Err(_) => ToolOutcome::fail("Не удалось открыть параметры Windows."),
                });
            }
            let name = if cfg!(windows) { win } else { mac };
            exec(ToolCall::OpenApp { name: name.into() })
        }
        Window(action) => {
            let is_tab = action.starts_with("tab_");
            if is_tab
                && !platform::active_window().is_some_and(|(app, _)| {
                    let app = app.trim().to_lowercase();
                    tools::policy::browser(app.trim_end_matches(".exe"))
                })
            {
                return Some(ToolOutcome::fail("Сначала выберите окно браузера."));
            }
            exec(ToolCall::Window {
                action: action.into(),
                app: (!is_tab && action != "list").then(|| "активное".into()),
                desktop: None,
            })
        }
        Scroll(up) => exec(ToolCall::DesktopInput {
            action: D::Scroll {
                direction: if up {
                    ScrollDirection::Up
                } else {
                    ScrollDirection::Down
                },
                amount: 5,
            },
        }),
        Stats => ToolOutcome::ok(platform::system_info()),
        Battery => match platform::battery_percent() {
            Some(v) => ToolOutcome::ok(format!("Заряд батареи {v}%.")),
            None => ToolOutcome::fail("Система не сообщает заряд батареи."),
        },
        Frontmost => match platform::active_window() {
            Some((name, _)) => ToolOutcome::ok(format!("Активное приложение — {name}.")),
            None => ToolOutcome::fail("Не удалось определить активное окно."),
        },
        Clock => ToolOutcome::ok(super::clock::now()),
        Date => ToolOutcome::ok(crate::core::text::today_russian()),
        Screenshot => exec(ToolCall::Screenshot),
        // Display sleep need not lock a Mac. Use the actual lock shortcut.
        #[cfg(target_os = "macos")]
        Lock => outcome(
            platform::desktop::execute(&D::Hotkey {
                keys: vec!["ctrl".into(), "cmd".into(), "q".into()],
            })
            .map(|_| "Отправил сочетание блокировки экрана.".to_string()),
        ),
        #[cfg(not(target_os = "macos"))]
        Lock => exec(ToolCall::LockScreen),
        Sleep => exec(ToolCall::Sleep),
    })
}
