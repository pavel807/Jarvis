//! Сообщения и контакты macOS: Контакты, Сообщения.
use super::apps::app_running;
use super::apps::applescript_escape;
use super::apps::friendly_access_error;
use super::apps::osascript;
use std::process::Command;
use std::time::Duration;

// =========================================================================
// Нативные приложения: Сообщения, Заметки, Календарь
// =========================================================================
/// Найти адресата: имя → (имя для ответа, адрес для отправки).
///
/// Сначала ищем РЕАЛЬНОГО контакта среди тех, с кем есть переписка:
/// «Вове» → «Вова Афанасьев» + его handle. Отправлять имя «как есть»
/// нельзя — «Сообщения» такого адресата не ищут, а заводят пустого, и
/// сообщение уходит в никуда.
pub(super) fn resolve_recipient(to: &str) -> Result<(String, String), String> {
    let trimmed = to.trim();
    let buddies = messages_buddies().unwrap_or_default();

    // 1. Переписка в «Сообщениях»: «Вове» → «Вова Афанасьев» + его handle.
    let found = messages_buddy_matching(&buddies, trimmed)
        // 2. Адрес назван прямо: телефон или почта. «Сообщения» хранят его
        //    с префиксом («e:», «p:»), а человек называет без — ищем без
        //    префикса, отправляем по handle как есть.
        .or_else(|| messages_address_matching(&buddies, trimmed));

    match found {
        Some(hit) => Ok(hit),
        None => {
            // 3. Адреса в переписке нет — отправляем как есть: так
            //    начинается разговор с новым номером.
            if looks_like_address(trimmed) {
                Ok((trimmed.to_string(), trimmed.to_string()))
            } else {
                // 4. Переписки нет — ищем контакт в «Контактах» macOS: там
                //    есть телефон, по которому переписку можно начать.
                match contacts_people_matching(trimmed) {
                    Some((name, phone)) if !phone.is_empty() => Ok((name, normalize_phone(&phone))),
                    _ => Err(format!(
                        "не нашёл контакта «{trimmed}»{}",
                        known_buddies_hint(&buddies)
                    )),
                }
            }
        }
    }
}

/// Отправить сообщение через «Сообщения» (iMessage). Адресат — имя контакта,
/// email или телефон Apple ID. Отказы честные: нет аккаунта iMessage, нет
/// доступа к контакту, нет разрешения на автоматизацию.
pub fn send_message(to: &str, text: &str) -> Result<String, String> {
    let (who, address) = resolve_recipient(to)?;
    let script = send_script(&address, text);
    match osascript(&script) {
        Ok(_) => Ok(format!("Отправил сообщение {who}")),
        Err(e) => {
            let lower = e.to_lowercase();
            if lower.contains("can't get") || lower.contains("participant") {
                Err(format!(
                    "Не нашёл «{who}» в Сообщениях: нужен телефон, почта или точное имя контакта"
                ))
            } else {
                Err(format!(
                    "Не удалось отправить: {}",
                    friendly_access_error(&e)
                ))
            }
        }
    }
}

/// Контакты, которым можно написать: те, с кем есть переписка в
/// «Сообщениях», и контакты macOS. Пусто, если к приложениям нет доступа.
pub fn known_contacts() -> Vec<String> {
    // В юнит-тестах в «Сообщения» и «Контакты» не ходим: AppleScript там
    // требует разрешений на автоматизацию и тормозит прогон.
    #[cfg(test)]
    {
        Vec::new()
    }
    #[cfg(not(test))]
    {
        let mut names: Vec<String> = Vec::new();
        if let Ok(buddies) = messages_buddies() {
            names.extend(buddies.into_iter().map(|(name, _)| name));
        }
        if let Ok(people) = contacts_people() {
            names.extend(people.into_iter().map(|(name, _)| name));
        }
        names
    }
}

/// Тело AppleScript для отправки сообщения контакту.
///
/// Адресат ищется по адресу (телефону или почте), а не по имени: по имени
/// Messages контакт не находит, а создаёт пустого адресата с именем вместо
/// телефона, и сообщение уходит в никуда. Сначала пробуем iMessage-аккаунт,
/// потом остальные — SMS и RCS умеют то же самое.
pub(super) fn send_script(address: &str, text: &str) -> String {
    let (to_e, text_e) = (applescript_escape(address), applescript_escape(text));
    format!(
        r#"tell application "Messages"
set p to missing value
try
set svc to 1st service whose service type = iMessage
set p to participant "{to_e}" of svc
end try
if p is missing value then
repeat with a in accounts
try
set p to participant "{to_e}" of a
end try
if p is not missing value then exit repeat
end repeat
end if
if p is missing value then error "participant not found" number 1000
send "{text_e}" to p
end tell"#
    )
}

/// Контакты macOS: имя → телефон. Нужны, чтобы начать переписку с тем,
/// с кем её ещё не было.
///
/// Незапущенные «Контакты» на AppleScript не отвечают («-600 Application
/// isn't running»), поэтому приложение поднимаем заранее.
pub(super) fn contacts_people() -> Result<Vec<(String, String)>, String> {
    ensure_contacts_running();
    let script = r#"tell application "Contacts"
set out to ""
repeat with p in people
set nm to ""
try
set nm to (name of p) as string
end try
if nm is not "" and nm is not "missing value" then
set ph to ""
try
set ph to (value of phone 1 of p) as string
end try
set out to out & nm & tab & ph & linefeed
end if
end repeat
return out
end tell"#;
    let raw = osascript(script).map_err(|e| friendly_access_error(&e))?;
    Ok(raw
        .lines()
        .filter_map(|line| {
            let (name, phone) = line.split_once('\t')?;
            Some((name.trim().to_string(), phone.trim().to_string()))
        })
        .collect())
}

/// Поднять «Контакты», если они не запущены.
///
/// Без запущенного приложения список контактов недоступен, а нужен он,
/// чтобы найти телефон того, с кем переписки ещё не было.
pub(super) fn ensure_contacts_running() {
    if app_running("Contacts") {
        return;
    }
    let _ = Command::new("open").args(["-g", "-a", "Contacts"]).status();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(100));
        if app_running("Contacts") {
            return;
        }
    }
}

/// Телефон в виде, который понимает «Сообщения»: без пробелов и скобок.
pub(super) fn normalize_phone(phone: &str) -> String {
    let cleaned: String = phone
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '+')
        .collect();
    if cleaned.is_empty() {
        phone.trim().to_string()
    } else {
        cleaned
    }
}

/// Для предпросмотра звонка нельзя использовать нечёткий поиск или первый из нескольких номеров.
pub(crate) fn unique_contact_number(name: &str) -> Result<String, String> {
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err("Уточните имя контакта.".into());
    }
    let script = format!(
        r#"tell application "Contacts"
set hits to every person whose name is "{}"
if (count of hits) is not 1 then return "ambiguous"
set nums to value of every phone of (item 1 of hits)
if (count of nums) is not 1 then return "choose"
return item 1 of nums
end tell"#,
        applescript_escape(name)
    );
    let raw = osascript(&script).map_err(|_| "Проверьте доступ Jarvis к приложению «Контакты».")?;
    match raw.as_str() {
        "ambiguous" => Err("Нужна одна карточка с точным именем. Уточните контакт.".into()),
        "choose" => Err("В карточке нет единственного номера. Выберите номер вручную.".into()),
        _ if raw
            .chars()
            .all(|c| c.is_ascii_digit() || "+ ()-\u{a0}‑".contains(c))
            && (7..=15).contains(&raw.chars().filter(char::is_ascii_digit).count()) =>
        {
            Ok(raw)
        }
        _ => Err("Проверьте формат номера в карточке контакта.".into()),
    }
}

/// Контакт из «Контактов» macOS по имени (вместе с телефоном).
pub(super) fn contacts_people_matching(name: &str) -> Option<(String, String)> {
    let people = contacts_people().ok()?;
    let names: Vec<&str> = people.iter().map(|(n, _)| n.as_str()).collect();
    let hit = crate::core::contacts::match_contact(name, names)?;
    people
        .iter()
        .find(|(n, _)| n == hit)
        .map(|(n, p)| (n.clone(), p.clone()))
}

/// Участники «Сообщений»: имя и handle (телефон или почта).
///
/// Список берём из `every participant`: старый `buddies of service` на
/// текущей macOS падает с «-1700 Can't make buddies of item 1 of every
/// account into type specifier», а участники — это ровно те адресаты, с кем
/// есть переписка. Handle — единственный рабочий адрес: телефон
/// («+79652574794»), почта («e:…@…», «p:+7…»). Отправлять по имени нельзя:
/// «Сообщения» такого адресата не ищут, а заводят пустую запись с именем
/// вместо телефона, и сообщение уходит в никуда.
pub fn messages_buddies() -> Result<Vec<(String, String)>, String> {
    let script = r#"tell application "Messages"
set out to ""
repeat with p in every participant
set hnd to ""
try
set hnd to (handle of p) as string
end try
if hnd is not "" then
set nm to ""
try
set nm to (name of p) as string
end try
set out to out & nm & tab & hnd & linefeed
end if
end repeat
return out
end tell"#;
    let raw = osascript(script).map_err(|e| friendly_access_error(&e))?;
    let mut out: Vec<(String, String)> = Vec::new();
    for line in raw.lines() {
        let Some((name, handle)) = line.split_once('\t') else {
            continue;
        };
        let name = name.trim();
        let handle = handle.trim();
        // У настоящего участника handle — это адрес. А если в «Сообщениях»
        // сказали имя вместо адреса, оттуда получается пустая запись, у
        // которой handle совпадает с именем: в контакты она не годится.
        if !looks_like_address(handle) {
            continue;
        }
        let label = if name.is_empty() { handle } else { name };
        // Участник повторяется по числу аккаунтов — в списке он нужен один.
        if !out.iter().any(|(_, h)| h == handle) {
            out.push((label.to_string(), handle.to_string()));
        }
    }
    Ok(out)
}

/// Контакт из «Сообщений» по имени (вместе с handle для отправки).
///
/// Строго: «Иван» — это «Иван Петров», но не «Иванова».
pub(super) fn messages_buddy_matching(
    buddies: &[(String, String)],
    name: &str,
) -> Option<(String, String)> {
    let names: Vec<&str> = buddies.iter().map(|(n, _)| n.as_str()).collect();
    let hit = crate::core::contacts::match_contact(name, names)?;
    buddies.iter().find(|(n, _)| n == hit).cloned()
}

/// Адресат, названный адресом: телефон или почта.
///
/// Ищем по адресу без префикса, а отправляем по handle как есть: только
/// handle указывает на настоящего адресата.
pub(super) fn messages_address_matching(
    buddies: &[(String, String)],
    address: &str,
) -> Option<(String, String)> {
    if !looks_like_address(address) {
        return None;
    }
    buddies
        .iter()
        .find(|(_, handle)| same_address(handle, address))
        .cloned()
}

/// Подсказка «кого я знаю» — чтобы пользователь назвал одного из них.
pub(super) fn known_buddies_hint(buddies: &[(String, String)]) -> String {
    if buddies.is_empty() {
        return String::new();
    }
    let list: Vec<String> = buddies
        .iter()
        .take(5)
        .map(|(name, _)| name.clone())
        .collect();
    format!("; известны: {}", list.join(", "))
}

/// Похоже ли значение на адрес (телефон или почту), а не на имя.
///
/// У настоящего участника «Сообщений» handle — всегда адрес. А если в
/// «Сообщениях» сказали имя вместо адреса, оттуда получается пустая запись,
/// у которой handle совпадает с именем: в контакты она не годится.
pub(super) fn looks_like_address(value: &str) -> bool {
    let value = strip_address_prefix(value.trim());
    if value.is_empty() {
        return false;
    }
    value.contains('@')
        || value
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | ' ' | '(' | ')' | '.'))
}

/// Снять префикс вида адреса: «e:» — почта, «p:» — телефон.
///
/// «Сообщения» так помечают, чем адрес является, а человек называет телефон
/// или почту без префикса.
pub(super) fn strip_address_prefix(handle: &str) -> &str {
    handle
        .strip_prefix("e:")
        .or_else(|| handle.strip_prefix("p:"))
        .unwrap_or(handle)
}

/// Один и тот же адрес: «e:pavel@gmail.com» и «pavel@gmail.com» — это одно
/// и то же, просто «Сообщения» пишут префикс.
pub(super) fn same_address(handle: &str, address: &str) -> bool {
    strip_address_prefix(handle).eq_ignore_ascii_case(strip_address_prefix(address))
}
