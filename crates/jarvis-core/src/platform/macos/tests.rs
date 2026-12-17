//! Тесты платформенных действий macOS.

use super::apps::*;
use super::browser::*;
use super::notes::*;
use super::windows::*;
use std::process::Command;

/// Поддельная страница для проверки помощников в node.
const HELPERS_TEST_PAGE: &str = r#"
var els=[
 {tagName:'button',textContent:'Listen',attrs:{'aria-label':'Playback'}},
 {tagName:'input',textContent:'',attrs:{'aria-label':'Пароль'}}
];
function mk(o){return {tagName:o.tagName,textContent:o.textContent,hidden:false,isContentEditable:false,
 getAttribute:function(k){return o.attrs[k]!==undefined?o.attrs[k]:null},
 getBoundingClientRect:function(){return {width:10,height:10}},
 offsetParent:{},labels:null,form:null,closest:null,
 click:function(){this.clicked=true},focus:function(){},dispatchEvent:function(){return true}}}
els=els.map(mk);
globalThis.document={querySelectorAll:function(){return els},body:{innerText:'Listen'}};
globalThis.window={getComputedStyle:function(){return {display:'block',visibility:'visible'}}};
globalThis.location={href:'https://example.com'};
"#;

/// Что проверяем в помощниках.
const HELPERS_TEST_CALLS: &str = r#"
console.log(__jarvis.click('Listen'));
console.log(__jarvis.click('Playback'));
console.log(__jarvis.play());
console.log(__jarvis.click('НетТакого'));
console.log(__jarvis.fill('Пароль','секрет'));
console.log(__jarvis.map());
"#;

/// P4: скрипт без `return` получает авто-обёртку последнего выражения.
#[test]
fn auto_return_wraps_last_expression() {
    assert_eq!(
        auto_return_body("document.title").as_deref(),
        Some("return (document.title);")
    );
    assert_eq!(
        auto_return_body("var x = document.querySelector('.p');").as_deref(),
        Some("return (document.querySelector('.p'));")
    );
    // Значения у такой конструкции нет — оборачивать нечего.
    assert!(auto_return_body("if (a) { b(); }").is_none());
    assert!(auto_return_body("").is_none());
}

/// P4: проверка по несуществующему селектору — «не проверяемо», а не
/// «НЕ подтверждено»: элемента на странице не было вовсе.
#[test]
fn expect_checkability_uses_page_map() {
    let map = "input «Поиск»; кнопка «Playback (Play)»";
    assert!(expect_is_checkable(
        "document.querySelector('input[name=q]')",
        map
    ));
    assert!(!expect_is_checkable(
        "document.querySelector('[data-testid=go]')",
        map
    ));
    // Проверка без селектора — обычная, её не помечаем.
    assert!(expect_is_checkable("document.title.length > 0", map));
}

/// P4: кнопка с текстом «Listen» и aria-label «Playback» находится по
/// любому из двух имён, play() её нажимает, а пароль в поле не вводится.
///
/// Проверяем настоящий JS в node с поддельной страницей: без браузера
/// осталась бы только проверка строк, а это не проверка.
#[test]
fn helpers_find_button_by_text_or_aria_label() {
    let script = format!(
        "{}\n{}\n{}",
        HELPERS_TEST_PAGE, BROWSER_HELPERS_JS, HELPERS_TEST_CALLS
    );
    let Ok(output) = std::process::Command::new("node")
        .arg("-e")
        .arg(&script)
        .output()
    else {
        eprintln!("node не найден — проверка JS-помощников пропущена");
        return;
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "node упал: {stdout}");
    assert!(
        stdout.contains("clicked: Playback"),
        "click('Listen') не нашёл кнопку: {stdout}"
    );
    assert!(
        stdout.contains("played: Playback"),
        "play() не нажал кнопку воспроизведения: {stdout}"
    );
    assert!(
        stdout.contains("not found: НетТакого"),
        "нет отказа по несуществующему имени: {stdout}"
    );
    assert!(
        stdout.contains("Похожие:"),
        "нет списка похожих элементов: {stdout}"
    );
    assert!(
        stdout.contains("refused:"),
        "пароль в поле вводить нельзя: {stdout}"
    );
}

/// Имя приложения приходит из речи, а значит может содержать кавычки.
/// В AppleScript-литерал такое имя вставлять нельзя без экранирования.
#[test]
fn applescript_escape_protects_quit_script() {
    let app = "Мой \"Браузер\"";
    let script = format!("tell application \"{}\" to quit", applescript_escape(app));
    assert_eq!(
        script, "tell application \"Мой \\\"Браузер\\\"\" to quit",
        "{script}"
    );
}

#[test]
fn alias_maps_common_names() {
    assert_eq!(alias("хром"), Some("Google Chrome"));
    assert_eq!(alias("гугл хром"), Some("Google Chrome"));
    assert_eq!(alias("браузер"), Some("Safari"));
    assert_eq!(alias("неизвестное приложение"), None);
    // «яндекс карты» — сайт, а не Apple Maps: суффикс «карты» через
    // границу слова не должен совпадать с алиасом.
    assert_eq!(alias("яндекс карты"), None);
    assert_eq!(alias("карты"), Some("Maps"));
}

/// Регрессия: `pgrep -f "Notes.app"` находил Spotlight-расширение внутри
/// бандла (`…/Notes.app/Contents/PlugIns/…appex` — висит в фоне почти
/// всегда), закрытые Заметки считались «уже открытыми», и окно не
/// появлялось. Запущенное приложение — только главный исполняемый файл
/// бандла, не любой процесс с путём бандла в аргументах.
#[test]
fn bundle_extension_does_not_count_as_running_app() {
    // На машине с реально открытыми Заметками проверять нечего.
    if app_running("Notes") {
        eprintln!("⚠️ Notes открыты — проверка ложного «уже открыт» пропущена");
        return;
    }
    // Процесс с аргументом-путём внутрь бандла: для pgrep -f это ровно
    // то, как выглядит работающий appex.
    let mut child = Command::new("perl")
        .args([
            "-e",
            "sleep 5",
            "/System/Applications/Notes.app/Contents/PlugIns/com.apple.Notes.SpotlightIndexExtension.appex/Contents/MacOS/com.apple.Notes.SpotlightIndexExtension",
        ])
        .spawn()
        .expect("perl входит в macOS");
    assert!(
        !app_running("Notes"),
        "расширение внутри бандла не делает приложение запущенным"
    );
    let _ = child.kill();
    let _ = child.wait();
}

/// Путь главного исполняемого файла бандла в аргументах — это и есть
/// запущенное приложение, даже если имя процесса не совпадает с бандлом
/// («Code» vs «Visual Studio Code»).
#[test]
fn main_executable_path_counts_as_running_app() {
    let mut child = Command::new("perl")
        .args([
            "-e",
            "sleep 5",
            "/Applications/Notes.app/Contents/MacOS/Notes",
        ])
        .spawn()
        .expect("perl входит в macOS");
    assert!(
        app_running("Notes"),
        "главный исполняемый файл бандла — запущенное приложение"
    );
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn iso_parsers_reject_garbage() {
    assert_eq!(parse_iso_date("2026-10-04"), Some((2026, 10, 4)));
    assert_eq!(parse_iso_date("завтра"), None);
    assert_eq!(parse_iso_date("2026-13-04"), None);
    assert_eq!(parse_iso_time("9:41"), Some((9, 41)));
    assert_eq!(parse_iso_time("25:00"), None);
    assert_eq!(parse_iso_time("утром"), None);
}

#[test]
fn window_error_is_reported() {
    // Раньше неудача выглядела как успех, и модель повторяла команду.
    // В консольной сборке к «не найдено» может примешиваться отказ
    // разрешений — оба исхода честно провальные, оба должны сработать.
    let out = window_control("restore", Some("приложения-нет-такого"));
    assert!(
        out.contains("не найден") || out.contains("Не могу управлять окнами"),
        "получено: {out}"
    );
    assert!(!out.starts_with("готово"), "получено: {out}");
}

#[test]
fn osascript_error_keeps_message() {
    // «this is not applescript» компилируется как сравнение и обычно
    // выполняется успешно (unwrap_err падал через раз). Нужен скрипт,
    // который гарантированно возбуждает ошибку выполнения.
    let err = osascript("error \"тест\"").unwrap_err();
    assert!(!err.is_empty());
    assert!(!err.starts_with("osascript завершился"), "получено: {err}");
}

#[test]
fn browser_media_script_matches_the_browser() {
    // Chromium-браузеры получают javascript в активной вкладке, Safari —
    // другой синтаксис. Без «as text»: эта приставка прятала настоящую
    // причину отказа («Allow JavaScript from Apple Events») за «-1700».
    let chrome = Browser::Chrome.script("return 1");
    assert!(chrome.contains("Google Chrome"), "{chrome}");
    assert!(chrome.contains("active tab javascript"), "{chrome}");
    let safari = Browser::Safari.script("return 1");
    assert!(safari.contains("do JavaScript"), "{safari}");
    assert!(!safari.contains("as text"), "{safari}");
    // Firefox управлять так нельзя — скрипта нет, и мы обязаны это знать.
    assert!(Browser::Firefox.script("return 1").is_empty());
}

#[test]
fn media_control_skips_browsers_that_are_not_running() {
    // Не запущенный браузер = None: osascript не зовём и чужую музыку
    // не трогаем, даже если она играет где-то ещё. Safari может успеть
    // запуститься между внешней и внутренней проверкой (живая машина) —
    // тогда вызов легитимен, и это не повод падать.
    if !app_running("Safari") {
        let outcome = control_browser_media(Browser::Safari, "pause");
        assert!(
            outcome.is_none() || app_running("Safari"),
            "Safari не запущен, но osascript всё равно звали: {outcome:?}"
        );
    }
    // Firefox не управляется никогда, даже если запущен.
    assert!(control_browser_media(Browser::Firefox, "pause").is_none());
}

/// Регрессия на живой случай: «поставь на паузу» при пустой «Музыке»
/// отвечало «Поставил на паузу», хотя музыка продолжала играть в браузере.
/// Ложный успех недопустим — лучше честное «останавливать нечего».
#[test]
fn music_control_never_fakes_success() {
    // Если что-то играет (или источник не читается), проверять ложный
    // успех нельзя: тест не должен трогать чужую музыку.
    match current_music_target(None) {
        Ok(None) => {}
        Ok(Some(target)) => {
            eprintln!("⚠️ играет {target:?} — проверка ложного успеха пропущена");
            return;
        }
        Err(reason) => {
            eprintln!("⚠️ источник не читается ({reason}) — проверка пропущена");
            return;
        }
    }
    let pause = music_control("pause", None);
    assert!(pause.is_err(), "пауза без музыки не может быть успехом");
    assert!(
        pause.unwrap_err().contains("нечего"),
        "нужна честная причина: нечего"
    );
    assert!(
        music_control("stop", None).is_err(),
        "стоп без музыки не может быть успехом"
    );
}

/// Скрипт для JavaScript возвращает результат строкой, а код попадает в
/// страницу строкой: иначе синтаксическая ошибка в коде ломала бы весь
/// скрипт, и пользователь получил бы «syntax error» вместо ответа.
#[test]
fn browser_js_script_passes_code_as_a_string() {
    let js = browser_js_script(
        "document.title",
        None,
        crate::platform::PlaybackGoal::Unknown,
    );
    // Код — строкой, а не телом скрипта: синтаксис страницы не должен
    // ломать AppleScript-обёртку.
    assert!(js.contains(r#"__code="document.title""#), "{js}");
    // Код исполняется один раз и как программа: значение последнего
    // выражения — результат. Второй запуск — для кода с return на верхнем
    // уровне: Safari формулирует ошибку по-своему, поэтому повторяем при
    // любом SyntaxError, а не по тексту сообщения.
    assert!(
        js.contains("new Function('__jarvis','__c','return eval(__c)')"),
        "{js}"
    );
    assert!(js.contains("if(e instanceof SyntaxError)"), "{js}");
    assert!(js.contains("new Function('__jarvis',__code)"), "{js}");
    // Консоль перехватывается: иначе модель пишет в пустоту.
    assert!(js.contains("__logs"), "{js}");
    assert!(js.contains("JSON.stringify"), "{js}");
    assert!(js.contains("__pack"), "{js}");
    // AppleScript-литерал не должен содержать переводов строк.
    assert!(!js.contains('\n'), "{js}");
}

/// Баланс фигурных скобок в JavaScript: строковые литералы и
/// регулярные выражения не считаются — в них скобки не имеют смысла.
fn js_brace_balance(js: &str) -> i32 {
    let chars: Vec<char> = js.chars().collect();
    let mut i = 0;
    let mut depth = 0i32;
    while i < chars.len() {
        match chars[i] {
            // Строковый литерал: пропускаем до закрывающей кавычки.
            q @ ('\'' | '"' | '`') => {
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' {
                        i += 2;
                        continue;
                    }
                    let c = chars[i];
                    i += 1;
                    if c == q {
                        break;
                    }
                }
            }
            // Регулярное выражение: пропускаем до закрывающего слэша.
            '/' => {
                let prev = js[..chars[..i].iter().collect::<String>().len()]
                    .trim_end()
                    .chars()
                    .last();
                // Слэш после значения — деление, а не начало регулярки.
                let is_regex =
                    !matches!(prev, Some(c) if c.is_alphanumeric() || c == ')' || c == ']');
                if is_regex {
                    i += 1;
                    let mut in_class = false;
                    while i < chars.len() {
                        let c = chars[i];
                        if c == '\\' {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        if c == '[' {
                            in_class = true;
                        } else if c == ']' {
                            in_class = false;
                        } else if c == '/' && !in_class {
                            break;
                        }
                    }
                } else {
                    i += 1;
                }
            }
            '{' => {
                depth += 1;
                i += 1;
            }
            '}' => {
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    depth
}

/// Скрипт должен быть синтаксически целым: IIFE открыта в начале и
/// закрыта в конце. Лишняя скобка в промежуточном чанке закрывала её
/// раньше времени — весь скрипт переставал парситься, и агент получал
/// «syntax error» вместо результата.
#[test]
fn browser_js_script_has_balanced_braces() {
    let js = browser_js_script(
        "document.querySelector('button').click()",
        Some("document.title !== ''"),
        crate::platform::PlaybackGoal::Playing,
    );
    // Баланс скобок по всему скрипту: закрывающих ровно столько же,
    // сколько открывающих.
    assert_eq!(js_brace_balance(&js), 0, "скобки не сбалансированы: {js}");
    // IIFE закрывается последней: после её закрытия ничего нет.
    assert!(js.ends_with("})()"), "{js}");
    // Состояние плеера читается до и после действия — по нему решается,
    // включила ли музыка модель или остановила.
    assert!(js.contains("__before=__readState()"), "{js}");
    assert!(js.contains("__s2=__readState()"), "{js}");
}

/// Проверка expect едет в скрипт отдельной строкой: её результат
/// становится доказательством, а не частью кода модели.
#[test]
fn browser_js_script_carries_expect_separately() {
    let js = browser_js_script(
        "document.title",
        Some("document.title !== ''"),
        crate::platform::PlaybackGoal::Unknown,
    );
    assert!(js.contains(r#"__expect="document.title !== ''""#), "{js}");
    assert!(js.contains("__expect"), "{js}");
    // Ошибка разбора expect отделена от ошибки кода: иначе удачный клик
    // выглядит как «JavaScript не выполнился».
    assert!(js.contains("expectError"), "{js}");
}

/// Помощники браузера универсальны: работают по видимым именам
/// элементов, а не по адресам или селекторам конкретного сайта.
#[test]
fn browser_js_offers_site_agnostic_helpers() {
    let js = browser_js_script(
        "__jarvis.map()",
        None,
        crate::platform::PlaybackGoal::Unknown,
    );
    for needle in [
        "var __jarvis=",
        "map:map",
        "click:function",
        "fill:function",
        "enter:function",
        "press:function",
    ] {
        assert!(js.contains(needle), "нет {needle}: {js}");
    }
    // Код получает помощников параметром: eval видит их в своей области.
    assert!(js.contains("new Function('__jarvis'"), "{js}");
    // Скрипт уезжает в AppleScript одной строкой.
    assert!(!BROWSER_HELPERS_JS.contains('\n'), "перевод строки в JS");
    assert!(!js.contains('\n'), "перевод строки в скрипте");
}

#[test]
fn browser_js_result_keeps_undefined_and_errors_visible() {
    // Клик вернул undefined — это не «нет результата», а диагностика:
    // пустой результат помечен, и сказано, что нужен return.
    let clicked = format_browser_js_result(
        r#"{"ok":true,"result":"","title":"Яндекс Музыка","url":"https://music.yandex.ru/","ready":"loading"}"#,
        "document.querySelector('button').click()",
    );
    assert!(clicked.empty, "{}", clicked.text);
    assert!(clicked.text.contains("undefined"), "{}", clicked.text);
    assert!(clicked.text.contains("return"), "{}", clicked.text);
    assert!(clicked.text.contains("music.yandex.ru"), "{}", clicked.text);
    assert!(
        clicked.text.contains("готовность: loading"),
        "{}",
        clicked.text
    );
    let error = format_browser_js_result(
        r#"{"ok":false,"error":"x is not defined","title":"Т","url":"https://e.test/"}"#,
        "x",
    );
    assert!(error.text.contains("ОШИБКА JS"), "{}", error.text);
    assert!(error.text.contains("x is not defined"), "{}", error.text);
    assert!(error.text.contains("https://e.test/"), "{}", error.text);
    let value = format_browser_js_result(
        r#"{"ok":true,"result":"Моя волна","title":"Яндекс Музыка","url":"https://music.yandex.ru/"}"#,
        "document.title",
    );
    assert!(value.text.starts_with("Моя волна"), "{}", value.text);
    assert!(!value.empty);
    // Опечатка в expect не отменяет выполненный клик: это отдельная
    // диагностика, а не «JavaScript не выполнился».
    let expect_error = format_browser_js_result(
        r#"{"ok":true,"result":"clicked","title":"Яндекс Музыка","url":"https://music.yandex.ru/","expect":null,"expectValue":null,"expectError":"Unexpected identifier 'earch'"}"#,
        "document.querySelector('button').click()",
    );
    assert!(
        !expect_error.text.starts_with("ОШИБКА JS"),
        "{}",
        expect_error.text
    );
    assert!(
        expect_error.text.contains("clicked"),
        "{}",
        expect_error.text
    );
    assert!(
        expect_error.text.contains("Проверка expect: ошибка"),
        "{}",
        expect_error.text
    );
    assert_eq!(expect_error.verified, None);
}

/// Консоль страницы — единственный канал отладки модели: он не должен
/// теряться (LG-7).
#[test]
fn browser_js_result_returns_console_logs() {
    let out = format_browser_js_result(
        r#"{"ok":true,"result":"ok","logs":["первый","второй"],"title":"Т","url":"https://e.test/"}"#,
        "console.log('первый'); console.log('второй')",
    );
    assert!(out.text.contains("первый"), "{}", out.text);
    assert!(out.text.contains("второй"), "{}", out.text);
    assert_eq!(out.logs.len(), 2);
}

/// Асинхронный код инструмент выполнить не может — об этом сказано
/// прямо, а не молчаливым «undefined» (LG-7).
#[test]
fn browser_js_result_explains_async_code() {
    let out = format_browser_js_result(
        r#"{"ok":true,"result":"","title":"Т","url":"https://e.test/"}"#,
        "setTimeout(function(){}, 100)",
    );
    assert!(out.empty);
    assert!(out.text.contains("асинхронный"), "{}", out.text);
}

/// Неподтверждённая проверка expect видна модели сразу: действие
/// состоялось или нет (LG-4).
#[test]
fn browser_js_result_reports_expect_verdict() {
    let ok = format_browser_js_result(
        r#"{"ok":true,"result":"","expect":true,"expectValue":"true","title":"Т","url":"https://e.test/"}"#,
        "document.querySelector('button').click()",
    );
    assert_eq!(ok.verified, Some(true));
    assert!(ok.text.contains("подтверждено"), "{}", ok.text);
    let bad = format_browser_js_result(
        r#"{"ok":true,"result":"","expect":false,"expectValue":"false","title":"Т","url":"https://e.test/"}"#,
        "document.querySelector('button').click()",
    );
    assert_eq!(bad.verified, Some(false));
    assert!(bad.text.contains("НЕ подтверждено"), "{}", bad.text);
}

/// Про CSP страницы говорим человеческим языком, а не сырым EvalError.
#[test]
fn browser_js_result_explains_csp() {
    let out = format_browser_js_result(
        r#"{"ok":false,"error":"Refused to evaluate a string as JavaScript because 'unsafe-eval' is not an allowed source of script","title":"Т","url":"https://e.test/"}"#,
        "1",
    );
    assert!(out.text.contains("CSP"), "{}", out.text);
    assert!(!out.text.contains("Refused to evaluate"), "{}", out.text);
}

#[test]
fn page_urls_match_on_same_host_and_path() {
    assert!(same_page(
        "https://music.yandex.ru/",
        "https://music.yandex.ru/landing/main"
    ));
    assert!(same_page(
        "https://example.com/article",
        "https://example.com/article?utm=1"
    ));
    assert!(!same_page("https://example.com/a", "https://example.com/b"));
    assert!(!same_page("https://music.yandex.ru/", "https://yandex.ru/"));
}

/// Совпадение путей учитывает границу: раздел найден, если путь равен
/// или один — начало другого (LG-8).
#[test]
fn path_matching_is_boundary_aware() {
    assert!(path_matches("/my/likes", "/my/likes"));
    assert!(path_matches("/my/likes", "/my/likes/tracks"));
    assert!(path_matches("/my/likes/tracks", "/my/likes"));
    // Ссылки страницы приходят с ведущим `/`, а `page_parts` — без него.
    assert!(path_matches("/search", "search"));
    assert!(path_matches("search", "/search"));
    // Похожий, но другой раздел — не подходит.
    assert!(!path_matches("/my/likes-archive", "/my/likes"));
    assert!(!path_matches("/news", "/my/likes"));
}

/// Safari говорит «Return statements are only valid inside functions»,
/// а не «illegal return»: распознаём любой SyntaxError первого прохода и
/// пробуем выполнить код как тело функции.
#[test]
fn browser_js_retries_top_level_return_as_function_body() {
    let js = browser_js_script("return 'ok'", None, crate::platform::PlaybackGoal::Unknown);
    assert!(js.contains("if(e instanceof SyntaxError)"));
    assert!(!js.contains("illegal return|return outside"));
}

#[test]
fn navigation_and_click_code_can_change_the_page() {
    assert!(page_may_change("location.href = '/search'"));
    assert!(page_may_change("document.querySelector('a')?.click()"));
    assert!(!page_may_change("document.title"));
}
