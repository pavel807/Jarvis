//! Conservative compound command grammar. Preserve the user's exact text for
//! inference. Do not split quotations, dictation, negations or ordinary lists.
fn normal(s: &str) -> String {
    s.to_lowercase()
        .replace('ё', "е")
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn quiet(s: &str) -> bool {
    let phrase = normal(s);
    let phrase = phrase.strip_prefix("пожалуйста ").unwrap_or(&phrase);
    let phrase = phrase.strip_suffix(" пожалуйста").unwrap_or(phrase);
    matches!(
        phrase,
        "замолчись"
            | "тише"
            | "хватит болтать"
            | "прекрати говорить"
            | "перестань болтать"
            | "замолчи"
            | "замолчи уже"
            | "помолчи"
            | "замолчать"
            | "тихо"
            | "стоп"
            | "не говори"
            | "не отвечай"
            | "хватит говорить"
            | "перестань говорить"
            | "остановись"
            | "без ответа"
            | "молча"
    )
}
pub fn alarm_stop(s: &str) -> bool {
    let clean = normal(s);
    let mut noun = false;
    let mut verb = false;
    for w in clean.split_whitespace() {
        match w {
            "будильник" | "будильника" | "будильники" | "будильнику" | "alarm" => {
                noun = true
            }
            "стоп"
            | "останови"
            | "отмени"
            | "сними"
            | "убери"
            | "выключи"
            | "отключи"
            | "заглуши"
            | "остановить"
            | "выключить"
            | "отключить"
            | "stop" => verb = true,
            "пожалуйста"
            | "сигнал"
            | "уже"
            | "сейчас"
            | "мой"
            | "этот"
            | "звонящий"
            | "джарвис"
            | "jarvis" => {}
            _ => return false,
        }
    }
    noun && verb
}
fn action(s: &str) -> bool {
    let clean = normal(s);
    quiet(s)
        || alarm_stop(s)
        || matches!(
            clean.split_whitespace().next(),
            Some(
                "открой"
                    | "запусти"
                    | "покажи"
                    | "закрой"
                    | "сверни"
                    | "разверни"
                    | "перейди"
                    | "поставь"
                    | "установи"
                    | "выключи"
                    | "включи"
                    | "останови"
                    | "отмени"
                    | "сделай"
                    | "найди"
                    | "поищи"
                    | "прочитай"
                    | "скажи"
                    | "расскажи"
                    | "объясни"
                    | "ответь"
                    | "засеки"
                    | "переключи"
                    | "прибавь"
                    | "убавь"
                    | "проверь"
                    | "заглуши"
                    | "нажми"
                    | "прокрути"
                    | "агент"
                    | "дайв"
                    | "подскажи"
                    | "сколько"
                    | "который"
            )
        )
}
pub fn clauses(input: &str) -> Vec<String> {
    let s = input.trim();
    let polite = ["пожалуйста, ", "пожалуйста ", "будь добр, ", "будь добр "];
    let s = polite
        .iter()
        .find_map(|p| {
            s.get(..p.len())
                .filter(|w| w.to_lowercase() == *p)
                .map(|_| s[p.len()..].trim_start())
        })
        .unwrap_or(s);
    let whole = || vec![input.trim().to_owned()];
    if s.len() > 4096 || !action(s) {
        return whole();
    }
    let mut pieces = Vec::new();
    let mut quote = None;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        if i < start {
            continue;
        }
        if let Some(end) = quote {
            if c == end {
                quote = None
            }
            continue;
        }
        if let Some(end) = match c {
            '«' => Some('»'),
            '“' => Some('”'),
            '„' => Some('“'),
            '"' | '`' => Some(c),
            '(' => Some(')'),
            _ => None,
        } {
            quote = Some(end);
            continue;
        }
        if !matches!(c, ',' | ';' | '.' | '!' | '?' | '\n' | ' ' | '—') {
            continue;
        }
        let left = s[start..i].trim();
        if left.is_empty() {
            continue;
        }
        let mut tail = s[i + c.len_utf8()..].trim_start();
        let lower = tail.to_lowercase();
        let join = [
            "а затем ",
            "и затем ",
            "а потом ",
            "и потом ",
            "после этого ",
            "затем ",
            "потом ",
            "далее ",
            "и ",
        ]
        .iter()
        .find(|p| lower.starts_with(**p));
        if let Some(prefix) = join {
            tail = tail[prefix.len()..].trim_start();
        } else if c == ' ' && !quiet(tail) {
            continue;
        }
        if !action(tail) || !action(left) {
            continue;
        }
        if left.ends_with(" не") || tail.starts_with("не ") && !quiet(tail) {
            continue;
        }
        // Retain tab, browser and contact context for the native driver.
        let key = normal(tail);
        if ["найди ", "поищи ", "нажми ", "прокрути "]
            .iter()
            .any(|w| key.starts_with(w))
            && [
                "открой ",
                "запусти ",
                "перейди ",
                "найди ",
                "агент ",
                "дайв ",
            ]
            .iter()
            .any(|w| normal(left).starts_with(w))
        {
            continue;
        }
        if c == ' '
            && join.is_none()
            && !["открой ", "запусти ", "включи ", "выключи "]
                .iter()
                .any(|w| normal(left).starts_with(w))
        {
            continue;
        }
        if matches!(
            normal(left).split_whitespace().next(),
            Some("скажи" | "прочитай" | "ответь")
        ) {
            continue;
        }
        if matches!(
            normal(left).split_whitespace().next(),
            Some(
                "скажи"
                    | "расскажи"
                    | "объясни"
                    | "прочитай"
                    | "ответь"
                    | "сколько"
                    | "который"
            )
        ) && join.is_none()
        {
            continue;
        }
        pieces.push(left.to_owned());
        start = s.len() - tail.len();
    }
    if quote.is_some() || pieces.is_empty() || start >= s.len() {
        return whole();
    }
    pieces.push(s[start..].trim().to_owned());
    pieces
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opens_and_listens() {
        for s in [
            "Открой браузер, замолчи",
            "Открой браузер и замолчи",
            "Открой браузер замолчи",
            "Открой браузер, а потом замолчи",
            "Пожалуйста, Открой браузер и замолчи",
        ] {
            assert_eq!(clauses(s), ["Открой браузер", "замолчи"]);
        }
        assert_eq!(
            clauses("открой Музыку, включи трек, затем замолчи").len(),
            3
        );
    }
    #[test]
    fn payloads_unchanged() {
        for s in [
            "скажи открой браузер и замолчи",
            "Напиши Маме: открой браузер, замолчи",
            "Скажи «открой браузер, замолчи»",
            "Открой телефон и найди контакт Мама",
            "найди на ютубе коты и собаки",
            "Почему ты говоришь, замолчи?",
            "Открой Safari, не закрывай его",
            "Объясни, как выключить будильник",
        ] {
            assert_eq!(clauses(s), [s]);
        }
        assert_eq!(
            clauses("Открой телефон и найди контакт Мама, замолчи"),
            ["Открой телефон и найди контакт Мама", "замолчи"]
        );
    }
    #[test]
    fn specific_alarm() {
        for s in [
            "Выключи будильник!",
            "пожалуйста, отключи сигнал будильника",
            "Стоп будильник",
            "Будильник выключи",
        ] {
            assert!(alarm_stop(s))
        }
        for s in [
            "не выключай будильник",
            "Расскажи как выключить будильник",
            "отмени таймер",
            "поставь будильник",
            "выключи музыку",
        ] {
            assert!(!alarm_stop(s))
        }
    }
}
