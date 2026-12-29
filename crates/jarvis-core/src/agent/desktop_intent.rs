//! An opt-in path for the local GPUI client. No handlers, metadata or
//! other UI state are retained by the voice engine.
use std::sync::atomic::{AtomicBool, Ordering};
static DESKTOP: AtomicBool = AtomicBool::new(false);
pub fn enable() {
    DESKTOP.store(true, Ordering::Release);
}
pub(crate) fn resolve(text: &str) -> Option<(&'static str, Option<String>)> {
    if !DESKTOP.load(Ordering::Acquire) {
        return None;
    }
    if let Some(task) = dive_request(text) {
        return Some(("dive", task));
    }
    media(text).or_else(|| shortcut(text).map(|name| (name, None)))
}
fn shortcut(text: &str) -> Option<&'static str> {
    let s = text
        .trim_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation())
        .to_lowercase();
    let command = s
        .strip_prefix("джарвис ")
        .or_else(|| s.strip_prefix("джарвис, "))
        .unwrap_or(&s);
    Some(match command {
        "открой остров" | "раскрой остров" | "покажи остров" | "открой динамический остров" => {
            "island"
        }
        "сверни остров" | "закрой остров" | "убери остров" => {
            "collapse"
        }
        "покажи пульт" | "открой пульт" | "открой плеер на острове" => {
            "remote"
        }
        "что играет" | "что сейчас играет" | "какая песня играет" | "какой трек играет" => {
            "identify"
        }
        "открой задачи" | "покажи задачи" | "открой список задач" => {
            "tasks"
        }
        "запусти фокус" | "начни фокус" | "начни фокус на 25 минут" => {
            "focus"
        }
        "запусти секундомер" | "включи секундомер" => {
            "watch_start"
        }
        "останови секундомер" | "поставь секундомер на паузу" => {
            "watch_stop"
        }
        "сбрось секундомер" => "watch_reset",
        _ => return None,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_commands() {
        assert_eq!(shortcut("Джарвис, что сейчас играет?"), Some("identify"));
        assert_eq!(shortcut("Открой остров."), Some("island"));
        assert_eq!(shortcut("Сверни остров"), Some("collapse"));
        assert_eq!(shortcut("Поставь секундомер на паузу"), Some("watch_stop"));
    }
    #[test]
    fn unrelated_queries_pass_through() {
        assert_eq!(shortcut("Найди остров на карте"), None);
        assert_eq!(shortcut("Что играет в театре сегодня?"), None);
        assert_eq!(shortcut("Скажи как запустить секундомер"), None);
    }
}

// Restrict the fast path to complete commands. In particular, "пауза"
// without a player noun is already reserved for the assistant.
fn media(text: &str) -> Option<(&'static str, Option<String>)> {
    let s = text
        .trim()
        .trim_end_matches(['.', '!', '?', ','])
        .to_lowercase()
        .replace('ё', "е");
    let command = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let command = command
        .strip_prefix("джарвис, ")
        .or_else(|| command.strip_prefix("джарвис "))
        .unwrap_or(&command);
    let action = match command {
        "поставь трек на паузу"
        | "поставь на паузу музыку"
        | "приостанови музыку"
        | "поставь музыку на паузу"
        | "останови музыку"
        | "пауза музыки"
        | "пауза плеера" => "player_pause",
        "продолжи музыку"
        | "продолжай музыку"
        | "возобнови музыку"
        | "сними музыку с паузы"
        | "включи музыку"
        | "запусти музыку" => "player_play",
        "следующий трек"
        | "включи следующий трек"
        | "следующая песня"
        | "переключи трек"
        | "переключи музыку" => "player_next",
        "предыдущий трек" | "включи предыдущий трек" | "предыдущая песня" => {
            "player_previous"
        }
        "перемотай на 10 секунд вперед"
        | "на 10 секунд вперед"
        | "на десять секунд вперед"
        | "перемотай на десять секунд вперед"
        | "перемотай вперед на 10 секунд"
        | "перемотай вперед на десять секунд" => "player_forward",
        "перемотай на 10 секунд назад"
        | "на 10 секунд назад"
        | "на десять секунд назад"
        | "перемотай на десять секунд назад"
        | "перемотай назад на 10 секунд"
        | "перемотай назад на десять секунд" => "player_back",
        "сделай громче"
        | "добавь громкость"
        | "увеличь громкость"
        | "громче"
        | "сделай музыку громче" => "sound_up",
        "сделай тише" | "убавь громкость" | "уменьши громкость" | "тише" | "сделай музыку тише" => {
            "sound_down"
        }
        "выключи звук" | "отключи звук" | "выключи системный звук" | "убери звук" => {
            "sound_mute"
        }
        "включи звук" | "верни звук" | "включи системный звук" => {
            "sound_unmute"
        }
        "какая громкость" | "какая сейчас громкость" => {
            "sound_read"
        }
        _ => {
            let value = [
                "громкость ",
                "поставь громкость ",
                "установи громкость ",
                "сделай громкость ",
            ]
            .iter()
            .find_map(|prefix| command.strip_prefix(prefix))?;
            let value = value.strip_prefix("на ").unwrap_or(value);
            let value = [" процентов", " процента", " процент", "%"]
                .iter()
                .find_map(|suffix| value.strip_suffix(suffix))
                .unwrap_or(value)
                .trim();
            let percent = percent(value)?;
            return Some(("sound_set", Some(percent.to_string())));
        }
    };
    Some((action, None))
}
pub(crate) fn percent(text: &str) -> Option<u8> {
    if text.bytes().all(|n| n.is_ascii_digit()) {
        return text.parse::<u8>().ok().filter(|v| *v <= 100);
    }
    let small = [
        "ноль",
        "один",
        "два",
        "три",
        "четыре",
        "пять",
        "шесть",
        "семь",
        "восемь",
        "девять",
        "десять",
        "одиннадцать",
        "двенадцать",
        "тринадцать",
        "четырнадцать",
        "пятнадцать",
        "шестнадцать",
        "семнадцать",
        "восемнадцать",
        "девятнадцать",
    ];
    if let Some(i) = small.iter().position(|v| *v == text) {
        return Some(i as u8);
    }
    if text == "сто" {
        return Some(100);
    }
    let (a, b) = text.split_once(' ').unwrap_or((text, ""));
    let tens = [
        "двадцать",
        "тридцать",
        "сорок",
        "пятьдесят",
        "шестьдесят",
        "семьдесят",
        "восемьдесят",
        "девяносто",
    ];
    let t = tens.iter().position(|v| *v == a)? as u8 + 2;
    let units = if b.is_empty() {
        0
    } else {
        small[1..10].iter().position(|v| *v == b)? as u8 + 1
    };
    Some(t * 10 + units)
}
#[cfg(test)]
mod media_tests {
    use super::*;
    #[test]
    fn voice_prefix_and_seek() {
        assert_eq!(
            media("Джарвис, перемотай на десять секунд вперёд."),
            Some(("player_forward", None))
        );
        assert_eq!(
            media("Джарвис на десять секунд назад"),
            Some(("player_back", None))
        );
        assert_eq!(
            media("Джарвис, громкость на сорок пять процентов!"),
            Some(("sound_set", Some("45".into())))
        );
    }
    #[test]
    fn absolute_volume() {
        for n in 0..=100 {
            assert_eq!(
                media(&format!("Поставь громкость на {n}%.")),
                Some(("sound_set", Some(n.to_string())))
            );
        }
        assert_eq!(
            media("Громкость сорок пять процентов"),
            Some(("sound_set", Some("45".into())))
        );
        for s in [
            "громкость 110",
            "громкость -1",
            "громкость сорок пять два",
            "громкость на",
            "какая громкость у записи",
        ] {
            assert!(media(s).is_none());
        }
    }
    #[test]
    fn assistant_and_player_are_separate() {
        assert_eq!(
            media("Поставь музыку на паузу!"),
            Some(("player_pause", None))
        );
        assert_eq!(media("включи звук"), Some(("sound_unmute", None)));
        assert_eq!(media("следующий трек"), Some(("player_next", None)));
        assert_eq!(
            media("перемотай вперёд на 10 секунд"),
            Some(("player_forward", None))
        );
        assert!(media("поставь на паузу").is_none());
        assert!(media("почему не работает следующий трек").is_none());
    }
}

fn dive_request(text: &str) -> Option<Option<String>> {
    let trimmed = text.trim().trim_end_matches(['.', '!', '?']);
    let (head, rest) = trimmed
        .split_once(char::is_whitespace)
        .unwrap_or((trimmed, ""));
    let task = match head.trim_end_matches([',', ':']).to_lowercase().as_str() {
        "дайв" | "dive" => rest.trim(),
        "открой" if matches!(rest.to_lowercase().as_str(), "дайв" | "dive") => "",
        _ => return None,
    };
    Some((!task.is_empty()).then(|| task.to_owned()))
}
#[cfg(test)]
#[test]
fn dive_only_explicit() {
    assert_eq!(
        dive_request("Дайв, открой заметки."),
        Some(Some("открой заметки".into()))
    );
    assert_eq!(dive_request("открой Dive"), Some(None));
    assert_eq!(dive_request("что такое дайв"), None);
}

pub(crate) fn enabled() -> bool {
    DESKTOP.load(Ordering::Acquire)
}
