//! Telegram-канал — по логике OpenJarvis: бот на Bot API long-polling,
//! whitelist chat_id, сообщение → действие или ответ модели в тот же чат.
//! Действия — тот же исполнитель, что у голосового канала: команды из
//! commands.toml и системные планы («открой ютуб», таймер). Разговорные
//! вопросы идут в LLM без инструментов. Исполнение команд выключается
//! настройкой `telegram_execute`. Токен и разрешённые чаты — в
//! settings.toml (`telegram_bot_token`, `telegram_chat_ids` — список через
//! запятую). Пустой токен — канал просто не запускается.

use crate::net::telegram_api::{
    Admit, admit, api, can_execute, chat_policy, confirm_pending, confirmation_reply,
    get_updates_query, is_confirmation, remember_seen_channel, remember_seen_chat, send_message,
    settings_token,
};
// Разбор канала и приём контакта нужны только тестам.
#[cfg(test)]
use crate::net::telegram_api::{admit_contact, parse_channel_html};
use serde::Deserialize;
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
    /// Пост канала: приходит, когда бот добавлен в канал.
    channel_post: Option<Message>,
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

/// Один цикл long-poll: ждём апдейты до 25 с, обрабатываем сообщения.
/// true — были апдейты (сразу идём за следующими), false — пауза.
fn poll_once(
    token: &str,
    shared: &crate::llm::SharedLlm,
    audio_tx: &std::sync::mpsc::Sender<crate::audio::speech::AudioMessage>,
    events: &crate::store::events::EventTx,
    llm_cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    llm_history: &std::sync::Arc<std::sync::Mutex<Vec<crate::llm::ChatTurn>>>,
) -> bool {
    let offset = OFFSET.load(Ordering::Relaxed);
    // Список апдейтов кодируется: сырые кавычки в адресе недопустимы, и
    // запрос до Telegram просто не доходит.
    let query = get_updates_query(offset);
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
    // Политика чатов перечитывается каждый опрос: смена списков в
    // настройках действует без перезапуска канала.
    let (allowed, blocked) = chat_policy();
    for update in &updates.result {
        OFFSET.store(update.update_id + 1, Ordering::Relaxed);

        // Пост канала: бот его видит — запоминаем канал и сам пост. Отвечать
        // в канале не надо: там постят люди, а не спрашивают бота.
        if let Some(post) = &update.channel_post {
            let chat_id = post.chat.id;
            let title = post
                .chat
                .title
                .clone()
                .or_else(|| post.chat.username.clone());
            let username = post.chat.username.clone();
            remember_seen_channel(chat_id, title.as_deref(), username.as_deref());
            // Запрещённый канал не виден вообще: его посты не сохраняются.
            if !blocked.contains(&chat_id)
                && let Some(text) = &post.text
            {
                crate::net::telegram_channels::remember_channel_post(
                    chat_id,
                    title.as_deref(),
                    username.as_deref(),
                    text,
                );
            }
            continue;
        }

        let Some(message) = &update.message else {
            continue;
        };
        let chat_id = message.chat.id;
        // Имя контакта — из чата.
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
        // Реестр известных чатов: бот видит, кто пишет, — даже если не
        // отвечает. Из него интерфейс собирает список на выбор.
        remember_seen_chat(
            chat_id,
            chat_name.as_deref(),
            message.chat.username.as_deref(),
        );
        // Whitelist: без разрешённых чатов бот молчит — чужие не обслуживаем.
        // Проверка идёт до запоминания контакта: иначе любой, кто пишет
        // боту, назвался бы «Мамой» и получал бы адресованные ей сообщения.
        let new_contact = match admit(chat_id, &allowed, &blocked, chat_name.as_deref()) {
            Admit::Allowed { new_contact } => new_contact,
            Admit::Blocked => {
                println!("🚫 Telegram: чат {chat_id} в списке запрещённых — бот его не видит");
                continue;
            }
            Admit::Denied => {
                println!("🚫 Telegram: чат {chat_id} не в telegram_chat_ids");
                continue;
            }
        };
        let Some(text) = message.text.clone() else {
            continue;
        };
        // «Да» — подтверждение новых контактов, а не ответ модели.
        if is_confirmation(&text) {
            let confirmed = confirm_pending();
            if !confirmed.is_empty() {
                send_message(token, chat_id, &confirmation_reply(&confirmed));
                continue;
            }
        }
        // Сначала действие (команды, «открой …»), иначе — разговор с моделью.
        let mut reply = if can_execute() {
            act(&text, audio_tx, events, shared, llm_cancel, llm_history)
                .unwrap_or_else(|| answer(shared, &text))
        } else {
            answer(shared, &text)
        };
        // Новое имя не становится адресатом молча — его надо подтвердить.
        if let Some(name) = &new_contact {
            reply.push_str(&format!(
                "\n\nЗапомнил контакт «{name}» — подтверди, что это он: ответь «да»."
            ));
        }
        send_message(token, chat_id, &reply);
    }
    !updates.result.is_empty()
}

/// Ответ на сообщение: разговорный промпт + память + дата. Изолированно,
/// без инструментов — бот не должен трогать рабочий стол по чужому чату.
fn answer(shared: &crate::llm::SharedLlm, text: &str) -> String {
    let name = crate::io::settings::Settings::load(&crate::io::paths::settings_file())
        .map(|s| s.assistant_name)
        .unwrap_or_else(|_| "Джарвис".into());
    let system = format!(
        "Ты {}. {}{}Сегодняшняя дата: {}.\nТы отвечаешь в Telegram: тот же краткий голос, без markdown.",
        name,
        crate::llm::CHAT_SYSTEM_PROMPT,
        crate::core::memory::prompt_for(text),
        crate::core::text::today_russian()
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
    audio_tx: &std::sync::mpsc::Sender<crate::audio::speech::AudioMessage>,
    events: &crate::store::events::EventTx,
    llm: &crate::llm::SharedLlm,
    llm_cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    llm_history: &std::sync::Arc<std::sync::Mutex<Vec<crate::llm::ChatTurn>>>,
) -> Option<String> {
    // Пользовательские команды: тот же исполнитель, что в голосе — звуки
    // подтверждения и действия идут в общий плеер движка.
    let cfg =
        crate::store::commands::CommandsConfig::load(&crate::io::paths::commands_file()).ok()?;
    let err_path = crate::io::paths::resolve_data_path(&cfg.global.reply_error)
        .to_string_lossy()
        .to_string();
    if let Some(cmd) = cfg
        .find_action_command(text)
        .or_else(|| cfg.find_command(text))
    {
        let ok = crate::store::commands::execute_command(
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
    if let Some(call) = crate::core::router::plan_system_command(text) {
        let outcome = crate::tools::execute(call, audio_tx, events);
        return Some(outcome.speech);
    }
    None
}

/// Запустить канал в фоне, если задан токен. Тихий выход — иначе это
/// не ошибка, а «канал не настроен».
pub fn spawn(
    shared: crate::llm::SharedLlm,
    audio_tx: std::sync::mpsc::Sender<crate::audio::speech::AudioMessage>,
    events: crate::store::events::EventTx,
    llm_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    llm_history: std::sync::Arc<std::sync::Mutex<Vec<crate::llm::ChatTurn>>>,
) {
    let token = settings_token();
    if token.trim().is_empty() {
        return;
    }
    let (allowed, _) = chat_policy();
    if allowed.is_empty() {
        // Канал всё равно опрашивается: так реестр известных чатов наполняется,
        // и в настройках появляется список, из которого можно выбрать.
        println!(
            "📨 Telegram-канал запущен (ответов пока нет: telegram_chat_ids пуст) — вижу, кто пишет"
        );
    } else {
        println!(
            "📨 Telegram-канал запущен (чатов в whitelist: {})",
            allowed.len()
        );
    }
    std::thread::Builder::new()
        .name("telegram-channel".into())
        .spawn(move || {
            loop {
                let went_busy = poll_once(
                    &token,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::telegram_api::*;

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
    fn channel_post_is_parsed_as_a_post() {
        let body = r#"{"ok":true,"result":[
            {"update_id":12,"channel_post":{"message_id":5,"chat":{"id":-100123,"title":"Новости","username":"news"},"text":"свежий пост"}}
        ]}"#;
        let updates: Updates = serde_json::from_str(body).unwrap();
        let post = updates.result[0]
            .channel_post
            .as_ref()
            .expect("пост канала");
        assert_eq!(post.chat.id, -100123);
        assert_eq!(post.chat.title.as_deref(), Some("Новости"));
        assert_eq!(post.chat.username.as_deref(), Some("news"));
        assert_eq!(post.text.as_deref(), Some("свежий пост"));
        // Пост канала — не сообщение: отвечать в канале бот не будет.
        assert!(updates.result[0].message.is_none());
    }

    #[test]
    fn a_seen_channel_is_marked_in_the_registry() {
        let mut chats: Vec<SeenChat> = Vec::new();
        remember_seen_channel_in(&mut chats, -100123, Some("Новости"), Some("news"), 100);
        assert_eq!(chats.len(), 1);
        assert!(chats[0].is_channel, "канал помечен в реестре");
        // Обычное сообщение канала не снимает пометку.
        remember_seen_chat_in(&mut chats, -100123, Some("Новости"), Some("news"), 200);
        assert!(chats[0].is_channel);
        // Личный чат каналом не является.
        remember_seen_chat_in(&mut chats, 42, Some("Мама"), Some("mama"), 300);
        assert!(!chats.iter().find(|c| c.chat_id == 42).unwrap().is_channel);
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
    fn contact_from_a_denied_chat_is_not_remembered() {
        let mut contacts: Vec<Contact> = Vec::new();
        let result = admit_contact(&mut contacts, 999, &[42], &[], Some("Мама"));
        assert_eq!(result, Admit::Denied);
        // Чужой чат не должен оставить след: иначе «Мама» уехала бы к нему.
        assert!(contacts.is_empty());
    }

    #[test]
    fn contact_from_an_allowed_chat_is_remembered() {
        let mut contacts: Vec<Contact> = Vec::new();
        let result = admit_contact(&mut contacts, 42, &[42], &[], Some("Мама"));
        assert_eq!(
            result,
            Admit::Allowed {
                new_contact: Some("Мама".into())
            }
        );
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0].name, "Мама");
        assert_eq!(contacts[0].chat_id, 42);
        // Новое имя ждёт подтверждения — молча адресатом оно не станет.
        assert!(!contacts[0].confirmed);
    }

    #[test]
    fn blocked_chat_is_never_served_even_if_allowed() {
        let mut contacts: Vec<Contact> = Vec::new();
        // Запрет сильнее разрешения: чат остался в белом списке, но
        // добавлен в запрещённые — значит его не обслуживают.
        let result = admit_contact(&mut contacts, 42, &[42], &[42], Some("Мама"));
        assert_eq!(result, Admit::Blocked);
        // И контакт не запоминается: запрещённый чат не адресат.
        assert!(contacts.is_empty());
    }

    #[test]
    fn seen_chat_keeps_name_nick_and_time() {
        let mut chats: Vec<SeenChat> = Vec::new();
        remember_seen_chat_in(&mut chats, 42, Some("Мама"), Some("mama"), 100);
        remember_seen_chat_in(&mut chats, 42, Some("Мама Новая"), None, 200);
        assert_eq!(chats.len(), 1);
        // Имя обновилось, ник остался прежним — пустое имя не затирает его.
        assert_eq!(chats[0].name, "Мама Новая");
        assert_eq!(chats[0].username.as_deref(), Some("mama"));
        assert_eq!(chats[0].last_seen, 200);
    }

    #[test]
    fn chat_ids_are_read_from_a_comma_separated_list() {
        assert_eq!(parse_ids("42, -100123  ,77"), vec![42, -100123, 77]);
        // Мусор не превращается в ноль и не ломает разбор.
        assert_eq!(parse_ids("abc, 42"), vec![42]);
        assert!(parse_ids("").is_empty());
    }

    #[test]
    fn get_updates_url_is_a_valid_uri() {
        // Сырые кавычки и скобки в адресе недопустимы: с ними запрос до
        // Telegram не доходит («http: invalid uri character») — и бот молча
        // повторяет его каждые пять секунд.
        let url = api_url("getUpdates", &get_updates_query(0));
        let invalid = ['"', '[', ']', ' ', '{', '}', '<', '>', '\\', '^', '|'];
        assert!(
            !url.chars().any(|c| invalid.contains(&c)),
            "в адресе есть недопустимые символы: {url}"
        );
        // Список апдейтов на месте — и закодирован.
        assert!(
            url.contains("allowed_updates=%5B%22message%22%2C%22channel_post%22%5D"),
            "{url}"
        );
    }

    #[test]
    fn api_request_keeps_the_token_out_of_the_url() {
        let token = "123456:SECRET-TOKEN";
        let url = api_url("sendMessage", "chat_id=42&text=привет");
        assert!(!url.contains(token));
        assert!(!url.contains("SECRET"));
        assert!(url.starts_with("https://api.telegram.org/sendMessage"));
        // Токен живёт в заголовке — там ему и место.
        assert!(auth_header_value(token).contains(token));
    }

    #[test]
    fn ambiguous_names_do_not_resolve_to_an_arbitrary_chat() {
        let contacts = vec![
            Contact {
                name: "Мама".into(),
                chat_id: 42,
                confirmed: true,
            },
            Contact {
                name: "Мама".into(),
                chat_id: 77,
                confirmed: true,
            },
        ];
        // Молча выбирать нельзя — ни один из чатов.
        assert_eq!(contact_chat_id_in(&contacts, "Мама"), None);
        match lookup_in(&contacts, "Мама") {
            Lookup::Ambiguous(variants) => {
                assert_eq!(variants.len(), 2);
                assert!(variants.iter().any(|(_, id)| *id == 42));
                assert!(variants.iter().any(|(_, id)| *id == 77));
            }
            other => panic!("ожидали неоднозначность, получили {other:?}"),
        }
        // Уточнение чатом снимает неоднозначность.
        assert_eq!(contact_chat_id_in(&contacts, "Мама 42"), Some(42));
    }

    #[test]
    fn unconfirmed_name_is_never_a_send_target() {
        let contacts = vec![Contact {
            name: "Мама".into(),
            chat_id: 42,
            confirmed: false,
        }];
        assert_eq!(contact_chat_id_in(&contacts, "Мама"), None);
        assert!(matches!(
            lookup_in(&contacts, "Мама"),
            Lookup::Unconfirmed(_)
        ));
    }

    #[test]
    fn only_exact_confirmation_words_count() {
        assert!(is_confirmation("да"));
        assert!(is_confirmation("Да, это я"));
        assert!(is_confirmation("подтверждаю"));
        assert!(!is_confirmation("да, открой ютуб"));
        assert!(!is_confirmation("привет"));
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
