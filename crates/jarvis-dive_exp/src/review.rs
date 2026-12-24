//! Only a reviewed, typed action can cross the boundary into desktop input.
use crate::{
    commands::{Parsed, parse_line},
    safety::gate::{SafetyGate, Verdict},
    types::Command,
};
#[derive(Clone, Debug)]
pub struct Proposal {
    pub command: Command,
    pub elevated: bool,
}
pub fn review(line: &str, goal: &str) -> Result<Proposal, String> {
    let line = line.trim();
    if line.lines().count() != 1
        || line.len() > 4096
        || line
            .chars()
            .any(|ch| ch.is_control() || crate::ui::elements::is_format_char(ch))
    {
        return Err("Ожидается один видимый шаг".into());
    }
    let command = match parse_line(line, 0, None, None) {
        Some(Parsed::Command(c)) => c,
        Some(Parsed::Rejected(r)) => return Err(r.reason),
        _ => return Err("Планировщик не вернул команду".into()),
    };
    let args = &command.args;
    match command.verb.as_str() {
        "open" => {
            let name = args["text"].as_str().unwrap_or("").trim();
            if name.is_empty()
                || name.len() > 120
                || !name.starts_with(char::is_alphanumeric)
                || !name
                    .chars()
                    .all(|c| c.is_alphanumeric() || " .-+_()".contains(c))
                || name.contains("..")
            {
                return Err("Укажите только название приложения".into());
            }
        }
        "type" => {
            let s = args["text"].as_str().unwrap_or("");
            if s.is_empty()
                || s.chars()
                    .any(|c| c.is_control() || crate::ui::elements::is_format_char(c))
            {
                return Err("Для ввода нужна одна строка обычного текста".into());
            }
        }
        "move" | "double" | "click" | "scroll" => {
            for key in ["x", "y"] {
                if !args[key].as_i64().is_some_and(|x| (0..=32767).contains(&x)) {
                    return Err("Координата вне экрана".into());
                }
            }
            if args["count"].as_i64().unwrap_or(1) > 3 {
                return Err("Максимум три клика".into());
            }
        }
        "press" | "done" | "say" => {}
        _ => {
            return Err(format!(
                "Действие «{}» недоступно в пошаговом режиме",
                command.verb
            ));
        }
    }
    let (verdict, _) = SafetyGate::new().assess_full(&command, None, None, goal);
    if verdict == Verdict::Deny {
        return Err("Действие отклонено правилами Dive".into());
    }
    Ok(Proposal {
        command,
        elevated: verdict == Verdict::Ask,
    })
}
pub fn shortcut(goal: &str) -> Option<String> {
    let s = goal.trim();
    let (op, body) = s.split_once(char::is_whitespace).unwrap_or((s, ""));
    let body = body.trim();
    let action = match op.to_lowercase().as_str() {
        "открой" | "запусти" => "open",
        "введи" | "напечатай" => "type",
        "нажми" if !body.contains(' ') && body.is_ascii() => "press",
        "move" | "click" | "double" | "scroll" | "press" | "open" | "type" => {
            return Some(s.to_owned());
        }
        _ => return None,
    };
    Some(if action == "press" {
        format!("press {body}")
    } else {
        format!("{action} \"{body}\"")
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actionable() {
        for s in [
            "открой Блокнот",
            "напечатай Добрый день",
            "нажми enter",
            "click 240 340",
            "double 90 40",
            "scroll 42 100 0 -3",
            "press ctrl+c",
        ] {
            let l = shortcut(s).unwrap();
            assert!(review(&l, s).is_ok(), "{l}: {:?}", review(&l, s));
        }
    }
    #[test]
    fn rejects_ambiguous_or_unsupported() {
        for s in [
            "click 5 5\npress enter",
            "shell exit",
            "open \"/tmp/abc\"",
            "open \"https://example.org\"",
            "hold ctrl",
            "type \"a\u{202e}b\"",
            "click -4 5",
        ] {
            assert!(review(s, s).is_err(), "{s}");
        }
    }
}

/// Only an explicit prefix makes the arrow a separator. A plain typing
/// request is always a single action. Never split the model's output.
pub fn next_step(goal: &str, completed: usize) -> Result<Option<(String, usize)>, String> {
    let Some((prefix, body)) = goal.split_once(':') else {
        return Ok(None);
    };
    if !matches!(prefix.trim().to_lowercase().as_str(), "шаги" | "steps") {
        return Ok(None);
    }
    let steps = body.split('→').map(str::trim).collect::<Vec<_>>();
    if steps.len() > 12 || steps.iter().any(|s| s.is_empty()) {
        return Err("Укажите до 12 непустых шагов через →".into());
    }
    if completed >= steps.len() {
        return Err("Все шаги выполнены. Начните новую задачу.".into());
    }
    Ok(Some((steps[completed].into(), steps.len())))
}
#[cfg(test)]
mod sequence_tests {
    use super::*;
    #[test]
    fn no_implicit_batch() {
        assert_eq!(next_step("type \"A → B\"", 0).unwrap(), None);
        assert_eq!(
            next_step("Шаги: открой Блокнот → введи Привет", 1).unwrap(),
            Some(("введи Привет".into(), 2))
        );
        assert!(next_step("Шаги: press a → ", 0).is_err());
        assert!(next_step("steps: press a", 1).is_err());
    }
    #[test]
    fn parsed_fields_match_executor() {
        for line in [
            "click 20 30",
            "double 20 30",
            "move 20 30",
            "scroll 20 30 0 -3",
        ] {
            let cmd = review(line, line).unwrap().command;
            assert_eq!(cmd.args["x"], 20);
            assert_eq!(cmd.args["y"], 30);
            if cmd.verb == "scroll" {
                assert_eq!(cmd.args["dy"], -3);
                assert_eq!(cmd.args["dx"], 0)
            }
            if cmd.verb == "click" {
                assert_eq!(cmd.args["count"], 1)
            }
        }
        let cmd = review("press ctrl+c", "").unwrap().command;
        assert_eq!(cmd.args["keys"].as_array().unwrap().len(), 2);
        assert_eq!(
            review("type \"Привет\"", "").unwrap().command.args["text"],
            "Привет"
        );
    }
}
