//! Window task grammar and observation/action types shared with native adapters.
use super::Screen;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Background,
    Guide,
    Watch,
}
#[derive(Clone, Debug)]
pub struct Task {
    pub goal: String,
    pub mode: Mode,
}
pub fn request(input: &str) -> Option<Task> {
    let s = input.trim().trim_start_matches(['«', '"']);
    fn tail<'a>(s: &'a str, words: &[&str]) -> Option<&'a str> {
        for word in words {
            if s.get(..word.len())
                .is_some_and(|x| x.to_lowercase() == *word)
            {
                let rest = &s[word.len()..];
                if rest.starts_with(|c: char| c.is_alphanumeric()) {
                    continue;
                }
                return Some(
                    rest.trim_start_matches(|c: char| c.is_whitespace() || ",:–—.-".contains(c)),
                );
            }
        }
        None
    }
    let s = tail(s, &["джарвис", "jarvis", "жарвис"]).unwrap_or(s);
    let explicit = tail(s, &["дайв", "dive"]);
    let s = explicit.unwrap_or(s);
    if explicit.is_none() && s.to_lowercase().starts_with("покажи как") {
        return None;
    }
    let (mode, core) = if let Some(goal) = tail(
        s,
        &[
            "в фоне",
            "в фоновом режиме",
            "автопилот",
            "фоновый режим",
            "режим агента",
            "агент",
            "выполни сам",
            "сделай сам",
        ],
    ) {
        (Mode::Background, goal)
    } else if let Some(goal) = tail(
        s,
        &[
            "покажи куда нажать",
            "покажи как",
            "режим подсказок",
            "подскажи куда нажать",
        ],
    ) {
        (Mode::Guide, goal)
    } else {
        let goal = tail(
            s,
            &["наблюдай за окном", "следи за окном", "наблюдай за экраном"],
        )?;
        (Mode::Watch, goal)
    };
    Some(Task {
        mode,
        goal: core.trim().to_owned(),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}
impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x
            && y >= self.y
            && x.abs_diff(self.x) < self.width
            && y.abs_diff(self.y) < self.height
    }
}
#[derive(Clone, Debug)]
pub struct View {
    pub screen: Screen,
    pub rect: Rect,
    pub words: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Press,
    Write(String),
    Submit,
    Scroll(i32),
}
#[derive(Clone, Debug)]
pub struct Action {
    pub id: usize,
    pub op: Op,
}
