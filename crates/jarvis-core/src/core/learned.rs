//! Обучаемая память команд: «фраза → выполненная цепочка действий».
//!
//! Нейросеть без LLM и без внешних моделей: фраза превращается в эмбеддинг —
//! символьные n-граммы (3/2/1) со знаковым feature hashing на blake3 и
//! L2-нормализацией, — ближайший сосед среди заученных фраз с cosine ≥ TAU
//! воспроизводит сохранённое действие мгновенно и офлайн, без запроса к LLM.
//!
//! Правила безопасности (§5 autocore) — до нейросети:
//! заучивается только то, что уже выполнилось успешно и входит в белый
//! список обратимых инструментов. Shell, файлы, отправка наружу, плагины —
//! никогда: память не умеет больше, чем пользователь уже разрешил голосом.
//!
//! Три правила, из-за которых кеш однажды подменял действия:
//!
//! 1. **Цепочка, а не первый шаг.** Раньше в память попадал только ПЕРВЫЙ
//!    tool-вызов задачи. Повтор запроса отрабатывал его и на этом
//!    заканчивал: модель к остальным шагам не доходила. Теперь заучивается
//!    вся цепочка, и повтор воспроизводит её целиком; если в цепочке есть
//!    необратимое действие — не заучивается ничего.
//! 2. **Намерение совпадает в обе стороны.** Значимые слова заученной фразы
//!    должны быть в новой И значимые слова новой — в заученной. Раньше
//!    проверяли только первое, и фраза «расскажи» (заученная на открытие
//!    Телеграма) срабатывала на «расскажи анекдот».
//! 3. **Вопрос — не команда.** Кеш не отвечает на вопрос действием, а
//!    вопросы не кешируются.

use crate::tools;
use crate::tools::tool_call::{ToolCall, ToolParse};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Размер эмбеддинга и веса n-грамм — как в autocore::hsr (проверено
/// калибровкой на живых фразах).
const DIM: usize = 256;
const W_TRI: f32 = 1.0;
const W_BI: f32 = 0.5;
const W_UNI: f32 = 0.25;

/// Порог воспроизведения: ниже — отказ, и фраза идёт обычным путём.
/// Калиброван на живых парах: перифразы одного намерения дают 0.73–0.83
/// («открой калькулятор, пожалуйста» = 0.80), смена объекта («открой
/// блокнот») — 0.35, опасные пары («закрой окно» vs «закрой вкладку») —
/// 0.45–0.50. TAU 0.7 — посередине зазора.
pub const TAU: f32 = 0.7;

/// Сколько шагов задачи можно заучить. Длинная цепочка почти всегда
/// зависит от того, что модель увидела на экране: повторять её вслепую
/// нельзя.
const MAX_CHAIN: usize = 4;

/// Память не бесконечна: старые записи вытесняются.
const MAX_ENTRIES: usize = 100;

/// Инструменты, которые можно заучивать: обратимые действия на машине.
/// Файлы, shell, отправка сообщений, клики по экрану и плагины Spark —
/// вне списка, сколько бы раз ни повторились.
const CACHEABLE: &[&str] = &[
    "open_app",
    "open_url",
    "open_path",
    "window",
    "set_volume",
    "set_brightness",
    "set_timer",
    "set_alarm",
    "alarm_stop",
    "screenshot",
    "lock_screen",
    "open_utils",
    "close_utils",
    "ui_control",
    "wait",
    "notify",
    "music_control",
];

/// Можно ли заучить этот инструмент: только обратимые локальные действия.
/// Плагины — не в списке: это исполняемый чужой код, и память не должна
/// воспроизводить его без модели и без проверки прав.
fn is_cacheable(name: &str) -> bool {
    CACHEABLE.contains(&name)
}

struct Entry {
    phrase: String,
    vec: [f32; DIM],
    blocks: Vec<String>,
}

fn path() -> PathBuf {
    crate::io::paths::base_dir().join("learned_commands.json")
}

static LOCK: Mutex<()> = Mutex::new(());

/// Блоки шагов из старого (одна строка) и нового (массив) форматов.
fn blocks_of(value: &Value) -> Vec<String> {
    match value {
        Value::String(s) => vec![s.clone()],
        Value::Array(items) => items
            .iter()
            .filter_map(|i| i.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// Векторы пересчитываются при загрузке: файл хранит только фразы и блоки.
fn read_entries_at(path: &Path) -> Vec<Entry> {
    let Ok(content) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(raw) = serde_json::from_str::<Vec<(String, Value)>>(&content) else {
        return Vec::new();
    };
    raw.into_iter()
        .filter_map(|(phrase, value)| {
            let blocks = blocks_of(&value);
            if blocks.is_empty() {
                return None;
            }
            let norm = normalize(&phrase);
            // Вырожденная запись (без отличимого объекта) — вон: она и
            // раньше подменяла действия («расскажи» → открыть Телеграм).
            if !has_object(&norm) {
                return None;
            }
            Some(Entry {
                phrase: norm,
                vec: featurize(&phrase),
                blocks,
            })
        })
        .collect()
}

fn write_entries_at(path: &Path, list: &[Entry]) {
    let data = list
        .iter()
        .map(|e| (&e.phrase, &e.blocks))
        .collect::<Vec<_>>();
    if let Ok(json) = serde_json::to_string_pretty(&data) {
        let _ = fs::write(path, json);
    }
}

/// Чистка файла от вырожденных записей. Файл правится на месте: память
/// чинит себя сама, без участия пользователя.
fn purge_at(path: &Path) {
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    let Ok(raw) = serde_json::from_str::<Vec<(String, Value)>>(&content) else {
        return;
    };
    let kept: Vec<(String, Vec<String>)> = raw
        .iter()
        .filter_map(|(phrase, value)| {
            let blocks = blocks_of(value);
            let norm = normalize(phrase);
            if blocks.is_empty() || !has_object(&norm) {
                return None;
            }
            Some((norm, blocks))
        })
        .collect();
    if kept.len() != raw.len()
        && let Ok(json) = serde_json::to_string_pretty(&kept)
    {
        let _ = fs::write(path, json);
    }
}
/// Нормализация фразы для точного совпадения и стабильных эмбеддингов.
fn normalize(phrase: &str) -> String {
    phrase
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn hash64(bytes: &[u8]) -> u64 {
    // splitmix64 поверх FNV-1a: у чистого FNV слабое перемешивание
    // младших бит (реальная проблема SimHash), splitmix лечит.
    let mut h = 0xcbf29ce484222325u64;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h = h.wrapping_add(0x9e3779b97f4a7c15);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d049bb133111eb);
    h ^ (h >> 31)
}

fn touch(v: &mut [f32; DIM], gram: &str, weight: f32) {
    let h = hash64(gram.as_bytes());
    let idx = (h % DIM as u64) as usize;
    let sign = if (h >> 63) & 1 == 1 { 1.0 } else { -1.0 };
    v[idx] += sign * weight;
}

/// Эмбеддинг фразы: символьные n-граммы 3/2/1 со знаковым feature hashing,
/// затем L2-нормализация. Идентичные фразы дают cosine 1.0, перефразировки
/// держатся близко, несвязанные — далеко.
fn featurize(text: &str) -> [f32; DIM] {
    let norm = normalize(text);
    let chars: Vec<char> = norm.chars().collect();
    let mut v = [0f32; DIM];
    if chars.is_empty() {
        return v;
    }
    if chars.len() < 3 {
        touch(&mut v, &norm, W_TRI);
    } else {
        for w in 0..=chars.len() - 3 {
            let gram: String = chars[w..w + 3].iter().collect();
            touch(&mut v, &gram, W_TRI);
        }
    }
    if chars.len() >= 2 {
        for w in 0..=chars.len() - 2 {
            let gram: String = chars[w..w + 2].iter().collect();
            touch(&mut v, &gram, W_BI);
        }
    } else {
        touch(&mut v, &norm, W_BI);
    }
    for c in &chars {
        touch(&mut v, &c.to_string(), W_UNI);
    }
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if len > 0.0 {
        for x in &mut v {
            *x /= len;
        }
    }
    v
}

fn cosine(a: &[f32; DIM], b: &[f32; DIM]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

/// Многосоставные фразы не заучиваем и не воспроизводим: «открой хром и
/// поставь таймер» слишком похожа на «открой хром», а повтор целиком —
/// это не то, что просили.
fn is_multi_intent(phrase: &str) -> bool {
    let t = format!(" {phrase} ");
    [" и ", " потом ", " затем ", " заодно ", " а потом "]
        .iter()
        .any(|m| t.contains(m))
}

/// Вежливость и заполняющие слова: они не отличают команды.
const TOKEN_STOP: &[&str] = &[
    "пожалуйста",
    "давай",
    "давайте",
    "мне",
    "сэр",
    "джарвис",
    "ну",
    "вот",
    "быстро",
    "сейчас",
    "ещё",
    "еще",
    "снова",
    "опять",
    "только",
];

/// Отличительные слова фразы: всё, кроме вежливых и заполняющих.
///
/// Раньше слова короче пяти букв отбрасывались («мэш», «зум», «звук»),
/// и фраза с коротким названием выглядела безобъектной: её запись
/// вычищалась, а «расскажи» — единственное слово — проходило как
/// полноценная команда. Теперь значимым считается любое слово: важно
/// не длина, а совпадение набора слов с обеих сторон.
fn significant_tokens(phrase: &str) -> Vec<String> {
    normalize(phrase)
        .split(' ')
        .filter(|w| !w.is_empty() && !TOKEN_STOP.contains(w))
        .map(str::to_string)
        .collect()
}

/// Есть ли у фразы отличимый объект. Фраза без объекта («расскажи»,
/// «открой») не говорит, ЧТО делать: заученная, она подменяла действия
/// («расскажи» открывал Телеграм вместо ответа).
fn has_object(phrase: &str) -> bool {
    significant_tokens(phrase).len() >= 2
}

/// Слова-вопросы: по ним фраза читается как вопрос, а не как просьба.
const QUESTION_WORDS: &[&str] = &[
    "что",
    "какой",
    "какая",
    "какие",
    "как",
    "сколько",
    "почему",
    "зачем",
    "кто",
    "где",
    "когда",
    "который",
    "которые",
    "чей",
    "чья",
    "какого",
];

/// Вопрос — не команда: кеш не отвечает на вопрос действием, и вопросы
/// не кешируются.
fn is_question(phrase: &str) -> bool {
    let t = normalize(phrase);
    if t.contains('?') {
        return true;
    }
    t.split(' ').any(|w| QUESTION_WORDS.contains(&w))
}

/// Ствол слова: первые 5 букв — склеивают падежи (вкладку/вкладки,
/// музыка/музыку), не склеивают разные названия.
fn stem_of(token: &str) -> String {
    token.chars().take(5).collect()
}

/// Совпадение намерения в ОБЕ стороны.
///
/// Каждый отличительный токен заученной фразы обязан присутствовать в
/// новой — и наоборот. Реальный случай без охраны в одну сторону:
/// «открой вкладку яндекс» имела cosine 0.70 к заученному
/// «...кинпоиск» — открылся Кинопоиск. Обратная сторона: «расскажи
/// анекдот» срабатывала на заученное «расскажи» (Телеграм вместо
/// ответа), а «закрой калькулятор» — на «открой калькулятор».
fn same_intent(stored: &str, new: &str) -> bool {
    let req = significant_tokens(stored);
    let have = significant_tokens(new);
    if req.is_empty() || have.is_empty() {
        return false;
    }
    let contains = |needle: &str, hay: &[String]| hay.iter().any(|h| stem_of(h) == stem_of(needle));
    req.iter().all(|r| contains(r, &have)) && have.iter().all(|h| contains(h, &req))
}
/// Запомнить выполненную задачу. calls — цепочка шагов, которые её
/// выполнили (все успешные). Возвращает true, если запись принята.
///
/// Заучивается только то, что уже выполнилось успешно и входит в белый
/// список обратимых инструментов. Shell, файлы, отправка наружу, плагины —
/// никогда: память не умеет больше, чем пользователь уже разрешил голосом.
pub fn remember(phrase: &str, calls: &[ToolCall]) -> bool {
    remember_at(&path(), phrase, calls)
}

fn remember_at(path: &Path, phrase: &str, calls: &[ToolCall]) -> bool {
    if calls.is_empty() || calls.len() > MAX_CHAIN {
        return false;
    }
    let norm = normalize(phrase);
    if norm.chars().count() < 4 || is_multi_intent(&norm) || is_question(&norm) {
        return false;
    }
    if !has_object(&norm) {
        return false;
    }
    // Цепочка заучивается целиком или никак: если в ней есть необратимое
    // действие, повтор запроса обрывался бы на первом шаге — ровно то,
    // что было с кешем раньше.
    let mut blocks = Vec::new();
    for call in calls {
        let name = tools::tool_name_public(call);
        if !is_cacheable(&name) {
            return false;
        }
        let Some(block) = tools::tool_call_to_block(call) else {
            return false;
        };
        blocks.push(block);
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    purge_at(path);
    let mut list = read_entries_at(path);
    // Точная фраза перезаписывает себя: действие могло уточниться.
    list.retain(|e| e.phrase != norm);
    list.push(Entry {
        phrase: norm,
        vec: featurize(phrase),
        blocks,
    });
    if list.len() > MAX_ENTRIES {
        list.remove(0);
    }
    write_entries_at(path, &list);
    true
}

/// Ближайший сосед среди заученных фраз; ниже TAU — отказ (обычный путь).
/// Возвращает цепочку шагов задачи.
pub fn lookup(phrase: &str) -> Option<Vec<ToolCall>> {
    lookup_at(&path(), phrase)
}

fn lookup_at(path: &Path, phrase: &str) -> Option<Vec<ToolCall>> {
    let norm = normalize(phrase);
    if norm.chars().count() < 4 || is_multi_intent(&norm) || is_question(&norm) {
        return None;
    }
    if !has_object(&norm) {
        return None;
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    purge_at(path);
    let list = read_entries_at(path);
    let target = featurize(phrase);
    // Охрана объекта: чужие сайты/приложения/числа не воспроизводятся,
    // как бы близко ни казались по эмбеддингу.
    let mut best: Option<(f32, &Entry)> = None;
    for e in &list {
        if !same_intent(&e.phrase, &norm) {
            continue;
        }
        let s = cosine(&target, &e.vec);
        if best.map(|(b, _)| s > b).unwrap_or(true) {
            best = Some((s, e));
        }
    }
    let (score, entry) = best?;
    if score < TAU {
        return None;
    }
    println!(
        "🧠 Память команд: «{phrase}» ≈ «{}» ({score:.2}) — без LLM",
        entry.phrase
    );
    let mut calls = Vec::new();
    for block in &entry.blocks {
        match tools::parse(block) {
            ToolParse::Call(call) => calls.push(call),
            _ => return None,
        }
    }
    if calls.is_empty() { None } else { Some(calls) }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("jarvis-learned-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open_app(name: &str) -> ToolCall {
        ToolCall::OpenApp {
            name: name.to_string(),
        }
    }

    #[test]
    fn identical_and_similar_phrases_match() {
        let a = featurize("открой калькулятор");
        let b = featurize("открой калькулятор");
        assert!((cosine(&a, &b) - 1.0).abs() < 1e-4, "идентичные = 1.0");
        // Перефразировка того же намерения держится близко.
        let c = featurize("открой калькулятор пожалуйста");
        assert!(cosine(&a, &c) >= TAU, "перифраз ≥ TAU");
        // Несвязанная фраза и смена объекта — далеко: память не выдаст
        // «открой блокнот» за «открой калькулятор».
        let d = featurize("поставь будильник на семь утра");
        assert!(cosine(&a, &d) < TAU, "несвязанные не матчатся");
        let e = featurize("открой блокнот");
        assert!(cosine(&a, &e) < TAU, "другой объект — не наш домен");
    }

    #[test]
    fn multi_intent_phrases_are_skipped() {
        assert!(is_multi_intent("открой хром и поставь таймер"));
        assert!(is_multi_intent("закрой окна потом включи музыку"));
        assert!(!is_multi_intent("открой калькулятор"));
        // Союз внутри слова не считается («и» в «иллюзия»).
        assert!(!is_multi_intent("включи иллюзию"));
    }

    #[test]
    fn plugins_are_never_learned() {
        // Плагин — исполняемый чужой код: память его не заучивает, даже
        // если вызов прошёл успешно.
        assert!(!is_cacheable("plugin_уведомление"));
        assert!(!is_cacheable("plugin_любой"));
        let mut file = temp_dir("plugins");
        file.push("learned_commands.json");
        assert!(!remember_at(
            &file,
            "запусти плагин",
            &[ToolCall::PluginRun {
                tool: "уведомление".into(),
                args: serde_json::json!({}),
            }],
        ));
        assert!(!file.exists(), "ничего не записано");
    }

    #[test]
    fn remember_accepts_only_whitelisted_tools() {
        let mut file = temp_dir("whitelist");
        file.push("learned_commands.json");
        // Shell — вне белого списка: память его не заучит никогда.
        assert!(!remember_at(
            &file,
            "покажи файл",
            &[ToolCall::Shell {
                cmd: "cat /etc/passwd".into(),
            }],
        ));
        assert!(!file.exists(), "ничего не записано");
        // Обратимое действие — заучивается.
        assert!(remember_at(
            &file,
            "открой калькулятор",
            &[open_app("Calculator")]
        ));
        // Тот же смысл другой фразой — воспроизводится тем же парсером.
        let calls = lookup_at(&file, "открой калькулятор, пожалуйста").expect("найдено");
        assert_eq!(calls.len(), 1);
        assert!(matches!(calls[0], ToolCall::OpenApp { .. }));
        // Несвязанная фраза — отказ памяти (пойдёт обычным путём).
        assert!(lookup_at(&file, "поставь будильник на восемь").is_none());

        // Живая жалоба: «открой вкладку яндекс» имела 0.70 к заученному
        // «открой вкладку кинопоиск» — открылся чужой сайт. Объект
        // (название сайта) обязан совпадать, как бы близко ни было.
        let mut sites = temp_dir("sites");
        sites.push("learned_commands.json");
        assert!(remember_at(
            &sites,
            "открой вкладку кинопоиск",
            &[ToolCall::OpenUrl {
                url: "https://www.kinopoisk.ru".into(),
                browser: None,
            }],
        ));
        assert!(lookup_at(&sites, "открой вкладку яндекс").is_none());
        assert!(lookup_at(&sites, "открой вкладку ютуб").is_none());
        // Числа тоже отличительные: стол 2 не воспроизводится за стол 3.
        let mut desks = temp_dir("desks");
        desks.push("learned_commands.json");
        assert!(remember_at(
            &desks,
            "открой стол 2",
            &[ToolCall::Window {
                action: "desktop".into(),
                app: None,
                desktop: Some("2".into()),
            }],
        ));
        assert!(lookup_at(&desks, "открой стол 3").is_none());
        assert!(lookup_at(&desks, "открой стол 2").is_some());
    }

    #[test]
    fn cache_does_not_hijack_a_different_request() {
        let mut file = temp_dir("hijack");
        file.push("learned_commands.json");
        assert!(remember_at(
            &file,
            "открой яндекс музыку",
            &[ToolCall::OpenUrl {
                url: "https://music.yandex.ru".into(),
                browser: None,
            }],
        ));
        // Новый запрос про конкретный трек — другое намерение: кеш молчит,
        // решает модель.
        assert!(lookup_at(&file, "включи песню в яндекс музыке").is_none());
        // Смена глагола — тоже другое намерение: «закрой» ≠ «открой».
        assert!(remember_at(
            &file,
            "открой калькулятор",
            &[open_app("Calculator")]
        ));
        assert!(lookup_at(&file, "закрой калькулятор").is_none());
        // Точная фраза — воспроизводится.
        let calls = lookup_at(&file, "открой калькулятор").expect("найдено");
        assert!(matches!(calls[0], ToolCall::OpenApp { .. }));
    }

    #[test]
    fn generic_phrase_is_not_learned() {
        let mut file = temp_dir("generic");
        file.push("learned_commands.json");
        // «Расскажи» не говорит, ЧТО делать: такая запись потом открывала
        // Телеграм вместо ответа на «расскажи анекдот».
        assert!(!remember_at(&file, "расскажи", &[open_app("Telegram")]));
        assert!(!file.exists(), "ничего не записано");
    }

    #[test]
    fn questions_are_not_replayed_or_learned() {
        let mut file = temp_dir("question");
        file.push("learned_commands.json");
        assert!(remember_at(
            &file,
            "открой калькулятор",
            &[open_app("Calculator")]
        ));
        assert!(lookup_at(&file, "что сейчас открыто").is_none());
        assert!(lookup_at(&file, "какая громкость").is_none());
        // Вопросы не кешируются.
        assert!(!remember_at(
            &file,
            "сколько времени",
            &[ToolCall::Screenshot]
        ));
    }

    #[test]
    fn whole_chain_is_learned_and_replayed() {
        let mut file = temp_dir("chain");
        file.push("learned_commands.json");
        let calls = vec![
            ToolCall::OpenUrl {
                url: "https://example.com".into(),
                browser: None,
            },
            ToolCall::OpenUtils { tab: None },
        ];
        assert!(remember_at(&file, "открой сайт утилиты", &calls));
        let replayed = lookup_at(&file, "открой сайт утилиты").expect("найдено");
        assert_eq!(
            replayed.len(),
            2,
            "повторяется вся цепочка, а не первый шаг"
        );
        assert!(matches!(replayed[1], ToolCall::OpenUtils { .. }));
    }

    #[test]
    fn chain_with_unsafe_step_is_not_learned() {
        // Необратимый шаг в цепочке — не кешируем ничего: повтор запроса
        // не должен обрываться на первом шаге.
        let mut file = temp_dir("unsafe");
        file.push("learned_commands.json");
        let calls = vec![
            ToolCall::OpenUrl {
                url: "https://example.com".into(),
                browser: None,
            },
            ToolCall::Shell {
                cmd: "rm -rf /tmp/x".into(),
            },
        ];
        assert!(!remember_at(&file, "открой сайт покажи файлы", &calls));
        assert!(lookup_at(&file, "открой сайт покажи файлы").is_none());
    }

    #[test]
    fn old_single_block_format_is_read() {
        // Старый файл: одна строка на фразу. Он должен читаться, а
        // вырожденные записи — вычищаться.
        let mut file = temp_dir("legacy");
        file.push("learned_commands.json");
        fs::write(
            &file,
            r#"[["расскажи", "<tool>{\"name\":\"open_app\",\"args\":{\"name\":\"Telegram\"}}</tool>"], ["открой калькулятор", "<tool>{\"name\":\"open_app\",\"args\":{\"name\":\"Calculator\"}}</tool>"]]"#,
        )
        .unwrap();
        let calls = lookup_at(&file, "открой калькулятор").expect("найдено");
        assert_eq!(calls.len(), 1);
        // Вырожденная запись вычищена из файла.
        let content = fs::read_to_string(&file).unwrap();
        assert!(!content.contains("расскажи"), "вырожденная запись убрана");
    }
}
