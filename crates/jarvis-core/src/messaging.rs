//! Отправка сообщений: Telegram и «Сообщения» (macOS), плюс детерминированный
//! диалог с уточнениями.
//!
//! «Отправь другу» — это три шага: кому, что, отправлено. Маленькая модель
//! часто теряет шаг или выдумывает имя, поэтому шаги отданы не модели:
//! недостающие данные спрашиваются голосом, а отправка выполняется только
//! тогда, когда известно и то, и другое.

use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Сколько ждём ответа на уточняющий вопрос.
pub const TTL: Duration = Duration::from_secs(90);

/// Канал сообщений.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// Telegram: бот пишет в чат, откуда уже писали боту.
    Telegram,
    /// «Сообщения» на macOS: iMessage или SMS по контакту.
    Messages,
}

impl Channel {
    /// Подпись канала для речи.
    pub fn label(self) -> &'static str {
        match self {
            Channel::Telegram => "Telegram",
            Channel::Messages => "Сообщения",
        }
    }

    /// Канал по словам речи: «в телеграме», «в мессенджер».
    pub fn from_words(text: &str) -> Option<Channel> {
        let lower = text.to_lowercase();
        if lower.contains("телеграм") || lower.contains("telegram") || lower.contains("тг ") {
            Some(Channel::Telegram)
        } else if lower.contains("мессендж")
            || lower.contains("сообщени")
            || lower.contains("imessage")
            || lower.contains("аймес")
            || lower.contains("sms")
            || lower.contains("смс")
        {
            Some(Channel::Messages)
        } else {
            None
        }
    }

    /// Канал по имени из аргументов инструмента.
    pub fn parse(name: &str) -> Option<Channel> {
        let lower = name.trim().to_lowercase();
        if lower.is_empty() {
            return None;
        }
        if lower.contains("телеграм") || lower.contains("telegram") || lower == "tg" {
            Some(Channel::Telegram)
        } else if lower.contains("мессендж")
            || lower.contains("сообщени")
            || lower.contains("imessage")
            || lower.contains("sms")
            || lower.contains("apple")
        {
            Some(Channel::Messages)
        } else {
            None
        }
    }
}

/// Чего не хватает для отправки.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    Contact,
    Text,
}

impl Missing {
    /// Вопрос, который задаём голосом.
    pub fn question(self) -> &'static str {
        match self {
            Missing::Contact => "Кому писать? Назовите контакт.",
            Missing::Text => "Что написать? Прозвучите текст сообщения.",
        }
    }
}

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

/// Глаголы отправки.
const SEND_VERBS: &[&str] = &[
    "напиши", "напишите", "напиши", "отправь", "отправьте", "отправ", "сообщи", "сообщите",
    "напиши-ка", "перешли", "перешлите",
];

/// Слова, после которых идёт текст сообщения.
const TEXT_MARKERS: &[&str] = &["что", "чтобы", "про", "текст", "сообщение", "сообщения"];

/// Общие слова вместо имени: «другу», «коллеге» — имя ещё не названо.
const GENERIC_RECIPIENTS: &[&str] = &[
    "друг", "другу", "друзьям", "коллега", "коллеге", "кому", "всем", "все", "ему", "ей", "им",
    "человек", "человеку",
];

/// Разобрать просьбу на отправку сообщения.
///
/// «напиши Ивану что завтра в десять» → получатель «Иван», текст «завтра в
/// десять». Падежи урезаются: «Ивану» → «Иван» (дальше контакт ищется по
/// началу имени).
pub fn parse_send_request(prompt: &str) -> Option<SendRequest> {
    let lower = prompt.to_lowercase();
    let mut verb_at = None;
    for verb in SEND_VERBS {
        if let Some(pos) = lower.find(verb) {
            verb_at = Some((pos, verb.len()));
            break;
        }
    }
    let Some((pos, len)) = verb_at else {
        return None;
    };
    let tail = &prompt[pos + len..];
    let tail_lower = tail.to_lowercase();

    // Текст сообщения: после «что» / «про» / «сообщение».
    let mut text = None;
    let mut strong_marker = false;
    for marker in TEXT_MARKERS {
        if let Some(mpos) = find_word(&tail_lower, marker) {
            let rest = tail[mpos + marker.len()..].trim();
            if !rest.is_empty() {
                text = Some(rest.trim_end_matches('.').trim().to_string());
            }
            strong_marker = matches!(*marker, "что" | "чтобы" | "про");
            break;
        }
    }

    // Получатель: первое слово после глагола, если это не маркер текста.
    let mut contact = None;
    if let Some(first) = tail.split_whitespace().next() {
        let word = first.trim_matches(|c: char| !c.is_alphanumeric() && c != '-');
        let low = word.to_lowercase();
        let is_marker = TEXT_MARKERS.iter().any(|m| *m == low);
        if !word.is_empty() && !is_marker && !GENERIC_RECIPIENTS.contains(&low.as_str()) {
            contact = Some(clean_name(&strip_case(word)));
        }
    }

    let channel = Channel::from_words(prompt);
    // Без признака сообщения это не отправка: «напиши код на питоне» — это
    // не сообщение, а просьба написать код.
    let is_message = channel.is_some()
        || lower.contains("сообщени")
        || lower.contains("письмо")
        || lower.contains("поздрав")
        || strong_marker;
    if !is_message {
        return None;
    }

    Some(SendRequest {
        contact,
        text,
        channel,
    })
}

/// Найти слово в строке по границам слов.
fn find_word(haystack: &str, word: &str) -> Option<usize> {
    let mut from = 0usize;
    while let Some(pos) = haystack[from..].find(word) {
        let at = from + pos;
        let before_ok = at == 0
            || !haystack[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric());
        let after = at + word.len();
        let after_ok = after >= haystack.len()
            || !haystack[after..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric());
        if before_ok && after_ok {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

/// Убрать падежное окончание: «Ивану» → «Иван», «маме» → «мам».
pub fn strip_case(word: &str) -> String {
    // Только падежные окончания: именительный не трогаем («Маша» → «Маша»).
    const ENDINGS: &[&str] = &[
        "ому", "ему", "ами", "ями", "ов", "ев", "ой", "ей", "ий", "ый", "ом", "ем", "ах", "ях", "у",
        "ю", "е",
    ];
    for ending in ENDINGS {
        if word.len() > ending.len() + 2 && word.ends_with(ending) {
            return word[..word.len() - ending.len()].to_string();
        }
    }
    word.to_string()
}

/// Найти контакт по имени среди известных.
///
/// Строго: точное совпадение, «имя + фамилия» и «фамилия». Нечёткое
/// совпадение по началу слова НЕ подходит — «Иван» не должен попасть в
/// «Иванова», а сообщение уйдёт не тому.
pub fn match_contact<'a>(query: &str, names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let want = clean_name(query).to_lowercase();
    if want.is_empty() {
        return None;
    }
    let names: Vec<&str> = names.into_iter().collect();
    // 1. Точное совпадение.
    if let Some(hit) = names.iter().find(|n| n.to_lowercase() == want) {
        return Some(hit);
    }
    // 2. «Иван» → «Иван Петров».
    let prefix = format!("{want} ");
    if let Some(hit) = names.iter().find(|n| n.to_lowercase().starts_with(&prefix)) {
        return Some(hit);
    }
    // 3. Пользователь назвал полнее, чем в списке: «Иван Петров» → «Иван».
    if let Some(hit) = names.iter().find(|n| {
        let low = n.to_lowercase();
        want.starts_with(&format!("{low} "))
    }) {
        return Some(hit);
    }
    // 4. То же, но с убранным падежом: «Ивану» → «Иван».
    let base = strip_case(&want).to_lowercase();
    if base != want && !base.is_empty() {
        let prefix = format!("{base} ");
        if let Some(hit) = names.iter().find(|n| n.to_lowercase().starts_with(&prefix)) {
            return Some(hit);
        }
    }
    None
}

/// Имя контакта без хвостовой пунктуации: распознавание речи ставит точку
/// в конце фразы ("Вова Афанасьев."), и с точкой контакт не находится.
pub fn clean_name(raw: &str) -> String {
    raw.trim()
        .trim_end_matches(['.', ',', '!', '?', ':', ';', '"', '\''])
        .trim()
        .to_string()
}

/// Все контакты, подходящие под запрос: точное совпадение, "имя + фамилия"
/// и совпадение с убранным падежом. Нечёткое совпадение по началу слова не
/// подходит: "Иван" не должен попасть в "Иванова".
pub fn match_contacts(query: &str, names: impl IntoIterator<Item = String>) -> Vec<String> {
    let want = clean_name(query).to_lowercase();
    if want.is_empty() {
        return Vec::new();
    }
    let names: Vec<String> = names.into_iter().map(|n| clean_name(&n)).collect();
    let mut out: Vec<String> = Vec::new();
    // 1. Точное совпадение.
    for n in &names {
        if n.to_lowercase() == want {
            push_unique(&mut out, n.clone());
        }
    }
    if !out.is_empty() {
        return out;
    }
    // 2. "Иван" -> "Иван Петров".
    let prefix = format!("{want} ");
    for n in &names {
        if n.to_lowercase().starts_with(&prefix) {
            push_unique(&mut out, n.clone());
        }
    }
    if !out.is_empty() {
        return out;
    }
    // 3. Пользователь назвал полнее, чем в списке: "Иван Петров" -> "Иван".
    for n in &names {
        if want.starts_with(&format!("{} ", n.to_lowercase())) {
            push_unique(&mut out, n.clone());
        }
    }
    if !out.is_empty() {
        return out;
    }
    // 4. То же, но с убранным падежом: "Ивану" -> "Иван".
    let base = strip_case(&want).to_lowercase();
    if base != want {
        let prefix = format!("{base} ");
        for n in &names {
            if n.to_lowercase().starts_with(&prefix) {
                push_unique(&mut out, n.clone());
            }
        }
    }
    out
}

fn push_unique(out: &mut Vec<String>, hit: String) {
    if !out.iter().any(|x| x.eq_ignore_ascii_case(&hit)) {
        out.push(hit);
    }
}

/// Сколько живёт кэш списка контактов: «Сообщения» и «Контакты»
/// достаются AppleScript-ом и занимают время, а список меняется редко.
const CONTACTS_TTL: Duration = Duration::from_secs(300);

/// Кэш известных контактов: [Telegram, «Сообщения», оба сразу].
static NAMES_CACHE: OnceLock<Mutex<Option<(Instant, [Vec<String>; 3])>>> = OnceLock::new();

/// Подмена списка известных контактов — только для тестов.
#[cfg(test)]
static TEST_NAMES: OnceLock<Mutex<Option<Vec<String>>>> = OnceLock::new();

/// Задать список известных контактов для тестов.
#[cfg(test)]
pub fn set_test_names(names: Vec<String>) {
    let mut guard = TEST_NAMES
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *guard = Some(names);
}

/// Известные контакты канала: Telegram — те, кто писал боту; «Сообщения» —
/// переписки и контакты macOS.
fn known_names(channel: Option<Channel>) -> Vec<String> {
    // Тесты подставляют свой список контактов.
    #[cfg(test)]
    {
        let guard = TEST_NAMES
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(names) = guard.as_ref() {
            return names.clone();
        }
    }
    let slot = match channel {
        Some(Channel::Telegram) => 0,
        Some(Channel::Messages) => 1,
        None => 2,
    };
    let mut guard = NAMES_CACHE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let fresh = guard
        .as_ref()
        .is_some_and(|(at, _)| at.elapsed() < CONTACTS_TTL);
    if !fresh {
        let telegram: Vec<String> = crate::telegram::contacts().into_iter().map(|(n, _)| n).collect();
        let messages = crate::platform::known_contacts();
        let mut lists: [Vec<String>; 3] = std::array::from_fn(|_| Vec::new());
        lists[0] = telegram.clone();
        lists[1] = messages.clone();
        lists[2] = telegram.into_iter().chain(messages).collect();
        *guard = Some((Instant::now(), lists));
    }
    let Some((_, lists)) = guard.as_ref() else {
        return Vec::new();
    };
    lists[slot].clone()
}

/// Контакты, подходящие под названное имя. Ноль — это не имя из списка
/// (телефон или почта), один — подходит единственный, несколько — нужно
/// выбрать номер.
fn candidate_contacts(name: &str, channel: Option<Channel>) -> Vec<String> {
    if looks_like_address(name) {
        return Vec::new();
    }
    match_contacts(name, known_names(channel))
}

/// Телефон или почта вместо имени.
fn looks_like_address(name: &str) -> bool {
    name.contains('@')
        || name
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | ' ' | '(' | ')' | '.'))
}

/// Похоже на вопрос Джарвису, а не на текст сообщения: начинается со
/// вопросительного слова ("а что нового?"), а не с имени или приветствия.
fn looks_like_question(text: &str) -> bool {
    const FILLERS: &[&str] = &["а", "ну", "и", "так", "то", "вот"];
    const QUESTION_WORDS: &[&str] = &[
        "что", "как", "почему", "зачем", "где", "кто", "когда", "сколько", "какой",
        "какая", "какие", "какое", "чей", "чья", "чьё", "выключи", "включи",
    ];
    let lower = text.trim().to_lowercase();
    let mut words = lower.split_whitespace();
    let mut first = words.next().unwrap_or("");
    while FILLERS.contains(&first) {
        first = words.next().unwrap_or("");
    }
    let first = first.trim_matches(|c: char| !c.is_alphanumeric());
    QUESTION_WORDS.iter().any(|w| first.starts_with(w))
}

/// Что ждём от пользователя прямо сейчас.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// Отправки не ждали — обычный путь.
    NotPending,
    /// Данных не хватает — спрашиваем.
    Need(Missing),
    /// Всё есть: отправляем.
    Ready {
        channel: Option<Channel>,
        contact: String,
        text: String,
    },
    /// Пользователь отменил отправку.
    Cancelled,
    /// На имя откликнулось несколько контактов — нужен номер.
    Choose { candidates: Vec<String> },
}

struct Pending {
    created: Instant,
    channel: Option<Channel>,
    contact: Option<String>,
    text: Option<String>,
    /// Названное имя откликнулось несколькими контактами: ждём номера.
    candidates: Option<Vec<String>>,
}

static SLOT: OnceLock<Mutex<Option<Pending>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Pending>> {
    SLOT.get_or_init(|| Mutex::new(None))
}

fn lock_slot() -> MutexGuard<'static, Option<Pending>> {
    slot().lock().unwrap_or_else(|e| e.into_inner())
}

/// Начать отправку: что уже известно. Возвращает, чего не хватает.
pub fn begin(
    channel: Option<Channel>,
    contact: Option<String>,
    text: Option<String>,
) -> Option<Missing> {
    let missing = match (&contact, &text) {
        (None, _) => Some(Missing::Contact),
        (Some(_), None) => Some(Missing::Text),
        (Some(_), Some(_)) => None,
    };
    let contact = contact.map(|name| clean_name(&name));
    let mut guard = lock_slot();
    // Всё известно — ждать нечего, отправляем сразу.
    *guard = missing.map(|_| Pending {
        created: Instant::now(),
        channel,
        contact,
        text,
        candidates: None,
    });
    missing
}

/// Есть ли незавершённая отправка.
pub fn is_pending() -> bool {
    let mut guard = lock_slot();
    match guard.as_ref() {
        Some(p) if p.created.elapsed() < TTL => true,
        Some(_) => {
            guard.take();
            false
        }
        None => false,
    }
}

/// Снять ожидание (пользователь передумал или окно слушания закрылось).
pub fn clear() {
    lock_slot().take();
}

/// Отмена отправки по словам.
fn is_cancel(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    ["отмена", "отмени", "отменяй", "не надо", "не отправляй", "не отправь", "забудь", "забей", "стоп"]
        .iter()
        .any(|w| lower.contains(w))
}

/// Принять реплику пользователя в ответ на уточнение.
pub fn accept(text: &str) -> Reply {
    let raw = text.trim();
    if raw.is_empty() {
        return Reply::NotPending;
    }
    let mut guard = lock_slot();
    let expired = guard
        .as_ref()
        .is_some_and(|p| p.created.elapsed() >= TTL);
    if expired {
        guard.take();
        return Reply::NotPending;
    }
    let Some(pending) = guard.as_ref() else {
        return Reply::NotPending;
    };
    if is_cancel(raw) {
        guard.take();
        return Reply::Cancelled;
    }
    let channel = pending.channel;
    let has_contact = pending.contact.is_some();
    if has_contact {
        // Ждём текст сообщения. Вопрос к Джарвису — это новая команда, а не
        // сообщение: фраза уходит обычным путём, а отправка НЕ отменяется —
        // следующая реплика станет текстом сообщения. Знак «?» в конце
        // ничего не решает: «Вова, привет! Как дела?» — это сообщение.
        if looks_like_question(raw) {
            return Reply::NotPending;
        }
        let Some(pending) = guard.as_mut() else {
            return Reply::NotPending;
        };
        pending.text = Some(raw.to_string());
        let pending = guard.take();
        let Some(pending) = pending else {
            return Reply::NotPending;
        };
        return Reply::Ready {
            channel: pending.channel,
            contact: pending.contact.unwrap_or_default(),
            text: pending.text.unwrap_or_default(),
        };
    }
    // Ждём контакт. Вопрос — это не имя: фраза уходит в обычный путь,
    // отправка ждёт дальше.
    if looks_like_question(raw) {
        return Reply::NotPending;
    }
    let name = clean_name(raw);
    // На одно имя могут откликнуться несколько контактов: молча выбирать
    // нельзя, поэтому предлагаем варианты с номерами.
    let candidates = candidate_contacts(&name, channel);
    let Some(pending) = guard.as_mut() else {
        return Reply::NotPending;
    };
    if candidates.len() > 1 {
        pending.candidates = Some(candidates.clone());
        return Reply::Choose { candidates };
    }
    pending.contact = Some(candidates.into_iter().next().unwrap_or(name));
    Reply::Need(Missing::Text)
}

/// Поставить контакта в ожидание отправки — после выбора из списка
/// вариантов. Возвращает false, если отправка уже не ждёт (окно истекло).
pub fn set_contact(name: &str) -> bool {
    let mut guard = lock_slot();
    let expired = guard
        .as_ref()
        .is_some_and(|p| p.created.elapsed() >= TTL);
    if expired {
        guard.take();
        return false;
    }
    let Some(pending) = guard.as_mut() else {
        return false;
    };
    pending.contact = Some(clean_name(name));
    pending.candidates = None;
    true
}

/// Отправить сообщение: Telegram или «Сообщения».
pub fn send(channel: Option<Channel>, contact: &str, text: &str) -> Result<String, String> {
    let contact = clean_name(contact);
    let contact = contact.as_str();
    let text = text.trim();
    if contact.is_empty() {
        return Err("не указан адресат".into());
    }
    if text.is_empty() {
        return Err("пустое сообщение".into());
    }
    let channel = match channel {
        Some(c) => Some(c),
        None => {
            // Канал не назван: если бот знает этого человека — Telegram,
            // иначе пробуем «Сообщения» (контакт есть в системе).
            if crate::telegram::contact_chat_id(contact).is_some() {
                Some(Channel::Telegram)
            } else {
                None
            }
        }
    };
    match channel {
        Some(Channel::Telegram) => crate::telegram::send_to_contact(contact, text),
        Some(Channel::Messages) => crate::platform::send_message(contact, text),
        None => {
            #[cfg(target_os = "macos")]
            {
                match crate::platform::send_message(contact, text) {
                    Ok(msg) => Ok(msg),
                    Err(mac_err) => crate::telegram::send_to_contact(contact, text).map_err(|tg| {
                        format!("{mac_err}. Telegram тоже не получилось: {tg}")
                    }),
                }
            }
            #[cfg(not(target_os = "macos"))]
            {
                crate::telegram::send_to_contact(contact, text)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Глобальный слот отправки один на процесс: тесты, которые его трогают,
    /// не должны идти параллельно.
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn request_is_split_into_contact_and_text() {
        let req = parse_send_request("напиши Ивану что завтра в десять").unwrap();
        assert_eq!(req.contact.as_deref(), Some("Иван"));
        // Именительный не трогаем.
        assert_eq!(strip_case("Маша"), "Маша");
        assert_eq!(req.text.as_deref(), Some("завтра в десять"));
        assert_eq!(req.channel, None);
    }

    #[test]
    fn channel_is_detected_from_words() {
        let req = parse_send_request("отправь в телеграме Васе привет").unwrap();
        assert_eq!(req.channel, Some(Channel::Telegram));
        let req = parse_send_request("напиши в мессенджере Васе привет").unwrap();
        assert_eq!(req.channel, Some(Channel::Messages));
    }

    #[test]
    fn generic_recipient_is_not_a_contact() {
        let req = parse_send_request("отправь другу сообщение привет").unwrap();
        assert_eq!(req.contact, None);
        assert_eq!(req.text.as_deref(), Some("привет"));
    }

    #[test]
    fn contact_matching_is_strict() {
        let names = vec!["Иван Петров", "Иванова Мария", "Пётр Сидоров"];
        // Точное совпадение.
        assert_eq!(
            match_contact("Пётр Сидоров", names.iter().copied()),
            Some("Пётр Сидоров")
        );
        // «Иван» — это «Иван Петров», но не «Иванова Мария».
        assert_eq!(match_contact("Иван", names.iter().copied()), Some("Иван Петров"));
        // Падеж убран: «Ивану» → «Иван».
        assert_eq!(match_contact("Ивану", names.iter().copied()), Some("Иван Петров"));
        // Нет похожего — не отправляем никому.
        assert_eq!(match_contact("Мария", names.iter().copied()), None);
        assert_eq!(match_contact("", names.iter().copied()), None);
    }

    #[test]
    fn flow_asks_contact_then_text() {
        let _guard = lock();
        clear();
        assert_eq!(begin(None, None, None), Some(Missing::Contact));
        match accept("Ивану") {
            Reply::Need(Missing::Text) => {}
            other => panic!("ожидали вопрос про текст, получили {other:?}"),
        }
        match accept("завтра в десять") {
            Reply::Ready { contact, text, .. } => {
                assert_eq!(contact, "Ивану");
                assert_eq!(text, "завтра в десять");
            }
            other => panic!("ожидали готовность к отправке, получили {other:?}"),
        }
        clear();
    }

    #[test]
    fn cancel_drops_the_request() {
        let _guard = lock();
        clear();
        begin(None, None, None);
        assert_eq!(accept("отмена"), Reply::Cancelled);
        assert!(!is_pending());
    }

    #[test]
    fn question_while_waiting_for_text_keeps_the_send() {
        let _guard = lock();
        clear();
        begin(None, Some("Иван".into()), None);
        // Вопрос к Джарвису уходит в обычный путь, но отправка не отменяется:
        // следующая реплика станет текстом сообщения.
        assert_eq!(accept("а что нового?"), Reply::NotPending);
        assert!(is_pending());
        clear();
    }

    #[test]
    fn message_with_a_question_inside_is_not_lost() {
        let _guard = lock();
        clear();
        begin(None, Some("Вова Афанасьев".into()), None);
        match accept("Вова, привет! Как дела?") {
            Reply::Ready { contact, text, .. } => {
                assert_eq!(contact, "Вова Афанасьев");
                assert_eq!(text, "Вова, привет! Как дела?");
            }
            other => panic!("ожидали готовность к отправке, получили {other:?}"),
        }
        clear();
    }

    #[test]
    fn trailing_dot_from_speech_is_removed() {
        // Точка в конце — пунктуация распознавания, а не часть имени.
        assert_eq!(clean_name("Вова Афанасьев."), "Вова Афанасьев");
        assert_eq!(clean_name("  Вова Афанасьев!  "), "Вова Афанасьев");
        assert_eq!(clean_name("Вова Афанасьев"), "Вова Афанасьев");
        // Точка внутри имени остаётся.
        assert_eq!(clean_name("Вова А. Афанасьев"), "Вова А. Афанасьев");
    }

    #[test]
    fn several_contacts_are_offered_at_once() {
        let names = vec![
            "Вова Афанасьев".to_string(),
            "Вова Петров".to_string(),
            "Иван Петров".to_string(),
            "Иванова Мария".to_string(),
        ];
        // На «Вова» откликаются оба Вовы — молча выбирать нельзя.
        assert_eq!(
            match_contacts("Вова", names.clone()),
            vec!["Вова Афанасьев".to_string(), "Вова Петров".to_string()]
        );
        // А «Иван» — это «Иван Петров», но не «Иванова Мария».
        let hits = match_contacts("Иван", names.clone());
        assert_eq!(hits, vec!["Иван Петров".to_string()]);
        // Точка в конце имени не мешает найти контакт.
        assert_eq!(
            match_contacts("Вова Афанасьев.", names),
            vec!["Вова Афанасьев".to_string()]
        );
    }

    #[test]
    fn several_contacts_give_numbered_choice() {
        let _guard = lock();
        set_test_names(vec![
            "Вова Афанасьев".to_string(),
            "Вова Петров".to_string(),
            "Иван Петров".to_string(),
        ]);
        clear();
        assert_eq!(begin(None, None, None), Some(Missing::Contact));
        // На «Вова» откликаются два контакта — предлагаем варианты.
        match accept("Вова") {
            Reply::Choose { candidates } => {
                assert_eq!(candidates.len(), 2);
                assert_eq!(candidates[0], "Вова Афанасьев");
                assert_eq!(candidates[1], "Вова Петров");
            }
            other => panic!("ожидали выбор контакта, получили {other:?}"),
        }
        // Выбранный контакт ставится в ожидание — дальше спрашиваем текст.
        assert!(set_contact("Вова Петров"));
        match accept("Вова, привет! Как дела?") {
            Reply::Ready { contact, text, .. } => {
                assert_eq!(contact, "Вова Петров");
                assert_eq!(text, "Вова, привет! Как дела?");
            }
            other => panic!("ожидали готовность к отправке, получили {other:?}"),
        }
        set_test_names(Vec::new());
        clear();
    }

    #[test]
    fn contact_name_loses_the_trailing_dot() {
        let _guard = lock();
        clear();
        assert_eq!(begin(None, None, None), Some(Missing::Contact));
        match accept("Вова Афанасьев.") {
            Reply::Need(Missing::Text) => match accept("Привет") {
                Reply::Ready { contact, .. } => assert_eq!(contact, "Вова Афанасьев"),
                other => panic!("ожидали готовность к отправке, получили {other:?}"),
            },
            // Имя нашлось в списке контактов — варианты предлагаются отдельно.
            Reply::Choose { candidates } => {
                assert!(!candidates.is_empty());
            }
            other => panic!("неожиданный ответ: {other:?}"),
        }
        clear();
    }
}