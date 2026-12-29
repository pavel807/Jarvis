//! Разбор списка моделей облачного провайдера.
//!
//! Тип [`ModelEntry`] и разбор ответа `/models` живут отдельно и от
//! HTTP-клиента (`api_backend`), и от высокоуровневого списка (`api_models`):
//! иначе эти два модуля ссылались бы друг на друга. Здесь нет сети — только
//! чистый разбор JSON, поэтому модуль можно использовать где угодно.

use anyhow::{Context, Result};
use serde_json::Value;

/// Модель из списка провайдера: имя и её тип (чат / эмбеддинги).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelEntry {
    /// Имя модели в том виде, в каком его ждёт провайдер.
    pub id: String,
    /// Тип модели: `chat` — диалоговая, `embedder` — векторы.
    /// Эмбеддинги в списке диалоговых моделей мешают — их убираем.
    pub kind: String,
}

/// Модель годится для диалога.
pub fn is_chat(entry: &ModelEntry) -> bool {
    let kind = entry.kind.as_str();
    if kind.contains("chat") {
        return true;
    }
    if !kind.is_empty() && kind != "model" {
        // Тип есть и он осмысленный — доверяем запретному списку.
        return !NON_CHAT_KINDS.iter().any(|marker| kind.contains(marker));
    }
    // Типа нет вовсе (старые OpenAI-совместимые) или он общий ("model") —
    // смотрим на имя. В больших каталогах (Foundation Models) у всех
    // моделей `object: "model"`, и среди них есть эмбеддинги,
    // переклассификаторы, распознавание и синтез речи.
    let id = entry.id.to_lowercase();
    !NON_CHAT_NAMES.iter().any(|marker| id.contains(marker))
}

/// Признаки «не диалоговых» моделей в типе модели: эмбеддинги,
/// переклассификаторы, картинки, речь, видео, модерация.
const NON_CHAT_KINDS: &[&str] = &[
    "embed", "rerank", "image", "tts", "stt", "speech", "audio", "video", "moder",
];

/// Признаки «не диалоговых» моделей в имени: то же, но по названию —
/// для каталогов без типа модели.
const NON_CHAT_NAMES: &[&str] = &[
    "embed", "rerank", "bge-", "whisper", "asr", "speech", "tts", "ocr", "guard", "moder", "image",
    "video", "audio",
];

/// Семейство (вендор) модели: префикс до «/», иначе буквенная часть до
/// первой цифры. По нему модели одного семейства стоят рядом в списке.
pub fn model_family(id: &str) -> String {
    if let Some((prefix, _)) = id.split_once('/') {
        return prefix.to_lowercase();
    }
    let lower = id.to_lowercase();
    let end = lower
        .char_indices()
        .find(|(_, c)| c.is_ascii_digit())
        .map(|(i, _)| i)
        .unwrap_or(lower.len());
    lower[..end].trim_end_matches(['-', '_', ' ']).to_string()
}

/// Ранг модели для выбора по умолчанию: (поколение, класс).
///
/// Свежее поколение важнее, внутри одного поколения — профессиональный
/// класс: Pro > Max > базовая > Ultra > Lightning/Flash/Lite/Mini. Имя без
/// цифр (yandexgpt-lite) получает поколение 0 и встаёт в конец списка.
pub fn model_rank(id: &str) -> (u32, u32) {
    let lower = id.to_lowercase();
    let generation = first_number(&lower).unwrap_or(0);
    let tier = if lower.contains("pro") {
        4
    } else if lower.contains("max") {
        3
    } else if lower.contains("ultra") || lower.contains("plus") {
        2
    } else if lower.contains("lightning")
        || lower.contains("flash")
        || lower.contains("lite")
        || lower.contains("mini")
        || lower.contains("nano")
    {
        1
    } else {
        3
    };
    (generation, tier)
}

/// Первое число в имени: поколение модели.
fn first_number(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() && !bytes[start].is_ascii_digit() {
        start += 1;
    }
    if start >= bytes.len() {
        return None;
    }
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    text[start..end].parse().ok()
}

/// Разбор ответа `/models`: принимаем и OpenAI-формат
/// (`{"data":[{"id":...}]}`), и `{"models":[...]}` Яндекса.
pub fn parse_models(payload: &str) -> Result<Vec<ModelEntry>> {
    let parsed: Value = serde_json::from_str(payload)
        .map_err(|e| anyhow::anyhow!("странный ответ /models: {e}"))?;
    let list = parsed
        .get("data")
        .or_else(|| parsed.get("models"))
        .and_then(Value::as_array)
        .context("в ответе /models нет списка моделей")?;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let Some(id) = item
            .get("id")
            .or_else(|| item.get("name"))
            .or_else(|| item.get("model"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() {
            continue;
        }
        let kind = item
            .get("type")
            .or_else(|| item.get("object"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        out.push(ModelEntry {
            id: id.to_string(),
            kind,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_format_is_parsed() {
        let payload = r#"{"object":"list","data":[{"id":"gpt-4o-mini","object":"model"}]}"#;
        let models = parse_models(payload).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gpt-4o-mini");
    }

    #[test]
    fn embedders_are_dropped() {
        let payload = r#"{"data":[
            {"id":"GigaChat-3-Pro","type":"chat"},
            {"id":"Embeddings","type":"embedder"}
        ]}"#;
        let models = parse_models(payload).unwrap();
        let chat: Vec<&ModelEntry> = models.iter().filter(|m| is_chat(m)).collect();
        assert_eq!(chat.len(), 1);
        assert_eq!(chat[0].id, "GigaChat-3-Pro");
    }

    #[test]
    fn yandex_models_key_is_understood() {
        let payload = r#"{"models":[{"name":"yandexgpt-lite"},{"name":"yandexgpt-pro"}]}"#;
        let models = parse_models(payload).unwrap();
        assert_eq!(models.len(), 2);
        assert!(models.iter().any(|m| m.id == "yandexgpt-pro"));
    }

    #[test]
    fn broken_payload_is_an_error() {
        assert!(parse_models("не json").is_err());
        assert!(parse_models("{}").is_err());
    }

    #[test]
    fn models_without_type_are_chat() {
        // Старый OpenAI-совместимый провайдер: поля type нет вовсе.
        let no_type = ModelEntry {
            id: "some-model".into(),
            kind: String::new(),
        };
        assert!(is_chat(&no_type));
        // Тип назван неожиданно ("model") — модель живая.
        let odd_type = ModelEntry {
            id: "m".into(),
            kind: "model".into(),
        };
        assert!(is_chat(&odd_type));
    }

    #[test]
    fn non_chat_kinds_are_dropped() {
        for kind in [
            "embedder",
            "embeddings",
            "reranker",
            "image-generation",
            "tts",
        ] {
            let entry = ModelEntry {
                id: "x".into(),
                kind: kind.into(),
            };
            assert!(!is_chat(&entry), "{kind} не должен попасть в диалоговые");
        }
    }

    #[test]
    fn catalog_without_type_is_filtered_by_name() {
        // Большой каталог (Foundation Models): у всех object: "model",
        // поля type нет вовсе.
        let payload = r#"{"data":[
            {"id":"GigaChat/GigaChat-4-708B-A41","object":"model"},
            {"id":"ai-sage/Giga-Embeddings-instruct-3B","object":"model"},
            {"id":"Qwen/Qwen3-Reranker-0.6B","object":"model"},
            {"id":"GigaChat/GigaASR","object":"model"},
            {"id":"openai/gpt-6.1-sol","object":"model"}
        ]}"#;
        let models = parse_models(payload).unwrap();
        let ids: Vec<&str> = models
            .iter()
            .filter(|m| is_chat(m))
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec!["GigaChat/GigaChat-4-708B-A41", "openai/gpt-6.1-sol"]
        );
    }

    #[test]
    fn family_is_vendor_prefix() {
        assert_eq!(model_family("GigaChat/GigaChat-4-708B-A41"), "gigachat");
        assert_eq!(model_family("GigaChat-3-Pro"), "gigachat");
        assert_eq!(model_family("openai/gpt-6.1-sol"), "openai");
    }

    #[test]
    fn rank_prefers_newer_and_stronger() {
        // Свежее поколение важнее класса.
        assert!(model_rank("GigaChat-3-Pro") > model_rank("GigaChat-2-Max"));
        // Внутри одного поколения Pro выше Lightning.
        assert!(model_rank("GigaChat-3-Pro") > model_rank("GigaChat-3-Lightning"));
        // Имя без цифр — в конец списка.
        assert!(model_rank("yandexgpt-lite") < model_rank("GigaChat-2"));
    }
}
