//! Нормализация и сопоставление текста: чистка, fuzzy-метрики, валидация.

/// Нормализация: только буквы/цифры/пробелы, lowercase, схлопнутые пробелы.
///
/// Это нормализатор ДЛЯ СРАВНЕНИЯ: всё, что не буква и не цифра, отбрасывается.
/// Для промпта он не годится — см. [clean_prompt].
pub fn clean_text(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Нормализация для сравнения: буквы, цифры, пробелы и дефис внутри слова.
///
/// clean_text срезает дефис, и «Telegram-каналов» превращается в
/// «telegramканалов» — такого слова нет, и ни поиск, ни модель его не
/// понимают. Здесь дефис (а также @, _ и точка внутри слова) остаётся, а
/// регистр сохраняется: «Какие последние новости» читается и ищется лучше,
/// чем «какие последние новости».
///
/// Для промпта модели этот вариант НЕ подходит: он срезает пунктуацию,
/// а вопрос и утверждение модель читает по-разному. Промпт собирает
/// [clean_prompt_text].
pub fn clean_prompt(input: &str) -> String {
    input
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() || matches!(c, '-' | '@' | '_' | '.') {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Слова-вопросы без содержания: в начале поискового запроса они только
/// мешают. «Какие последние новости из Telegram-каналов» ищется как
/// «последние новости из Telegram-каналов».
///
/// Режем только ведущее слово-вопрос. В середине фразы оно несёт смысл:
/// «на каком этапе» → без «каком» остаётся «на этапе», и запрос ломается.
pub const QUESTION_WORDS: &[&str] = &[
    "какие",
    "какой",
    "какая",
    "какое",
    "каких",
    "каким",
    "какими",
    "каком",
    "какого",
    "чей",
    "чьи",
    "чье",
    "чью",
];

/// Убрать ведущие слова-вопросы (см. [QUESTION_WORDS]).
///
/// Регистр и дефисы сохраняются: запрос — это то, что пользователь назвал,
/// а не набор ключевых слов.
pub fn strip_question_words(text: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut seen_content = false;
    for word in text.split_whitespace() {
        let key = word
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '@' && c != '_')
            .to_lowercase();
        let leading_filler = matches!(key.as_str(), "а" | "и" | "ну" | "да");
        if !seen_content && QUESTION_WORDS.contains(&key.as_str()) {
            continue;
        }
        if !leading_filler || seen_content {
            seen_content = true;
        }
        kept.push(word);
    }
    kept.join(" ")
}

/// Обрезать текст до `limit` символов по границе слова, с пометкой обрезки.
///
/// Символы, а не байты: кириллица по байтам рвётся посреди слова. Отступ до
/// границы слова нужен, чтобы модель не достраивала вырезанный хвост.
pub fn truncate_with_marker(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let cut: String = text.chars().take(limit).collect();
    let head = match cut.char_indices().rev().find(|(_, c)| c.is_whitespace()) {
        // Отступаем до границы слова, но только если не теряем больше
        // четверти текста: иначе лучше оставить рез на месте.
        Some((pos, _)) if cut[..pos].chars().count() * 4 >= limit * 3 => {
            cut[..pos].trim_end().to_string()
        }
        _ => cut.trim_end().to_string(),
    };
    format!("{head}\n…обрезано")
}

/// Отсекаем обращения "джарвис", "джавиз" и вводные фразы для получения чистого промпта.
/// Варианты wake word, которые STT записывает по-разному.
const WAKE_VARIANTS: &[&str] = &[
    "джарвис",
    "джавиз",
    "джарвиз",
    "джарис",
    "жарвис",
    "ярвис",
    "jarvis",
    "jarviz",
    "эй",
    "привет",
    "слушай",
    "пожалуйста",
];

pub fn clean_wakewords_and_prompt(text: &str) -> String {
    strip_wake_words(&clean_text(text))
}

/// Сравнительный текст фразы: wake-слова сняты, знаки срезаны.
///
/// Это то, по чему мы СРАВНИВАЕМ фразу: роутер решает по словам, команды
/// ищутся по триггерам, кэш сайтов — по содержательным словам. Знаки
/// препинания тут только мешают: «Открыть YouTube?» и «Открыть YouTube» —
/// одна команда, а вопросительный знак в e2e-фразе появляется от
/// интонации.
///
/// Модели фраза уходит другой: [prompt_for_llm].
pub fn clean_prompt_text(text: &str) -> String {
    strip_wake_words(&clean_prompt(text))
}

/// Знаки, которые в промпте остаются: пунктуация e2e-головы GigaAM-v4,
/// скобки, кавычки, тире и спецсимволы имён (адреса, почта, теги).
///
/// Всё остальное — мусор, который модель читать не должна: управляющие
/// символы, эмодзи-обломки и маркеры шаблона чата.
fn is_prompt_char(c: char) -> bool {
    c.is_alphanumeric()
        || c.is_whitespace()
        || matches!(
            c,
            '.' | ','
                | '!'
                | '?'
                | ';'
                | ':'
                | '\''
                | '"'
                | '('
                | ')'
                | '['
                | ']'
                | '-'
                | '_'
                | '@'
                | '/'
                | '%'
                | '+'
                | '='
                | '#'
                | '&'
                | '*'
                | '~'
                | '$'
                | '—'
                | '–'
                | '…'
                | '«'
                | '»'
                | '„'
                | '“'
                | '”'
                | '‘'
                | '’'
        )
}

/// Промпт без мусора, но со знаками: e2e-голова GigaAM-v4 сами ставит
/// пунктуацию и заглавные буквы — это её главное отличие от raw-головы.
/// Раньше промпт чистился по-старому ([clean_prompt]) и знаки терялись:
/// модель получала «открыть ютуб» вместо «Открыть YouTube?» и не различала
/// вопрос с утверждением.
fn keep_punctuation(input: &str) -> String {
    input
        .chars()
        .map(|c| if is_prompt_char(c) { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Маркеры шаблона чата: `<|im_start|>`, `<s>` и подобные.
///
/// Это служебный мусор: в модель он уходить не должен, иначе она видит
/// не фразу пользователя, а обвязку промпта. Режем маркер целиком,
/// вместе со скобками.
fn strip_service_marks(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '<'
            && let Some(end) = service_mark_end(&chars, i)
        {
            i = end;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Конец маркера шаблона, если он начинается в `start`.
///
/// Узнаём только служебные виды (`<|...|>`, `<s>`, `</s>`): одиночный
/// «<» в обычной речи — это знак сравнения, и его терять нельзя.
fn service_mark_end(chars: &[char], start: usize) -> Option<usize> {
    let head: String = chars[start..].iter().take(4).collect();
    let is_mark = head.starts_with("<|") || head.starts_with("<s>") || head.starts_with("</s>");
    if !is_mark {
        return None;
    }
    let mut j = start + 1;
    while j < chars.len() {
        if chars[j] == '>' {
            return Some(j + 1);
        }
        j += 1;
    }
    None
}

/// Фраза для модели — как её назвал пользователь.
///
/// e2e-голова GigaAM-v4 ставит пунктуацию и регистры сама, и модель должна
/// видеть вопрос именно вопросом: «Какие последние новости?» и «какие
/// последние новости» — разные реплики. Wake-слова убираются, мусор —
/// тоже, а вот знаки остаются.
///
/// Сравнительный вариант для роутинга и команд — [clean_prompt_text].
pub fn prompt_for_llm(text: &str) -> String {
    let cleaned = keep_punctuation(&strip_service_marks(text));
    // Wake-слово снимаем здесь же, а не через strip_wake_words: та
    // возвращает исходную фразу, если wake-слово было единственным
    // содержимым, а модели отправлять нечего.
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    let mut start = 0;
    while start < words.len() && is_wake_word(words[start]) {
        start += 1;
    }
    words[start..].join(" ")
}

/// Снять wake-слова с начала уже нормализованной фразы.
///
/// Сравнение идёт по буквам слова: «Джарвис,» — то же wake-слово, что и
/// «Джарвис», а знак после него остаётся в следующем слове.
fn strip_wake_words(cleaned: &str) -> String {
    let words: Vec<&str> = cleaned.split_whitespace().collect();

    let mut start_idx = 0;
    while start_idx < words.len() {
        if is_wake_word(words[start_idx]) {
            start_idx += 1;
        } else {
            break;
        }
    }

    if start_idx < words.len() {
        words[start_idx..].join(" ")
    } else {
        cleaned.to_string()
    }
}

/// Wake-слово с учётом знаков вокруг: «Джарвис,» и «джарвис» — одно слово.
fn is_wake_word(word: &str) -> bool {
    let core: String = word
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '\'')
        .collect();
    WAKE_VARIANTS.contains(&core.to_lowercase().as_str())
}

/// Фраза состоит только из wake-слов («Джарвис», даже записанный STT как
/// «жарвис»). В окне прямого слушания это не вопрос — молчим и слушаем дальше.
pub fn is_wake_only(text: &str) -> bool {
    let cleaned = clean_text(text);
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    !words.is_empty() && words.iter().all(|w| WAKE_VARIANTS.contains(w))
}

/// Слова-связки без содержания. Фраза только из них — обрывок чужой речи
/// («а после», «ну вот»), а не вопрос: в LLM он превращается в выдумку
/// ни о чём. Да/нет сознательно не здесь: это осмысленные ответы.
const FILLER_WORDS: &[&str] = &[
    "а",
    "и",
    "но",
    "же",
    "ли",
    "бы",
    "ну",
    "вот",
    "это",
    "эта",
    "итак",
    "типа",
    "после",
    "до",
    "про",
    "для",
    "кстати",
    "просто",
    "так",
    "там",
    "тут",
    "здесь",
    "ещё",
    "еще",
    "уже",
    "всё",
    "все",
    "вообще",
    "короче",
    "значит",
    "поэтому",
    "причём",
    "причем",
];

pub fn is_filler_only(text: &str) -> bool {
    let cleaned = clean_text(text);
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    !words.is_empty() && words.iter().all(|w| FILLER_WORDS.contains(w))
}

/// Достаёт фразу после триггера «скажи/повтори/...» для режима повторения.
pub fn extract_repeat_text(text: &str) -> Option<String> {
    let cleaned = clean_text(text);
    let words: Vec<&str> = cleaned.split_whitespace().collect();

    let triggers = ["скажи", "повтори", "произнеси", "озвучь"];

    for trigger in &triggers {
        if let Some(pos) = words.iter().position(|&w| w == *trigger)
            && pos + 1 < words.len()
        {
            let repeat_phrase = words[pos + 1..].join(" ");
            if !repeat_phrase.trim().is_empty() {
                return Some(repeat_phrase);
            }
        }
    }

    None
}

/// Маркеры, по которым пользователь однозначно просит вернуться к прежней
/// теме. Учитываем написание без «ё»: STV часто её не слышит.
const RESUME_STRONG: [&str; 20] = [
    "о чем говорили",
    "о чём говорили",
    "что мы говорили",
    "что мы обсуждали",
    "о чем мы говорили",
    "о чём мы говорили",
    "на чем остановились",
    "на чём остановились",
    "на чем мы остановились",
    "на чём мы остановились",
    "где мы остановились",
    "мы остановились на",
    "о чём речь шла",
    "о чем речь шла",
    "то что ты говорил",
    "то что ты сказал",
    "вернись к теме",
    "вернуться к теме",
    "вернись к прошлой теме",
    "вернись к тому что обсуждали",
];

/// Слабые маркеры: сами по себе они двусмысленны («мы забыли купить хлеб» —
/// это новая просьба), поэтому работают только в короткой фразе на конце.
const RESUME_WEAK: [&str; 6] = [
    "забыли",
    "забыл",
    "забыла",
    "вернись",
    "продолжи",
    "возвращайся",
];

/// Длина фразы, в которой слабый маркер ещё считается возвратом к теме.
const RESUME_WEAK_MAX_WORDS: usize = 4;

/// Достаёт просьбу вернуться к прежней теме: «мы это забыли», «о чём
/// говорили», «продолжи».
///
/// Возвращает очищенную фразу целиком — она нужна как метка для журнала.
pub fn extract_topic_resume(text: &str) -> Option<String> {
    let cleaned = clean_wakewords_and_prompt(text);
    if cleaned.is_empty() {
        return None;
    }

    if RESUME_STRONG.iter().any(|m| cleaned.contains(m)) {
        return Some(cleaned);
    }

    // Слабый маркер принимаем, только если он почти в конце короткой фразы:
    // «забыли» — это про забытую тему, а «забыли купить хлеб» — новая просьба.
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    let near_end = words.iter().rposition(|w| RESUME_WEAK.contains(w));
    match near_end {
        Some(pos) if words.len() <= RESUME_WEAK_MAX_WORDS && pos + 2 >= words.len() => {
            Some(cleaned)
        }
        _ => None,
    }
}

pub fn levenshtein_distance(s1: &str, s2: &str) -> usize {
    let v1: Vec<char> = s1.chars().collect();
    let v2: Vec<char> = s2.chars().collect();

    let len1 = v1.len();
    let len2 = v2.len();

    if len1 == 0 {
        return len2;
    }
    if len2 == 0 {
        return len1;
    }

    let mut cache: Vec<usize> = (0..=len2).collect();

    for (i, &c1) in v1.iter().enumerate() {
        let mut result = i + 1;
        let mut distance_frame = i;

        for (j, &c2) in v2.iter().enumerate() {
            let old_distance = result;
            result = distance_frame;
            distance_frame = cache[j + 1];

            if c1 != c2 {
                result = result.min(distance_frame).min(old_distance) + 1;
            }

            cache[j + 1] = result;
        }
    }

    cache[len2]
}

/// Русские буквы → латиница («сверни телеграм»: «телеграм» → «telegram»).
/// Нужно для сопоставления русской речи с именами приложений и процессов.
pub fn translit_ru(word: &str) -> String {
    let mut out = String::new();
    for c in word.to_lowercase().chars() {
        match c {
            'а' => out.push('a'),
            'б' => out.push('b'),
            'в' => out.push('v'),
            'г' => out.push('g'),
            'д' => out.push('d'),
            'е' | 'ё' | 'э' => out.push('e'),
            'ж' => out.push_str("zh"),
            'з' => out.push('z'),
            'и' | 'й' => out.push('i'),
            'к' => out.push('k'),
            'л' => out.push('l'),
            'м' => out.push('m'),
            'н' => out.push('n'),
            'о' => out.push('o'),
            'п' => out.push('p'),
            'р' => out.push('r'),
            'с' => out.push('s'),
            'т' => out.push('t'),
            'у' => out.push('u'),
            'ф' => out.push('f'),
            'х' => out.push('h'),
            'ц' => out.push_str("ts"),
            'ч' => out.push_str("ch"),
            'ш' | 'щ' => out.push_str("sh"),
            'ы' => out.push('y'),
            'ю' => out.push_str("yu"),
            'я' => out.push_str("ya"),
            'ъ' | 'ь' => {}
            _ if c.is_ascii_alphanumeric() => out.push(c),
            _ => {}
        }
    }
    out
}

/// Имя без регистра, пробелов и знаков: «Google Chrome» и «google-chrome»
/// сравниваются одинаково. Для сопоставления приложений и процессов.
/// Чинит кириллические буквы в СМЕШАННЫХ идентификаторах: модель пишет
/// «Саfari» с кириллической «С» — фонетическая транслитерация даёт
/// «safari», и процесс находится. Чистые скрипты («терминал», "Safari")
/// не трогаем: русский текст нужен как есть.
pub fn fix_lookalikes(s: &str) -> String {
    let cyr = s
        .chars()
        .filter(|c| ('А'..='я').contains(c) || matches!(c, 'Ё' | 'ё'))
        .count();
    let lat = s.chars().filter(|c| c.is_ascii_alphabetic()).count();
    if cyr == 0 || lat == 0 {
        return s.to_string();
    }
    translit_ru(s)
}

pub fn compact_name(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub fn word_similarity(w1: &str, w2: &str) -> f32 {
    let max_len = w1.chars().count().max(w2.chars().count());
    if max_len == 0 {
        return 1.0;
    }

    let dist = levenshtein_distance(w1, w2);
    1.0 - (dist as f32 / max_len as f32)
}

/// Отсекает шумовые/служебные расшифровки, чтобы не реагировать на мусор STT.
pub fn is_valid(text: &str) -> bool {
    let t = clean_text(text);
    if t.chars().count() <= 1 {
        return false;
    }

    let invalid = [
        "music",
        "silence",
        "noise",
        "thank you",
        "yes",
        "no",
        "угу",
        "ага",
        "да",
        "нет",
    ];

    !invalid.iter().any(|x| t == *x)
}

#[cfg(test)]
mod tests;

// ============================================================
// Календарь и быстрый счёт: даты, проценты, таймеры. Ответы
// считаются без LLM, потому что маленькая модель в арифметике
// ошибается. Произношение не трогаем: GigaEdge сам читает числа,
// даты, «45-й», латиницу и смешанный текст.
// ============================================================

const MONTHS_GENITIVE: &[&str] = &[
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];

// 1970-01-01 — четверг.
const WEEKDAYS: &[&str] = &[
    "четверг",
    "пятница",
    "суббота",
    "воскресенье",
    "понедельник",
    "вторник",
    "среда",
];

const MONTHS_NOMINATIVE: &[&str] = &[
    "январь",
    "февраль",
    "март",
    "апрель",
    "май",
    "июнь",
    "июль",
    "август",
    "сентябрь",
    "октябрь",
    "ноябрь",
    "декабрь",
];

fn epoch_days() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        .div_euclid(86_400)
}

/// Сегодняшняя дата по-русски: «24 октября 2026, пятница».
pub fn today_russian() -> String {
    let days = epoch_days();
    let (y, m, d) = civil_from_days(days);
    let weekday = WEEKDAYS[days.rem_euclid(7) as usize];
    let month = MONTHS_GENITIVE[(m - 1) as usize];
    format!("{d} {month} {y}, {weekday}")
}

/// Мгновенные проценты без LLM: «сколько будет 15 процентов от 2400».
/// Арифметика маленькой модели нестабильна (то 360, то 636) — считаем сами.
/// Число-слово по префиксу (STT пишет падежи как попало): (значение, разряд).
/// Разряд: 0 — единицы/десятки (прибавляем), 1 — сотни (прибавляем),
/// 2 — тысячи (умножаем накопленное 1..=999). Цифры тоже принимаем.
fn ru_number_word(w: &str) -> Option<(f64, u8)> {
    // Знаки вокруг числа не часть числа: «2400?» — это 2400.
    let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '-');
    if let Ok(d) = w.parse::<f64>() {
        return Some((d, 0));
    }
    if w == "сто" {
        return Some((100.0, 1));
    }
    const TABLE: &[(&str, f64, u8)] = &[
        ("одиннадцат", 11.0, 0),
        ("двенадцат", 12.0, 0),
        ("тринадцат", 13.0, 0),
        ("четырнадцат", 14.0, 0),
        ("пятнадцат", 15.0, 0),
        ("шестнадцат", 16.0, 0),
        ("семнадцат", 17.0, 0),
        ("восемнадцат", 18.0, 0),
        ("девятнадцат", 19.0, 0),
        ("двадцат", 20.0, 0),
        ("тридцат", 30.0, 0),
        ("сорок", 40.0, 0),
        ("пятьдесят", 50.0, 0),
        ("пятидесят", 50.0, 0),
        ("шестьдесят", 60.0, 0),
        ("шестидесят", 60.0, 0),
        ("семьдесят", 70.0, 0),
        ("семидесят", 70.0, 0),
        ("восемьдесят", 80.0, 0),
        ("восьмидесят", 80.0, 0),
        ("девяност", 90.0, 0),
        ("двест", 200.0, 1),
        ("двухсот", 200.0, 1),
        ("двухст", 200.0, 1),
        ("двумст", 200.0, 1),
        ("трист", 300.0, 1),
        ("трёхсот", 300.0, 1),
        ("трёхст", 300.0, 1),
        ("тремст", 300.0, 1),
        ("четырест", 400.0, 1),
        ("четырёхсот", 400.0, 1),
        ("четырёхст", 400.0, 1),
        ("пятьсот", 500.0, 1),
        ("пятисот", 500.0, 1),
        ("пятист", 500.0, 1),
        ("шестьсот", 600.0, 1),
        ("шестисот", 600.0, 1),
        ("шестист", 600.0, 1),
        ("семьсот", 700.0, 1),
        ("семисот", 700.0, 1),
        ("семист", 700.0, 1),
        ("восемьсот", 800.0, 1),
        ("восьмисот", 800.0, 1),
        ("восьмист", 800.0, 1),
        ("девятьсот", 900.0, 1),
        ("девятисот", 900.0, 1),
        ("девятист", 900.0, 1),
        ("тысяч", 0.0, 2),
        ("один", 1.0, 0),
        ("одн", 1.0, 0),
        ("два", 2.0, 0),
        ("две", 2.0, 0),
        ("двух", 2.0, 0),
        ("трём", 3.0, 0),
        ("трёх", 3.0, 0),
        ("четырём", 4.0, 0),
        ("четырёх", 4.0, 0),
        ("пяти", 5.0, 0),
        ("шести", 6.0, 0),
        ("семи", 7.0, 0),
        ("восьми", 8.0, 0),
        ("девяти", 9.0, 0),
        ("десяти", 10.0, 0),
        ("три", 3.0, 0),
        ("четыр", 4.0, 0),
        ("пят", 5.0, 0),
        ("шест", 6.0, 0),
        ("сем", 7.0, 0),
        ("восем", 8.0, 0),
        ("девят", 9.0, 0),
        ("десят", 10.0, 0),
        ("сот", 100.0, 1),
    ];
    let mut best: Option<(usize, f64, u8)> = None;
    for (stem, value, kind) in TABLE {
        if w.starts_with(stem) && best.is_none_or(|(len, _, _)| stem.len() > len) {
            best = Some((stem.len(), *value, *kind));
        }
    }
    best.map(|(_, v, k)| (v, k))
}

/// Последовательность чисел-слов в число: «две тысячи четырёхсот» → 2400,
/// «двадцать пять» → 25. Числа-слова должны идти подряд.
fn ru_number_seq(words: &[&str]) -> Option<f64> {
    let mut total: f64 = 0.0;
    let mut current: f64 = 0.0;
    let mut saw_any = false;
    for w in words {
        let Some((value, kind)) = ru_number_word(w) else {
            if saw_any {
                break;
            }
            continue;
        };
        saw_any = true;
        match kind {
            2 => {
                total += current.max(1.0) * 1000.0;
                current = 0.0;
            }
            _ => current += value,
        }
    }
    if !saw_any {
        return None;
    }
    let result = total + current;
    (result > 0.0).then_some(result)
}

/// Мгновенные проценты без LLM: «сколько будет 15 процентов от 2400» и
/// «сколько будет пятнадцать процентов от двух тысяч четырёхсот».
/// Арифметика маленькой модели нестабильна (то 360, то 636) — считаем сами.
pub fn percent_answer(text: &str) -> Option<String> {
    let t = text.to_lowercase().replace(',', ".");
    let pct_pos = t.find("процент")?;
    let before: Vec<&str> = t[..pct_pos].split_whitespace().collect();

    // Проценты: до трёх числовых слов вплотную перед словом «процент».
    let mut pct_seq: Vec<&str> = Vec::new();
    for w in before.iter().rev() {
        if ru_number_word(w).is_some() {
            pct_seq.push(w);
            if pct_seq.len() >= 3 {
                break;
            }
        } else if !pct_seq.is_empty() {
            break;
        }
    }
    pct_seq.reverse();
    let pct = ru_number_seq(&pct_seq)?;
    if !(0.0..=100.0).contains(&pct) {
        return None;
    }

    // База — числа после «от».
    let rest = &t[pct_pos + "процент".len()..];
    let from_pos = rest.find("от")?;
    let base_tokens: Vec<&str> = rest[from_pos + "от".len()..].split_whitespace().collect();
    let base = ru_number_seq(&base_tokens)?;

    let value = base * pct / 100.0;
    let value_str = if (value - value.round()).abs() < 0.005 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.2}")
    };
    let pct_str = if (pct - pct.round()).abs() < 0.005 {
        format!("{}", pct.round() as i64)
    } else {
        format!("{pct:.2}")
    };
    let base_str = if (base - base.round()).abs() < 0.005 {
        format!("{}", base.round() as i64)
    } else {
        format!("{base:.2}")
    };
    Some(format!(
        "{pct_str} процентов от {base_str} — это {value_str}."
    ))
}

/// Длительность из речи: «на двадцать секунд», «на 5 минут», «на полчаса»,
/// «через полторы минуты» → секунды. Используется быстрым путём таймера,
/// чтобы «поставь таймер на N» не зависел от арифметики модели.
pub fn parse_duration(text: &str) -> Option<u64> {
    let t = text.to_lowercase().replace(',', " ");
    // Особые дробные формы без числа.
    if t.contains("полчаса") {
        return Some(1800);
    }
    if t.contains("полминут") {
        return Some(30);
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    let is_unit = |w: &str| -> Option<u64> {
        let w = w.trim_matches(|c: char| !c.is_alphabetic());
        if w.starts_with("секунд") || w.starts_with("секундo") {
            Some(1)
        } else if w.starts_with("минут") {
            Some(60)
        } else if w.starts_with("час") {
            Some(3600)
        } else {
            None
        }
    };
    for (i, w) in words.iter().enumerate() {
        if let Some(mult) = is_unit(w) {
            // Числа-слова/цифры вплотную перед единицей.
            let mut seq: Vec<&str> = Vec::new();
            let mut j = i;
            while j > 0 {
                let prev = words[j - 1];
                let pw = prev.trim_matches(|c: char| !c.is_alphanumeric() && c != '.');
                if ru_number_word(pw).is_some() {
                    seq.insert(0, pw);
                    j -= 1;
                    if seq.len() >= 3 {
                        break;
                    }
                } else {
                    break;
                }
            }
            if let Some(n) = ru_number_seq(&seq) {
                let secs = (n * mult as f64).round() as u64;
                if secs > 0 {
                    return Some(secs);
                }
            } else if i > 0 {
                // Единица без числа: «на час» — это один час. Без этого
                // «поставь таймер на час» уходил в модель, и маленькая
                // модель путалась с часами и минутами.
                let prev = words[i - 1].trim_matches(|c: char| !c.is_alphanumeric());
                if prev == "на" || prev == "через" {
                    return Some(mult);
                }
            }
        }
    }
    None
}

/// Мгновенные календарные ответы без LLM: «какой день будет послезавтра»,
/// «какое завтра число», «какой сегодня день недели». Арифметика календаря
/// маленькой модели не даётся (она честно отвечает «не знаю») — считаем сами:
/// мгновенно, без веб-поиска и без ошибок.
///
/// Слова вопроса ищем по целым словам, а не подстрокой: «год» живёт внутри
/// «город» и «погода», «день» — внутри «деньги», и подстрока превращала
/// «какой город» в «Сегодня 2026 год».
/// Сколько слов может быть в вопросе о дате: «какой сегодня день недели» —
/// пять. Длиннее — уже не вопрос о календаре, а текст (например, промпт с
/// результатами поиска, где «какой» и «год» живут в разных предложениях).
const MAX_CALENDAR_WORDS: usize = 20;

/// Насколько далеко от слова вопроса может стоять слово даты: «какой сейчас
/// год» — через одно слово.
const CALENDAR_NEAR: i64 = 3;

pub fn calendar_answer(text: &str) -> Option<String> {
    let t = text.to_lowercase();
    let words: Vec<&str> = t
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphabetic()))
        .filter(|w| !w.is_empty())
        .collect();

    // «В каком году родился Дональд Трамп?» — вопрос о событии, а не о
    // текущей дате. Раньше «каком» + «году» давали «Сейчас 2026 год».
    if asks_about_event(&t, &words) {
        return None;
    }

    // Вопрос о дате — короткая фраза («какой сегодня день недели»). Длинный
    // текст — не вопрос о календаре: в промпте с результатами поиска «какой»
    // из вопроса пользователя стоит рядом с «годом» из чужого текста, и
    // календарь перехватывал ответ на вопрос о принтере.
    if words.len() > MAX_CALENDAR_WORDS {
        return None;
    }

    // Слова вопроса и даты должны стоять рядом: «какой сейчас год», «в каком
    // году». Разнесённые по фразе «какой» и «год» — это не вопрос о дате.
    const WHICH: &[&str] = &[
        "какой",
        "какая",
        "какое",
        "какие",
        "какого",
        "каком",
        "какой-то",
    ];
    let near = |forms: &[&str]| -> bool {
        let question_at: Vec<usize> = words
            .iter()
            .enumerate()
            .filter(|(_, word)| WHICH.contains(word))
            .map(|(index, _)| index)
            .collect();
        if question_at.is_empty() {
            return false;
        }
        words.iter().enumerate().any(|(index, word)| {
            forms.contains(word)
                && question_at
                    .iter()
                    .any(|q| (index as i64 - *q as i64).abs() <= CALENDAR_NEAR)
        })
    };

    let day_question = near(&["день", "дня", "дню", "днем", "дни", "дней"]);
    let date_question = near(&["дата", "дате", "даты", "число", "числа", "числе", "числу"]);
    let month_question = near(&["месяц", "месяца", "месяцу", "месяце"]);
    let year_question = near(&["год", "года", "году", "годе", "годов", "лет"]);
    if !(day_question || date_question || month_question || year_question) {
        return None;
    }

    let offset: i64 = if t.contains("послезавтра") {
        2
    } else if t.contains("позавчера") {
        -2
    } else if t.contains("завтра") {
        1
    } else if t.contains("вчера") {
        -1
    } else {
        0
    };

    let days = epoch_days() + offset;
    let (y, m, d) = civil_from_days(days);
    let weekday = WEEKDAYS[days.rem_euclid(7) as usize];
    let when = match offset {
        0 => "Сегодня",
        1 => "Завтра",
        2 => "Послезавтра",
        -1 => "Вчера",
        _ => "Позавчера",
    };
    let verb = match offset {
        0 => "",
        -1 | -2 => " было",
        _ => " будет",
    };

    if year_question {
        // «Завтра 2026 год» — бессмыслица: от «завтра» год не меняется.
        // Другим он становится только через границу 31 декабря.
        let this_year = civil_from_days(epoch_days()).0;
        return Some(if y == this_year {
            format!("Сейчас {y} год.")
        } else {
            format!("{when}{verb} {y} год.")
        });
    }
    if month_question {
        return Some(format!(
            "{when}{verb} {}.",
            MONTHS_NOMINATIVE[(m - 1) as usize]
        ));
    }
    if date_question && !day_question {
        return Some(format!(
            "{when}{verb} {d} {} {y} года.",
            MONTHS_GENITIVE[(m - 1) as usize]
        ));
    }
    // «Какой день» — даём и день недели, и дату: и то и другое полезно.
    if offset == 0 {
        Some(format!(
            "Сегодня {weekday}, {d} {} {y} года.",
            MONTHS_GENITIVE[(m - 1) as usize]
        ))
    } else {
        Some(format!(
            "{when} {weekday}, {d} {} {y} года.",
            MONTHS_GENITIVE[(m - 1) as usize]
        ))
    }
}

/// Вопрос о событии/человеке, а не о текущем календаре: «в каком году родился
/// Трамп», «когда умер Пушкин». Маркеры — глаголы и отглагольные формы,
/// которые не встречаются в вопросах «какой сейчас год/месяц/день».
fn asks_about_event(text: &str, words: &[&str]) -> bool {
    const EVENT_MARKERS: &[&str] = &[
        "родился",
        "родилась",
        "родились",
        "рождения",
        "родившийся",
        "умер",
        "умерла",
        "умерли",
        "скончался",
        "скончалась",
        "погиб",
        "погибла",
        "основан",
        "основана",
        "основано",
        "основали",
        "изобрел",
        "изобрела",
        "изобрели",
        "изобретён",
        "изобретен",
        "построен",
        "построена",
        "построили",
        "написан",
        "написана",
        "написали",
        "создан",
        "создана",
        "создали",
        "открыт",
        "открыта",
        "открыли",
        "вышел",
        "вышла",
        "вышло",
        "вышли",
        "произошло",
        "произошла",
        "произошли",
        "случилось",
        "случился",
        "случилась",
        "начался",
        "началась",
        "началось",
        "закончился",
        "закончилась",
        "закончилось",
        "избран",
        "избрана",
        "стал",
        "стала",
        "стали",
    ];
    words.iter().any(|word| EVENT_MARKERS.contains(word))
        || text.contains("сколько лет")
        || text.contains("в каком веке")
        || text.contains("какого года")
}

/// Алгоритм civil_from_days (H. Hinnant): дни от эпохи -> (год, месяц, день).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}
