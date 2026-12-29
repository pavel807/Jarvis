//! Открытие адресов, путей и приложений — общая логика для команд и инструментов.
//!
//! Пользовательские команды (`commands.toml`) и инструменты модели
//! (`open_url`, `open_path`, `open_app`) делают одно и то же, поэтому
//! реализация живёт здесь, а не в диспетчере инструментов. Так команды не
//! зависят от `tools`, и зависимость между модулями остаётся
//! односторонней: `tools` → `commands` → `open_actions`.

use crate::tools::{policy, tool_call::ToolOutcome};
use std::path::Path;

/// Открыть адрес в браузере.
///
/// `log` — журнал интерфейса (`None` — без записи).
pub fn open_url(url: &str, browser: Option<&str>, log: Option<&dyn Fn(String)>) -> ToolOutcome {
    println!(
        "🔧 open_url: {url} (браузер: {})",
        browser.unwrap_or("по умолчанию")
    );
    if let Some(log) = log {
        log(format!("🔧 open_url: {url}"));
    }
    // Словарь сайтов: «мэш», «меш», «mesh» — это название сайта из
    // конфигурации, а не URL. Без разбора слова модель отдавала
    // OpenUrl { url: "mash" }, и браузеру нечего было открывать.
    let url = match crate::io::site_cache::alias_url(url) {
        Some(real) => {
            println!("🔗 Словарь сайтов: {url} → {real}");
            real
        }
        None => url.to_string(),
    };
    // В браузер пускаем только http(s) с настоящим доменом: модель
    // иногда выдаёт мусор без схемы или localhost.
    if browser.is_some_and(|b| !policy::browser(b)) {
        return ToolOutcome::fail(policy::PROTECTED);
    }
    let sanitized = sanitize_open_url(&url);
    if sanitized.is_empty() {
        ToolOutcome::fail("Это не URL. Возьми адрес из словаря сайтов или найди через WebSearch")
    } else {
        match browser {
            // Названный браузер: на macOS это `open -a`. Если его нет —
            // честно открываем в браузере по умолчанию и говорим об этом.
            Some(b) => match open::with(&sanitized, b) {
                Ok(_) => ToolOutcome::ok(format!("Открываю в {b}")),
                Err(_) => match open::that(&sanitized) {
                    Ok(_) => {
                        ToolOutcome::ok(format!("Не нашёл {b}, открываю в браузере по умолчанию"))
                    }
                    Err(e) => ToolOutcome::fail(format!("Не удалось открыть {sanitized}: {e}")),
                },
            },
            None => match open::that(&sanitized) {
                Ok(_) => ToolOutcome::ok("Открываю"),
                Err(e) => ToolOutcome::fail(format!("Не удалось открыть {sanitized}: {e}")),
            },
        }
    }
}

/// Открыть путь (папку или файл) системным приложением.
pub fn open_path(path: &str, log: Option<&dyn Fn(String)>) -> ToolOutcome {
    println!("🔧 open_path: {path}");
    if let Some(log) = log {
        log(format!("🔧 open_path: {path}"));
    }
    let p = crate::io::shell::resolve_path(path);
    if !Path::new(&p).exists() {
        ToolOutcome::fail(format!("Путь не найден: {p}"))
    } else {
        let Some(p) = policy::document(Path::new(&p)) else {
            return ToolOutcome::fail(policy::PROTECTED);
        };
        match open::that(&p) {
            Ok(_) => {
                let what = if p.is_dir() { "папку" } else { "файл" };
                let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
                ToolOutcome::ok(format!("Открываю {what} «{name}»."))
            }
            Err(e) => ToolOutcome::fail(format!("Не удалось открыть {}: {e}", p.display())),
        }
    }
}

/// Открыть приложение по имени.
pub fn open_app(name: &str, log: Option<&dyn Fn(String)>) -> ToolOutcome {
    println!("🔧 open_app: {name}");
    if let Some(log) = log {
        log(format!("🔧 open_app: {name}"));
    }
    if !policy::app_name(name) {
        return ToolOutcome::fail(policy::PROTECTED);
    }
    match crate::platform::app_open(name) {
        Ok(speech) => ToolOutcome::ok(speech),
        Err(reason) => ToolOutcome::fail(reason),
    }
}

/// Санитизация адреса для браузера: добавляем схему и пускаем только
/// http/https с доменом (не localhost, не loopback, не IP без точки).
fn sanitize_open_url(url: &str) -> String {
    let t = url.trim();
    if t.is_empty() {
        return String::new();
    }
    let with_scheme = if t.starts_with("http://") || t.starts_with("https://") {
        t.to_string()
    } else {
        format!("https://{t}")
    };
    let host = with_scheme
        .strip_prefix("https://")
        .or_else(|| with_scheme.strip_prefix("http://"))
        .unwrap_or("")
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    // Домен из кириллицы («яндекс.музыка») — не домен: точка есть, а за
    // ней ничего нет. Последний сегмент адреса обязан быть латинскими
    // буквами — иначе браузер откроет мусор.
    let tld_ok = host
        .rsplit('.')
        .next()
        .map(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()))
        .unwrap_or(false);
    let host_ok = host.contains('.')
        && tld_ok
        && !host.starts_with("localhost")
        && !host.starts_with("127.")
        && !host.starts_with("0.")
        && !host.starts_with("10.")
        && !host.starts_with("192.168.")
        && host != "[::1]";
    if host_ok {
        encode_url(&with_scheme)
    } else {
        String::new()
    }
}

/// Процент-кодирование адреса: кириллица и пробелы уезжают закодированными.
///
/// Браузер справился бы сам, но полагаться на это нельзя: для присваивания
/// `location.href` из browser_js нормализация не гарантирована, а адрес
/// с кириллицей в поиске — обычное дело (LG-10).
fn encode_url(url: &str) -> String {
    let (prefix, rest) = match url.find("://") {
        Some(pos) => (&url[..pos + 3], &url[pos + 3..]),
        None => ("", url),
    };
    let (rest, fragment) = match rest.split_once('#') {
        Some((head, tail)) => (head, Some(tail)),
        None => (rest, None),
    };
    let (path, query) = match rest.split_once('?') {
        Some((head, tail)) => (head, Some(tail)),
        None => (rest, None),
    };
    let mut out = String::with_capacity(url.len());
    out.push_str(prefix);
    out.push_str(&encode_url_part(path, "/:@-._~!$&'()*+,;="));
    if let Some(q) = query {
        out.push('?');
        out.push_str(&encode_query(q));
    }
    if let Some(f) = fragment {
        out.push('#');
        out.push_str(&encode_url_part(f, "/:@-._~!$&'()*+,;=?"));
    }
    out
}

/// Закодировать часть адреса, сохранив уже закодированное и разрешённые знаки.
fn encode_url_part(part: &str, keep: &str) -> String {
    let mut out = String::with_capacity(part.len());
    for ch in part.chars() {
        if ch.is_ascii_alphanumeric() || keep.contains(ch) || ch == '%' {
            out.push(ch);
        } else {
            let mut buf = [0u8; 4];
            for byte in ch.encode_utf8(&mut buf).as_bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// Закодировать строку запроса, сохранив разделители «&» и «=».
fn encode_query(query: &str) -> String {
    query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) => format!(
                "{}={}",
                encode_url_part(k, "-._~!$'()*+,;:@/"),
                encode_url_part(v, "-._~!$'()*+,;:@/?")
            ),
            None => encode_url_part(pair, "-._~!$'()*+,;:@/?"),
        })
        .collect::<Vec<_>>()
        .join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Домен из кириллицы и слово без точки — не адрес: браузеру нечего
    /// открывать, а модели нужна подсказка, а не «страница не открылась».
    #[test]
    fn open_url_rejects_words_and_cyrillic_hosts() {
        assert!(
            sanitize_open_url("mash").is_empty(),
            "слово принято за адрес"
        );
        assert!(
            sanitize_open_url("яндекс.музыка").is_empty(),
            "кириллический домен принят за адрес"
        );
        assert!(
            sanitize_open_url("school.mos.ru").starts_with("https://school.mos.ru"),
            "нормальный домен отвергнут"
        );
    }

    /// Адрес с кириллицей должен уехать закодированным: полагаться на то,
    /// что браузер сам разберётся, нельзя (LG-10).
    #[test]
    fn open_url_encodes_cyrillic() {
        let url = sanitize_open_url("music.yandex.ru/search?text=камри");
        assert!(
            url.starts_with("https://music.yandex.ru/search?text="),
            "{url}"
        );
        assert!(url.contains("%D0%BA%D0%B0%D0%BC%D1%80%D0%B8"), "{url}");
        // Уже закодированное не кодируется второй раз.
        let twice = sanitize_open_url("https://example.com/a%20b");
        assert!(twice.contains("%20"), "{twice}");
        assert!(!twice.contains("%2520"), "{twice}");
    }
}
