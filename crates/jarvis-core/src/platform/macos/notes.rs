//! Заметки и календарь macOS.
use super::apps::applescript_escape;
use super::apps::friendly_access_error;
use super::apps::osascript;

/// Новая заметка в «Заметках».
pub fn add_note(title: &str, body: &str) -> Result<String, String> {
    let script = format!(
        r#"tell application "Notes" to make new note with properties {{name:"{}", body:"{}"}}"#,
        applescript_escape(title),
        applescript_escape(body),
    );
    match osascript(&script) {
        Ok(_) => Ok(format!("Записал заметку «{title}»")),
        Err(e) => Err(format!(
            "Не удалось создать заметку: {}",
            friendly_access_error(&e)
        )),
    }
}

/// «ГГГГ-ММ-ДД» от модели → (год, месяц, день). Пусто или мусор — None.
pub(super) fn parse_iso_date(date: &str) -> Option<(i64, u32, u32)> {
    let parts: Vec<&str> = date.trim().split('-').collect();
    if parts.len() != 3 {
        return None;
    }
    let year = parts[0].trim().parse::<i64>().ok()?;
    let month = parts[1].trim().parse::<u32>().ok()?;
    let day = parts[2].trim().parse::<u32>().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || !(1970..=3000).contains(&year) {
        return None;
    }
    Some((year, month, day))
}

/// «ЧЧ:ММ» от модели → (часы, минуты). Пусто или мусор — None.
pub(super) fn parse_iso_time(time: &str) -> Option<(u32, u32)> {
    let parts: Vec<&str> = time.trim().split(':').collect();
    if parts.len() != 2 {
        return None;
    }
    let h = parts[0].trim().parse::<u32>().ok()?;
    let m = parts[1].trim().parse::<u32>().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    Some((h, m))
}

/// Событие в «Календаре»: сегодня/указанная дата, указанное время или
/// ближайший круглый час, длительность час. Дата не проверяется на
/// существование (31 февраля) — Calendar сам нормализует.
pub fn create_event(title: &str, date: &str, time: &str) -> Result<String, String> {
    // Дата: из модели или сегодня. «Сегодня» достаём из AppleScript, чтобы
    // не тянуть в рантайм работу с часовыми поясами.
    let date_setup = match parse_iso_date(date) {
        Some((y, m, d)) => {
            // День ставим первым: иначе 31-е число «перекатывает» месяц.
            format!(
                "set day of sd to 1\nset year of sd to {y}\nset month of sd to {m}\nset day of sd to {d}\n"
            )
        }
        None => String::new(),
    };
    let time_setup = match parse_iso_time(time) {
        Some((h, min)) => format!("set hours of sd to {h}\nset minutes of sd to {min}\n"),
        None => String::new(), // останется текущее время — сдвигаем на час ниже
    };
    let script = format!(
        r#"tell application "Calendar"
set sd to current date
{date_setup}{time_setup}set seconds of sd to 0
if {time_given} then
-- время задано явно, ничего не двигаем
else
set sd to sd + 3600 - (minutes of sd) * 60
end if
set ed to sd + 3600
tell calendar 1 to make new event with properties {{summary:"{title_e}", start date:sd, end date:ed}}
end tell"#,
        time_given = parse_iso_time(time).is_some(),
        title_e = applescript_escape(title),
    );
    match osascript(&script) {
        Ok(_) => Ok(format!("Создал событие «{title}» в Календаре")),
        Err(e) => Err(format!(
            "Не удалось создать событие: {}",
            friendly_access_error(&e)
        )),
    }
}

// =========================================================================
// Музыка: нативная «Музыка» и вкладки браузеров
// =========================================================================

