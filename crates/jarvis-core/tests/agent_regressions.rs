//! Регрессионные сценарии из ТЗ: P1–P5 и блок правил P6.
//!
//! Каждый тест закрывает один пункт: пустые ответы модели, не-URL в OpenUrl,
//! словарь сайтов, интенты «прочитай», вход в аккаунт mos.ru и правила
//! агента в системном промпте.

use std::collections::BTreeMap;

/// P2: OpenUrl с не-URL не открывает браузер, а объясняет модели, что делать.
#[test]
fn open_url_rejects_non_url_with_hint() {
    let (audio_tx, _audio_rx) = std::sync::mpsc::channel();
    let (events, _event_rx) = std::sync::mpsc::channel();
    let outcome = jarvis_core::tools::execute(
        jarvis_core::tools::ToolCall::OpenUrl {
            url: "просто слово".to_string(),
            browser: None,
        },
        &audio_tx,
        &events,
    );
    assert!(!outcome.ok, "не-URL должен отклоняться");
    assert!(
        outcome
            .speech
            .contains("Это не URL. Возьми адрес из словаря сайтов или найди через WebSearch"),
        "не та подсказка модели: {}",
        outcome.speech
    );
}

/// P2: «мэш» и «меш» — это адрес из словаря, а не строка «mash».
#[test]
fn site_alias_dictionary_resolves_mash() {
    let mut map = BTreeMap::new();
    map.insert("мэш".to_string(), "https://school.mos.ru".to_string());
    map.insert("меш".to_string(), "https://school.mos.ru".to_string());
    map.insert("mesh".to_string(), "https://school.mos.ru".to_string());
    for word in ["мэш", "МЭШ", "меш", "МеШ"] {
        let url = jarvis_core::site_cache::alias_url_in(&map, word)
            .unwrap_or_else(|| panic!("алиас «{word}» не найден"));
        assert!(
            url.starts_with("https://") && url.contains('.'),
            "не адрес сайта: {url}"
        );
    }
    assert!(
        jarvis_core::site_cache::alias_url_in(&map, "МЭШ").is_some(),
        "алиас должен находиться по нормализованному ключу"
    );
}

/// P2: поставляемый словарь содержит нужные алиасы и настоящие адреса.
#[test]
fn shipped_alias_file_has_mash_aliases() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site_aliases.json");
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("не читается {}: {e}", path.display()));
    let map: BTreeMap<String, String> = serde_json::from_str(&raw).expect("словарь не разобран");
    for alias in [
        "мэш",
        "меш",
        "mesh",
        "mash",
        "электронный дневник",
        "дневник",
    ] {
        let key = jarvis_core::site_cache::normalize_alias_key(alias);
        let url = map
            .get(&key)
            .unwrap_or_else(|| panic!("в словаре нет алиаса «{alias}»"));
        assert!(
            url.starts_with("https://") && url.contains('.'),
            "адрес алиаса «{alias}» не похож на сайт: {url}"
        );
    }
}

/// P1: пустой ответ — ошибка: два повтора, потом честный финал.
#[test]
fn empty_llm_answer_retries_then_falls_back() {
    // Мок ответов модели: пусто, пусто, пусто — после двух повторов ход
    // обязан закончиться словами, а не тишиной.
    let mut guard = jarvis_core::agent_loop::EmptyGuard::new();
    assert_eq!(
        guard.on_answer(""),
        jarvis_core::agent_loop::EmptyDecision::Retry
    );
    assert_eq!(
        guard.on_answer("   "),
        jarvis_core::agent_loop::EmptyDecision::Retry
    );
    assert_eq!(
        guard.on_answer(""),
        jarvis_core::agent_loop::EmptyDecision::Stop
    );
    let speech = jarvis_core::agent_loop::empty_answer_fallback(4, "read_page");
    assert!(speech.contains("Не получилось"), "{speech}");
    assert!(speech.contains("шаге 4"), "{speech}");
    assert!(speech.contains("read_page"), "{speech}");
}

/// P1: подсказка для модели задана словами из ТЗ.
#[test]
fn empty_answer_hint_is_explicit() {
    assert_eq!(
        jarvis_core::agent_loop::EMPTY_ANSWER_HINT,
        "Ответ пуст. Вызови инструмент или коротко ответь пользователю"
    );
}

/// P3: «прочитай на странице, что такое меш» — вопрос по странице, слова не теряются.
#[test]
fn page_read_request_keeps_words_and_asks_llm() {
    let phrase = "На текущей странице прочитай, что такое меш";
    assert!(jarvis_core::web::is_page_read_request(phrase));
    let target = jarvis_core::web::read_article_target(phrase).expect("предмет");
    assert!(
        target.contains("что такое меш"),
        "фраза развалилась: {target}"
    );
    assert!(
        jarvis_core::web::read_aloud_target(phrase).is_none(),
        "озвучка фразы пользователя вместо чтения страницы"
    );
}

/// P3: «прочитай вслух <текст>» — озвучивается сам текст.
#[test]
fn read_aloud_request_returns_text() {
    assert_eq!(
        jarvis_core::web::read_aloud_target("Прочитай вслух: Привет, как дела").as_deref(),
        Some("Привет, как дела")
    );
}

/// P5: редирект на login.mos.ru и форма входа опознаются.
#[test]
fn login_page_detection_stops_automation() {
    assert!(jarvis_core::web::looks_like_login_page(
        "https://login.mos.ru/login",
        "Войдите, чтобы продолжить"
    ));
    assert!(jarvis_core::web::looks_like_login_page(
        "https://school.mos.ru/",
        "Вход в личный кабинет: логин и пароль"
    ));
    assert!(!jarvis_core::web::looks_like_login_page(
        "https://school.mos.ru/",
        "Электронный дневник: задания, оценки, расписание"
    ));
}

/// P6: блок правил агента есть в системном промпте.
#[test]
fn agent_prompt_contains_site_rules() {
    let prompt = jarvis_core::router::action_prompt_for("открой сайт меш");
    assert!(prompt.contains("Сайты и URL:"), "нет блока про сайты");
    assert!(
        prompt.contains("Никогда не вводи пароли и коды"),
        "нет запрета на пароли"
    );
    assert!(
        prompt.contains("пустой ответ недопустим"),
        "нет запрета на пустой ответ"
    );
}
