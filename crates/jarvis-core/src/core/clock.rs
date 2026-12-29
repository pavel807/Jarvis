//! Speak local civil time without relying on a TTS engine to interpret digits.
use chrono::Timelike;

pub(crate) fn now() -> String {
    spoken(chrono::Local::now().time())
}

fn spoken(time: chrono::NaiveTime) -> String {
    let hour = time.hour();
    let minute = time.minute();
    match (hour, minute) {
        (0, 0) => "Сейчас полночь.".into(),
        (12, 0) => "Сейчас полдень.".into(),
        _ => {
            let hours = unit(hour, false, ("час", "часа", "часов"));
            if minute == 0 {
                format!("Сейчас ровно {hours}.")
            } else {
                let minutes = unit(minute, true, ("минута", "минуты", "минут"));
                format!("Сейчас {hours} {minutes}.")
            }
        }
    }
}

fn unit(n: u32, feminine: bool, forms: (&str, &str, &str)) -> String {
    let tens = match n {
        20..=29 => "двадцать",
        30..=39 => "тридцать",
        40..=49 => "сорок",
        50..=59 => "пятьдесят",
        _ => "",
    };
    let rest = if n < 20 { n } else { n % 10 };
    let word = match rest {
        0 if n == 0 => "ноль",
        0 => "",
        1 if feminine => "одна",
        1 => "один",
        2 if feminine => "две",
        2 => "два",
        3 => "три",
        4 => "четыре",
        5 => "пять",
        6 => "шесть",
        7 => "семь",
        8 => "восемь",
        9 => "девять",
        10 => "десять",
        11 => "одиннадцать",
        12 => "двенадцать",
        13 => "тринадцать",
        14 => "четырнадцать",
        15 => "пятнадцать",
        16 => "шестнадцать",
        17 => "семнадцать",
        18 => "восемнадцать",
        _ => "девятнадцать",
    };
    let noun = match rest {
        1 => forms.0,
        2..=4 => forms.1,
        _ => forms.2,
    };
    match (tens, word) {
        ("", _) => format!("{word} {noun}"),
        (_, "") => format!("{tens} {noun}"),
        _ => format!("{tens} {word} {noun}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_uses_russian_gender_and_declension() {
        for (hour, minute, expected) in [
            (0, 0, "полночь"),
            (12, 0, "полдень"),
            (1, 0, "ровно один час"),
            (21, 2, "двадцать один час две минуты"),
            (2, 11, "два часа одиннадцать минут"),
            (11, 21, "одиннадцать часов двадцать одна минута"),
            (23, 50, "двадцать три часа пятьдесят минут"),
        ] {
            assert_eq!(
                spoken(chrono::NaiveTime::from_hms_opt(hour, minute, 0).unwrap()),
                format!("Сейчас {expected}.")
            );
        }
    }
}
