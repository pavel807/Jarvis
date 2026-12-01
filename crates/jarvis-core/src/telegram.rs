//! Telegram-канал — по логике OpenJarvis: бот на Bot API long-polling,
//! whitelist chat_id, сообщение → действие или ответ модели в тот же чат.
//! Действия — тот же исполнитель, что у голосового канала: команды из
//! commands.toml и системные планы («открой ютуб», таймер). Разговорные
//! вопросы идут в LLM без инструментов. Исполнение команд выключается
//! настройкой `telegram_execute`. Токен и разрешённые чаты — в
//! settings.toml (`telegram_bot_token`, `telegram_chat_ids` — список через
//! запятую). Пустой токен — канал просто не запускается.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Формат ответа getUpdates (нужные поля).
#[derive(Deserialize)]
struct Updates {
    result: Vec<Update>,
}

#[derive(Deserialize)]
struct Update {
    update_id: u64,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    chat: Chat,
    text: Option<String>,
}

#[derive(Deserialize)]
struct Chat {
    id: i64,
    first_name: Option<String>,
    last_name: Option<String>,
    title: Option<String>,
    username: Option<String>,
}

/// Смещение long-poll: следующий update_id, который ждём.
static OFFSET: AtomicU64 = AtomicU64::new(0);

/// Свой агент: long-poll живёт 25 секунд — глобальный таймаут с запасом.
fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(35)))
            .build()
            .new_agent()
    })
}

fn settings_token() -> String {
    crate::settings::Settings::load(&crate::paths::settings_file())
        .map(|s| s.telegram_bot_token)
        .unwrap_or_default()
}

fn allowed_chats() -> Vec<i64> {
    crate::settings::Settings::load(&crate::paths::settings_file())
        .map(|s| {
            s.telegram_chat_ids
                .split(',')
                .filter_map(|p| p.trim().parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Может ли Telegram исполнять команды Джарвиса. Читаем на каждое сообщение:
/// переключение в настройках действует без перезапуска канала.
fn can_execute() -> bool {
    crate::settings::Settings::load(&crate::paths::settings_file())
        .map(|s| s.telegram_execute)
        .unwrap_or(true)
}

/// GET-вызов Bot API, ответ — сырой JSON.
fn api(token: &str, method: &str, query: &str) -> Result<String> {
    let url = format!("https://api.telegram.org/bot{token}/{method}?{query}");
    agent()
        .get(&url)
        .call()
        .context("Telegram Bot API недоступен")?
        .body_mut()
        .read_to_string()
        .context("пустой ответ Telegram Bot API")
}

/// Отправить текст в чат. Пишем в stderr, ошибки не поднимаем: канал не
/// должен ронять движок из-за сетевой секунды.
fn send_message(token: &str, chat_id: i64, text: &str) {
    let query = format!("chat_id={}&text={}", chat_id, urlencoding::encode(text));
    if let Err(e) = api(token, "sendMessage", &query) {
        eprintln!("⚠️ Telegram sendMessage: {e:#}");
    }
}

/// Один цикл long-poll: ждём апдейты до 25 с, обрабатываем сообщения.
/// true — были апдейты (сразу идём за следующими), false — пауза.
fn poll_once(
    token: &str,
    allowed: &[i64],
    shared: &crate::llm::SharedLlm,
    audio_tx: &std::sync::mpsc::Sender<crate::tts::AudioMessage>,
    events: &crate::events::EventTx,
    llm_cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    llm_history: &std::sync::Arc<std::sync::Mutex<Vec<crate::llm::ChatTurn>>>,
) -> bool {
    let offset = OFFSET.load(Ordering::Relaxed);
    let query = format!("timeout=25&offset={offset}&allowed_updates=[\"message\"]");
    let body = match api(token, "getUpdates", &query) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("⚠️ Telegram getUpdates: {e:#} — повтор через 5 с");
            std::thread::sleep(Duration::from_secs(5));
            return false;
        }
    };
    let updates: Updates = match serde_json::from_str(&body) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("⚠️ Telegram: не разобрал ответ: {e}");
            std::thread::sleep(Duration::from_secs(5));
            return false;
        }
    };
    for update in &updates.result {
        OFFSET.store(update.update_id + 1, Ordering::Relaxed);
        let Some(message) = &update.message else {
            continue;
        };
        let chat_id = message.chat.id;
        // Бот запоминает, кто ему пишет: Telegram не даёт написать тому, кто
        // боту не писал. Имя контакта — из чата.
        let chat_name = message
            .chat
            .title
            .clone()
            .or_else(
                || match (&message.chat.first_name, &message.chat.last_name) {
                    (Some(first), Some(last)) => Some(format!("{first} {last}")),
                    (Some(first), None) => Some(first.clone()),
                    (None, Some(last)) => Some(last.clone()),
                    (None, None) => None,
                },
            )
            .or_else(|| message.chat.username.clone());
        if let Some(name) = chat_name {
            remember_contact(&name, chat_id);
        }
        // Whitelist: без разрешённых чатов бот молчит — чужие не обслуживаем.
        if !allowed.contains(&chat_id) {
            println!("🚫 Telegram: чат {chat_id} не в telegram_chat_ids");
            continue;
        }
        let Some(text) = message.text.clone() else {
            continue;
        };
        // Сначала действие (команды, «открой …»), иначе — разговор с моделью.
        let reply = if can_execute() {
            act(&text, audio_tx, events, shared, llm_cancel, llm_history)
                .unwrap_or_else(|| answer(shared, &text))
        } else {
            answer(shared, &text)
        };
        send_message(token, chat_id, &reply);
    }
    !updates.result.is_empty()
}

/// Ответ на сообщение: разговорный промпт + память + дата. Изолированно,
/// без инструментов — бот не должен трогать рабочий стол по чужому чату.
fn answer(shared: &crate::llm::SharedLlm, text: &str) -> String {
    let name = crate::settings::Settings::load(&crate::paths::settings_file())
        .map(|s| s.assistant_name)
        .unwrap_or_else(|_| "Джарвис".into());
    let system = format!(
        "Ты {}. {}{}Сегодняшняя дата: {}.\nТы отвечаешь в Telegram: тот же краткий голос, без markdown.",
        name,
        crate::llm::CHAT_SYSTEM_PROMPT,
        crate::memory::prompt_block(),
        crate::text::today_russian()
    );
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    match crate::llm::generate_blocking(shared, &system, &[], text, &cancel) {
        Ok(reply) if !reply.trim().is_empty() => reply,
        Ok(_) => "Ответ пустой — переформулируй вопрос.".into(),
        Err(e) => format!("Модель недоступна: {e}"),
    }
}

/// Пытаться исполнить текст как действие (как в голосовом канале):
/// команда из commands.toml или системный план («открой ютуб», «поставь
/// таймер на пять минут»). Some — действие исполнено и текст для чата готов,
/// None — это не действие, дальше отвечает модель.
fn act(
    text: &str,
    audio_tx: &std::sync::mpsc::Sender<crate::tts::AudioMessage>,
    events: &crate::events::EventTx,
    llm: &crate::llm::SharedLlm,
    llm_cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    llm_history: &std::sync::Arc<std::sync::Mutex<Vec<crate::llm::ChatTurn>>>,
) -> Option<String> {
    // Пользовательские команды: тот же исполнитель, что в голосе — звуки
    // подтверждения и действия идут в общий плеер движка.
    let cfg = crate::commands::CommandsConfig::load(&crate::paths::commands_file()).ok()?;
    let err_path = crate::paths::resolve_data_path(&cfg.global.reply_error)
        .to_string_lossy()
        .to_string();
    if let Some(cmd) = cfg
        .find_action_command(text)
        .or_else(|| cfg.find_command(text))
    {
        let ok = crate::commands::execute_command(
            &cmd,
            text,
            audio_tx,
            events,
            llm,
            std::sync::Arc::clone(llm_cancel),
            std::sync::Arc::clone(llm_history),
            &err_path,
        );
        return Some(if ok {
            format!("Готово — {}", cmd.name)
        } else {
            "Не получилось, посмотри экран Джарвиса".into()
        });
    }
    // Системные планы: «открой …», «закрой …» — модель не нужна.
    if let Some(call) = crate::router::plan_system_command(text) {
        let outcome = crate::tools::execute(call, audio_tx, events);
        return Some(outcome.speech);
    }
    None
}

/// Запустить канал в фоне, если задан токен. Тихий выход — иначе это
/// не ошибка, а «канал не настроен».
pub fn spawn(
    shared: crate::llm::SharedLlm,
    audio_tx: std::sync::mpsc::Sender<crate::tts::AudioMessage>,
    events: crate::events::EventTx,
    llm_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    llm_history: std::sync::Arc<std::sync::Mutex<Vec<crate::llm::ChatTurn>>>,
) {
    let token = settings_token();
    if token.trim().is_empty() {
        return;
    }
    let allowed = allowed_chats();
    if allowed.is_empty() {
        eprintln!("⚠️ Telegram: токен есть, но telegram_chat_ids пуст — бот никому не отвечает");
        return;
    }
    println!(
        "📨 Telegram-канал запущен (чатов в whitelist: {})",
        allowed.len()
    );
    std::thread::Builder::new()
        .name("telegram-channel".into())
        .spawn(move || {
            loop {
                let went_busy = poll_once(
                    &token,
                    &allowed,
                    &shared,
                    &audio_tx,
                    &events,
                    &llm_cancel,
                    &llm_history,
                );
                // Пустой poll = просто истёк long-poll — сразу за следующим.
                if !went_busy {
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        })
        .expect("поток Telegram-канала");
}

// =========================================================================
// Исходящие: отправка сообщений и чтение каналов
// =========================================================================

/// Контакты, которые писали боту: имя → chat_id.
///
/// Telegram не даёт боту начать переписку: писать можно только тому, кто уже
/// написал боту. Поэтому имена контактов бот запоминает сам — по входящим
/// сообщениям.
fn contacts_file() -> std::path::PathBuf {
    crate::paths::app_data_dir().join("telegram_contacts.json")
}

/// Прочитать сохранённые контакты.
fn load_contacts() -> Vec<(String, i64)> {
    let Ok(text) = std::fs::read_to_string(contacts_file()) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// Запомнить контакт: имя и его chat_id.
pub fn remember_contact(name: &str, chat_id: i64) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    let mut contacts = load_contacts();
    if contacts
        .iter()
        .any(|(n, id)| n.eq_ignore_ascii_case(name) && *id == chat_id)
    {
        return;
    }
    contacts.retain(|(n, id)| !(n.eq_ignore_ascii_case(name) && *id == chat_id));
    contacts.push((name.to_string(), chat_id));
    contacts.truncate(200);
    if let Some(dir) = contacts_file().parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(&contacts) {
        let _ = std::fs::write(contacts_file(), text);
    }
}

/// Известные контакты бота.
pub fn contacts() -> Vec<(String, i64)> {
    load_contacts()
}

/// Найти чат контакта по имени: сначала точное совпадение, потом по началу
/// имени («Иван» → «Иван Петров»).
pub fn contact_chat_id(name: &str) -> Option<i64> {
    let want = name.trim().to_lowercase();
    if want.is_empty() {
        return None;
    }
    let contacts = load_contacts();
    // Строгий подбор: «Иван» — это «Иван Петров», но не «Иванова».
    let hit = crate::messaging::match_contact(&want, contacts.iter().map(|(n, _)| n.as_str()))?;
    contacts.iter().find(|(n, _)| n == hit).map(|(_, id)| *id)
}

/// Отправить сообщение контакту по имени.
pub fn send_to_contact(name: &str, text: &str) -> Result<String, String> {
    let Some(chat_id) = contact_chat_id(name) else {
        return Err(format!(
            "не знаю, кто это «{name}»: пусть он напишет боту — и я запомню контакт"
        ));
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
fn page_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .new_agent()
    })
}

/// Скачать страницу канала.
fn fetch_page(url: &str) -> Result<String, String> {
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
fn normalize_channel(channel: &str) -> String {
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
        let text = crate::web::strip_tags(&raw);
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
fn take_div(html: &str) -> Option<(String, &str)> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_parsing_accepts_message_and_skips_other_updates() {
        let body = r#"{"ok":true,"result":[
            {"update_id":10,"message":{"message_id":1,"chat":{"id":42},"text":"привет"}},
            {"update_id":11,"edited_message":{"chat":{"id":42},"text":"правка"}}
        ]}"#;
        let updates: Updates = serde_json::from_str(body).unwrap();
        assert_eq!(updates.result.len(), 2);
        assert_eq!(updates.result[0].message.as_ref().unwrap().chat.id, 42);
        // edited_message не считаем сообщением — None, канал его пропустит.
        assert!(updates.result[1].message.is_none());
    }

    #[test]
    fn channel_html_is_parsed() {
        let html = r##"<div class="tgme_widget_message_text js-widget_message_text">Первый &amp; пост</div>
<div class="tgme_widget_message_text">Второй <a href="#">пост</a></div>"##;
        let posts = parse_channel_html(html, 5);
        assert_eq!(posts.len(), 2);
        assert_eq!(posts[0], "Первый & пост");
        assert_eq!(posts[1], "Второй пост");
        // Лимит соблюдается.
        assert_eq!(parse_channel_html(html, 1).len(), 1);
    }

    #[test]
    fn answer_falls_back_on_empty_and_error() {
        // LLM недоступна — честный текст, а не паника.
        let shared = std::sync::Arc::new(crate::llm::SharedLlmState::new());
        shared.failed.store(true, Ordering::SeqCst);
        let reply = answer(&shared, "привет");
        assert!(!reply.trim().is_empty());
    }
}
