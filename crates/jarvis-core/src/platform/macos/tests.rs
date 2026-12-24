//! Тесты платформенных действий macOS.

use super::apps::*;
use super::browser::*;
use super::notes::*;
use super::windows::*;
use std::process::Command;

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
fn legacy_page_scripts_are_disabled() {
    assert!(
        browser_js(
            "return 1",
            None,
            None,
            crate::platform::PlaybackGoal::Unknown
        )
        .is_err()
    );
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
    if !app_running("Firefox") {
        assert!(control_browser_media(Browser::Firefox, "pause").is_none());
    }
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
