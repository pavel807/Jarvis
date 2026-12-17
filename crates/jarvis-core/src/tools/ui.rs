//! Разбор просьб пользователя в действия интерфейса.
use crate::tools::tool_call::ToolCall;
use crate::tools::tool_call::ToolOutcome;

/// Канонические действия интерфейса. Модель и быстрый путь могут прислать
/// английское имя, русское слово или слитный вариант — приводим к одному.
/// Канонические действия интерфейса. Модель и быстрый путь могут прислать
/// английское имя, русское слово или слитный вариант — приводим к одному.
pub fn canonical_ui_action(raw: &str) -> Option<&'static str> {
    let t = raw
        .trim()
        .to_lowercase()
        .replace(' ', "_")
        .replace('-', "_");
    Some(match t.as_str() {
        "open_view"
        | "view"
        | "open_tab"
        | "show_view"
        | "switch_view"
        | "перейти"
        | "открыть_вкладку" => "open_view",
        "open_settings" | "settings" | "show_settings" | "настройки" => "open_settings",
        "close_settings" | "hide_settings" | "закрыть_настройки" => {
            "close_settings"
        }
        "toggle_mini" | "mini_toggle" | "мини" => "toggle_mini",
        "mini_on" | "open_mini" | "enable_mini" | "включить_мини" => "mini_on",
        "mini_off" | "close_mini" | "disable_mini" | "выключить_мини" => "mini_off",
        "pause" | "pause_assistant" | "пауза" => "pause",
        "resume" | "resume_assistant" | "продолжить" => "resume",
        "toggle_pause" => "toggle_pause",
        "tts_on" | "voice_on" | "включить_озвучку" => "tts_on",
        "tts_off" | "voice_off" | "выключить_озвучку" => "tts_off",
        "toggle_tts" | "voice_toggle" => "toggle_tts",
        "open_palette" | "palette" | "командная_строка" => "open_palette",
        "close_palette" => "close_palette",
        _ => return None,
    })
}

/// Вкладки и разделы: русские названия из голосовой фразы → канонические
/// идентификаторы интерфейса. Незнакомое значение возвращаем как есть —
/// UI сам решит, поддерживает ли его.
pub fn canonical_ui_target(raw: Option<&str>) -> Option<String> {
    let t = raw?.trim().to_lowercase();
    let mapped = match t.as_str() {
        "главная" | "главную" | "домой" | "дом" | "home" => "home",
        "активность" | "историю" | "история" | "activity" => "activity",
        "модели" | "моделей" | "models" => "models",
        "общие" | "основные" | "general" => "general",
        "голос" | "озвучка" | "речь" | "voice" => "voice",
        "мозг" | "модель" | "brain" => "brain",
        "интеграции" | "integrations" => "integrations",
        "система" | "system" => "system",
        _ => return Some(t),
    };
    Some(mapped.to_string())
}

/// Быстрый путь команд интерфейса: «открой модели», «перейди на главную»,
/// «открой настройки голоса», «включи мини-режим», «поставь на паузу».
/// Возвращает действие и цель, чтобы ядро исполнило его без модели.
pub fn ui_action_from_prompt(prompt: &str) -> Option<(&'static str, Option<&'static str>)> {
    let t = prompt.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));

    pub(super) const OPEN: &[&str] = &[
        "открой",
        "откройте",
        "открыть",
        "открывай",
        "покажи",
        "покажите",
        "показать",
        "перейди",
        "перейдите",
        "переключись",
        "переключи",
        "зайди",
        "зайдите",
        "вернись",
        "верни",
    ];
    pub(super) const CLOSE: &[&str] = &[
        "закрой",
        "закройте",
        "закрыть",
        "скрой",
        "спрячь",
        "убери",
        "close",
        "hide",
    ];

    // Настройки: отдельная ветка, потому что «настройки голоса» — это
    // раздел внутри листа, а не отдельное приложение системы.
    if t.contains("настройк") || t.contains("settings") {
        // «Системные настройки» — это macOS, а не раздел Джарвиса.
        if t.contains("системн") && !t.contains("джарвис") && !t.contains("jarvis") {
            return None;
        }
        // Настройки конкретного приложения тоже не наш лист.
        if has(&[
            "телеграм",
            "telegram",
            "сафари",
            "safari",
            "хром",
            "chrome",
            "браузер",
            "почт",
            "музык",
            "видео",
        ]) {
            return None;
        }
        if has(CLOSE) {
            return Some(("close_settings", None));
        }
        if has(OPEN) || has(&["измени", "поменяй", "отредактируй"]) {
            let target = if has(&["мозг", "модель", "облак"]) {
                Some("brain")
            } else if has(&["голос", "озвуч", "реч"]) {
                Some("voice")
            } else if has(&["интеграц", "телеграм"]) {
                Some("integrations")
            } else if t.contains("систем") {
                Some("system")
            } else {
                None
            };
            return Some(("open_settings", target));
        }
    }

    // Mini-режим. «Сверни в мини» — включить, «верни обычное окно» — выйти.
    if t.contains("мини") && has(&["режим", "окн", "вид", "сверни", "разверни"])
    {
        if has(&["выключ", "отключ", "обычн", "больш", "разверни", "выйди"])
        {
            return Some(("mini_off", None));
        }
        if has(&["включ", "открой", "переключ", "сверни", "малень"])
        {
            return Some(("mini_on", None));
        }
        return Some(("toggle_mini", None));
    }

    if has(OPEN) {
        if t.contains("командн") && t.contains("строк") {
            return Some(("open_palette", None));
        }
        if t.contains("активност") || t.contains("истори") {
            return Some(("open_view", Some("activity")));
        }
        if t.contains("модел") {
            return Some(("open_view", Some("models")));
        }
        if t.contains("главн") || t.contains("домой") || t.contains(" home") {
            return Some(("open_view", Some("home")));
        }
    }

    if has(CLOSE) && t.contains("командн") {
        return Some(("close_palette", None));
    }

    // Пауза и продолжение — только про ассистента: «поставь музыку на
    // паузу» должно уйти плееру, а не остановить Джарвиса.
    let media = has(&["музык", "трек", "плеер", "видео", "фильм", "ролик"]);
    if !media {
        if t.contains("пауз") || t.contains("приостанов") {
            return Some(("pause", None));
        }
        if has(&["продолжи", "возобнови", "сними с паузы", "сними паузу"])
        {
            return Some(("resume", None));
        }
    }

    if has(&["озвуч", "голосом", "проговарива", "говорить вслух"])
    {
        if has(&["выключ", "отключ", "не говори", "молчи"]) {
            return Some(("tts_off", None));
        }
        if has(&["включ", "вруби", "верни"]) {
            return Some(("tts_on", None));
        }
    }

    None
}

/// «Открой утилиты», «покажи утилиты», «закрой утилиты» — окно Джарвиса.
/// `Some(true)` — закрыть, `Some(false)` — открыть.
///
/// Раньше эта фраза уезжала в LLM, а в каталоге инструментов был только
/// `close_utils`: модель честно выбирала единственный доступный инструмент
/// и закрывала окно вместо открытия.
pub fn utils_window_request(prompt: &str) -> Option<bool> {
    let t = prompt.to_lowercase();
    if !t.contains("утилит") {
        return None;
    }
    pub(super) const CLOSE: &[&str] = &[
        "закрой",
        "закройте",
        "закрыть",
        "закрывай",
        "убери",
        "спрячь",
        "скрой",
        "выключи",
        "close",
        "hide",
    ];
    pub(super) const OPEN: &[&str] = &[
        "открой",
        "откройте",
        "открыть",
        "открывай",
        "покажи",
        "покажите",
        "показать",
        "запусти",
        "запустить",
        "включи",
        "open",
        "show",
    ];
    if CLOSE.iter().any(|w| t.contains(w)) {
        return Some(true);
    }
    OPEN.iter().any(|w| t.contains(w)).then_some(false)
}

/// «Проиграй анимацию реактора», «покажи заставку», «собери реактор снова» —
/// просьба к интерфейсу: движок не трогает систему, а шлёт событие в UI.
///
/// Быстрый путь нужен потому, что без него фраза уезжала в LLM, где ей не
/// было места в каталоге инструментов — и ответ оставался только словами.
pub fn reactor_intro_request(prompt: &str) -> bool {
    let t = prompt.to_lowercase();
    pub(super) const VERBS: &[&str] = &[
        "проиграй",
        "проиграть",
        "проигрывай",
        "повтори",
        "повторить",
        "покажи",
        "показать",
        "запусти",
        "запустить",
        "включи",
        "сыграй",
        "play",
        "replay",
        "show",
    ];
    pub(super) const OBJECTS: &[&str] = &["анимаци", "застав", "сборк", "интро"];
    VERBS.iter().any(|v| t.contains(v)) && OBJECTS.iter().any(|o| t.contains(o))
}

/// Быстрый путь утилит: «открой календарь», «секундомер», «поставь таймер»
/// без цифр — открываем окно утилит Джарвиса (не Calendar.app и не LLM).
/// Просьбы с цифрами («таймер на 5 минут») — None: это set_timer.
pub fn utils_tab_for_prompt(prompt: &str) -> Option<&'static str> {
    let t = prompt.to_lowercase();
    if t.contains("секундомер") {
        return Some("stopwatch");
    }
    if t.contains("календар") {
        return Some("calendar");
    }
    if t.contains("таймер") {
        // «таймер на двадцать секунд / на 5 минут / на полчаса» — это
        // set_timer, а не окно: числа-слова STT пишет словами, цифры тоже.
        let has_digit = t.chars().any(|c| c.is_ascii_digit());
        let has_unit = ["секунд", "минут", "час", "полминуты", "полчаса"]
            .iter()
            .any(|w| t.contains(w));
        let has_number_word = [
            "двадцат",
            "тридцат",
            "сорок",
            "пятнадцат",
            "десят",
            "пят",
            "шест",
            "сем",
            "восем",
            "девят",
            "двенадцат",
            "тринадцат",
            "четырнадцат",
            "сто ",
        ]
        .iter()
        .any(|w| t.contains(w));
        if has_digit || has_unit || has_number_word {
            return None;
        }
        return Some("timer");
    }
    None
}

/// Быстрый путь команд окна: «сверни окно сафари», «разверни окно зума»,
/// «закрой окно джарвиса», «сверни приложение рио» — применяем сразу, без
/// лотереи tool-вызовов модели (2B то вызывает не тот инструмент, то пишет
/// «Сafari» кириллицей, то копирует пример из промпта и подставляет чужое
/// имя). Возвращает (действие, приложение) или None — пусть решает LLM.
///
/// «Сверни все окна», «покажи рабочий стол» — свернуть ВСЁ, а не своё окно.
/// Без этого правило бы выбрано своё окно (app=None) — реальная жалоба.
pub fn minimize_all_from_prompt(prompt: &str) -> Option<String> {
    let t = prompt.to_lowercase();
    let hide_verb = [
        "сверни",
        "свернуть",
        "минимизируй",
        "убери",
        "скрой",
        "спрячь",
    ]
    .iter()
    .any(|v| t.contains(v));
    let all_windows = (t.contains("все") || t.contains("всё")) && t.contains("окн");
    let show_desktop = (t.contains("покажи") || t.contains("очисти"))
        && (t.contains("рабочий стол") || t.contains("пустой стол"));
    if (hide_verb && all_windows) || show_desktop {
        return Some("minimizeall".to_string());
    }
    None
}

/// «Открой стол 3», «перейди на второй стол» — номер стола для desktop.
/// Только явные глаголы переключения: «перенеси окно на стол 2» — это
/// movetodesktop, его ведёт модель.
pub fn desktop_number_from_prompt(prompt: &str) -> Option<String> {
    let t = prompt.to_lowercase();
    let switch_verb = [
        "открой",
        "открыть",
        "перейди",
        "перейти",
        "переключись",
        "включи",
    ]
    .iter()
    .any(|v| t.contains(v));
    if !switch_verb || !(t.contains("стол") || t.contains("воркспейс") || t.contains("десктоп"))
    {
        return None;
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    // Цифра рядом со «стол».
    for (i, w) in words.iter().enumerate() {
        let digits = w.trim_matches(|c: char| !c.is_ascii_digit());
        if !digits.is_empty()
            && (i > 0 && words[i - 1].starts_with("стол")
                || i + 1 < words.len() && words[i + 1].starts_with("стол"))
        {
            return Some(
                digits
                    .trim_end_matches(|c: char| !c.is_ascii_digit())
                    .to_string(),
            );
        }
    }
    // Число словами: «второй стол», «стол три». Ординалы проверяем раньше
    // кардиналов: «третий» начинается не с «три», и наивный префиксный
    // поиск даёт «13».
    for bases in [
        &[
            "перв",
            "втор",
            "трет",
            "четверт",
            "пят",
            "шест",
            "седьм",
            "восьм",
            "девят",
            "десят",
        ][..],
        &[
            "один",
            "два",
            "три",
            "четыре",
            "пять",
            "шесть",
            "семь",
            "восемь",
            "девять",
            "десять",
        ][..],
    ] {
        for (i, w) in words.iter().enumerate() {
            if let Some(n) = bases.iter().position(|base| w.starts_with(base))
                && (words
                    .get(i.wrapping_sub(1))
                    .is_some_and(|p| p.starts_with("стол"))
                    || words.get(i + 1).is_some_and(|p| p.starts_with("стол")))
            {
                return Some((n + 1).to_string());
            }
        }
    }
    None
}

/// «Закрой вкладку», «верни закрытую вкладку в хроме» — детерминированный
/// план вкладок: это стандартные хоткеи браузера, любые названия работают.
/// Без названного приложения цель — активное окно.
pub fn tab_request_from_prompt(
    prompt: &str,
    lookup: impl Fn(&str) -> Option<String>,
) -> Option<ToolCall> {
    let t = prompt.to_lowercase();
    if !t.contains("вкладк") && !t.contains(" таб") {
        return None;
    }
    // «Открой новую вкладку», «новая вкладка браузера» — Ctrl+T. Отличаем
    // от «открой вкладку кинопоиск» (открыть сайт): в фразе только
    // слова-заглушки, без названия сайта. Живой случай без этого: модель
    // планировала OpenApp{Foot} — открывался терминал.
    // Порядок слов живой («вкладку в браузере новую») — сравниваем
    // множество слов, поэтому предлоги и счёт тоже заполняющие.
    pub(super) const NEW_TAB_FILLER: &[&str] = &[
        "открой",
        "открыть",
        "открывай",
        "создай",
        "сделай",
        "давай",
        "новую",
        "новая",
        "новый",
        "новое",
        "вкладку",
        "вкладка",
        "вкладке",
        "вкладки",
        "вкладок",
        "вкладк",
        "таб",
        "браузер",
        "браузера",
        "браузере",
        "пожалуйста",
        "мне",
        "еще",
        "ещё",
        "быстро",
        "в",
        "во",
        "на",
        "одну",
        "другую",
        "давайте",
    ];
    let words: Vec<&str> = t
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    if !words.is_empty() && words.iter().all(|w| NEW_TAB_FILLER.contains(w)) {
        return Some(ToolCall::Window {
            action: "tab_new".to_string(),
            app: Some("активное".to_string()),
            desktop: None,
        });
    }
    let close_all = (t.contains("все") || t.contains("всё")) && !t.contains("верни");
    let action = if t.contains("верни") || t.contains("восстанови") || t.contains("открой обратно")
    {
        "tab_restore"
    } else if t.contains("закрой") || t.contains("закрыть") || t.contains("сверни")
    {
        if close_all {
            "tab_close_all"
        } else {
            "tab_close"
        }
    } else if t.contains("предыдущ") && t.contains("вкладк") {
        "tab_prev"
    } else if t.contains("переключи") || t.contains("следующ") {
        "tab_next"
    } else if t.contains("друг") && t.contains("вкладк") {
        // «Перейди на другую вкладку» — живой случай: раньше уезжало в
        // window focus несуществующего приложения.
        "tab_next"
    } else {
        return None;
    };
    pub(super) const STOP: &[&str] = &[
        "закрой",
        "закрыть",
        "сверни",
        "верни",
        "восстанови",
        "переключи",
        "все",
        "всё",
        "вкладку",
        "вкладки",
        "вкладок",
        "вкладке",
        "пожалуйста",
        "джарвис",
        "открытую",
        "закрытую",
        "закрытую",
        "на",
        "в",
        "с",
        "и",
        "мне",
        "пожалуйста",
    ];
    let app = t
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty() && !STOP.contains(w))
        .find_map(lookup);
    Some(ToolCall::Window {
        action: action.to_string(),
        app: Some(app.unwrap_or_else(|| "активное".to_string())),
        desktop: None,
    })
}

/// «Во весь левый край», «терминал на правую половину» — детерминированный
/// план геометрии. Модель в этой ветке стабильно тянет desktop_input.move
/// (курсор), а не window: фраза простая, разбираем сами. Без названного
/// приложения цель — активное окно.
pub fn window_half_from_prompt(
    prompt: &str,
    lookup: impl Fn(&str) -> Option<String>,
) -> Option<ToolCall> {
    let t = prompt.to_lowercase();
    let side_marker =
        |stem: &str| t.contains(stem) && (t.contains("край") || t.contains("половин"));
    let left = side_marker("лев");
    let right = side_marker("прав");
    // Обе стороны сразу («между левым и правым краем») — не угадываем.
    if left == right {
        return None;
    }
    pub(super) const STOP: &[&str] = &[
        "во",
        "весь",
        "всю",
        "на",
        "окно",
        "окна",
        "экран",
        "экрана",
        "экране",
        "половину",
        "половине",
        "край",
        "джарвис",
        "пожалуйста",
        "сделай",
        "помести",
        "размести",
        "поставь",
        "открой",
        "окошко",
        "приложение",
        "программу",
    ];
    let app = t
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty() && !STOP.contains(w))
        .find_map(|w| lookup(w));
    Some(ToolCall::Window {
        action: if left { "half_left" } else { "half_right" }.to_string(),
        app: Some(app.unwrap_or_else(|| "активное".to_string())),
        desktop: None,
    })
}

/// Закрытие окна и выход приложения здесь строго различаются: «закрой окно
/// сафари» — window close, «закрой приложение сафари» — не окно, а quit_app.
pub fn window_request_from_prompt(prompt: &str) -> Option<(String, Option<String>)> {
    let t = prompt.to_lowercase();
    if t.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let words: Vec<String> = t
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return None;
    }

    let window_marker = words
        .iter()
        .position(|w| w.starts_with("окн") || w == "окон" || w.starts_with("окошк"));
    let app_marker = words
        .iter()
        .position(|w| w.starts_with("приложен") || w.starts_with("программ"));

    pub(super) const STOP: &[&str] = &[
        "пожалуйста",
        "пожалуйста,",
        "сейчас",
        "быстро",
        "джарвис",
        "сэр",
        "плиз",
        "мне",
        "на",
        "в",
        "во",
        "передний",
        "переднем",
        "план",
        "вперед",
        "вперёд",
        "наверх",
        "фокус",
        "открыты",
        "открыто",
        "открытых",
        "открыт",
        "весь",
        "все",
        "полный",
        "полном",
        "экран",
        "режим",
        "окно",
        "окошко",
        "окна",
        "окон",
        "окнами",
        "окнах",
        "окошек",
        "приложение",
        "приложения",
        "приложению",
        "приложением",
        "программа",
        "программу",
        "программы",
        "программой",
    ];
    pub(super) const VERBS: &[&str] = &[
        "сверни",
        "сверните",
        "свернуть",
        "минимизируй",
        "минимизировать",
        "разверни",
        "разверните",
        "развернуть",
        "максимизируй",
        "максимизировать",
        "восстанови",
        "восстановить",
        "верни",
        "верните",
        "вернуть",
        "закрой",
        "закройте",
        "закрыть",
        "закрывай",
        "переключись",
        "переключи",
        "переключите",
        "перейди",
        "перейти",
        "активируй",
        "активировать",
        "выведи",
        "вывести",
        "покажи",
        "показать",
        "спрячь",
        "скрой",
        "убери",
        "растяни",
    ];
    let target_words = |slice: &[String]| -> Vec<String> {
        slice
            .iter()
            .filter(|w| !STOP.contains(&w.as_str()) && !VERBS.contains(&w.as_str()))
            .cloned()
            .collect()
    };

    let has = |set: &[&str]| words.iter().any(|w| set.contains(&w.as_str()));
    let joined = words.join(" ");
    let focus_verb = has(&[
        "переключись",
        "переключи",
        "переключите",
        "перейди",
        "перейти",
        "активируй",
        "активировать",
        "выведи",
        "вывести",
    ]);

    // «Переключись на телеграм» — фокус на приложении, хотя слова «окно» нет.
    if window_marker.is_none() && app_marker.is_none() {
        if !focus_verb {
            return None;
        }
        let focus_target = target_words(&words);
        if focus_target.is_empty() {
            return None;
        }
        return Some(("focus".to_string(), Some(focus_target.join(" "))));
    }

    // Маркер, после которого обычно идёт имя. При «активное окно» имя стоит
    // перед маркером, поэтому ниже смотрим и назад.
    let marker = window_marker.or(app_marker)?;
    let mut target = target_words(&words[marker..]);
    if target.is_empty() {
        // «сверни активное окно», «сверни телеграма окно» — имя перед маркером.
        target = target_words(&words[..marker]);
    }

    let active = words.iter().any(|w| {
        matches!(
            w.as_str(),
            "активное" | "активную" | "активный" | "текущее" | "текущий" | "это"
        )
    });
    let target = if active {
        Some("активное".to_string())
    } else if target.is_empty() {
        None
    } else {
        Some(target.join(" "))
    };

    let list_hint = has(&["список", "перечисли", "какие", "каких"])
        || (has(&["покажи", "показать"]) && target.is_none());
    let close_verb = has(&[
        "закрой",
        "закройте",
        "закрыть",
        "закрывай",
        "спрячь",
        "скрой",
        "убери",
    ]);
    // «Закрой приложение X» — это выход приложения, не закрытие окна.
    if close_verb && window_marker.is_none() {
        return None;
    }

    let action = if list_hint {
        "list"
    } else if close_verb {
        "close"
    } else if joined.contains("полный экран")
        || joined.contains("полном экране")
        || joined.contains("фулскрин")
        || joined.contains("на весь экран")
        || joined.contains("во весь экран")
    {
        "fullscreen"
    } else if has(&[
        "сверни",
        "сверните",
        "свернуть",
        "минимизируй",
        "минимизировать",
    ]) {
        "minimize"
    } else if has(&[
        "разверни",
        "разверните",
        "развернуть",
        "максимизируй",
        "максимизировать",
        "растяни",
    ]) {
        "maximize"
    } else if has(&["восстанови", "восстановить", "верни", "верните", "вернуть"])
    {
        "restore"
    } else if focus_verb {
        "focus"
    } else if has(&["покажи", "показать"]) && target.is_some() {
        "focus"
    } else {
        return None;
    };

    // «Приложение» без имени — не гадаем (решает planner/LLM). Для «окна»
    // без имени сохраняется прежний смысл: окно самого Джарвиса.
    if app_marker.is_some() && window_marker.is_none() && target.is_none() && action != "list" {
        return None;
    }

    let app = if action == "list" {
        None
    } else {
        match target {
            Some(name) if crate::platform::is_self_window_target(&name) => None,
            other => other,
        }
    };
    Some((action.to_string(), app))
}

/// Публичная обёртка управления окном для быстрого пути (llm::ask).
pub fn window_control(action: &str, app: Option<&str>) -> String {
    crate::platform::window_control(action, app)
}

/// Публичная обёртка для быстрого пути запуска (llm::ask).
pub fn open_app_by_name(name: &str) -> ToolOutcome {
    crate::store::open_actions::open_app(name, None)
}

/// Быстрый путь «открой X»: после триггера остаётся имя, которое разрешается
/// в установленное приложение? Тогда открываем сразу, без лотереи tool-вызовов
/// модели (2B умудрялся открыть App Store вместо слайсера).
/// None — пусть решает LLM.
pub fn try_open_app_from_prompt(prompt: &str) -> Option<String> {
    let words: Vec<&str> = prompt.split_whitespace().collect();
    let triggers = [
        "открой",
        "открыть",
        "запусти",
        "запустить",
        "включи",
        "включить",
        "open",
        "launch",
    ];
    let first = words.first()?.to_lowercase();
    if !triggers.contains(&first.as_str()) {
        return None;
    }
    let fillers = ["приложение", "программу", "app"];
    let mut rest: Vec<&str> = words[1..].to_vec();
    if rest.is_empty() {
        return None;
    }
    if fillers.contains(&rest[0].to_lowercase().as_str()) {
        rest.remove(0);
    }
    // Таймеры/будильники — это инструменты, а не приложения; цифры выдают
    // «запусти таймер на 5 минут». Такие просьбы идут мимо быстрого пути.
    if rest.is_empty()
        || rest.iter().any(|w| {
            w.chars().any(|c| c.is_ascii_digit()) || w.contains("таймер") || w.contains("будильник")
        })
    {
        return None;
    }
    let rest = rest.join(" ");
    let resolved = crate::platform::app_resolve(&rest);
    // app_resolve возвращает вход без изменений, если ничего не нашёл.
    if resolved.eq_ignore_ascii_case(&rest) {
        return None;
    }
    Some(resolved)
}

// =========================================================================
// Утилиты
// =========================================================================
