//! Читаем активную вкладку и нажимаем доступные кнопки через системный интерфейс.
use super::apps::active_process;
use super::apps::app_running;
use super::apps::friendly_access_error;
use super::apps::is_permission_error;
use super::apps::osascript;
use super::apps::permission_hint;
use crate::platform::BrowserJsOutcome;
use jarvis_dive_exp::drive::{self, Desktop};

/// Какое приложение реально играет музыку: нативная «Музыка» или браузер.
///
/// Раньше управление шло только в «Музыку», и это давало молчаливую ложь:
/// `tell application "Music" to pause` завершается успешно, даже когда трек
/// не играет, поэтому Джарвис бодро отвечал «Поставил на паузу», а в браузере
/// (Яндекс Музыка, YouTube) музыка продолжала играть.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum MusicTarget {
    MusicApp,
    /// Браузер, в котором нашлось играющее медиа.
    BrowserTab(Browser),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Browser {
    Chrome,
    Safari,
    Edge,
    Brave,
    Arc,
    Yandex,
    Firefox,
}

impl Browser {
    /// Имя процесса для pgrep.
    pub(super) fn process(self) -> &'static str {
        match self {
            Browser::Chrome => "Google Chrome",
            Browser::Safari => "Safari",
            Browser::Edge => "Microsoft Edge",
            Browser::Brave => "Brave Browser",
            Browser::Arc => "Arc",
            Browser::Yandex => "Yandex",
            Browser::Firefox => "firefox",
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Browser::Chrome => "Chrome",
            Browser::Safari => "Safari",
            Browser::Edge => "Edge",
            Browser::Brave => "Brave",
            Browser::Arc => "Arc",
            Browser::Yandex => "Яндекс Браузер",
            Browser::Firefox => "Firefox",
        }
    }

    /// Браузер по названию от пользователя: «сафари», «хром», «яндекс».
    ///
    /// Имя может прийти и приложением («Safari»), и русским словом
    /// («Яндекс Браузер») — сравниваем по обоим.
    pub(super) fn by_name(name: &str) -> Option<Browser> {
        let n = name.trim().to_lowercase();
        if n.contains("safari") || n.contains("сафари") {
            Some(Browser::Safari)
        } else if n.contains("chrome") || n.contains("хром") {
            Some(Browser::Chrome)
        } else if n.contains("edge") {
            Some(Browser::Edge)
        } else if n.contains("brave") {
            Some(Browser::Brave)
        } else if n.contains("yandex") || n.contains("яндекс") {
            Some(Browser::Yandex)
        } else if n.contains("firefox") || n.contains("файрфокс") {
            Some(Browser::Firefox)
        } else if n.contains("arc") {
            Some(Browser::Arc)
        } else {
            None
        }
    }
}

fn active_page(browser: Browser) -> Option<drive::Screen> {
    if Browser::by_name(&active_process().ok().flatten()?) != Some(browser) {
        return None;
    }
    let screen = drive::Native::default().snapshot().ok()?;
    (screen.window.app == drive::App::Browser).then_some(screen)
}

fn media_button(page: &drive::Screen, verb: &str) -> Option<String> {
    let labels: &[&str] = match verb {
        "play" => &[
            "play",
            "play (k)",
            "воспроизвести",
            "воспроизвести (k)",
            "слушать",
        ],
        "pause" => &["pause", "pause (k)", "пауза", "пауза (k)", "приостановить"],
        "next" => &["next", "next track", "следующий трек", "следующее видео"],
        "previous" => &[
            "previous",
            "previous track",
            "предыдущий трек",
            "предыдущее видео",
        ],
        _ => return None,
    };
    let mut choices = page.nodes.iter().filter(|n| {
        n.web
            && n.role == drive::Role::Button
            && labels.contains(&n.name.trim().to_lowercase().as_str())
    });
    let button = choices.next()?;
    choices.next().is_none().then(|| button.name.clone())
}

pub(super) fn browser_media_playing(browser: Browser) -> Option<bool> {
    let page = active_page(browser)?;
    match (media_button(&page, "pause"), media_button(&page, "play")) {
        (Some(_), None) => Some(true),
        (None, Some(_)) => Some(false),
        _ => None,
    }
}
pub(super) fn control_browser_media(browser: Browser, verb: &str) -> Option<Result<usize, String>> {
    let page = active_page(browser)?;
    let label = media_button(&page, verb)?;
    let plan = drive::Plan {
        target: drive::Target::Browser(None),
        steps: vec![drive::Step::Click(label)],
    };
    Some(
        drive::run_in_window(
            &mut drive::Native::default(),
            &plan,
            &page,
            &|| false,
            &mut |_| {},
        )
        .map(|_| 1),
    )
}
/// Играет ли сейчас звук: ответ для проверки постусловия music_control.
pub fn music_playing(app: Option<&str>) -> Option<bool> {
    match app.map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => {
            let Some(browser) = Browser::by_name(name) else {
                return None;
            };
            browser_media_playing(browser)
        }
        None => {
            let mut read = false;
            for browser in front_browsers() {
                if let Some(playing) = browser_media_playing(browser) {
                    read = true;
                    if playing {
                        return Some(true);
                    }
                }
            }
            if app_running("Music")
                && let Some(state) = music_status()
            {
                return Some(state == "playing");
            }
            if read { Some(false) } else { None }
        }
    }
}

/// Старые сохранённые действия не должны исполнять скрипты.
pub fn browser_js(
    _code: &str,
    _app: Option<&str>,
    _expect: Option<&str>,
    _goal: crate::platform::PlaybackGoal,
) -> Result<BrowserJsOutcome, String> {
    Err("Скрипты отключены. Укажите видимую кнопку или поле поиска.".into())
}
pub(super) fn front_browsers() -> Vec<Browser> {
    let mut out: Vec<Browser> = Vec::new();
    if let Some(name) = active_process().ok().flatten()
        && let Some(browser) = Browser::by_name(&name)
        && app_running(browser.process())
    {
        out.push(browser);
    }
    for browser in [
        Browser::Chrome,
        Browser::Safari,
        Browser::Edge,
        Browser::Brave,
        Browser::Arc,
        Browser::Yandex,
    ] {
        if app_running(browser.process()) && !out.contains(&browser) {
            out.push(browser);
        }
    }
    out
}

pub(super) fn front_tab_url(browser: Browser) -> Option<String> {
    let url = active_page(browser)?.url;
    (!url.is_empty()).then_some(url)
}
/// Фраза, которую Джарвис говорит, когда нужен вход в аккаунт mos.ru.
pub const LOGIN_REQUIRED_PROMPT: &str =
    "Нужно войти в mos.ru самостоятельно, скажите, когда войдёте";

/// Нужен ли ручной вход на mos.ru.
///
/// Определяем по адресу (редирект на `login.mos.ru`) и по тексту страницы
/// (форма входа). Признак найден — автодействия останавливаются: пароль,
/// SMS-код и код 2FA вводит только сам пользователь.
pub fn login_required() -> Option<String> {
    for browser in front_browsers() {
        let Some(url) = front_tab_url(browser) else {
            continue;
        };
        let host = url
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .unwrap_or("")
            .to_lowercase();
        if !host.contains("mos.ru") {
            continue;
        }
        let url_l = url.to_lowercase();
        if host.starts_with("login.")
            || url_l.contains("/login")
            || url_l.contains("/auth")
            || url_l.contains("/passport")
            || url_l.contains("/sso")
        {
            println!("🔐 Страница входа mos.ru: {url}");
            return Some(LOGIN_REQUIRED_PROMPT.to_string());
        }
        // Форма входа может быть и на обычном хосте: смотрим текст страницы.
        if let Ok((_, text)) = rendered_page(browser)
            && crate::net::web::looks_like_login_page(&url, &text)
        {
            println!("🔐 Форма входа на странице: {url}");
            return Some(LOGIN_REQUIRED_PROMPT.to_string());
        }
    }
    None
}

/// Части URL для сравнения: хост без www и путь без хвостового `/`.
pub(super) fn page_parts(url: &str) -> Option<(String, String)> {
    let s = url.trim();
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))?;
    let s = s.split(['?', '#']).next()?;
    let (host, path) = s.split_once('/').unwrap_or((s, ""));
    let host = host
        .trim_start_matches("www.")
        .trim_end_matches('.')
        .to_lowercase();
    Some((host, path.trim_end_matches('/').to_string()))
}

/// Одна ли это страница: тот же хост и совпадающий (или вложенный) путь.
/// Редирект сайта с `/` на `/landing/main` — та же страница, а соседняя
/// статья на том же хосте — уже другая.
pub(super) fn same_page(requested: &str, actual: &str) -> bool {
    let (Some((req_host, req_path)), Some((act_host, act_path))) =
        (page_parts(requested), page_parts(actual))
    else {
        return false;
    };
    if req_host != act_host {
        return false;
    }
    req_path.is_empty()
        || act_path == req_path
        || act_path.starts_with(&format!("{req_path}/"))
        || req_path.starts_with(&format!("{act_path}/"))
}

/// Разделы текущей страницы: пути ссылок на тот же хост.

pub(super) fn page_links(browser: Browser) -> Vec<String> {
    let Some(s) = active_page(browser) else {
        return Vec::new();
    };
    let Some((host, _)) = page_parts(&s.url) else {
        return Vec::new();
    };
    s.nodes
        .iter()
        .filter(|n| n.web && n.role == drive::Role::Link)
        .filter_map(|n| page_parts(&n.value))
        .filter(|(h, _)| h == &host)
        .map(|(_, path)| format!("/{path}"))
        .take(300)
        .collect()
}
/// Совпадают ли пути: равны, либо один — начало другого.
///
/// `page_parts` отдаёт путь без ведущего `/`, а `page_links` — с ним.
/// Нормализуем оба, иначе проверка «есть ли такой раздел» не находит
/// собственную же ссылку страницы (`/search` против `search`).
pub(super) fn path_matches(link: &str, target: &str) -> bool {
    let l = link.trim_matches('/');
    let t = target.trim_matches('/');
    !l.is_empty()
        && !t.is_empty()
        && (l == t || l.starts_with(&format!("{t}/")) || t.starts_with(&format!("{l}/")))
}

/// Проверка адреса для open_url: раздел того же сайта должен быть среди
/// ссылок открытой страницы.
///
/// Правило «не угадывай адрес» из промпта маленькая модель нарушала три
/// раза за сессию (LG-8) — значит, контроль должен быть в инструменте.
/// Адрес, названный пользователем, проверку проходит мимо: там никто
/// ничего не угадывал.
pub fn check_navigable_url(url: &str) -> Result<(), String> {
    let target = url.trim();
    if target.is_empty() {
        return Ok(());
    }
    for browser in front_browsers() {
        let Some(current) = front_tab_url(browser) else {
            continue;
        };
        let (Some((cur_host, cur_path)), Some((tgt_host, tgt_path))) =
            (page_parts(&current), page_parts(target))
        else {
            continue;
        };
        if cur_host != tgt_host {
            // Другой сайт: угадывать нечего, проверять нечем.
            continue;
        }
        if tgt_path.is_empty() {
            return Ok(());
        }
        let links = page_links(browser);
        if links.is_empty() {
            // Ссылок на странице нет — блокировать нельзя, проверять нечем.
            return Ok(());
        }
        if links.iter().any(|l| path_matches(l, &tgt_path)) {
            return Ok(());
        }
        let list: Vec<String> = links.iter().take(12).cloned().collect();
        return Err(format!(
            "на открытой странице «{cur_path}» нет ссылки на «{tgt_path}». Доступные разделы: {}",
            list.join(", ")
        ));
    }
    Ok(())
}

fn readable(s: drive::Screen) -> (String, String) {
    let mut text = String::new();
    for n in s
        .nodes
        .iter()
        .filter(|n| n.web && !matches!(n.role, drive::Role::Search | drive::Role::Edit))
    {
        let label = n.name.trim();
        if !label.is_empty() {
            text.push_str(label);
            text.push('\n');
        }
        if text.len() > 12000 {
            break;
        }
    }
    (s.title, text.chars().take(12000).collect())
}
pub(super) fn rendered_page(browser: Browser) -> Result<(String, String), String> {
    active_page(browser)
        .map(readable)
        .ok_or_else(|| "Откройте вкладку на переднем плане.".into())
}
pub fn read_browser_page(url: &str) -> Result<Option<(String, String)>, String> {
    for browser in front_browsers() {
        if let Some(page) = active_page(browser)
            && same_page(url, &page.url)
        {
            let pair = readable(page);
            if !pair.1.trim().is_empty() {
                return Ok(Some(pair));
            }
        }
    }
    Ok(None)
}
/// Играет ли что-то прямо сейчас и где: «Музыка» или вкладка браузера.
///
/// `app` — названный пользователем браузер: цель по просьбе, даже если там
/// сейчас ничего не играет. Иначе «включи моё любимое» уходило в первый
/// браузер из списка, а не в тот, где играет.
pub(super) fn current_music_target(app: Option<&str>) -> Result<Option<MusicTarget>, String> {
    if let Some(name) = app.map(str::trim).filter(|n| !n.is_empty()) {
        let Some(browser) = Browser::by_name(name) else {
            return Err(format!(
                "Не понимаю браузер «{name}»: Safari, Chrome, Edge, Brave, Arc или Яндекс"
            ));
        };
        if !app_running(browser.process()) {
            return Err(format!("{} не запущен", browser.title()));
        }
        return Ok(Some(MusicTarget::BrowserTab(browser)));
    }
    let mut blocked: Option<String> = None;

    for browser in front_browsers() {
        if browser_media_playing(browser) == Some(true) {
            return Ok(Some(MusicTarget::BrowserTab(browser)));
        }
    }
    if app_running("Music") {
        match osascript(r#"tell application "Music" to get player state as text"#) {
            Ok(state) => {
                let state = state.trim().to_string();
                if matches!(state.as_str(), "playing" | "paused") {
                    return Ok(Some(MusicTarget::MusicApp));
                }
                // Приложение открыто, но трека нет: это не источник, и
                // сообщать о нём как о музыке нельзя.
            }
            Err(e) => {
                let reason = if is_permission_error(&e) {
                    permission_hint()
                } else {
                    friendly_access_error(&e)
                };
                if blocked.is_none() {
                    blocked = Some(reason);
                }
            }
        }
    }

    match blocked {
        Some(reason) => Err(format!(
            "Музыка может играть в браузере или в «Музыке», но управлять не вышло: {reason}"
        )),
        None => Ok(None),
    }
}

// =========================================================================
// Музыка и активное окно macOS.
// =========================================================================

/// Активное приложение для наблюдения: имя frontmost-процесса.
pub fn active_window() -> Option<(String, String)> {
    let record = osascript(
        r#"tell application "System Events"
        set p to first application process whose frontmost is true
        set label to name of front window of p
        return (name of p as text) & "|" & (unix id of p as text) & " · " & (label as text)
    end tell"#,
    )
    .ok()?;
    let (name, title) = record.trim().split_once('|')?;
    Some((name.to_owned(), title.to_owned()))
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
                Some(Err(e)) => Err(format!("Не удалось подтвердить действие в {name}. {e}")),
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
