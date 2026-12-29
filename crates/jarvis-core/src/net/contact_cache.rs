//! Кэш известных контактов: Telegram и «Сообщения».
//!
//! Список достаётся системными средствами и живёт пять минут, поэтому он
//! и лежит отдельно: имя контакта нужно многим, а стоит оно одного
//! обращения к системе.

use crate::core::channel::Channel;
use crate::core::contacts::match_contacts;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Сколько живёт кэш списка контактов: «Сообщения» и «Контакты»
/// достаются AppleScript-ом и занимают время, а список меняется редко.
const CONTACTS_TTL: Duration = Duration::from_secs(300);

/// Кэш известных контактов: [Telegram, «Сообщения», оба сразу].
type NamesCache = Option<(Instant, [Vec<String>; 3])>;

/// Кэш известных контактов: [Telegram, «Сообщения», оба сразу].
static NAMES_CACHE: OnceLock<Mutex<NamesCache>> = OnceLock::new();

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

/// Известные контакты из кэша — без обращения к системе.
///
/// `None` — кэша нет или он протух: тогда на контакты опираться нельзя, и
/// разбор опирается только на форму слова. Обновление кэша тянет системные
/// вызовы, поэтому в разборе запроса их быть не должно.
pub fn known_names_cached() -> Option<Vec<String>> {
    let guard = NAMES_CACHE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let (at, lists) = guard.as_ref()?;
    if at.elapsed() >= CONTACTS_TTL {
        return None;
    }
    Some(lists[2].clone())
}

/// Обновить кэш контактов в фоне: первый запрос не ждёт систему.
///
/// Список контактов меняется редко, а читать его — секунды (AppleScript по
/// «Сообщениям» и «Контактам»). Поэтому он обновляется не в пути разбора,
/// а отдельным потоком: следующий запрос уже знает контакты.
pub fn warm_contacts_background() {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let _ = known_names(None);
    });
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
        let telegram: Vec<String> = crate::net::telegram_api::contacts()
            .into_iter()
            .map(|(n, _)| n)
            .collect();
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
pub fn candidate_contacts(name: &str, channel: Option<Channel>) -> Vec<String> {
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
