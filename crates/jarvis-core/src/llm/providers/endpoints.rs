//! Адреса и значения по умолчанию облачных провайдеров.
//!
//! Константы живут отдельно от `api_backend` (клиент) и `config` (настройки):
//! и клиент, и настройки берут один и тот же дефолт, но не зависят друг от
//! друга. Раньше дефолты лежали в клиенте, и конфиг ссылался на него — это
//! замыкало модули в цикл.

/// Базовый адрес Яндекс GPT (OpenAI-совместимый эндпоинт).
/// Именно `/v1`, а не `/openai/v1` — тот путь даёт HTTP 404 от шлюза Яндекса.
pub const YANDEX_BASE_URL: &str = "https://llm.api.cloud.yandex.net/v1";
/// Модель Яндекса по умолчанию (легче и быстрее старшей).
pub const YANDEX_DEFAULT_MODEL: &str = "yandexgpt-lite";

/// Cloud.ru Evolution Foundation Models: OpenAI-совместимый эндпоинт.
/// Ключ из консоли Foundation Models идёт прямо как Bearer — обмен токеном
/// не нужен, в отличие от GigaChat.
pub const EVOLUTION_BASE_URL: &str = "https://foundation-models.api.cloud.ru/v1";
/// Модель по умолчанию. Имена в каталоге Evolution — в формате
/// «поставщик/модель». Если такой модели у провайдера нет, движок сам
/// подставит доступную из списка.
pub const EVOLUTION_DEFAULT_MODEL: &str = "GigaChat/GigaChat-3-Pro";

/// GigaChat: актуальный хост. Сбер выводит из обращения домен
/// `gigachat.devices.sberbank.ru`, новый — `api.giga.chat`.
pub const GIGACHAT_BASE_URL: &str = "https://api.giga.chat/v1";
/// Старый хост GigaChat: ключ пользователя по нему тоже работает, поэтому
/// адрес из старых настроек продолжает работать.
pub const GIGACHAT_LEGACY_BASE_URL: &str = "https://gigachat.devices.sberbank.ru/api/v1";
/// Выдача access-токена: домен не менялся вместе с чат-хостом.
pub const GIGACHAT_OAUTH_URL: &str = "https://ngw.devices.sberbank.ru:9443/api/v2/oauth";
pub const GIGACHAT_DEFAULT_MODEL: &str = "GigaChat-2"; // Имя "GigaChat" провайдер больше не принимает (404 "No such model");
/// Scope по умолчанию — физическое лицо. У юрлиц свой (GIGACHAT_API_B2B /
/// GIGACHAT_API_CORP), поэтому scope вынесен в настройки.
pub const GIGACHAT_DEFAULT_SCOPE: &str = "GIGACHAT_API_PERS";
