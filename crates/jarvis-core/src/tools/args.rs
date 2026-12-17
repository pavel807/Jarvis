//! Разбор аргументов tool-вызова.
use super::aliases::GENERIC_NAMES;
use super::aliases::lookup_alias;
use super::aliases::normalize_name;
use crate::tools::tool_guard::json_value_lossy;
use serde_json::Value;

/// Извлекает объект аргументов. Поддерживает:
/// * `{"name":..,"args":{..}}` — канонический вид;
/// * `{"name":..,"arguments":{..}}` / `input` / `parameters`;
/// * `{"name":..,"args":"{..}"}` — args как строка с JSON;
/// * `{"name":"open_url","url":".."}` — аргументы в плоском виде.
/// Извлекает объект аргументов. Поддерживает:
/// * `{"name":..,"args":{..}}` — канонический вид;
/// * `{"name":..,"arguments":{..}}` / `input` / `parameters`;
/// * `{"name":..,"args":"{..}"}` — args как строка с JSON;
/// * `{"name":"open_url","url":".."}` — аргументы в плоском виде.
pub(super) fn extract_args(v: &Value) -> Value {
    let mut out = serde_json::Map::new();

    // Плоские аргументы на верхнем уровне (кроме служебных полей).
    if let Value::Object(map) = v {
        for (k, val) in map {
            let nk = normalize_name(k);
            if matches!(
                nk.as_str(),
                "name" | "tool" | "arguments" | "input" | "parameters" | "args"
            ) {
                continue;
            }
            out.insert(nk, val.clone());
        }
    }

    // Вложенные аргументы имеют приоритет.
    let nested = ["args", "arguments", "input", "parameters"]
        .iter()
        .find_map(|k| v.get(*k));
    if let Some(val) = nested {
        let obj = match val {
            Value::Object(m) => Some(m.clone()),
            Value::String(s) => json_value_lossy(s)
                .ok()
                .and_then(|p| p.as_object().cloned()),
            _ => None,
        };
        if let Some(m) = obj {
            for (k, val) in &m {
                out.insert(normalize_name(k), val.clone());
            }
        }
    }

    Value::Object(out)
}

pub(super) fn arg_str<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| args.get(*k))
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Номер стола, разбросанный моделью по аргументам desktop_input: ключ
/// desktop/workspace или значение вроде «стол 2», «table_2», «workspace:3».
/// Возвращает строку-номер для ToolCall::Window.desktop.
pub(super) fn desktop_arg_from_args(args: &Value) -> Option<String> {
    let Some(map) = args.as_object() else {
        return None;
    };
    let bases = ["стол", "table", "воркспейс", "workspace", "desktop"];
    for (key, value) in map {
        let Some(text) = value.as_str() else {
            // Число прямо в ключе desktop/workspace.
            if bases.iter().any(|b| key.to_lowercase().contains(b))
                && let Some(n) = value.as_u64()
            {
                return Some(n.to_string());
            }
            continue;
        };
        let low = format!("{key} {}", text.to_lowercase());
        if !bases.iter().any(|b| low.contains(b)) {
            continue;
        }
        // Первое чисто цифровое слово в значении: «table_2» → «2».
        let digits: String = text
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }
    None
}

/// Число из числа или из строки-числа (`"50"` → 50).
pub(super) fn arg_bool(args: &Value, keys: &[&str]) -> bool {
    keys.iter()
        .find_map(|k| args.get(*k))
        .is_some_and(|x| match x {
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_u64().is_some_and(|v| v != 0),
            Value::String(s) => {
                matches!(
                    s.trim().to_lowercase().as_str(),
                    "true" | "1" | "yes" | "да"
                )
            }
            _ => false,
        })
}

pub(super) fn arg_u64(args: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter()
        .find_map(|k| args.get(*k))
        .and_then(|x| match x {
            Value::Number(n) => n.as_u64().or_else(|| {
                n.as_f64().and_then(|f| {
                    if f >= 0.0 && f.fract() == 0.0 {
                        Some(f as u64)
                    } else {
                        None
                    }
                })
            }),
            Value::String(s) => {
                let t = s.trim();
                t.parse::<u64>()
                    .ok()
                    .or_else(|| t.parse::<f64>().ok().map(|f| f as u64))
            }
            Value::Bool(b) => Some(*b as u64),
            _ => None,
        })
}

/// Секунды: принимает `seconds`/`sec`/`time`/`duration`, а также `minutes`.
pub(super) fn arg_i32(args: &Value, keys: &[&str]) -> Option<i32> {
    keys.iter()
        .find_map(|k| args.get(*k))
        .and_then(|value| match value {
            Value::Number(n) => n.as_i64().and_then(|v| i32::try_from(v).ok()),
            Value::String(s) => s.trim().parse::<i32>().ok(),
            _ => None,
        })
}

pub(super) fn arg_string_array_or_split(args: &Value, keys: &[&str]) -> Option<Vec<String>> {
    let value = keys.iter().find_map(|k| args.get(*k))?;
    match value {
        Value::Array(items) => {
            let out: Vec<String> = items
                .iter()
                .filter_map(|v| {
                    v.as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .collect();
            (!out.is_empty()).then_some(out)
        }
        Value::String(s) => {
            let out: Vec<String> = s
                .split(|c: char| c == '+' || c == ',' || c.is_whitespace())
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_string)
                .collect();
            (!out.is_empty()).then_some(out)
        }
        _ => None,
    }
}

/// Длительность: часы + минуты + секунды суммируются, ноль отклоняется
/// (см. `tool_guard::duration_seconds`).
pub(super) fn arg_seconds(args: &Value) -> Option<u64> {
    crate::tools::tool_guard::duration_seconds(args)
}

/// Определяет канонический инструмент по имени и аргументам.
pub(super) fn resolve_tool(name: &str, args: &Value) -> Option<String> {
    let norm = normalize_name(name);
    if norm.is_empty() {
        return None;
    }
    // Плагины — динамические имена: знает только реестр плагинов.
    // iOS: плагинов нет (см. mod plugins в lib.rs).
    #[cfg(not(target_os = "ios"))]
    if crate::net::plugins::is_plugin_tool(&norm) {
        if crate::net::plugins::find(&norm).is_some() {
            return Some(norm);
        }
        return None;
    }
    if let Some(canonical) = lookup_alias(&norm) {
        return Some(canonical.to_string());
    }
    if !GENERIC_NAMES.contains(&norm.as_str()) {
        return None;
    }
    if arg_str(
        args,
        &["url", "link", "website", "site", "href", "адрес", "ссылка"],
    )
    .is_some()
    {
        Some("open_url".into())
    } else if arg_str(
        args,
        &["cmd", "command", "shell", "shell_command", "команда"],
    )
    .is_some()
    {
        Some("shell".into())
    } else if arg_str(
        args,
        &["app", "app_name", "application", "программа", "приложение"],
    )
    .is_some()
    {
        Some("open_app".into())
    } else if arg_str(args, &["path", "folder", "dir", "directory", "папка"]).is_some() {
        Some("open_path".into())
    } else if arg_str(args, &["name", "title", "имя"]).is_some() {
        Some("open_app".into())
    } else {
        None
    }
}

/// Имя инструмента — это имя приложения: «Chrome», «Telegram».
///
/// Модель часто называет инструментом то, что на самом деле приложение.
/// Если такое приложение есть в системе — открываем его, а не отвечаем
/// «неизвестный инструмент».
pub(super) fn app_name_for_tool(name: &str) -> Option<String> {
    let want = name.trim();
    if want.is_empty() {
        return None;
    }
    if let Some(app) = crate::platform::app_lookup(want) {
        return Some(app);
    }
    // Частые случаи: модель называет приложение коротко, а в каталоге оно
    // называется иначе («Chrome» — «Google Chrome»).
    pub(super) const HINTS: &[(&str, &str)] = &[
        ("chrome", "Google Chrome"),
        ("google chrome", "Google Chrome"),
        ("telegram", "Telegram"),
        ("safari", "Safari"),
        ("finder", "Finder"),
        ("terminal", "Terminal"),
        ("телеграм", "Telegram"),
        ("хром", "Google Chrome"),
    ];
    let lower = want.to_lowercase();
    HINTS
        .iter()
        .find(|(k, _)| *k == lower)
        .map(|(_, app)| crate::platform::app_lookup(app).unwrap_or_else(|| (*app).to_string()))
}

/// Действие по имени, которого в списке нет: по ключевым словам.
///
/// Модель выдумывает «open_browser» или «google_search» — такие имена
/// однозначно намекают на действие, и выполнять их полезнее, чем отвечать
/// «неизвестный инструмент».
pub(super) fn keyword_tool(norm: &str) -> Option<&'static str> {
    if norm.contains("url")
        || norm.contains("link")
        || norm.contains("site")
        || norm.contains("browser")
        || norm.contains("web_page")
    {
        Some("open_url")
    } else if norm.contains("search") || norm.contains("google") || norm.contains("поиск") {
        Some("web_search")
    } else {
        None
    }
}

/// Все tool-блоки ответа: внутренний JSON каждого.
pub(super) fn tool_blocks(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("<tool>") {
        let after = &rest[start + "<tool>".len()..];
        match after.find("</tool>") {
            Some(end) => {
                out.push(after[..end].trim());
                rest = &after[end + "</tool>".len()..];
            }
            None => break,
        }
    }
    out
}
