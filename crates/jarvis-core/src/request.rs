//! Разбор деталей запроса: что пользователь уже назвал в самой фразе.
//!
//! Любая команда в живой речи устроена одинаково: глагол, объект и детали.
//! «Напиши сообщение Вове» — это объект «сообщение» и деталь «Вове».
//! «Поставь таймер на десять минут» — объект «таймер» и деталь «на десять
//! минут». Помощник обязан понимать детали в ЛЮБОЙ команде и не спрашивать
//! заново то, что пользователь уже сказал.
//!
//! Разбор общий для всех команд и устроен так:
//!
//! 1. **Глагол** — с него начинается просьба.
//! 2. **Объект** — слово сразу после глагола («сообщение», «таймер»): детали
//!    идут за ним.
//! 3. **Слоты** — детали разложены по именам: первый слот берёт то, что стоит
//!    сразу после объекта, остальные открываются маркерами («что», «про»).
//! 4. **Проверка** — слот умеет отвергнуть чужое значение: имя не сойдёт за
//!    текст сообщения, а текст — за имя.
//! 5. **Раскол** — слот может отделить голову значения от хвоста:
//!    «Вове привет» → получатель «Вове», текст «привет».
//!
//! Значение ищет свой слот: если задуманный слот его не принимает, значение
//! уходит в следующий подходящий. Поэтому «напиши сообщение Вове» разбирается
//! как получатель = «Вове», а «напиши сообщение привет» — как текст =
//! «привет», и в обоих случаях Джарвис не переспрашивает то, что уже названо.
//!
//! Слоты и их проверки живут рядом с командой (см. `messaging`), а разбор
//! деталей — здесь: он одинаков для всех команд.

pub use crate::request_types::{Check, Family, SlotSpec, Spec, Split};
pub use crate::message_request::MESSAGE_FAMILY;




/// Одно названное значение.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// Ключ слота.
    pub key: &'static str,
    /// Значение — как его назвал пользователь.
    pub value: String,
}

/// Разобранные детали запроса.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Details {
    slots: Vec<Slot>,
    /// Совпал ли объект команды: «напиши заметку X» — это заметка, а не
    /// сообщение. По этому признаку выбирается семейство команд, когда
    /// глагол подходит нескольким («напиши» есть и у сообщения, и у заметки).
    object_matched: bool,
}

impl Details {
    /// Значение слота по ключу.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.slots
            .iter()
            .find(|s| s.key == key)
            .map(|s| s.value.as_str())
    }

    /// Записать значение слота (прежнее значение заменяется).
    pub fn set(&mut self, key: &'static str, value: String) {
        if let Some(slot) = self.slots.iter_mut().find(|s| s.key == key) {
            slot.value = value;
        } else {
            self.slots.push(Slot { key, value });
        }
    }

    /// Пуст ли разбор.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Все слоты по порядку.
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.slots.iter().map(|s| (s.key, s.value.as_str()))
    }

    /// Совпал ли объект команды.
    pub fn object_matched(&self) -> bool {
        self.object_matched
    }

    /// Перенести слоты другого разбора сюда, не затирая прежние.
    pub fn merge(&mut self, other: Details) {
        for (key, value) in other.iter() {
            if self.get(key).is_none() {
                self.set(key, value.to_string());
            }
        }
        self.object_matched |= other.object_matched;
    }

    /// Короткая строка для модели: что пользователь уже назвал.
    ///
    /// Модель получает её вместе с просьбой и не переспрашивает то, что уже
    /// сказано. Пустая строка — деталей нет, лишней строки в промпте тоже.
    pub fn note(&self) -> String {
        if self.slots.is_empty() {
            return String::new();
        }
        let parts: Vec<String> = self
            .slots
            .iter()
            .map(|s| format!("{}={}", s.key, s.value))
            .collect();
        format!(
            "Детали просьбы (уже названы, не переспрашивай): {}",
            parts.join("; ")
        )
    }

    /// Человекочитаемая сводка для журнала: «получатель: Вове; текст: привет».
    pub fn summary(&self) -> String {
        self.slots
            .iter()
            .map(|s| format!("{}: {}", s.key, s.value))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// Фраза, готовая к разбору: символы и их копия в нижнем регистре.
///
/// Регистр важен для поиска, но терять его в значениях нельзя: имя контакта
/// пишется с заглавной, и по нему потом ищут адресата.
struct Phrase {
    chars: Vec<char>,
    lower: Vec<char>,
}

impl Phrase {
    fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let lower: Vec<char> = chars
            .iter()
            .map(|c| c.to_lowercase().next().unwrap_or(*c))
            .collect();
        Self { chars, lower }
    }

    /// Длина фразы в знаках.
    fn len(&self) -> usize {
        self.chars.len()
    }

    /// Исходный текст по диапазону символов.
    fn slice(&self, from: usize, to: usize) -> String {
        self.chars[from.min(self.chars.len())..to.min(self.chars.len())]
            .iter()
            .collect()
    }

    /// Найти самое длинное слово из списка: возвращает диапазон символов.
    /// Ищется по границам слов: «что» не совпадёт внутри «чтобы».
    fn find_word(&self, needles: &[&str], from: usize) -> Option<(usize, usize)> {
        let mut best: Option<(usize, usize)> = None;
        for needle in needles {
            let n: Vec<char> = needle.chars().flat_map(|c| c.to_lowercase()).collect();
            if n.is_empty() {
                continue;
            }
            let mut start = from;
            while start + n.len() <= self.lower.len() {
                if self.lower[start..start + n.len()] == n[..] {
                    let before_ok = start == 0 || !self.lower[start - 1].is_alphanumeric();
                    let after = start + n.len();
                    let after_ok =
                        after >= self.lower.len() || !self.lower[after].is_alphanumeric();
                    if before_ok && after_ok {
                        if best.is_none_or(|(_, len)| n.len() > len) {
                            best = Some((start, after));
                        }
                        break;
                    }
                }
                start += 1;
            }
        }
        best
    }

    /// Первое слово, начиная с позиции: объект команды стоит сразу за глаголом.
    fn word_at(&self, from: usize) -> Option<(usize, usize)> {
        let mut start = from;
        while start < self.lower.len() && self.lower[start].is_whitespace() {
            start += 1;
        }
        if start >= self.lower.len() {
            return None;
        }
        let mut end = start;
        while end < self.lower.len() && !self.lower[end].is_whitespace() {
            end += 1;
        }
        Some((start, end))
    }
}

/// Разложить детали запроса по слотам команды.
///
/// `None` — фраза не про эту команду: глагола нет. `Some` с пустым разбором —
/// команда названа, но деталей в ней пока нет («напиши сообщение»).
pub fn extract(text: &str, spec: &Spec) -> Option<Details> {
    let phrase = Phrase::new(text);
    let (_verb_at, verb_end) = phrase.find_word(spec.verbs, 0)?;

    // Детали идут за объектом, но только если объект стоит сразу за
    // глаголом: «напиши сообщение Вове» — детали после «сообщения», а
    // «напиши Вове сообщение» — сразу после глагола.
    let mut start = verb_end;
    let mut object_matched = false;
    if let Some((word_at, word_end)) = phrase.word_at(verb_end) {
        let word = phrase.slice(word_at, word_end).to_lowercase();
        if spec
            .objects
            .iter()
            .any(|o| word.starts_with(&o.to_lowercase()))
        {
            start = word_end;
            object_matched = true;
        }
    }

    let tail = phrase.slice(start, phrase.len()).trim().to_string();
    if tail.is_empty() {
        return Some(Details {
            object_matched,
            ..Details::default()
        });
    }

    // Границы значений: первый слот — до маркера второго, каждый следующий
    // открывается своим маркером.
    let mut pieces: Vec<String> = Vec::new();
    let mut cursor = start;
    for slot in spec.slots.iter().skip(1) {
        let Some((at, end)) = phrase.find_word(slot.markers, cursor) else {
            break;
        };
        pieces.push(phrase.slice(cursor, at).trim().to_string());
        cursor = end;
    }
    pieces.push(phrase.slice(cursor, phrase.len()).trim().to_string());
    while pieces.len() < spec.slots.len() {
        pieces.push(String::new());
    }

    Some(Details {
        object_matched,
        ..place_pieces(spec, pieces)
    })
}

/// Разложить части по слотам: значение ищет тот слот, который его примет.
///
/// Части берутся с конца: конкретное значение («привет» после маркера)
/// должно занять свой слот раньше общего («другу» перед маркером), иначе
/// фраза разбирается наоборот: получателем станет лишнее слово, а текст
/// пропадёт.
fn place_pieces(spec: &Spec, pieces: Vec<String>) -> Details {
    let mut details = Details::default();
    let mut taken: Vec<bool> = vec![false; spec.slots.len()];
    // Очередь значений: часть, сдвинутая расколом, ждёт своего слота.
    let mut queue: Vec<(usize, String)> = pieces.into_iter().enumerate().rev().collect();

    while !queue.is_empty() {
        let (idx, value) = queue.remove(0);
        if value.trim().is_empty() {
            continue;
        }
        for j in idx..spec.slots.len() {
            if taken[j] {
                continue;
            }
            let slot = &spec.slots[j];
            // Слот может отделить голову значения от хвоста.
            let (head, tail) = match slot.split {
                Some(split) => split(&value).unwrap_or((value.clone(), String::new())),
                None => (value.clone(), String::new()),
            };
            if head.trim().is_empty() {
                continue;
            }
            if slot.check.is_none_or(|check| check(&head)) {
                details.set(slot.key, head);
                taken[j] = true;
                if !tail.trim().is_empty() {
                    // Хвост идёт в следующий слот — раньше остальных.
                    queue.insert(0, (j + 1, tail));
                }
                break;
            }
        }
        // Места не нашлось — значение не в слоте: это лишнее слово
        // («другу», «кому»), а не данные. Молча терять его нельзя, но и
        // подставлять в текст — тоже: текст уже занят более точным.
    }
    details
}

// =========================================================================
// Словарь и семейства: понимание просьбы для всего помощника
// =========================================================================

/// Служебные слова: вежливость и обвязка. Частью цели они не являются.
///
/// Список общий для всех команд: раньше у каждой команды был свой, и одно
/// и то же слово значило разное в разных местах — «открыть» в поиске
/// убиралось, а в названии приложения оставалось.
pub const FILLERS: &[&str] = &[
    // Вежливость и обращение.
    "пожалуйста",
    "плиз",
    "сэр",
    "джарвис",
    "jarvis",
    "слушай",
    // Обвязка действия.
    "быстро",
    "сейчас",
    "мне",
    "тебе",
    "нам",
    "для",
    "работе",
    "работы",
    "из",
    // Название того, что открывают: цель — после этих слов.
    "приложение",
    "приложения",
    "приложению",
    "программу",
    "программа",
    "программы",
    "программе",
    "файл",
    "файла",
    "файлу",
    "файлы",
    "файлом",
    "папка",
    "папку",
    "папки",
    "папок",
    "папкой",
    "каталог",
    "сайт",
    "сайта",
    "сайте",
    "страницу",
    "страница",
    "ссылку",
    "ссылка",
    "окно",
    "окна",
    "окон",
    "окошко",
    // Обвязка поиска.
    "интернете",
    "интернет",
    "инете",
    "сети",
    "гугле",
    "яндексе",
    "открой",
    "открыть",
    "запусти",
    "запустить",
    "включи",
    "найди",
    "погугли",
    "загугли",
    // Английские названия тех же слов.
    "app",
    "application",
    "file",
    "folder",
    "document",
    "documents",
    "site",
    "website",
    "url",
];

/// Обороты-обвязка: несколькими словами. Убираются целиком.
pub const PHRASE_FILLERS: &[&str] = &[
    "в интернете",
    "в инете",
    "в сети",
    "в гугле",
    "в яндексе",
    "в поиске",
    "в браузере",
    "в мессенджере",
    "в сообщениях",
    "в телеграме",
];

/// Убрать обвязку: сначала обороты целиком, потом одиночные служебные слова.
/// Регистр и порядок слов сохраняются — цель остаётся как её назвали.
pub fn clean_value(value: &str) -> String {
    let mut text = value.trim().to_string();
    for phrase in PHRASE_FILLERS {
        text = remove_phrase(&text, phrase);
    }
    let kept: Vec<&str> = text
        .split_whitespace()
        .filter(|word| {
            let key = word
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            !FILLERS.contains(&key.as_str())
        })
        .collect();
    kept.join(" ")
}

/// Убрать из фразы оборот (слова подряд, без учёта регистра).
fn remove_phrase(text: &str, phrase: &str) -> String {
    let phrase_words: Vec<String> = phrase.split_whitespace().map(str::to_lowercase).collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<&str> = Vec::new();
    let mut i = 0usize;
    while i < words.len() {
        let fits = phrase_words.iter().enumerate().all(|(k, part)| {
            words
                .get(i + k)
                .map(|word| {
                    word.trim_matches(|c: char| !c.is_alphanumeric())
                        .to_lowercase()
                        == *part
                })
                .unwrap_or(false)
        });
        if fits {
            i += phrase_words.len();
        } else {
            out.push(words[i]);
            i += 1;
        }
    }
    out.join(" ")
}

/// Очистка значения слота: «в интернете python» → «python».
///
/// Заголовок слота: хвост пустой — очистка ничего не раскалывает.
fn clean_slot(value: &str) -> Option<(String, String)> {
    Some((clean_value(value), String::new()))
}


/// Команда «задача»: текст задачи.
const TASK: Family = Family {
    key: "задача",
    spec: Spec {
        verbs: &["добавь", "запиши", "создай", "добавь в задачник"],
        objects: &["задачу", "задача", "задачи", "задачник"],
        slots: &[SlotSpec {
            key: "текст",
            markers: &[],
            check: None,
            split: None,
        }],
    },
};

/// Команда «заметка»: текст заметки.
const NOTE: Family = Family {
    key: "заметка",
    spec: Spec {
        verbs: &["создай", "запиши", "добавь", "напиши"],
        objects: &["заметку", "заметка", "заметки"],
        slots: &[SlotSpec {
            key: "текст",
            markers: &[],
            check: None,
            split: None,
        }],
    },
};

/// Команда «событие»: что, когда и во сколько.
const EVENT: Family = Family {
    key: "событие",
    spec: Spec {
        verbs: &["создай", "запланируй", "назначь", "поставь"],
        objects: &["встречу", "встреча", "событие", "события", "план"],
        slots: &[
            SlotSpec {
                key: "текст",
                markers: &[],
                check: None,
                split: None,
            },
            SlotSpec {
                key: "когда",
                markers: &["на", "в"],
                check: None,
                split: None,
            },
        ],
    },
};

/// Поиск: что искать.
const SEARCH: Family = Family {
    key: "поиск",
    spec: Spec {
        verbs: &["найди", "погугли", "загугли", "поищи", "поискай", "найди"],
        objects: &[],
        slots: &[SlotSpec {
            key: "запрос",
            markers: &[],
            check: None,
            split: Some(clean_slot),
        }],
    },
};

/// Цель действия: что открыть, закрыть или показать.
const TARGET: Family = Family {
    key: "цель",
    spec: Spec {
        verbs: &[
            "открой",
            "открыть",
            "запусти",
            "запустить",
            "включи",
            "включить",
            "закрой",
            "закрыть",
            "покажи",
            "показать",
        ],
        objects: &[],
        slots: &[SlotSpec {
            key: "цель",
            markers: &[],
            check: None,
            split: Some(clean_slot),
        }],
    },
};

/// Все семейства команд, которые помощник понимает.
///
/// Порядок важен: семейство с объектом «заметка» перебивает «напиши»,
/// иначе «напиши заметку купить молоко» разобралось бы как сообщение.
pub fn families() -> Vec<Family> {
    vec![
        crate::message_request::MESSAGE_FAMILY,
        TASK,
        NOTE,
        EVENT,
        SEARCH,
        TARGET,
    ]
}

/// Детали просьбы по всем семействам команд.
///
/// Выигрывает семейство с объектом: объект называет команду точнее, чем
/// глагол («напиши» есть и у сообщения, и у заметки). Если объекта нет —
/// берётся первое семейство, чьи детали нашлись.
pub fn details_of(prompt: &str) -> Details {
    let mut best: Option<(bool, Details)> = None;
    for family in families() {
        let Some(details) = extract(prompt, &family.spec) else {
            continue;
        };
        if details.is_empty() {
            continue;
        }
        let matched = details.object_matched();
        match &best {
            None => best = Some((matched, details)),
            Some((best_matched, _)) if matched && !*best_matched => {
                best = Some((matched, details));
            }
            _ => {}
        }
    }
    best.map(|(_, details)| details).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Раскол по первому слову: «Вове привет» → («Вове», «привет»).
    fn split_first_word(value: &str) -> Option<(String, String)> {
        value
            .split_once(' ')
            .map(|(head, tail)| (head.to_string(), tail.to_string()))
    }

    /// Команда «сообщение»: кому писать и что написать.
    const MESSAGE: Spec = Spec {
        verbs: &["напиши", "отправь", "сообщи"],
        objects: &["сообщение", "письмо"],
        slots: &[
            SlotSpec {
                key: "получатель",
                markers: &[],
                check: Some(|v| v.starts_with('В')),
                split: Some(split_first_word),
            },
            SlotSpec {
                key: "текст",
                markers: &["что", "про"],
                check: None,
                split: None,
            },
        ],
    };

    /// Команда «задача»: текст задачи.
    const TASK: Spec = Spec {
        verbs: &["добавь", "запиши"],
        objects: &["задачу", "задача"],
        slots: &[SlotSpec {
            key: "текст",
            markers: &[],
            check: None,
            split: None,
        }],
    };

    #[test]
    fn details_split_by_marker() {
        let d = details("напиши сообщение Вове что привет", &MESSAGE);
        assert_eq!(d.get("получатель"), Some("Вове"));
        assert_eq!(d.get("текст"), Some("привет"));
    }

    #[test]
    fn object_is_skipped_only_right_after_the_verb() {
        // Объект сразу за глаголом — детали идут за ним.
        let d = details("напиши сообщение Вове", &MESSAGE);
        assert_eq!(d.get("получатель"), Some("Вове"));
        // Объект позже — детали начинаются сразу после глагола.
        let d = details("напиши Вове сообщение", &MESSAGE);
        assert_eq!(d.get("получатель"), Some("Вове"));
    }

    #[test]
    fn marker_must_be_a_whole_word() {
        // «чтобы» — не маркер «что».
        let d = details("напиши сообщение чтобы позвонить", &MESSAGE);
        assert_eq!(d.get("получатель"), None);
        assert_eq!(d.get("текст"), Some("чтобы позвонить"));
    }

    #[test]
    fn details_of_picks_the_family_with_an_object() {
        // «напиши заметку купить молоко» — это заметка, а не сообщение:
        // объект называет команду точнее глагола.
        let d = details_of("напиши заметку купить молоко");
        assert_eq!(d.get("текст"), Some("купить молоко"));
    }

    #[test]
    fn details_of_covers_search_and_target() {
        // Поиск: обвязка не часть запроса.
        let d = details_of("найди в интернете python tutorial");
        assert_eq!(d.get("запрос"), Some("python tutorial"));
        // Цель действия.
        let d = details_of("открой гугл хром");
        assert_eq!(d.get("цель"), Some("гугл хром"));
    }

    #[test]
    fn details_of_covers_a_message() {
        let d = details_of("напиши сообщение Вове");
        assert_eq!(d.get("получатель"), Some("Вове"));
    }

    #[test]
    fn clean_value_drops_the_wrapper() {
        assert_eq!(
            clean_value("в интернете python tutorial"),
            "python tutorial"
        );
        assert_eq!(clean_value("папку документы"), "документы");
        assert_eq!(clean_value("Гугл Хром"), "Гугл Хром");
    }

    #[test]
    fn note_tells_the_model_what_is_already_named() {
        let d = details_of("напиши сообщение Вове");
        let note = d.note();
        assert!(note.contains("получатель=Вове"), "{note}");
        // Пустые детали — лишней строки в промпте нет.
        assert_eq!(details_of("спасибо").note(), "");
    }

    #[test]
    fn other_command_uses_the_same_layer() {
        // Тот же разбор для другой команды: объект «задача», деталь — текст.
        let d = details("добавь задачу купить молоко", &TASK);
        assert_eq!(d.get("текст"), Some("купить молоко"));
    }

    /// Разбор с ожиданием: фраза должна быть про эту команду.
    fn details(text: &str, spec: &Spec) -> Details {
        extract(text, spec).unwrap_or_else(|| panic!("«{text}» — не разобралась"))
    }

    #[test]
    fn foreign_phrase_yields_nothing() {
        // Нет глагола команды — фраза не про неё.
        assert!(extract("открой хром", &MESSAGE).is_none());
    }

    #[test]
    fn command_without_details_is_still_recognized() {
        // Команда названа, деталей пока нет — это не «не наша команда».
        let d = extract("напиши сообщение", &MESSAGE).expect("команда названа");
        assert!(d.is_empty());
    }

    #[test]
    fn value_moves_to_the_next_slot_when_the_first_rejects_it() {
        const STRICT: Spec = Spec {
            verbs: &["напиши"],
            objects: &[],
            slots: &[
                SlotSpec {
                    key: "получатель",
                    markers: &[],
                    check: Some(|v| v.starts_with('В')),
                    split: None,
                },
                SlotSpec {
                    key: "текст",
                    markers: &[],
                    check: None,
                    split: None,
                },
            ],
        };
        let d = details("напиши привет", &STRICT);
        assert_eq!(d.get("получатель"), None);
        assert_eq!(d.get("текст"), Some("привет"));
    }

    #[test]
    fn split_separates_name_from_the_rest() {
        const SPLIT: Spec = Spec {
            verbs: &["напиши"],
            objects: &[],
            slots: &[
                SlotSpec {
                    key: "получатель",
                    markers: &[],
                    check: None,
                    split: Some(|value| {
                        value
                            .split_once(' ')
                            .map(|(head, tail)| (head.to_string(), tail.to_string()))
                    }),
                },
                SlotSpec {
                    key: "текст",
                    markers: &[],
                    check: None,
                    split: None,
                },
            ],
        };
        let d = details("напиши Вове привет", &SPLIT);
        assert_eq!(d.get("получатель"), Some("Вове"));
        assert_eq!(d.get("текст"), Some("привет"));
    }
}


// =========================================================================
// Классификация запроса: музыка, файл или папка
// =========================================================================

/// Музыка/плеер — не запуск приложения: «включи музыку» управляет
/// плеером, а не открывает Music.app.
pub fn media_words(lower: &[String]) -> bool {
    lower.iter().any(|w| {
        w.starts_with("музык")
            || w.starts_with("плеер")
            || w.starts_with("трек")
            || w.starts_with("песн")
    })
}

/// Файл или папка — не приложение.
pub fn path_words(lower: &[String]) -> bool {
    lower.iter().any(|w| {
        w.starts_with("файл")
            || w.starts_with("папк")
            || w.starts_with("каталог")
            || matches!(w.as_str(), "file" | "folder" | "document" | "documents")
    })
}

/// Просьба про музыку или файл-папку (по строке).
///
/// Команда пользователя из commands.toml такие фразы перехватывать не
/// должна: «включи музыку» — это плеер, «открой папку документы» — папка.
/// Их разбирают план и модель.
pub fn request_is_media_or_path(text: &str) -> bool {
    let lower: Vec<String> = text.split_whitespace().map(|w| w.to_lowercase()).collect();
    media_words(&lower) || path_words(&lower)
}

/// Просьба про музыку (по строке).
pub fn request_is_media(text: &str) -> bool {
    let lower: Vec<String> = text.split_whitespace().map(|w| w.to_lowercase()).collect();
    media_words(&lower)
}

/// Просьба про файл-папку (по строке).
pub fn request_is_path(text: &str) -> bool {
    let lower: Vec<String> = text.split_whitespace().map(|w| w.to_lowercase()).collect();
    path_words(&lower)
}












