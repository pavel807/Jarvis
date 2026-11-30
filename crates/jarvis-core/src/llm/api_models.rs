//! Список моделей облачного провайдера: что реально доступно по ключу.
//!
//! Все три облака умеют отдать список через OpenAI-совместимый `GET /models`,
//! но авторизация у каждого своя:
//!
//! - **GigaChat**: пользовательский ключ — это Basic-авторизация. Сначала
//!   обменяем его на access-токен (oauth, scope из настроек), потом идём в
//!   `/models` с `Bearer <access-токен>`.
//! - **Яндекс**: `Authorization: Api-Key <ключ>`.
//! - **OpenAI-совместимые**: `Authorization: Bearer <ключ>`.
//!
//! Список нужен не для красоты: пользователь выбирает модель из того, что
//! провайдер действительно отдаёт. Модель, которой у провайдера нет, в
//! запросе `model` приводит к ошибке 404 — и пользователь не понимает,
//! что именно не так.

use super::api_backend::models_request;
use super::endpoints::{EVOLUTION_BASE_URL, GIGACHAT_BASE_URL, YANDEX_BASE_URL};
use anyhow::{Result, bail};

pub use super::model_list::{ModelEntry, is_chat, model_family, model_rank, parse_models};

/// Модели, доступные по текущим настройкам провайдера.
///
/// Пресет, адрес и ключ берутся из настроек (глобальный конфиг `llm::config`),
/// чтобы список и движок говорили с одним и тем же облаком.
pub fn list_configured_models() -> Result<Vec<ModelEntry>> {
    let preset = super::config::api_preset();
    let base_url = super::config::api_base_url();
    let key = super::config::api_key();
    let scope = super::config::api_scope();
    let folder = super::config::api_folder_id();
    list_models(&preset, &base_url, &key, &scope, &folder)
}

/// Список моделей для конкретного пресета и ключа.
pub fn list_models(
    preset: &str,
    base_url: &str,
    key: &str,
    scope: &str,
    folder_id: &str,
) -> Result<Vec<ModelEntry>> {
    let preset = super::config::normalize_preset(preset).unwrap_or_else(|_| "yandex".to_string());
    if key.trim().is_empty() {
        bail!("Ключ провайдера не задан — список моделей получить нечем");
    }
    let base = if base_url.trim().is_empty() {
        match preset.as_str() {
            "gigachat" => GIGACHAT_BASE_URL,
            "evolution" => EVOLUTION_BASE_URL,
            _ => YANDEX_BASE_URL,
        }
    } else {
        base_url.trim()
    };
    let payload = models_request(&preset, base, key.trim(), scope, folder_id)?;
    let mut models = parse_models(&payload)?;
    models.retain(is_chat);
    // Одинаковые имена — один раз: провайдер иногда отдаёт модель дважды.
    let mut unique: Vec<ModelEntry> = Vec::with_capacity(models.len());
    for m in models {
        if !unique.iter().any(|u| u.id == m.id) {
            unique.push(m);
        }
    }
    models = unique;
    sort_for_choice(&mut models);
    Ok(models)
}

/// Имя модели по умолчанию для пресета — первая в списке (после сортировки
/// это лучшая из доступных), иначе штатный дефолт.
pub fn default_model_for(preset: &str, models: &[ModelEntry]) -> String {
    match preset {
        "gigachat" => models
            .first()
            .map(|m| m.id.clone())
            .unwrap_or_else(|| super::endpoints::GIGACHAT_DEFAULT_MODEL.to_string()),
        "yandex" => models
            .first()
            .map(|m| m.id.clone())
            .unwrap_or_else(|| super::endpoints::YANDEX_DEFAULT_MODEL.to_string()),
        "evolution" => models
            .first()
            .map(|m| m.id.clone())
            .unwrap_or_else(|| crate::llm::endpoints::EVOLUTION_DEFAULT_MODEL.to_string()),
        _ => models.first().map(|m| m.id.clone()).unwrap_or_default(),
    }
}

/// Порядок списка моделей для выбора: сначала семейства в том порядке, в
/// каком их отдал провайдер (его собственная модель — первой), внутри
/// семейства — по «качеству»: свежее поколение и профессиональный класс
/// выше. Сортировка устойчивая: при равном ранге порядок провайдера
/// остаётся.
pub fn sort_for_choice(models: &mut [ModelEntry]) {
    let mut families: Vec<String> = Vec::new();
    for m in models.iter() {
        let family = model_family(&m.id);
        if !families.contains(&family) {
            families.push(family);
        }
    }
    let family_rank = |id: &str| -> usize {
        families
            .iter()
            .position(|f| f == &model_family(id))
            .unwrap_or(usize::MAX)
    };
    models.sort_by(|a, b| {
        let (ga, ta) = model_rank(&a.id);
        let (gb, tb) = model_rank(&b.id);
        family_rank(&a.id)
            .cmp(&family_rank(&b.id))
            .then(gb.cmp(&ga))
            .then(tb.cmp(&ta))
    });
}

/// Модель для работы: сохранённая, если провайдер её отдаёт, иначе лучшая
/// из его списка.
///
/// Так приложение работает с любым ключом: модель, которой у провайдера нет,
/// в запросе даёт «No such model», и пользователь не понимает, что не так.
/// Здесь такая модель молча заменяется доступной.
pub fn resolve_model(preset: &str, configured: &str, models: &[ModelEntry]) -> String {
    let configured = configured.trim();
    if !configured.is_empty() && models.iter().any(|m| m.id == configured) {
        return configured.to_string();
    }
    default_model_for(preset, models)
}

/// То же, но для списка имён: интерфейс оперирует строками.
pub fn resolve_model_name(preset: &str, configured: &str, models: &[String]) -> String {
    let configured = configured.trim();
    if !configured.is_empty() && models.iter().any(|m| m == configured) {
        return configured.to_string();
    }
    match preset {
        "gigachat" => models
            .first()
            .cloned()
            .unwrap_or_else(|| super::endpoints::GIGACHAT_DEFAULT_MODEL.to_string()),
        "yandex" => models
            .first()
            .cloned()
            .unwrap_or_else(|| super::endpoints::YANDEX_DEFAULT_MODEL.to_string()),
        "evolution" => models
            .first()
            .cloned()
            .unwrap_or_else(|| crate::llm::endpoints::EVOLUTION_DEFAULT_MODEL.to_string()),
        _ => models.first().cloned().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_order_keeps_its_own_family_first() {
        // Каталог отдают в том порядке, в котором провайдер считает нужным:
        // его собственная модель — первой. Семейства сохраняют этот
        // порядок, а внутри семейства модели идут по «качеству».
        let mut models = vec![
            ModelEntry {
                id: "GigaChat/GigaChat-4-708B-A41".into(),
                kind: "model".into(),
            },
            ModelEntry {
                id: "openai/gpt-6.1-sol".into(),
                kind: "model".into(),
            },
            ModelEntry {
                id: "GigaChat/GigaChat-3-Pro".into(),
                kind: "model".into(),
            },
        ];
        sort_for_choice(&mut models);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids[0], "GigaChat/GigaChat-4-708B-A41");
        assert_eq!(ids[1], "GigaChat/GigaChat-3-Pro");
        assert_eq!(ids[2], "openai/gpt-6.1-sol");
    }

    #[test]
    fn saved_model_is_kept_and_unknown_is_replaced() {
        let models = vec![
            ModelEntry {
                id: "GigaChat-3-Pro".into(),
                kind: "chat".into(),
            },
            ModelEntry {
                id: "GigaChat-2".into(),
                kind: "chat".into(),
            },
        ];
        assert_eq!(
            resolve_model("gigachat", "GigaChat-2", &models),
            "GigaChat-2"
        );
        assert_eq!(
            resolve_model("gigachat", "GigaChat-Такой-Нет", &models),
            "GigaChat-3-Pro"
        );
    }

    #[test]
    fn evolution_preset_has_its_own_default_model() {
        // У Cloud.ru Evolution свой адрес и своя модель по умолчанию — как у
        // Яндекса и GigaChat.
        assert_eq!(
            default_model_for("evolution", &[]),
            crate::llm::endpoints::EVOLUTION_DEFAULT_MODEL
        );
        assert_eq!(
            resolve_model_name("evolution", "", &[]),
            crate::llm::endpoints::EVOLUTION_DEFAULT_MODEL
        );
    }

    #[test]
    fn empty_key_is_rejected() {
        let err = list_models("gigachat", "", "  ", "GIGACHAT_API_PERS", "").unwrap_err();
        assert!(err.to_string().contains("Ключ"), "{err}");
    }
}
