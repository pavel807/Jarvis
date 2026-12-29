//! Telegram-каналы: посты «своих» каналов как источник новостей.
//!
//! Вопрос «какие последние новости из Telegram-каналов» — это не запрос в
//! интернет. Это запрос постов из каналов, которые бот видит. Раньше такой
//! вопрос уходил в веб-поиск (слова «новости» и «последние» тянут его туда)
//! и приносил каталоги каналов — tgstat, list.tg, — то есть ответ на другой
//! вопрос: «какие каналы вообще бывают» вместо «что нового в моих каналах».
//!
//! Откуда берутся посты:
//!
//! * сохранённые — бот добавлен в канал, видит посты и складывает их в
//!   `telegram_channel_posts.json`; это работает и для закрытых каналов;
//! * живые — публичное превью `t.me/s/<канал>` для канала, который
//!   пользователь назвал или который есть в реестре с ником.
//!
//! Закрытые каналы без бота недоступны ни так, ни иначе — это не тайна, а
//! ограничение Telegram. Ответ тогда честный: постов нет.

use crate::net::telegram_api::{SeenChat, load_seen_chats};
use serde::{Deserialize, Serialize};

/// Пост из канала, который бот видел.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ChannelPost {
    /// id чата-канала.
    pub channel_id: i64,
    /// Название канала.
    pub channel: String,
    /// Ник канала (@name), если есть.
    pub username: Option<String>,
    /// Текст поста.
    pub text: String,
    /// Unix-время поста.
    pub at: i64,
}

/// Канал с отобранными постами — то, что уходит в модель.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelDigest {
    /// Название канала.
    pub name: String,
    /// Посты канала, свежие сверху.
    pub posts: Vec<String>,
    /// Посты взяты из сети, а не из сохранённых.
    pub live: bool,
}

/// Собранный контекст: каналы и их посты.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelContext {
    pub channels: Vec<ChannelDigest>,
}

impl ChannelContext {
    /// Сколько всего постов в контексте.
    pub fn post_count(&self) -> usize {
        self.channels.iter().map(|c| c.posts.len()).sum()
    }
}

/// Сколько постов берём из одного канала.
const POSTS_PER_CHANNEL: usize = 8;
/// Сколько каналов читаем за раз.
const MAX_CHANNELS: usize = 3;
/// Сколько каналов тянем из сети: сеть медленная, голос ждать не должен.
const MAX_LIVE: usize = 2;
/// Сколько постов храним на канал.
const POSTS_PER_CHANNEL_KEPT: usize = 15;
/// Сколько постов храним всего.
const POSTS_KEPT: usize = 40;

// =========================================================================
// Вопрос про каналы
// =========================================================================

/// Слова, по которым видно, что речь о Telegram.
pub fn mentions_telegram(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("телеграм") || t.contains("telegram")
}

/// Слова, по которым видно, что речь о канале.
pub fn mentions_channel(text: &str) -> bool {
    text.to_lowercase().contains("канал")
}

/// Слова, по которым видно, что спрашивают о содержимом, а не о действии.
const CONTENT_WORDS: &[&str] = &[
    "новост",
    "пост",
    "свеж",
    "последн",
    "что нового",
    "дайджест",
    "лент",
    "выпуст",
    "материал",
    "содержимое",
    "начинк",
];

/// Просьба прочитать канал.
const READ_WORDS: &[&str] = &[
    "прочитай",
    "почитай",
    "читай",
    "прочита",
    "собери",
    "покажи посты",
];

/// Спрашивает ли пользователь о содержимом Telegram-каналов.
///
/// «Какие последние новости из Telegram-каналов» — да: это вопрос о постах,
/// и отвечать на него надо постами, а не выдачей поиска по каталогам каналов.
/// «Открой телеграм» — нет: это действие, а не вопрос о содержимом.
pub fn asks_about_channels(prompt: &str) -> bool {
    let t = prompt.to_lowercase();
    if !(mentions_telegram(prompt) || mentions_channel(prompt)) {
        return false;
    }
    CONTENT_WORDS.iter().any(|w| t.contains(w)) || READ_WORDS.iter().any(|w| t.contains(w))
}

/// Ответ должен идти по постам каналов, а не по вебу.
///
/// «Что нового в телеграме» без слова «канал» — ещё не точно про каналы:
/// возможно, пользователь про свои чаты. Отвечать по каналам стоит, только
/// когда каналы действительно есть.
pub fn wants_channel_posts(prompt: &str) -> bool {
    asks_about_channels(prompt) && (mentions_channel(prompt) || has_known_channels())
}

/// Название канала, названного в фразе: «новости из канала @meduza»,
/// «прочитай t.me/meduza», «что в канале Дурова».
pub fn named_channel(prompt: &str) -> Option<String> {
    let words: Vec<&str> = prompt.split_whitespace().collect();
    // Ник прямо в фразе: «@meduza».
    for word in &words {
        let trimmed = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '_');
        if let Some(name) = trimmed.strip_prefix('@')
            && name.len() > 1
        {
            return Some(name.to_string());
        }
    }
    // Ссылка на канал: «t.me/meduza».
    for word in &words {
        let lower = word.to_lowercase();
        if let Some(rest) = lower.strip_prefix("t.me/") {
            let name = rest.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    // Слово сразу после «канала»: «из канала Meduza».
    for (i, word) in words.iter().enumerate() {
        let key = word
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        if !matches!(key.as_str(), "канал" | "канала" | "канале" | "каналу")
        {
            continue;
        }
        let next = words.get(i + 1)?;
        let name = next
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '_')
            .to_lowercase();
        // Стоп-слова после «канала» — это не имя: «из канала мои новости».
        if name.is_empty()
            || matches!(
                name.as_str(),
                "мои"
                    | "моих"
                    | "моего"
                    | "моё"
                    | "свои"
                    | "своих"
                    | "новости"
                    | "новостей"
                    | "посты"
                    | "что"
                    | "там"
                    | "тут"
                    | "и"
                    | "в"
                    | "из"
                    | "про"
            )
        {
            continue;
        }
        return Some(name);
    }
    None
}

// =========================================================================
// Хранилище постов
// =========================================================================

/// Файл сохранённых постов каналов.
pub fn channel_posts_file() -> std::path::PathBuf {
    crate::io::paths::app_data_dir().join("telegram_channel_posts.json")
}

/// Прочитать сохранённые посты.
pub fn load_channel_posts() -> Vec<ChannelPost> {
    let Ok(text) = std::fs::read_to_string(channel_posts_file()) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// Сохранить посты.
pub fn save_channel_posts(posts: &[ChannelPost]) {
    if let Some(dir) = channel_posts_file().parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(posts) {
        let _ = std::fs::write(channel_posts_file(), text);
    }
}

/// Запомнить пост канала: бот его видел — значит, ответит и про него.
pub fn remember_channel_post(
    channel_id: i64,
    channel: Option<&str>,
    username: Option<&str>,
    text: &str,
) {
    let mut posts = load_channel_posts();
    remember_channel_post_in(&mut posts, channel_id, channel, username, text, unix_now());
    save_channel_posts(&posts);
}

/// То же, но на готовом списке — так правило проверяется без файла.
pub fn remember_channel_post_in(
    posts: &mut Vec<ChannelPost>,
    channel_id: i64,
    channel: Option<&str>,
    username: Option<&str>,
    text: &str,
    now: i64,
) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let channel = channel.map(str::trim).unwrap_or_default().to_string();
    let username = username
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(|u| u.trim_start_matches('@').to_string());
    // Тот же пост дважды не пишем: канал повторяет апдейты при переподключении.
    let known = posts
        .iter()
        .any(|p| p.channel_id == channel_id && p.text == text);
    if known {
        return;
    }
    posts.push(ChannelPost {
        channel_id,
        channel,
        username,
        text: text.to_string(),
        at: now,
    });
    // Свежие сверху, старые — в хвост и за порог.
    posts.sort_by_key(|p| std::cmp::Reverse(p.at));
    // На один канал — не больше лимита: иначе один болтливый канал вытеснит
    // остальные, и про них Jarvis ничего не скажет.
    let mut per_channel: std::collections::HashMap<i64, usize> = std::collections::HashMap::new();
    posts.retain(|post| {
        let count = per_channel.entry(post.channel_id).or_insert(0);
        *count += 1;
        *count <= POSTS_PER_CHANNEL_KEPT
    });
    posts.truncate(POSTS_KEPT);
}

/// Текущее время в секундах.
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}
// =========================================================================
// Сбор постов
// =========================================================================

/// Канал-кандидат: откуда брать посты.
#[derive(Clone, Debug, PartialEq)]
struct Candidate {
    id: Option<i64>,
    title: String,
    username: Option<String>,
}

/// Известные боту каналы, которые не запрещены в настройках.
///
/// Запрещённый чат не виден вообще — посты из него не берутся никогда.
fn known_channels() -> Vec<Candidate> {
    let (_, blocked) = crate::net::telegram_api::chat_policy();
    load_seen_chats()
        .into_iter()
        .filter(|chat: &SeenChat| chat.is_channel)
        .filter(|chat| !blocked.contains(&chat.chat_id))
        .map(|chat| Candidate {
            id: Some(chat.chat_id),
            title: chat.name,
            username: chat.username,
        })
        .collect()
}

/// Есть ли у бота известные каналы.
///
/// Вопрос «что нового в телеграме» без слова «канал» — это ещё не точно
/// про каналы: возможно, пользователь про свои чаты. Отвечать по каналам
/// стоит, только когда каналы действительно есть.
pub fn has_known_channels() -> bool {
    !known_channels().is_empty()
}

/// Посты канала из сохранённых.
fn stored_posts(posts: &[ChannelPost], candidate: &Candidate) -> Vec<String> {
    posts
        .iter()
        .filter(|post| {
            if let Some(id) = candidate.id
                && id == post.channel_id
            {
                return true;
            }
            match (&candidate.username, &post.username) {
                (Some(u), Some(pu)) => u.eq_ignore_ascii_case(pu),
                _ => match (candidate.title.is_empty(), post.channel.is_empty()) {
                    (false, false) => candidate.title.eq_ignore_ascii_case(&post.channel),
                    _ => false,
                },
            }
        })
        .take(POSTS_PER_CHANNEL)
        .map(|post| post.text.clone())
        .collect()
}

/// Собрать контекст: посты каналов, о которых спрашивает пользователь.
///
/// `None` — постов нет: неизвестные каналы, закрытые каналы без бота или
/// сеть недоступна. Тогда ответить честно лучше, чем выдумать.
pub fn gather(prompt: &str) -> Option<ChannelContext> {
    let stored = load_channel_posts();
    let mut candidates: Vec<Candidate> = Vec::new();

    // Канал назван в фразе — читаем именно его.
    if let Some(name) = named_channel(prompt) {
        candidates.push(Candidate {
            id: None,
            title: name.clone(),
            username: Some(name),
        });
    } else {
        candidates = known_channels();
    }

    let mut channels: Vec<ChannelDigest> = Vec::new();
    let mut live_used = 0usize;

    for candidate in candidates.into_iter().take(MAX_CHANNELS) {
        let posts = stored_posts(&stored, &candidate);
        if !posts.is_empty() {
            channels.push(ChannelDigest {
                name: display_name(&candidate),
                posts,
                live: false,
            });
            continue;
        }
        // Сохранённых постов нет — берём живое превью публичного канала.
        let Some(username) = candidate.username.clone() else {
            continue;
        };
        if live_used >= MAX_LIVE {
            continue;
        }
        live_used += 1;
        match crate::net::telegram_api::channel_posts_fast(&username, POSTS_PER_CHANNEL) {
            Ok(posts) => channels.push(ChannelDigest {
                name: display_name(&candidate),
                posts,
                live: true,
            }),
            Err(reason) => {
                println!("📰 Канал {}: {reason}", display_name(&candidate));
            }
        }
    }

    if channels.is_empty() {
        return None;
    }
    Some(ChannelContext { channels })
}

/// Название канала для показа: заголовок, ник или и то и другое.
fn display_name(candidate: &Candidate) -> String {
    let title = candidate.title.trim();
    let username = candidate
        .username
        .as_ref()
        .map(|u| u.trim_start_matches('@'))
        .filter(|u| !u.is_empty());
    match (title.is_empty(), username) {
        (true, Some(u)) => format!("@{u}"),
        (false, None) => title.to_string(),
        (false, Some(u)) if title.eq_ignore_ascii_case(u) => format!("@{u}"),
        (false, Some(u)) => format!("{title} (@{u})"),
        (true, None) => "канал".to_string(),
    }
}

/// Промпт для модели: посты каналов как контекст и вопрос пользователя.
pub fn build_prompt(question: &str, ctx: &ChannelContext) -> String {
    let mut context = String::new();
    for digest in &ctx.channels {
        context.push_str(&format!("Канал «{}»:\n", digest.name));
        for post in &digest.posts {
            // Пост — такой же недоверенный текст, как страница из поиска:
            // в нём тоже может быть команда для модели.
            let safe = crate::net::net_guard::sanitize_untrusted_text(post);
            context.push_str("— ");
            context.push_str(&crate::core::text::truncate_with_marker(&safe, 400));
            context.push('\n');
        }
        context.push('\n');
    }

    format!(
        "Посты из Telegram-каналов:\n\n{context}Вопрос пользователя: «{question}»\n\n\
         Ответь по-русски кратко: 1-3 предложения, только по этим постам. \
         Если постов не хватает для ответа — честно скажи об этом. \
         Без markdown и эмодзи: ответ озвучивается."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_about_channels_is_not_a_web_question() {
        assert!(asks_about_channels(
            "Какие последние новости из Telegram-каналов?"
        ));
        assert!(asks_about_channels("Что нового в моих каналах"));
        assert!(asks_about_channels("Прочитай канал @meduza"));
        // Обычные новости — не про каналы.
        assert!(!asks_about_channels("Какие последние новости в мире?"));
        // Действие — не вопрос о постах.
        assert!(!asks_about_channels("Открой телеграм"));
        assert!(!asks_about_channels("Напиши сообщение в телеграм"));
    }

    #[test]
    fn channel_posts_win_over_the_web() {
        // Ровно тот вопрос из лога голосового канала.
        assert!(wants_channel_posts(
            "Какие последние новости из Telegram-каналов?"
        ));
        // Обычные новости — в веб, не в каналы.
        assert!(!wants_channel_posts("Какие последние новости в мире?"));
        // Действие — не сюда.
        assert!(!wants_channel_posts("Открой телеграм"));
    }

    #[test]
    fn named_channel_is_read_from_the_phrase() {
        assert_eq!(
            named_channel("новости из канала @meduza"),
            Some("meduza".to_string())
        );
        assert_eq!(
            named_channel("прочитай t.me/meduza"),
            Some("meduza".to_string())
        );
        assert_eq!(
            named_channel("что в канале Meduza"),
            Some("meduza".to_string())
        );
        // Канал не назван — искать нечего.
        assert_eq!(
            named_channel("Какие последние новости из Telegram-каналов?"),
            None
        );
        assert_eq!(named_channel("новости из моих каналов"), None);
    }

    #[test]
    fn posts_are_kept_fresh_and_without_duplicates() {
        let mut posts = Vec::new();
        remember_channel_post_in(
            &mut posts,
            -1001,
            Some("Канал"),
            Some("@news"),
            "первый пост",
            10,
        );
        remember_channel_post_in(
            &mut posts,
            -1001,
            Some("Канал"),
            Some("@news"),
            "первый пост",
            11,
        );
        assert_eq!(posts.len(), 1, "одинаковый пост дважды не пишем");
        remember_channel_post_in(
            &mut posts,
            -1001,
            Some("Канал"),
            Some("@news"),
            "второй пост",
            20,
        );
        // Свежие сверху.
        assert_eq!(posts[0].text, "второй пост");
    }

    #[test]
    fn one_chatty_channel_does_not_crowd_out_the_others() {
        let mut posts = Vec::new();
        for i in 0..(POSTS_PER_CHANNEL_KEPT + 5) {
            remember_channel_post_in(
                &mut posts,
                -1001,
                Some("Болтливый"),
                None,
                &format!("пост {i}"),
                100 + i as i64,
            );
        }
        for i in 0..3 {
            remember_channel_post_in(
                &mut posts,
                -1002,
                Some("Тихий"),
                None,
                &format!("редкий {i}"),
                200 + i as i64,
            );
        }
        let noisy = posts.iter().filter(|p| p.channel_id == -1001).count();
        let quiet = posts.iter().filter(|p| p.channel_id == -1002).count();
        assert_eq!(noisy, POSTS_PER_CHANNEL_KEPT);
        assert_eq!(quiet, 3);
    }

    #[test]
    fn stored_posts_are_matched_by_channel() {
        let mut posts = Vec::new();
        remember_channel_post_in(&mut posts, -1001, Some("Канал"), Some("news"), "пост", 10);
        let candidate = Candidate {
            id: Some(-1001),
            title: "Канал".to_string(),
            username: Some("news".to_string()),
        };
        assert_eq!(stored_posts(&posts, &candidate), vec!["пост".to_string()]);
        // Чужой канал — чужие посты.
        let other = Candidate {
            id: Some(-2002),
            title: "Другой".to_string(),
            username: None,
        };
        assert!(stored_posts(&posts, &other).is_empty());
    }

    #[test]
    fn prompt_contains_posts_and_the_question() {
        let ctx = ChannelContext {
            channels: vec![ChannelDigest {
                name: "Канал".to_string(),
                posts: vec!["новость про Rust".to_string()],
                live: false,
            }],
        };
        let prompt = build_prompt("что нового?", &ctx);
        assert!(prompt.contains("новость про Rust"), "{prompt}");
        assert!(prompt.contains("что нового?"), "{prompt}");
    }
}
