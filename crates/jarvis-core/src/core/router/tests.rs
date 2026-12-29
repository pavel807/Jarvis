//! Тесты маршрутизатора: намерения, веб-запросы, планы действий.

use super::*;

#[test]
fn research_phrases_match_and_normal_searches_do_not() {
    assert!(is_research_request("исследуй рынок электрокаров 2026"));
    assert!(is_research_request("собери информацию про FastConformer"));
    assert!(is_research_request(
        "Проведи расследование: куда пропал LLama 4"
    ));
    // Обычный поиск — одна выдача, не исследование.
    assert!(!is_research_request("найди цену на бензин"));
    assert!(!is_research_request("какая погода в Москве"));
    assert!(!is_research_request("открой ютуб"));
}

#[test]
fn message_request_carries_the_named_contact_to_the_tool() {
    // Детали запроса доходят до инструмента: имя контакта, названное в
    // фразе, не теряется по дороге — Джарвис спросит только текст.
    let call = plan_system_command_with("напиши сообщение Вове", |_| None);
    assert_eq!(
        call,
        Some(crate::tools::tool_call::ToolCall::SendMessage {
            to: "Вове".to_string(),
            text: String::new(),
            channel: None,
        })
    );
    // С каналом: «в телеграме» — канал, а не часть имени.
    let call = plan_system_command_with("отправь в телеграме Вове привет", |_| None);
    assert_eq!(
        call,
        Some(crate::tools::tool_call::ToolCall::SendMessage {
            to: "Вове".to_string(),
            text: "привет".to_string(),
            channel: Some("telegram".to_string()),
        })
    );
}

#[test]
fn browser_marker_is_stripped_from_target() {
    // «открой браузер файт фокс» = «открой Firefox»: маркер не часть имени.
    let lookup = |want: &str| {
        (matches!(want, "файт фокс" | "зум" | "хром")).then(|| format!("{want}-resolved"))
    };
    let call = plan_system_command_with("открой браузер файт фокс", lookup);
    assert_eq!(
        call,
        Some(crate::tools::tool_call::ToolCall::OpenApp {
            name: "файт фокс-resolved".to_string()
        })
    );
    // Голый «браузер» — браузер по умолчанию.
    let call = plan_system_command_with("открой браузер", |_| None);
    assert_eq!(
        call,
        Some(crate::tools::tool_call::ToolCall::OpenApp {
            name: "браузер".to_string()
        })
    );
}

#[test]
fn read_state_requests_are_not_intercepted() {
    // Диагноз задания: «прочитай непрочитанные в Telegram» превращался
    // в запуск Telegram. Теперь фраза чтения уходит агенту.
    for phrase in [
        "прочитай непрочитанные в телеграме",
        "сколько непрочитанных в почте",
        "проверь сообщения в телеграме",
        "что там в почте",
        "прочитай письма",
        "сколько уведомлений",
    ] {
        assert!(
            plan_system_command_with(phrase, |_| None).is_none(),
            "чтение состояния не должно перехватываться планом: {phrase}"
        );
    }
}

#[test]
fn plain_open_quit_still_intercepted() {
    // Регрессии прежних сценариев недопустимы: явные действия работают.
    let lookup = |want: &str| (want == "телеграм").then(|| "Telegram".to_string());
    assert!(plan_system_command_with("открой aviasales.ru", |_| None).is_some());
    assert!(plan_system_command_with("закрой телеграм", lookup).is_some());
    assert!(plan_system_command_with("открой телеграм", lookup).is_some());
}

#[test]
fn reads_state_understands_meaning_not_verb() {
    assert!(reads_state("прочитай непрочитанные в телеграме"));
    assert!(reads_state("сколько писем пришло"));
    assert!(reads_state("проверь почту"));
    // Не состояние приложений:
    assert!(!reads_state("сколько времени"));
    assert!(!reads_state("какая погода"));
    // Явное действие без чтения:
    assert!(!reads_state("открой телеграм"));
    assert!(!reads_state("закрой хром"));
}

#[test]
fn weather_question_still_plans_weather_path() {
    // «проверь погоду» — не перехватывается планом (погода в движке).
    assert!(plan_system_command_with("проверь погоду в москве", |_| None).is_none());
}

#[test]
fn action_recognized() {
    assert_eq!(classify("открой хром"), Intent::Action);
    assert_eq!(classify("запусти таймер на 5 минут"), Intent::Action);
    assert_eq!(classify("выполни команду ls"), Intent::Action);
    assert_eq!(classify("напиши файл на рабочий стол"), Intent::Action);
    assert_eq!(classify("посмотри свободное место"), Intent::Action);
}

#[test]
fn action_wins_over_fresh_info_keywords() {
    // «сейчас» и «сайт» не должны превращать команду в веб-вопрос.
    for text in [
        "открой сейчас дипсик сайт дипсика",
        "открой сайт нетология",
        "запусти сейчас таймер на 5 минут",
        "найди сейчас файл с заметками",
        "напиши сейчас файл на рабочий стол",
    ] {
        assert_eq!(classify(text), Intent::Action, "{text}");
    }
}

#[test]
fn chat_recognized() {
    assert_eq!(classify("как дела"), Intent::Chat);
    assert_eq!(classify("расскажи анекдот"), Intent::Chat);
    assert_eq!(classify("почему небо синее"), Intent::Chat);
}

#[test]
fn ambiguous_defaults_to_chat() {
    // Не явное действие — но модель сама решит через tool если нужно.
    assert_eq!(classify("погода в москве"), Intent::Chat);
}

/// Регрессия на живую боль: 13 из 29 фраз уезжали в action-ветку, где
/// принудительный prefill `<tool>{"name":"` не оставлял модели права
/// ответить текстом. Она обязана была выдумать инструмент — пользователь
/// слышал чушь и называл это «галлюцинирует».
#[test]
fn questions_about_abstract_things_are_not_actions() {
    for text in [
        "покажи мне смысл этой фразы",
        "найди смысл жизни",
        "сколько у меня будет пенсия",
        "какая у меня температура тела при простуде",
        "проверь, правильно ли я говорю по-английски",
        "посмотри, это хорошая идея или нет",
        "температура кипения воды",
        "загрузка мозга во время сна",
        "версия для печати этого документа",
        "напиши мне стихотворение",
        "переведи это на английский",
        "посчитай, сколько лет я проживу",
        "напомни мне, что такое совесть",
        "что такое квантовая запутанность",
        "сколько будет два плюс два",
        "кто написал войну и мир",
    ] {
        assert_eq!(classify(text), Intent::Chat, "{text}");
    }
}

/// Обратная сторона: настоящие действия не должны потеряться.
#[test]
fn real_actions_still_actions() {
    for text in [
        "открой хром",
        "сверни зум",
        "запиши файл на рабочий стол",
        "выключи музыку",
        "какая у меня версия макоса",
        "сколько у меня свободного места",
        "что в задачнике",
        "сделай потише",
        "прочитай буфер",
        "отправь сообщение маме",
        "поставь таймер на 10 минут",
        "заведи будильник на 7 утра",
        "почисти корзину",
        "открой папку загрузки",
        "что у меня на экране",
    ] {
        assert_eq!(classify(text), Intent::Action, "{text}");
    }
}

/// Уверенность важна не меньше интента: ниже порога prefill не форсируется.
#[test]
fn confidence_separates_sure_actions_from_guesses() {
    assert!(classify_detailed("открой хром").confidence >= 0.85);
    assert!(classify_detailed("какая у меня версия макоса").confidence >= 0.9);
    // Слабый глагол без объекта — догадка, tool форсировать нельзя.
    assert!(classify_detailed("сделай красиво").confidence < 0.7);
    assert_eq!(
        classify_detailed("покажи мне смысл этой фразы").intent,
        Intent::Chat
    );
}

/// Живой случай: «поставь на паузу» — это про музыку, а не про окна.
/// Раньше срез «окна и экран» не содержал паузы, и модель искала плеер
/// среди окон, а музыка играла дальше.
#[test]
fn pause_requests_pull_the_music_slice() {
    for text in [
        "поставь на паузу",
        "пауза",
        "останови музыку",
        "выключи музыку",
        "следующий трек",
    ] {
        let prompt = action_prompt_for(text);
        assert!(
            prompt.contains("music_control"),
            "для «{text}» в промпте нет music_control"
        );
        assert!(
            prompt.contains("stop|next"),
            "для «{text}» не описаны действия плеера"
        );
    }
}

#[test]
fn explicit_web_request_detected() {
    for text in [
        "да посмотри в интернете",
        "а что скажет интернет",
        "погугли курс доллара",
        "загугли это",
        "поищи в яндексе",
    ] {
        assert!(explicit_web_request(text), "{text}");
    }
    for text in ["какая погода", "расскажи анекдот", "открой сайт дипсик"]
    {
        assert!(!explicit_web_request(text), "{text}");
    }
}

#[test]
fn web_query_strips_command_words() {
    assert_eq!(
        web_query_from("да посмотри в интернете кто выиграл матч"),
        Some("кто выиграл матч".into())
    );
    // Предмета нет — движок возьмёт последнюю тему из памяти.
    assert_eq!(web_query_from("да посмотри в интернете"), None);
    assert_eq!(
        web_query_from("погугли лариса долина"),
        Some("лариса долина".into())
    );
    assert_eq!(
        web_query_from("давай посмотри в интернете курс доллара"),
        Some("курс доллара".into())
    );
}

#[test]
fn calendar_questions_skip_web() {
    for text in [
        "а какой сегодня день недели",
        "какой день будет послезавтра",
        "какое сегодня число",
        "какой сейчас год",
    ] {
        assert!(calendar_question(text), "{text}");
    }
    for text in ["какая сегодня погода", "кто выиграл вчера"] {
        assert!(!calendar_question(text), "{text}");
    }
}

#[test]
fn action_prompt_has_no_literal_domains() {
    // Реальная ошибка: домен-пример «deepseek.com» в промпте модель
    // копировала на любой запрос про сайт. Та же болезнь с окнами:
    // пример `"app":"зум"` — на «сверни приложение рио» модель писала
    // «зум». В промпте не должно быть конкретных адресов и имён
    // приложений — только слова из просьбы пользователя.
    // Каталоги установленных приложений и пользовательских команд —
    // динамические данные, а не примеры промпта: на машине с DeepSeek
    // или YouTube-клиентом они законно содержат эти слова. Проверяем
    // только статическую часть инструкции.
    let prompt = action_prompt();
    let static_part = prompt
        .split("\nКОМАНДЫ ПОЛЬЗОВАТЕЛЯ")
        .next()
        .unwrap_or(prompt.as_str());
    let static_part = static_part
        .split("\nУСТАНОВЛЕННЫЕ ПРИЛОЖЕНИЯ")
        .next()
        .unwrap_or(static_part)
        .to_lowercase();
    for bad in [
        "deepseek",
        "youtube.com",
        "github.com",
        "http://",
        "www.",
        "зум",
    ] {
        assert!(
            !static_part.contains(bad),
            "в action-промпте не должно быть домена/примера «{bad}»"
        );
    }
}

#[test]
fn tool_slices_appear_only_when_the_request_needs_them() {
    // Оконный инструмент существует, но модель о нём не знала —
    // «сверни программу» не выполнялся. Теперь просьба сама вытягивает
    // нужный срез в промпт.
    let window = action_prompt_for("сверни зум");
    for must in ["window", "minimize", "set_volume", "screenshot"] {
        assert!(window.contains(must), "в промпте нет «{must}»");
    }
    let desktop = action_prompt_for("введи текст и нажми Ctrl+S в редакторе");
    for must in ["desktop_input", "ui_read", "ui_click", "ui_type", "wait"] {
        assert!(
            desktop.contains(must),
            "в промпте управления ПК нет «{must}»"
        );
    }
    let timer = action_prompt_for("поставь таймер на 10 минут");
    for must in ["set_timer", "set_alarm"] {
        assert!(timer.contains(must), "в промпте нет «{must}»");
    }
    let message = action_prompt_for("отправь сообщение маме");
    for must in ["send_message", "add_note", "create_event"] {
        assert!(message.contains(must), "в промпте нет «{must}»");
    }
    // А для простого «открой хром» срезы не нужны и в промпт не попадают:
    // каждый лишний инструмент — шум для модели 0.8B.
    let simple = action_prompt_for("открой хром");
    assert!(!simple.contains("set_timer"));
    assert!(!simple.contains("music_control"));
    for must in ["open_app", "open_url", "web_search", "file_read"] {
        assert!(simple.contains(must), "в ядре промпта нет «{must}»");
    }
    for blocked in ["shell {\"cmd\"", "file_write", "type_text", "hotkey"] {
        assert!(!tool_block_for("нажми кнопку").contains(blocked));
    }
}

// ---------------------------------------------------------------------
// Детерминированный план: команды, которые не должны зависеть от LLM.
// ---------------------------------------------------------------------

fn fake_lookup(name: &str) -> Option<String> {
    [
        "Max",
        "Telegram",
        "Google Chrome",
        "Safari",
        "Zoom",
        "Music",
    ]
    .iter()
    .find(|app| crate::platform::process_matches(app, name))
    .map(|app| (*app).to_string())
}

fn plan(prompt: &str) -> Option<crate::tools::tool_call::ToolCall> {
    plan_system_command_with(prompt, fake_lookup)
}

fn open_app(prompt: &str, want: &str) {
    match plan(prompt) {
        Some(crate::tools::tool_call::ToolCall::OpenApp { name }) => {
            assert_eq!(name, want, "{prompt}")
        }
        other => panic!("для «{prompt}» ждали open_app {want}, получили {other:?}"),
    }
}

fn open_path(prompt: &str, want: &str) {
    match plan(prompt) {
        Some(crate::tools::tool_call::ToolCall::OpenPath { path }) => {
            assert_eq!(path, want, "{prompt}")
        }
        other => panic!("для «{prompt}» ждали open_path {want}, получили {other:?}"),
    }
}

fn open_url(prompt: &str, want: &str) {
    match plan(prompt) {
        Some(crate::tools::tool_call::ToolCall::OpenUrl { url, .. }) => {
            assert_eq!(url, want, "{prompt}")
        }
        other => panic!("для «{prompt}» ждали open_url {want}, получили {other:?}"),
    }
}

fn window(prompt: &str, want_action: &str, want_app: Option<&str>) {
    match plan(prompt) {
        Some(crate::tools::tool_call::ToolCall::Window { action, app, .. }) => {
            assert_eq!(action, want_action, "{prompt}");
            assert_eq!(app.as_deref(), want_app, "{prompt}");
        }
        other => {
            panic!("для «{prompt}» ждали окно {want_action}/{want_app:?}, получили {other:?}")
        }
    }
}

fn quit_app(prompt: &str, want: &str) {
    match plan(prompt) {
        Some(crate::tools::tool_call::ToolCall::QuitApp { name }) => {
            assert_eq!(name, want, "{prompt}")
        }
        other => panic!("для «{prompt}» ждали quit_app {want}, получили {other:?}"),
    }
}

#[test]
fn planner_opens_installed_apps_with_original_case() {
    open_app("Открой Max", "Max");
    open_app("открой приложение Max", "Max");
    open_app("запусти телеграм", "Telegram");
    open_app("запусти телеграма", "Telegram");
    open_app("открой сафари", "Safari");

    // Имя приложения передаётся в поиск с исходным регистром: настоящий
    // app_lookup сам приводит его к нижнему регистру, а терять «Max» до
    // поиска нельзя.
    let exact = plan_system_command_with("Открой Max", |name| {
        (name == "Max").then(|| "Max".to_string())
    });
    assert!(matches!(
        exact,
        Some(crate::tools::tool_call::ToolCall::OpenApp { name }) if name == "Max"
    ));
}

#[test]
fn planner_distinguishes_folder_file_path_and_site() {
    open_path("открой папку загрузки", "~/Downloads");
    open_path("Открой загрузки", "~/Downloads");
    open_path("открой документы", "~/Documents");
    open_path("Открой файл README.md", "README.md");
    open_path("открой /Applications", "/Applications");
    open_url("открой сайт example.com", "example.com");
    open_url(
        "Открой https://Example.COM/Path",
        "https://Example.COM/Path",
    );
}

#[test]
fn planner_passes_the_named_browser_to_open_url() {
    match plan("открой aviasales.ru в сафари") {
        Some(crate::tools::tool_call::ToolCall::OpenUrl { url, browser }) => {
            assert_eq!(url, "aviasales.ru");
            assert_eq!(browser.as_deref(), Some("Safari"));
        }
        other => panic!("unexpected: {other:?}"),
    }
    // Без адреса и с названным браузером приложение не угадывается.
    assert!(plan("открой сайт авиасейлс в сафари").is_none());
}

#[test]
fn planner_does_not_invent_app_or_site() {
    // Незнакомое приложение — не повод открывать одноимённый файл/сайт.
    assert_eq!(plan("открой неизвестноеприложение"), None);
    // «Сайт без домена» решает обучаемый кэш/LLM, а не случайный app lookup.
    assert_eq!(plan("открой сайт нетология"), None);
    // Музыка — управление плеером, не запуск Music.app.
    assert_eq!(plan("включи музыку"), None);
    assert_eq!(plan("запусти трек"), None);
    // Вопросы не исполняем как команды.
    assert_eq!(plan("как открыть телеграм"), None);
    assert_eq!(plan("что открой ютуб значит"), None);
}

#[test]
fn planner_routes_window_actions() {
    window("Сверни окно телеграма", "minimize", Some("Telegram"));
    window("сверни окно голосового помощника", "minimize", None);
    window("разверни окно сафари", "maximize", Some("Safari"));
    window("Окно телеграма сверни", "minimize", Some("Telegram"));
    window("восстанови окно джарвиса", "restore", None);
    window("сверни активное окно", "minimize", Some("активное"));
    window("переключись на телеграм", "focus", Some("Telegram"));
    window("покажи список окон", "list", None);
    window("какие окна открыты", "list", None);
    // Вопрос про окно — не команда.
    assert_eq!(plan("как свернуть окно телеграма"), None);
}

#[test]
fn planner_separates_window_close_from_app_quit() {
    window("закрой окно телеграма", "close", Some("Telegram"));
    quit_app("закрой телеграм", "Telegram");
    quit_app("Закрой Telegram", "Telegram");
    quit_app("закрой приложение телеграм", "Telegram");
    quit_app("заверши телеграм", "Telegram");
    // Чужой файл/папку/сайт не «закрываем» выходом приложения.
    assert_eq!(plan("закрой файл README.md"), None);
    assert_eq!(plan("закрой папку загрузки"), None);
    // Собственный процесс голосовой командой не убиваем.
    assert_eq!(plan("закрой джарвис"), None);
    assert_eq!(
        plan("закрой окно джарвиса"),
        Some(crate::tools::tool_call::ToolCall::Window {
            action: "close".into(),
            app: None,
            desktop: None,
        })
    );
}

#[test]
fn planner_switches_desktops_by_phrase() {
    // «Открой стол 2» — это переключение стола, а не запуск приложения.
    match plan("открой стол 2") {
        Some(crate::tools::tool_call::ToolCall::Window {
            action,
            app,
            desktop,
        }) => {
            assert_eq!(action, "desktop");
            assert!(app.is_none());
            assert_eq!(desktop.as_deref(), Some("2"));
        }
        other => panic!("ждали desktop, получили {other:?}"),
    }
    // Число словами тоже читается.
    match plan("перейди на третий стол") {
        Some(crate::tools::tool_call::ToolCall::Window {
            action, desktop, ..
        }) => {
            assert_eq!(action, "desktop");
            assert_eq!(desktop.as_deref(), Some("3"));
        }
        other => panic!("ждали desktop, получили {other:?}"),
    }
}

#[test]
fn planner_opens_new_tab_without_llm_in_any_word_order() {
    // Реальный лог: «Открой вкладку в браузере новую» уходило в LLM
    // (падавший с 401) — порядок слов не мешает: сравниваются слова,
    // а не подстрока. Названия сайтов не покрыты — они для LLM.
    for phrase in [
        "открой новую вкладку браузера",
        "открой вкладку в браузере новую",
        "открой вкладку в браузере",
        "еще одну вкладку пожалуйста",
        "новая вкладка",
    ] {
        match plan(phrase) {
            Some(crate::tools::tool_call::ToolCall::Window { action, app, .. }) => {
                assert_eq!(action, "tab_new", "{phrase}");
                assert_eq!(app.as_deref(), Some("активное"), "{phrase}");
            }
            other => panic!("{phrase}: ждали tab_new, получили {other:?}"),
        }
    }
    // С названием сайта — не быстрый путь: сайт знает LLM/память.
    assert!(
        matches!(
            plan("открой вкладку яндекс"),
            Some(crate::tools::tool_call::ToolCall::OpenUrl { .. })
        ) || plan("открой вкладку яндекс").is_none()
    );
}

#[test]
fn planner_minimizes_all_windows_not_own_window() {
    // Реальная жалоба: «сверни все окна» сворачивало окно Джарвиса,
    // потому что app=None означало «своё».
    match plan("сверни все окна") {
        Some(crate::tools::tool_call::ToolCall::Window { action, app, .. }) => {
            assert_eq!(action, "minimizeall");
            assert!(app.is_none());
        }
        other => panic!("ждали minimizeall, получили {other:?}"),
    }
    match plan("покажи рабочий стол") {
        Some(crate::tools::tool_call::ToolCall::Window { action, .. }) => {
            assert_eq!(action, "minimizeall");
        }
        other => panic!("ждали minimizeall, получили {other:?}"),
    }
    // Обычное «сверни окно» — не «свернуть всё».
    window("сверни окно телеграма", "minimize", Some("Telegram"));
}

#[test]
fn voice_question_about_channels_is_a_chat_question() {
    // «Какие последние новости из Telegram-каналов» — вопрос, а не действие:
    // иначе движок не дошёл бы до чтения постов каналов.
    let phrase = "Какие последние новости из Telegram-каналов?";
    assert_eq!(
        crate::core::router::classify(phrase),
        crate::core::router::Intent::Chat,
        "{:?}",
        crate::core::router::classify_detailed(phrase)
    );
}

#[test]
fn web_query_keeps_question_words_and_prepositions() {
    // «Какие последние новости из Telegram-каналов» — живая фраза. Слова
    // «какие» и «из» не мешают поиску, а вот вырезание предлогов ломало
    // запросы вроде «на каком этапе» → «этапе».
    assert_eq!(
        crate::core::router::web_query_from("Какие последние новости из Telegram-каналов"),
        Some("Какие последние новости из Telegram-каналов".to_string())
    );
    // Без предмета — предмета и нет.
    assert_eq!(
        crate::core::router::web_query_from("да посмотри в интернете"),
        None
    );
}

#[test]
fn web_query_keeps_a_live_question_intact() {
    // Дословный баг: «расскажи, сейчас на каком этапе находится язык раст…»
    // после чистки превращался в «сейчас этапе находится язык раст…».
    let query = crate::core::router::web_query_from(
        "Расскажи сейчас на каком этапе находится язык раст именно по посмотри \
         репозиторий Гитхаба",
    )
    .expect("запрос");
    assert!(
        query.contains("на каком этапе"),
        "вопрос должен остаться целым: {query}"
    );
    assert!(query.contains("репозиторий"), "предмет потерян: {query}");
    assert!(!query.contains("посмотри"), "обвязка не убрана: {query}");
}

#[test]
fn web_query_keeps_content_nouns() {
    // «Интернет» и «сети» — предмет, а не обвязка: обёртка «в интернете»
    // уходит только целой фразой.
    assert_eq!(
        crate::core::router::web_query_from("расскажи как работает интернет"),
        Some("как работает интернет".to_string())
    );
    assert_eq!(
        crate::core::router::web_query_from("расскажи про социальные сети"),
        Some("про социальные сети".to_string())
    );
}

#[test]
fn window_layout_phrases_classify_as_action() {
    // Раньше «перенеси окно на стол 2» уезжало в разговорную ветку,
    // где каталога инструментов нет, и модель выдумывала «finder».
    for phrase in [
        "перенеси окно терминала на стол 2",
        "расположи окна рядом",
        "во весь левый край",
        "терминал на правую половину экрана",
    ] {
        assert_eq!(
            crate::core::router::classify_detailed(phrase).intent,
            crate::core::router::Intent::Action,
            "{phrase}"
        );
    }
}

#[test]
fn spoken_compound_uses_the_system_browser_and_then_quiet() {
    let source = crate::core::text::prompt_for_llm("Джарвис, открой браузер, замолчи!");
    let parts = crate::core::phrases::clauses(&source);
    assert_eq!(parts.len(), 2);
    assert!(matches!(plan_system_command_with(&parts[0],|_|None),
        Some(crate::tools::tool_call::ToolCall::OpenApp{name}) if name=="браузер"));
    assert!(crate::core::phrases::quiet(&parts[1]));
}

#[test]
fn desktop_tools_available_without_user_catalog() {
    for s in [
        "выключи звук",
        "А почему ты не можешь?",
        "громкость 40%",
        "сделай потише",
        "нажми на Настройки",
    ] {
        let block = tool_block_for(s);
        for needed in [
            "run_command",
            "mute",
            "unmute",
            "get_volume",
            "volume_up",
            "volume_down",
            "ui_read",
            "ui_click",
            "\"submit\":false",
        ] {
            assert!(block.contains(needed), "{s} → {needed}");
        }
        assert_eq!(block.matches("set_volume ").count(), 1, "{s}");
    }
}
