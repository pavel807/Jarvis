//! Браузеры macOS: JavaScript, страницы, медиа, вход.
use super::apps::active_process;
use super::apps::app_running;
use super::apps::friendly_access_error;
use super::apps::is_permission_error;
use super::apps::osascript;
use super::apps::permission_hint;
use crate::platform::BrowserJsOutcome;
use std::time::Duration;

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

    /// AppleScript, который отдаёт число играющих элементов медиа на активной
    /// вкладке. `execute ... javascript` поддерживают только WebKit/Chromium;
    /// Firefox так управлять нельзя, поэтому он только для честного отказа.
    pub(super) fn script(self, js: &str) -> String {
        let js = js.replace('\\', "\\\\").replace('"', "\\\"");
        match self {
            Browser::Chrome => format!(
                r#"tell application "Google Chrome" to execute front window's active tab javascript "{js}""#
            ),
            Browser::Edge => format!(
                r#"tell application "Microsoft Edge" to execute front window's active tab javascript "{js}""#
            ),
            Browser::Brave => format!(
                r#"tell application "Brave Browser" to execute front window's active tab javascript "{js}""#
            ),
            Browser::Arc => format!(
                r#"tell application "Arc" to execute front window's active tab javascript "{js}""#
            ),
            Browser::Yandex => format!(
                r#"tell application "Yandex" to execute front window's active tab javascript "{js}""#
            ),
            // Safari: без «as text» — иначе настоящая причина («Allow JavaScript
            // from Apple Events») прячется за «-1700 Cannot make document into
            // type text».
            Browser::Safari => {
                format!(r#"tell application "Safari" to do JavaScript "{js}" in front document"#)
            }
            Browser::Firefox => String::new(),
        }
    }
}

/// Сколько элементов медиа сейчас играют в указанном браузере.
pub(super) fn media_playing_count(browser: Browser) -> Option<usize> {
    if browser == Browser::Firefox || !app_running(browser.process()) {
        return None;
    }
    let out = osascript(&browser.script(
        "(function(){var m=document.querySelectorAll('video,audio');var n=0;\
         for(var i=0;i<m.length;i++){if(!m[i].paused&&!m[i].ended)n++}return n})()",
    ))
    .ok()?;
    out.trim().parse().ok()
}

/// Играет ли вкладка прямо сейчас.
///
/// Учитываем два признака: незамороженные медиа-элементы и кнопку «Пауза».
/// Второй нужен для веб-плееров на Web Audio API, где нет ни одного
/// <audio>: там единственный признак «играет» — aria-label кнопки.
pub(super) fn browser_media_playing(browser: Browser) -> Option<bool> {
    if browser == Browser::Firefox || !app_running(browser.process()) {
        return None;
    }
    let js = r#"(function(){try{var m=document.querySelectorAll('video,audio');var p=0;for(var i=0;i<m.length;i++){if(!m[i].paused&&!m[i].ended)p++}var q=document.querySelector('button[aria-label="Pause"],button[aria-label="Пауза"],button[title="Pause"],button[title="Пауза"]');var pl=document.querySelector('button[aria-label="Play"],button[aria-label="Играть"],button[title="Play"],button[title="Играть"]');return JSON.stringify({media:p,pause:!!q,play:!!pl})}catch(e){return ""}})()"#;
    let out = osascript(&browser.script(js)).ok()?;
    let value: serde_json::Value = serde_json::from_str(out.trim()).ok()?;
    let media = value.get("media").and_then(|v| v.as_u64()).unwrap_or(0);
    let pause = value
        .get("pause")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let play = value.get("play").and_then(|v| v.as_bool()).unwrap_or(false);
    Some(media > 0 || (pause && !play))
}

/// Играет ли сейчас звук: ответ для проверки постусловия music_control.
pub fn music_playing(app: Option<&str>) -> Option<bool> {
    match app.map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => {
            let Some(browser) = Browser::by_name(name) else {
                return None;
            };
            if browser == Browser::Firefox {
                return None;
            }
            browser_media_playing(browser)
        }
        None => {
            let mut read = false;
            for browser in front_browsers() {
                if browser == Browser::Firefox {
                    continue;
                }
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

/// Управляет медиа в браузере. `Some(Ok(count))` — сработало, вернулось число
/// переключённых элементов. `Some(Err)` — браузер нашёлся, но управление не
/// разрешено (нужна автоматизация или JavaScript из AppleScript).
pub(super) fn control_browser_media(browser: Browser, verb: &str) -> Option<Result<usize, String>> {
    if browser == Browser::Firefox || !app_running(browser.process()) {
        return None;
    }
    let js = match verb {
        "pause" => {
            "(function(){var m=document.querySelectorAll('video,audio');var n=0;\
                  for(var i=0;i<m.length;i++){if(!m[i].paused&&!m[i].ended){m[i].pause();n++}}return n})()"
        }
        "stop" => {
            "(function(){var m=document.querySelectorAll('video,audio');var n=0;\
                  for(var i=0;i<m.length;i++){m[i].pause();try{m[i].currentTime=0}catch(e){}n++}return n})()"
        }
        _ => {
            "(function(){var m=document.querySelectorAll('video,audio');var n=0;\
              for(var i=0;i<m.length;i++){m[i].play();n++}return n})()"
        }
    };
    match osascript(&browser.script(js)) {
        Ok(out) => Some(
            out.trim()
                .parse()
                .map_err(|_| format!("ответ браузера: {out}")),
        ),
        Err(e) => Some(Err(friendly_access_error(&e))),
    }
}

/// Выполнить JavaScript на активной вкладке браузера и вернуть результат.
///
/// Это «консоль» агента: страница видна изнутри — можно вызвать функцию
/// сайта, достать данные из DOM, нажать кнопку, которую не нашёл по имени.
/// Скрипт выполняется в контексте страницы, результат приходит строкой:
/// строка — как есть, объект — в JSON, ничего — пустой строкой.
///
/// `expect` — необязательная проверка состояния после кода:
/// её результат становится доказательством («клик сработал»), а не обещанием.
pub fn browser_js(
    code: &str,
    app: Option<&str>,
    expect: Option<&str>,
    goal: crate::platform::PlaybackGoal,
) -> Result<BrowserJsOutcome, String> {
    let code = code.trim();
    if code.is_empty() {
        return Err("Пустой JavaScript: нечего выполнять".to_string());
    }
    let expect = expect.map(str::trim).filter(|e| !e.is_empty());
    let candidates = match app.map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => {
            let Some(browser) = Browser::by_name(name) else {
                return Err(format!(
                    "Не понимаю браузер «{name}»: Safari, Chrome, Edge, Brave, Arc или Яндекс"
                ));
            };
            if browser == Browser::Firefox {
                return Err(FIREFOX_NO_JS.to_string());
            }
            if !app_running(browser.process()) {
                return Err(format!("{} не запущен", browser.title()));
            }
            vec![browser]
        }
        None => front_browsers(),
    };
    if candidates.is_empty() {
        return Err("Браузер не запущен: негде выполнять JavaScript".to_string());
    }
    let js = browser_js_script(code, expect, goal);
    // Первый браузер, который ответил, и есть результат: иначе мы бы
    // выполнили код не в той вкладке, о которой думал агент.
    let mut first_error: Option<String> = None;
    for browser in candidates {
        match osascript(&browser.script(&js)) {
            Ok(out) => {
                let out = out.trim();
                if out.is_empty() {
                    // Пусто после клика — обычно навигация: страница успела
                    // уйти, и старый контекст не вернул значение. Читаем
                    // новую страницу, чтобы агент не гадал, что произошло.
                    if let Some(now) = browser_diagnostic(browser) {
                        return Ok(BrowserJsOutcome {
                            text: format!("JavaScript выполнен, страница обновилась.\n{now}"),
                            ..Default::default()
                        });
                    }
                    return Ok(BrowserJsOutcome {
                        text: "JavaScript выполнен, но страница не вернула результат (возможно, переход).".to_string(),
                        ..Default::default()
                    });
                }
                let mut outcome = format_browser_js_result(out, code);
                // Пустой ответ — это слепота: модель не знает, какие на
                // странице поля, кнопки и ссылки, и начинает угадывать
                // селекторы. Отдаём карту элементов в том же ответе.
                if outcome.empty
                    && let Ok((_title, page)) = rendered_page(browser)
                    && let Some(map) = page
                        .lines()
                        .next()
                        .filter(|line| line.starts_with("Поля, кнопки и ссылки:"))
                {
                    outcome.text.push('\n');
                    outcome.text.push_str(map);
                }
                // `expect` после навигации/клика: новый документ отвечает не
                // сразу, а проверка в старом уже вернула false. Даём странице
                // время и перепроверяем — иначе агент считает переход
                // неудачным и повторяет его.
                if outcome.verified == Some(false)
                    && let Some(expr) = expect
                    && page_may_change(code)
                {
                    for _ in 0..3 {
                        std::thread::sleep(Duration::from_millis(400));
                        match evaluate_expect(browser, expr) {
                            Some(true) => {
                                if let Some(pos) =
                                    outcome.text.find("\nПроверка expect: НЕ подтверждено")
                                {
                                    outcome.text.truncate(pos);
                                }
                                outcome
                                    .text
                                    .push_str("\nПроверка expect: подтверждено (после перехода)");
                                match outcome.media_playing {
                                    Some(true) => {
                                        outcome.text.push_str("\nМузыка на странице: играет")
                                    }
                                    Some(false) => {
                                        outcome.text.push_str("\nМузыка на странице: не играет")
                                    }
                                    None => {}
                                }
                                if let Some(now) = browser_diagnostic(browser) {
                                    outcome.text.push('\n');
                                    outcome.text.push_str(&now);
                                }
                                break;
                            }
                            Some(false) => continue,
                            None => break,
                        }
                    }
                }
                // Страница перерисовывает плеер не мгновенно: снимок сразу
                // после клика может не увидеть появившуюся кнопку «Пауза».
                // Перечитываем состояние после паузы — иначе агент решит,
                // что не включил, и кликнет ещё раз (а это уже остановка).
                if goal == crate::platform::PlaybackGoal::Playing
                    && !outcome.started_playing
                    && outcome.media_playing == Some(false)
                    && outcome.media_playing_before == Some(false)
                {
                    // Две попытки: медленной странице нужно время, чтобы
                    // перерисовать кнопку плеера.
                    for _ in 0..2 {
                        std::thread::sleep(Duration::from_millis(600));
                        match read_page_state(browser) {
                            Some(true) => {
                                outcome.media_playing = Some(true);
                                outcome.started_playing = true;
                                outcome.text = outcome.text.replace(
                                    "Музыка на странице: не играет",
                                    "Музыка на странице: играет",
                                );
                                break;
                            }
                            Some(false) => continue,
                            None => break,
                        }
                    }
                }
                return Ok(outcome);
            }
            Err(e) => {
                if first_error.is_none() {
                    first_error = Some(friendly_access_error(&e));
                }
                // Ошибка AppleScript после клика часто означает, что вкладка
                // уже на другой странице. Если браузер отвечает на простой
                // запрос — это переход, а не отказ в доступе.
                if let Some(now) = browser_diagnostic(browser) {
                    return Ok(BrowserJsOutcome {
                        text: format!("JavaScript прерван переходом.\n{now}"),
                        ..Default::default()
                    });
                }
            }
        }
    }
    Err(first_error.unwrap_or_else(|| "Браузер не запущен: негде выполнять JavaScript".to_string()))
}

/// Состояние плеера на странице, прочитанное отдельным запросом.
///
/// Нужно там, где мгновенного снимка мало: страница перерисовывает кнопки
/// плеера с задержкой, и сразу после клика «Пауза» ещё не появилась.
pub(super) fn read_page_state(browser: Browser) -> Option<bool> {
    let js = format!(
        "(function(){{try{{return JSON.stringify({}())}}catch(e){{return \"null\"}}}})()",
        STATE_FN_JS
    );
    let out = osascript(&browser.script(&js)).ok()?;
    let value: serde_json::Value = serde_json::from_str(out.trim()).ok()?;
    value.get("playing").and_then(|v| v.as_bool())
}

/// Перепроверить `expect` отдельным запросом.
///
/// Нужно после навигации: скрипт успевает выполнить `location.href = …`,
/// но проверка в том же документе видит ещё старую страницу и честно
/// возвращает `false`. Через мгновение новый документ уже отвечает.
pub(super) fn evaluate_expect(browser: Browser, expect: &str) -> Option<bool> {
    let quoted = serde_json::to_string(expect).ok()?;
    let js = format!(
        r#"(function(){{try{{var v=eval({quoted});return v?'1':'0'}}catch(e){{return '?'}}}})()"#
    );
    let out = osascript(&browser.script(&js)).ok()?;
    match out.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// Может ли этот код сменить страницу или состояние после клика? Для
/// таких вызовов имеет смысл подождать и перепроверить `expect`.
pub(super) fn page_may_change(code: &str) -> bool {
    let c: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    c.contains("location.href=")
        || c.contains("location.replace(")
        || c.contains("location.assign(")
        || c.contains(".click(")
        || c.contains(".submit(")
}

/// Короткий снимок текущей вкладки после перехода: заголовок, URL, готовность.
/// Возвращает `None`, если JavaScript в браузере недоступен (тогда честнее
/// оставить исходную ошибку).
pub(super) fn browser_diagnostic(browser: Browser) -> Option<String> {
    std::thread::sleep(Duration::from_millis(250));
    let js = r#"(function(){try{return JSON.stringify({title:document.title||"",url:location.href||"",ready:document.readyState||""})}catch(e){return JSON.stringify({title:"",url:"",ready:"",error:String(e&&e.message?e.message:e)})}})()"#;
    let out = osascript(&browser.script(js)).ok()?;
    let value: serde_json::Value = serde_json::from_str(out.trim()).ok()?;
    let title = value
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let url = value
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let ready = value
        .get("ready")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if title.is_empty() && url.is_empty() {
        return None;
    }
    Some(format!(
        "Страница сейчас: «{title}» — {url} (готовность: {ready})"
    ))
}

/// Привести ответ страницы к понятному виду: значение, либо диагностика
/// пустого результата, либо ошибка JS с адресом страницы.
///
/// Пустой результат — не «выполнено», а «нечего проверить»: раньше агент
/// получал бодрое «Выполнено (значение undefined)» и уходил делать следующий
/// шаг вслепую (60 % вызовов в живом логе сессии).
pub(super) fn format_browser_js_result(raw: &str, code: &str) -> crate::platform::BrowserJsOutcome {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw.trim()) else {
        let text = raw.trim().to_string();
        return crate::platform::BrowserJsOutcome {
            empty: text.is_empty(),
            text,
            ..Default::default()
        };
    };
    let title = value
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let url = value
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let context = if title.is_empty() && url.is_empty() {
        String::new()
    } else {
        let ready = value
            .get("ready")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if ready.is_empty() {
            format!("Страница: «{title}» — {url}")
        } else {
            format!("Страница: «{title}» — {url} (готовность: {ready})")
        }
    };
    let ok = value.get("ok").and_then(|v| v.as_bool()).unwrap_or(true);
    let result = value
        .get("result")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let logs: Vec<String> = value
        .get("logs")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|l| l.as_str())
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let verified = value.get("expect").and_then(|v| v.as_bool());
    let media_playing = value
        .get("state")
        .and_then(|s| s.get("playing"))
        .and_then(|v| v.as_bool());
    let before_playing = value
        .get("stateBefore")
        .and_then(|s| s.get("playing"))
        .and_then(|v| v.as_bool());
    // Только что включили: состояние изменилось с «не играет» на «играет».
    let started_playing = media_playing == Some(true) && before_playing == Some(false);
    let expect_value = value
        .get("expectValue")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    // Ошибка в самом выражении expect (обычно опечатка в кавычках) — не
    // ошибка кода: клик уже выполнился, и модель должна это знать, а не
    // считать, что не сработало всё действие.
    let expect_error = value
        .get("expectError")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    // Само выражение expect и карта страницы: по ним решаем, проверяема ли
    // проверка вообще (селектор мог не встретиться в map()).
    let expect_expr = value
        .get("expectExpr")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let map = value
        .get("map")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let empty = ok && result.is_empty();
    let mut out = if !ok {
        let error = value
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("неизвестная ошибка");
        format!("ОШИБКА JS: {}", csp_message(error))
    } else if empty {
        if looks_async(code) {
            "Скрипт отработал, но вернул undefined: код асинхронный \
             (setTimeout / Promise / await) — результат появится позже, а инструмент \
             возвращает только то, что посчиталось сейчас. Подожди (wait) и проверь \
             состояние отдельным вызовом."
                .to_string()
        } else {
            "Скрипт отработал, но вернул undefined: в конце кода нужен return. \
             Если ждёшь подтверждения действия, верни его явно (return 'нажал') \
             или добавь expect — тогда инструмент проверит состояние сам."
                .to_string()
        }
    } else {
        result.clone()
    };
    // Проверка состояния — это и есть доказательство, а не текст скрипта.
    // Непонятное выражение проверки — отдельная диагностика: код уже
    // выполнился, и валить весь результат в «ОШИБКА JS» нельзя.
    if !expect_error.is_empty() {
        out.push_str("\nПроверка expect: ошибка — ");
        out.push_str(&csp_message(&expect_error));
    }
    match verified {
        Some(true) => {
            out.push_str("\nПроверка expect: подтверждено");
            if !expect_value.is_empty() && expect_value != "true" {
                out.push_str(&format!(" ({expect_value})"));
            }
        }
        Some(false) => {
            // Проверка по несуществующему селектору — это не «не подтверждено»,
            // а «не проверяемо»: элемента на странице не было вовсе.
            if !expect_expr.is_empty() && !expect_is_checkable(&expect_expr, &map) {
                out.push_str(
                    "\nПроверка expect: не проверяемо — селектор не найден в карте страницы",
                );
                if !expect_value.is_empty() && expect_value != "false" {
                    out.push_str(&format!(" ({expect_value})"));
                }
            } else {
                out.push_str("\nПроверка expect: НЕ подтверждено");
                if !expect_value.is_empty() && expect_value != "false" {
                    out.push_str(&format!(" ({expect_value})"));
                }
            }
        }
        None => {}
    }
    // Клик по кнопке play при играющей музыке её ОСТАНОВИЛ. Модель обязана
    // это знать: иначе она «думает» и жмёт ещё раз (живой лог).
    if clicked_play_control(code) && before_playing == Some(true) && media_playing == Some(false) {
        out.push_str("\nВнимание: клик по кнопке play остановил музыку — до клика она играла.");
    }
    // Состояние плеера: модель должна видеть, играет ли уже. Иначе она
    // «думает» и переключает кнопку play/pause туда-сюда (живой лог).
    match media_playing {
        Some(true) => out.push_str("\nМузыка на странице: играет"),
        Some(false) => out.push_str("\nМузыка на странице: не играет"),
        None => {}
    }
    // Консоль страницы: единственный канал отладки, который был у модели.
    if !logs.is_empty() {
        out.push_str("\nКонсоль страницы: ");
        out.push_str(&logs.join(" | "));
    }
    if !context.is_empty() {
        out.push('\n');
        out.push_str(&context);
    }
    // Результатом может быть целый DOM: агенту нужен ответ, а не дамп
    // страницы. Обрезаем по символам, а не по байтам.
    pub(super) const MAX: usize = 20_000;
    if out.chars().count() > MAX {
        out = out.chars().take(MAX).collect::<String>();
        out.push_str("\n… (результат обрезан)");
    }
    crate::platform::BrowserJsOutcome {
        text: out,
        empty,
        verified,
        logs,
        media_playing,
        media_playing_before: before_playing,
        started_playing,
    }
}

/// Асинхронный код инструмент выполнить не может: результат появится позже,
/// а ответ агенту нужен сейчас. По тексту кода понимаем, что именно мешает.
pub(super) fn clicked_play_control(code: &str) -> bool {
    if !code.contains(".click(") {
        return false;
    }
    let lower = code.to_lowercase();
    let play = lower.contains("play") || lower.contains("слуша") || lower.contains("воспроиз");
    let pause = lower.contains("pause") || lower.contains("пауза");
    play && !pause
}

pub(super) fn looks_async(code: &str) -> bool {
    let c: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    c.contains("setTimeout(")
        || c.contains("setInterval(")
        || c.contains("await")
        || c.contains("Promise")
        || c.contains(".then(")
}

/// Понятный текст вместо сырого исключения: про CSP и запрет выполнения.
pub(super) fn csp_message(error: &str) -> String {
    let lower = error.to_lowercase();
    if lower.contains("unsafe-eval")
        || lower.contains("content security policy")
        || lower.contains("content-security-policy")
        || lower.contains("evalerror")
    {
        return "страница запрещает выполнение скриптов (CSP без unsafe-eval) — \
                на этом сайте browser_js не работает"
            .to_string();
    }
    error.to_string()
}

/// Firefox из AppleScript не управляется — честно говорим, а не молчим.
pub(super) const FIREFOX_NO_JS: &str =
    "Firefox не умеет выполнять JavaScript из AppleScript — открой страницу в Safari или Chrome";

/// Браузеры-кандидаты: тот, что впереди, и дальше остальные запущенные.
///
/// Перебор нужен из-за настроек: в Safari может быть выключено «Allow
/// JavaScript from Apple Events», и тогда работать надо в том браузере, где
/// разрешение есть.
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

/// Обернуть код пользователя в скрипт, который вернёт результат строкой.
///
/// Код исполняется **один раз и как программа**: значение последнего
/// выражения становится результатом. Раньше код компилировался дважды
/// (сначала как выражение, потом как тело функции), и всё, что не было
/// чистым выражением, отдавало `undefined` — 60 % вызовов в живом логе.
///
/// Один раз — значит ровно один раз: если код упал при выполнении, он не
/// перезапускается. Исключение одно — синтаксическая ошибка «Illegal return
/// statement» (код с `return` на верхнем уровне): это ошибка *разбора*,
/// ничего не исполнилось, и такой код честно переносится в тело функции.
///
/// Побочные эффекты страницы не трогаем, но перехватываем `console.log`:
/// для агента это единственный канал отладки — иначе модель пишет в
/// консоль и не видит результата.
///
/// Скрипт — одной строкой: AppleScript-литерал не должен зависеть от того,
/// как конкретная версия osascript относится к переводам строк.
///
/// Универсальные помощники для кода модели в `browser_js`: карта страницы,
/// поиск по видимому тексту/aria-label/placeholder/связанному label, клик,
/// заполнение поля и отправка Enter.
///
/// Ничего не знают о конкретных сайтах: работают через доступные имена
/// элементов, поэтому подходят любой странице. Модель 0.8B не обязана
/// помнить CSS-селекторы — она может написать `__jarvis.map()`,
/// `__jarvis.click('Войти')`, `__jarvis.fill('Поиск', 'ноутбук')` и
/// `__jarvis.enter('Поиск')`.
pub(super) const BROWSER_HELPERS_JS: &str = r##"var __jarvis=(function(){var vis=function(el){if(!el)return false;if(el.hidden)return false;var r=el.getBoundingClientRect();if(r.width>0&&r.height>0)return true;if(el.offsetParent!==null)return true;var st=window.getComputedStyle?window.getComputedStyle(el):null;return !!st&&st.display!=='none'&&st.visibility!=='hidden'};var txt=function(el){try{return (el.textContent||'').replace(/\s+/g,' ').trim()}catch(e){return ''}};var attrs=function(el){var a=[];try{var ks=['aria-label','title','placeholder','name','id','alt','value'];for(var i=0;i<ks.length;i++){var v=el.getAttribute(ks[i]);if(v)a.push(v)}}catch(e){}try{if(el.labels&&el.labels.length&&el.labels[0])a.push(el.labels[0].textContent||'')}catch(e){}a.push(txt(el));return a};var lab=function(el){var a=attrs(el);for(var i=0;i<a.length;i++){if(a[i])return a[i].slice(0,80)}return ''};var mapLab=function(el){var l=lab(el);var t=txt(el);if(t&&t!==l&&t.length<60)return l+' ('+t+')';return l};var has=function(el,t){var a=attrs(el);for(var i=0;i<a.length;i++){if(a[i]&&a[i].toLowerCase().indexOf(t)>=0)return true}return false};var all=function(){return document.querySelectorAll('a,button,input,textarea,select,[contenteditable="true"],[contenteditable=""],[role="button"],[role="textbox"],summary')};var isField=function(el){var tag=(el.tagName||'').toLowerCase();if(tag==='input'||tag==='textarea'||tag==='select')return true;if(el.isContentEditable)return true;try{return (el.getAttribute('role')||'')==='textbox'}catch(e){return false}};var match=function(text){var t=(text||'').toLowerCase();var out=[];var els=all();for(var i=0;i<els.length;i++){var el=els[i];if(!vis(el))continue;if(has(el,t))out.push(el)}return out};var words=function(s){return (s||'').toLowerCase().split(/[^a-zа-яё0-9]+/).filter(function(w){return w.length>2})};var hasWord=function(v,n){try{return new RegExp('(^|[^a-zа-яё0-9])'+n+'([^a-zа-яё0-9]|$)').test(v)}catch(e){return false}};var sim=function(a,b){a=(a||'').toLowerCase();b=(b||'').toLowerCase();if(!a||!b)return 0;if(a===b)return 100;if(a.indexOf(b)>=0||b.indexOf(a)>=0)return 50+Math.min(a.length,b.length);var n=0,lim=Math.min(a.length,b.length);for(var i=0;i<lim;i++){if(a.charAt(i)!==b.charAt(i))break;n++}var A=words(a),B=words(b);for(var j=0;j<A.length;j++){for(var k=0;k<B.length;k++){if(A[j]===B[k])return 10+A[j].length}}return n};var near=function(t){var q=(t||'').toLowerCase();var els=all();var scored=[];for(var i=0;i<els.length;i++){var el=els[i];if(!vis(el))continue;var a=attrs(el);var s=0;for(var j=0;j<a.length;j++){var v=sim(a[j],q);if(v>s)s=v}if(s>0)scored.push([s,mapLab(el)])}scored.sort(function(x,y){return y[0]-x[0]});var out=[];for(var k=0;k<scored.length&&out.length<8;k++){if(out.indexOf(scored[k][1])<0)out.push(scored[k][1])}if(out.length===0){for(var m=0;m<els.length&&out.length<8;m++){if(!vis(els[m]))continue;var l2=mapLab(els[m]);if(l2&&out.indexOf(l2)<0)out.push(l2)}}return out};var map=function(){var c=[];var add=function(s){if(s&&c.indexOf(s)<0&&c.length<24)c.push(s)};var els=all();for(var i=0;i<els.length;i++){var el=els[i];if(!vis(el)||!isField(el))continue;var l=mapLab(el);if(!l)continue;var tag=(el.tagName||'').toLowerCase();var t='';try{t=(el.getAttribute('type')||'').toLowerCase()}catch(e){}add((tag==='input'?(t?'input['+t+']':'input'):tag)+' «'+l+'»')}for(var j=0;j<els.length;j++){var b=els[j];if(!vis(b)||isField(b))continue;var tag2=(b.tagName||'').toLowerCase();var l2=mapLab(b);if(!l2)continue;if(tag2==='a'){var h='';try{h=b.getAttribute('href')||''}catch(e){}if(!h||h.charAt(0)==='#'||/^javascript:/i.test(h))continue;add('ссылка «'+l2+'» → '+h.slice(0,80))}else{add('кнопка «'+l2+'»')}}return c.join('; ')};var setVal=function(el,v){try{el.focus();if(el.isContentEditable){el.textContent=v;el.dispatchEvent(new Event('input',{bubbles:true}));return true}var proto=Object.getPrototypeOf(el);var d=proto&&Object.getOwnPropertyDescriptor(proto,'value');if(d&&d.set)d.set.call(el,v);else el.value=v;el.dispatchEvent(new Event('input',{bubbles:true}));el.dispatchEvent(new Event('change',{bubbles:true}));return true}catch(e){return false}};var pick=function(list,n){var k=n||0;for(var i=0;i<list.length;i++){if(k--<=0)return list[i]}return null};var fieldsOf=function(t){var els=match(t);var out=[];for(var i=0;i<els.length;i++){if(isField(els[i]))out.push(els[i])}return out};var pressEnter=function(el){try{el.focus()}catch(e){}var init={key:'Enter',code:'Enter',keyCode:13,which:13,bubbles:true,cancelable:true};var fresh=true;try{fresh=el.dispatchEvent(new KeyboardEvent('keydown',init))}catch(e){}try{el.dispatchEvent(new KeyboardEvent('keypress',init));el.dispatchEvent(new KeyboardEvent('keyup',init))}catch(e){}if(fresh){var f=el.form||(el.closest?el.closest('form'):null);if(f&&f.requestSubmit){try{f.requestSubmit();return 'submitted: '+lab(el)}catch(e){}}}return 'enter: '+lab(el)};var secret=function(el){var l=(lab(el)||'').toLowerCase();return /парол|passw|однораз|otp|2fa|смс|sms|(^|[^a-zа-яё0-9])код([^a-zа-яё0-9]|$)/.test(l)};var play=function(){var names=['listen','слушать','play','playback','воспроизвести','воспроизведение'];var els=all();var target=null;for(var i=0;i<els.length&&!target;i++){var el=els[i];if(!vis(el))continue;var tag=(el.tagName||'').toLowerCase();if(tag==='video'||tag==='audio')continue;var a=attrs(el);for(var j=0;j<a.length&&!target;j++){var v=(a[j]||'').toLowerCase().trim();if(!v)continue;for(var k=0;k<names.length;k++){var n=names[k];if(v===n||v.indexOf(n)===0||hasWord(v,n)){target=el;break}}}}if(!target)return 'not found: play. Похожие: '+near('play').join(', ');try{target.click();return 'played: '+lab(target)}catch(e){return 'not clickable: '+lab(target)}};return {map:map,find:function(t){var els=match(t);var out=[];for(var i=0;i<els.length&&out.length<20;i++)out.push(mapLab(els[i]));return out},click:function(t,n){var el=pick(match(t),n);if(!el)return 'not found: '+t+'. Похожие: '+near(t).join(', ');try{el.click();return 'clicked: '+lab(el)}catch(e){return 'not clickable: '+lab(el)}},fill:function(t,v,n){var el=pick(fieldsOf(t),n);if(!el)return 'no field: '+t+'. Похожие: '+near(t).join(', ');if(secret(el))return 'refused: поле «'+lab(el)+'» — пароль и коды вводит сам пользователь';return setVal(el,v)?'filled: '+lab(el):'not filled: '+lab(el)},enter:function(t,n){var el=pick(fieldsOf(t),n);if(!el)return 'no field: '+t+'. Похожие: '+near(t).join(', ');if(secret(el))return 'refused: поле «'+lab(el)+'» — пароль и коды вводит сам пользователь';return pressEnter(el)},press:function(key){var el=document.activeElement;if(!el||el===document.body)return 'no active element';var k=key||'Enter';try{el.dispatchEvent(new KeyboardEvent('keydown',{key:k,code:k,keyCode:13,which:13,bubbles:true,cancelable:true}))}catch(e){}return 'pressed: '+k+' on '+lab(el)},play:play,text:function(){var b=document.body;var s=b?(b.innerText||b.textContent||''):'';return s.length>5000?s.slice(0,5000)+'\n…обрезано':s},url:function(){return location.href||''}}})();"##;

/// Живёт на уровне модуля, потому что используется дважды: внутри
/// основного скрипта и отдельным запросом после паузы — страница
/// перерисовывает кнопки не мгновенно, и мгновенный снимок не видит
/// включения.
pub(super) const STATE_FN_JS: &str = r#"function(){try{var vis=function(el){if(!el)return false;if(el.hidden)return false;var r=el.getBoundingClientRect();if(r.width>0&&r.height>0)return true;if(el.offsetParent!==null)return true;var st=window.getComputedStyle?window.getComputedStyle(el):null;return !!st&&st.display!=='none'&&st.visibility!=='hidden'};var label=function(el){var a='';try{a=el.getAttribute('aria-label')||el.getAttribute('title')||''}catch(e){}return ((a||el.textContent||'')+'').toLowerCase()};var has=function(s,w){return s.split(/[^a-zа-яё0-9]+/).indexOf(w)>=0};var els=document.querySelectorAll('button,a,[role="button"]');var pause=false,play=false;for(var i=0;i<els.length;i++){var el=els[i];if(!vis(el))continue;var lb=label(el);if(!pause&&(has(lb,'pause')||has(lb,'пауза')))pause=true;if(!play&&has(lb,'play'))play=true}var m=document.querySelectorAll('video,audio');var media=0;for(var j=0;j<m.length;j++){if(!m[j].paused&&!m[j].ended)media++}return {playing:media>0||pause,media:media,pause:pause,play:play}}catch(e){return null}}"#;

pub(super) fn browser_js_script(
    code: &str,
    expect: Option<&str>,
    goal: crate::platform::PlaybackGoal,
) -> String {
    let quoted = serde_json::to_string(code).unwrap_or_else(|_| "\"\"".to_string());
    let quoted_expect = match expect {
        Some(e) if !e.trim().is_empty() => {
            serde_json::to_string(e.trim()).unwrap_or_else(|_| "\"\"".to_string())
        }
        _ => "\"\"".to_string(),
    };
    // Скрипт без `return` возвращает undefined: оборачиваем последнее
    // выражение в return, чтобы результат не терялся (P4).
    let quoted_auto = match auto_return_body(code) {
        Some(body) => serde_json::to_string(&body).unwrap_or_else(|_| "\"\"".to_string()),
        None => "\"\"".to_string(),
    };
    // Один ответ — JSON: значение, ошибка, заголовок, URL, консоль и
    // результат проверки `expect`.
    let mut js = String::from(
        r#"(function(){var __state=null;var __before=null;var __pack=function(o){o.title=document.title||'';o.url=location.href||'';o.ready=document.readyState||'';o.state=__state;o.stateBefore=__before;return JSON.stringify(o)};var __text=function(v){if(v===undefined)return '';if(v===null)return 'null';if(typeof v==='string')return v.length>60000?v.slice(0,60000):v;if(typeof v==='number'||typeof v==='boolean')return String(v);try{return JSON.stringify(v,function(k,x){if(x&&typeof Node!=='undefined'&&x instanceof Node)return (x.textContent||x.outerHTML||'').slice(0,2000);return x})}catch(e){return String(v).slice(0,60000)}};var __msg=function(e){return (e&&e.message)?String(e.message):String(e)};"#,
    );
    js.push_str("var __code=");
    js.push_str(&quoted);
    js.push_str(";var __expect=");
    js.push_str(&quoted_expect);
    js.push_str(";var __auto=");
    js.push_str(&quoted_auto);
    // Цель: 1 — музыка должна играть, 0 — должна молчать, -1 — неизвестно.
    let goal_num = match goal {
        crate::platform::PlaybackGoal::Playing => "1",
        crate::platform::PlaybackGoal::Stopped => "0",
        crate::platform::PlaybackGoal::Unknown => "-1",
    };
    js.push_str(";var __goal=");
    js.push_str(goal_num);
    // Перехват консоли: собираем вызовы и возвращаем их в ответе.
    js.push_str(r#";var __logs=[];var __c=typeof console!=='undefined'?console:null;var __oldLog=__c&&__c.log;var __oldInfo=__c&&__c.info;var __cap=function(){try{var __a=[];for(var __i=0;__i<arguments.length;__i++)__a.push(__text(arguments[__i]));__logs.push(__a.join(' '))}catch(e){}};if(__c){__c.log=__cap;__c.info=__cap}var __done=function(o){if(__c){__c.log=__oldLog;__c.info=__oldInfo}return __pack(o)};"#);
    // Состояние плеера на странице и защита от клика, который выключает
    // уже включённое: кнопка play/pause переключает, а не включает.
    let state_chunk = format!(
        "var __goal=__GOAL__;var __readState={};__before=__readState();__state=__before;",
        STATE_FN_JS
    );
    js.push_str(&state_chunk.replace("__GOAL__", goal_num));
    // Помощники доступны коду модели как `__jarvis`: карта страницы, клик и
    // заполнение поля по видимому имени — без знания CSS-селекторов сайта.
    js.push_str(BROWSER_HELPERS_JS);
    // Адрес, который код собирается открыть: проверяем его против ссылок
    // страницы (LG-8: «не угадывай адрес» проверяется инструментом).
    js.push_str(r#"var __nav=null;var __nm=__code.match(/location\s*\.\s*href\s*=\s*([^\s;]+)/);if(__nm){var __t=__nm[1].replace(/^[^\w\/]+/,'').replace(/[\x22\x27\x60;\)\]\}]+$/,'');if(__t.length>1&&(__t.charAt(0)==='/'||/^https?:\/\//i.test(__t)))__nav=__t}"#);
    js.push_str(r#"if(__nav!==null){try{var __b=document.createElement('a');__b.href=__nav;var __tp=__b.pathname.replace(/\/+$/,'')||'/';var __keys=[];var __tq=__b.search.replace(/^\?/,'');if(__tq){var __ps=__tq.split('&');for(var __p=0;__p<__ps.length;__p++){var __k=__ps[__p].split('=')[0];if(__k&&__keys.indexOf(__k)<0)__keys.push(__k)}}if(__b.host===location.host&&__tp!=='/'){var __as=document.querySelectorAll('a[href]');var __okPath=false;var __known=[];var __list=[];for(var __i=0;__i<__as.length;__i++){var __a=document.createElement('a');__a.href=__as[__i].getAttribute('href');if(__a.host!==location.host)continue;var __pp=__a.pathname.replace(/\/+$/,'')||'/';__list.push(__pp);var __sq=__a.search.replace(/^\?/,'');if(__sq){var __ss=__sq.split('&');for(var __q=0;__q<__ss.length;__q++){var __k2=__ss[__q].split('=')[0];if(__k2&&__known.indexOf(__k2)<0)__known.push(__k2)}}if(__pp===__tp||__pp.indexOf(__tp+'/')===0||__tp.indexOf(__pp+'/')===0)__okPath=true}var __fs=document.querySelectorAll('form');for(var __f=0;__f<__fs.length;__f++){var __els=__fs[__f].querySelectorAll('input,select');for(var __e=0;__e<__els.length;__e++){var __nn=__els[__e].getAttribute('name');if(__nn&&__known.indexOf(__nn)<0)__known.push(__nn)}}var __bad=[];for(var __z=0;__z<__keys.length;__z++){if(__known.indexOf(__keys[__z])<0)__bad.push(__keys[__z])}if(__list.length>0&&!__okPath){return __done({ok:false,error:'На странице нет ссылки на '+__nav+'. Доступные разделы: '+__list.slice(0,15).join(', '),logs:__logs})}}}catch(e){}}"#);
    // Выполнение: программа, а не тело функции. Значение последнего
    // выражения — результат; `return` на верхнем уровне — единственный
    // случай, когда код выполняется второй раз, и только как тело функции.
    js.push_str(r#"var __out={ok:false,error:'',result:'',logs:__logs,expect:null,expectValue:null,expectError:'',map:'',expectExpr:''};try{var __res,__err=null,__run=null;try{__run=new Function('__jarvis','__c','return eval(__c)')}catch(e){__err=__msg(e)}if(__err===null){try{__res=__run.call(window,__jarvis,__code)}catch(e){var __m=__msg(e);if(e instanceof SyntaxError){try{var __f=new Function('__jarvis',__code);__res=__f.call(window,__jarvis)}catch(e2){__err=__m}}else{__err=__m}}}if(__err===null&&__res===undefined&&__auto){try{var __f2=new Function('__jarvis',__auto);var __r2=__f2.call(window,__jarvis);if(__r2!==undefined)__res=__r2}catch(e4){}}var __has=__expect.length>0;var __ev=null;var __exErr=null;if(__err===null&&__has){try{__ev=eval(__expect)}catch(e3){__exErr=__msg(e3)}}__out.ok=__err===null;__out.error=__err||'';__out.result=__text(__res);__out.expect=__has&&__exErr===null?!!__ev:null;__out.expectValue=__has&&__exErr===null?__text(__ev):null;__out.expectError=__exErr||''}catch(e){__out.error=__msg(e)}try{__out.expectExpr=__expect}catch(e5){}try{__out.map=__jarvis.map()}catch(e6){}try{var __s2=__readState();if(__s2){__state=__s2}}catch(e2){}return __done(__out)})()"#);
    js
}

/// Оборачиваем последнее выражение кода в `return`.
///
/// Скрипт без `return` возвращает undefined: агент получал «Выполнено (значение
/// undefined)» и уходил делать следующий шаг вслепую. Обёртка выполняется
/// вторым проходом и только если первый вернул undefined.
pub(super) fn auto_return_body(code: &str) -> Option<String> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Код с фигурными скобками разбирать нельзя: там function и if, а у них
    // значения нет. Лучше честное undefined, чем сломанный скрипт.
    if trimmed.contains('{') || trimmed.contains('}') {
        return None;
    }
    let parts: Vec<&str> = trimmed.split(';').collect();
    let idx = parts.iter().rposition(|p| !p.trim().is_empty())?;
    let last = parts[idx].trim();
    let head = parts[..idx].join(";");
    // `var x = выражение` → возвращаем само выражение.
    let expr = match decl_assignment(last) {
        Some(expr) => expr,
        None => {
            if is_statement_start(last) {
                return None;
            }
            last
        }
    };
    if expr.is_empty() {
        return None;
    }
    if head.trim().is_empty() {
        Some(format!("return ({expr});"))
    } else {
        Some(format!("{head};return ({expr});"))
    }
}

/// Выражение из объявления `var x = …`: возвращаем правую часть.
pub(super) fn decl_assignment(stmt: &str) -> Option<&str> {
    let rest = stmt
        .strip_prefix("var ")
        .or_else(|| stmt.strip_prefix("let "))
        .or_else(|| stmt.strip_prefix("const "))?;
    let (name, value) = rest.split_once('=')?;
    if name.trim().is_empty() || name.contains(['(', ')', '+', '-', '*', '/']) {
        return None;
    }
    let value = value.trim();
    if value.starts_with('=') {
        return None;
    }
    Some(value)
}

/// Начало конструкции без значения: возвращать нечего.
pub(super) fn is_statement_start(stmt: &str) -> bool {
    pub(super) const KEYWORDS: &[&str] = &[
        "var", "let", "const", "function", "class", "if", "for", "while", "switch", "try", "throw",
        "return", "do", "else", "break", "continue",
    ];
    let word = stmt
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    KEYWORDS.contains(&word)
}

/// Проверяема ли строка `expect` по карте страницы.
///
/// Если expect ссылается на селектор, которого не было в `__jarvis.map()`,
/// результат проверки нельзя читать как «не подтверждено»: агент проверял то,
/// чего на странице не было.
pub(super) fn expect_is_checkable(expect: &str, map: &str) -> bool {
    let keys = expect_selector_keys(expect);
    if keys.is_empty() {
        return true;
    }
    let map_tokens = map_tokens(map);
    keys.iter()
        .all(|parts| parts.iter().any(|part| map_tokens.contains(part)))
}

/// Селекторы из строки `expect`: для каждого — список значимых частей.
pub(super) fn expect_selector_keys(expect: &str) -> Vec<Vec<String>> {
    let lower = expect.to_lowercase();
    let selector_ctx = [
        "queryselector",
        "queryselectorall",
        "getelementbyid",
        "getelementsbyclassname",
        "getelementsbyname",
    ]
    .iter()
    .any(|m| lower.contains(m));
    let mut out = Vec::new();
    for raw in quoted_parts(expect) {
        let value = raw.trim().to_lowercase();
        if value.is_empty() {
            continue;
        }
        let looks_selector = selector_ctx
            || value.starts_with('#')
            || value.starts_with('.')
            || value.starts_with('[')
            || value.contains('[')
            || value.contains('=');
        if !looks_selector {
            continue;
        }
        let parts: Vec<String> = value
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|p| p.chars().count() >= 3)
            .map(|p| p.to_string())
            .collect();
        if parts.is_empty() {
            continue;
        }
        out.push(parts);
    }
    out
}

/// Части строки в кавычках: '…' и "…".
pub(super) fn quoted_parts(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let q = chars[i];
        if q == '\'' || q == '"' {
            let mut cur = String::new();
            i += 1;
            while i < chars.len() && chars[i] != q {
                cur.push(chars[i]);
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            out.push(cur);
        } else {
            i += 1;
        }
    }
    out
}

/// Значимые слова карты страницы: «кнопка «Playback (Play)»» → playback, play.
pub(super) fn map_tokens(map: &str) -> Vec<String> {
    map.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| t.chars().count() >= 3)
        .map(|t| t.to_lowercase())
        .collect()
}

/// URL активной вкладки браузера. Для Safari — front document, для
/// Chromium-браузеров — active tab of front window.
pub(super) fn front_tab_url(browser: Browser) -> Option<String> {
    if browser == Browser::Firefox || !app_running(browser.process()) {
        return None;
    }
    let script = match browser {
        Browser::Safari => r#"tell application "Safari" to get URL of front document"#.to_string(),
        Browser::Firefox => return None,
        _ => format!(
            r#"tell application "{}" to get URL of active tab of front window"#,
            browser.process()
        ),
    };
    let out = osascript(&script).ok()?;
    let url = out.trim().trim_matches('"').to_string();
    (url.starts_with("http://") || url.starts_with("https://")).then_some(url)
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
        if browser == Browser::Firefox {
            continue;
        }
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
    let js = r#"(function(){try{var a=document.querySelectorAll('a[href]');var out=[];for(var i=0;i<a.length&&out.length<300;i++){var h=a[i].getAttribute('href');if(!h)continue;var u=new URL(h,location.href);if(u.host!==location.host)continue;out.push(u.pathname)}return JSON.stringify(out)}catch(e){return "[]"}})()"#;
    let out = osascript(&browser.script(js)).ok().unwrap_or_default();
    serde_json::from_str::<Vec<String>>(out.trim()).unwrap_or_default()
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
        if browser == Browser::Firefox {
            continue;
        }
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

/// Текст отрисованной страницы из активной вкладки: заголовок и `innerText`.
/// JSON собирается в самой странице — так один AppleScript-вызов отдаёт всё,
/// а не несколько round-trip'ов.
pub(super) fn rendered_page(browser: Browser) -> Result<(String, String), String> {
    // Кроме текста отдаём карту полей, кнопок и ссылок: модель иначе
    // угадывает селекторы (`input[placeholder*="Search"]` на странице, где
    // поле называется иначе) и жжёт шаги на пробы. Карта идёт в начале
    // текста, чтобы не обрезалась лимитом промпта.
    let mut js = String::from("(function(){try{var b=document.body;");
    js.push_str(BROWSER_HELPERS_JS);
    js.push_str("var ctrl=__jarvis.map();var text=b?(b.innerText||b.textContent||''):'';if(ctrl)text='Поля, кнопки и ссылки: '+ctrl+'\\n\\n'+text;return JSON.stringify({title:document.title||'',text:text,ready:document.readyState||'',url:location.href||''})}catch(e){return JSON.stringify({title:'',text:'',ready:'',url:'',error:String(e&&e.message?e.message:e)})}})()");
    let out = osascript(&browser.script(&js)).map_err(|e| friendly_access_error(&e))?;
    let out = out.trim();
    if out.is_empty() {
        return Err("браузер вернул пустую страницу".to_string());
    }
    let value: serde_json::Value =
        serde_json::from_str(out).map_err(|e| format!("ответ браузера не разобрался: {e}"))?;
    if let Some(error) = value
        .get("error")
        .and_then(|v| v.as_str())
        .filter(|e| !e.is_empty())
    {
        return Err(format!("страница не читается: {error}"));
    }
    let title = value
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let text = value
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Ok((title, text))
}

/// Прочитать страницу из уже открытой вкладки браузера, если её URL совпал.
///
/// HTTP-клиент не видит вход, который пользователь сделал в Safari: cookies
/// браузера ему недоступны. Поэтому для открытой страницы берём отрисованный
/// DOM — с сессией, скриптами и всем, что видит человек. `Ok(None)` — вкладка
/// не найдена, читателю стоит попробовать HTTP.
pub fn read_browser_page(url: &str) -> Result<Option<(String, String)>, String> {
    let url = url.trim();
    if url.is_empty() {
        return Ok(None);
    }
    let mut first_error: Option<String> = None;
    for browser in front_browsers() {
        if browser == Browser::Firefox {
            continue;
        }
        let Some(actual) = front_tab_url(browser) else {
            continue;
        };
        if !same_page(url, &actual) {
            continue;
        }
        let mut last_page: Option<(String, String)> = None;
        let mut page_error: Option<String> = None;
        // SPA дорисовывает содержимое после перехода: короткий/пустой текст
        // на первом заходе — это «ещё грузится», а не «страница пустая».
        for attempt in 0..4 {
            match rendered_page(browser) {
                Ok(page) => {
                    let enough = page.1.chars().count() >= 120;
                    last_page = Some(page);
                    if enough || attempt == 3 {
                        break;
                    }
                }
                Err(e) => {
                    page_error = Some(e);
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(350));
        }
        if let Some((title, text)) = last_page
            && !text.trim().is_empty()
        {
            // innerText больших лент бывает огромным; агенту хватит статьи.
            let text = text.chars().take(60_000).collect::<String>();
            return Ok(Some((title, text)));
        }
        if first_error.is_none() {
            first_error = page_error;
        }
    }
    match first_error {
        Some(e) => Err(e),
        None => Ok(None),
    }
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
        if browser == Browser::Firefox {
            return Err(FIREFOX_NO_JS.to_string());
        }
        if !app_running(browser.process()) {
            return Err(format!("{} не запущен", browser.title()));
        }
        return Ok(Some(MusicTarget::BrowserTab(browser)));
    }
    let mut blocked: Option<String> = None;
    for browser in [
        Browser::Chrome,
        Browser::Safari,
        Browser::Edge,
        Browser::Brave,
        Browser::Arc,
        Browser::Yandex,
    ] {
        if !app_running(browser.process()) {
            continue;
        }
        match media_playing_count(browser) {
            Some(0) => {}
            Some(_) => return Ok(Some(MusicTarget::BrowserTab(browser))),
            None => {
                // Причину неудачи читаем отдельным запросом: она решает, что
                // именно сказать пользователю.
                let reason = match osascript(&browser.script("1")) {
                    Ok(_) => format!(
                        "не удалось прочитать состояние вкладки в {}",
                        browser.title()
                    ),
                    Err(e) if is_permission_error(&e) => permission_hint(),
                    Err(e) => friendly_access_error(&e),
                };
                if blocked.is_none() {
                    blocked = Some(reason);
                }
            }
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
