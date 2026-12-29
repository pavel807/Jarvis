//! Opt-in screen access for the configured HTTPS chat API. Store the exact
//! destination, not the credential. Each request rechecks the saved binding.
//! No fallback host, provider discovery, model substitution or tool execution.
use crate::llm::api_backend::ApiEngine;
use serde_json::{Value, json};
use std::{
    io::Read,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
type Reply<T> = Result<T, String>;
pub(super) const REBIND: &str =
    "Провайдер или модель изменились. Заново разрешите доступ к окну в Dive.";
const OFF: &str = "Облачный просмотр остановлен.";
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct CloudAccess {
    preset: String,
    url: String,
    model: String,
    pub(super) text_only: bool,
    #[serde(default)]
    pub(super) background: bool,
}
fn host(url: &str) -> Reply<String> {
    let problem = "Для экрана нужен HTTPS-адрес API без пароля и параметров.";
    let uri = url.parse::<ureq::http::Uri>().map_err(|_| problem)?;
    let authority = uri.authority().ok_or(problem)?.as_str();
    if uri.scheme_str() != Some("https")
        || uri.query().is_some()
        || url.contains(['#', '\\', '?'])
        || authority.contains(['@', '%'])
        || uri.host().is_none_or(str::is_empty)
        || url.len() > 512
        || url.chars().any(char::is_whitespace)
    {
        return Err(problem.into());
    }
    Ok(authority.to_owned())
}
impl CloudAccess {
    /// Restrict an existing grant without changing its destination.
    pub fn text_only_grant(&self) -> Self {
        Self {
            text_only: true,
            ..self.clone()
        }
    }
    /// Change only the consent for periodic requests, preserving the data limit.
    pub fn with_background(&self, enabled: bool) -> Self {
        Self {
            background: enabled,
            ..self.clone()
        }
    }
    pub fn allows_images(&self) -> bool {
        !self.text_only
    }
    pub fn background_enabled(&self) -> bool {
        self.background
    }
    /// Read the current connection without making a network request.
    pub fn configured() -> Reply<Self> {
        Self::load().map(|(_, target)| target)
    }
    fn load() -> Reply<(ApiEngine, Self)> {
        let engine = ApiEngine::screen_client()?;
        let (preset, url, model) = engine.screen_destination();
        host(&url)?;
        if model.trim().is_empty() || model.len() > 256 || model.chars().any(char::is_control) {
            return Err("Выберите модель у провайдера API и сохраните настройки.".into());
        }
        Ok((
            engine,
            Self {
                text_only: preset == "gigachat",
                preset,
                url,
                model,
                background: false,
            },
        ))
    }
    pub fn label(&self) -> String {
        format!(
            "{} · {}",
            host(&self.url).unwrap_or_else(|_| "Проверьте адрес".into()),
            self.model
        )
    }
    pub fn provider(&self) -> String {
        host(&self.url).unwrap_or_else(|_| "API".into())
    }
    pub fn same_target(&self, b: &Self) -> bool {
        self.preset == b.preset && self.url == b.url && self.model == b.model
    }
    fn engine(&self) -> Reply<ApiEngine> {
        let (client, current) = Self::load()?;
        if !self.same_target(&current) {
            return Err(REBIND.into());
        }
        Ok(client)
    }
    pub(super) fn validate(&self) -> Reply<()> {
        self.engine().map(drop)
    }
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Purpose {
    Dialog,
    Background,
    Action,
}
#[derive(Clone)]
pub(super) struct Access {
    pub config: CloudAccess,
    pub off: Arc<AtomicBool>,
}
impl Access {
    pub fn active(&self) -> bool {
        !self.off.load(Ordering::Acquire)
    }
    fn check(&self, stop: &AtomicBool) -> Reply<()> {
        if !self.active() || stop.load(Ordering::Acquire) {
            return Err(OFF.into());
        }
        Ok(())
    }
    pub fn request(
        &self,
        sys: &str,
        context: &str,
        png: Option<String>,
        purpose: Purpose,
        stop: &AtomicBool,
    ) -> Reply<String> {
        self.check(stop)?;
        let body = payload(&self.config, sys, context, png, purpose)?;
        let engine = self.config.engine()?;
        self.check(stop)?;
        let auth = engine.screen_auth()?;
        let bytes = serde_json::to_vec(&body).map_err(|_| "Не удалось подготовить запрос.")?;
        drop(body);
        let url = &self.config.url;
        let req = crate::llm::http::agent_for(url)
            .post(url)
            .config()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(45)))
            .build()
            .header("Content-Type", "application/json")
            .header("Authorization", auth.as_str());
        // Authentication can block. Check consent again immediately before send.
        self.config.validate()?;
        self.check(stop)?;
        let response = req.send(bytes.as_slice()).map_err(
            |_| "Не удалось связаться с выбранным API. Проверьте подключение и HTTPS-адрес.",
        )?;
        self.check(stop)?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(http_problem(status));
        }
        let content = response.into_body().into_reader().take(262145);
        let answer = decode(content, purpose)?;
        self.check(stop)?;
        self.config.validate()?;
        Ok(answer)
    }
}
fn http_problem(status: u16) -> String {
    let detail = match status {
        300..=399 => "Перенаправление заблокировано. Проверьте адрес провайдера.",
        401 | 403 => "Проверьте ключ и доступ к модели.",
        404 => "Проверьте имя модели и путь к chat/completions.",
        400 | 413 | 415 | 422 => {
            "Проверьте поддержку изображений и формат запроса или выберите «Только текст»."
        }
        429 => "Лимит провайдера. Проверьте квоту API.",
        _ => "Провайдер не обработал запрос.",
    };
    format!("API · HTTP {status}. {detail}")
}
fn payload(
    config: &CloudAccess,
    sys: &str,
    context: &str,
    png: Option<String>,
    purpose: Purpose,
) -> Reply<Value> {
    if context.trim().is_empty() {
        return Err("Нет текста для анализа.".into());
    }
    let content = if config.text_only {
        if png.is_some() {
            return Err("Передача изображения запрещена в текстовом режиме.".into());
        }
        json!(context)
    } else {
        let data = png
            .filter(|s| !s.is_empty())
            .ok_or("Нет кадра для облачной модели. Проверьте доступ к записи экрана.")?;
        json!([{"type":"text","text":context},{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{data}")}}])
    };
    let mut body = json!({"model":config.model,"stream":false,
        "messages":[{"role":"system","content":sys},{"role":"user","content":content}]});
    if purpose == Purpose::Background {
        body["max_tokens"] = json!(210);
    }
    Ok(body)
}
fn decode(mut reader: impl Read, purpose: Purpose) -> Reply<String> {
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|_| "Ответ API прервался.")?;
    if bytes.len() > 262144 {
        return Err("Слишком длинный ответ API.".into());
    }
    let json: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "API не вернул полный ответ chat/completions.")?;
    if json
        .get("choices")
        .and_then(Value::as_array)
        .is_none_or(|v| v.len() != 1)
        || json
            .pointer("/choices/0/message/function_call")
            .is_some_and(|v| !v.is_null())
        || crate::llm::final_answer::check_end(
            json.pointer("/choices/0/finish_reason")
                .and_then(Value::as_str),
            false,
        )
        .is_err()
    {
        return Err("API не завершил ответ. Действия отменены.".into());
    }
    let text = super::vision::decode_chat(bytes.as_slice())?;
    if purpose == Purpose::Action && (text.len() > 900 || text.contains(['\r', '\n', '\0'])) {
        return Err("Модель прислала несколько действий. Ничего не нажато.".into());
    }
    Ok(text)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> CloudAccess {
        CloudAccess {
            url: "https://example.org/v1/chat/completions".into(),
            preset: "openai".into(),
            model: "model-a".into(),
            text_only: false,
            background: false,
        }
    }
    #[test]
    fn cloud_is_pinned() {
        let a = profile();
        assert_eq!(a.provider(), "example.org");
        for url in [
            "http://example.org",
            "https://user:key@example.org/v1",
            "https://example.org?secret",
            "https://example.org/#x",
            "file:///tmp",
        ] {
            assert!(host(url).is_err(), "{url}");
        }
        let mut b = a.clone();
        b.model = "model-b".into();
        assert!(!a.same_target(&b));
        b = a.clone();
        b.url = "https://new.test/v1".into();
        assert!(!a.same_target(&b));
        b = a.clone();
        b.preset = "yandex".into();
        assert!(!a.same_target(&b));
    }
    #[test]
    fn cloud_text_has_no_pixels() {
        let mut a = profile();
        let image = payload(&a, "sys", "question", Some("YWJj".into()), Purpose::Dialog).unwrap();
        assert_eq!(
            image["messages"][1]["content"][1]["image_url"]["url"],
            "data:image/png;base64,YWJj"
        );
        assert!(payload(&a, "sys", "text", None, Purpose::Dialog).is_err());
        a.text_only = true;
        let text = payload(&a, "sys", "text", None, Purpose::Background).unwrap();
        assert_eq!(text["messages"][1]["content"], "text");
        assert!(text.get("tools").is_none());
        assert!(payload(&a, "sys", "text", Some("forbidden".into()), Purpose::Dialog).is_err());
    }
    #[test]
    fn cloud_requires_final_answer() {
        let mut msg = json!({"choices":[{"finish_reason":"stop","message":{"content":"press 2"}}]});
        let parse = |m: &Value| decode(m.to_string().as_bytes(), Purpose::Action);
        assert_eq!(parse(&msg).unwrap(), "press 2");
        msg["choices"][0]["message"]["content"] = json!("press 2\npress 3");
        assert!(parse(&msg).is_err());
        msg["choices"][0]["message"]["content"] = json!("press 2");
        msg["choices"][0]["finish_reason"] = json!("length");
        assert!(parse(&msg).is_err());
        msg["choices"][0]["finish_reason"] = json!("stop");
        msg["choices"][0]["message"]["tool_calls"] = json!([{}]);
        assert!(parse(&msg).is_err());
    }
}
