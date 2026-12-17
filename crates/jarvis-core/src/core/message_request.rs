//! Разбор просьбы «отправь сообщение»: канал, адресат, текст.
//!
//! Модуль листовой: и разбор деталей запроса, и отправка сообщений, и
//! голосовая команда работают с одним и тем же описанием слотов — и ни одна
//! из этих сторон не зависит от другой.

use crate::core::channel::Channel;
use crate::core::contact_cache::known_names_cached;
use crate::core::contacts::{clean_name, match_contacts, strip_case};
use crate::io::request_types::{Family, SlotSpec, Spec};
/// Разобранная просьба «напиши Ивану что завтра в десять».
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SendRequest {
    /// Получатель, если он назван и не общий («другу» — это не имя).
    pub contact: Option<String>,
    /// Текст сообщения, если он назван.
    pub text: Option<String>,
    /// Канал, если он назван («в телеграме»).
    pub channel: Option<Channel>,
}

/// Приветствия и общие слова: это текст сообщения, а не имя адресата.
pub fn is_greeting(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "привет",
        "приветик",
        "здравствуй",
        "здравствуйте",
        "здорово",
        "спасибо",
        "пока",
        "прощай",
        "извини",
        "поздравляю",
        "люблю",
        "доброе",
        "добрый",
        "добрые",
        "я",
        "мы",
        "ты",
        "вы",
    ];
    let lower = word.to_lowercase();
    WORDS.contains(&lower.as_str())
}

/// Слоты команды «отправь сообщение».
/// Слоты команды «сообщение»: кому писать и что написать.
///
/// Разбор общий с остальными командами (см. `crate::io::request`): глагол,
/// объект, детали по слотам. Благодаря этому «напиши сообщение Вове»
/// разбирается как получатель «Вове» — и Джарвис не спрашивает имя заново.
pub const MESSAGE_SPEC: Spec = Spec {
    verbs: SEND_VERBS,
    objects: MESSAGE_OBJECTS,
    slots: &[
        SlotSpec {
            key: "получатель",
            markers: &[],
            check: Some(is_recipient),
            split: Some(split_leading_name),
        },
        SlotSpec {
            key: "текст",
            markers: TEXT_MARKERS,
            check: None,
            split: None,
        },
    ],
};

/// Семейство команд «сообщение» для общего реестра запросов.
pub const MESSAGE_FAMILY: Family = Family {
    key: "сообщение",
    spec: MESSAGE_SPEC,
};

/// Глаголы отправки.
pub const SEND_VERBS: &[&str] = &[
    "напиши",
    "напишите",
    "напиши-ка",
    "отправь",
    "отправьте",
    "отправ",
    "сообщи",
    "сообщите",
    "перешли",
    "перешлите",
];

/// Слова-объекты: за ними идут детали («напиши сообщение Вове»).
pub const MESSAGE_OBJECTS: &[&str] = &[
    "сообщение",
    "сообщения",
    "сообщению",
    "сообщений",
    "письмо",
    "письма",
    "письму",
    "смс",
    "sms",
    "аймес",
    "imessage",
    "мессенджер",
    "мессенджера",
    "мессенджеру",
];

/// Маркеры, которые открывают текст сообщения.
pub const TEXT_MARKERS: &[&str] = &["что", "чтобы", "про", "текст", "сообщение", "сообщения"];

/// Общие слова вместо имени: «другу», «коллеге» — имя ещё не названо.
const GENERIC_RECIPIENTS: &[&str] = &[
    "друг",
    "другу",
    "друзьям",
    "коллега",
    "коллеге",
    "кому",
    "всем",
    "все",
    "ему",
    "ей",
    "им",
    "человек",
    "человеку",
];

/// Родственники в косвенных падежах: «маме» → «мама».
///
/// Общее правило урезания падежа тут не работает: «маме» → «мам», а контакт
/// в списке называется «Мама». Поэтому частые обращения известны списком.
pub const KINSHIP: &[(&str, &str)] = &[
    ("маме", "мама"),
    ("маму", "мама"),
    ("мама", "мама"),
    ("папе", "папа"),
    ("папу", "папа"),
    ("папа", "папа"),
    ("жене", "жена"),
    ("жену", "жена"),
    ("мужу", "муж"),
    ("брату", "брат"),
    ("сестре", "сестра"),
    ("сестру", "сестра"),
    ("сыну", "сын"),
    ("дочери", "дочь"),
];

/// Похоже ли значение на имя получателя.
pub fn is_recipient(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return false;
    }
    let lower = value.to_lowercase();
    // Известный контакт — точно получатель.
    if is_known_contact(value) {
        return true;
    }
    // Родственник в косвенном падеже: «маме» → «мама».
    if KINSHIP.iter().any(|(from, _)| *from == lower) {
        return true;
    }
    // Общее слово вместо имени — имя ещё не названо.
    if GENERIC_RECIPIENTS.contains(&lower.as_str()) {
        return false;
    }
    let words: Vec<&str> = value.split_whitespace().collect();
    if words.is_empty() || words.len() > 3 {
        return false;
    }
    // Приветствие — это текст сообщения, а не имя.
    if words.len() == 1 && is_greeting(words[0]) {
        return false;
    }
    // Имя: с заглавной буквы. Из нескольких слов — все с заглавной
    // («Вова Афанасьев»): иначе это имя и текст в одной куче.
    words.iter().all(|w| {
        w.chars()
            .find(|c| c.is_alphanumeric())
            .is_some_and(|c| c.is_uppercase())
    })
}

/// Отделить имя от хвоста: «Вове привет» → («Вове», «привет»).
///
/// Имя — это начало фразы из заглавных слов: «Вова Афанасьев привет» →
/// («Вова Афанасьев», «привет»). Приветствия, местоимения и короткие слова
/// именем не считаются.
pub fn split_leading_name(value: &str) -> Option<(String, String)> {
    let words: Vec<&str> = value.split_whitespace().collect();
    let mut count = 0usize;
    for word in words.iter().take(3) {
        let clean: String = word.chars().filter(|c| c.is_alphanumeric()).collect();
        // Имя — не меньше двух букв: «Я приду» — это текст, а не имя.
        if clean.chars().count() < 2 {
            break;
        }
        if !clean.chars().next().is_some_and(|c| c.is_uppercase()) {
            break;
        }
        // Приветствие именем не считается.
        if count == 0 && is_greeting(&clean) {
            break;
        }
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let name = words[..count].join(" ");
    let rest = words[count..].join(" ");
    Some((name, rest))
}

/// Имя контакта в виде, по которому его ищет система: «маме» → «мама»,
/// «Ивану» → «Иван».
pub fn resolve_contact(name: &str) -> String {
    let trimmed = clean_name(name.trim());
    let lower = trimmed.to_lowercase();
    let canonical = match KINSHIP.iter().find(|(from, _)| *from == lower) {
        Some((_, canon)) => canon.to_string(),
        None => strip_case(&trimmed),
    };
    // Контакт из списка — точнее названного: «Вове» → «Вова Афанасьев».
    // Если подходит несколько — оставляем как сказали: молча выбирать нельзя.
    if let Some(names) = known_names_cached() {
        let hits = match_contacts(&canonical, names);
        if hits.len() == 1 {
            return hits[0].clone();
        }
    }
    canonical
}

/// Известный контакт из кэша — без обращения к системе.
pub fn is_known_contact(value: &str) -> bool {
    let Some(names) = known_names_cached() else {
        return false;
    };
    !match_contacts(value, names).is_empty()
}
