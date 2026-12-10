//! HTTP-слой облачного API: агенты, авторизация и список моделей.
//!
//! Отдельный листовой модуль: и облачный бэкенд, и список моделей ходят
//! в один и тот же адрес с одной и той же авторизацией — и не должны знать
//! друг о друге.

use super::endpoints::{GIGACHAT_DEFAULT_SCOPE, GIGACHAT_OAUTH_URL};
use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Таймаут чтения ответа провайдера.
const READ_TIMEOUT: Duration = Duration::from_secs(60);
/// Таймаут записи запроса провайдеру.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Сертификаты НУЦ Минцифры (официальные с gu-st.ru — Госуслуги): цепочка
/// sber-эндпоинтов подписана ими, Mozilla-корни эти имена не знают.
/// Файл — root + sub CA (2022) + sub CA 2024, PEМ с LF-концами.
const RU_CA_PEM: &str = include_str!("../../certs/russian_trusted_root_ca.crt");

/// Тело oauth-запроса GigaChat: scope задаёт тип доступа.
pub fn oauth_request_body(scope: &str) -> String {
    format!("scope={scope}")
}

/// Basic-авторизация GigaChat: пользовательский ключ идёт как есть.
pub fn basic_auth_header(key: &str) -> String {
    format!("Basic {key}")
}

/// Запрос списка моделей у провайдера: `GET <base>/models`.
///
/// Авторизация по пресету: GigaChat — сначала обмен Basic-ключа на
/// access-токен (oauth) и потом Bearer этим токеном; Яндекс — Api-Key;
/// остальные OpenAI-совместимые — Bearer ключом.
pub fn models_request(
    preset: &str,
    base_url: &str,
    key: &str,
    scope: &str,
    folder_id: &str,
) -> Result<String> {
    let mut url = format!("{}/models", base_url.trim_end_matches('/'));
    // Яндекс отдаёт модели каталога только с folderId в запросе.
    if preset == "yandex" && !folder_id.trim().is_empty() {
        url.push_str(&format!("?folderId={}", folder_id.trim()));
    }
    let auth = match preset {
        "gigachat" => {
            let scope = if scope.trim().is_empty() {
                GIGACHAT_DEFAULT_SCOPE
            } else {
                scope.trim()
            };
            bearer_header(&gigachat_access_token(key, scope, false)?)
        }
        "yandex" => format!("Api-Key {key}"),
        _ => bearer_header(key),
    };
    let response = agent_for(&url)
        .get(&url)
        .header("Authorization", &auth)
        .header("Accept", "application/json")
        .call()
        .map_err(|e| anyhow!("не удалось получить список моделей: {e}"))?;
    let status = response.status();
    let text = response.into_body().read_to_string().unwrap_or_default();
    if status != 200 {
        let msg = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| {
                v.get("message")
                    .or_else(|| v.pointer("/error/message"))
                    .and_then(|m| m.as_str().map(str::to_string))
            })
            .unwrap_or(text);
        let msg = msg.trim().to_string();
        return Err(anyhow!(
            "список моделей: HTTP {status}{}",
            if msg.is_empty() {
                String::new()
            } else {
                format!(": {}", msg.chars().take(200).collect::<String>())
            }
        ));
    }
    Ok(text)
}

/// Bearer-авторизация: access-токен GigaChat или ключ OpenAI-совместимого API.
pub fn bearer_header(token: &str) -> String {
    format!("Bearer {token}")
}

/// Отпечаток ключа: в кэш токена кладём не сам ключ, а его хэш — после
/// смены ключа пользователем старый токен не должен молча переиспользоваться.
pub fn key_fingerprint(key: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in key.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Агент для публичных хостов: корни ureq по умолчанию (Mozilla/webpki).
fn public_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_resolve(Some(Duration::from_millis(5000)))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_per_read(Some(READ_TIMEOUT))
            .timeout_per_write(Some(WRITE_TIMEOUT))
            .http_status_as_error(false)
            .build()
            .new_agent()
    })
}

/// Агент для хостов Sber: публичные корни (системный bundle, если он
/// доступен) ПЛЮС корни НУЦ Минцифры.
///
/// Раньше здесь стояли ТОЛЬКО три сертификата НУЦ: такой набор не доверяет
/// ни одному публичному CA, и на новом хосте `api.giga.chat` (он тоже подписан
/// российским УЦ) TLS проходил, а вот любой другой провайдер — нет.
/// Теперь набор расширен, а не заменён.
fn ru_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let mut certs = system_root_certs();
        certs.extend(ru_ncc_certs());
        if certs.is_empty() {
            // Ни системного bundle, ни встроенных НУЦ — доверяем публичным
            // корням по умолчанию: агент работает, просто без российских УЦ.
            return public_agent().clone();
        }
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::Specific(Arc::new(certs)))
            .build();
        ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_resolve(Some(Duration::from_millis(5000)))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_per_read(Some(READ_TIMEOUT))
            .timeout_per_write(Some(WRITE_TIMEOUT))
            .http_status_as_error(false)
            .build()
            .new_agent()
    })
}

/// Агент под конкретный URL: хосты Sber (сертификат подписан НУЦ Минцифры)
/// идут через агент с расширенным набором корней, остальные — с публичными.
pub fn agent_for(url: &str) -> &'static ureq::Agent {
    if needs_ru_roots(url) {
        ru_agent()
    } else {
        public_agent()
    }
}

/// Нужен ли этому хосту корень НУЦ Минцифры.
pub fn needs_ru_roots(url: &str) -> bool {
    let host = url_host(url);
    host.ends_with(".sberbank.ru") || host.ends_with(".giga.chat") || host.ends_with(".gigachat.ru")
}

/// Хост из URL (без схемы, пути, пользователя и порта).
pub fn url_host(url: &str) -> String {
    let rest = url.rsplit("://").next().unwrap_or(url);
    let rest = rest.split('/').next().unwrap_or(rest);
    let rest = rest.rsplit('@').next().unwrap_or(rest);
    let host = rest.split(':').next().unwrap_or(rest);
    host.trim().to_lowercase()
}

/// Сертификаты НУЦ Минцифры из встроенного бандла. Бандл опционален: если он
/// не собран или не разбирается — просто добавляем меньше корней.
pub fn ru_ncc_certs() -> Vec<ureq::tls::Certificate<'static>> {
    // Скачанный с gu-st.ru файл мог прийти с CRLF — на всякий случай
    // нормализуем перед разбором.
    let pem = RU_CA_PEM.replace('\r', "");
    ureq::tls::parse_pem(pem.as_bytes())
        .filter_map(|item| match item {
            Ok(ureq::tls::PemItem::Certificate(c)) => Some(c.to_owned()),
            _ => None,
        })
        .collect()
}

/// Публичные корни из системного bundle. Нужны, чтобы набор доверия был
/// расширенным, а не «только НУЦ»: иначе агент Sber не доверяет ни одному
/// публичному CA. Файла может не быть (Windows, песочница iOS) — тогда
/// публичные корни берёт обычный агент ureq.
pub fn system_root_certs() -> Vec<ureq::tls::Certificate<'static>> {
    const BUNDLES: &[&str] = &[
        "/etc/ssl/cert.pem",                  // macOS
        "/etc/ssl/certs/ca-certificates.crt", // Debian/Ubuntu
        "/etc/pki/tls/certs/ca-bundle.crt",   // Fedora/RHEL
    ];
    for path in BUNDLES {
        let Ok(pem) = std::fs::read_to_string(path) else {
            continue;
        };
        let certs: Vec<ureq::tls::Certificate<'static>> = ureq::tls::parse_pem(pem.as_bytes())
            .filter_map(|item| match item {
                Ok(ureq::tls::PemItem::Certificate(c)) => Some(c.to_owned()),
                _ => None,
            })
            .collect();
        if !certs.is_empty() {
            return certs;
        }
    }
    Vec::new()
}

/// Кэш access-токена GigaChat: токен + момент истечения + отпечаток ключа.
struct GigachatToken {
    token: String,
    until: Instant,
    /// Отпечаток ключа, под который выдан токен: смена ключа обнуляет кэш.
    fingerprint: u64,
}

static GIGACHAT_TOKEN: std::sync::Mutex<Option<GigachatToken>> = std::sync::Mutex::new(None);

/// Access-токен GigaChat: из кэша, если жив; иначе POST на oauth с
/// Basic-ключом пользователя. `force_refresh` — после 401.
pub fn gigachat_access_token(basic_key: &str, scope: &str, force_refresh: bool) -> Result<String> {
    if basic_key.trim().is_empty() {
        return Err(anyhow!(
            "Ключ GigaChat не задан: в настройках → AI-модель → GigaChat"
        ));
    }
    let fingerprint = key_fingerprint(basic_key);
    {
        let cached = GIGACHAT_TOKEN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = cached.as_ref()
            && t.fingerprint == fingerprint
            && !force_refresh
            && t.until > Instant::now()
        {
            return Ok(t.token.clone());
        }
    }
    // RqUID — уникальный идентификатор запроса (uuid v4). Без зависимостей:
    // энтропия из времени, pid и атомарного счётчика.
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let c = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let pid = std::process::id() as u64;
    let mut h = nanos ^ (pid << 32) ^ c.wrapping_mul(0x9E3779B97F4A7C15);
    let mut bytes = [0u8; 16];
    for b in &mut bytes {
        h = h
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        h ^= h >> 33;
        *b = (h >> 24) as u8;
    }
    // uuid v4: версия 4 и вариант RFC 4122.
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    let rquid = format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    );

    let response = agent_for(GIGACHAT_OAUTH_URL)
        .post(GIGACHAT_OAUTH_URL)
        .header("RqUID", &rquid)
        .header("Authorization", &basic_auth_header(basic_key))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .send(oauth_request_body(scope))
        .map_err(|e| anyhow!("не удалось соединиться с GigaChat oauth: {e}"))?;
    let status = response.status();
    let text = response.into_body().read_to_string().unwrap_or_default();
    if status != 200 {
        let msg = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| {
                v.get("message")
                    .or_else(|| v.pointer("/error/message"))
                    .and_then(|m| m.as_str().map(str::to_string))
            })
            .unwrap_or(text);
        let msg = msg.trim().to_string();
        // 401 у GigaChat — это не «сервис лежит», а «ключ не в базе»:
        // его отозвали или он истёк. Говорим прямо, что делать.
        let hint = if status == 401 {
            " — ключ не принят провайдером (отозван или истёк): возьми новый в личном кабинете GigaChat"
        } else {
            ""
        };
        return Err(anyhow!(
            "GigaChat oauth: HTTP {status}{}{hint}",
            if msg.is_empty() {
                String::new()
            } else {
                format!(": {}", msg.chars().take(200).collect::<String>())
            }
        ));
    }
    let parsed: Value =
        serde_json::from_str(&text).map_err(|e| anyhow!("странный ответ oauth: {e}"))?;
    let token = parsed
        .get("access_token")
        .and_then(Value::as_str)
        .context("oauth не вернул access_token")?
        .to_string();
    // expires_at — unix-время в миллисекундах; страховка: не дольше 25 минут
    // (последние минуты токен уже может быть отозван на шлюзе).
    let until = parsed
        .get("expires_at")
        .and_then(Value::as_i64)
        .map(|ms| {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let secs_left = ((ms - now_ms).max(0) / 1000) as u64;
            Instant::now() + Duration::from_secs(secs_left.saturating_sub(180))
        })
        .unwrap_or_else(|| Instant::now() + Duration::from_secs(25 * 60));
    let mut cache = GIGACHAT_TOKEN.lock().unwrap_or_else(|e| e.into_inner());
    *cache = Some(GigachatToken {
        token: token.clone(),
        until,
        fingerprint,
    });
    Ok(token)
}
