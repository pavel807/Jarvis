//! Канал сообщений: Telegram или «Сообщения» (iMessage/SMS).
//!
//! Листовой модуль: канал знают и разбор запроса, и отправка, и команды —
//! и никто из них не зависит от остальных.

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

    /// Канал по словам речи: «в телеграме», «в мессенджере».
    ///
    /// Слово «сообщение» каналом НЕ является: это объект просьбы
    /// («напиши сообщение Вове»), а не имя сервиса. Иначе любая просьба про
    /// сообщение уходила бы в «Сообщения» мимо Telegram.
    pub fn from_words(text: &str) -> Option<Channel> {
        let lower = text.to_lowercase();
        if lower.contains("телеграм") || lower.contains("telegram") || lower.contains("тг ")
        {
            Some(Channel::Telegram)
        } else if lower.contains("мессендж")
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

    /// Найти канал в фразе и вырезать само упоминание.
    ///
    /// «в телеграме» — это канал, а не часть имени: без вырезания «в»
    /// уезжало в получателя, и сообщение уходило контакту «в».
    pub fn detect(text: &str) -> (Option<Channel>, String) {
        const TELEGRAM: &[&str] = &["телеграм", "telegram", "тг"];
        const MESSAGES: &[&str] = &[
            "мессенджер",
            "imessage",
            "аймес",
            "смс",
            "sms",
            "сообщениях",
        ];
        let words = words_with_pos(text);
        for (index, (_, word)) in words.iter().enumerate() {
            let low = word.to_lowercase();
            if TELEGRAM.iter().any(|k| low.starts_with(k)) {
                return (Some(Channel::Telegram), cut_words(text, &words, index));
            }
            if MESSAGES.iter().any(|k| low.starts_with(k)) {
                return (Some(Channel::Messages), cut_words(text, &words, index));
            }
        }
        (None, text.to_string())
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

/// Слова текста с их позициями в байтах.
pub fn words_with_pos(text: &str) -> Vec<(usize, &str)> {
    let mut out: Vec<(usize, &str)> = Vec::new();
    let mut start = 0usize;
    for (i, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if i > start {
                out.push((start, &text[start..i]));
            }
            start = i + ch.len_utf8();
        }
    }
    if start < text.len() {
        out.push((start, &text[start..]));
    }
    out
}

/// Убрать из текста слово с указанным индексом и предшествующий предлог.
pub fn cut_words(text: &str, words: &[(usize, &str)], index: usize) -> String {
    const PREPOSITIONS: &[&str] = &["в", "во", "через", "по", "на", "из", "к"];
    let mut from = words[index].0;
    let to = words[index].0 + words[index].1.len();
    // Предлог перед названием канала — часть упоминания («в телеграме»).
    if index > 0 {
        let prev = words[index - 1];
        if PREPOSITIONS.contains(&prev.1.to_lowercase().as_str()) {
            from = prev.0;
        }
    }
    let head = text[..from].trim_end();
    let tail = text[to..].trim_start();
    let mut out = String::with_capacity(text.len());
    if !head.is_empty() {
        out.push_str(head);
        out.push(' ');
    }
    out.push_str(tail);
    out
}
