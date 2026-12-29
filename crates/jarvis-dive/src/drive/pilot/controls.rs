//! Short desktop requests. The local user supplies both the application and
//! the literal control names. Never infer a website from a bare button name.
use super::super::labels::{alias, navigation_alias};
use super::super::{Step, protect};
use super::*;
use intent::{after, split_actions, trim, web_step};

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub app: Option<String>,
    pub steps: Vec<Step>,
}
impl Request {
    pub fn launch_only(&self) -> bool {
        self.app.is_some() && self.steps.is_empty()
    }
}
fn known(name: &str) -> Option<&'static str> {
    Some(match clean(name).as_str() {
        "телеграм" | "телеграмм" | "телеграме" | "телеграмме" | "telegram" | "telegram desktop" => {
            "Telegram"
        }
        "спотифай" | "spotify" => "Spotify",
        "калькулятор" | "калькуляторе" | "calculator" | "calculatorapp" | "calc" => {
            "Calculator"
        }
        "музыка" | "музыку" | "музыке" | "apple music" | "music" | "applemusic" => {
            if cfg!(windows) {
                "Apple Music"
            } else {
                "Music"
            }
        }
        "дискорд" | "дискорде" | "discord" => "Discord",
        "ватсап" | "ватсапе" | "whatsapp" => "WhatsApp",
        "zoom" | "зум" | "зуме" | "zoom.us" => "Zoom",
        "steam" | "стим" | "стиме" => "Steam",
        "signal" | "сигнале" => "Signal",
        "viber" | "вайбер" | "вайбере" => "Viber",
        "teams" | "тимс" | "тимсе" | "microsoft teams" | "ms-teams" => "Microsoft Teams",
        "карты" | "картах" | "maps" => "Maps",
        "календаре" | "календарь" | "calendar" => "Calendar",
        "подкасты" | "подкастах" | "podcasts" => "Podcasts",
        "фото" | "photos" | "microsoft photos" => "Photos",
        "vlc" | "влс" | "влс плеере" => "VLC",
        "почте" | "почта" | "почту" | "mail" => "Mail",
        "часы" | "часах" | "clock" => "Clock",
        "погоде" | "погода" | "погоду" | "weather" => "Weather",
        "notion" | "ноушен" | "ноушене" => "Notion",
        "слак" | "слаке" | "slack" => "Slack",
        _ => return None,
    })
}
pub fn known_app(name: &str) -> bool {
    known(name).is_some()
}
pub fn matches_process(want: &str, actual: &str) -> bool {
    let key = |s: &str| {
        let s = clean(s);
        let s = s.trim_end_matches(".exe");
        clean(known(s).unwrap_or(s)).replace(' ', "")
    };
    !want.is_empty() && key(want) == key(actual)
}
pub(super) fn launch_name(s: &str) -> Option<String> {
    let s = trim(s);
    if s.is_empty()
        || s.chars().count() > 64
        || !s.starts_with(char::is_alphanumeric)
        || !s.chars().all(|c| c.is_alphanumeric() || " +-_".contains(c))
        || protect::process_blocked(s)
        || s.contains(" и ")
    {
        return None;
    }
    Some(known(s).unwrap_or(s).to_owned())
}
fn separate(s: &str) -> Option<(&str, &str)> {
    for (i, c) in s.char_indices() {
        if c != ' ' && c != ',' {
            continue;
        }
        let tail = trim(&s[i + c.len_utf8()..]);
        let tail = after(tail, &["и затем", "а затем", "и", "затем", "потом"]).unwrap_or(tail);
        if after(
            tail,
            &[
                "найди",
                "поищи",
                "нажми",
                "введи",
                "кликни",
                "прокрути",
                "выбери",
                "нажать",
                "вернись назад",
                "пролистай",
                "покажи кнопки",
                "открой раздел",
                "открой вкладку",
                "перейди в раздел",
                "перейди на вкладку",
                "открой настройки",
                "открой меню",
                "открой плейлисты",
                "открой профиль",
                "открой чаты",
            ],
        )
        .is_some()
        {
            return Some((trim(&s[..i]), tail));
        }
    }
    None
}
pub fn parse(input: &str, agent: bool) -> Option<Result<Request>> {
    if input.len() > 1400 || input.contains(['\n', '\r']) {
        return None;
    }
    let s = trim(input);
    let s = after(s, &["джарвис", "jarvis", "жарвис"]).unwrap_or(s);
    let s = after(s, &["пожалуйста"]).unwrap_or(s);
    let s = after(s, &["дайв", "dive"]).unwrap_or(s);
    if intent::phone_inspection(s).is_some() {
        return None;
    }
    if let Some(name) = after(
        s,
        &["покажи кнопки в приложении", "покажи кнопки в программе"],
    )
    .or_else(|| after(s, &["покажи кнопки в"]).and_then(known))
    {
        return Some(Ok(Request {
            app: Some(launch_name(name)?),
            steps: vec![Step::Inspect],
        }));
    }
    if let Some((head, name)) = s.rsplit_once(" в ")
        && let Some(chosen) = known(name)
        && after(
            head,
            &["открой приложение", "запусти приложение", "открой сайт"],
        )
        .is_none()
        && after(
            head,
            &[
                "открой",
                "нажми",
                "найди",
                "поищи",
                "выбери",
                "перейди",
                "кликни",
            ],
        )
        .is_some()
        && split_actions(head).len() == 1
    {
        return Some(web_step(head).map(|step| Request {
            app: Some(chosen.to_owned()),
            steps: vec![step],
        }));
    }
    if let Some((name, tail)) = s.split_once(',')
        && let Some(chosen) = known(name)
        && after(
            tail.trim(),
            &["открой", "нажми", "выбери", "найди", "перейди", "поищи"],
        )
        .is_some()
    {
        let t = tail.trim();
        let cmd = if after(t, &["открой"]).is_some()
            && after(t, &["открой раздел", "открой вкладку"]).is_none()
        {
            format!("нажми {}", after(t, &["открой"]).unwrap_or(t))
        } else {
            t.to_owned()
        };
        return parse(&format!("в приложении {chosen} {cmd}"), agent);
    }
    if let Some(label) = after(
        s,
        &[
            "открой раздел",
            "перейди в раздел",
            "перейди на вкладку",
            "нажми на вкладку",
            "нажми на пункт",
            "выбери пункт",
            "открой пункт меню",
        ],
    ) {
        return Some(web_step(&format!("нажми {label}")).map(|step| Request {
            app: None,
            steps: vec![step],
        }));
    }
    let mut explicit = false;
    if after(
        s,
        &[
            "нажми на сайте",
            "нажми в браузере",
            "нажми на странице",
            "нажми на ссылку",
            "в браузере",
            "на сайте",
            "открой сайт",
            "перейди на сайт",
        ],
    )
    .is_some()
    {
        return None;
    }
    if let Some(rest) = after(
        s,
        &[
            "найди в приложении",
            "найди в",
            "поищи в приложении",
            "поищи в",
        ],
    ) && let Some((name, query)) = rest.split_once(' ')
        && let Some(chosen) = known(name)
        && !query.trim().is_empty()
        && split_actions(query).len() == 1
    {
        let query = format!("найди {query}");
        return Some(web_step(&query).map(|step| Request {
            app: Some(chosen.into()),
            steps: vec![step],
        }));
    }
    let (app, ops) = if let Some(rest) = after(
        s,
        &[
            "в текущем окне",
            "в активном окне",
            "в этом окне",
            "в текущем приложении",
            "в этом приложении",
        ],
    ) {
        explicit = true;
        (None, rest)
    } else if let Some(rest) = after(
        s,
        &[
            "открой приложение",
            "запусти приложение",
            "в приложении",
            "в программе",
            "в окне",
            "открой",
            "запусти",
            "в",
        ],
    ) {
        let specific = after(
            s,
            &[
                "открой приложение",
                "запусти приложение",
                "в приложении",
                "в программе",
                "в окне",
            ],
        )
        .is_some();
        let launch = after(s, &["открой", "запусти"]).is_some();
        let current = after(s, &["в окне", "в приложении"]).is_some()
            && after(
                rest,
                &[
                    "нажми",
                    "найди",
                    "поищи",
                    "прокрути",
                    "покажи кнопки",
                    "введи",
                    "выбери",
                    "кликни",
                    "вернись назад",
                ],
            )
            .is_some();
        if current {
            explicit = true;
            (None, rest)
        } else {
            let (name, ops) = separate(rest)
                .or_else(|| {
                    // In an already named app, "open" can denote a navigation tab.
                    let (name, action) = rest.split_once(" открой ")?;
                    if known(name).is_some() && navigation_alias(action) {
                        Some((name, &rest[name.len() + 1..]))
                    } else {
                        None
                    }
                })
                .unwrap_or((rest, ""));
            if matches!(
                clean(name).as_str(),
                "телефон"
                    | "контакты"
                    | "контактах"
                    | "телефоне"
                    | "связь с телефоном"
                    | "телефоны"
                    | "контакты телефона"
                    | "contacts"
                    | "phone"
                    | "phone link"
                    | "браузере"
                    | "браузер"
                    | "сайт"
                    | "поиск"
                    | "поиске"
            ) {
                return None;
            }
            if !specific
                && (intent::site(name).is_some() && known(name).is_none()
                    || clean(name).starts_with("сайт "))
            {
                return None;
            }
            if !launch && !specific && known(name).is_none() {
                return None;
            }
            if ops.is_empty() && !(launch && (specific || known(name).is_some() || agent)) {
                return None;
            }
            if name.is_empty() || after(name, &["сайт", "страницу", "вкладку", "ссылку"]).is_some()
            {
                return None;
            }
            let name = launch_name(name)?;
            explicit = true;
            (Some(name), ops)
        }
    } else {
        (None, s)
    };
    if !explicit
        && after(
            ops,
            &[
                "нажми",
                "кликни",
                "щёлкни",
                "щелкни",
                "выбери",
                "введи в поиск",
                "введи в поле поиска",
                "прокрути",
                "пролистай",
                "покажи кнопки",
                "какие кнопки в окне",
                "вернись назад",
            ],
        )
        .is_none()
        && after(
            ops,
            &[
                "найди в поиске",
                "найди в окне",
                "найди в приложении",
                "назад",
            ],
        )
        .is_none()
    {
        return None;
    }
    if ops.is_empty() && app.is_none() {
        return None;
    }
    if ops.is_empty() && app.is_some() {
        return Some(Ok(Request { app, steps: vec![] }));
    }
    let mut steps = vec![];
    for op in split_actions(ops) {
        if steps.len() >= 8 {
            return Some(Err("Выполняю до восьми шагов за раз.".into()));
        }
        if matches!(
            clean(op).as_str(),
            "покажи кнопки" | "какие кнопки в окне" | "покажи кнопки окна" | "покажи кнопки в окне"
        ) && steps.is_empty()
            && op == ops
        {
            if app.is_some() {
                steps.push(Step::Inspect);
            }
            return Some(Ok(Request { app, steps }));
        }
        if app.as_deref() == Some("Calculator")
            && let Some(label) = after(
                op,
                &["нажми на кнопку", "нажми кнопку", "нажми на", "нажми"],
            )
            && calculator_key(&clean(label)) == Some("clear")
        {
            steps.push(Step::Click(label.into()));
            continue;
        }
        let desktop_search =
            after(op, &["найди в окне", "найди в приложении"]).map(|q| format!("найди {q}"));
        let step = match intent::try_step(desktop_search.as_deref().unwrap_or(op)) {
            Ok(Some(step)) => step,
            Ok(None) if !agent && window_goal(input, false).is_some() => return None,
            Ok(None) => {
                return Some(Err(
                    "Уточните действие в приложении. Например, «найди …» или «нажми на …».".into(),
                ));
            }
            Err(e) => return Some(Err(e.replace("на сайте", "в приложении"))),
        };
        steps.push(step);
    }
    Some(Ok(Request { app, steps }))
}

fn calculator_key(label: &str) -> Option<&str> {
    match label {
        "+" | "плюс" | "add" => Some("+"),
        "-" | "−" | "минус" | "subtract" => Some("-"),
        "×" | "*" | "умножить" | "multiply" => Some("×"),
        "÷" | "/" | "разделить" | "divide" => Some("÷"),
        "=" | "равно" | "equals" => Some("="),
        "очистить" | "сброс" | "clear" | "all clear" | "ac" | "c" => Some("clear"),
        "%" | "процент" | "percent" => Some("%"),
        s if s.len() == 1 && "0123456789".contains(s) => Some(s),
        _ => None,
    }
}

fn tab_alias(want: &str, actual: &str) -> bool {
    [
        ["будильники", "alarms"],
        ["секундомер", "stopwatch"],
        ["таймеры", "timers"],
        ["мировые часы", "world clock"],
        ["день", "day"],
        ["неделя", "week"],
        ["месяц", "month"],
        ["год", "year"],
    ]
    .iter()
    .any(|pair| pair.contains(&want) && pair.contains(&actual))
}

pub(super) fn action(v: &View, step: &Step, process: &str) -> Result<Action> {
    let a = match step {
        Step::Search(q) | Step::Fill(q) => {
            let mut candidates = nodes(v).filter(|(_, n)| n.searchable());
            let first = candidates
                .next()
                .ok_or("Не нашёл доступное поле поиска в приложении.")?;
            let idx = if candidates.next().is_some() {
                let mut focused = nodes(v).filter(|(_, n)| n.searchable() && n.focused);
                let idx = focused
                    .next()
                    .ok_or("Несколько полей поиска. Выберите нужное.")?
                    .0;
                if focused.next().is_some() {
                    return Err("Уточните поле поиска.".into());
                }
                idx
            } else {
                first.0
            };
            Action {
                id: idx,
                op: Op::Write(q.clone()),
            }
        }
        Step::Click(_) | Step::Back => {
            let label = if let Step::Click(l) = step {
                l.as_str()
            } else {
                "Назад"
            };
            let original = clean(label);
            let key = if v.screen.window.app == App::Application
                && matches_process("Calculator", process)
            {
                calculator_key(&original)
            } else {
                None
            };
            let clickable =
                |n: &Node| matches!(n.role, Role::Button | Role::Link | Role::Row | Role::Tab);
            let exact = nodes(v).any(|(_, n)| clickable(n) && clean(&n.name) == original);
            let mut matches = nodes(v).filter(|(_, n)| {
                let name = clean(&n.name);
                clickable(n)
                    && if exact {
                        name == original
                    } else {
                        alias(&original, &name)
                            || (n.role == Role::Tab && tab_alias(&original, &name))
                            || (n.role == Role::Button
                                && key.is_some()
                                && key == calculator_key(&name))
                    }
            });
            let (id, n) = matches
                .next()
                .ok_or_else(|| format!("Кнопка «{label}» недоступна в окне {process}."))?;
            if matches.next().is_some() {
                return Err(format!("Вижу несколько кнопок «{label}». Уточните окно."));
            }
            if key.is_some() && n.role == Role::Button && key == calculator_key(&clean(&n.name)) {
                return Ok(Action { id, op: Op::Press });
            }
            Action { id, op: Op::Press }
        }
        Step::Scroll(dir) => {
            let id = nodes(v)
                .find(|(_, n)| n.focused)
                .or_else(|| nodes(v).next())
                .ok_or("Нет видимых элементов для прокрутки.")?
                .0;
            Action {
                id,
                op: Op::Scroll(*dir),
            }
        }
        Step::Inspect => return Err("Проверка кнопок выполняется отдельно.".into()),
        Step::FocusSearch | Step::Contact(_) => return Err("Откройте «Контакты».".into()),
    };
    let goal = match &a.op {
        Op::Write(t) => t.clone(),
        _ => String::new(),
    };
    validate(
        &Task {
            mode: Mode::Background,
            goal,
        },
        v,
        &a,
    )?;
    Ok(a)
}

#[cfg(any(windows, target_os = "macos"))]
pub fn run(
    mut target: super::super::Bound,
    steps: &[Step],
    stop: impl Fn() -> bool,
    progress: impl FnMut(Cue),
) -> Result<String> {
    let process = target.process.clone();
    perform(&mut target, &process, steps, stop, progress)
}
#[cfg(any(test, windows, target_os = "macos"))]
trait Session {
    fn snapshot(&mut self) -> Result<(Screen, Rect)>;
    fn perform_action(&mut self, s: &Screen, a: &Action, stop: &dyn Fn() -> bool) -> Result<()>;
}
#[cfg(any(windows, target_os = "macos"))]
impl Session for super::super::Bound {
    fn snapshot(&mut self) -> Result<(Screen, Rect)> {
        self.observe()
    }
    fn perform_action(&mut self, s: &Screen, a: &Action, stop: &dyn Fn() -> bool) -> Result<()> {
        self.apply_checked(s, a, stop)
    }
}
#[cfg(any(test, windows, target_os = "macos"))]
fn perform(
    target: &mut dyn Session,
    process: &str,
    steps: &[Step],
    stop: impl Fn() -> bool,
    mut progress: impl FnMut(Cue),
) -> Result<String> {
    let settle = |ms: u64| -> Result<()> {
        let mut remaining = ms;
        while remaining > 0 {
            if stop() {
                return Err(super::super::STOP.into());
            }
            let t = remaining.min(25);
            std::thread::sleep(Duration::from_millis(t));
            remaining -= t;
        }
        Ok(())
    };
    let mut owner = None;
    let mut read = |b: &mut dyn Session| -> Result<View> {
        if stop() {
            return Err(super::super::STOP.into());
        }
        let (screen, rect) = b.snapshot()?;
        if owner.get_or_insert_with(|| screen.window.clone()) != &screen.window {
            return Err(STALE.into());
        }
        if screen.window.app == App::Browser {
            return Err("Выбрано окно браузера. Укажите приложение.".into());
        }
        Ok(View {
            screen,
            rect,
            words: vec![],
        })
    };
    let mut v = read(target)?;
    if matches!(steps, [] | [Step::Inspect]) {
        if matches!(
            v.screen.window.app,
            App::Phone | App::Contacts | App::PhoneLink
        ) {
            return Ok(super::super::phone::describe_controls(&v.screen));
        }
        let names = nodes(&v)
            .filter(|(_, n)| {
                matches!(n.role, Role::Button | Role::Tab)
                    && !sensitive(&n.name)
                    && !protect::file_action(&n.name)
                    && !n.name.trim().is_empty()
            })
            .map(|(_, n)| bounded(&n.name, 40))
            .take(12)
            .collect::<Vec<_>>();
        return Ok(if names.is_empty() {
            format!("{process} не передаёт названия кнопок.")
        } else {
            format!("{process} · {}", names.join(", "))
        });
    }
    let mut last = String::new();
    for (i, step) in steps.iter().enumerate() {
        let mut revealed = false;
        let mut attempts = 0;
        loop {
            let open_search = matches!(step, Step::Search(_) | Step::Fill(_))
                && !revealed
                && !nodes(&v).any(|(_, n)| n.searchable());
            let reveal = Step::Click("Поиск".into());
            let choice = if open_search { &reveal } else { step };
            let a = match action(&v, choice, process) {
                Ok(a) => a,
                Err(e)
                    if attempts < 10
                        && (e.starts_with("Кнопка «")
                            || e.starts_with("Не нашёл доступное поле")
                            || e.starts_with("Нет видимых")) =>
                {
                    settle([16, 32, 60, 90, 110, 120, 125, 130, 135, 150][attempts])?;
                    v = read(target)?;
                    attempts += 1;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let n = &v.screen.nodes[a.id];
            if let Op::Write(query) = &a.op
                && n.value == *query
            {
                last = format!("В поиске уже стоит «{query}».");
                if i + 1 < steps.len() {
                    v = read(target)?
                }
                break;
            }
            let line = match a.op {
                Op::Press => format!("Кнопка «{}»", bounded(&n.name, 42)),
                Op::Write(_) => "Ввожу запрос в поиск".to_string(),
                _ => "Прокручиваю окно".to_string(),
            };
            progress(Cue {
                step: i + 1,
                line: format!("{process} · {line}"),
                point: Some((n.x, n.y)),
                mode: Mode::Background,
            });
            let current = read(target)?;
            let fresh = still(&v, &current, &a).ok_or(STALE)?;
            // A second matching button or a focus change can invalidate a previously unique choice.
            if !action(&current, choice, process)
                .is_ok_and(|new| new.id == fresh.id && new.op == fresh.op)
            {
                return Err(STALE.into());
            }
            if stop() {
                return Err(super::super::STOP.into());
            }
            target.perform_action(&current.screen, &fresh, &stop)?;
            if open_search {
                revealed = true;
                attempts = 0;
                settle(16)?;
                v = read(target)?;
                continue;
            }
            last = match &a.op {
                Op::Write(query) => {
                    let mut ok = false;
                    for delay in [0, 16, 30, 50, 80, 100, 120, 128, 140, 160] {
                        settle(delay)?;
                        let after = read(target)?;
                        if after
                            .screen
                            .nodes
                            .iter()
                            .any(|m| m.same(n) && m.value == *query)
                        {
                            ok = true;
                            break;
                        }
                    }
                    if !ok {
                        return Err("Приложение не подтвердило текст в поиске.".into());
                    }
                    format!("Ввёл «{query}» в поиск.")
                }
                Op::Press => {
                    let mut confirmed = false;
                    for delay in [0, 20, 40, 80, 120, 180, 240] {
                        settle(delay)?;
                        let after = read(target)?;
                        let changed =
                            if n.role == Role::Tab && matches!(n.value.as_str(), "0" | "1") {
                                nodes(&after).any(|(_, m)| m.same(n) && m.value == "1")
                            } else {
                                !unchanged(&current, &after)
                            };
                        if changed {
                            confirmed = true;
                            break;
                        }
                    }
                    if !confirmed {
                        return Err(format!(
                            "{process} не подтвердил изменение после «{}». Повторно не нажимаю.",
                            bounded(&n.name, 48)
                        ));
                    }
                    format!("Нажал «{}».", bounded(&n.name, 48))
                }
                _ => "Отправил запрос прокрутки.".into(),
            };
            if i + 1 < steps.len() {
                settle(24)?;
                v = read(target)?
            }
            break;
        }
    }
    Ok(format!("{process} · {last}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(s: &str) -> Request {
        parse(s, false).unwrap_or_else(|| panic!("{s}")).unwrap()
    }
    fn view(buttons: &[(Role, &str)]) -> View {
        let nodes = buttons
            .iter()
            .enumerate()
            .map(|(i, (role, label))| Node {
                role: *role,
                name: label.to_string(),
                value: String::new(),
                focused: false,
                web: false,
                x: (10 + i * 20) as i32,
                y: 20,
            })
            .collect();
        View {
            rect: Rect {
                x: 0,
                y: 0,
                width: 500,
                height: 300,
            },
            screen: Screen {
                window: Window {
                    app: App::Application,
                    pid: 1,
                    id: 2,
                },
                nodes,
                title: "App".to_string(),
                url: String::new(),
            },
            words: vec![],
        }
    }
    #[test]
    fn named_inspection_is_not_just_a_launch() {
        let launch = request("Открой Калькулятор");
        for cmd in [
            "Открой Калькулятор и покажи кнопки",
            "В калькуляторе покажи кнопки",
            "Покажи кнопки в Калькуляторе",
        ] {
            let inspect = request(cmd);
            assert_eq!(inspect.app, launch.app);
            assert_eq!(inspect.steps, vec![Step::Inspect]);
            assert_ne!(inspect, launch);
        }
        let custom = request("Покажи кнопки в приложении My Editor");
        assert_eq!(custom.app.as_deref(), Some("My Editor"));
    }
    #[test]
    fn opens_app_and_keeps_context() {
        let req = Request {
            app: Some("Telegram".into()),
            steps: vec![Step::Search("Мама".into())],
        };
        for s in [
            "Джарвис, открой Телеграм и найди Мама.",
            "В приложении Telegram найди Мама",
            "в Телеграме, найди Мама",
            "запусти Telegram найди Мама",
            "Найди в приложении Telegram Мама",
        ] {
            assert_eq!(request(s), req, "{s}");
        }
        let req = request("открой Калькулятор и нажми на 7 и нажми на 8");
        assert_eq!(req.app.as_deref(), Some("Calculator"));
        assert_eq!(
            req.steps,
            vec![Step::Click("7".into()), Step::Click("8".into())]
        );
        assert!(matches_process("Калькулятор", "CalculatorApp.exe"));
        assert!(!matches_process("Telegram", "Telegram Updater"));
        assert!(!matches_process("Telegram", "Firefox"));
    }
    #[test]
    fn defaults_to_current_window() {
        for s in [
            "Нажми на Настройки",
            "В окне нажми кнопку Настройки",
            "В текущем приложении нажми на Настройки",
        ] {
            assert_eq!(
                request(s),
                Request {
                    app: None,
                    steps: vec![Step::Click("Настройки".into())]
                }
            );
        }
        assert_eq!(
            request("Найди в окне Мама").steps,
            vec![Step::Search("Мама".into())]
        );
        assert_eq!(request("Покажи кнопки в окне").steps.len(), 0);
        assert!(parse("в текущем окне", true).is_none());
    }
    #[test]
    fn preserves_browser_guide_contacts_and_chat() {
        for s in [
            "открой телефон и найди контакт Мама",
            "в контактах найди Мама",
            "Открой Связь с телефоном и найди Мама",
            "открой Википедию и найди Сатурн",
            "открой сайт Spotify и найди музыку",
            "открой example.org",
            "на сайте нажми на поиск",
            "подскажи куда нажать",
            "наблюдай за окном",
            "не нажимай на Настройки",
            "как нажать кнопку",
            "выключи звук",
        ] {
            assert!(parse(s, true).is_none(), "{s}");
        }
    }
    #[test]
    fn matches_only_unique_visible_controls() {
        let mut v = view(&[(Role::Button, "Settings"), (Role::Button, "Настройки")]);
        let step = Step::Click("Настройки".into());
        assert_eq!(action(&v, &step, "Telegram").unwrap().id, 1);
        v.screen.nodes[1].x = -1;
        assert_eq!(action(&v, &step, "Telegram").unwrap().id, 0);
        v.screen.nodes[1].x = 83;
        v.screen.nodes[1].name = "Settings".into();
        assert!(action(&v, &step, "Telegram").is_err());
    }
    #[test]
    fn safe_search_and_keypad() {
        let mut v = view(&[
            (Role::Search, "Поиск"),
            (Role::Search, "Search"),
            (Role::Edit, "Пароль"),
        ]);
        let s = Step::Search("Мама".into());
        assert!(action(&v, &s, "Telegram").is_err());
        v.screen.nodes[1].focused = true;
        let a = action(&v, &s, "Telegram").unwrap();
        assert_eq!(a.id, 1);
        assert_eq!(a.op, Op::Write("Мама".into()));
        let mut fresh = v.clone();
        fresh.screen.nodes[1].value = "другой текст".into();
        assert!(still(&v, &fresh, &a).is_none());
        let keys = view(&[(Role::Button, "7"), (Role::Button, "Удалить")]);
        let key = Step::Click("7".into());
        assert!(action(&keys, &key, "Calculator").is_ok());
        assert!(action(&keys, &key, "Telegram").is_err());
        assert!(action(&keys, &Step::Click("Удалить".into()), "Calculator").is_err());
        assert!(parse("нажми Удалить", false).unwrap().is_err());
    }

    struct Fake {
        frames: VecDeque<View>,
        sent: Vec<Op>,
    }
    impl Session for Fake {
        fn snapshot(&mut self) -> Result<(Screen, Rect)> {
            let frame = self.frames.pop_front().expect("unexpected read");
            Ok((frame.screen, frame.rect))
        }
        fn perform_action(
            &mut self,
            _: &Screen,
            a: &Action,
            stop: &dyn Fn() -> bool,
        ) -> Result<()> {
            if stop() {
                return Err(STOP.into());
            }
            self.sent.push(a.op.clone());
            Ok(())
        }
    }
    #[test]
    fn native_keys_and_localized_tabs_are_scoped() {
        assert_eq!(
            request("В калькуляторе нажми на очистить").steps,
            vec![Step::Click("очистить".into())]
        );
        assert!(parse("В почте нажми на очистить", false).unwrap().is_err());
        let keys = view(&[(Role::Button, "Clear"), (Role::Button, "Add")]);
        for label in ["очистить", "+"] {
            let step = Step::Click(label.into());
            assert!(action(&keys, &step, "Calculator").is_ok());
            assert!(action(&keys, &step, "Mail").is_err());
        }
        let tabs = view(&[(Role::Tab, "Alarms")]);
        assert!(action(&tabs, &Step::Click("Будильники".into()), "Clock").is_ok());
    }
    #[test]
    fn unchanged_press_stops_before_next_key() {
        let a = view(&[(Role::Button, "7")]);
        let mut os = Fake {
            frames: VecDeque::from(vec![a; 20]),
            sent: vec![],
        };
        let key = Step::Click("7".into());
        assert!(perform(&mut os, "Calculator", &[key.clone(), key], || false, |_| {}).is_err());
        assert_eq!(os.sent, vec![Op::Press]);
    }
    #[test]
    fn opens_search_and_verifies_text_once() {
        let a = view(&[(Role::Button, "Search")]);
        let b = view(&[(Role::Search, "Search")]);
        let mut c = b.clone();
        c.screen.nodes[0].value = "Мама".into();
        let mut os = Fake {
            frames: VecDeque::from([a.clone(), a, b.clone(), b, c]),
            sent: vec![],
        };
        let result = perform(
            &mut os,
            "Telegram",
            &[Step::Search("Мама".into())],
            || false,
            |_| {},
        )
        .unwrap();
        assert_eq!(os.sent, vec![Op::Press, Op::Write("Мама".into())]);
        assert!(result.contains("Мама"));
    }
    #[test]
    fn aborts_before_dispatch_on_changed_or_ambiguous_window() {
        let a = view(&[(Role::Button, "Settings")]);
        let mut b = a.clone();
        b.screen.window.id += 1;
        let mut c = a.clone();
        c.screen.nodes[0].x += 20;
        for after in [
            b,
            c,
            view(&[(Role::Button, "Settings"), (Role::Button, "Settings")]),
        ] {
            let mut os = Fake {
                frames: VecDeque::from([a.clone(), after]),
                sent: vec![],
            };
            assert!(
                perform(
                    &mut os,
                    "Telegram",
                    &[Step::Click("Настройки".into())],
                    || false,
                    |_| {}
                )
                .is_err()
            );
            assert!(os.sent.is_empty());
        }
    }
    #[test]
    fn cancellation_at_native_boundary_prevents_input() {
        let screen = view(&[(Role::Button, "Settings")]);
        let mut os = Fake {
            frames: VecDeque::from([screen.clone(), screen]),
            sent: vec![],
        };
        let checks = std::cell::Cell::new(0);
        let result = perform(
            &mut os,
            "Telegram",
            &[Step::Click("Настройки".into())],
            || {
                checks.set(checks.get() + 1);
                checks.get() == 4 // two reads, pre-dispatch, then the native adapter
            },
            |_| {},
        );
        assert!(result.is_err());
        assert_eq!(checks.get(), 4);
        assert!(os.sent.is_empty());
    }
    #[test]
    fn cancellation_and_browser_never_send_native_input() {
        let mut browser = view(&[(Role::Button, "Settings")]);
        browser.screen.window.app = App::Browser;
        let mut os = Fake {
            frames: VecDeque::from([browser]),
            sent: vec![],
        };
        for stop in [true, false] {
            assert!(
                perform(
                    &mut os,
                    "Firefox",
                    &[Step::Click("Настройки".into())],
                    || stop,
                    |_| {}
                )
                .is_err()
            );
            assert!(os.sent.is_empty());
        }
    }
}

#[test]
fn universal_grammar() {
    for cmd in [
        "Открой настройки в Телеграме",
        "В приложении Telegram открой раздел Настройки",
        "Телеграм, открой настройки",
    ] {
        let r = parse(cmd, false)
            .unwrap_or_else(|| panic!("{cmd}"))
            .unwrap();
        assert_eq!(r.app.as_deref(), Some("Telegram"));
        assert!(matches!(&r.steps[..],[Step::Click(s)] if clean(s)=="настройки"))
    }
    assert!(
        matches!(parse("Найди Queen в Spotify",false).unwrap().unwrap().steps.as_slice(),[Step::Search(s)] if s=="Queen")
    );
    assert!(alias("Плейлисты", "Playlists…"));
    assert!(!alias("Чаты", "Delete chats"));
    assert!(parse("как открыть настройки в Телеграме", false).is_none());
}
