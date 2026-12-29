//! Voice selection is valid only for the short-lived list the user just saw.
//! The planner cannot issue a numbered selection. Keep no AX handles or pixels.
use super::*;
const COUNT: usize = 8;
const AGAIN: &str = "Список кнопок изменился или устарел. Скажите «Покажи кнопки».";
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    List,
    Next,
    Choose(usize),
    Locate(String),
    Watch(String),
}
pub fn request(input: &str) -> Option<Request> {
    if input.len() > 420 || input.contains(['\n', '\r', ';']) {
        return None;
    }
    let text = clean(input);
    let x = intent::after(&text, &["джарвис", "жарвис", "jarvis"]).unwrap_or(&text);
    let x = intent::after(x, &["агент", "дайв", "dive", "пожалуйста"]).unwrap_or(x);
    if (x.starts_with("следи ") || x.starts_with("наблюдай "))
        && let Some(task) = super::request(x)
        && task.mode == Mode::Watch
        && let Some(text) = intent::after(
            &task.goal,
            &[
                "пока не появится текст",
                "пока не появится надпись",
                "пока не появится",
                "пока не будет видно",
            ],
        )
        && (2..=90).contains(&text.chars().count())
        && !sensitive(text)
    {
        return Some(Request::Watch(clean(text)));
    }
    match x {
        "покажи кнопки"
        | "покажи кнопки в окне"
        | "покажи кнопки окна"
        | "какие кнопки в окне"
        | "что можно нажать"
        | "что здесь можно нажать"
        | "пронумеруй кнопки"
        | "какие здесь кнопки"
        | "list controls"
        | "show buttons" => return Some(Request::List),
        "следующие кнопки" | "покажи еще кнопки" | "дальше по списку кнопок" | "next buttons" =>
        {
            return Some(Request::Next);
        }
        _ => {}
    }
    if let Some(label) = intent::after(
        x,
        &[
            "где кнопка",
            "покажи кнопку",
            "подсвети кнопку",
            "найди кнопку",
            "покажи где кнопка",
            "покажи куда нажать на кнопку",
            "покажи, где кнопка",
            "locate button",
        ],
    ) {
        if label.is_empty() || intent::restricted(label) {
            return None;
        }
        return Some(Request::Locate(label.to_string()));
    }
    let tail = intent::after(
        x,
        &[
            "нажми на",
            "нажми",
            "выбери",
            "открой пункт",
            "press button",
        ],
    )?;
    let key = intent::after(
        tail,
        &[
            "кнопку номер",
            "кнопку под номером",
            "номер",
            "пункт номер",
            "пункт",
        ],
    )
    .unwrap_or(tail);
    let n = match key.trim_end_matches(" кнопку") {
        "первую" | "первый" | "один" => 1,
        "вторую" | "второй" | "два" => 2,
        "третью" | "третий" | "три" => 3,
        "четвертую" | "четвертый" | "четыре" => 4,
        "пятую" | "пятый" | "пять" => 5,
        "шестую" | "шестой" | "шесть" => 6,
        "седьмую" | "седьмой" | "семь" => 7,
        "восьмую" | "восьмой" | "восемь" => 8,
        k if key != tail || x.starts_with("press button ") => k.parse::<usize>().ok()?,
        _ => return None,
    };
    Some(Request::Choose(n))
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    role: Role,
    name: String,
    value: String,
    x: i32,
    y: i32,
}
impl Key {
    fn of(n: &Node) -> Self {
        Self {
            role: n.role,
            name: n.name.clone(),
            value: n.value.clone(),
            x: n.x,
            y: n.y,
        }
    }
}
#[derive(Debug)]
pub struct Menu {
    created: Instant,
    window: Window,
    title: String,
    url: String,
    rect: Rect,
    keys: Vec<Key>,
    offset: usize,
}
fn items(v: &View) -> Result<Vec<(usize, &Node)>> {
    check_page(&v.screen, &mut None)?;
    let task = Task {
        mode: Mode::Background,
        goal: String::new(),
    };
    let mut list = nodes(v)
        .filter(|(id, n)| {
            matches!(n.role, Role::Button | Role::Tab | Role::Link | Role::Row)
                && n.name.chars().count() <= 62
                && n.value.len() <= 1024
                && !n.name.chars().any(|c| {
                    c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
                && (v.screen.window.app == App::Browser || !n.web)
                && validate(
                    &task,
                    v,
                    &Action {
                        id: *id,
                        op: Op::Press,
                    },
                )
                .is_ok()
        })
        .collect::<Vec<_>>();
    list.sort_by_key(|(_, n)| (n.y, n.x));
    list.truncate(80);
    if list.is_empty() {
        return Err("Нет видимых кнопок для безопасной навигации.".into());
    }
    Ok(list)
}
impl Menu {
    pub fn build(v: &View) -> Result<Self> {
        let keys = items(v)?.into_iter().map(|(_, n)| Key::of(n)).collect();
        Ok(Self {
            window: v.screen.window.clone(),
            title: v.screen.title.clone(),
            url: v.screen.url.clone(),
            rect: v.rect,
            keys,
            offset: 0,
            created: Instant::now(),
        })
    }
    fn current<'v>(&self, v: &'v View) -> Result<Vec<(usize, &'v Node)>> {
        if self.created.elapsed() > Duration::from_secs(40)
            || v.screen.window != self.window
            || v.screen.title != self.title
            || v.screen.url != self.url
            || v.rect != self.rect
        {
            return Err(AGAIN.into());
        }
        let now = items(v)?;
        if now
            .iter()
            .map(|(_, n)| Key::of(n))
            .ne(self.keys.iter().cloned())
        {
            return Err(AGAIN.into());
        }
        Ok(now)
    }
    pub fn page(&mut self, v: &View) -> Result<()> {
        self.current(v)?;
        self.offset = if self.offset + COUNT >= self.keys.len() {
            0
        } else {
            self.offset + COUNT
        };
        self.created = Instant::now();
        Ok(())
    }
    pub fn describe(&self) -> String {
        let mut line = self
            .keys
            .iter()
            .skip(self.offset)
            .take(COUNT)
            .enumerate()
            .map(|(i, k)| format!("{} — {}", i + 1, bounded(&k.name, 62)))
            .collect::<Vec<_>>()
            .join(". ");
        if self.keys.len() > COUNT {
            line.push_str(". Ещё есть кнопки. Скажите «Следующие кнопки».")
        }
        line
    }
    pub fn choose(&self, v: &View, n: usize) -> Result<Action> {
        if !(1..=COUNT).contains(&n) {
            return Err("Назовите номер из списка.".into());
        }
        let now = self.current(v)?;
        let (id, button) = now
            .get(self.offset + n - 1)
            .ok_or("Такого номера в списке нет.")?;
        if now.iter().filter(|(_, other)| other.same(button)).count() != 1 {
            return Err(AGAIN.into());
        }
        Ok(Action {
            id: *id,
            op: Op::Press,
        })
    }
}
pub fn has_text(v: &View, wanted: &str) -> bool {
    !wanted.is_empty()
        && !sensitive(wanted)
        && nodes(v).any(|(_, n)| !n.field() && clean(&n.name) == wanted)
}
pub fn locate(v: &View, name: &str) -> Result<(String, (i32, i32))> {
    let visible = items(v)?;
    let exact = visible.iter().any(|(_, n)| clean(&n.name) == clean(name));
    let mut found = visible.iter().filter(|(_, n)| {
        if exact {
            clean(&n.name) == clean(name)
        } else {
            super::super::labels::alias(name, &n.name)
        }
    });
    let n = found
        .next()
        .ok_or("Не нашёл эту кнопку. Скажите «Покажи кнопки».")?
        .1;
    if found.next().is_some() {
        return Err("Несколько совпадений. Скажите «Покажи кнопки» и выберите номер.".into());
    }
    Ok((n.name.clone(), (n.x, n.y)))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn demo() -> View {
        let labels = [
            "Settings",
            "Chats",
            "Delete",
            "Оплатить",
            "Send",
            "Call",
            "Home",
        ];
        let nodes = labels
            .into_iter()
            .enumerate()
            .map(|(idx, label)| Node {
                role: Role::Button,
                name: label.to_owned(),
                value: "".into(),
                web: false,
                focused: false,
                x: 30,
                y: 20 + idx as i32 * 30,
            })
            .collect();
        View {
            screen: Screen {
                window: Window {
                    app: App::Application,
                    pid: 1,
                    id: 2,
                },
                nodes,
                title: "Test".into(),
                url: "".into(),
            },
            rect: Rect {
                x: 0,
                y: 0,
                width: 500,
                height: 500,
            },
            words: vec![],
        }
    }
    #[test]
    fn watching_exact_text_never_reads_edit_fields() {
        assert_eq!(
            request("Следи за окном, пока не появится «Готово»"),
            Some(Request::Watch("готово".into()))
        );
        let mut v = demo();
        v.screen.nodes[0].name = "Готово".into();
        assert!(has_text(&v, "готово"));
        v.screen.nodes[0].role = Role::Edit;
        assert!(!has_text(&v, "готово"));
    }
    #[test]
    fn numbers_are_local_and_explicit() {
        assert_eq!(
            request("Джарвис, нажми вторую кнопку."),
            Some(Request::Choose(2))
        );
        assert_eq!(request("нажми кнопку номер 2"), Some(Request::Choose(2)));
        for msg in [
            "не нажимай вторую",
            "нажми 2",
            "скажи нажми вторую",
            "нажми вторую и удали",
            "вторую",
        ] {
            assert_eq!(request(msg), None)
        }
    }
    #[test]
    fn numbers_never_survive_changed_targets() {
        let mut v = demo();
        let mut m = Menu::build(&v).unwrap();
        assert_eq!(m.keys.len(), 3);
        assert_eq!(locate(&v, "Настройки").unwrap().1, (30, 20));
        assert_eq!(m.choose(&v, 2).unwrap().id, 1);
        assert!(m.choose(&v, 0).is_err());
        v.screen.window.id += 1;
        assert!(m.choose(&v, 2).is_err());
        v.screen.window.id -= 1;
        v.screen.nodes[1].y += 3;
        assert!(m.choose(&v, 2).is_err());
        v.screen.nodes[1].y -= 3;
        m.created -= Duration::from_secs(41);
        assert!(m.choose(&v, 2).is_err());
    }
    #[test]
    fn menu_rejects_sensitive_sites_and_labels() {
        let mut v = demo();
        v.screen.window.app = App::Browser;
        v.screen.url = "https://example.org/login".into();
        for n in &mut v.screen.nodes {
            n.web = true
        }
        assert!(Menu::build(&v).is_err());
    }
}
