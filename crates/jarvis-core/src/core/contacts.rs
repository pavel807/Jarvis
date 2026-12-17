//! Сопоставление имён контактов: чистка, падежи, нечёткое совпадение.
//!
//! Модуль листовой: его одинаково используют поиск по контактам, отправка
//! сообщений и платформенный слой (AppleScript ищет контакт по имени) — и
//! ни одна из этих сторон не должна знать о других.

/// Убрать падежное окончание: «Ивану» → «Иван».
///
/// Окончания «ов»/«ев» убраны: «Иванова» и «Иванов» — это фамилии, и срез
/// превращал бы их в «Иван» — то есть в другого человека.
///
/// Слишком короткие слова не режем: у «маме» окончание «е» даёт «мам», а
/// контакт в списке называется «Мама». Такие имена находятся сравнением по
/// лексеме (см. [same_lemma]).
/// Буква, которой имя в косредном падеже отличается от имени в списке.
const CASE_TAILS: &[char] = &['а', 'е', 'у', 'ю', 'ы', 'и', 'о', 'я'];

/// Окончания, которые не могут начать новое имя: ими имя в списке отличается
/// от имени в речи, но фамилию из них не собрать.
const SAFE_TAILS: &[&str] = &["ом", "ем", "ах", "ях", "ам", "ям", "ами", "ями", "его"];

pub fn strip_case(word: &str) -> String {
    // Только падежные окончания: именительный не трогаем («Маша» → «Маша»).
    const ENDINGS: &[&str] = &[
        "ому", "ему", "ами", "ями", "ой", "ей", "ий", "ый", "ом", "ем", "ах", "ях", "у", "ю", "е",
    ];
    for ending in ENDINGS {
        // Слово должно быть заметно длиннее окончания: иначе срезается
        // половина имени.
        if word.ends_with(ending) && word.chars().count() >= ending.chars().count() + 4 {
            let cut = word.len() - ending.len();
            return word[..cut].to_string();
        }
    }
    word.to_string()
}

/// Одно ли это слово по смыслу: «маме» и «мама» — одно имя в разных падежах.
fn same_lemma(a: &str, b: &str) -> bool {
    let a = a.to_lowercase().replace('ё', "е");
    let b = b.to_lowercase().replace('ё', "е");
    if a == b {
        return true;
    }
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let common = ac.iter().zip(bc.iter()).take_while(|(x, y)| x == y).count();
    // Слишком короткое общее начало — это разные слова, а не падеж.
    if common < 3 {
        return false;
    }
    let longer = if ac.len() >= bc.len() { &ac } else { &bc };
    let tail: String = longer[common..].iter().collect();
    match tail.chars().count() {
        1 => CASE_TAILS.contains(&tail.chars().next().unwrap()),
        2 => SAFE_TAILS.contains(&tail.as_str()),
        _ => false,
    }
}

/// Совпадает ли названное имя с именем из списка с точностью до падежа.
///
/// Названное имя может быть короче (без фамилии) — тогда сравниваются только
/// его слова.
fn name_matches_lemma(query: &str, contact: &str) -> bool {
    let q: Vec<&str> = query.split_whitespace().collect();
    let c: Vec<&str> = contact.split_whitespace().collect();
    if q.is_empty() || q.len() > c.len() {
        return false;
    }
    q.iter().zip(c.iter()).all(|(a, b)| same_lemma(a, b))
}

/// Найти контакт по имени среди известных.
///
/// Строго: точное совпадение, «имя + фамилия» и «фамилия». Нечёткое
/// совпадение по началу слова НЕ подходит — «Иван» не должен попасть в
/// «Иванова», а сообщение уйдёт не тому.
pub fn match_contact<'a>(query: &str, names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let want = clean_name(query).to_lowercase();
    if want.is_empty() {
        return None;
    }
    let names: Vec<&str> = names.into_iter().collect();
    // 1. Точное совпадение.
    if let Some(hit) = names.iter().find(|n| n.to_lowercase() == want) {
        return Some(hit);
    }
    // 2. «Иван» → «Иван Петров».
    let prefix = format!("{want} ");
    if let Some(hit) = names.iter().find(|n| n.to_lowercase().starts_with(&prefix)) {
        return Some(hit);
    }
    // 3. Пользователь назвал полнее, чем в списке: «Иван Петров» → «Иван».
    if let Some(hit) = names.iter().find(|n| {
        let low = n.to_lowercase();
        want.starts_with(&format!("{low} "))
    }) {
        return Some(hit);
    }
    // 4. То же, но с убранным падежом: «Ивану» → «Иван».
    let base = strip_case(&want).to_lowercase();
    if base != want && !base.is_empty() {
        let prefix = format!("{base} ");
        if let Some(hit) = names.iter().find(|n| n.to_lowercase().starts_with(&prefix)) {
            return Some(hit);
        }
    }
    // 5. Имя в косвенном падеже: «маме» → «Мама», «Вове» → «Вова».
    //    Разница только в окончании — фамилии («Иванова») так не ловятся.
    if let Some(hit) = names.iter().find(|n| name_matches_lemma(&want, n)) {
        return Some(hit);
    }
    None
}

/// Все контакты, подходящие под запрос: точное совпадение, "имя + фамилия"
/// и совпадение с убранным падежом. Нечёткое совпадение по началу слова не
/// подходит: "Иван" не должен попасть в "Иванова".
pub fn match_contacts(query: &str, names: impl IntoIterator<Item = String>) -> Vec<String> {
    let want = clean_name(query).to_lowercase();
    if want.is_empty() {
        return Vec::new();
    }
    let names: Vec<String> = names.into_iter().map(|n| clean_name(&n)).collect();
    let mut out: Vec<String> = Vec::new();
    // 1. Точное совпадение.
    for n in &names {
        if n.to_lowercase() == want {
            push_unique(&mut out, n.clone());
        }
    }
    if !out.is_empty() {
        return out;
    }
    // 2. "Иван" -> "Иван Петров".
    let prefix = format!("{want} ");
    for n in &names {
        if n.to_lowercase().starts_with(&prefix) {
            push_unique(&mut out, n.clone());
        }
    }
    if !out.is_empty() {
        return out;
    }
    // 3. Пользователь назвал полнее, чем в списке: "Иван Петров" -> "Иван".
    for n in &names {
        if want.starts_with(&format!("{} ", n.to_lowercase())) {
            push_unique(&mut out, n.clone());
        }
    }
    if !out.is_empty() {
        return out;
    }
    // 4. То же, но с убранным падежом: "Ивану" -> "Иван".
    let base = strip_case(&want).to_lowercase();
    if base != want {
        let prefix = format!("{base} ");
        for n in &names {
            if n.to_lowercase().starts_with(&prefix) {
                push_unique(&mut out, n.clone());
            }
        }
    }
    if !out.is_empty() {
        return out;
    }
    // 5. Имя в косвенном падеже: "маме" -> "Мама", "Вове" -> "Вова".
    //    Разница только в окончании — фамилии ("Иванова") так не ловятся.
    for n in &names {
        if name_matches_lemma(&want, n) {
            push_unique(&mut out, n.clone());
        }
    }
    out
}

/// Имя контакта без хвостовой пунктуации: распознавание речи ставит точку
/// в конце фразы ("Вова Афанасьев."), и с точкой контакт не находится.
pub fn clean_name(raw: &str) -> String {
    raw.trim()
        .trim_end_matches(['.', ',', '!', '?', ':', ';', '"', '\''])
        .trim()
        .to_string()
}

fn push_unique(out: &mut Vec<String>, hit: String) {
    if !out.iter().any(|x| x.eq_ignore_ascii_case(&hit)) {
        out.push(hit);
    }
}
