//! Обучаемый кэш сайтов: «название → URL».
//!
//! Ничего не хардкодим: пока нейросеть разрешает незнакомую просьбу
//! (`web_search` → `open_url` или сразу `open_url`), мы запоминаем пару.
//! При повторе Jarvis открывает сайт мгновенно, вообще не трогая LLM.
//!
//! Файл `${JARVIS_HOME}/sites.json` — обычный объект `{ "ключ": "url" }`,
//! его можно смотреть и править руками.

use crate::core::text::word_similarity;
use crate::io::paths;
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

/// Запись кэша — из процесса может писать агентный цикл, сериализуем.
static LOCK: Mutex<()> = Mutex::new(());

/// Слова-обёртки вокруг названия сайта: их выкидываем из ключа.
const STOP: &[&str] = &[
    "открой",
    "откройте",
    "открыть",
    "открывай",
    "зайди",
    "зайти",
    "заходи",
    "перейди",
    "перейти",
    "переходи",
    "го",
    "давай",
    "покажи",
    "дай",
    "включи",
    "сайт",
    "сайта",
    "сайте",
    "сайтэ",
    "страница",
    "страницу",
    "страницы",
    "страничку",
    "интернет",
    "интернете",
    "мне",
    "пожалуйста",
    "на",
    "в",
    "по",
    "к",
    "с",
    "и",
    "ну",
    "вот",
    "этот",
    "эту",
    "это",
];

/// Корни глаголов открытия. Сравниваем по началу слова, поэтому одна запись
/// покрывает «открой», «откройте», «открыть», «открывай».
const OPEN_ROOTS: &[&str] = &["откр", "зайд", "зайт", "заход", "перейд", "перейт", "посет"];

/// Корни действий, которые превращают «открой сайт» в составную задачу.
///
/// Кэш хранит только чистый переход на сайт. Если во фразе есть «включи»,
/// «нажми», «найди» и т.п., запоминать её как «название → URL» нельзя:
/// при повторе выполнится только первая половина просьбы. Именно так
/// «Открой Яндекс Музыку и включи мою волну» стало открывать главную
/// страницу без включения волны.
const ACTION_ROOTS: &[&str] = &[
    "включ",
    "выключ",
    "нажм",
    "найд",
    "найт",
    "постав",
    "выбер",
    "запуст",
    "проигр",
    "поигр",
    "переключ",
    "скача",
    "заполн",
    "введ",
    "подпис",
    "куп",
    "закаж",
    "напиш",
    "прокрут",
    "листн",
    "удал",
    "сохран",
    "подел",
    "созда",
    "добав",
    "отправ",
    "позвон",
    "ответ",
    "creat",
    "click",
    "play",
    "search",
    "find",
    "download",
    "subscrib",
];

/// Связки, после которых начинается вторая часть составной просьбы.
/// «Открой X и Y» нельзя кэшировать как один X: второй сайт/действие
/// потеряется.
const COMPOUND_WORDS: &[&str] = &["и", "а", "потом", "затем", "после", "and", "then"];

/// Слова, которых не должно быть в ключе кэша. Это следы составных фраз,
/// попавших в кэш старой версией: «яндекс музык мою волн», «… ней музык».
const BAD_KEY_WORDS: &[&str] = &[
    "мо", "мою", "моя", "мой", "мое", "мне", "мен", "теб", "тебе", "ней", "нас", "вас", "это",
    "этот", "эту", "нет",
];

/// Путь к файлу кэша.
pub fn path() -> PathBuf {
    paths::base_dir().join("sites.json")
}

/// Путь к файлу словаря алиасов сайтов.
///
/// Отдельный файл рядом с `sites.json`: это настройка пользователя, а не
/// машинный кэш, который приложение перезаписывает.
pub fn aliases_path() -> PathBuf {
    paths::base_dir().join("site_aliases.json")
}

/// Нормализовать ключ словаря: регистр, «ё» → «е», пунктуация и лишние пробелы.
pub fn normalize_alias_key(input: &str) -> String {
    input
        .to_lowercase()
        .replace('ё', "е")
        .split_whitespace()
        .map(|word| {
            word.split(|c: char| !c.is_alphanumeric())
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("")
        })
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Прочитать словарь алиасов: «как говорят» → «адрес».
///
/// Неизвестный или битый файл — пустой словарь, а не падение: словарь
/// наполняется руками, и его отсутствие не должно ломать работу.
pub fn alias_map() -> BTreeMap<String, String> {
    type Entries = BTreeMap<String, String>;
    type Stamp = (PathBuf, std::time::SystemTime, u64);
    static CACHE: Mutex<Option<(Stamp, Entries)>> = Mutex::new(None);
    let path = aliases_path();
    let stamp = || {
        let m = fs::metadata(&path).ok()?;
        Some((path.clone(), m.modified().ok()?, m.len()))
    };
    let before = stamp();
    if let Some(key) = &before
        && let Some((saved, map)) = &*CACHE.lock().unwrap_or_else(|e| e.into_inner())
        && saved == key
    {
        return map.clone();
    }
    let Ok(content) = fs::read_to_string(&path) else {
        return BTreeMap::new();
    };
    let Ok(raw) = serde_json::from_str::<BTreeMap<String, String>>(&content) else {
        eprintln!("⚠️ Словарь сайтов не разобран: {:?}", aliases_path());
        return BTreeMap::new();
    };
    let entries: Entries = raw
        .into_iter()
        .filter(|(_, url)| plausible_url(url))
        .map(|(key, url)| (normalize_alias_key(&key), url))
        .filter(|(key, _)| !key.is_empty())
        .collect();
    if let Some(key) = before
        && stamp().as_ref() == Some(&key)
    {
        *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((key, entries.clone()));
    }
    entries
}

/// Адрес сайта по алиасу: «мэш» → адрес из словаря.
///
/// Без этого модель отдавала `OpenUrl { url: "mash" }` — браузеру нечего
/// открывать, а пользователь слышал ошибку вместо сайта.
pub fn alias_url(input: &str) -> Option<String> {
    alias_url_in(&alias_map(), input)
}

/// То же, но по готовой карте: тестируется без файла.
pub fn alias_url_in(map: &BTreeMap<String, String>, input: &str) -> Option<String> {
    let key = normalize_alias_key(input);
    if key.is_empty() {
        return None;
    }
    if let Some(url) = map.get(&key) {
        return Some(url.clone());
    }
    // Более длинный ключ внутри фразы: «открой дневник» → «дневник».
    map.iter()
        .filter(|(alias, _)| alias.chars().count() >= 3 && key.contains(alias.as_str()))
        .max_by_key(|(alias, _)| alias.chars().count())
        .map(|(_, url)| url.clone())
}

fn read_map() -> BTreeMap<String, String> {
    let (map, cleaned) = read_map_file(&path());
    // Старые версии писали в кэш целые фразы («яндекс музык мою волн»).
    // Такие ключи больше не используются, а файл чистим один раз при чтении,
    // чтобы они не всплывали снова после перезапуска.
    if cleaned && let Err(e) = write_map(&map) {
        eprintln!("⚠️ Не удалось почистить кэш сайтов: {e}");
    }
    map
}

#[cfg(test)]
fn read_map_at(path: &std::path::Path) -> BTreeMap<String, String> {
    read_map_file(path).0
}

fn read_map_file(path: &std::path::Path) -> (BTreeMap<String, String>, bool) {
    let Ok(content) = fs::read_to_string(path) else {
        return (BTreeMap::new(), false);
    };
    let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&content) else {
        return (BTreeMap::new(), false);
    };
    let before = map.len();
    let filtered = map
        .into_iter()
        .filter(|(key, url)| plausible_key(key) && plausible_url(url))
        .collect::<BTreeMap<_, _>>();
    let changed = filtered.len() != before;
    (filtered, changed)
}

/// Ключ мог быть записан старой версией из составной фразы. Такой ключ
/// бесполезен и опасен: он перехватывает просьбу целиком.
fn plausible_key(key: &str) -> bool {
    let words: Vec<&str> = key.split_whitespace().filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return false;
    }
    // Повтор слова — признак мусора («яндекс музык музык»).
    if words
        .iter()
        .enumerate()
        .any(|(i, word)| words[..i].contains(word))
    {
        return false;
    }
    // Следы составной фразы стоят после названия сайта («яндекс музык мою
    // волн»), поэтому служебное слово в начале ключа — ещё не мусор:
    // «мой мир» — настоящее название сайта.
    !words
        .iter()
        .enumerate()
        .any(|(i, word)| is_action_verb(word) || (i > 0 && BAD_KEY_WORDS.contains(word)))
}

fn plausible_url(url: &str) -> bool {
    let url = url.trim();
    (url.starts_with("http://") || url.starts_with("https://")) && url.len() > 8
}

fn write_map(map: &BTreeMap<String, String>) -> Result<()> {
    write_map_at(&path(), map)
}

fn write_map_at(path: &std::path::Path, map: &BTreeMap<String, String>) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).ok();
    }
    let body = serde_json::to_string_pretty(map).context("сериализация кэша сайтов")?;
    // Пишем через временный файл, чтобы не потерять кэш при сбое.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body).with_context(|| format!("Не удалось записать {:?}", tmp))?;
    fs::rename(&tmp, path).with_context(|| format!("Не удалось заменить {:?}", path))?;
    Ok(())
}

/// Обрезает частые русские окончания, чтобы «айпадом» совпал с «айпад».
fn stem(word: &str) -> String {
    const ENDINGS: &[&str] = &[
        "ами", "ями", "ого", "его", "ому", "ему", "ыми", "ими", "ой", "ей", "ом", "ем", "ах", "ях",
        "ам", "ям", "ую", "юю", "ый", "ий", "ое", "ее", "а", "я", "у", "ю", "е", "и", "ы", "о",
    ];
    let w = word.to_lowercase();
    for end in ENDINGS {
        if w.chars().count() > end.chars().count() + 2 && w.ends_with(end) {
            return w[..w.len() - end.len()].to_string();
        }
    }
    w
}

/// Значимые слова запроса: без действий и служебных слов.
pub fn content_words(input: &str) -> Vec<String> {
    input
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .filter(|w| !is_stop(w))
        .map(stem)
        .filter(|w| !w.is_empty())
        .collect()
}

/// Стоп-слово, в том числе с опечаткой распознавания: «откройт» ≈ «открой».
fn is_stop(word: &str) -> bool {
    if STOP.contains(&word) {
        return true;
    }
    // Короткие слова сравниваем только точно, чтобы не выкинуть «год», «дом».
    word.chars().count() >= 4
        && STOP
            .iter()
            .any(|s| s.chars().count() >= 4 && word_similarity(word, s) >= 0.8)
}

fn norm_word(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

fn starts_with_root(word: &str, roots: &[&str]) -> bool {
    roots.iter().any(|root| word.starts_with(root))
}

fn is_open_verb(word: &str) -> bool {
    starts_with_root(&norm_word(word), OPEN_ROOTS)
}

/// Глагол действия, а не название сайта. Сравнение по корню покрывает
/// «включи/включить/включай», «нажми/нажать» и опечатки распознавания.
fn is_action_verb(word: &str) -> bool {
    starts_with_root(&norm_word(word), ACTION_ROOTS)
}

fn is_compound_word(word: &str) -> bool {
    COMPOUND_WORDS.contains(&norm_word(word).as_str())
}

fn words_of(input: &str) -> Vec<String> {
    input
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Чистая ли это просьба «открой сайт X»?
///
/// Кэш — это shortcut, который исполняет ровно один `open_url`. Поэтому он
/// годится только для фразы без второй части. Составную просьбу
/// («открой Яндекс Музыку и включи мою волну») обязан разобрать агент:
/// иначе кэш вернёт главную страницу и молча потеряет действие.
pub fn is_pure_open_request(input: &str) -> bool {
    let (stripped, _) = crate::tools::tool_guard::strip_browser_phrase(input);
    let tokens = words_of(&stripped);
    let Some(open_pos) = tokens.iter().position(|w| is_open_verb(w)) else {
        return false;
    };
    // Действие до глагола открытия («включи X, открой Y») — тоже составная.
    if tokens[..open_pos]
        .iter()
        .any(|w| is_action_verb(w) || is_compound_word(w))
    {
        return false;
    }
    // Всё после названия сайта: второе действие, второй глагол открытия или
    // связка «и» означают, что одной ссылкой просьба не исчерпывается.
    if tokens[open_pos + 1..]
        .iter()
        .any(|w| is_action_verb(w) || is_open_verb(w) || is_compound_word(w))
    {
        return false;
    }
    key_of(input).is_some()
}

/// Название сайта без второй части просьбы: «Открой Яндекс Музыку и включи
/// мою волну» → «яндекс музыку». Нужен для поиска и для ключа кэша, чтобы
/// поисковик не получал в запрос «включи мою волну».
fn site_subject(input: &str) -> String {
    let (stripped, _) = crate::tools::tool_guard::strip_browser_phrase(input);
    let tokens: Vec<&str> = stripped.split_whitespace().collect();
    let Some(open_pos) = tokens.iter().position(|w| is_open_verb(w)) else {
        return stripped;
    };
    let mut kept: Vec<&str> = Vec::new();
    for token in &tokens[open_pos + 1..] {
        if is_action_verb(token) || is_open_verb(token) || is_compound_word(token) {
            break;
        }
        kept.push(token);
    }
    kept.join(" ")
}

/// Ключ кэша из запроса. `None`, если значимых слов не осталось.
fn key_of(input: &str) -> Option<String> {
    let words = content_words(&site_subject(input));
    if words.is_empty() {
        None
    } else {
        Some(words.join(" "))
    }
}

/// Поисковый запрос по названию сайта: значимые слова без обёрток и без
/// второй части составной просьбы.
pub fn search_query(input: &str) -> String {
    content_words(&site_subject(input)).join(" ")
}

/// Ищет в кэше сайт по запросу. Возвращает URL, если все значимые слова
/// запроса совпали с ключом (с учётом опечаток/окончаний).
///
/// Составные просьбы сюда не допускаются: их исполняет агент.
pub fn lookup(input: &str) -> Option<String> {
    if !is_pure_open_request(input) {
        return None;
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    best_match(&read_map(), input)
}

fn best_match(map: &BTreeMap<String, String>, input: &str) -> Option<String> {
    let (stripped, _) = crate::tools::tool_guard::strip_browser_phrase(input);
    let query = content_words(&stripped);
    if query.is_empty() {
        return None;
    }

    let mut best: Option<(usize, String)> = None;
    for (key, url) in map {
        let key_words: Vec<&str> = key.split(' ').filter(|w| !w.is_empty()).collect();
        // Полное совпадение по числу слов: «эппл» не должен перехватывать
        // «эппл почта» — это уже другой запрос, пусть решает модель.
        if key_words.is_empty() || key_words.len() != query.len() {
            continue;
        }
        let all_match = key_words.iter().all(|kw| {
            query
                .iter()
                .any(|qw| qw == kw || word_similarity(qw, kw) >= 0.72)
        });
        if all_match {
            let score = key_words.len();
            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                best = Some((score, url.clone()));
            }
        }
    }
    best.map(|(_, url)| url)
}

/// Запоминает «название → URL». Повторная запись перезаписывает.
///
/// Учит только чистые просьбы «открой сайт X». Составная фраза, исполненная
/// агентом, не должна становиться shortcut'ом: иначе следующий такой же
/// запрос потеряет вторую половину.
pub fn remember(input: &str, url: &str) {
    if !is_pure_open_request(input) {
        return;
    }
    let Some(key) = key_of(input) else {
        return;
    };
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return;
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut map = read_map();
    if map.get(&key).map(String::as_str) == Some(url) {
        return;
    }
    map.insert(key, url.trim().to_string());
    if let Err(e) = write_map(&map) {
        eprintln!("⚠️ Не удалось сохранить кэш сайтов: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// P2: словарь алиасов: регистр и «ё» не важны.
    #[test]
    fn alias_lookup_normalizes_key() {
        let mut map = BTreeMap::new();
        map.insert("мэш".to_string(), "https://school.mos.ru".to_string());
        map.insert("меш".to_string(), "https://school.mos.ru".to_string());
        map.insert(
            "электронный дневник".to_string(),
            "https://school.mos.ru".to_string(),
        );
        for word in ["мэш", "МЭШ", "меш", "МеШ", " мэш "] {
            assert_eq!(
                alias_url_in(&map, word).as_deref(),
                Some("https://school.mos.ru"),
                "алиас не найден: {word}"
            );
        }
        assert_eq!(
            alias_url_in(&map, "электронный дневник").as_deref(),
            Some("https://school.mos.ru")
        );
        // Неизвестное слово адресом не становится.
        assert_eq!(alias_url_in(&map, "открой дневник").as_deref(), None);
    }

    /// P2: нормализация ключа словаря: регистр и «ё» → «е».
    #[test]
    fn alias_key_normalization() {
        // «МЭШ» — это буква Э, а не ё: приводится к нижнему регистру, но не
        // к «меш». Оба написания живут в словаре отдельными ключами.
        assert_eq!(normalize_alias_key("МЭШ"), "мэш");
        assert_eq!(normalize_alias_key("мёш"), "меш");
        assert_eq!(
            normalize_alias_key("Электронный Дневник"),
            "электронный дневник"
        );
        assert_eq!(normalize_alias_key(" mesh "), "mesh");
    }

    #[test]
    fn key_strips_wrappers_and_stems() {
        assert_eq!(
            key_of("открой сайт с айпадом про").as_deref(),
            Some("айпад про")
        );
        assert_eq!(key_of("открой эппл").as_deref(), Some("эппл"));
        assert_eq!(key_of("зайди на ютюб").as_deref(), Some("ютюб"));
        assert_eq!(key_of("откройт сайт сдэк шоп").as_deref(), Some("сдэк шоп"));
        assert_eq!(key_of("ну открой мне сайт").as_deref(), None);
    }

    #[test]
    fn lookup_matches_inflected_words() {
        // Эмулируем содержимое кэша без файловой системы.
        let query = content_words("открой страницу с айпадом про");
        let key = content_words("открой сайт айпад про");
        assert_eq!(query, key, "окончания должны нормализоваться");
    }

    #[test]
    fn compound_requests_are_not_pure_open() {
        for pure in [
            "открой Яндекс Музыку",
            "открой Яндекс Музыку в Сафари",
            "зайди на ютюб",
            "открой сайт с айпадом про",
            "перейди на авиасейлс",
        ] {
            assert!(is_pure_open_request(pure), "должна быть чистой: {pure}");
        }
        for compound in [
            "Открой Яндекс Музыку в Сафари и включи мою волну.",
            "открой ютуб и найди кота",
            "открой сайт и нажми войти",
            "зайди на почту, потом открой календарь",
            "включи мою волну",
        ] {
            assert!(
                !is_pure_open_request(compound),
                "составная просьба не должна быть shortcut'ом: {compound}"
            );
        }
    }

    #[test]
    fn search_query_cuts_the_second_half() {
        assert_eq!(
            search_query("Открой Яндекс Музыку в Сафари и включи мою волну."),
            "яндекс музык"
        );
        assert_eq!(search_query("открой ютюб и найди кота"), "ютюб");
        assert_eq!(search_query("открой сайт с айпадом про"), "айпад про");
    }

    #[test]
    fn poisoned_old_keys_are_rejected() {
        for key in ["яндекс музык", "кинопоиск", "айпад про"] {
            assert!(plausible_key(key), "нормальный ключ: {key}");
        }
        // Служебное слово — часть настоящего названия, если стоит первым.
        assert!(plausible_key("мой мир"), "название сайта: мой мир");
        for key in [
            "яндекс музык мою волн",
            "яндекс музык музык",
            "яндекс музык ней музык",
            "нет create точк io",
            "открой включи музык",
        ] {
            assert!(!plausible_key(key), "отравленный ключ: {key}");
        }
    }

    #[test]
    fn compound_request_key_stays_site_only() {
        // Это тот самый ключ, который раньше попадал в sites.json.
        assert_eq!(
            key_of("Открой Яндекс Музыку в Сафари и включи мою волну.").as_deref(),
            Some("яндекс музык")
        );
    }

    #[test]
    fn roundtrip_via_temp_file() {
        let dir = std::env::temp_dir().join("jarvis-site-cache-test");
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join("sites.json");

        let mut map = BTreeMap::new();
        map.insert(
            "айпад про".to_string(),
            "https://www.apple.com/ipad-pro".to_string(),
        );
        map.insert("эппл".to_string(), "https://www.apple.com".to_string());
        write_map_at(&file, &map).unwrap();

        let loaded = read_map_at(&file);
        assert_eq!(
            best_match(&loaded, "открой страницу с айпадом про").as_deref(),
            Some("https://www.apple.com/ipad-pro"),
            "фраза про iPad Pro должна дать точный раздел, а не корень сайта"
        );
        assert_eq!(
            best_match(&loaded, "открой эппл").as_deref(),
            Some("https://www.apple.com")
        );
        assert_eq!(best_match(&loaded, "открой ютюб"), None);
        // «эппл почта» — другой запрос, не должен тянуться к «эппл».
        assert_eq!(best_match(&loaded, "открой эппл почту"), None);

        let _ = fs::remove_dir_all(&dir);
    }
}
