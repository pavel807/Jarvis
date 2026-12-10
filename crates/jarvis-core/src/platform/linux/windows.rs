//! Окна Linux: Hyprland, wmctrl, xdotool.
use std::time::Duration;
use super::apps::alias;
use crate::platform::command_exists;
use crate::platform::fuzzy_app_match;
use super::apps::in_wayland_session;
use crate::platform::process_matches;
use super::apps::run;
use super::apps::run_ok;

/// Жив ли процесс с точным именем: comm обрезается ядром до 15 символов,
/// поэтому проверяем и полное имя, и обрезанное.
pub(super) fn proc_alive_exact(probe: &str) -> bool {
    let comm = comm15(probe);
    run_ok("pgrep", &["-x", probe]) || (comm != probe && run_ok("pgrep", &["-x", &comm]))
}

pub(super) fn comm15(name: &str) -> String {
    name.chars().take(15).collect()
}

// =========================================================================
// Окна: wmctrl и xdotool
// =========================================================================

/// Окно из `wmctrl -lx`: id, WM_CLASS («instance.Class»), заголовок.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LinuxWindow {
    pub(super) id: String,
    pub(super) class: String,
    pub(super) title: String,
}

/// Разбор вывода `wmctrl -lx`:
/// `0x05600007  1 google-chrome.Google-chrome  host Заголовок окна`
pub(super) fn parse_wmctrl_lx(out: &str) -> Vec<LinuxWindow> {
    out.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let id = parts.next()?.to_string();
            if !id.starts_with("0x") {
                return None;
            }
            let _desktop = parts.next()?;
            let class = parts.next()?.to_string();
            let _host = parts.next()?;
            let title = parts.collect::<Vec<_>>().join(" ");
            Some(LinuxWindow { id, class, title })
        })
        .collect()
}

/// Класс окна в человеческие слова: «google-chrome.Google-chrome» →
/// [google chrome, Google chrome] — по ним и матчим просьбу.
pub(super) fn class_words(class: &str) -> Vec<String> {
    class
        .split(['.', '-', '_'])
        .map(|w| w.trim().to_string())
        .filter(|w| w.len() >= 2)
        .collect()
}

pub(super) fn window_matches(window: &LinuxWindow, want: &str) -> bool {
    let words = class_words(&window.class);
    words.iter().any(|w| process_matches(w, want))
        || process_matches(&window.title, want)
        || alias(want).is_some_and(|target| {
            words.iter().any(|w| process_matches(w, target))
                || process_matches(&window.title, target)
        })
}

// =========================================================================
// Hyprland (Wayland): IPC `hyprctl` — единственный источник окон в
// чистой Wayland-сессии, wmctrl/xdotool туда не смотрят.
// =========================================================================

/// Управление окном на Hyprland через hl.dsp.* диспетчеры. Возвращает
/// Some(ответ) для обработанных действий, None — пусть идёт старый путь.
pub(super) fn hyprland_window_control(action: &str, app: Option<&str>) -> Option<String> {
    let action = action.trim().to_lowercase();
    // У movetodesktop номер стола в конце строки действия — оставляем его:
    // выбор окна идёт по глаголу, номер нужен самому действию.
    let verb = action.split_whitespace().next().unwrap_or("");
    match verb {
        "close" | "minimize" | "maximize" | "fullscreen" | "restore" | "focus"
        | "movetodesktop" | "half_left" | "half_right" | "tab_close" | "tab_close_all"
        | "tab_restore" | "tab_next" | "tab_prev" | "tab_new" | "window_next" | "window_prev" => {}
        _ => return None,
    }
    let is_self = app.is_some() && crate::platform::is_self_window_target(app.unwrap_or(""));
    let target = match app {
        Some(wanted)
            if is_self
                || [
                    "активное",
                    "активную",
                    "активный",
                    "это",
                    "текущее",
                    "active",
                ]
                .contains(&wanted.trim().to_lowercase().as_str()) =>
        {
            // Своё окно ищем по классу, «активное» — по активному.
            if is_self {
                wmctrl_windows()?.into_iter().find(|w| {
                    class_words(&w.class)
                        .iter()
                        .any(|c| c.to_lowercase().contains("jarvis"))
                })
            } else {
                let out = run("hyprctl", &["-j", "activewindow"]).ok()?;
                parse_hypr_single(&out)
            }
        }
        Some(wanted) => find_window(wanted),
        None => wmctrl_windows()?.into_iter().find(|w| {
            class_words(&w.class)
                .iter()
                .any(|c| c.to_lowercase().contains("jarvis"))
        }),
    };
    let Some(window) = target else {
        let name = app.unwrap_or("окно");
        if is_self {
            return Some("Не нашёл своё окно — я в фоне. Скажи, чьё окно трогать".to_string());
        }
        return Some(format!("Приложение {name} не найдено среди открытых"));
    };
    Some(hyprland_window_action(&window, &action))
}

/// Действие над уже найденным окном Hyprland. Вынесено отдельно: выбор
/// конкретного окна приходит из интерфейса уже с заголовком, а не с именем
/// приложения.
pub(super) fn hyprland_window_action(window: &LinuxWindow, action: &str) -> String {
    let action = action.trim().to_lowercase();
    let addr = window.id.clone();
    let title = if window.title.trim().is_empty() {
        window.class.clone()
    } else {
        window.title.clone()
    };
    let sel = format!("address:{addr}");

    // Матч по глаголу: у movetodesktop номер стола в конце строки действия.
    let verb = action.split_whitespace().next().unwrap_or("");
    match verb {
        "close" => {
            let ok = run_ok(
                "hyprctl",
                &["dispatch", &format!("hl.dsp.window.close(\"{sel}\")")],
            );
            // Верификация: окно обязано исчезнуть из списка. Приложения
            // выходят не мгновенно — окно верификации до 4 секунд.
            for _ in 0..10 {
                if !hypr_window_exists(&addr) {
                    return format!("Закрыл окно {title}");
                }
                std::thread::sleep(Duration::from_millis(400));
            }
            let _ = ok;
            format!("Окно {title} не закрылось — приложение отказалось")
        }
        "minimize" => {
            // В Hyprland нет настоящего минимизирования: окно уезжает в
            // служебный воркспейс «hidden» — из интерфейса это и есть свернуть.
            let ok = run_ok(
                "hyprctl",
                &[
                    "dispatch",
                    &format!(
                        "hl.dsp.window.move({{ workspace = \"special:hidden\", window = \"{sel}\" }})"
                    ),
                ],
            );
            for _ in 0..6 {
                match hypr_window_state(&addr) {
                    Some((true, ws, _)) if ws.starts_with("special") => {
                        return format!("Свернул окно {title}");
                    }
                    _ => std::thread::sleep(Duration::from_millis(400)),
                }
            }
            let _ = ok;
            format!("Окно {title} не свернулось")
        }
        "maximize" | "fullscreen" => {
            let mode = if action == "fullscreen" {
                "fullscreen"
            } else {
                "maximized"
            };
            let before = hypr_window_state(&addr).map(|(_, _, fs)| fs).unwrap_or(0);
            run_ok(
                "hyprctl",
                &[
                    "dispatch",
                    &format!(
                        "hl.dsp.window.fullscreen({{ window = \"{sel}\", mode = \"{mode}\", action = \"toggle\" }})"
                    ),
                ],
            );
            let after = hypr_window_state(&addr).map(|(_, _, fs)| fs).unwrap_or(0);
            if before == 0 && after != 0 {
                format!(
                    "{} окно {title}",
                    if mode == "fullscreen" {
                        "Развернул на весь экран"
                    } else {
                        "Развёрнул до максимума"
                    }
                )
            } else if before != 0 && after == 0 {
                format!("Вернул окно {title} к обычному виду")
            } else {
                format!("Окно {title}: состояние экрана не изменилось")
            }
        }
        "restore" => {
            let (exists, ws, fs) = hypr_window_state(&addr).unwrap_or((false, String::new(), 0));
            if !exists {
                return format!("Окно {title} уже закрыто");
            }
            if ws.starts_with("special") {
                // Вернуть из свёрнутого: на текущий воркспейс.
                let current = run("hyprctl", &["-j", "activeworkspace"])
                    .ok()
                    .and_then(|out| serde_json::from_str::<serde_json::Value>(&out).ok())
                    .and_then(|v| v.get("name")?.as_str().map(|s| s.to_string()))
                    .unwrap_or_else(|| "1".to_string());
                run_ok(
                    "hyprctl",
                    &[
                        "dispatch",
                        &format!(
                            "hl.dsp.window.move({{ workspace = \"{current}\", window = \"{sel}\" }})"
                        ),
                    ],
                );
                return match hypr_window_state(&addr) {
                    Some((true, ws2, _)) if !ws2.starts_with("special") => {
                        format!("Вернул окно {title}")
                    }
                    _ => format!("Окно {title} не вернулось"),
                };
            }
            if fs != 0 {
                // unset у Hyprland 0.56 не снимает разворот — снимает toggle,
                // в том же режиме, в котором окно было развёрнуто.
                let mode = if fs == 2 { "fullscreen" } else { "maximized" };
                run_ok(
                    "hyprctl",
                    &[
                        "dispatch",
                        &format!(
                            "hl.dsp.window.fullscreen({{ window = \"{sel}\", mode = \"{mode}\", action = \"toggle\" }})"
                        ),
                    ],
                );
                // Hyprland применяет диспетчер асинхронно: читаем с ретраем.
                for _ in 0..6 {
                    match hypr_window_state(&addr) {
                        Some((true, _, fs2)) if fs2 == 0 => {
                            return format!("Вернул окно {title} к обычному виду");
                        }
                        _ => std::thread::sleep(Duration::from_millis(300)),
                    }
                }
                return format!("Окно {title} не вернулось к обычному виду");
            }
            format!("Окно {title} уже в обычном виде")
        }
        "focus" => {
            let ok = run_ok(
                "hyprctl",
                &[
                    "dispatch",
                    &format!("hl.dsp.focus({{ window = \"{sel}\" }})"),
                ],
            );
            let _ = run_ok(
                "hyprctl",
                &[
                    "dispatch",
                    &format!(
                        "hl.dsp.window.alter_zorder({{ mode = \"top\", window = \"{sel}\" }})"
                    ),
                ],
            );
            let active = run("hyprctl", &["-j", "activewindow"])
                .ok()
                .and_then(|out| parse_hypr_single(&out))
                .map(|w| w.id);
            if active.as_deref() == Some(addr.as_str()) {
                format!("Переключился на {title}")
            } else {
                let _ = ok;
                format!("Окно {title} не вышло на передний план")
            }
        }
        "movetodesktop" => {
            // Номер стола приходит в строке действия: «movetodesktop 3».
            match action.split_whitespace().nth(1).and_then(desktop_number) {
                Some(target) => {
                    run_ok(
                        "hyprctl",
                        &[
                            "dispatch",
                            &format!(
                                "hl.dsp.window.move({{ workspace = \"{target}\", window = \"{sel}\" }})"
                            ),
                        ],
                    );
                    // Верификация: окно обязано оказаться на столе N.
                    for _ in 0..6 {
                        if let Some((true, ws, _)) = hypr_window_state(&addr)
                            && ws == target.to_string()
                        {
                            return format!("Перенёс окно {title} на стол {target}");
                        }
                        std::thread::sleep(Duration::from_millis(300));
                    }
                    format!("Окно {title} не доехало до стола {target}")
                }
                None => "Не понял, на какой стол перенести — назови номер".to_string(),
            }
        }
        "half_left" | "half_right" => hypr_window_half(&addr, &title, action == "half_left"),
        // «Переключи окно» — перенос фокуса по направлению, как alt-tab.
        // Успех = активным стал ДРУГОЙ адрес окна.
        "window_next" | "window_prev" => {
            let dir = if verb == "window_next" { "r" } else { "l" };
            let before = run("hyprctl", &["-j", "activewindow"])
                .ok()
                .and_then(|out| parse_hypr_single(&out))
                .map(|w| w.id);
            run_ok(
                "hyprctl",
                &[
                    "dispatch",
                    &format!("hl.dsp.focus({{ direction = \"{dir}\" }})"),
                ],
            );
            for _ in 0..5 {
                let now = run("hyprctl", &["-j", "activewindow"])
                    .ok()
                    .and_then(|out| parse_hypr_single(&out))
                    .map(|w| w.id);
                if let Some(now) = now
                    && now != before.as_deref().unwrap_or("")
                {
                    return "Переключил окно".to_string();
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            "Соседнее окно не нашлось".to_string()
        }
        // Вкладки браузера — не действие композитора, а сочетания клавиш
        // в целевое окно. Работает с любым браузером: это их стандартные
        // хоткеи, названий терминалов и браузеров не требуется.
        "tab_close" | "tab_close_all" | "tab_restore" | "tab_next" | "tab_prev" | "tab_new" => {
            let keys: &[&str] = match verb {
                "tab_close" => &["CTRL", "W"],
                "tab_close_all" => &["CTRL", "SHIFT", "W"],
                "tab_restore" => &["CTRL", "SHIFT", "T"],
                "tab_new" => &["CTRL", "T"],
                "tab_next" => &["CTRL", "TAB"],
                _ => &["CTRL", "SHIFT", "TAB"],
            };
            // Фокус нужен только если цель ещё не активна: повторный
            // focus на активное окно на мгновение сбивает клавиатурный
            // фокус композитора, и синтетические клавиши теряются
            // (проверено живьём). После смены фокуса пауза обязательна:
            // клавиатура коммитится не мгновенно.
            let already_active = run("hyprctl", &["-j", "activewindow"])
                .ok()
                .and_then(|out| parse_hypr_single(&out))
                .map(|w| w.id == addr)
                .unwrap_or(false);
            if !already_active {
                run_ok(
                    "hyprctl",
                    &[
                        "dispatch",
                        &format!("hl.dsp.focus({{ window = \"{sel}\" }})"),
                    ],
                );
                std::thread::sleep(Duration::from_millis(600));
            }
            let sent = crate::platform::desktop::execute(
                &crate::platform::desktop::DesktopAction::Hotkey {
                    keys: keys.iter().map(|s| s.to_string()).collect(),
                },
            );
            if sent.is_err() {
                return format!("Не смог отправить сочетание клавиш в {title}");
            }
            // Верификация — наблюдаемое следствие: заголовок вкладки
            // обязан измениться, последняя вкладка закрывает всё окно.
            // Хром применяет сочетание неспешно: окно наблюдения до 4с.
            for _ in 0..10 {
                std::thread::sleep(Duration::from_millis(400));
                if !hypr_window_exists(&addr) {
                    return match verb {
                        "tab_close" => format!("Закрыл вкладку {title} — окно целиком"),
                        _ => format!("Закрыл {title} вместе со всеми вкладками"),
                    };
                }
                if let Some(now) = hypr_window_title(&addr)
                    && now != title
                {
                    return match verb {
                        "tab_close" => format!("Закрыл вкладку — теперь открыта «{now}»"),
                        "tab_restore" => format!("Вернул закрытую вкладку — открылась «{now}»"),
                        "tab_new" => format!("Открыл новую вкладку «{now}»"),
                        _ => format!("Переключил вкладку — открыта «{now}»"),
                    };
                }
            }
            // Открытие вкладки может не менять заголовок: если активная
            // вкладка уже «Новая вкладка», новая выглядит так же (проверено
            // живьём на Chromium). Тогда сочетание доставлено — считаем
            // успех; заголовок не про «новую вкладку» — честный отказ.
            if verb == "tab_new" {
                let t = title.to_lowercase();
                if t.contains("новая вкладка") || t.contains("new tab") {
                    return format!("Открыл новую вкладку в {title}");
                }
            }
            "Вкладка не изменилась: окно на месте, заголовок прежний".to_string()
        }
        other => format!("Не могу выполнить действие с окном: {other}"),
    }
}

/// Номер стола из аргумента: «3», «стол 3», «3:рабочий» — берём первый
/// чисто цифровой токен.
pub(super) fn desktop_number(arg: &str) -> Option<u32> {
    arg.split_whitespace()
        .find(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()))
        .and_then(|t| t.parse().ok())
}

/// Разбор строки действия «глагол номер»: номер приезжает на платформу
/// внутри действия («desktop 3»).
pub(super) fn split_action_number(action: &str) -> (&str, Option<&str>) {
    match action.trim().split_once(' ') {
        Some((verb, rest)) => (verb, Some(rest.trim())),
        None => (action.trim(), None),
    }
}

/// «Открой стол N»: hl.dsp.focus сам создаёт стол, если его ещё нет.
pub(super) fn hypr_desktop_switch(number: Option<&str>) -> String {
    let Some(target) = number.and_then(desktop_number) else {
        return "Не понял, на какой стол перейти — назови номер".to_string();
    };
    run_ok(
        "hyprctl",
        &[
            "dispatch",
            &format!("hl.dsp.focus({{ workspace = {target} }})"),
        ],
    );
    for _ in 0..5 {
        let active = run("hyprctl", &["-j", "activeworkspace"])
            .ok()
            .and_then(|out| serde_json::from_str::<serde_json::Value>(&out).ok())
            .and_then(|v| v.get("id")?.as_i64());
        if active == Some(target as i64) {
            return format!("Переключился на стол {target}");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    format!("Не переключился на стол {target}")
}

/// Соседний стол: «следующий/предыдущий». Вперёд — селектор r+1
/// композитора, назад — номер минус единица (l+1 в 0.56 не работает).
pub(super) fn hypr_desktop_step(step: i64) -> String {
    let current = run("hyprctl", &["-j", "activeworkspace"])
        .ok()
        .and_then(|out| serde_json::from_str::<serde_json::Value>(&out).ok())
        .and_then(|v| v.get("id")?.as_i64());
    let Some(current) = current else {
        return "Не смог узнать текущий стол".to_string();
    };
    if step < 0 && current <= 1 {
        return "Ты уже на первом столе".to_string();
    }
    let target = if step > 0 {
        "r+1".to_string()
    } else {
        (current - 1).to_string()
    };
    run_ok(
        "hyprctl",
        &[
            "dispatch",
            &format!("hl.dsp.focus({{ workspace = \"{target}\" }})"),
        ],
    );
    for _ in 0..5 {
        let active = run("hyprctl", &["-j", "activeworkspace"])
            .ok()
            .and_then(|out| serde_json::from_str::<serde_json::Value>(&out).ok())
            .and_then(|v| v.get("id")?.as_i64());
        if let Some(active) = active
            && active != current
        {
            return format!("Переключился на стол {active}");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    "Соседний стол не переключился".to_string()
}

/// «Сверни все окна»: каждое видимое окно уезжает в special:hidden —
/// тот же приём, что и одиночное «сверни», но по всем окнам разом.
pub(super) fn hypr_minimize_all() -> String {
    let v = match run("hyprctl", &["-j", "clients"])
        .ok()
        .and_then(|out| serde_json::from_str::<serde_json::Value>(&out).ok())
        .and_then(|v| v.as_array().map(|a| a.clone()))
    {
        Some(v) => v,
        None => return "Не смог прочитать список окон".to_string(),
    };
    let visible: Vec<String> = v
        .iter()
        .filter_map(|w| {
            let id = w.get("workspace")?.get("id")?.as_i64()?;
            if id < 1 {
                return None;
            }
            w.get("address")?.as_str().map(|a| a.to_string())
        })
        .collect();
    if visible.is_empty() {
        return "Все окна уже свернуты — рабочий стол чист".to_string();
    }
    let count = visible.len();
    for addr in &visible {
        run_ok(
            "hyprctl",
            &[
                "dispatch",
                &format!(
                    "hl.dsp.window.move({{ workspace = \"special:hidden\", window = \"address:{addr}\" }})"
                ),
            ],
        );
    }
    for _ in 0..5 {
        if hypr_visible_windows() == 0 {
            return format!("Свернул все окна ({count}) — рабочий стол чист");
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    "Не все окна свернулись".to_string()
}

/// Сколько окон сейчас на обычных столах (специальные — отрицательные id).
pub(super) fn hypr_visible_windows() -> usize {
    run("hyprctl", &["-j", "clients"])
        .ok()
        .and_then(|out| serde_json::from_str::<serde_json::Value>(&out).ok())
        .and_then(|v| v.as_array().map(|a| a.clone()))
        .map(|list| {
            list.iter()
                .filter(|w| {
                    w.get("workspace")
                        .and_then(|ws| ws.get("id"))
                        .and_then(|id| id.as_i64())
                        .unwrap_or(0)
                        >= 1
                })
                .count()
        })
        .unwrap_or(0)
}

/// Геометрия окна из IPC: (позиция, размер) в пикселях.
pub(super) fn hypr_window_geometry(addr: &str) -> Option<((i64, i64), (i64, i64))> {
    let out = run("hyprctl", &["-j", "clients"]).ok()?;
    let v: serde_json::Value = serde_json::from_str(&out).ok()?;
    for w in v.as_array()? {
        if w.get("address")?.as_str()? == addr {
            let nums = |key: &str| -> Option<Vec<i64>> {
                w.get(key)
                    .and_then(|a| a.as_array())
                    .map(|a| a.iter().filter_map(|n| n.as_i64()).collect())
            };
            let at = nums("at")?;
            let size = nums("size")?;
            if at.len() == 2 && size.len() == 2 {
                return Some(((at[0], at[1]), (size[0], size[1])));
            }
            return None;
        }
    }
    None
}

/// Плавает ли окно (float — переключатель, поэтому спрашиваем до вызова).
pub(super) fn hypr_window_is_floating(addr: &str) -> bool {
    let out = match run("hyprctl", &["-j", "clients"]) {
        Ok(o) => o,
        Err(_) => return false,
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) else {
        return false;
    };
    let empty = Vec::new();
    for w in v.as_array().unwrap_or(&empty) {
        if w.get("address").and_then(|a| a.as_str()) == Some(addr) {
            return w.get("floating").and_then(|f| f.as_bool()).unwrap_or(false);
        }
    }
    false
}

/// Половина экрана: окно становится плавающим с точной геометрией.
/// Порядок проверен живьём (Hyprland 0.56, Lua-диспетчеры): resize задаёт
/// размер и центрирует окно, поэтому после него — move в угол; float —
/// toggle, плаваем только тайловое окно.
pub(super) fn hypr_window_half(addr: &str, title: &str, left: bool) -> String {
    let sel = format!("address:{addr}");
    let (mon_w, mon_h, top) = hypr_monitor_usable();
    let w = (mon_w / 2).max(200);
    let h = mon_h.saturating_sub(top).max(200);
    let x = if left { 0 } else { mon_w / 2 };
    if !hypr_window_is_floating(addr) {
        run_ok(
            "hyprctl",
            &[
                "dispatch",
                &format!("hl.dsp.window.float({{ window = \"{sel}\" }})"),
            ],
        );
    }
    run_ok(
        "hyprctl",
        &[
            "dispatch",
            &format!("hl.dsp.window.resize({{ x = {w}, y = {h}, window = \"{sel}\" }})"),
        ],
    );
    run_ok(
        "hyprctl",
        &[
            "dispatch",
            &format!("hl.dsp.window.move({{ x = {x}, y = {top}, window = \"{sel}\" }})"),
        ],
    );
    for _ in 0..5 {
        if let Some(((ax, ay), (sw, sh))) = hypr_window_geometry(addr) {
            let ok_pos = (ax - x as i64).abs() <= 4 && (ay - top as i64).abs() <= 4;
            let ok_size = (sw - w as i64).abs() <= 4 && (sh - h as i64).abs() <= 4;
            if ok_pos && ok_size {
                let side = if left { "левую" } else { "правую" };
                return format!("Разместил окно {title} на {side} половину экрана");
            }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    format!("Окно {title} не встало на половину экрана")
}

/// Размеры сфокусированного монитора и верхний резерв (панель).
/// Порядок в reserved — [left, top, right, bottom]: проверено живьём,
/// верхняя панель Omarchy резервирует 26 px во втором элементе.
pub(super) fn hypr_monitor_usable() -> (u32, u32, u32) {
    let fallback = (1920, 1080, 0);
    let Some(out) = run("hyprctl", &["-j", "monitors"]).ok() else {
        return fallback;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) else {
        return fallback;
    };
    let empty = Vec::new();
    for m in v.as_array().unwrap_or(&empty) {
        let focused = m.get("focused").and_then(|f| f.as_bool()).unwrap_or(false);
        if !focused {
            continue;
        }
        let width = m.get("width").and_then(|n| n.as_u64()).unwrap_or(1920) as u32;
        let height = m.get("height").and_then(|n| n.as_u64()).unwrap_or(1080) as u32;
        let top = m
            .get("reserved")
            .and_then(|r| r.as_array())
            .and_then(|r| r.get(1))
            .and_then(|n| n.as_u64())
            .unwrap_or(0) as u32;
        // Страховка от кривых значений: резервы не съедают полэкрана.
        let top = top.min(height / 3);
        return (width, height, top);
    }
    fallback
}

/// Заголовок окна из IPC — наблюдаемое следствие для вкладок.
pub(super) fn hypr_window_title(addr: &str) -> Option<String> {
    let out = run("hyprctl", &["-j", "clients"]).ok()?;
    let v: serde_json::Value = serde_json::from_str(&out).ok()?;
    for w in v.as_array()? {
        if w.get("address")?.as_str()? == addr {
            return w
                .get("title")
                .and_then(|t| t.as_str())
                .map(|t| t.trim().to_string());
        }
    }
    None
}

/// Состояние окна из IPC: (существует, имя воркспейса, fullscreen 0/1/2).
pub(super) fn hypr_window_state(addr: &str) -> Option<(bool, String, i64)> {
    let out = run("hyprctl", &["-j", "clients"]).ok()?;
    let v: serde_json::Value = serde_json::from_str(&out).ok()?;
    for w in v.as_array()? {
        if w.get("address")?.as_str()? == addr {
            return Some((
                true,
                w.get("workspace")
                    .and_then(|ws| ws.get("name"))
                    .and_then(|n| n.as_str())
                    .unwrap_or("")
                    .to_string(),
                w.get("fullscreen").and_then(|f| f.as_i64()).unwrap_or(0),
            ));
        }
    }
    Some((false, String::new(), 0))
}

pub(super) fn hypr_window_exists(addr: &str) -> bool {
    matches!(hypr_window_state(addr), Some((true, _, _)))
}

/// Одно окно из `hyprctl -j activewindow`.
pub(super) fn parse_hypr_single(out: &str) -> Option<LinuxWindow> {
    let v: serde_json::Value = serde_json::from_str(out).ok()?;
    let class = v.get("class")?.as_str()?.to_string();
    let title = v.get("title")?.as_str()?.to_string();
    let id = v
        .get("address")
        .and_then(|a| a.as_str())
        .unwrap_or("")
        .to_string();
    Some(LinuxWindow { id, class, title })
}

/// Разбор `hyprctl clients -j` (JSON): класс и заголовок видимых окон.
pub(super) fn parse_hypr_clients(out: &str) -> Vec<LinuxWindow> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(out) else {
        return Vec::new();
    };
    v.as_array()
        .map(|arr| {
            arr.iter()
                .filter(|w| {
                    // Скрытые и служебные окна наблюдению не нужны.
                    w.get("hidden").and_then(|h| h.as_bool()) != Some(true)
                        && w.get("mapped").and_then(|m| m.as_bool()) != Some(false)
                })
                .filter_map(|w| {
                    let class = w.get("class")?.as_str()?.to_string();
                    let title = w.get("title")?.as_str()?.to_string();
                    let id = w
                        .get("address")
                        .and_then(|a| a.as_str())
                        .unwrap_or("")
                        .to_string();
                    Some(LinuxWindow { id, class, title })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn wayland_session_env() -> bool {
    in_wayland_session()
}

pub(super) fn hyprctl_windows() -> Option<Vec<LinuxWindow>> {
    let out = run("hyprctl", &["clients", "-j"]).ok()?;
    // Валидный JSON — массив или объект; мусор (ошибка IPC) — нет.
    (out.starts_with('[') || out.starts_with('{')).then(|| parse_hypr_clients(&out))
}

pub(super) fn hyprctl_active() -> Option<LinuxWindow> {
    let out = run("hyprctl", &["activewindow", "-j"]).ok()?;
    if !out.starts_with('{') || out.trim().is_empty() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(&out).ok()?;
    let class = v.get("class")?.as_str()?.to_string();
    let title = v.get("title")?.as_str()?.to_string();
    let id = v
        .get("address")
        .and_then(|a| a.as_str())
        .unwrap_or("")
        .to_string();
    Some(LinuxWindow { id, class, title })
}

pub(super) fn wmctrl_windows() -> Option<Vec<LinuxWindow>> {
    // Wayland: сначала Hyprland IPC, wmctrl там не видит ничего.
    if wayland_session_env() {
        if let Some(windows) = hyprctl_windows() {
            return Some(windows);
        }
    }
    run("wmctrl", &["-lx"])
        .ok()
        .map(|out| parse_wmctrl_lx(&out))
}

pub(super) fn xdotool_search(flag: &str, pattern: &str) -> Option<Vec<String>> {
    run("xdotool", &["search", "--onlyvisible", flag, pattern])
        .ok()
        .map(|out| {
            out.lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
}

/// Активное окно: id и заголовок. На Hyprland — IPC; xdotool точнее на X11;
/// xprop — запасной путь.
pub fn active_window() -> Option<(String, String)> {
    if wayland_session_env() {
        if let Some(w) = hyprctl_active() {
            return Some((w.class, w.title));
        }
    }
    if command_exists("xdotool") {
        // Без `?`: неудача xdotool не должна закрывать путь к xprop.
        if let Ok(id) = run("xdotool", &["getactivewindow"]) {
            if !id.is_empty() {
                let title = run("xdotool", &["getwindowname", &id]).unwrap_or_default();
                return Some((id, title));
            }
        }
    }
    if command_exists("xprop") {
        let root = run("xprop", &["-root", "_NET_ACTIVE_WINDOW"]).ok()?;
        let id = root.split_whitespace().last()?.to_string();
        if id == "0x0" {
            return None;
        }
        let name = run("xprop", &["-id", &id, "_NET_WM_NAME"]).unwrap_or_default();
        let title = name
            .split_once("= ")
            .map(|(_, t)| t.trim_matches('"').to_string())
            .unwrap_or_default();
        return Some((id, title));
    }
    None
}

pub(super) fn wayland_limitation() -> &'static str {
    if in_wayland_session() {
        " (в сессии Wayland видны только X11-окна; для полного управления окнами нужна X11-сессия)"
    } else {
        ""
    }
}

pub(super) fn missing_tools_message() -> String {
    if in_wayland_session() {
        "Не могу управлять окнами в сессии Wayland: нужен wmctrl (X11) или xdotool — \
         sudo apt install wmctrl xdotool; для полного управления войди в X11-сессию"
            .to_string()
    } else {
        "Не могу управлять окнами: нужен wmctrl или xdotool — sudo apt install wmctrl xdotool"
            .to_string()
    }
}

/// Поиск по окнам через wmctrl: точное совпадение класса, потом заголовка,
/// потом словарь алиасов, потом нечётко по смыслу.
pub(super) fn find_window_wmctrl(want: &str) -> Option<LinuxWindow> {
    let windows = wmctrl_windows()?;
    let find = |pred: &dyn Fn(&LinuxWindow) -> bool| windows.iter().find(|w| pred(w)).cloned();
    let want_lower = want.to_lowercase();
    find(&|w| {
        class_words(&w.class)
            .iter()
            .any(|c| c.to_lowercase() == want_lower)
    })
    .or_else(|| find(&|w| w.title.to_lowercase().contains(&want_lower)))
    .or_else(|| find(&|w| window_matches(w, want)))
    .or_else(|| {
        // Нечёткий подбор по заголовкам — как fuzzy_app_match на macOS.
        let titles: Vec<String> = windows.iter().map(|w| w.title.clone()).collect();
        fuzzy_app_match(want, &titles)
            .and_then(|hit| windows.iter().find(|w| w.title == hit).cloned())
    })
}

/// Запасной поиск через xdotool (когда wmctrl нет): окна ищутся по заголовку,
/// плюс проба по словарю алиасов — «хром» тоже найдётся. Класс окна xdotool
/// не отдаёт, поэтому сверяемся с заголовком.
pub(super) fn find_window_xdotool(want: &str) -> Option<LinuxWindow> {
    if !command_exists("xdotool") {
        return None;
    }
    let mut patterns = vec![want.to_string()];
    if let Some(target) = alias(want) {
        patterns.push(target.to_string());
    }
    for pattern in patterns {
        if let Some(ids) = xdotool_search("--name", &pattern) {
            if let Some(id) = ids.into_iter().next() {
                let title = run("xdotool", &["getwindowname", &id]).unwrap_or_default();
                return Some(LinuxWindow {
                    id,
                    class: String::new(),
                    title,
                });
            }
        }
    }
    None
}

/// Найти окно приложения: основной путь — wmctrl, запасной — xdotool.
pub(super) fn find_window(want: &str) -> Option<LinuxWindow> {
    // Список окон уже ходит через Hyprland IPC на Wayland — затвор на
    // наличие бинарника wmctrl тут не нужен и ломал поиск целиком.
    if let Some(window) = find_window_wmctrl(want) {
        return Some(window);
    }
    find_window_xdotool(want)
}

/// Запустить действие wmctrl над окном, вернуть человеческий итог.
pub(super) fn wmctrl_action(id: &str, states_add: &[&str], states_remove: &[&str]) -> bool {
    let mut ok = true;
    if !states_remove.is_empty() {
        let spec = format!("remove,{}", states_remove.join(","));
        ok &= run_ok("wmctrl", &["-i", "-r", id, "-b", &spec]);
    }
    if !states_add.is_empty() {
        let spec = format!("add,{}", states_add.join(","));
        ok &= run_ok("wmctrl", &["-i", "-r", id, "-b", &spec]);
    }
    ok
}

/// Проверка состояния окна через _NET_WM_STATE (если есть xprop): «свернулось
/// ли», «развернулось ли» — по факту, а не по коду возврата.
pub(super) fn window_state_has(id: &str, state: &str) -> Option<bool> {
    if !command_exists("xprop") {
        return None;
    }
    let out = run("xprop", &["-id", id, "_NET_WM_STATE"]).ok()?;
    Some(out.to_lowercase().contains(&state.to_lowercase()))
}

pub(super) fn do_window_action(id: &str, name: &str, action: &str) -> String {
    let has_wmctrl = command_exists("wmctrl");
    let has_xdotool = command_exists("xdotool");

    match action {
        "minimize" => {
            // Пробуем оба инструмента: установленный xdotool может не сработать
            // (например, окно XWayland), и wmctrl остаётся запасным.
            let ok = (has_xdotool && run_ok("xdotool", &["windowminimize", id]))
                || (has_wmctrl && wmctrl_action(id, &["hidden"], &[]));
            if ok {
                format!("свернул окно {name}")
            } else {
                format!("Не удалось свернуть окно {name}")
            }
        }
        "maximize" => {
            if !has_wmctrl {
                return "Не могу развернуть окно без wmctrl — sudo apt install wmctrl".to_string();
            }
            let _ = run("wmctrl", &["-i", "-a", id]);
            let ok = wmctrl_action(id, &["maximized_vert", "maximized_horz"], &["hidden"]);
            match (ok, window_state_has(id, "_NET_WM_STATE_MAXIMIZED")) {
                (true, Some(true)) => format!("развернул окно {name}"),
                (true, Some(false)) => format!(
                    "Не удалось развернуть окно {name}: команда ушла, но состояние не изменилось"
                ),
                (true, None) => format!("развернул окно {name}"),
                (false, _) => format!("Не удалось развернуть окно {name}"),
            }
        }
        "fullscreen" => {
            if !has_wmctrl {
                return "Не могу включить полный экран без wmctrl — sudo apt install wmctrl"
                    .to_string();
            }
            let _ = run("wmctrl", &["-i", "-a", id]);
            let ok = wmctrl_action(id, &["fullscreen"], &[]);
            match (ok, window_state_has(id, "_NET_WM_STATE_FULLSCREEN")) {
                (true, Some(true)) => format!("включил полный экран {name}"),
                (true, Some(false)) => format!(
                    "Не удалось включить полный экран {name}: команда ушла, но состояние не изменилось"
                ),
                (true, None) => format!("включил полный экран {name}"),
                (false, _) => format!("Не удалось включить полный экран {name}"),
            }
        }
        "restore" => {
            if !has_wmctrl {
                return "Не могу вернуть окно без wmctrl — sudo apt install wmctrl".to_string();
            }
            let ok = wmctrl_action(
                id,
                &[],
                &["fullscreen", "maximized_vert", "maximized_horz", "hidden"],
            );
            let _ = run("wmctrl", &["-i", "-a", id]);
            if ok {
                format!("вернул окно {name} в обычный размер")
            } else {
                format!("Не удалось вернуть окно {name} в обычный размер")
            }
        }
        "close" => {
            let ok = (has_xdotool && run_ok("xdotool", &["windowclose", id]))
                || (has_wmctrl && run_ok("wmctrl", &["-i", "-c", id]));
            if ok {
                format!("закрыл окно {name}")
            } else {
                format!("Не удалось закрыть окно {name}")
            }
        }
        "focus" => {
            let ok = if has_wmctrl {
                run_ok("wmctrl", &["-i", "-a", id])
            } else {
                run_ok("xdotool", &["windowactivate", id])
            };
            if ok {
                format!("Переключился на {name}")
            } else {
                format!("Не удалось переключиться на {name}")
            }
        }
        other => format!("Не могу выполнить действие с окном: {other}"),
    }
}

pub(super) fn window_list() -> String {
    let Some(windows) = wmctrl_windows() else {
        return missing_tools_message();
    };
    let shown: Vec<String> = windows
        .iter()
        .filter(|w| !w.title.trim().is_empty())
        .take(12)
        .map(|w| {
            let class_last = class_words(&w.class)
                .into_iter()
                .next_back()
                .unwrap_or_else(|| w.class.clone());
            format!("{class_last}: {}", w.title)
        })
        .collect();
    if shown.is_empty() {
        "Открытых окон не нашёл".to_string()
    } else {
        shown.join("; ")
    }
}

/// Окно подходит под просьбу: класс, заголовок или словарь алиасов.
pub(super) fn window_app_matches(window: &LinuxWindow, want: &str) -> bool {
    let want_lower = want.to_lowercase();
    class_words(&window.class)
        .iter()
        .any(|c| c.to_lowercase() == want_lower)
        || window.title.to_lowercase().contains(&want_lower)
        || window_matches(window, want)
}

/// Все окна, подходящие под просьбу. На X11 — wmctrl, запасной путь —
/// xdotool. Возвращает пустой список, если окно не найдено.
pub(super) fn windows_matching(want: &str) -> Vec<LinuxWindow> {
    if let Some(windows) = wmctrl_windows() {
        let hits: Vec<LinuxWindow> = windows
            .iter()
            .filter(|w| window_app_matches(w, want))
            .cloned()
            .collect();
        if !hits.is_empty() {
            return hits;
        }
        // Нечёткий подбор по заголовкам — как fuzzy_app_match на macOS.
        let titles: Vec<String> = windows.iter().map(|w| w.title.clone()).collect();
        if let Some(hit) = fuzzy_app_match(want, &titles) {
            return windows.into_iter().filter(|w| w.title == hit).collect();
        }
        // wmctrl не нашёл — возможно, окно видно только xdotool.
    }
    if !command_exists("xdotool") {
        return Vec::new();
    }
    let mut patterns = vec![want.to_string()];
    if let Some(target) = alias(want) {
        patterns.push(target.to_string());
    }
    let mut found: Vec<LinuxWindow> = Vec::new();
    for pattern in patterns {
        if let Some(ids) = xdotool_search("--name", &pattern) {
            for id in ids {
                if found.iter().any(|w| w.id == id) {
                    continue;
                }
                let title = run("xdotool", &["getwindowname", &id]).unwrap_or_default();
                found.push(LinuxWindow {
                    id,
                    class: String::new(),
                    title,
                });
            }
        }
    }
    found
}

/// Окно свёрнуто. На Hyprland это служебный воркспейс `special:hidden`;
/// на X11 — состояние `_NET_WM_STATE_HIDDEN` (если xprop отвечает).
pub(super) fn window_is_minimized(window: &LinuxWindow) -> bool {
    if wayland_session_env() && command_exists("hyprctl") {
        return hypr_window_state(&window.id)
            .map(|(_, ws, _)| ws.starts_with("special"))
            .unwrap_or(false);
    }
    window_state_has(&window.id, "HIDDEN") == Some(true)
}

/// Имя приложения окна: из WM_CLASS берём человеческую часть
/// («google-chrome.Google-chrome» → «Google-chrome»).
pub(super) fn window_app_name(window: &LinuxWindow) -> String {
    let class = window.class.trim();
    if class.is_empty() {
        return "окно без названия".to_string();
    }
    class.rsplit('.').next().unwrap_or(class).to_string()
}

/// Подпись окна для выбора: заголовок, а если он пуст — класс приложения.
pub(super) fn window_label(window: &LinuxWindow) -> String {
    let title = window.title.trim();
    if !title.is_empty() {
        return title.to_string();
    }
    window_app_name(window)
}

/// Действие над окном тем путём, который соответствует сессии.
pub(super) fn linux_window_action(window: &LinuxWindow, action: &str) -> String {
    if wayland_session_env() && command_exists("hyprctl") {
        hyprland_window_action(window, action)
    } else {
        do_window_action(&window.id, &window_label(window), action)
    }
}

/// Оконная команда без молчаливого выбора первого окна. Если под просьбу
/// подходит несколько окон, возвращается список — интерфейс предложит выбор.
pub fn window_control_checked(
    action: &str,
    app: Option<&str>,
) -> crate::platform::WindowControlOutcome {
    use crate::platform::{WindowControlOutcome, WindowTarget};

    if action == "list" {
        return WindowControlOutcome::Done(window_control(action, app));
    }

    // Действия без выбора окна: переключение столов и «свернуть всё».
    // Разбор «глагол номер» — номер приезжает внутри строки действия.
    let (verb, desktop) = split_action_number(action);
    if matches!(
        verb,
        "desktop" | "minimizeall" | "desktop_next" | "desktop_prev"
    ) {
        if in_wayland_session() && command_exists("hyprctl") {
            let result = match verb {
                "desktop" => hypr_desktop_switch(desktop),
                "desktop_next" => hypr_desktop_step(1),
                "desktop_prev" => hypr_desktop_step(-1),
                _ => hypr_minimize_all(),
            };
            return WindowControlOutcome::Done(result);
        }
        return WindowControlOutcome::Done(
            "Столы и «свернуть всё» пока умею только на Hyprland (Wayland)".to_string(),
        );
    }

    let is_self = app.is_none() || app.is_some_and(crate::platform::is_self_window_target);
    let is_active = app.is_some_and(|wanted| {
        [
            "активное",
            "активную",
            "активный",
            "это",
            "текущее",
            "active",
        ]
        .contains(&wanted.trim().to_lowercase().as_str())
    });

    let window = if is_self {
        wmctrl_windows().and_then(|windows| {
            windows.into_iter().find(|w| {
                class_words(&w.class)
                    .iter()
                    .any(|c| c.to_lowercase().contains("jarvis"))
            })
        })
    } else if is_active {
        if wayland_session_env() && command_exists("hyprctl") {
            hyprctl_active()
        } else {
            active_window().map(|(id, title)| LinuxWindow {
                id,
                class: String::new(),
                title,
            })
        }
    } else {
        let wanted = app.unwrap_or_default();
        let mut hits = windows_matching(wanted);
        if hits.is_empty() {
            // На Wayland окна ищутся через Hyprland IPC: лекция про X11
            // здесь вводит в заблуждение (живая жалоба из лога).
            let why = if in_wayland_session() && command_exists("hyprctl") {
                ""
            } else {
                wayland_limitation()
            };
            return WindowControlOutcome::Done(format!(
                "Приложение {wanted} не найдено среди открытых{why}"
            ));
        }
        // «Верни окно»: если какие-то окна свёрнуты, выбор — только среди
        // них; остальные и так видны и возвращать их нечего.
        if action == "restore" {
            let minimized: Vec<LinuxWindow> = hits
                .iter()
                .filter(|window| window_is_minimized(window))
                .cloned()
                .collect();
            if !minimized.is_empty() {
                hits = minimized;
            }
        }
        if hits.len() > 1 {
            let targets = hits
                .into_iter()
                .map(|window| WindowTarget {
                    app: window_app_name(&window),
                    minimized: window_is_minimized(&window),
                    title: window_label(&window),
                })
                .collect();
            return WindowControlOutcome::Ambiguous(targets);
        }
        hits.into_iter().next()
    };

    let Some(window) = window else {
        let name = app.unwrap_or("");
        if is_self {
            return WindowControlOutcome::Done(
                "Не нашёл своё окно — я в фоне. Скажи, чьё окно трогать".to_string(),
            );
        }
        if is_active {
            return WindowControlOutcome::Done("Не нашёл активное приложение с окном".to_string());
        }
        return WindowControlOutcome::Done(format!(
            "Приложение {name} не найдено среди открытых{}",
            wayland_limitation()
        ));
    };
    WindowControlOutcome::Done(linux_window_action(&window, action))
}

/// Действие над конкретным окном, выбранным пользователем. Окно ищется
/// заново по заголовку и классу: список окон мог измениться, пока человек
/// читал варианты.
pub fn window_control_target(action: &str, app: &str, title: &str) -> String {
    let windows = wmctrl_windows().unwrap_or_default();
    let by_title = |window: &LinuxWindow| {
        window.title == title
            || (!title.trim().is_empty()
                && (window.title.contains(title) || title.contains(&window.title)))
    };
    let same_app = |window: &LinuxWindow| {
        app.trim().is_empty()
            || class_words(&window.class)
                .iter()
                .any(|c| c.eq_ignore_ascii_case(app))
            || window_matches(window, app)
    };
    let window = windows
        .iter()
        .find(|window| by_title(window) && same_app(window))
        .or_else(|| windows.iter().find(|window| by_title(window)))
        .cloned()
        .or_else(|| {
            // Запасной путь X11: wmctrl нет, но выбор строился через xdotool.
            find_window_xdotool(app).filter(|window| by_title(window))
        });
    match window {
        Some(window) => linux_window_action(&window, action),
        None => format!("Окно «{title}» уже закрыто или переименовано"),
    }
}

/// Действие над окном. `app = None` — окно самого Джарвиса; «активное» —
/// активное приложение (как на macOS: сворачивать чужое окно без просьбы —
/// неприятный сюрприз).
pub fn window_control(action: &str, app: Option<&str>) -> String {
    // Чтение списка окон на Wayland идёт через Hyprland IPC — wmctrl и
    // xdotool там не смотрят, но наблюдению это не мешает.
    if action == "list" {
        if let Some(windows) = hyprctl_windows() {
            let shown: Vec<String> = windows
                .iter()
                .filter(|w| !w.title.trim().is_empty())
                .take(12)
                .map(|w| {
                    let class_last = class_words(&w.class)
                        .into_iter()
                        .next_back()
                        .unwrap_or_else(|| w.class.clone());
                    format!("{class_last}: {}", w.title)
                })
                .collect();
            return if shown.is_empty() {
                "Открытых окон не нашёл".to_string()
            } else {
                shown.join("; ")
            };
        }
    }
    // Hyprland (Wayland): нативное IPC-управление. wmctrl/xdotool там слепы,
    // а диспетчеры hl.dsp.* закрывают весь набор: close/minimize/maximize/
    // fullscreen/restore/focus — с верификацией факта после действия.
    if in_wayland_session() && command_exists("hyprctl") {
        if let Some(result) = hyprland_window_control(action, app) {
            return result;
        }
    }

    // Изменения окон — инструменты X11: без DISPLAY им нечего смотреть.
    // Это не поломка, а отсутствие графической сессии — так и говорим.
    if std::env::var_os("DISPLAY").is_none() {
        return if in_wayland_session() {
            "Не могу управлять окнами в чистом Wayland: wmctrl и xdotool видят только X11-окна — войди в X11-сессию".to_string()
        } else {
            "Не могу управлять окнами: нет графической сессии (DISPLAY не задан)".to_string()
        };
    }
    if action == "list" {
        return window_list();
    }
    if !command_exists("wmctrl") && !command_exists("xdotool") {
        return missing_tools_message();
    }

    match app {
        Some(wanted) if crate::platform::is_self_window_target(wanted) => {
            return window_control(action, None);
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
            match active_window() {
                Some((id, title)) => {
                    let name = if title.trim().is_empty() {
                        "активным".to_string()
                    } else {
                        title
                    };
                    do_window_action(&id, &name, action)
                }
                None => "Не нашёл активное приложение с окном".to_string(),
            }
        }
        Some(wanted) => match find_window(wanted) {
            Some(window) => {
                let name = if window.title.trim().is_empty() {
                    wanted.to_string()
                } else {
                    window.title.clone()
                };
                do_window_action(&window.id, &name, action)
            }
            None => format!(
                "Приложение {wanted} не найдено среди открытых{}",
                wayland_limitation()
            ),
        },
        None => {
            // Своё окно: ищем среди окон окно с «jarvis» в классе.
            let own = std::env::current_exe()
                .ok()
                .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
                .filter(|s| !s.is_empty())
                .and_then(|me| {
                    find_window(&me).or_else(|| {
                        wmctrl_windows()?.into_iter().find(|w| {
                            class_words(&w.class)
                                .iter()
                                .any(|c| c.to_lowercase().contains("jarvis"))
                        })
                    })
                });
            match own {
                Some(window) => do_window_action(&window.id, "Джарвис", action),
                None => "Не нашёл своё окно — я в фоне. Скажи, чьё окно свернуть".to_string(),
            }
        }
    }
}

// =========================================================================
// Музыка: playerctl (MPRIS)
// =========================================================================
