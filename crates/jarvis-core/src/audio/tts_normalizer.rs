//! Подготовка текста к озвучке: только снятие Markdown-разметки.
//!
//! Произношение не трогаем: OmniVoice сам читает числа, даты, «45-й»,
//! латиницу, аббревиатуры и смешанный текст. Любая подмена слов и цифр
//! до синтеза только портит чтение, поэтому здесь остаётся лишь структура:
//! заголовки, списки, ссылки, код и таблицы превращаются в обычные фразы.
//!
//! Транскрипт ASR не затрагивается: этот модуль стоит только на пути
//! LLM/сообщение → TTS.

/// Подготовить текст к синтезу: Markdown → плоская речь.
pub fn normalize(input: &str) -> String {
    markdown_to_speech(input)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------- Markdown

/// Сколько символов кода произносить вслух — остальное сворачивается.
const MAX_CODE_CHARS: usize = 200;

/// Структурная обработка Markdown → говоримый текст.
pub fn markdown_to_speech(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_code = false;
    let mut code: Vec<&str> = Vec::new();
    let mut list_started = false;

    for line in input.lines() {
        let trimmed = line.trim();

        // Блоки кода ```lang\n...\n```
        if let Some(rest) = trimmed.strip_prefix("```") {
            if in_code {
                // Закрывающая строка: выверить накопленный код.
                let body = code.join("\n");
                in_code = false;
                code.clear();
                emit_code(&mut out, &body, rest);
                out.push(' ');
            } else {
                in_code = true;
                code.clear();
            }
            continue;
        }
        if in_code {
            code.push(line);
            continue;
        }

        // Пустая строка — разрыв секции.
        if trimmed.is_empty() {
            list_started = false;
            continue;
        }

        // Горизонтальная линия — пропуск.
        if trimmed.len() >= 3
            && trimmed
                .chars()
                .all(|c| matches!(c, '-' | '=' | '*' | '_' | ' '))
        {
            continue;
        }

        // Заголовки: «## Заголовок» → «Заголовок.» с паузой после точки.
        if let Some(rest) = trimmed.strip_prefix('#') {
            let heading = rest.trim_start_matches('#').trim();
            if !heading.is_empty() {
                if out.ends_with(' ') {
                    out.pop();
                }
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&inline_markdown(heading));
                out.push_str(". ");
            }
            list_started = false;
            continue;
        }

        // Списки: «- пункт», «* пункт», «1. пункт».
        let bullet = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("• "));
        let ordered = ordered_list_item(trimmed);
        if let Some(item) = bullet.or(ordered) {
            if !list_started {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str("Пункты: ");
                list_started = true;
            } else {
                out.push_str(", ");
            }
            out.push_str(&inline_markdown(item.trim_end_matches(['.', ';']).trim()));
            continue;
        }
        list_started = false;

        // Таблица: «| a | b |» → каждая строка «a — b».
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            let cells: Vec<&str> = trimmed[1..trimmed.len() - 1]
                .split('|')
                .map(str::trim)
                .collect();
            if cells
                .iter()
                .all(|c| c.chars().all(|ch| ch == '-' || ch == ':' || ch == ' '))
            {
                continue; // строка-разделитель
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&cells.join(" — "));
            out.push_str(". ");
            continue;
        }

        // Цитаты: «> текст» → просто текст.
        let quote = trimmed.strip_prefix("> ");
        if let Some(q) = quote {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&inline_markdown(q));
            out.push(' ');
            continue;
        }

        // Обычный абзац.
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&inline_markdown(trimmed));
        out.push(' ');
    }
    if in_code && !code.is_empty() {
        // Незакрытый код-блок — тоже сворачиваем по правилам кода.
        let body = code.join("\n");
        emit_code(&mut out, &body, "");
    }
    out.trim().to_string()
}

/// Элемент нумерованного списка: «1. пункт», «2) пункт».
fn ordered_list_item(line: &str) -> Option<&str> {
    let mut chars = line.chars();
    let first = chars.next()?;
    if !first.is_ascii_digit() {
        return None;
    }
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))
}

/// Код: короткий — читаем как есть, длинный — сворачиваем.
fn emit_code(out: &mut String, body: &str, _lang: &str) {
    let single_line = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if single_line.len() <= MAX_CODE_CHARS {
        out.push_str("Код: ");
        out.push_str(&inline_markdown(&single_line));
        out.push('.');
    } else {
        out.push_str("Здесь фрагмент кода.");
    }
}

/// Внутристрочные конструкции: **жирный**, *курсив*, `код`,
/// [текст](ссылка), ![alt](img).
fn inline_markdown(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        // Ссылки и картинки: [text](url), ![alt](url)
        if chars[i] == '[' || (chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '[') {
            if let Some((text, rest)) = link_text(&chars, i) {
                let text = text.trim();
                if !text.is_empty() {
                    if !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                    out.push_str(text);
                }
                i = rest;
                continue;
            }
        }
        // Код в строке: `...`
        if chars[i] == '`' {
            if let Some(end) = find_char(&chars, i + 1, '`') {
                let code: String = chars[i + 1..end].iter().collect();
                if !code.trim().is_empty() {
                    if !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                    out.push_str(code.trim());
                }
                i = end + 1;
                continue;
            }
        }
        // **жирный**, *курсив*, _курсив_
        if chars[i] == '*' || chars[i] == '_' {
            let double = i + 1 < chars.len() && chars[i + 1] == chars[i];
            let marker = if double { 2 } else { 1 };
            if let Some(end) = find_substring(&chars, i + marker, &vec![chars[i]; marker]) {
                let inner: String = chars[i + marker..end].iter().collect();
                if !inner.trim().is_empty() {
                    out.push_str(inner.trim());
                    out.push(' ');
                }
                i = end + marker;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    // Остаточные одиночные '`' и '*': подчистить, чтобы не читались.
    out.trim()
        .replace('`', "")
        .replace('*', "")
        .trim()
        .to_string()
}

/// Текст ссылки/картинки: возвращает (текст, индекс после закрывающей скобки).
fn link_text(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut i = start;
    if chars[i] == '!' {
        i += 1;
    }
    if chars.get(i) != Some(&'[') {
        return None;
    }
    let close = find_char(chars, i + 1, ']')?;
    // за ] должна идти (url)
    if chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let url_close = find_char(chars, close + 2, ')')?;
    let text: String = chars[i + 1..close].iter().collect();
    Some((text, url_close + 1))
}

fn find_char(chars: &[char], from: usize, c: char) -> Option<usize> {
    (from..chars.len()).find(|&i| chars[i] == c)
}

fn find_substring(chars: &[char], from: usize, pattern: &[char]) -> Option<usize> {
    (from..chars.len())
        .position(|i| {
            pattern
                .iter()
                .enumerate()
                .all(|(k, p)| chars.get(i + k) == Some(p))
        })
        .map(|p| p + from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_headings_and_lists() {
        let md = "# Утро\n\n## Погода\n- Дождь\n- Ветер\n\n1. Первый\n2. Второй";
        let speech = markdown_to_speech(md);
        assert!(speech.contains("Утро."));
        assert!(speech.contains("Погода."));
        assert!(speech.contains("Пункты: Дождь, Ветер"));
        assert!(speech.contains("Первый, Второй"));
        assert!(!speech.contains('#'));
    }

    #[test]
    fn markdown_links_and_code() {
        let md = "Смотри [документацию](https://example.com) и `cargo build`.\n\n```rust\nlet длинный = 1;\n```\n\n**Важно**: не читать звёздочки.";
        let speech = markdown_to_speech(md);
        assert!(speech.contains("Смотри документацию и cargo build."));
        assert!(speech.contains("Код: let длинный = 1;"));
        assert!(speech.contains("Важно"));
        assert!(!speech.contains('*'));
        assert!(!speech.contains('`'));
        assert!(!speech.contains("example.com"));
    }

    #[test]
    fn long_code_collapsed() {
        let body = "let x = 1; ".repeat(40);
        let md = format!("```\n{body}```");
        let speech = markdown_to_speech(&md);
        assert!(speech.contains("фрагмент кода"));
        assert!(!speech.contains("let x"));
    }

    #[test]
    fn numbers_and_latin_pass_through_untouched() {
        // Произношение — забота модели: «45-й», версии и латиница
        // не переписываются до синтеза.
        assert_eq!(normalize("Сегодня 45-й день"), "Сегодня 45-й день");
        assert_eq!(normalize("Версия 2.1.3"), "Версия 2.1.3");
        assert_eq!(normalize("Открой GitHub"), "Открой GitHub");
    }
}
