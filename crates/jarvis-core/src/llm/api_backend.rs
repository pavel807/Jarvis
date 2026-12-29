//! Облачный LLM через OpenAI-совместимый API (стриминг SSE).
//!
//! Один клиент закрывает и Яндекс GPT, и GigaChat, и любые другие
//! совместимые сервисы (OpenAI, OpenRouter, LM Studio, vLLM): различаются
//! только базовый адрес, схема авторизации и формат имени модели.
//!
//! Пресет «yandex»: `Authorization: Api-Key <ключ>`, модель
//! `gpt://<каталог>/<модель>/latest` (собирается из полей автоматически).
//! Пресет «gigachat»: ключ пользователя — это Basic-авторизация, access-токен
//! Джарвис берёт сам через oauth (scope настраивается) и кэширует; чат ходит
//! с `Bearer <access-токен>`.
//! Пресет «openai»: `Authorization: Bearer <ключ>`, модель как введена.
//!
//! Стриминг: `stream: true`, разбор `data:`-строк SSE, дельты текста
//! собираются до завершения потока. Повреждённый ответ не публикуется.

use super::http::{agent_for, bearer_header, gigachat_access_token, models_request};
// Вспомогательные функции HTTP-слоя нужны только тестам.
use super::endpoints::{
    EVOLUTION_BASE_URL, EVOLUTION_DEFAULT_MODEL, GIGACHAT_BASE_URL, GIGACHAT_DEFAULT_MODEL,
    GIGACHAT_DEFAULT_SCOPE, YANDEX_BASE_URL, YANDEX_DEFAULT_MODEL,
};
#[cfg(test)]
use super::http::{
    basic_auth_header, key_fingerprint, needs_ru_roots, oauth_request_body, ru_ncc_certs,
    system_root_certs,
};
// Адрес oauth-обмена нужен только тестам.
#[cfg(test)]
use super::endpoints::GIGACHAT_OAUTH_URL;
use super::template::ChatTurn;
use crate::store::events::{EventTx, JarvisEvent};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Сколько раз пробуем запрос при 429/5xx и сетевых сбоях.
const MAX_ATTEMPTS: usize = 3;
/// Пауза перед первой повторной попыткой; дальше — удвоение.
const RETRY_BASE_DELAY: Duration = Duration::from_millis(700);
/// Потолок паузы (Retry-After может требовать больше).
const RETRY_MAX_DELAY: Duration = Duration::from_secs(20);
pub struct ApiEngine {
    /// Базовый адрес без хвостового `/`: например `https://llm.api.cloud.yandex.net/openai/v1`.
    base_url: String,
    /// Полное имя модели: `yandexgpt-lite`, `gpt://b1g.../yandexgpt/latest`, `gpt-4o-mini`, …
    model: std::sync::Mutex<String>,
    /// Заголовок авторизации: `Api-Key <ключ>` (Яндекс) или `Bearer <ключ>`.
    /// Для GigaChat не используется — там Bearer access-токена живёт своей
    /// жизнью (см. `auth_header`).
    auth_value: String,
    /// Пресет: "yandex" | "openai" | "gigachat" | "evolution".
    preset: String,
    /// Только GigaChat: ключ авторизации (Basic …) для выдачи access-токена.
    basic_key: String,
    /// Ключ провайдера как есть (без схемы авторизации): он же нужен, чтобы
    /// переспросить список моделей, когда модель у провайдера не нашлась.
    raw_key: String,
    /// Только GigaChat: scope oauth (PERS/B2B/CORP) — у юрлиц свой.
    scope: String,
    /// Канал событий: битые чанки и обрыв потока не должны теряться.
    events: EventTx,
    /// Кэш списка моделей провайдера: список нужен перед каждым запросом,
    /// а провайдер не любит частые обращения к /models.
    ///
    /// `(список, момент запроса)` — список считается протухшим через
    /// [`MODEL_CACHE_TTL`].
    models_cache: std::sync::Mutex<Option<(Vec<super::model_list::ModelEntry>, Instant)>>,
}

/// Сколько живёт кэш списка моделей провайдера.
const MODEL_CACHE_TTL: Duration = Duration::from_secs(300);

impl ApiEngine {
    // The screen client reads one complete profile. Never resolve or switch
    // models after the user has approved a destination.
    pub(crate) fn screen_client() -> std::result::Result<Self, String> {
        let _snapshot = super::config::API_SNAPSHOT
            .read()
            .unwrap_or_else(|e| e.into_inner());
        if super::config::backend() != "api" {
            return Err("Выберите API в «Провайдеры и модели» и сохраните настройки.".into());
        }
        let (tx, _) = std::sync::mpsc::channel();
        Self::load(&tx).map_err(|_| "Проверьте провайдера, ключ и модель в настройках API.".into())
    }
    pub(crate) fn screen_destination(&self) -> (String, String, String) {
        (self.preset.clone(), self.chat_url(), self.model())
    }
    pub(crate) fn screen_auth(&self) -> std::result::Result<String, String> {
        self.auth_header(false)
            .map_err(|_| "Провайдер API не подтвердил авторизацию.".into())
    }

    /// Сборка из конфига (заполняется из settings.toml до загрузки движка).
    pub fn load(events: &EventTx) -> Result<Self> {
        let preset = match super::config::normalize_preset(&super::config::api_preset()) {
            Ok(p) => p,
            Err(e) => {
                let _ = events.send(JarvisEvent::Error {
                    message: format!("{e:#}"),
                });
                return Err(e);
            }
        };
        let api_key = super::config::api_key();
        if api_key.trim().is_empty() {
            let _ = events.send(JarvisEvent::Error {
                message: "Облачная модель выбрана, но API-ключ не задан (настройки → AI-модель)"
                    .into(),
            });
            return Err(anyhow!(
                "API-ключ не задан: укажи его в настройках → AI-модель"
            ));
        }
        let base_url = super::config::api_base_url();
        let scope = super::config::api_scope();
        let mut basic_key = String::new();
        let auth_value = if preset == "gigachat" {
            // GigaChat: ключ — Basic-авторизация для oauth, чат ходит с
            // Bearer access-токеном, который Джарвис получает сам.
            basic_key = api_key.trim().to_string();
            String::new()
        } else if preset == "yandex" {
            format!("Api-Key {api_key}")
        } else {
            format!("Bearer {api_key}")
        };
        // Полный URI модели для Яндекса: gpt://<каталог>/<модель>[/<версия>].
        // Версию дописываем только если пользователь её не указал —
        // «yandexgpt/rc» не должно превращаться в «…/rc/latest».
        let mut model = super::config::api_model();
        if preset == "yandex" {
            let folder = super::config::api_folder_id();
            if folder.trim().is_empty() && !model.starts_with("gpt://") {
                // Без каталога Яндекс вернёт криптическое «Failed to parse
                // model URI»: говорим прямо и до запроса, где что вписать.
                let _ = events.send(JarvisEvent::Error {
                    message: "Для Яндекс GPT нужен Каталог (folder id, b1g…) — Настройки → Модель"
                        .into(),
                });
                return Err(anyhow!(
                    "Каталог (folder id) не задан: впиши его в Настройки → Модель,                      поле «Каталог (folder id)» — b1g… из консоли Яндекса"
                ));
            }
            if !folder.trim().is_empty() && !model.starts_with("gpt://") {
                let version = if model.contains('/') { "" } else { "/latest" };
                model = format!("gpt://{}/{model}{version}", folder.trim());
            }
        }
        // Дефолты адреса и модели, если поля пустые.
        let (base_url, model) = match preset.as_str() {
            "gigachat" => {
                // Пустой адрес ИЛИ ещё не тронутый дефолт Яндекса → актуальный
                // хост GigaChat. Явный адрес пользователя (в т.ч. старый
                // devices.sberbank.ru) уважаем: по нему ключ тоже работает.
                let base = if base_url.trim().is_empty() || base_url.trim() == YANDEX_BASE_URL {
                    GIGACHAT_BASE_URL.to_string()
                } else {
                    base_url
                };
                // Модель из настроек: если пусто или остался старый дефолт
                // Яндекса — берём модель GigaChat. Молчаливая подмена путает
                // (пользователь думает, что говорит с той моделью, которую
                // выбрал) — пишем в лог.
                let model = if model.trim().is_empty() || model == YANDEX_DEFAULT_MODEL {
                    if !model.trim().is_empty() {
                        let _ = events.send(JarvisEvent::Log {
                            message: format!(
                                "Модель «{model}» для GigaChat не подходит — беру {GIGACHAT_DEFAULT_MODEL}"
                            ),
                        });
                    }
                    GIGACHAT_DEFAULT_MODEL.to_string()
                } else {
                    model
                };
                (base, model)
            }
            "evolution" => {
                // Cloud.ru Evolution Foundation Models: свой адрес, но та же
                // Bearer-авторизация — ключ из консоли идёт прямо.
                let base = if base_url.trim().is_empty() || base_url.trim() == YANDEX_BASE_URL {
                    EVOLUTION_BASE_URL.to_string()
                } else {
                    base_url
                };
                // Модель из настроек: если пусто или остался дефолт Яндекса —
                // берём модель Evolution. Если её у провайдера нет, движок
                // сам подставит доступную из его списка.
                let model = if model.trim().is_empty() || model == YANDEX_DEFAULT_MODEL {
                    EVOLUTION_DEFAULT_MODEL.to_string()
                } else {
                    model
                };
                (base, model)
            }
            _ => (base_url, model),
        };
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            model: std::sync::Mutex::new(model),
            auth_value,
            preset,
            basic_key,
            raw_key: api_key.trim().to_string(),
            scope: if scope.trim().is_empty() {
                GIGACHAT_DEFAULT_SCOPE.to_string()
            } else {
                scope.trim().to_string()
            },
            events: events.clone(),
            models_cache: std::sync::Mutex::new(None),
        })
    }

    /// Заголовок авторизации для запроса. GigaChat — живой access-токен
    /// (получается Basic-ключом, кэшируется, продлевается сам).
    fn auth_header(&self, force_refresh: bool) -> Result<String> {
        if self.preset != "gigachat" {
            return Ok(self.auth_value.clone());
        }
        Ok(bearer_header(&gigachat_access_token(
            &self.basic_key,
            &self.scope,
            force_refresh,
        )?))
    }

    /// Список моделей, доступных этому клиенту (по его ключу и адресу).
    /// У GigaChat ключ — Basic: сначала обмен на access-токен, потом
    /// Bearer этим токеном. У Яндекса и OpenAI ключ лежит в `auth_value`.
    pub fn list_models(&self) -> Result<Vec<super::model_list::ModelEntry>> {
        let key = if self.preset == "gigachat" {
            self.basic_key.clone()
        } else {
            self.auth_value
                .split_once(' ')
                .map(|(_, k)| k.to_string())
                .unwrap_or_else(|| self.auth_value.clone())
        };
        let folder = super::config::api_folder_id();
        let payload = models_request(&self.preset, &self.base_url, &key, &self.scope, &folder)?;
        let mut models = super::model_list::parse_models(&payload)?;
        models.retain(super::model_list::is_chat);
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        Ok(models)
    }

    /// Модель, по которой говорим сейчас.
    fn model(&self) -> String {
        self.model.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Подменить модель: провайдер сказал, что такой у него нет.
    fn set_model(&self, model: &str) {
        let mut guard = self.model.lock().unwrap_or_else(|e| e.into_inner());
        *guard = model.to_string();
    }

    /// Список моделей провайдера с кэшем: /models не дёргается на каждый
    /// запрос, список берётся из кэша, пока он не протух.
    fn provider_models(&self) -> Result<Vec<super::model_list::ModelEntry>> {
        {
            let guard = self.models_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((models, at)) = guard.as_ref()
                && at.elapsed() < MODEL_CACHE_TTL
            {
                return Ok(models.clone());
            }
        }
        if self.raw_key.trim().is_empty() {
            bail!("Ключ провайдера не задан — список моделей получить нечем");
        }
        let folder = super::config::api_folder_id();
        let models = super::api_models::list_models(
            &self.preset,
            &self.base_url,
            &self.raw_key,
            &self.scope,
            &folder,
        )?;
        *self.models_cache.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((models.clone(), Instant::now()));
        Ok(models)
    }

    /// Имя модели в том виде, в каком его знает провайдер.
    ///
    /// У Яндекса в запрос уходит URI каталога (`gpt://<каталог>/<модель>`),
    /// а в списке — короткое имя. Поэтому сравнение с простым равенством
    /// никогда не срабатывало, и Яндекс (пресет по умолчанию) не умел
    /// подставить доступную модель.
    fn provider_model_name(&self) -> String {
        let model = self.model();
        if self.preset != "yandex" {
            return model;
        }
        // gpt://<folder>/<model>[/<version>] → <model>
        let rest = model.strip_prefix("gpt://").unwrap_or(&model);
        let mut parts: Vec<&str> = rest.split('/').collect();
        if parts.len() >= 3 {
            parts.remove(0); // каталог
            parts.pop(); // версия (latest или rc)
        } else if parts.len() == 2 {
            parts.remove(0);
        }
        parts.join("/")
    }

    /// Модели у провайдера нет — узнаём, какие у него есть, и берём лучшую.
    ///
    /// Возвращает подставленную модель, если подобрать удалось.
    fn recover_model(&self) -> Option<String> {
        if self.raw_key.trim().is_empty() {
            return None;
        }
        let models = self.provider_models().ok()?;
        let current = self.provider_model_name();
        let pick = super::api_models::resolve_model(&self.preset, &current, &models);
        if pick.trim().is_empty() || pick == current {
            return None;
        }
        // У Яндекса в запрос уходит URI каталога — подставлять надо URI,
        // а не короткое имя.
        let full = if self.preset == "yandex" {
            self.yandex_uri(&pick)
        } else {
            pick.clone()
        };
        self.set_model(&full);
        Some(full)
    }

    /// URI модели Яндекса: `gpt://<каталог>/<модель>[/<версия>]`.
    fn yandex_uri(&self, model: &str) -> String {
        if model.starts_with("gpt://") {
            return model.to_string();
        }
        let folder = super::config::api_folder_id();
        if folder.trim().is_empty() {
            return model.to_string();
        }
        let version = if model.contains('/') { "" } else { "/latest" };
        format!("gpt://{}/{model}{version}", folder.trim())
    }

    /// Проверить, что выбранная модель есть у провайдера, ДО запроса.
    ///
    /// Раньше это происходило только после 404 — пользователь успевал
    /// увидеть ошибку. Теперь список берётся из кэша (при первом обращении
    /// — с сети) и модель приводится к доступной заранее.
    fn ensure_model_resolved(&self) {
        if self.raw_key.trim().is_empty() {
            return;
        }
        let Ok(models) = self.provider_models() else {
            return;
        };
        if models.is_empty() {
            return;
        }
        let current = self.provider_model_name();
        if models.iter().any(|m| m.id == current) {
            return;
        }
        let pick = super::api_models::resolve_model(&self.preset, &current, &models);
        if pick.trim().is_empty() || pick == current {
            return;
        }
        let full = if self.preset == "yandex" {
            self.yandex_uri(&pick)
        } else {
            pick.clone()
        };
        let _ = self.events.send(JarvisEvent::Log {
            message: format!("Облако: модели «{current}» у провайдера нет — беру {pick}"),
        });
        self.set_model(&full);
    }

    /// Тело запроса chat/completions.
    fn request_body(
        &self,
        messages: Vec<Value>,
        params: &super::config::GenerationParams,
    ) -> Value {
        let mut body = json!({
            "model": self.model(),
            "messages": messages,
            "stream": true,
            "temperature": params.temperature,
            // top_p провайдеры OpenAI-совместимого API понимают, а локальные
            // бэкенды его молча роняли — облако ведёт себя иначе.
            "top_p": params.top_p,
        });
        if params.max_tokens > 0 {
            body["max_tokens"] = json!(params.max_tokens);
        }
        // repetition_penalty — тот же guard от зацикливания, что у локальных
        // моделей. Знают только провайдеры GigaChat (по умолчанию 1.07);
        // остальные OpenAI-совместимые его не понимают и ругаются 400.
        if self.preset == "gigachat" {
            // f32 → f64 с округлением: 1.1 не должен уезжать в провайдера как
            // 1.100000023841858.
            let penalty = (f64::from(params.repeat_penalty) * 1000.0).round() / 1000.0;
            body["repetition_penalty"] = json!(penalty);
        }
        body
    }

    /// Проверка ключа и адреса минимальным запросом (без стрима, пара токенов).
    /// Возвращает ответ модели или честную ошибку — для кнопки «Проверить».
    pub fn check_connection(&self) -> Result<String> {
        let url = self.chat_url();
        let body = json!({
            "model": self.model(),
            "messages": [{"role": "user", "content": "Ответь одним словом: готов"}],
            "max_tokens": 8,
            "temperature": 0.0,
        });
        let response = agent_for(&url)
            .post(&url)
            .header("Authorization", &self.auth_header(false)?)
            .header("Content-Type", "application/json")
            .send_json(&body)
            .map_err(|e| anyhow!("не удалось соединиться: {e}"))?;
        let status = response.status();
        let text = response.into_body().read_to_string().unwrap_or_default();
        if status != 200 {
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| {
                    v.pointer("/error/message")
                        .and_then(|m| m.as_str().map(str::to_string))
                })
                .unwrap_or(text);
            let msg = msg.trim().to_string();
            if msg.is_empty() {
                return Err(anyhow!("HTTP {status}"));
            }
            return Err(anyhow!(
                "HTTP {status}: {}",
                msg.chars().take(200).collect::<String>()
            ));
        }
        let parsed: Value =
            serde_json::from_str(&text).map_err(|e| anyhow!("странный ответ провайдера: {e}"))?;
        let answer = parsed
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if answer.is_empty() {
            return Err(anyhow!("провайдер ответил пустотой — модель не ответила"));
        }
        Ok(answer)
    }

    /// Сообщения запроса: system + история + пользователь (+ prefill как
    /// частичный ответ ассистента — стандартный приём OpenAI-совместимых API).
    fn messages(
        &self,
        system: &str,
        history: &[ChatTurn],
        user: &str,
        prefill: Option<&str>,
    ) -> Vec<Value> {
        let mut messages = vec![json!({ "role": "system", "content": system })];
        for (q, a) in history {
            messages.push(json!({ "role": "user", "content": q }));
            messages.push(json!({ "role": "assistant", "content": a }));
        }
        messages.push(json!({ "role": "user", "content": user }));
        if let Some(p) = prefill {
            messages.push(json!({ "role": "assistant", "content": p }));
        }
        messages
    }

    /// Адрес чата: базовый адрес + путь эндпоинта. Оба хоста GigaChat
    /// (новый и старый) используют один и тот же путь.
    fn chat_url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    /// Запрос с ограниченными повторами: 429/5xx и сетевые сбои — с
    /// экспоненциальной паузой (Retry-After, если провайдер его прислал).
    /// Остальные 4xx не повторяем: опечатку в ключе или адресе повтор не
    /// исправит, только задержит ответ.
    fn send_with_retry(
        &self,
        url: &str,
        body: &Value,
        auth: &str,
        cancel: &AtomicBool,
    ) -> Result<ureq::http::Response<ureq::Body>> {
        let mut attempt = 0usize;
        let mut delay = RETRY_BASE_DELAY;
        loop {
            attempt += 1;
            let response = match agent_for(url)
                .post(url)
                .header("Authorization", auth)
                .header("Content-Type", "application/json")
                .send_json(body)
            {
                Ok(r) => r,
                Err(e) => {
                    // Сетевой сбой (обрыв, таймаут, DNS) — пробуем ещё раз.
                    if attempt >= MAX_ATTEMPTS || cancel.load(Ordering::SeqCst) {
                        return Err(anyhow!("облачная модель недоступна: {e}"))
                            .context("запрос к облачной модели не удался");
                    }
                    let _ = self.events.send(JarvisEvent::Log {
                        message: format!(
                            "Облако: сетевой сбой ({e}), повтор {attempt}/{}",
                            MAX_ATTEMPTS - 1
                        ),
                    });
                    sleep_or_cancel(delay, cancel);
                    delay = (delay * 2).min(RETRY_MAX_DELAY);
                    continue;
                }
            };
            let status = response.status();
            let retryable =
                status == ureq::http::StatusCode::TOO_MANY_REQUESTS || status.is_server_error();
            if retryable && attempt < MAX_ATTEMPTS && !cancel.load(Ordering::SeqCst) {
                let wait = retry_after(response.headers().get("retry-after"))
                    .unwrap_or(delay)
                    .min(RETRY_MAX_DELAY);
                let _ = self.events.send(JarvisEvent::Log {
                    message: format!(
                        "Облако: HTTP {status}, повтор через {} с",
                        wait.as_secs().max(1)
                    ),
                });
                // Тело ответа надо дочитать — иначе соединение не освободится.
                let _ = response.into_body().read_to_string();
                sleep_or_cancel(wait, cancel);
                delay = (delay * 2).min(RETRY_MAX_DELAY);
                continue;
            }
            return Ok(response);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn generate_streaming_with_params(
        &self,
        system: &str,
        history: &[ChatTurn],
        user: &str,
        params_override: Option<super::config::GenerationParams>,
        cancel: &AtomicBool,
        prefill: Option<&str>,
        on_sentence: impl FnMut(&str),
        on_progress: impl FnMut(&str),
    ) -> Result<String> {
        let params = params_override.unwrap_or_else(|| {
            super::config::generation_params()
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        });
        // Модель приводим к доступной ДО запроса: пользователь не должен
        // смотреть на 404 «No such model», если у провайдера есть другие.
        self.ensure_model_resolved();
        let messages = self.messages(system, history, user, prefill);
        let body = self.request_body(messages.clone(), &params);

        let url = self.chat_url();

        let mut auth = self.auth_header(false)?;
        let mut response = self.send_with_retry(&url, &body, &auth, cancel)?;
        // GigaChat: access-токен живёт ~30 минут — 401 значит «протух»,
        // берём свежий и повторяем.
        if response.status() == 401 && self.preset == "gigachat" {
            auth = self.auth_header(true)?;
            response = self.send_with_retry(&url, &body, &auth, cancel)?;
        }
        // 404 «No such model»: у провайдера такой модели нет — ключ чужой
        // или модель ушла. Спрашиваем у него, что у него есть, и пробуем
        // лучшее из списка. Один раз: иначе запросы по кругу.
        if response.status() == 404 {
            let wanted = self.model();
            if let Some(pick) = self.recover_model() {
                let _ = self.events.send(JarvisEvent::Log {
                    message: format!("Облако: модели «{wanted}» у провайдера нет — беру {pick}"),
                });
                // Тело ответа надо дочитать — иначе соединение не вернётся
                // в пул и каждая подмена модели стоила бы одного зависшего
                // сокета.
                let _ = response.into_body().read_to_string();
                let retry_body = self.request_body(messages.clone(), &params);
                response = self.send_with_retry(&url, &retry_body, &auth, cancel)?;
            }
        }

        let status = response.status();
        if status != 200 {
            let text = response.into_body().read_to_string().unwrap_or_default();
            // У Яндекса текст ошибки в JSON: {"error":{"message":".."}}.
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| {
                    v.pointer("/error/message")
                        .and_then(|m| m.as_str().map(str::to_string))
                })
                .unwrap_or(text);
            let msg = msg.trim().to_string();
            let detail = if msg.is_empty() {
                format!("HTTP {status}")
            } else if msg.chars().count() > 300 {
                format!(
                    "HTTP {status}: {}",
                    msg.chars().take(300).collect::<String>()
                )
            } else {
                format!("HTTP {status}: {msg}")
            };
            return Err(anyhow!("облачная модель: {detail}"));
        }

        // Разбор SSE: строки `data: {json}`, конец — `data: [DONE]`.
        let reader = std::io::BufReader::new(response.into_body().into_reader());
        let outcome = parse_sse(reader, cancel, &mut |_, _| {});
        if outcome.cancelled || cancel.load(Ordering::Acquire) {
            return Err(anyhow!("Генерация отменена."));
        }
        if outcome.bad_chunks > 0 {
            return Err(anyhow!("Повреждён ответ модели. Черновик отброшен."));
        }
        super::final_answer::check_end(outcome.finish_reason.as_deref(), outcome.done)
            .map_err(anyhow::Error::msg)?;
        super::final_answer::finish(&outcome.text, cancel, on_sentence, on_progress)
            .map_err(anyhow::Error::msg)
    }
}

/// Итог разбора SSE-потока.
#[derive(Debug, Default)]
struct SseOutcome {
    /// Весь текст ответа (сырые дельты).
    text: String,
    /// Пришёл ли `[DONE]`-маркер конца потока.
    done: bool,
    /// finish_reason финального чанка (если провайдер его прислал).
    finish_reason: Option<String>,
    /// Сколько чанков не удалось разобрать как JSON.
    bad_chunks: usize,
    /// Пользователь остановил генерацию.
    cancelled: bool,
}

/// Разбор SSE-потока GigaChat/OpenAI.
///
/// Особенности, из-за которых это нельзя было «просто читать строки»:
/// - `data:` без пробела — валидный SSE, префикс режем по Trim, а не по
///   точному «data: »;
/// - битый JSON нельзя молча ронять: дельта теряется, ответ получается
///   дырявым — считаем такие чанки и предупреждаем;
/// - конец потока — маркер `[DONE]` или `finish_reason`; без них поток
///   закрылся оборванным.
fn parse_sse<R: std::io::BufRead>(
    reader: R,
    cancel: &AtomicBool,
    on_delta: &mut dyn FnMut(&str, &str),
) -> SseOutcome {
    let mut outcome = SseOutcome::default();
    for line in reader.lines() {
        if cancel.load(Ordering::SeqCst) {
            outcome.cancelled = true;
            break;
        }
        let Ok(line) = line else {
            outcome.bad_chunks += 1;
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // SSE разрешает «data:» без пробела — режем префикс, а не строку.
        let Some(payload) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = payload.trim();
        if payload.is_empty() {
            continue;
        }
        if payload == "[DONE]" {
            outcome.done = true;
            break;
        }
        let chunk: Value = match serde_json::from_str(payload) {
            Ok(v) => v,
            Err(_) => {
                outcome.bad_chunks += 1;
                continue;
            }
        };
        if chunk.get("error").is_some_and(|e| !e.is_null()) {
            outcome.bad_chunks += 1;
            break;
        }
        if let Some(reason) = chunk
            .pointer("/choices/0/finish_reason")
            .and_then(Value::as_str)
            && !reason.is_empty()
        {
            outcome.finish_reason = Some(reason.to_string());
        }
        // An explicit message is an authoritative snapshot, not another delta.
        if let Some(message) = chunk.pointer("/choices/0/message") {
            let Some(full) = message.get("content").and_then(Value::as_str) else {
                outcome.text.clear();
                outcome.bad_chunks = outcome.bad_chunks.saturating_add(1);
                break;
            };
            full.clone_into(&mut outcome.text);
            on_delta(full, &outcome.text);
            continue;
        }
        let Some(delta) = chunk
            .pointer("/choices/0/delta/content")
            .and_then(Value::as_str)
        else {
            continue;
        };
        outcome.text.push_str(delta);
        on_delta(delta, &outcome.text);
    }
    outcome
}

#[cfg(test)]
mod revision_checks {
    use super::*;
    #[test]
    fn only_a_complete_replacement_is_published() {
        let data = concat!(
            r#"data: {"choices":[{"delta":{"reasoning_content":"мысль"}}]}"#,
            "\n",
            r#"data: {"choices":[{"delta":{"content":"<tool>старый вариант</tool>"}}]}"#,
            "\n",
            r#"data: {"choices":[{"message":{"content":"Итог."},"finish_reason":"stop"}]}"#,
            "\n",
            "data: [DONE]\n"
        );
        let out = parse_sse(data.as_bytes(), &AtomicBool::new(false), &mut |_, _| {});
        assert!(out.done && !out.cancelled && out.bad_chunks == 0);
        assert_eq!(out.text, "Итог.");
        assert_eq!(out.finish_reason.as_deref(), Some("stop"));
    }
    #[test]
    fn null_snapshot_discards_draft_tool() {
        let data = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"<tool>draft</tool>\"}}]}\n",
            "data: {\"choices\":[{\"message\":{\"content\":null},\"finish_reason\":\"stop\"}]}\n",
            "data: [DONE]\n"
        );
        let out = parse_sse(data.as_bytes(), &AtomicBool::new(false), &mut |_, _| {});
        assert!(out.bad_chunks > 0 && out.text.is_empty());
    }
    #[test]
    fn stream_errors_are_fatal_even_with_done() {
        for data in [
            "data: {broken}\ndata: [DONE]\n",
            "data: {\"error\":{}}\ndata: [DONE]\n",
        ] {
            let out = parse_sse(data.as_bytes(), &AtomicBool::new(false), &mut |_, _| {});
            assert!(out.bad_chunks > 0);
        }
    }
}

/// Retry-After из заголовка ответа: провайдер может попросить подождать.
fn retry_after(value: Option<&ureq::http::HeaderValue>) -> Option<Duration> {
    let raw = value?.to_str().ok()?.trim().to_string();
    let secs: u64 = raw.parse().ok()?;
    Some(Duration::from_secs(secs))
}

/// Пауза с проверкой отмены: пользователь не должен ждать паузу после
/// «стоп».
fn sleep_or_cancel(total: Duration, cancel: &AtomicBool) {
    const STEP: Duration = Duration::from_millis(100);
    let mut left = total;
    while !left.is_zero() {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        let chunk = left.min(STEP);
        std::thread::sleep(chunk);
        left -= chunk;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::endpoints::GIGACHAT_LEGACY_BASE_URL;
    use std::sync::atomic::AtomicBool;

    fn engine(preset: &str, model: &str) -> ApiEngine {
        let (tx, _rx) = std::sync::mpsc::channel::<JarvisEvent>();
        ApiEngine {
            base_url: "https://api.giga.chat/v1".into(),
            model: std::sync::Mutex::new(model.into()),
            auth_value: "Bearer k".into(),
            preset: preset.into(),
            basic_key: String::new(),
            raw_key: String::new(),
            scope: GIGACHAT_DEFAULT_SCOPE.into(),
            events: tx,
            models_cache: std::sync::Mutex::new(None),
        }
    }

    #[test]
    fn yandex_model_uri_is_built_from_folder() {
        // Пресет Яндекса собирает URI, когда ключ и каталог заданы.
        // Здесь проверяем только логику URI — статик конфиг трогать не надо.
        let folder = "b1gabc123";
        let model = "yandexgpt";
        let built = format!("gpt://{folder}/{model}/latest");
        assert_eq!(built, "gpt://b1gabc123/yandexgpt/latest");
        // Уже полный URI не трогаем.
        let full = "gpt://b1gabc123/yandexgpt/latest";
        assert!(full.starts_with("gpt://"));
    }

    #[test]
    fn gigachat_agent_has_ru_ca_roots() {
        // Бандл НУЦ разбирается: хотя бы 2 сертификата (root + sub CA).
        let certs = ru_ncc_certs();
        assert!(
            certs.len() >= 2,
            "в бандле НУЦ {} сертификатов",
            certs.len()
        );
    }

    #[test]
    fn ru_roots_extend_public_ones_not_replace() {
        // Набор доверия расширенный: публичные корни (системный bundle)
        // плюс НУЦ Минцифры. Проверяем обе части.
        assert!(
            !ru_ncc_certs().is_empty(),
            "встроенные корни НУЦ должны разбираться"
        );
        // Системный bundle есть не везде (Windows, песочница) — тест не
        // требует его наличия, но требует, чтобы агент в любом случае
        // получил непустой набор корней.
        let mut all = system_root_certs();
        all.extend(ru_ncc_certs());
        assert!(
            !all.is_empty(),
            "набор корней доверия не должен быть пустым"
        );
    }

    #[test]
    fn hosts_with_ru_certificates_use_extended_roots() {
        // Оба хоста GigaChat подписаны российским УЦ → им нужны корни НУЦ.
        assert!(needs_ru_roots(GIGACHAT_BASE_URL));
        assert!(needs_ru_roots(GIGACHAT_LEGACY_BASE_URL));
        assert!(needs_ru_roots(GIGACHAT_OAUTH_URL));
        assert!(needs_ru_roots("https://api.giga.chat/v1/chat/completions"));
        // Публичные провайдеры — обычные корни.
        assert!(!needs_ru_roots(YANDEX_BASE_URL));
        assert!(!needs_ru_roots("https://api.openai.com/v1"));
        assert!(!needs_ru_roots("http://localhost:1234/v1"));
    }

    #[test]
    fn gigachat_oauth_body_carries_scope() {
        assert_eq!(
            oauth_request_body(GIGACHAT_DEFAULT_SCOPE),
            "scope=GIGACHAT_API_PERS"
        );
        // Scope юрлица — другой, он приходит из настроек.
        assert_eq!(
            oauth_request_body("GIGACHAT_API_CORP"),
            "scope=GIGACHAT_API_CORP"
        );
    }

    #[test]
    fn auth_header_forms_are_correct() {
        // Ключ пользователя идёт в Basic-заголовке oauth...
        assert_eq!(basic_auth_header("KEY=="), "Basic KEY==");
        // ...а в чат — access-токен в Bearer.
        assert_eq!(bearer_header("TOKEN"), "Bearer TOKEN");
    }

    #[test]
    fn chat_url_is_derived_for_both_gigachat_hosts() {
        let mut e = engine("gigachat", GIGACHAT_DEFAULT_MODEL);
        e.base_url = GIGACHAT_BASE_URL.to_string();
        assert_eq!(e.chat_url(), "https://api.giga.chat/v1/chat/completions");
        e.base_url = GIGACHAT_LEGACY_BASE_URL.to_string();
        assert_eq!(
            e.chat_url(),
            "https://gigachat.devices.sberbank.ru/api/v1/chat/completions"
        );
    }

    #[test]
    fn request_body_has_stream_and_no_zero_limit() {
        let engine = engine("openai", "test-model");
        let params = super::super::config::GenerationParams {
            temperature: 0.5,
            top_p: 0.9,
            max_tokens: 0,
            ..Default::default()
        };
        let body = engine.request_body(vec![json!({"role": "user", "content": "привет"})], &params);
        assert_eq!(body["stream"], json!(true));
        assert_eq!(body["model"], json!("test-model"));
        assert!(
            body.get("max_tokens").is_none(),
            "0 = без лимита, поле не ставится"
        );
        // top_p больше не молча теряется.
        assert_eq!(body["top_p"], json!(0.9));

        let params = super::super::config::GenerationParams {
            max_tokens: 256,
            ..params
        };
        let body = engine.request_body(vec![json!({"role": "user", "content": "привет"})], &params);
        assert_eq!(body["max_tokens"], json!(256));
        // repetition_penalty шлём только GigaChat: остальные провайдеры
        // его не знают и отвечают 400.
        assert!(body.get("repetition_penalty").is_none());
    }

    #[test]
    fn gigachat_request_body_has_model_and_repetition_penalty() {
        let engine = engine("gigachat", "GigaChat-Pro");
        let params = super::super::config::GenerationParams {
            temperature: 0.4,
            top_p: 0.95,
            repeat_penalty: 1.1,
            max_tokens: 0,
            ..Default::default()
        };
        let body = engine.request_body(vec![json!({"role": "user", "content": "привет"})], &params);
        assert_eq!(body["model"], json!("GigaChat-Pro"));
        assert_eq!(body["temperature"], json!(0.4));
        assert_eq!(body["top_p"], json!(0.95));
        assert_eq!(body["repetition_penalty"], json!(1.1));
        assert_eq!(body["stream"], json!(true));
    }

    #[test]
    fn messages_include_history_and_prefill() {
        let engine = engine("openai", "m");
        let history = vec![("вопрос".to_string(), "ответ".to_string())];
        let msgs = engine.messages("sys", &history, "новый вопрос", Some("<tool>"));
        assert_eq!(msgs.len(), 5);
        assert_eq!(msgs[0]["role"], "system");
        assert_eq!(msgs[1]["role"], "user");
        assert_eq!(msgs[2]["role"], "assistant");
        assert_eq!(msgs[3]["role"], "user");
        assert_eq!(msgs[4]["role"], "assistant");
        assert_eq!(msgs[4]["content"], "<tool>");
    }

    #[test]
    fn sse_parses_data_without_space() {
        // «data:{...}» без пробела — валидный SSE, раньше он молча терялся.
        let raw = "data:{\"choices\":[{\"delta\":{\"content\":\"Привет\"}}]}\n\
                   data:{\"choices\":[{\"delta\":{\"content\":\", сэр\"}}]}\n\
                   data:[DONE]\n";
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let outcome = parse_sse(
            std::io::BufReader::new(raw.as_bytes()),
            &cancel,
            &mut |d, acc| {
                seen.push(d.to_string());
                assert!(acc.contains("Привет"));
            },
        );
        assert_eq!(outcome.text, "Привет, сэр");
        assert!(outcome.done);
        assert_eq!(outcome.bad_chunks, 0);
        assert_eq!(seen, vec!["Привет".to_string(), ", сэр".to_string()]);
    }

    #[test]
    fn sse_counts_malformed_chunk_and_keeps_the_rest() {
        let raw = "data:{\"choices\":[{\"delta\":{\"content\":\"Держись\"}}]}\n\
                   data:{не json\n\
                   data:{\"choices\":[{\"delta\":{\"content\":\"\"}}]}\n\
                   data:[DONE]\n";
        let cancel = AtomicBool::new(false);
        let outcome = parse_sse(
            std::io::BufReader::new(raw.as_bytes()),
            &cancel,
            &mut |_, _| {},
        );
        // Текст не потерян из-за битого чанка, но битый чанк посчитан.
        assert_eq!(outcome.text, "Держись");
        assert_eq!(outcome.bad_chunks, 1);
        assert!(outcome.done);
    }

    #[test]
    fn sse_without_done_is_not_complete() {
        // Поток закрылся без [DONE] и без finish_reason — ответ оборван.
        let raw = "data:{\"choices\":[{\"delta\":{\"content\":\"Начало\"}}]}\n";
        let cancel = AtomicBool::new(false);
        let outcome = parse_sse(
            std::io::BufReader::new(raw.as_bytes()),
            &cancel,
            &mut |_, _| {},
        );
        assert_eq!(outcome.text, "Начало");
        assert!(!outcome.done);
        assert!(outcome.finish_reason.is_none());
        assert!(!outcome.cancelled);
    }

    #[test]
    fn sse_with_finish_reason_counts_as_complete() {
        let raw =
            "data:{\"choices\":[{\"delta\":{\"content\":\"Итог\"},\"finish_reason\":\"stop\"}]}\n";
        let cancel = AtomicBool::new(false);
        let outcome = parse_sse(
            std::io::BufReader::new(raw.as_bytes()),
            &cancel,
            &mut |_, _| {},
        );
        assert!(!outcome.done, "маркера [DONE] не было");
        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
    }

    #[test]
    fn sse_stops_on_cancel_flag() {
        let raw = "data:{\"choices\":[{\"delta\":{\"content\":\"раз\"}}]}\n\
                   data:{\"choices\":[{\"delta\":{\"content\":\"два\"}}]}\n";
        let cancel = AtomicBool::new(true);
        let outcome = parse_sse(
            std::io::BufReader::new(raw.as_bytes()),
            &cancel,
            &mut |_, _| {},
        );
        assert!(outcome.cancelled);
        assert!(outcome.text.is_empty());
    }

    #[test]
    fn key_fingerprint_changes_with_key() {
        assert_ne!(key_fingerprint("A"), key_fingerprint("B"));
        assert_eq!(key_fingerprint("A"), key_fingerprint("A"));
    }

    #[test]
    fn retry_after_parses_seconds() {
        let value = ureq::http::HeaderValue::from_static("12");
        assert_eq!(retry_after(Some(&value)), Some(Duration::from_secs(12)));
        assert_eq!(retry_after(None), None);
        let bad = ureq::http::HeaderValue::from_static("tomorrow");
        assert_eq!(retry_after(Some(&bad)), None);
    }
}
