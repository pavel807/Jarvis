//! Small grammar for local file selections. No fuzzy action or executable text.
use std::path::{Path, PathBuf};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Any,
    File,
    Folder,
}
impl Kind {
    pub fn accepts(self, dir: bool) -> bool {
        self == Self::Any || (self == Self::Folder) == dir
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Pick {
    Number(usize),
    Last,
    Same,
    Named(String),
    Ambiguous,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Request {
    List(Kind, String),
    Select(Kind, Pick),
    Again,
    More,
}
fn number(s: &str) -> Option<usize> {
    let s = s
        .strip_suffix("-ю")
        .or_else(|| s.strip_suffix("-й"))
        .or_else(|| s.strip_suffix("-е"))
        .unwrap_or(s);
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return s.parse().ok();
    }
    match s {
        "одну" | "одна" | "одно" => return Some(1),
        "две" => return Some(2),
        _ => {}
    }
    let cardinal = [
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
        "двадцать",
    ];
    let ordinal = [
        "перв",
        "втор",
        "трет",
        "четверт",
        "пят",
        "шест",
        "седьм",
        "восьм",
        "девят",
        "десят",
        "одиннадцат",
        "двенадцат",
        "тринадцат",
        "четырнадцат",
        "пятнадцат",
        "шестнадцат",
        "семнадцат",
        "восемнадцат",
        "девятнадцат",
        "двадцат",
    ];
    cardinal
        .iter()
        .position(|&w| w == s)
        .or_else(|| {
            ordinal.iter().position(|w| {
                s.strip_prefix(w).is_some_and(|e| {
                    matches!(
                        e,
                        "ый" | "ий" | "ой" | "ая" | "ое" | "ье" | "ья" | "ью" | "ую"
                    )
                })
            })
        })
        .map(|i| i + 1)
}
fn noun(w: &str) -> Option<Kind> {
    match w {
        "папку" | "папка" | "папки" | "папок" | "каталог" | "каталоги" | "директорию" => {
            Some(Kind::Folder)
        }
        "файл" | "файлы" | "файлов" | "документ" => Some(Kind::File),
        "пункт" | "вариант" | "результат" | "элемент" | "объект" => {
            Some(Kind::Any)
        }
        _ => None,
    }
}
pub(super) fn norm(s: &str) -> String {
    s.to_lowercase()
        .replace('ё', "е")
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| ",!?.;:«»\"*()".contains(c)))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
fn list(s: &str) -> Option<Request> {
    let rest = [
        "покажи список ",
        "покажи содержимое ",
        "что находится в ",
        "что лежит в ",
        "что у меня в ",
        "что в ",
        "что на ",
        "перечисли ",
        "назови ",
        "покажи ",
        "список ",
        "какие есть ",
        "какие ",
    ]
    .iter()
    .find_map(|p| s.strip_prefix(p))?;
    let rest = rest.strip_prefix("мне ").unwrap_or(rest);
    let rest = rest.strip_prefix("пожалуйста ").unwrap_or(rest);
    let rest = rest.strip_prefix("все ").unwrap_or(rest);
    let (what, tail) = rest.split_once(' ').unwrap_or((rest, ""));
    let mut kind = Kind::Any;
    let mut dest = rest;
    if matches!(what, "файлы" | "файлов" | "папки" | "папок" | "каталоги")
    {
        kind = noun(what)?;
        dest = tail;
        if let Some(both) = ["и папки", "и файлы", "и папок", "и файлов"]
            .iter()
            .find_map(|p| dest.strip_prefix(p))
        {
            dest = both.trim_start();
            kind = Kind::Any;
        }
    } else if !s.starts_with("что ")
        && !s.starts_with("покажи содержимое ")
        && !s.starts_with("перечисли содержимое ")
    {
        return None;
    }
    for p in [
        "содержимое ",
        "у меня ",
        "есть ",
        "находятся ",
        "лежат ",
        "на ",
        "в ",
        "из ",
        "папке ",
        "папки ",
        "каталоге ",
    ] {
        if let Some(r) = dest.strip_prefix(p) {
            dest = r;
        }
    }
    let path = match dest {
        "" if kind != Kind::Any => ".",
        "загрузках" | "загрузок" | "загрузки" | "downloads" => {
            "~/Downloads"
        }
        "документах" | "документов" | "документы" | "documents" => {
            "~/Documents"
        }
        "рабочем столе" | "рабочего стола" | "рабочий стол" | "desktop" => {
            "~/Desktop"
        }
        "музыке" | "музыка" | "music" => "~/Music",
        "картинках" | "изображениях" | "pictures" => "~/Pictures",
        "домашней папке" | "домашней папки" | "домашнюю папку" | "home" => {
            "~"
        }
        "текущей папке" | "текущей папки" | "этой папке" | "этой папки" | "ней" | "там" => {
            "@"
        }
        _ => return None,
    };
    Some(Request::List(kind, path.into()))
}
pub(super) fn parse(raw: &str, active: bool) -> Option<Request> {
    let clean = norm(raw).replace('№', " номер ");
    let mut v: Vec<_> = clean.split_whitespace().collect();
    while matches!(
        v.first(),
        Some(
            &("а"
                | "и"
                | "ну"
                | "давай"
                | "теперь"
                | "затем"
                | "джарвис"
                | "смотри"
                | "можешь"
                | "пожалуйста"
                | "ты"
                | "мне"
                | "тогда")
        )
    ) {
        v.remove(0);
    }
    if v.last() == Some(&"пожалуйста") {
        v.pop();
    }
    let s = v.join(" ");
    if matches!(
        s.as_str(),
        "что в ней"
            | "что в этой папке"
            | "покажи содержимое этой папки"
            | "что в нем"
            | "что внутри"
            | "что в этой папке находится"
    ) && active
    {
        return Some(Request::List(Kind::Any, "@".into()));
    }
    if active
        && matches!(
            s.as_str(),
            "покажи мне еще" | "покажи остальные" | "еще файлы"
        )
    {
        return Some(Request::More);
    }
    if let Some(req) = list(&s) {
        return Some(req);
    }
    if matches!(
        s.as_str(),
        "повтори список файлов" | "повтори список папок" | "покажи список еще раз"
    ) || active && matches!(s.as_str(), "повтори список" | "повтори" | "покажи список")
    {
        return Some(Request::Again);
    }
    if active
        && matches!(
            s.as_str(),
            "покажи еще" | "следующие" | "продолжи список" | "дальше" | "следующая страница списка"
        )
    {
        return Some(Request::More);
    }
    let open = matches!(
        v.first(),
        Some(&("открой" | "открыть" | "откроешь" | "открывай" | "открой-ка" | "раскрой"))
    );
    if open {
        v.remove(0);
    } else if !active
        || v.iter().any(|w| {
            !matches!(*w, "под" | "номером" | "номер" | "пункт" | "из" | "списка")
                && number(w).is_none()
                && noun(w).is_none()
        })
    {
        return None;
    }
    if v.iter().any(|w| w.contains(['/', char::from(92)])) {
        return None;
    }
    if v.is_empty() {
        return None;
    }
    if v.iter().any(|w| {
        matches!(
            *w,
            "вкладку"
                | "окно"
                | "приложение"
                | "песню"
                | "трек"
                | "контакт"
                | "сайт"
                | "видео"
                | "задачу"
                | "страницу"
                | "кнопку"
                | "сообщение"
                | "удали"
                | "переименуй"
                | "позвони"
                | "отправь"
                | "не"
        )
    }) {
        return None;
    }
    let mut kind = Kind::Any;
    let mut selection = None;
    let mut other = Vec::new();
    let mut reference = false;
    let mut pronoun = false;
    let mut explicit = false;
    for &w in &v {
        if let Some(k) = noun(w) {
            kind = k;
            explicit = true;
            continue;
        }
        let item = match w {
            "под"
            | "номером"
            | "номер"
            | "списка"
            | "списке"
            | "перечислял"
            | "перечислил"
            | "перечисляла"
            | "перечислила"
            | "перечисляешь"
            | "упомянул"
            | "называл"
            | "показывал"
            | "назвал"
            | "показал"
            | "озвучил"
            | "предложил"
            | "нашел"
            | "перечисленных"
            | "найденных" => {
                reference = true;
                continue;
            }
            "ее" | "его" | "эту" | "этот" | "ту" | "тот" | "него" | "нее" =>
            {
                pronoun = true;
                continue;
            }
            "мне"
            | "ты"
            | "у"
            | "из"
            | "по"
            | "в"
            | "пожалуйста"
            | "с"
            | "которую"
            | "который"
            | "которая"
            | "что"
            | "только"
            | "была"
            | "был"
            | "идет"
            | "своем"
            | "своего"
            | "нам"
            | "недавно"
            | "твоего"
            | "твоем"
            | "же"
            | "ранее"
            | "бы"
            | "сейчас"
            | "до"
            | "этого"
            | "там"
            | "меня"
            | "мной"
            | "которой" => continue,
            "последнюю" | "последний" | "последнее" => Pick::Last,
            _ => match number(w) {
                Some(n) => Pick::Number(n),
                None => {
                    other.push(w);
                    continue;
                }
            },
        };
        if selection.replace(item).is_some() {
            return Some(Request::Select(kind, Pick::Ambiguous));
        }
    }
    if !other.is_empty() {
        if reference && selection.is_some() {
            return Some(Request::Select(kind, Pick::Ambiguous));
        }
        if !reference
            && matches!(
                other.join(" ").as_str(),
                "загрузок"
                    | "загрузки"
                    | "документы"
                    | "документов"
                    | "рабочий стол"
                    | "музыка"
                    | "музыки"
                    | "изображения"
            )
        {
            return None;
        }
        if selection.is_some() || !(reference || explicit && active) {
            return None;
        }
        return Some(Request::Select(kind, Pick::Named(other.join(" "))));
    }
    let pick = selection.or_else(|| (pronoun && (active || explicit)).then_some(Pick::Same))?;
    if !open && !reference && !explicit && v.len() != 1 {
        return None;
    }
    Some(Request::Select(kind, pick))
}
#[derive(Clone, Debug)]
pub(super) struct Entry {
    path: PathBuf,
    label: String,
    dir: bool,
    stamp: Option<Stamp>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    canonical: PathBuf,
    dir: bool,
    #[cfg(unix)]
    inode: (u64, u64),
    #[cfg(not(unix))]
    created: std::time::SystemTime,
}
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = path.symlink_metadata().ok()?;
    if !path.is_absolute()
        || !(meta.is_file() || meta.is_dir())
        || path.to_str()?.trim() != path.to_str()?
        || path.to_str()?.chars().any(char::is_control)
    {
        return None;
    }
    Some(Stamp {
        canonical: path.canonicalize().ok()?,
        dir: meta.is_dir(),
        #[cfg(unix)]
        inode: {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino())
        },
        #[cfg(not(unix))]
        created: meta.created().ok()?,
    })
}
impl Entry {
    pub fn new(path: PathBuf) -> Self {
        let label = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .replace(char::is_control, " ");
        let stamp = stamp(&path);
        let dir = stamp.as_ref().is_some_and(|s| s.dir);
        Self {
            path,
            label,
            dir,
            stamp,
        }
    }
    pub(super) fn display_name(&self) -> String {
        format!("{}{}", self.label, if self.dir { "/" } else { "" })
    }
    pub(super) fn matches_name(&self, query: &str) -> bool {
        norm(&self.label) == query
            || self
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| norm(s) == query)
    }
    pub(super) fn matches_path(&self, path: &Path) -> bool {
        self.path == path
    }
    pub(super) fn matches_kind(&self, kind: Kind) -> bool {
        kind.accepts(self.dir)
    }
    fn matches_listing(&self, full: &str) -> bool {
        if self.label.is_empty() {
            return false;
        }
        full.strip_prefix(&self.label.to_lowercase())
            .is_some_and(|r| {
                let end = r
                    .trim_start_matches(['*', '»', '"', '/', char::from(96)])
                    .trim();
                end.is_empty()
                    || ["— ", "– ", "- ", "(", "["]
                        .iter()
                        .any(|p| end.starts_with(p))
            })
    }
    pub fn checked(&self, kind: Kind) -> Result<&Path, String> {
        if !kind.accepts(self.dir) {
            return Err(format!(
                "«{}» — {}. Уточните номер или название.",
                self.label,
                if self.dir { "папка" } else { "файл" }
            ));
        }
        let Some(old) = self.stamp.as_ref() else {
            return Err("Элемент недоступен или является ссылкой. Обновите список.".into());
        };
        if stamp(&self.path).as_ref() != Some(old) {
            return Err(format!(
                "«{}» перемещён, заменён или недоступен. Обновите список.",
                self.label
            ));
        }
        Ok(&self.path)
    }
}
// Accept just the names returned by the actual tool in the order they were
// presented. Never use a path proposed by a language model as a file source.
pub(super) fn align(items: &[Entry], answer: &str) -> Vec<Option<Entry>> {
    let mut out = Vec::new();
    let mut used = std::collections::HashSet::new();
    for line in answer.lines() {
        let line = line.trim_start_matches(|c: char| c.is_whitespace() || "-•*#".contains(c));
        let Some((num, content)) = line.split_once(['.', ')', ':', '—']) else {
            continue;
        };
        let Ok(n @ 1..=200) = num.trim().trim_matches('*').parse::<usize>() else {
            continue;
        };
        if !used.insert(n) {
            return vec![];
        }
        out.resize_with(out.len().max(n), || None);
        let content = content
            .trim()
            .trim_start_matches(['*', ' ', '«', '"', char::from(96)]);
        let full = content.to_lowercase();
        let mut hits = items.iter().filter(|e| e.matches_listing(&full));
        if let Some(hit) = hits.next()
            && hits.next().is_none()
        {
            out[n - 1] = Some(hit.clone());
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn natural_russian() {
        for x in [
            "Джарвис, открой папку под номером 6, которую ты перечислял.",
            "А теперь открой шестую папку.",
            "Открой папку №6",
            "открой папку номер шесть",
            "открой шестую папку из списка",
        ] {
            assert_eq!(
                parse(x, true),
                Some(Request::Select(Kind::Folder, Pick::Number(6))),
                "{x}"
            );
        }
        for x in [
            "открой 6",
            "открой шестой",
            "под номером шесть",
            "6",
            "открой ту, которую ты перечислил под номером 6",
        ] {
            assert_eq!(
                parse(x, true),
                Some(Request::Select(Kind::Any, Pick::Number(6))),
                "{x}"
            );
        }
        assert_eq!(
            parse("открой файл под номером 6", false),
            Some(Request::Select(Kind::File, Pick::Number(6)))
        );
        assert_eq!(
            parse("назови папки в загрузках", false),
            Some(Request::List(Kind::Folder, "~/Downloads".into()))
        );
        assert_eq!(
            parse("покажи файлы в ней", true),
            Some(Request::List(Kind::File, "@".into()))
        );
        for x in [
            "не открывай шестую",
            "позвони 6",
            "открой шестую вкладку",
            "открой браузер",
            "открой окно 6",
            "удали файл 6",
            "открой сайт 6",
            "что такое папка",
            "открой 6.pdf",
        ] {
            assert!(parse(x, true).is_none(), "{x}");
        }
        assert!(parse("6", false).is_none());
        for text in [
            "открой папку загрузок",
            "открой файл ~/Documents/1.pdf",
            "открой папку /tmp/пример",
        ] {
            assert!(parse(text, true).is_none(), "{text}");
        }
    }
    #[test]
    fn bind_only_real_names() {
        let items = ["А", "Б", "Б", "Планы.pdf"].map(|p| Entry::new(p.into()));
        let r = align(&items, "1. **Планы.pdf**\n2) Б\n3. Выдуман\n6. А/");
        assert_eq!(r[0].as_ref().unwrap().label, "Планы.pdf");
        assert_eq!(r[5].as_ref().unwrap().label, "А");
        assert!(r[1..5].iter().all(Option::is_none));
        assert!(align(&items, "1. А\n1. Планы.pdf").is_empty());
    }
}
