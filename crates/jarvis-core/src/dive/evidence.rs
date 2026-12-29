//! Local, read-only selection of evidence from an already validated window.
use super::{View, visible_nodes};
use std::collections::HashSet;

const BUDGET: usize = 3600;

#[derive(Default)]
pub(super) struct Evidence {
    lines: Vec<String>,
    fields: Vec<(String, usize)>,
}

fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

fn normalized(s: &str) -> String {
    words(s)
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е")
}

// Prefixes rank evidence only; they never authorize a literal answer.
fn terms(s: &str) -> impl Iterator<Item = String> + '_ {
    words(s)
        .filter(|word| word.chars().count() >= 3)
        .map(|word| {
            word.chars()
                .take(5)
                .collect::<String>()
                .to_lowercase()
                .replace('ё', "е")
        })
}

impl Evidence {
    pub(super) fn from_view(view: &View) -> Self {
        Self::new(
            visible_nodes(view)
                .map(|n| n.name.as_str())
                .chain(view.words.iter().map(String::as_str)),
        )
    }

    fn new<'a>(lines: impl IntoIterator<Item = &'a str>) -> Self {
        let mut seen = HashSet::new();
        let mut index = Self::default();
        for line in lines
            .into_iter()
            .flat_map(str::lines)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .take(1024)
        {
            if !seen.insert(line) {
                continue;
            }
            if line.len() <= 320
                && let Some((label, value)) = line.split_once([':', '='])
                && !value.trim().is_empty()
                && label.chars().count() <= 48
            {
                let key = normalized(label);
                if key.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
                    index.fields.push((key, index.lines.len()));
                }
            }
            index.lines.push(line.chars().take(320).collect());
        }
        index
    }

    /// Answer only a unique visible label/value pair. Never infer a value
    /// from an adjacent row, an editable field, or the model's previous turn.
    pub(super) fn field(&self, query: &str, exact: bool) -> Option<&str> {
        let q = normalized(query);
        let words = q.split_whitespace().collect::<Vec<_>>();
        let mut matches = self.fields.iter().filter(|(key, _)| {
            if exact {
                return key == &q;
            }
            words
                .windows(key.split_whitespace().count())
                .any(|part| part.iter().copied().eq(key.split_whitespace()))
        });
        let (_, pos) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let line = self.lines.get(*pos)?;
        let lower = line.to_lowercase();
        if [
            "парол",
            "password",
            "код",
            "otp",
            "pin",
            "токен",
            "token",
            "secret",
            "ключ",
            "key",
            "cvv",
            "cvc",
            "bearer",
            "https://",
            "http://",
        ]
        .iter()
        .any(|s| lower.contains(s))
        {
            return None;
        }
        Some(line)
    }

    pub(super) fn relevant(&self, query: &str) -> bool {
        let keys: HashSet<_> = terms(query)
            .filter(|s| s.chars().count() >= 4)
            .take(40)
            .collect();
        !keys.is_empty()
            && self
                .lines
                .iter()
                .any(|line| terms(line).any(|term| keys.contains(&term)))
    }

    pub(super) fn context(&self, query: &str) -> String {
        let mut remaining = BUDGET;
        let mut selected = vec![false; self.lines.len()];
        let mut include = |pos: usize| {
            if let Some(flag) = selected.get_mut(pos)
                && !*flag
                && let Some(line) = self.lines.get(pos)
                && let Some(left) = remaining.checked_sub(line.chars().count().saturating_add(1))
            {
                *flag = true;
                remaining = left;
            }
        };
        if self
            .lines
            .iter()
            .fold(self.lines.len(), |len, line| len.saturating_add(line.len()))
            >= BUDGET
        {
            let keys: HashSet<_> = terms(query).take(40).collect();
            let mut hits: Vec<_> = self
                .lines
                .iter()
                .enumerate()
                .filter_map(|(pos, line)| {
                    let score = terms(line)
                        .filter(|term| keys.contains(term))
                        .collect::<HashSet<_>>()
                        .len();
                    (score > 0).then_some((std::cmp::Reverse(score), pos))
                })
                .collect();
            hits.sort_unstable();
            for (_, pos) in hits.into_iter().take(24) {
                include(pos);
                include(pos.saturating_add(1));
                include(pos.saturating_sub(1));
            }
        }
        for pos in 0..self.lines.len() {
            include(pos);
        }
        self.lines
            .iter()
            .zip(selected)
            .filter_map(|(line, keep)| keep.then_some(line.as_str()))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_matches_and_adjacent_values_survive_a_full_window() {
        let mut lines: Vec<_> = (0..220)
            .map(|i| format!("Некоторая строка {i} с длинным описанием в таблице"))
            .collect();
        lines.extend([
            "Плотность раствора".into(),
            "1,13 г/см³".into(),
            "Плотность раствора".into(),
        ]);
        let index = Evidence::new(lines.iter().map(String::as_str));
        let text = index.context("Что можно сказать о плотности раствора?");
        assert!(text.contains("Плотность раствора\n1,13 г/см³"));
        assert_eq!(text.matches("Плотность раствора").count(), 1);
        assert!(text.chars().count() <= BUDGET);
    }

    #[test]
    fn automatic_search_competes_with_the_current_content_not_a_topic_list() {
        let doc = Evidence::new(["Криоскопическая константа", "Точка замерзания: 18°"]);
        assert!(doc.relevant("Почему изменилась точка замерзания?"));
        assert!(doc.relevant("Расскажи про криоскопическую константу"));
        assert!(!doc.relevant("Когда открыли Антарктиду?"));
        assert!(!doc.relevant("Кто такой Борис Пастернак?"));
    }

    #[test]
    fn literal_fields_are_discovered_not_whitelisted() {
        let index = Evidence::new([
            "Кванторизация: 73 мкФ",
            "Tensile strength: 480 MPa",
            "Кванторизация: 73 мкФ",
            "Пароль: hidden",
        ]);
        assert_eq!(
            index.field("Кванторизация?", true),
            Some("Кванторизация: 73 мкФ")
        );
        assert_eq!(
            index.field("Какова кванторизация на экране?", false),
            Some("Кванторизация: 73 мкФ")
        );
        assert_eq!(
            index.field("tensile strength", true),
            Some("Tensile strength: 480 MPa")
        );
        assert!(index.field("Как вычислить кванторизацию?", true).is_none());
        assert!(index.field("пароль", false).is_none());
        assert!(index.field("масса", false).is_none());
        assert!(
            Evidence::new(["Длина: 8", "Длина: 12"])
                .field("Длина?", true)
                .is_none()
        );
    }

    #[test]
    fn only_names_inside_the_permitted_view_are_used() {
        use jarvis_dive::drive::{App, Node, Role, Screen, Window, pilot::Rect};
        let node = |x, web, name: &str| Node {
            x,
            y: 10,
            web,
            role: Role::Text,
            name: name.into(),
            value: "not visible".into(),
            focused: false,
        };
        let view = View {
            screen: Screen {
                window: Window {
                    app: App::Browser,
                    pid: 7,
                    id: 2,
                },
                url: "https://example.org".into(),
                title: String::new(),
                nodes: vec![
                    node(7, true, "Allowed"),
                    node(7, false, "Toolbar"),
                    node(102, true, "Outside"),
                ],
            },
            rect: Rect {
                x: 0,
                y: 0,
                width: 100,
                height: 50,
            },
            words: vec!["Allowed".into(), "OCR".into()],
        };
        assert_eq!(
            Evidence::from_view(&view).context("Outside"),
            "Allowed\nOCR"
        );
    }
}
