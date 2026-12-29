//! Настройки локального LLM: имя модели, параметры генерации, бэкенд и
//! параметры облачного провайдера.
//!
//! Локальная модель одна — Qwen3.5-0.8B (`models/qwen3.5-0.8b/`, веса в
//! safetensors). Рантайм **не делает сетевых запросов**: если файлов нет —
//! честная ошибка с подсказкой, где их взять.

use anyhow::Result;

/// Параметры генерации.
///
/// `repeat_penalty = 1.1` и `repeat_window = 64` — **обязательное**
/// требование против зацикливания: меньшие значения (или `1.0`)
/// приводят к повторам на коротких ответах.
///
/// `max_tokens = 0` — **без искусственного лимита**: генерация идёт до
/// естественного конца (EOS), закрытого tool-JSON, сработавшего фильтра
/// зацикливания, отмены или конца контекста модели. Обрыв по счётчику
/// посередине давал ложное «не могу» на длинный ответ или команду.
/// Ненулевое значение — страховочный кап по желанию пользователя
/// (`llm_max_tokens` в settings.toml).
#[derive(Debug, Clone)]
pub struct GenerationParams {
    pub temperature: f64,
    pub top_p: f64,
    pub repeat_penalty: f32,
    pub repeat_window: usize,
    pub max_tokens: usize,
}

impl Default for GenerationParams {
    fn default() -> Self {
        Self {
            temperature: 0.5,
            top_p: 0.95,
            repeat_penalty: 1.1,
            repeat_window: 64,
            max_tokens: 0, // 0 — без искусственного лимита, до конца контекста
        }
    }
}

static GENERATION_PARAMS: std::sync::OnceLock<std::sync::RwLock<GenerationParams>> =
    std::sync::OnceLock::new();

/// Каталог модели LLM внутри `models/` (обновляется из `settings.toml`
/// до старта загрузчика).
static MODEL_NAME: std::sync::OnceLock<std::sync::RwLock<String>> = std::sync::OnceLock::new();

/// Бэкенд LLM: "burn" (своя реализация на burn 0.22) или "uzu" (движок
/// Mirai: Metal на macOS, Vulkan/CPU на Windows и Linux). Обновляется из
/// `settings.toml` до старта загрузчика.
static BACKEND: std::sync::OnceLock<std::sync::RwLock<String>> = std::sync::OnceLock::new();

fn default_backend() -> String {
    if cfg!(target_os = "macos") {
        "uzu".to_string()
    } else {
        "burn".to_string()
    }
}

/// Активный бэкенд LLM: по умолчанию uzu на macOS, burn на остальных ОС.
pub fn backend() -> String {
    BACKEND
        .get_or_init(|| std::sync::RwLock::new(default_backend()))
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Локальный бэкенд этой платформы: uzu на macOS, burn на остальных.
/// Нужен, чтобы вернуть облаку локальные веса одним действием.
pub fn local_backend() -> &'static str {
    if cfg!(target_os = "macos") {
        "uzu"
    } else {
        "burn"
    }
}

/// Задать бэкенд (вызывается из `Settings::apply`).
pub fn set_backend(name: &str) {
    let value = match name {
        // "candle" — старый алиас: те же веса, тот же движок, только имя
        // рантайма в настройках осталось от прошлой версии.
        "candle" => "burn".to_string(),
        "uzu" | "burn" | "api" => name.to_string(),
        other => {
            eprintln!(
                "⚠️ Неизвестный llm_backend «{other}» — использую {default}",
                default = default_backend()
            );
            default_backend()
        }
    };
    let mut b = BACKEND
        .get_or_init(|| std::sync::RwLock::new(default_backend()))
        .write()
        .unwrap_or_else(|e| e.into_inner());
    *b = value;
}

// --- Облачная модель (OpenAI-совместимый API) ---

/// Параметры облачного провайдера: пресет, адрес, ключ, модель, каталог.
/// Заполняются из settings.toml до старта загрузчика LLM.
pub(super) static API_SNAPSHOT: std::sync::RwLock<()> = std::sync::RwLock::new(());
static API_PRESET: std::sync::OnceLock<std::sync::RwLock<String>> = std::sync::OnceLock::new();
static API_BASE_URL: std::sync::OnceLock<std::sync::RwLock<String>> = std::sync::OnceLock::new();
static API_KEY: std::sync::OnceLock<std::sync::RwLock<String>> = std::sync::OnceLock::new();
static API_MODEL: std::sync::OnceLock<std::sync::RwLock<String>> = std::sync::OnceLock::new();
static API_FOLDER_ID: std::sync::OnceLock<std::sync::RwLock<String>> = std::sync::OnceLock::new();
static API_SCOPE: std::sync::OnceLock<std::sync::RwLock<String>> = std::sync::OnceLock::new();

/// Пресеты облачного провайдера, которые понимает движок.
pub const API_PRESETS: [&str; 4] = ["yandex", "gigachat", "evolution", "openai"];

/// Нормализация пресета: пробелы и регистр не должны ломать выбор, а
/// неизвестный пресет — молча уводить запросы в чужой API.
pub fn normalize_preset(preset: &str) -> Result<String> {
    let normalized = preset.trim().to_lowercase();
    if API_PRESETS.contains(&normalized.as_str()) {
        Ok(normalized)
    } else {
        anyhow::bail!(
            "Неизвестный пресет облака «{preset}» — доступны: yandex|gigachat|evolution|openai"
        )
    }
}

fn api_lock(
    slot: &'static std::sync::OnceLock<std::sync::RwLock<String>>,
    default: &str,
) -> &'static std::sync::RwLock<String> {
    slot.get_or_init(|| std::sync::RwLock::new(default.to_string()))
}

/// Параметры облачного провайдера: пресет ("yandex" | "openai").
pub fn api_preset() -> String {
    api_lock(&API_PRESET, "yandex")
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Базовый адрес OpenAI-совместимого API.
pub fn api_base_url() -> String {
    api_lock(&API_BASE_URL, crate::llm::endpoints::YANDEX_BASE_URL)
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// API-ключ облачного провайдера.
pub fn api_key() -> String {
    api_lock(&API_KEY, "")
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Имя модели у провайдера.
pub fn api_model() -> String {
    api_lock(&API_MODEL, crate::llm::endpoints::YANDEX_DEFAULT_MODEL)
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Идентификатор каталога (только Яндекс).
pub fn api_folder_id() -> String {
    api_lock(&API_FOLDER_ID, "")
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Scope GigaChat (только пресет gigachat): тип доступа. Физлицу — PERS,
/// юрлицу — B2B/CORP, поэтому scope живёт в настройках, а не в коде.
pub fn api_scope() -> String {
    api_lock(&API_SCOPE, crate::llm::endpoints::GIGACHAT_DEFAULT_SCOPE)
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Задать параметры облачного провайдера (вызывается из `Settings::apply`).
/// Пресет проверяется: опечатка в настройках раньше тихо уводила запросы
/// в чужой API (с чужой схемой авторизации).
pub fn set_api_config(
    preset: &str,
    base_url: &str,
    key: &str,
    model: &str,
    folder_id: &str,
    scope: &str,
) -> Result<()> {
    let preset = normalize_preset(preset)?;
    let _snapshot = API_SNAPSHOT.write().unwrap_or_else(|e| e.into_inner());
    *api_lock(&API_PRESET, "")
        .write()
        .unwrap_or_else(|e| e.into_inner()) = preset;
    *api_lock(&API_BASE_URL, "")
        .write()
        .unwrap_or_else(|e| e.into_inner()) = base_url.to_string();
    *api_lock(&API_KEY, "")
        .write()
        .unwrap_or_else(|e| e.into_inner()) = key.to_string();
    *api_lock(&API_MODEL, "")
        .write()
        .unwrap_or_else(|e| e.into_inner()) = model.to_string();
    *api_lock(&API_FOLDER_ID, "")
        .write()
        .unwrap_or_else(|e| e.into_inner()) = folder_id.to_string();
    *api_lock(&API_SCOPE, crate::llm::endpoints::GIGACHAT_DEFAULT_SCOPE)
        .write()
        .unwrap_or_else(|e| e.into_inner()) = scope.trim().to_string();
    Ok(())
}

/// Каталог модели LLM: по умолчанию Qwen3.5-0.8B.
pub fn model_name() -> String {
    MODEL_NAME
        .get_or_init(|| std::sync::RwLock::new("qwen3.5-0.8b".to_string()))
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Задать каталог модели (вызывается из `Settings::apply`).
pub fn set_model_name(name: &str) {
    let mut n = MODEL_NAME
        .get_or_init(|| std::sync::RwLock::new("qwen3.5-0.8b".to_string()))
        .write()
        .unwrap_or_else(|e| e.into_inner());
    *n = name.to_string();
}

/// Текущие параметры генерации (обновляются из `settings.toml`).
pub fn generation_params() -> &'static std::sync::RwLock<GenerationParams> {
    GENERATION_PARAMS.get_or_init(|| std::sync::RwLock::new(GenerationParams::default()))
}

/// Обновляет параметры генерации LLM.
pub fn update_generation_params(params: GenerationParams) {
    let mut p = generation_params()
        .write()
        .unwrap_or_else(|e| e.into_inner());
    *p = params;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_defaults_are_cycle_safe() {
        let p = GenerationParams::default();
        assert!(p.repeat_penalty >= 1.1, "мало penalty — будут циклы");
        assert!(p.repeat_window >= 64);
        // Без искусственного лимита: длинные ответы и команды досказываются
        // до конца, стоп — EOS и фильтр зацикливания, а не обрыв по счёту.
        assert_eq!(p.max_tokens, 0);
    }

    #[test]
    fn preset_is_normalized_and_validated() {
        assert_eq!(normalize_preset(" GigaChat ").unwrap(), "gigachat");
        assert_eq!(normalize_preset("YANDEX").unwrap(), "yandex");
        assert_eq!(normalize_preset("openai").unwrap(), "openai");
        assert_eq!(normalize_preset(" Evolution ").unwrap(), "evolution");
        // Неизвестный пресет — с явным списком доступных.
        let err = normalize_preset("gpt4").unwrap_err().to_string();
        assert!(err.contains("yandex|gigachat|evolution|openai"), "{err}");
    }
}
