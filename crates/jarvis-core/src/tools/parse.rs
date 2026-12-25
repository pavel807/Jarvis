//! Разбор текста модели в tool-вызов.
use super::aliases::normalize_name;
use super::args::app_name_for_tool;
use super::args::extract_args;
use super::args::keyword_tool;
use super::args::resolve_tool;
use super::args::tool_blocks;
use super::build::build;
use super::naming::tool_name;
use crate::io::shell::short_err;
/// Разбирает ответ модели. Неизвестные/битые аргументы больше не приводят к
/// молчаливому `None`: возвращается `Failed` с причиной.
use crate::tools::tool_call::ToolCall;
use crate::tools::tool_call::ToolParse;
use crate::tools::tool_guard::balanced_json;
use crate::tools::tool_guard::json_value_lossy;
use serde_json::Value;

/// Разбирает ответ модели. Неизвестные/битые аргументы больше не приводят к
/// молчаливому `None`: возвращается `Failed` с причиной.
pub(crate) fn parse_final(text: &str) -> ToolParse {
    let canon = crate::tools::tool_guard::canon_tags(text);
    let s = strip_call_wrapper(canon.trim()).trim();
    let invalid = || ToolParse::Failed("Нужен один законченный вызов без черновиков.".into());
    if s.contains("<tool>") || s.contains("</tool>") {
        let mut rest = s;
        let mut first = None;
        while !rest.is_empty() {
            let Some(tail) = rest.strip_prefix("<tool>") else {
                return invalid();
            };
            let Some((json, after)) = tail.split_once("</tool>") else {
                return invalid();
            };
            let Ok(value) = serde_json::from_str::<Value>(json) else {
                return invalid();
            };
            if !value.is_object() || first.as_ref().is_some_and(|p| p != &value) {
                return invalid();
            }
            first = Some(value);
            rest = after.trim_start();
        }
        return parse(s);
    }
    if s.starts_with('{') && serde_json::from_str::<Value>(s).is_err() {
        return invalid();
    }
    parse_bare(s)
}

pub fn parse(text: &str) -> ToolParse {
    // Нативный формат Qwen `<tool_call>…</tool_call>` — тот же вызов.
    let canon = crate::tools::tool_guard::canon_tags(text);
    let text: &str = &canon;
    // Несколько tool-блоков в одном ответе: одинаковые — это повтор одного
    // вызова (выполняем первый, лишних раз не упоминаем), разные — исполняем
    // первый и честно пишем, что остальные проигнорированы.
    let blocks = tool_blocks(text);
    if blocks.len() > 1 {
        let mut unique: Vec<&str> = Vec::new();
        for block in &blocks {
            if !unique.iter().any(|u| u == block) {
                unique.push(block);
            }
        }
        if unique.len() > 1 {
            eprintln!(
                "⚠️ В ответе {} разных tool-блоков — исполняется только первый",
                unique.len()
            );
        }
    }
    let inner = match extract_tool_inner(text) {
        Ok(inner) => inner,
        Err(reason) => {
            // Нет `<tool>` вообще — это обычный текст, а не ошибка.
            if !text.contains("<tool>") {
                return ToolParse::None;
            }
            return ToolParse::Failed(reason);
        }
    };

    let v: Value = match json_value_lossy(inner) {
        Ok(v) => v,
        Err(e) => return ToolParse::Failed(format!("битый JSON в tool-блоке: {e}")),
    };

    // Имя может быть в "name" или в "tool".
    let raw_name = ["name", "tool", "function", "action"]
        .iter()
        .find_map(|k| v.get(*k))
        .and_then(|x| x.as_str());
    let Some(raw_name) = raw_name else {
        return ToolParse::Failed("в tool-блоке нет поля name".into());
    };

    let mut args = extract_args(&v);
    // В причину (она уходит в события и логи) не тащим целиком содержимое
    // file_write/сообщений.
    let shown = short_err(&args.to_string(), 240);
    let Some(name) = resolve_tool(raw_name, &args) else {
        // Модель назвала инструментом приложение («Chrome», «Telegram»):
        // если такое приложение есть в системе — открываем его, а не
        // отвечаем «неизвестный инструмент».
        if let Some(app) = app_name_for_tool(raw_name) {
            if let Some(map) = args.as_object_mut() {
                map.insert("name".into(), Value::String(app.clone()));
            }
            return match build_call("open_app", &args) {
                Some(Ok(call)) => ToolParse::Call(call),
                Some(Err(reason)) => {
                    ToolParse::Failed(format!("инструмент open_app: {reason}, args: {shown}"))
                }
                None => ToolParse::Failed("инструмент open_app не поддерживается".into()),
            };
        }
        // Имя инструмента, которого в списке нет, но похоже на действие:
        // «open_browser» — open_url, «google_search» — web_search.
        if let Some(canonical) = keyword_tool(&normalize_name(raw_name)) {
            return match build_call(canonical, &args) {
                Some(Ok(call)) => ToolParse::Call(call),
                Some(Err(reason)) => {
                    ToolParse::Failed(format!("инструмент {canonical}: {reason}, args: {shown}"))
                }
                None => ToolParse::Failed(format!("инструмент {canonical} не поддерживается")),
            };
        }
        return ToolParse::Failed(format!(
            "неизвестный инструмент «{raw_name}», args: {shown}"
        ));
    };
    // У коротких имён (type_text, press_key, hotkey, click) тип действия
    // является самим именем инструмента. Поддерживаем их как удобные алиасы.
    if name == "desktop_input" && args.get("action").is_none() {
        let invoked = normalize_name(raw_name);
        if matches!(
            invoked.as_str(),
            "type_text"
                | "press_key"
                | "hotkey"
                | "mouse_click"
                | "click"
                | "double_click"
                | "right_click"
                | "move_mouse"
                | "scroll_mouse"
        ) {
            if let Some(map) = args.as_object_mut() {
                let action = match invoked.as_str() {
                    "mouse_click" => "click",
                    "move_mouse" => "move",
                    "scroll_mouse" => "scroll",
                    other => other,
                };
                map.insert("action".into(), Value::String(action.into()));
            }
        }
    }

    match build_call(&name, &args) {
        Some(Ok(call)) => ToolParse::Call(call),
        Some(Err(reason)) => {
            ToolParse::Failed(format!("инструмент {name}: {reason}, args: {shown}"))
        }
        None => ToolParse::Failed(format!(
            "инструмент {name} не поддерживается, args: {shown}"
        )),
    }
}

/// Имя инструмента и аргументы из сырого tool-блока — без проверки имени.
///
/// Нужно, когда модель выдумала инструмент: его имя может совпадать с
/// командой пользователя из commands.toml («Finder»), и тогда команду надо
/// выполнить, а не гуглить её название.
pub fn raw_call(text: &str) -> Option<(String, std::collections::HashMap<String, String>)> {
    let canon = crate::tools::tool_guard::canon_tags(text);
    let inner = extract_tool_inner(&canon).ok()?;
    let v: Value = json_value_lossy(inner).ok()?;
    let raw_name = ["name", "tool", "function", "action"]
        .iter()
        .find_map(|k| v.get(*k))
        .and_then(|x| x.as_str())?
        .trim()
        .to_string();
    if raw_name.is_empty() {
        return None;
    }
    let args = match extract_args(&v) {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    let args = args
        .into_iter()
        .filter_map(|(k, val)| {
            let text = match val {
                Value::String(s) => s,
                other => other.to_string(),
            };
            Some((k, text))
        })
        .collect();
    Some((raw_name, args))
}

/// Достаёт JSON из tool-блока. Закрывающий `</tool>` необязателен: генерация
/// часто останавливается ровно на `}}`, и токен может оборвать тег на `</`.
/// Поэтому при отсутствии тега берём первый сбалансированный JSON-объект.
pub(super) fn extract_tool_inner(text: &str) -> Result<&str, String> {
    let Some(start) = text.find("<tool>") else {
        return Err("нет tool-блока".into());
    };
    let after = &text[start + "<tool>".len()..];
    if let Some(end) = after.find("</tool>") {
        return Ok(after[..end].trim());
    }
    if let Some(json) = balanced_json(after) {
        return Ok(json.trim());
    }
    Err("tool-блок не закрыт </tool> (ответ обрезан)".into())
}

/// Разбор с починкой: если генерация оборвалась на середине JSON (например по
/// лимиту токенов), закрываем скобки и тег, и только потом разбираем.
pub fn parse_lenient(text: &str) -> ToolParse {
    let canon = crate::tools::tool_guard::canon_tags(text);
    let text: &str = &canon;
    let first = parse(text);
    if !matches!(first, ToolParse::Failed(_)) {
        return first;
    }
    // Оборванное посреди строки значение достраивать опасно: усечённый
    // `shell.cmd` или `file_write.content` — уже другая команда. Такие вызовы
    // исполняем только для безопасных инструментов (см. truncation_repair_ok).
    let cut_in_string = crate::tools::tool_guard::ends_inside_string(text);
    // Незакрытый тег уже обрабатывается в extract_tool_inner, здесь чиним
    // именно недописанный JSON: строку и скобки.
    let base = strip_dangling_close(text);
    for suffix in [
        "}",
        "}}",
        "\"}}",
        "}}}",
        "\"}}}",
        "</tool>",
        "}}</tool>",
        "\"}}</tool>",
        "\",\"args\":{}}</tool>",
    ] {
        let repaired = format!("{base}{suffix}");
        match parse(&repaired) {
            ToolParse::Failed(_) => continue,
            ToolParse::Call(call) if cut_in_string && !truncation_repair_ok(&call) => {
                return ToolParse::Failed(format!(
                    "ответ оборван внутри значения: {} не исполняю достроенным",
                    tool_name(&call)
                ));
            }
            other => return other,
        }
    }
    first
}

/// Инструменты, которые безопасно выполнить с достроенным обрывком: чтение,
/// поиск и открытие ссылки (адрес всё равно сверяется с выдачей поиска).
pub(super) fn truncation_repair_ok(call: &ToolCall) -> bool {
    matches!(
        call,
        ToolCall::OpenUrl { .. }
            | ToolCall::WebSearch { .. }
            | ToolCall::ReadPage { .. }
            | ToolCall::FileRead { .. }
            | ToolCall::FileList { .. }
            | ToolCall::FileSearch { .. }
            | ToolCall::FileGlob { .. }
            | ToolCall::UiRead
            | ToolCall::ScreenRead
            | ToolCall::SystemInfo
            | ToolCall::ClipboardRead
    )
}

/// Разбор «натурального» вызова, который модель печатает текстом (uzu не умеет
/// prefill, поэтому Qwen выдаёт свои нативные `web_search {"query":"..."}` без
/// обёртки `<tool>`; облачная модель — «[вызов: web_search {…}]»). Принимаем
/// ТОЛЬКО когда весь ответ — ровно один такой вызов с известным инструментом;
/// иначе это обычный текст и трогать его нельзя.
pub fn parse_bare(text: &str) -> ToolParse {
    let trimmed = strip_call_wrapper(text.trim());
    // Голый JSON-объект вызова: {"name":"…","args":{…}}.
    if trimmed.starts_with('{') {
        let canonical = format!("<tool>{trimmed}</tool>");
        if let ToolParse::Call(call) = parse_lenient(&canonical) {
            return ToolParse::Call(call);
        }
    }
    // Служебное слово перед именем («вызов:», «tool:») — метка модели, а не
    // часть вызова: без неё имя инструмента не находится.
    for candidate in [strip_call_label(trimmed), trimmed] {
        if let Some(call) = bare_call(candidate) {
            return ToolParse::Call(call);
        }
    }
    ToolParse::None
}

/// Тело «натурального» разбора: имя инструмента и JSON его аргументов.
pub(super) fn bare_call(text: &str) -> Option<ToolCall> {
    let brace = text.find('{')?;
    let name = text[..brace]
        .trim()
        .trim_end_matches(|c: char| c == '(' || c == ':' || c.is_whitespace())
        .trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    let after = &text[brace..];
    let obj = balanced_json(after)?;
    // После JSON — только пустота/пунктуация: «web_search {...} — нашёл» не вызов.
    let tail = after[obj.len()..]
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ',' | ';' | ')' | '('));
    if !tail.is_empty() {
        return None;
    }
    let canonical = format!("<tool>{{\"name\":\"{name}\",\"args\":{obj}}}</tool>");
    match parse_lenient(&canonical) {
        ToolParse::Call(call) => Some(call),
        _ => None,
    }
}

/// Обёртка вокруг вызова: квадратные скобки, скобки, кавычки, «ёлочки».
///
/// Облачная модель печатает вызов как «[вызов: music_control {…}]» — без
/// снятия обёртки имя инструмента не находится.
pub(super) fn strip_call_wrapper(text: &str) -> &str {
    let t = text.trim();
    pub(super) const PAIRS: &[(char, char)] = &[('[', ']'), ('(', ')'), ('«', '»'), ('"', '"')];
    for (open, close) in PAIRS {
        let mut chars = t.chars();
        let (Some(first), Some(last)) = (chars.next(), chars.next_back()) else {
            continue;
        };
        if first == *open && last == *close {
            let inner = &t[open.len_utf8()..t.len() - close.len_utf8()];
            if !inner.trim().is_empty() {
                return inner.trim();
            }
        }
    }
    t
}

/// Служебное слово перед именем инструмента: «вызов:», «tool:», «call:».
pub(super) fn strip_call_label(text: &str) -> &str {
    pub(super) const LABELS: &[&str] = &[
        "вызов",
        "tool",
        "call",
        "function",
        "действие",
        "инструмент",
        "команда",
    ];
    let t = text.trim();
    let Some((head, rest)) = t.split_once(':') else {
        return t;
    };
    if LABELS.contains(&head.trim().to_lowercase().as_str()) {
        rest.trim()
    } else {
        t
    }
}

/// Похож ли текст на вызов инструмента, который не разобрался.
///
/// Модель может напечатать вызов в чужом формате («[вызов: …]»). Такой
/// текст — не ответ пользователю, а застрявший вызов: его надо вернуть
/// модели в нашем формате, иначе задача останется невыполненной.
pub fn looks_like_call(text: &str) -> bool {
    natural_call(text).is_some()
}

/// Натуральный вызов в любом месте текста: имя известного инструмента и
/// JSON аргументов после него.
pub(super) fn natural_call(text: &str) -> Option<(String, String)> {
    let mut rest = text;
    while let Some(brace) = rest.find('{') {
        // Имя — последнее слово перед скобкой: «[вызов: music_control {…}».
        let name = rest[..brace]
            .split_whitespace()
            .last()
            .unwrap_or_default()
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '_')
            .to_string();
        if !name.is_empty()
            && let Some(obj) = balanced_json(&rest[brace..])
            && let Ok(args) = json_value_lossy(obj)
            && resolve_tool(&name, &args).is_some()
        {
            return Some((name, obj.to_string()));
        }
        rest = &rest[brace + 1..];
    }
    None
}

/// Убирает хвостовой обрывок закрывающего тега (`<`, `</`, `</t`, …, `</tool`).
pub(super) fn strip_dangling_close(text: &str) -> &str {
    pub(super) const TAG: &str = "</tool>";
    for len in (1..TAG.len()).rev() {
        if text.ends_with(&TAG[..len]) {
            return &text[..text.len() - len];
        }
    }
    text
}

/// Срезает все tool-блоки из текстового ответа.
///
/// Модель 2B иногда прикладывает к обычному текстовому ответу выдуманный
/// или битый `<tool>`-блок (даже когда вопрос не про действие) — в чате и
/// озвучке сырой JSON не нужен. Незакрытый блок режется вместе с хвостом.
pub fn strip_tool_blocks(text: &str) -> String {
    let canon = crate::tools::tool_guard::canon_tags(text);
    let text: &str = &canon;
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<tool>") {
        out.push_str(&rest[..start]);
        rest = &rest[start + "<tool>".len()..];
        match rest.find("</tool>") {
            Some(end) => rest = &rest[end + "</tool>".len()..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    let out = strip_dangling_close(&out);
    out.trim().to_string()
}

/// Канонические имена, которые умеет исполнять движок.
/// Строит `ToolCall` по каноническому имени. `None` — имени нет в движке,
/// `Some(Err)` — имя есть, но аргументы не распознаны.
pub(super) fn build_call(name: &str, args: &Value) -> Option<Result<ToolCall, String>> {
    // Плагины — динамическая часть реестра: имя вида plugin_<имя>,
    // состав известен только загрузчику плагинов.
    #[cfg(not(target_os = "ios"))]
    if crate::net::plugins::is_plugin_tool(name) {
        if crate::net::plugins::find(name).is_none() {
            return None;
        }
        return Some(Ok(ToolCall::PluginRun {
            tool: name.to_string(),
            args: args.clone(),
        }));
    }
    // Keep stale calls parseable only so execute_inner can reject them explicitly.
    // They must not be reinterpreted as application names or plugin requests.
    if name != "browser_js" && !crate::agent::KNOWN_NAMES.contains(&name) {
        return None;
    }
    Some(build(name, args))
}
