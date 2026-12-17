//! Telegram: обращение к API, адресная книга бота и посты каналов.
//!
//! Отдельный листовой модуль: бот (цикл приёма сообщений) и отправка
//! сообщений (миссинг, инструменты) пользуются одним и тем же адресом
//! Telegram API и одной и той же книгой контактов — и не должны знать друг
//! о друге.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::Duration;

/// Свой агент: long-poll живёт 25 секунд — глобальный таймаут с запасом.
pub fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(35)))
            .build()
            .new_agent()
    })
}

pub fn settings_token() -> String {
    crate::io::settings::Settings::load(&crate::io::paths::settings_file())
        .map(|s| s.telegram_bot_token)
        .unwrap_or_default()
}

pub fn allowed_chats() -> Vec<i64> {
    crate::io::settings::Settings::load(&crate::io::paths::settings_file())
        .map(|s| parse_ids(&s.telegram_chat_ids))
        .unwrap_or_default()
}

/// Чаты, которым бот отвечать не должен: их не видно вообще.
///
/// Запрет сильнее разрешения: чат из этого списка не обслуживается, даже
/// если он по ошибке остался в белом списке.
pub fn blocked_chats() -> Vec<i64> {
    crate::io::settings::Settings::load(&crate::io::paths::settings_file())
        .map(|s| parse_ids(&s.telegram_blocked_chats))
        .unwrap_or_default()
}

/// Разрешённые и запрещённые чаты одним чтением настроек.
pub fn chat_policy() -> (Vec<i64>, Vec<i64>) {
    crate::io::settings::Settings::load(&crate::io::paths::settings_file())
        .map(|s| {
            (
                parse_ids(&s.telegram_chat_ids),
                parse_ids(&s.telegram_blocked_chats),
            )
        })
        .unwrap_or_default()
}

/// Список chat_id из строки через запятую.
pub fn parse_ids(raw: &str) -> Vec<i64> {
    raw.split(',')
        .filter_map(|p| p.trim().parse().ok())
        .collect()
}

/// Чат, который писал боту: имя, ник и когда видели в последний раз.
///
/// Это реестр «кто вообще пишет». Он не даёт боту отвечать и не делает чат
/// адресатом: адресатом чат становится только после явного разрешения.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SeenChat {
    /// Имя чата: заголовок группы или «Имя Фамилия».
    pub name: String,
    /// Ник Telegram (@user), если есть.
    pub username: Option<String>,
    pub chat_id: i64,
    /// Unix-время последнего сообщения.
    pub last_seen: i64,
    /// Это канал, а не личный чат: бот видит его посты.
    ///
    /// Поле добавлено позже списка чатов, поэтому у старых файлов его нет —
    /// serde дочитывает отсутствующее поле как false.
    #[serde(default)]
    pub is_channel: bool,
}

/// Файл реестра известных чатов.
pub fn seen_chats_file() -> std::path::PathBuf {
    crate::io::paths::app_data_dir().join("telegram_seen.json")
}

/// Прочитать реестр известных чатов.
pub fn load_seen_chats() -> Vec<SeenChat> {
    let Ok(text) = std::fs::read_to_string(seen_chats_file()) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// Сохранить реестр известных чатов.
pub fn save_seen_chats(chats: &[SeenChat]) {
    if let Some(dir) = seen_chats_file().parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(chats) {
        let _ = std::fs::write(seen_chats_file(), text);
    }
}

/// Текущее время в секундах — для отметки «когда видели».
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// Запомнить чат: обновить имя, ник и время последнего сообщения.
///
/// Имя приходит от Telegram и меняется (человек переименовал чат), поэтому
/// новое непустое имя заменяет старое, а пустое — нет. Список не растёт
/// бесконечно: это витрина, а не архив.
pub fn remember_seen_chat(chat_id: i64, name: Option<&str>, username: Option<&str>) {
    let mut chats = load_seen_chats();
    remember_seen_chat_in(&mut chats, chat_id, name, username, unix_now());
    // Свежие сверху: список открывают именно из-за последнего.
    chats.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
    chats.truncate(200);
    save_seen_chats(&chats);
}

/// То же, но на готовом списке — так правило проверяется без файла.
pub fn remember_seen_chat_in(
    chats: &mut Vec<SeenChat>,
    chat_id: i64,
    name: Option<&str>,
    username: Option<&str>,
    now: i64,
) {
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    let username = username.map(str::trim).filter(|u| !u.is_empty());
    match chats.iter_mut().find(|c| c.chat_id == chat_id) {
        Some(chat) => {
            if let Some(name) = name {
                chat.name = name.to_string();
            }
            if let Some(username) = username {
                chat.username = Some(username.to_string());
            }
            chat.last_seen = now;
        }
        None => chats.push(SeenChat {
            name: name.unwrap_or_default().to_string(),
            username: username.map(str::to_string),
            chat_id,
            last_seen: now,
            is_channel: false,
        }),
    }
}

/// Запомнить канал: бот видит его посты — значит, знает имя и ник.
///
/// Канал попадает в тот же реестр, что и чаты, но помечен: в списке настроек
/// это видно, и канал можно запретить (тогда его посты не читаются).
pub fn remember_seen_channel(chat_id: i64, name: Option<&str>, username: Option<&str>) {
    let mut chats = load_seen_chats();
    remember_seen_channel_in(&mut chats, chat_id, name, username, unix_now());
    chats.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
    chats.truncate(200);
    save_seen_chats(&chats);
}

/// То же, но на готовом списке — так правило проверяется без файла.
pub fn remember_seen_channel_in(
    chats: &mut Vec<SeenChat>,
    chat_id: i64,
    name: Option<&str>,
    username: Option<&str>,
    now: i64,
) {
    remember_seen_chat_in(chats, chat_id, name, username, now);
    if let Some(chat) = chats.iter_mut().find(|c| c.chat_id == chat_id) {
        chat.is_channel = true;
    }
}

/// Может ли Telegram исполнять команды Джарвиса. Читаем на каждое сообщение:
/// переключение в настройках действует без перезапуска канала.
pub fn can_execute() -> bool {
    crate::io::settings::Settings::load(&crate::io::paths::settings_file())
        .map(|s| s.telegram_execute)
        .unwrap_or(true)
}

/// Адрес метода Bot API — без токена.
///
/// Токен в адресе остаётся в памяти процесса, в дампах и в трассировках,
/// поэтому адрес строим чистым, а токен уходит в заголовок.
pub fn api_url(method: &str, query: &str) -> String {
    format!("https://api.telegram.org/{method}?{query}")
}

/// Значение заголовка с токеном: `Authorization: Bearer …`.
pub fn auth_header_value(token: &str) -> String {
    format!("Bearer {token}")
}

/// Адрес в старой форме — токен частью пути.
///
/// Вспомогательный вариант: сюда приходим только один раз, когда сервер
/// отверг заголовок с токеном.
pub fn api_url_with_token(token: &str, method: &str, query: &str) -> String {
    format!("https://api.telegram.org/bot{token}/{method}?{query}")
}

/// Что сломалось в запросе к Bot API.
pub enum ApiFail {
    /// Токен в заголовке отвергнут (401) — единственный случай, когда
    /// запрос повторяют в старой форме.
    Unauthorized,
    /// Тело ответа не прочиталось.
    Body(ureq::Error),
    /// Запрос не ушёл.
    Send(ureq::Error),
}

/// Запрос к Bot API: адрес и, если задан, заголовок с токеном.
pub fn request(url: &str, token: Option<&str>) -> Result<String, ApiFail> {
    let mut req = agent().get(url);
    if let Some(token) = token {
        req = req.header("Authorization", auth_header_value(token));
    }
    let mut response = match req.call() {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(401)) => return Err(ApiFail::Unauthorized),
        Err(e) => return Err(ApiFail::Send(e)),
    };
    response.body_mut().read_to_string().map_err(ApiFail::Body)
}

/// Ошибка Bot API — без адреса запроса: в старой форме там токен.
pub fn api_error(e: ApiFail) -> anyhow::Error {
    match e {
        ApiFail::Unauthorized => anyhow::anyhow!("Telegram Bot API отверг токен (401)"),
        ApiFail::Body(err) => anyhow::anyhow!("пустой ответ Telegram Bot API: {err}"),
        ApiFail::Send(err) => match err {
            ureq::Error::StatusCode(code) => {
                anyhow::anyhow!("Telegram Bot API вернул статус {code}")
            }
            // Адрес из ошибки не показываем: в старой форме там токен.
            ureq::Error::BadUri(_) => anyhow::anyhow!("некорректный адрес Telegram Bot API"),
            other => anyhow::anyhow!("Telegram Bot API недоступен: {other}"),
        },
    }
}

/// Запрос getUpdates: список апдейтов, закодированный для адреса.
///
/// Кавычки и скобки в адресе недопустимы: без кодирования бот получает
/// «http: invalid uri character», запрос не уходит, и бот молча повторяет
/// каждые пять секунд — Telegram не опрашивается вовсе.
pub fn get_updates_query(offset: u64) -> String {
    format!(
        "timeout=25&offset={offset}&allowed_updates={}",
        urlencoding::encode(r#"["message","channel_post"]"#)
    )
}

/// GET-вызов Bot API, ответ — сырой JSON.
///
/// Основной запрос идёт без токена в адресе, токен — в заголовке. Отвергли
/// заголовок (401) — делаем ровно один повтор в старой форме
/// `bot<token>/<method>`, а не второй запрос молча.
pub fn api(token: &str, method: &str, query: &str) -> Result<String> {
    match request(&api_url(method, query), Some(token)) {
        Ok(body) => Ok(body),
        Err(ApiFail::Unauthorized) => {
            request(&api_url_with_token(token, method, query), None).map_err(api_error)
        }
        Err(e) => Err(api_error(e)),
    }
}

/// Отправить текст в чат. Пишем в stderr, ошибки не поднимаем: канал не
/// должен ронять движок из-за сетевой секунды.
pub fn send_message(token: &str, chat_id: i64, text: &str) {
    let query = format!("chat_id={}&text={}", chat_id, urlencoding::encode(text));
    if let Err(e) = api(token, "sendMessage", &query) {
        eprintln!("⚠️ Telegram sendMessage: {e:#}");
    }
}

/// Контакт бота: имя, чат и подтверждён ли он.
///
/// Без подтверждения имя нельзя превращать в цель отправки: иначе любой,
/// кто пишет боту, мог бы назваться «Мамой» и получать адресованные ей
/// сообщения.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Contact {
    pub name: String,
    pub chat_id: i64,
    /// Подтвердил ли контакт своё имя (или владелец — «да» в чате).
    pub confirmed: bool,
}

/// Решение по входящему чату.
#[derive(Debug, PartialEq)]
pub enum Admit {
    /// Чат в списке запрещённых: бот его не видит и не отвечает.
    Blocked,
    /// Чат не в белом списке: бот молчит, контакт не запоминается.
    Denied,
    /// Чат разрешён; `new_contact` — имя, ждущее подтверждения.
    Allowed { new_contact: Option<String> },
}

/// Как имя раскладывается по контактам.
#[derive(Debug, PartialEq)]
pub enum Lookup {
    /// Единственный подтверждённый контакт — отправлять можно.
    Ready(i64),
    /// Контакт есть, но имя ещё не подтверждено.
    Unconfirmed(String),
    /// Подходит несколько чатов — молча выбирать нельзя.
    Ambiguous(Vec<(String, i64)>),
    /// Ничего не подходит.
    Unknown,
}

/// Контакты, которые писали боту: имя → chat_id.
///
/// Telegram не даёт боту начать переписку: писать можно только тому, кто уже
/// написал боту. Поэтому имена контактов бот запоминает сам — по входящим
/// сообщениям, но только из чатов белого списка.
pub fn contacts_file() -> std::path::PathBuf {
    crate::io::paths::app_data_dir().join("telegram_contacts.json")
}

/// Прочитать сохранённые контакты.
///
/// Старый формат — [[имя, chat_id]] — читаем как есть, но имена в нём
/// считаем неподтверждёнными: их могли оставить те, кто писал боту без
/// разрешения.
pub fn load_contacts() -> Vec<Contact> {
    let Ok(text) = std::fs::read_to_string(contacts_file()) else {
        return Vec::new();
    };
    if let Ok(list) = serde_json::from_str::<Vec<Contact>>(&text) {
        return list;
    }
    serde_json::from_str::<Vec<(String, i64)>>(&text)
        .map(|old| {
            old.into_iter()
                .map(|(name, chat_id)| Contact {
                    name,
                    chat_id,
                    confirmed: false,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Сохранить контакты.
pub fn save_contacts(contacts: &[Contact]) {
    if let Some(dir) = contacts_file().parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(contacts) {
        let _ = std::fs::write(contacts_file(), text);
    }
}

/// Проверить чат по белому списку и запомнить контакт.
///
/// Контакт запоминается только из разрешённого чата: иначе любой, кто пишет
/// боту, назвался бы «Мамой» и получал бы адресованные ей сообщения.
/// Новое имя попадает в список неподтверждённым — целью отправки оно
/// становится только после подтверждения.
pub fn admit(chat_id: i64, allowed: &[i64], blocked: &[i64], name: Option<&str>) -> Admit {
    let mut contacts = load_contacts();
    let result = admit_contact(&mut contacts, chat_id, allowed, blocked, name);
    // Сохраняем, только когда контакт действительно добавился: список может
    // быть обрезан до 200 записей, и длина при этом не меняется.
    if let Admit::Allowed {
        new_contact: Some(_),
    } = result
    {
        save_contacts(&contacts);
    }
    result
}

/// То же, но на готовом списке контактов — так правило проверяется без
/// файла и без сети.
pub fn admit_contact(
    contacts: &mut Vec<Contact>,
    chat_id: i64,
    allowed: &[i64],
    blocked: &[i64],
    name: Option<&str>,
) -> Admit {
    // Запрет сильнее разрешения: чат из чёрного списка не обслуживается,
    // даже если он остался в белом.
    if blocked.contains(&chat_id) {
        return Admit::Blocked;
    }
    if !allowed.contains(&chat_id) {
        return Admit::Denied;
    }
    let new_contact = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .and_then(|n| remember_contact(contacts, n, chat_id));
    Admit::Allowed { new_contact }
}

/// Запомнить контакт в списке: имя и его чат.
///
/// Возвращает имя, если контакта ещё не было: новое имя ждёт подтверждения.
pub fn remember_contact(contacts: &mut Vec<Contact>, name: &str, chat_id: i64) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if contacts
        .iter()
        .any(|c| c.name.eq_ignore_ascii_case(name) && c.chat_id == chat_id)
    {
        return None;
    }
    contacts.push(Contact {
        name: name.to_string(),
        chat_id,
        confirmed: false,
    });
    contacts.truncate(200);
    Some(name.to_string())
}

/// Подтвердить контакты, которые ждут подтверждения.
///
/// Ответ «да» в любом разрешённом чате подтверждает всё новое.
pub fn confirm_pending() -> Vec<String> {
    let mut contacts = load_contacts();
    let mut names = Vec::new();
    for contact in contacts.iter_mut() {
        if !contact.confirmed {
            contact.confirmed = true;
            names.push(contact.name.clone());
        }
    }
    if !names.is_empty() {
        save_contacts(&contacts);
    }
    names
}

/// Ответ-подтверждение: «да», «подтверждаю».
///
/// Только точное слово: «да, открой ютуб» — обычная просьба.
pub fn is_confirmation(text: &str) -> bool {
    let text = text.trim().to_lowercase();
    matches!(
        text.as_str(),
        "да" | "да, это я" | "подтверждаю" | "подтверди" | "подтвердить"
    )
}

/// Ответ на подтверждение контактов.
pub fn confirmation_reply(names: &[String]) -> String {
    if names.len() == 1 {
        format!("Готово — контакт «{}» подтверждён", names[0])
    } else {
        format!("Готово — подтверждены контакты: {}", names.join(", "))
    }
}

/// Известные контакты бота — подтверждённые.
///
/// Неподтверждённое имя не должно выглядеть как готовый адресат.
pub fn contacts() -> Vec<(String, i64)> {
    load_contacts()
        .into_iter()
        .filter(|c| c.confirmed)
        .map(|c| (c.name, c.chat_id))
        .collect()
}

/// Найти чат контакта по имени: сначала точное совпадение, потом по началу
/// имени («Иван» → «Иван Петров»).
///
/// Молча выбирать нельзя: под одним именем могут быть разные чаты, и
/// сообщение ушло бы не тому. Неоднозначность возвращается вызывающему.
pub fn contact_chat_id(name: &str) -> Option<i64> {
    contact_chat_id_in(&load_contacts(), name)
}

/// То же, но на готовом списке контактов.
pub fn contact_chat_id_in(contacts: &[Contact], name: &str) -> Option<i64> {
    match lookup_in(contacts, name) {
        Lookup::Ready(chat_id) => Some(chat_id),
        _ => None,
    }
}

/// Разобрать имя по сохранённым контактам.
pub fn lookup(name: &str) -> Lookup {
    lookup_in(&load_contacts(), name)
}

/// То же, но на готовом списке контактов.
pub fn lookup_in(contacts: &[Contact], name: &str) -> Lookup {
    let (head, explicit_id) = split_chat_id(name);
    let names: Vec<String> = contacts.iter().map(|c| c.name.clone()).collect();
    let hits = crate::core::contacts::match_contacts(&head, names);
    let mut matched: Vec<&Contact> = Vec::new();
    for hit in &hits {
        for contact in contacts {
            if crate::core::contacts::clean_name(&contact.name).eq_ignore_ascii_case(hit)
                && !matched
                    .iter()
                    .any(|m| m.chat_id == contact.chat_id && m.name == contact.name)
            {
                matched.push(contact);
            }
        }
    }
    let mut chat_ids: Vec<i64> = Vec::new();
    for contact in &matched {
        if !chat_ids.contains(&contact.chat_id) {
            chat_ids.push(contact.chat_id);
        }
    }
    if chat_ids.is_empty() {
        // Может, назвали прямо chat_id.
        if let Some(id) = explicit_id {
            if let Some(contact) = contacts.iter().find(|c| c.chat_id == id) {
                return confirmed(contact);
            }
        }
        return Lookup::Unknown;
    }
    if chat_ids.len() > 1 {
        // Уточнение чатом снимает неоднозначность: «Мама 42».
        if let Some(id) = explicit_id {
            if let Some(contact) = matched.iter().find(|c| c.chat_id == id) {
                return confirmed(contact);
            }
        }
        let mut variants: Vec<(String, i64)> = Vec::new();
        for contact in &matched {
            if !variants
                .iter()
                .any(|(n, id)| *id == contact.chat_id && *n == contact.name)
            {
                variants.push((contact.name.clone(), contact.chat_id));
            }
        }
        return Lookup::Ambiguous(variants);
    }
    match matched.first() {
        Some(contact) => confirmed(contact),
        None => Lookup::Unknown,
    }
}

/// Готов ли контакт к отправке.
pub fn confirmed(contact: &Contact) -> Lookup {
    if contact.confirmed {
        Lookup::Ready(contact.chat_id)
    } else {
        Lookup::Unconfirmed(contact.name.clone())
    }
}

/// Отделить уточнение по chat_id: «Мама 42» — имя и чат.
pub fn split_chat_id(name: &str) -> (String, Option<i64>) {
    let trimmed = name.trim();
    if let Some((head, tail)) = trimmed.rsplit_once(' ') {
        if let Ok(id) = tail.trim().parse::<i64>() {
            return (head.trim().to_string(), Some(id));
        }
    }
    (trimmed.to_string(), None)
}

/// Отправить сообщение контакту по имени.
pub fn send_to_contact(name: &str, text: &str) -> Result<String, String> {
    let chat_id = match lookup(name) {
        Lookup::Ready(chat_id) => chat_id,
        Lookup::Unconfirmed(known) => {
            return Err(format!(
                "«{known}» ещё не подтверждён: напиши боту «да» в том же чате — и я подтвержу контакт"
            ));
        }
        Lookup::Ambiguous(variants) => {
            let list = variants
                .iter()
                .map(|(n, id)| format!("{n} ({id})"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "под «{name}» несколько чатов: {list} — уточни, кому писать"
            ));
        }
        Lookup::Unknown => {
            return Err(format!(
                "не знаю, кто это «{name}»: пусть он напишет боту — и я запомню контакт"
            ));
        }
    };
    send_to_chat(chat_id, text)
}

/// Отправить сообщение в чат по его идентификатору.
pub fn send_to_chat(chat_id: i64, text: &str) -> Result<String, String> {
    let token = settings_token();
    if token.trim().is_empty() {
        return Err("не задан токен Telegram-бота (settings.toml → telegram_bot_token)".into());
    }
    let query = format!("chat_id={chat_id}&text={}", urlencoding::encode(text));
    let body = api(&token, "sendMessage", &query).map_err(|e| format!("{e:#}"))?;
    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    let ok = parsed
        .get("ok")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if !ok {
        let description = parsed
            .get("description")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("ответ без описания");
        return Err(format!(
            "Telegram не принял сообщение: {}",
            description.chars().take(160).collect::<String>()
        ));
    }
    Ok("Отправил в Telegram".into())
}

/// Агент для чтения публичных страниц каналов.
pub fn page_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .new_agent()
    })
}

/// Скачать страницу канала.
pub fn fetch_page(url: &str) -> Result<String, String> {
    page_agent()
        .get(url)
        .header(
            "User-Agent",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Jarvis/1.0",
        )
        .call()
        .map_err(|e| format!("страница не открылась: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("не удалось прочитать страницу: {e}"))
}

/// Имя канала из того, что назвал пользователь.
pub fn normalize_channel(channel: &str) -> String {
    let mut name = channel.trim();
    for prefix in ["https://t.me/", "http://t.me/", "t.me/", "@"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            name = rest;
            break;
        }
    }
    name.trim_end_matches('/')
        .split('?')
        .next()
        .unwrap_or(name)
        .to_string()
}

/// Агент для быстрого чтения канала: голосовой ответ не должен висеть
/// из-за одного недоступного канала.
fn fast_page_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(6)))
            .build()
            .new_agent()
    })
}

/// Скачать страницу с коротким ожиданием.
pub fn fetch_page_fast(url: &str) -> Result<String, String> {
    fast_page_agent()
        .get(url)
        .header(
            "User-Agent",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Jarvis/1.0",
        )
        .call()
        .map_err(|e| format!("страница не открылась: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("не удалось прочитать страницу: {e}"))
}

/// Последние посты публичного канала с коротким ожиданием.
///
/// То же, что channel_posts, но не дольше шести секунд: канал может быть
/// недоступен, и голосовой ответ не должен из-за него зависать.
pub fn channel_posts_fast(channel: &str, limit: usize) -> Result<Vec<String>, String> {
    let name = normalize_channel(channel);
    if name.is_empty() {
        return Err("не указан канал".into());
    }
    let html = fetch_page_fast(&format!("https://t.me/s/{name}"))?;
    let posts = parse_channel_html(&html, limit);
    if posts.is_empty() {
        return Err(format!(
            "в канале {name} не нашлось постов: он приватный, пустой или имя указано неверно"
        ));
    }
    Ok(posts)
}

/// Последние посты публичного канала.
///
/// Читается публичное превью канала (t.me/s/<канал>): бот в канале быть не
/// должен, иначе канал закрытый.
pub fn channel_posts(channel: &str, limit: usize) -> Result<Vec<String>, String> {
    let name = normalize_channel(channel);
    if name.is_empty() {
        return Err("не указан канал".into());
    }
    let html = fetch_page(&format!("https://t.me/s/{name}"))?;
    let posts = parse_channel_html(&html, limit);
    if posts.is_empty() {
        return Err(format!(
            "в канале {name} не нашлось постов: он приватный, пустой или имя указано неверно"
        ));
    }
    Ok(posts)
}

/// Тексты постов из HTML-превью канала.
pub fn parse_channel_html(html: &str, limit: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find("tgme_widget_message_text") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else { break };
        let body = &after[gt + 1..];
        let Some((raw, tail)) = take_div(body) else {
            break;
        };
        let text = crate::net::web::strip_tags(&raw);
        let text = text.trim();
        if !text.is_empty() && !out.iter().any(|t| t == text) {
            out.push(text.to_string());
        }
        rest = tail;
        if out.len() >= limit {
            break;
        }
    }
    out
}

/// Взять содержимое div (с учётом вложенных) и остаток HTML после него.
pub fn take_div(html: &str) -> Option<(String, &str)> {
    let mut depth = 0usize;
    let mut idx = 0usize;
    while idx < html.len() {
        let next_open = html[idx..].find("<div").map(|p| idx + p);
        let next_close = html[idx..].find("</div>").map(|p| idx + p);
        match (next_open, next_close) {
            (Some(open), Some(close)) if open < close => {
                depth += 1;
                idx = open + 4;
            }
            (_, Some(close)) => {
                if depth == 0 {
                    return Some((html[..close].to_string(), &html[close + "</div>".len()..]));
                }
                depth -= 1;
                idx = close + "</div>".len();
            }
            (Some(open), None) => {
                idx = open + 4;
            }
            (None, None) => return None,
        }
    }
    None
}
