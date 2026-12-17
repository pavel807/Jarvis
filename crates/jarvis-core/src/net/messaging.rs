//! Отправка сообщений: Telegram и «Сообщения» (macOS), плюс детерминированный
//! диалог с уточнениями.
//!
//! «Отправь другу» — это три шага: кому, что, отправлено. Маленькая модель
//! часто теряет шаг или выдумывает имя, поэтому шаги отданы не модели:
//! недостающие данные спрашиваются голосом, а отправка выполняется только
//! тогда, когда известно и то, и другое.

pub use crate::core::channel::Channel;
use crate::core::contact_cache::candidate_contacts;
#[cfg(test)]
use crate::core::contact_cache::set_test_names;
pub use crate::core::contact_cache::{known_names_cached, warm_contacts_background};
pub use crate::core::contacts::{clean_name, match_contact, match_contacts, strip_case};
use crate::core::message_request::resolve_contact;
pub use crate::core::message_request::{MESSAGE_FAMILY, MESSAGE_SPEC, SendRequest};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Сколько ждём ответа на уточняющий вопрос.
pub const TTL: Duration = Duration::from_secs(90);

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

/// Похоже на вопрос Джарвису, а не на текст сообщения: начинается со
/// вопросительного слова ("а что нового?"), а не с имени или приветствия.
fn looks_like_question(text: &str) -> bool {
    const FILLERS: &[&str] = &["а", "ну", "и", "так", "то", "вот"];
    const QUESTION_WORDS: &[&str] = &[
        "что",
        "как",
        "почему",
        "зачем",
        "где",
        "кто",
        "когда",
        "сколько",
        "какой",
        "какая",
        "какие",
        "какое",
        "чей",
        "чья",
        "чьё",
        "выключи",
        "включи",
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
    [
        "отмена",
        "отмени",
        "отменяй",
        "не надо",
        "не отправляй",
        "не отправь",
        "забудь",
        "забей",
        "стоп",
    ]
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
    let expired = guard.as_ref().is_some_and(|p| p.created.elapsed() >= TTL);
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
    let expired = guard.as_ref().is_some_and(|p| p.created.elapsed() >= TTL);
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
            if crate::net::telegram_api::contact_chat_id(contact).is_some() {
                Some(Channel::Telegram)
            } else {
                None
            }
        }
    };
    match channel {
        Some(Channel::Telegram) => crate::net::telegram_api::send_to_contact(contact, text),
        Some(Channel::Messages) => crate::platform::send_message(contact, text),
        None => {
            #[cfg(target_os = "macos")]
            {
                match crate::platform::send_message(contact, text) {
                    Ok(msg) => Ok(msg),
                    Err(mac_err) => crate::net::telegram_api::send_to_contact(contact, text)
                        .map_err(|tg| format!("{mac_err}. Telegram тоже не получилось: {tg}")),
                }
            }
            #[cfg(not(target_os = "macos"))]
            {
                crate::net::telegram_api::send_to_contact(contact, text)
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
    fn contact_named_in_the_request_is_not_asked_again() {
        // Главный случай: имя названо в самой просьбе — Джарвис не спрашивает
        // его заново, а просит только текст сообщения.
        let req = parse_send_request("напиши сообщение Вове").unwrap();
        assert_eq!(req.contact.as_deref(), Some("Вове"));
        assert_eq!(req.text, None);
    }

    #[test]
    fn request_can_carry_both_contact_and_text() {
        let req = parse_send_request("напиши сообщение Вове что привет").unwrap();
        assert_eq!(req.contact.as_deref(), Some("Вове"));
        assert_eq!(req.text.as_deref(), Some("привет"));
    }

    #[test]
    fn channel_phrase_is_not_a_contact() {
        // «в телеграме» — это канал: «в» не должен стать получателем, а
        // сообщение — уйти не тому.
        let req = parse_send_request("отправь в телеграме Вове привет").unwrap();
        assert_eq!(req.contact.as_deref(), Some("Вове"));
        assert_eq!(req.text.as_deref(), Some("привет"));
        assert_eq!(req.channel, Some(Channel::Telegram));
    }

    #[test]
    fn greeting_is_text_not_a_contact() {
        // «Привет» — это текст сообщения, а не имя адресата.
        let req = parse_send_request("напиши сообщение привет").unwrap();
        assert_eq!(req.contact, None);
        assert_eq!(req.text.as_deref(), Some("привет"));
    }

    #[test]
    fn kinship_word_is_a_contact() {
        // «маме» — это «мама», а не текст сообщения.
        let req = parse_send_request("напиши маме что я приду").unwrap();
        assert_eq!(req.contact.as_deref(), Some("мама"));
        assert_eq!(req.text.as_deref(), Some("я приду"));
    }

    #[test]
    fn writing_code_is_not_a_message() {
        // «Напиши код» — не отправка: Джарвис не должен спрашивать адресата.
        assert!(parse_send_request("напиши код на питоне").is_none());
    }

    #[test]
    fn contact_is_found_in_a_declined_case() {
        let names = vec!["Мама".to_string(), "Вова Афанасьев".to_string()];
        // «маме» — это «Мама»: имя то же, отличается только окончание.
        assert_eq!(
            match_contacts("маме", names.clone()),
            vec!["Мама".to_string()]
        );
        // «Вове» — это «Вова Афанасьев».
        assert_eq!(
            match_contacts("Вове", names),
            vec!["Вова Афанасьев".to_string()]
        );
    }

    #[test]
    fn surname_is_not_taken_for_the_first_name() {
        let names = vec!["Иван Петров".to_string(), "Иванова Мария".to_string()];
        // «Иван» — это «Иван Петров», но не «Иванова Мария».
        assert_eq!(
            match_contacts("Иван", names.clone()),
            vec!["Иван Петров".to_string()]
        );
        // «Иванова» — фамилия: её не режем до «Иван».
        assert_eq!(
            match_contacts("Иванова", names),
            vec!["Иванова Мария".to_string()]
        );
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
        let names = ["Иван Петров", "Иванова Мария", "Пётр Сидоров"];
        // Точное совпадение.
        assert_eq!(
            match_contact("Пётр Сидоров", names.iter().copied()),
            Some("Пётр Сидоров")
        );
        // «Иван» — это «Иван Петров», но не «Иванова Мария».
        assert_eq!(
            match_contact("Иван", names.iter().copied()),
            Some("Иван Петров")
        );
        // Падеж убран: «Ивану» → «Иван».
        assert_eq!(
            match_contact("Ивану", names.iter().copied()),
            Some("Иван Петров")
        );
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

/// Признак того, что речь про сообщение.
pub fn looks_like_message(text: &str, contact: Option<&str>) -> bool {
    if contact.is_some() {
        return true;
    }
    let lower = text.to_lowercase();
    [
        "сообщени",
        "письм",
        "поздрав",
        "смс",
        "sms",
        "imessage",
        "аймес",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

/// Разобрать просьбу на отправку сообщения.
///
/// «напиши Ивану что завтра в десять» → получатель «Иван», текст «завтра в
/// десять». Падежи урезаются: «Ивану» → «Иван» (дальше контакт ищется по
/// началу имени).
pub fn parse_send_request(prompt: &str) -> Option<SendRequest> {
    // 1. Канал: упоминание вырезается — «в телеграме» это канал, а не имя.
    let (channel, cleaned) = Channel::detect(prompt);
    // 2. Детали запроса: кто и что. Тот же разбор, что у любой команды.
    //    Нет глагола отправки — это не отправка («сообщение Вове привет»).
    let details = crate::io::request::extract(&cleaned, &MESSAGE_SPEC)?;
    let contact = details
        .get("получатель")
        .map(resolve_contact)
        .filter(|c| !c.is_empty());
    let text = details
        .get("текст")
        .map(|t| t.trim().trim_end_matches('.').trim().to_string())
        .filter(|t| !t.is_empty());
    // 3. Без признака сообщения это не отправка: «напиши код на питоне» —
    //    просьба написать код, а не отправить его кому-то.
    if !looks_like_message(&cleaned, contact.as_deref()) {
        return None;
    }
    Some(SendRequest {
        contact,
        text,
        channel,
    })
}
