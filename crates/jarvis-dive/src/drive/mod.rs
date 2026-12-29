//! Local, closed-loop navigation. A goal never carries coordinates or executable code.
//! The native adapter owns all OS handles and rechecks the hit target at dispatch.
mod intent;
mod labels;
pub mod phone;
pub mod pilot;
pub mod protect;
mod protocol;
pub use intent::parse;
use intent::{restricted, same_site};
use labels::clean;
use std::time::{Duration, Instant};
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mac;
#[cfg(windows)]
#[allow(unsafe_code)]
mod win;
#[cfg(target_os = "macos")]
pub use mac::{Bound, Native, manual, recent_input};
#[cfg(windows)]
pub use win::{Bound, Native, recent_input};
#[cfg(test)]
mod tests;
pub type Result<T, E = String> = std::result::Result<T, E>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Phone,
    Contacts,
    Browser(Option<String>),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Inspect,
    FocusSearch,
    Contact(String),
    Search(String),
    Fill(String),
    Click(String),
    Scroll(i32),
    Back,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub target: Target,
    pub steps: Vec<Step>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Edit,
    Search,
    Button,
    Link,
    Tab,
    Row,
    Text,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub role: Role,
    pub name: String,
    pub value: String,
    pub focused: bool,
    pub web: bool,
    pub x: i32,
    pub y: i32,
}
impl Node {
    fn field(&self) -> bool {
        matches!(self.role, Role::Edit | Role::Search)
    }
    pub fn searchable(&self) -> bool {
        let title = clean(&self.name);
        self.field()
            && !protect::file_action(&title)
            && ![
                "парол",
                "password",
                "passcode",
                "one-time code",
                "код подтверждения",
                "otp",
                "cvv",
                "billing",
                "address",
                "omnibox",
                "url bar",
            ]
            .iter()
            .any(|k| title.contains(k))
            && !title.contains("адрес")
            && (self.role == Role::Search
                || protect::search_label(&title)
                || title.split(|c: char| !c.is_alphanumeric()).any(|q| {
                    matches!(
                        q,
                        "search"
                            | "searchbox"
                            | "searchfield"
                            | "searchinput"
                            | "searchbar"
                            | "find"
                            | "поиск"
                            | "искать"
                            | "найти"
                            | "найдите"
                            | "поиска"
                    )
                })
                || [
                    "имя или номер",
                    "name or number",
                    "searchcontact",
                    "contactsearch",
                    "что ищем",
                    "что ищете",
                ]
                .iter()
                .any(|q| title.contains(q)))
    }
    fn same(&self, b: &Self) -> bool {
        self.role == b.role
            && self.web == b.web
            && self.name == b.name
            && self.x.abs_diff(b.x) <= 2
            && self.y.abs_diff(b.y) <= 2
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Phone,
    Contacts,
    PhoneLink,
    Application,
    Browser,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub app: App,
    pub pid: u32,
    pub id: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub window: Window,
    pub url: String,
    pub title: String,
    pub nodes: Vec<Node>,
}
pub enum Input<'a> {
    Click(&'a Node),
    Replace(&'a Node, &'a str),
    Submit(&'a Node),
    Scroll(i32),
    Back,
}
#[cfg(any(test, windows, target_os = "macos"))]
fn type_chunks(
    mut text: &str,
    cancelled: &dyn Fn() -> bool,
    mut send: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    while !text.is_empty() {
        if cancelled() {
            return Err(STOP.into());
        }
        let mut units = 0usize;
        let end = text
            .char_indices()
            .find_map(|(index, ch)| {
                units = units.saturating_add(ch.len_utf16());
                (units > 16).then_some(index)
            })
            .unwrap_or(text.len());
        let (part, rest) = text.split_at_checked(end).ok_or(CHANGED)?;
        send(part)?;
        text = rest;
    }
    Ok(())
}

pub trait Desktop {
    fn launch(&mut self, target: &Target) -> Result<()>;
    fn snapshot(&mut self) -> Result<Screen>;
    fn send(&mut self, current: &Screen, action: Input<'_>) -> Result<()>;
    /// Multi-event adapters also check cancellation between native input batches.
    fn send_checked(
        &mut self,
        current: &Screen,
        action: Input<'_>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        if cancelled() || self.escape() {
            return Err(STOP.into());
        }
        self.send(current, action)
    }
    fn escape(&self) -> bool {
        false
    }
    fn wait(&mut self) {
        self.wait_for(115)
    }
    fn wait_for(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms))
    }
}
const CHANGED: &str = "Окно или элемент изменились. Остановился до следующего нажатия.";
const STOP: &str = "Управление остановлено.";
fn one<'a>(mut it: impl Iterator<Item = &'a Node>) -> Result<Option<&'a Node>> {
    let first = it.next();
    if it.next().is_some() {
        return Err("Есть несколько совпадений. Уточните название.".into());
    }
    Ok(first)
}
fn named<'a>(screen: &'a Screen, names: &[&str], web: bool) -> Result<Option<&'a Node>> {
    for name in names {
        let target = clean(name);
        let candidates = screen.nodes.iter().filter(|n| {
            (!web || n.web)
                && matches!(n.role, Role::Link | Role::Button | Role::Tab | Role::Row)
                && clean(&n.name).trim_end_matches('…').trim_end()
                    == target.trim_end_matches('…').trim_end()
                && !target.trim_matches('…').is_empty()
        });
        if let Some(n) = one(candidates)? {
            return Ok(Some(n));
        }
    }
    if web && names.len() == 1 {
        return one(screen.nodes.iter().filter(|n| {
            n.web
                && matches!(n.role, Role::Button | Role::Link | Role::Tab | Role::Row)
                && labels::alias(names[0], &n.name)
        }));
    }
    Ok(None)
}
fn search_field(s: &Screen, web: bool) -> Result<Option<&Node>> {
    let mut fields = s.nodes.iter().filter(|n| (!web || n.web) && n.searchable());
    let focus = one(fields.clone().filter(|n| n.focused))?;
    if focus.is_some() {
        return Ok(focus);
    }
    let best = one(fields.clone().filter(|n| n.role == Role::Search))?;
    if best.is_some() {
        return Ok(best);
    }
    one(&mut fields)
}
fn match_contact(s: &Screen, query: &str) -> Result<bool> {
    if let Some(found) = phone::search_match(s, query) {
        return Ok(found);
    }
    let query = clean(query);
    let candidates = s.nodes.iter().filter(|n| {
        matches!(n.role, Role::Row | Role::Text | Role::Link | Role::Button)
            && n.name
                .split([',', '\n', '·', ';'])
                .next()
                .is_some_and(|label| clean(label) == query)
    });
    // AX/UIA often expose the same result as a row and its nested label.
    let mut points = Vec::<(i32, i32)>::new();
    for n in candidates {
        if !points
            .iter()
            .any(|(x, y)| y.abs_diff(n.y) < 12 && x.abs_diff(n.x) < 200)
        {
            points.push((n.x, n.y))
        }
    }
    if points.len() > 1 {
        return Err("Нашёл несколько совпадений. Оставил результаты открытыми.".into());
    }
    Ok(points.len() == 1)
}
fn changed(before: &Screen, after: &Screen) -> bool {
    before.url != after.url
        || before.title != after.title
        || before
            .nodes
            .iter()
            .filter(|n| n.web && !n.field())
            .map(|n| (&n.name, n.role, n.y))
            .ne(after
                .nodes
                .iter()
                .filter(|n| n.web && !n.field())
                .map(|n| (&n.name, n.role, n.y)))
}
struct Runner<'a, D> {
    os: &'a mut D,
    target: &'a Target,
    locked: Option<Window>,
    origin: Option<String>,
    deadline: Instant,
    cancelled: &'a dyn Fn() -> bool,
    progress: &'a mut dyn FnMut(&str),
}
impl<D: Desktop> Runner<'_, D> {
    fn settle(&mut self, round: usize) -> Result<()> {
        // Check a fast UI early, but preserve the total retry budget for slow apps.
        let mut left = [16u64, 32, 55, 90].get(round).copied().unwrap_or(135);
        while left > 0 {
            self.guard()?;
            let slice = left.min(28);
            self.os.wait_for(slice);
            left -= slice;
        }
        self.guard()
    }
    fn guard(&self) -> Result<()> {
        if (self.cancelled)() || self.os.escape() {
            Err(STOP.into())
        } else if Instant::now() >= self.deadline {
            Err("Истекло время управления.".into())
        } else {
            Ok(())
        }
    }
    fn allowed(&self, s: &Screen) -> bool {
        match (self.target, s.window.app) {
            (Target::Phone, App::Phone | App::PhoneLink | App::Contacts)
            | (Target::Contacts, App::Contacts | App::PhoneLink) => true,
            (Target::Browser(Some(host)), App::Browser) => same_site(host, &s.url),
            (Target::Browser(None), App::Browser) => intent::origin(&s.url)
                .is_some_and(|origin| self.origin.as_ref().is_none_or(|h| *h == origin)),
            _ => false,
        }
    }
    fn observe(&mut self) -> Result<Screen> {
        self.guard()?;
        let s = self.os.snapshot()?;
        self.guard()?;
        if !self.allowed(&s) || self.locked.as_ref() != Some(&s.window) {
            return Err(CHANGED.into());
        }
        if s.window.app == App::Browser && intent::private_page(&s.url) {
            return Err("Открылась страница входа или оплаты. Продолжите вручную.".into());
        }
        Ok(s)
    }
    fn open(&mut self) -> Result<Screen> {
        self.guard()?;
        (self.progress)("Открываю окно");
        self.os.launch(self.target)?;
        let mut reason = String::new();
        if matches!(self.target, Target::Browser(None)) {
            (self.progress)("Проверяю адрес открытой страницы")
        }
        for round in 0..52 {
            self.guard()?;
            match self.os.snapshot() {
                Ok(s) if self.allowed(&s) => {
                    self.guard()?;
                    self.locked = Some(s.window.clone());
                    self.origin = intent::origin(&s.url);
                    return Ok(s);
                }
                Ok(_) => {
                    reason = "Не удалось проверить приложение или адрес сайта. Ввод отменён.".into()
                }
                Err(e) => reason = e,
            }
            self.settle(round)?;
        }
        Err(reason)
    }
    fn act(&mut self, s: &Screen, a: Input<'_>) -> Result<()> {
        self.guard()?;
        if let Input::Click(node) = &a
            && (protect::file_action(&node.name)
                || (node.role == Role::Link && protect::file_action(&node.value)))
        {
            return Err(protect::PROTECTED.into());
        }
        let polls_value = matches!(a, Input::Replace(..));
        self.os.send_checked(s, a, self.cancelled)?;
        if !polls_value {
            self.settle(0)?;
        }
        self.guard()
    }
    fn click(&mut self, s: &Screen, node: &Node) -> Result<()> {
        let current = self.observe()?;
        if s.url != current.url || s.title != current.title {
            return Err(CHANGED.into());
        }
        let n = one(current.nodes.iter().filter(|n| n.same(node)))?.ok_or(CHANGED)?;
        self.act(&current, Input::Click(n))
    }
    fn find_search(&mut self, web: bool) -> Result<(Screen, Node)> {
        (self.progress)("Ищу поле поиска");
        let mut nav = false;
        let mut reveal = false;
        for round in 0..28 {
            let s = self.observe()?;
            if !web && !nav {
                let tabs: &[&str] = match s.window.app {
                    App::PhoneLink => &["Звонки", "Вызовы", "Calls"],
                    App::Phone => &["Контакты", "Contacts"],
                    _ => &[],
                };
                if let Some(tab) = named(&s, tabs, false)? {
                    self.click(&s, tab)?;
                    nav = true;
                    continue;
                }
                if s.window.app == App::PhoneLink
                    && !s.nodes.iter().any(|n| {
                        n.field()
                            && ["телефон", "phone", "contact", "контакт", "номер", "number"]
                                .iter()
                                .any(|p| clean(&n.name).contains(p))
                    })
                {
                    self.settle(round)?;
                    continue;
                }
            }
            if let Some(field) = search_field(&s, web)? {
                let n = field.clone();
                return Ok((s, n));
            }
            if !reveal
                && round >= 2
                && let Some(n) = named(
                    &s,
                    &[
                        "Поиск",
                        "Search",
                        "Найти",
                        "Search contacts",
                        "Поиск контактов",
                        "Показать поиск",
                        "Open search",
                    ],
                    web,
                )?
            {
                self.click(&s, n)?;
                reveal = true;
                continue;
            }
            self.settle(round)?;
        }
        Err(if web {
            "Не вижу доступное поле поиска на странице. Проверьте вкладку и всплывающие окна."
        } else {
            "Не вижу поиск контактов. Проверьте доступ к контактам и настройку телефона."
        }
        .into())
    }
    fn focus_search(&mut self) -> Result<String> {
        let screen = self.observe()?;
        let (screen, field) = match search_field(&screen, false)?.cloned() {
            Some(field) => (screen, field),
            None => self.find_search(false)?,
        };
        if field.web {
            return Err(CHANGED.into());
        }
        if !field.focused {
            self.click(&screen, &field)?;
        }
        for round in 0..10 {
            let current = self.observe()?;
            if search_field(&current, false)?.is_some_and(|n| {
                n.focused && !n.web && n.role == field.role && n.value == field.value
            }) {
                return Ok("Поле поиска в фокусе.".into());
            }
            self.settle(round)?;
        }
        Err("Поле поиска не подтвердило фокус. Повторно не нажимаю.".into())
    }
    fn fill(&mut self, q: &str, web: bool) -> Result<Screen> {
        let (s, n) = self.find_search(web)?;
        if !n.focused {
            self.click(&s, &n)?;
        }
        let mut typed = false;
        for round in 0..20 {
            let current = self.observe()?;
            if (current.url != s.url || current.title != s.title) && !typed {
                return Err(CHANGED.into());
            }
            if let Some(field) = search_field(&current, web)?
                && field.focused
            {
                if !typed
                    && !field.same(&n)
                    && !(field.role == n.role
                        && field.name == n.name
                        && field.web == n.web
                        && current
                            .nodes
                            .iter()
                            .filter(|v| v.searchable() && v.web == web)
                            .count()
                            == 1)
                {
                    return Err(CHANGED.into());
                }
                if field.value == q {
                    return Ok(current);
                }
                if !typed {
                    (self.progress)("Ввожу запрос");
                    self.act(&current, Input::Replace(field, q))?;
                    typed = true;
                    continue;
                }
            }
            self.settle(round)?;
        }
        Err("Не удалось проверить фокус и введённый текст. Повторно вводить его не буду.".into())
    }
    fn contact(&mut self, q: &str) -> Result<String> {
        self.fill(q, false)?;
        (self.progress)("Проверяю результаты");
        let mut prev = false;
        for round in 0..25 {
            let s = self.observe()?;
            let correct = search_field(&s, false)?.is_some_and(|n| clean(&n.value) == clean(q));
            let found = correct && match_contact(&s, q)?;
            if found && prev {
                return Ok(format!("Нашёл контакт «{q}». Результаты открыты."));
            }
            prev = found;
            self.settle(round)?;
        }
        Err(format!(
            "Ввёл «{q}», но точного совпадения в результатах не вижу."
        ))
    }
    fn wait_change(&mut self, before: &Screen) -> Result<Screen> {
        for round in 0..26 {
            let s = self.observe()?;
            if changed(before, &s) {
                self.settle(1)?;
                let confirmed = self.observe()?;
                if changed(before, &confirmed) {
                    return Ok(confirmed);
                }
            }
            self.settle(round)?;
        }
        Err(
            "Действие отправлено, но изменение страницы не подтвердилось. Повторять не буду."
                .into(),
        )
    }
    fn web(&mut self, step: &Step) -> Result<String> {
        match step {
            Step::Fill(q) => {
                self.fill(q, true)?;
                Ok("Текст в поле поиска проверен.".into())
            }
            Step::Search(q) => {
                let before = self.fill(q, true)?;
                let f = search_field(&before, true)?
                    .filter(|n| n.focused && n.value == *q)
                    .ok_or(CHANGED)?;
                (self.progress)("Запускаю поиск");
                self.act(&before, Input::Submit(f))?;
                self.wait_change(&before)?;
                Ok(format!("Выполнил поиск «{q}». Страница изменилась."))
            }
            Step::Click(name) => {
                if restricted(name) {
                    return Err("Подтвердите это действие вручную.".into());
                }
                (self.progress)("Проверяю подпись и положение кнопки");
                for round in 0..22 {
                    let s = self.observe()?;
                    if let Some(n) = named(&s, &[name], true)? {
                        if restricted(&n.name) {
                            return Err("Нужна ручная проверка кнопки.".into());
                        }
                        self.click(&s, n)?;
                        self.wait_change(&s)?;
                        return Ok(format!("Нажал «{name}». Страница изменилась."));
                    }
                    self.settle(round)?;
                }
                Err(format!("Не вижу доступную кнопку или ссылку «{name}»."))
            }
            Step::Scroll(_) | Step::Back => {
                let s = self.observe()?;
                if !s.nodes.iter().any(|n| n.web) {
                    return Err("Содержимое вкладки недоступно.".into());
                }
                let op = if let Step::Scroll(d) = step {
                    Input::Scroll(*d)
                } else {
                    Input::Back
                };
                self.act(&s, op)?;
                self.wait_change(&s)?;
                Ok("Страница изменилась.".into())
            }
            _ => Err("Поиск контактов доступен в приложении телефона.".into()),
        }
    }
}
pub fn run(
    os: &mut impl Desktop,
    plan: &Plan,
    cancel: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(&str),
) -> Result<String> {
    run_checked(os, plan, None, cancel, progress)
}
/// Use a pre-observed window for callers that already chose a control.
pub fn run_in_window(
    os: &mut impl Desktop,
    plan: &Plan,
    expected: &Screen,
    cancel: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(&str),
) -> Result<String> {
    if plan.target != Target::Browser(None) {
        return Err(CHANGED.into());
    }
    run_checked(os, plan, Some(expected), cancel, progress)
}
fn run_checked(
    os: &mut impl Desktop,
    plan: &Plan,
    expected: Option<&Screen>,
    cancel: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(&str),
) -> Result<String> {
    intent::validate(plan)?;
    let mut r = Runner {
        os,
        target: &plan.target,
        locked: None,
        origin: None,
        deadline: Instant::now() + Duration::from_secs(40),
        cancelled: cancel,
        progress,
    };
    let start = if let Some(expected) = expected {
        r.locked = Some(expected.window.clone());
        r.origin = intent::origin(&expected.url);
        let s = r.observe()?;
        if s.url != expected.url || s.title != expected.title {
            return Err(CHANGED.into());
        }
        s
    } else {
        r.open()?
    };
    let mut result = match start.window.app {
        App::Phone => "Открыл Телефон.",
        App::Contacts => "Открыл Контакты.",
        App::PhoneLink => "Открыл Связь с телефоном.",
        App::Browser => "Сайт открыт.",
        App::Application => return Err(CHANGED.into()),
    }
    .to_owned();
    for step in &plan.steps {
        result = match step {
            Step::Inspect if start.window.app != App::Browser => phone::describe_controls(&start),
            Step::FocusSearch if start.window.app != App::Browser => r.focus_search()?,
            Step::Contact(q) if start.window.app != App::Browser => r.contact(q)?,
            _ if start.window.app == App::Browser => r.web(step)?,
            _ => return Err("Команда не подходит для этого окна.".into()),
        };
    }
    r.guard()?;
    Ok(result)
}

impl Screen {
    /// Labels for the existing tool loop. Do not copy field values or URLs into prompts.
    pub fn controls(&self) -> String {
        self.nodes
            .iter()
            .filter(|n| n.web && (!n.field() || n.searchable()) && !matches!(n.role, Role::Text))
            .take(55)
            .map(|n| {
                let label = n.name.split_whitespace().collect::<Vec<_>>().join(" ");
                let role = if n.searchable() {
                    "search"
                } else {
                    match n.role {
                        Role::Link => "link",
                        Role::Row => "list item",
                        Role::Tab => "tab",
                        _ => "button",
                    }
                };
                format!("{} · {}", role, label.chars().take(105).collect::<String>())
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn named_search(&self, name: &str) -> bool {
        let key = clean(name);
        !key.is_empty()
            && search_field(self, true).ok().flatten().is_some_and(|n| {
                clean(&n.name) == key
                    || ["поиск", "search", "поиск по сайту"].contains(&key.as_str())
            })
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn check_process(pid: u32, name: &str) -> Result<()> {
    let target = name.to_ascii_lowercase();
    if protect::process_blocked(name)
        || pid == std::process::id()
        || [
            "terminal",
            "iterm",
            "wezterm",
            "xcode",
            "powershell",
            "cmd",
            "pwsh",
            "conhost",
            "windowsterminal",
            "console",
            "code",
            "1password",
            "keychain",
            "password",
            "authenticator",
            "keypass",
            "keepass",
            "bitwarden",
            "system settings",
            "systempreferences",
            "securityagent",
            "loginwindow",
            "jarvis",
            "regedit",
            "sudo",
            "shell",
            "taskmgr",
            "credential",
            "alacritty",
            "warp",
            "kitty",
            "ghostty",
        ]
        .iter()
        .any(|k| target.contains(k))
    {
        return Err(
            "Выберите обычное приложение. Системные, секретные и командные окна недоступны.".into(),
        );
    }
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
impl Bound {
    pub fn process_name(&self) -> &str {
        &self.process
    }
}
#[cfg(any(windows, target_os = "macos"))]
pub fn application_allowed(name: &str) -> bool {
    check_process(0, name).is_ok()
}
