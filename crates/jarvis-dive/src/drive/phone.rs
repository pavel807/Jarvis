//! The Mac Phone app exposes several identically named call buttons. A local
//! utterance selects one contact; the general planner has no call operation.
mod glyph;
use super::{App, Node, Result, Role, Screen, Window, clean, intent::after, protocol};
pub use glyph::Pixels;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Inspect,
    Preview,
    Confirm,
    Cancel,
}

/// Match the complete local phrase. Neither an affirmative answer to some
/// other question nor a suggested step from a page can confirm a phone call.
pub fn request(input: &str) -> Option<Request> {
    if input.len() > 320 || input.contains(['\n', '\r', ';', '→']) {
        return None;
    }
    let s = input
        .trim()
        .trim_end_matches(['.', '!'])
        .trim()
        .to_lowercase();
    let s = after(&s, &["джарвис", "жарвис", "jarvis"]).unwrap_or(&s);
    match s {
        "подтверждаю звонок" | "подтверждаю вызов" => {
            return Some(Request::Confirm);
        }
        "отмена"
        | "отмени звонок"
        | "отмена звонка"
        | "не звони"
        | "нет, не звони"
        | "отмени вызов" => return Some(Request::Cancel),
        _ => {}
    }
    let task = protocol::request(s);
    if task
        .as_ref()
        .is_some_and(|t| t.mode != protocol::Mode::Background)
    {
        return None;
    }
    let s = task.as_ref().map_or(s, |t| t.goal.as_str());
    let s = after(s, &["дайв", "dive"]).unwrap_or(s);
    let s = after(s, &["пожалуйста"]).unwrap_or(s);
    let s = after(
        s,
        &[
            "в приложении телефон",
            "в телефоне",
            "в этом окне",
            "в текущем окне",
        ],
    )
    .unwrap_or(s);
    let (s, action) = if let Some(label) = after(s, &["проверь", "покажи", "найди кнопку"])
    {
        (label, Request::Inspect)
    } else {
        (
            after(s, &["нажми", "кликни", "нажать", "щёлкни", "щелкни"])?,
            Request::Preview,
        )
    };
    let s = after(s, &["на кнопку", "по кнопке", "кнопку", "на", "по"]).unwrap_or(s);
    matches!(
        clean(s).as_str(),
        "позвонить"
            | "позвони"
            | "аудиовызов"
            | "аудиозвонок"
            | "голосовой вызов"
            | "вызов"
            | "трубку"
            | "синюю трубку"
            | "call"
            | "audio call"
    )
    .then_some(action)
}

/// A compound local request can prepare a preview, never authorize the call.
pub fn lookup_preview(input: &str) -> Option<String> {
    if input.len() > 4096 || input.chars().any(char::is_control) {
        return None;
    }
    let (before_number, number) = super::intent::trim(input).rsplit_once(" и ")?;
    if !matches!(
        clean(number).as_str(),
        "узнай номер телефона"
            | "назови номер телефона"
            | "покажи номер телефона"
            | "скажи номер телефона"
    ) {
        return None;
    }
    let (search, press) = before_number.rsplit_once(" и ")?;
    if request(press) != Some(Request::Preview) {
        return None;
    }
    let Ok(plan) = super::parse(search)? else {
        return None;
    };
    let [super::Step::Contact(name)] = plan.steps.as_slice() else {
        return None;
    };
    (plan.target == super::Target::Phone).then(|| name.clone())
}

fn header(s: &str) -> bool {
    matches!(
        clean(s.trim_end_matches(':')).as_str(),
        "контакты" | "contacts"
    )
}
pub(super) fn section(s: &str) -> bool {
    header(s)
        || matches!(
            clean(s.trim_end_matches(':')).as_str(),
            "вызовы"
                | "недавние"
                | "звонки"
                | "история вызовов"
                | "голосовая почта"
                | "автоответчик"
                | "голосовые сообщения"
                | "calls"
                | "recents"
                | "recent calls"
                | "call history"
                | "voicemail"
                | "voicemails"
                | "missed calls"
                | "пропущенные"
        )
}
/// Contact rows and call buttons may contain personal names. Only announce section labels.
pub(super) fn describe_controls(screen: &Screen) -> String {
    let mut sections = Vec::new();
    let mut buttons = 0usize;
    for node in screen
        .nodes
        .iter()
        .filter(|n| !n.web && matches!(n.role, Role::Button | Role::Tab))
    {
        buttons = buttons.saturating_add(1);
        if section(&node.name) && !sections.contains(&node.name.as_str()) {
            sections.push(node.name.as_str());
        }
    }
    let fields = screen
        .nodes
        .iter()
        .filter(|n| !n.web && n.searchable())
        .count();
    let mut summary = format!("Кнопок и вкладок: {buttons}. Полей поиска: {fields}.");
    if !sections.is_empty() {
        summary.push_str(&format!(" Разделы: {}.", sections.join(", ")));
    }
    summary
}
fn visible(n: &Node, area: Option<&protocol::Rect>) -> bool {
    !n.web && area.is_none_or(|r| r.contains(n.x, n.y))
}
fn item(n: &Node) -> bool {
    matches!(n.role, Role::Text | Role::Row | Role::Button)
}
fn heading(n: &Node) -> bool {
    matches!(n.role, Role::Text | Role::Row) && section(&n.name)
}
fn label(n: &Node) -> &str {
    n.name
        .split([',', '\n', '·', ';'])
        .next()
        .unwrap_or("")
        .trim()
}
/// Do not count voicemail and call history as extra matching contacts.
fn row<'a>(s: &'a Screen, query: &str, area: Option<&protocol::Rect>) -> Result<&'a Node> {
    if s.window.app != App::Phone {
        return Err("Выберите окно приложения «Телефон» на Mac.".into());
    }
    let items = || s.nodes.iter().filter(|n| visible(n, area) && item(n));
    // AppKit can expose the same heading as both a list title and a child text.
    let text_title = items().any(|n| n.role == Role::Text && header(&n.name));
    let mut titles =
        items().filter(|n| heading(n) && header(&n.name) && (!text_title || n.role == Role::Text));
    let title = titles
        .next()
        .ok_or("Не вижу раздел «Контакты» в результатах поиска. Покажите его целиком.")?;
    if titles.any(|n| n.y.abs_diff(title.y) > 6) {
        return Err("Не удалось однозначно определить раздел «Контакты».".into());
    }
    let end = items()
        .filter(|n| heading(n) && !header(&n.name) && n.y > title.y)
        .map(|n| n.y)
        .min()
        .unwrap_or(i32::MAX);
    let key = clean(query);
    if key.is_empty()
        || key.chars().count() > 80
        || !key.chars().any(char::is_alphabetic)
        || !key
            .chars()
            .all(|c| c.is_alphanumeric() || " .-'’".contains(c))
        || section(&key)
    {
        return Err("Введите полное имя контакта в поиске «Телефона».".into());
    }
    let mut found = items().filter(|n| {
        !heading(n)
            && n.y > title.y
            && n.y < end
            && !n
                .name
                .chars()
                .any(|c| matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
            && clean(label(n)) == key
    });
    let mut first = found
        .next()
        .ok_or("В разделе «Контакты» нет точного совпадения. Введите полное имя.")?;
    for n in found {
        // A single row and its nested label can both carry the name.
        if n.y.abs_diff(first.y) > 10 || (n.role == first.role && n.x.abs_diff(first.x) > 8) {
            return Err("В «Контактах» несколько совпадений. Уточните имя.".into());
        }
        if n.role == Role::Text {
            first = n;
        }
    }
    Ok(first)
}

pub(super) fn search_match(s: &Screen, query: &str) -> Option<bool> {
    if s.window.app != App::Phone
        || !s
            .nodes
            .iter()
            .any(|n| !n.web && heading(n) && header(&n.name))
    {
        return None;
    }
    Some(row(s, query, None).is_ok())
}

fn audio(n: &Node, person: &str) -> bool {
    if n.role != Role::Button || n.web {
        return false;
    }
    let fields = std::iter::once(n.name.as_str()).chain(n.value.lines());
    let mut positive = false;
    for part in fields {
        let text = clean(part);
        if [
            "video",
            "видео",
            "facetime",
            "voicemail",
            "голосовая почта",
            "redial",
            "repeat",
            "повтор",
            "callback",
            "перезвон",
            "history",
            "недавн",
            "endcall",
            "end call",
            "заверш",
            "отмен",
            "cancel",
            "message",
            "сообщени",
            "emergency",
            "экстрен",
        ]
        .iter()
        .any(|w| text.contains(w))
        {
            return false;
        }
        let tight: String = text.chars().filter(|c| c.is_alphanumeric()).collect();
        if matches!(
            tight.as_str(),
            "call"
                | "callbutton"
                | "audiocall"
                | "audiocallbutton"
                | "startaudiocall"
                | "startphonecall"
                | "makeaudiocall"
                | "callusingiphone"
                | "callwithiphone"
                | "callviaiphone"
                | "позвонитьсiphone"
                | "позвонитьчерезiphone"
                | "phonecall"
                | "phonecallbutton"
                | "phone"
                | "phonefill"
                | "phonebutton"
                | "makecall"
                | "makeacall"
                | "makephonecall"
                | "makeaphonecall"
                | "placecall"
                | "placeacall"
                | "voicecall"
                | "позвонить"
                | "вызов"
                | "аудиовызов"
                | "аудиозвонок"
                | "телефон"
                | "голосовойвызов"
                | "позвонитьпотелефону"
                | "совершитьзвонок"
        ) {
            positive = true;
            continue;
        }
        // A generic identifier cannot overrule an explicitly different recipient.
        for prefix in [
            "call ",
            "audio call ",
            "позвонить ",
            "вызов ",
            "аудиовызов ",
            "voice call ",
        ] {
            if let Some(who) = text.strip_prefix(prefix) {
                if clean(who) != person {
                    return false;
                }
                positive = true;
            }
        }
        if let Some(suffix) = text.strip_prefix(person)
            && matches!(
                clean(suffix).as_str(),
                "call" | "позвонить" | "audio call" | "аудиовызов"
            )
        {
            positive = true
        }
    }
    positive
}

/// Plain, owned data only. AX references never leave their native worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    window: Window,
    title: String,
    query: String,
    contact: Node,
    button: Node,
    number: Option<String>,
}
impl Choice {
    pub fn name(&self) -> &str {
        label(&self.contact)
    }
    // Only the coordinates may drift within the same two-point tolerance
    // used by the native driver. Names, target metadata, owner and search
    // query remain bound to the specific result the user heard.
    fn verify(&self, new: &Choice) -> Result<()> {
        if self.window != new.window || self.title != new.title {
            return Err("Выбрано другое окно «Телефона». Снова выберите контакт.".into());
        }
        if self.number != new.number
            || self.query != new.query
            || !self.contact.same(&new.contact)
            || self.contact.value != new.contact.value
        {
            return Err("Изменился запрос или строка контакта. Проверьте имя в «Телефоне».".into());
        }
        if !self.button.same(&new.button) || self.button.value != new.button.value {
            return Err("Не удалось повторно подтвердить ту же аудиокнопку рядом с именем.".into());
        }
        Ok(())
    }
    pub fn point(&self) -> (i32, i32) {
        (self.button.x, self.button.y)
    }
}
fn selected<'a>(s: &'a Screen, area: &protocol::Rect) -> Result<(&'a String, &'a Node)> {
    if s.window.app != App::Phone {
        return Err("Для звонка откройте контакт в «Телефоне» на Mac.".into());
    }
    let mut fields = s
        .nodes
        .iter()
        .filter(|n| visible(n, Some(area)) && n.searchable() && !n.value.trim().is_empty());
    let query = &fields
        .next()
        .ok_or("Введите имя в поле поиска приложения «Телефон».")?
        .value;
    if fields.next().is_some() {
        return Err("В окне несколько поисковых запросов. Уточните контакт.".into());
    }
    let contact = row(s, query, Some(area))?;
    Ok((query, contact))
}
pub(super) const MISSING: &str =
    "В строке контакта не нашёл доступную кнопку аудиозвонка. Проверьте, видна ли трубка.";
pub(super) fn visual(s: &Screen, area: &protocol::Rect, img: &Pixels) -> Result<Choice> {
    let (query, contact) = selected(s, area)?;
    let (x, y) = glyph::detect(img, area, (contact.x, contact.y))?;
    let button = Node {
        role: Role::Button,
        name: "".into(),
        value: "verified handset glyph".into(),
        focused: false,
        web: false,
        x,
        y,
    };
    Ok(Choice {
        window: s.window.clone(),
        title: s.title.clone(),
        query: query.clone(),
        contact: contact.clone(),
        number: None,
        button,
    })
}
pub(super) fn resolve(s: &Screen, area: &protocol::Rect) -> Result<(Choice, usize)> {
    let (query, contact) = selected(s, area)?;
    let person = clean(label(contact));
    let mut candidates = s.nodes.iter().enumerate().filter(|(_, n)| {
        visible(n, Some(area))
            && n.y.abs_diff(contact.y) <= 16
            && n.x > contact.x
            && audio(n, &person)
    });
    let (id, button) = candidates.next().ok_or(MISSING)?;
    if candidates.next().is_some() {
        return Err("В строке несколько кнопок аудиозвонка. Уточните контакт.".into());
    }
    Ok((
        Choice {
            window: s.window.clone(),
            title: s.title.clone(),
            query: query.clone(),
            contact: contact.clone(),
            button: button.clone(),
            number: None,
        },
        id,
    ))
}

#[cfg(any(target_os = "macos", test))]
fn number_key(text: &str) -> Option<String> {
    let key: String = text
        .chars()
        .filter(|c| !" ()-\u{a0}‑\u{202f}".contains(*c))
        .collect();
    let digits = key.strip_prefix('+').unwrap_or(&key);
    ((7..=15).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())).then_some(key)
}

/// The search row can combine FaceTime and Phone. For a cellular call use
/// only the separate number button under the matching card heading.
#[cfg(any(target_os = "macos", test))]
pub(super) fn numbered(
    s: &Screen,
    area: &protocol::Rect,
    name: &str,
    number: &str,
) -> Result<(Choice, usize)> {
    let (query, result) = selected(s, area)?;
    let person = clean(name);
    if clean(label(result)) != person {
        return Err("Изменился выбранный контакт.".into());
    }
    let expected = number_key(number).ok_or("Проверьте номер в карточке контакта.")?;
    let mut rows = s.nodes.iter().enumerate().filter(|(_, n)| {
        if !visible(n, Some(area))
            || n.role != Role::Button
            || n.value.to_lowercase().contains("facetime")
        {
            return false;
        }
        let mut fields = n.name.split(',').map(str::trim);
        matches!(
            fields.next().map(clean).as_deref(),
            Some("phone" | "mobile" | "iphone" | "телефон" | "мобильный")
        ) && fields.next().and_then(number_key).as_ref() == Some(&expected)
            && matches!(
                fields.next().map(clean).as_deref(),
                Some("call" | "позвонить" | "вызов")
            )
            && fields.next().is_none()
    });
    let (id, button) = rows.next().ok_or("Откройте карточку контакта в «Телефоне». Нужна кнопка с номером, а не общая кнопка FaceTime и Phone.")?;
    if rows.next().is_some() {
        return Err("Найдено несколько кнопок с этим номером.".into());
    }
    let contact = super::one(s.nodes.iter().filter(|n| {
        visible(n, Some(area))
            && n.role == Role::Text
            && clean(&n.name) == person
            && n.y < button.y
            && n.x.abs_diff(button.x) <= 80
    }))?
    .ok_or("Сверьте имя над номером в карточке контакта.")?;
    Ok((
        Choice {
            window: s.window.clone(),
            title: s.title.clone(),
            query: query.clone(),
            contact: contact.clone(),
            button: button.clone(),
            number: Some(expected),
        },
        id,
    ))
}

/// Both turns acquire the same read-only evidence. The native adapter also
/// checks the hit target of a visual match on each turn, without retaining it.
/// The last screen and index always belong to the SAME accessibility read.
#[cfg(any(target_os = "macos", test))]
pub(super) fn acquire(
    mut observe: impl FnMut() -> Result<(Screen, protocol::Rect)>,
    mut grab: impl FnMut(&Window, protocol::Rect) -> Result<Pixels>,
) -> Result<(Screen, Choice, Option<usize>)> {
    let (first, area) = observe()?;
    let (initial, pixels) = match resolve(&first, &area) {
        Ok((choice, _)) => (choice, None),
        Err(reason) if reason == MISSING => {
            let pixels = grab(&first.window, area)?;
            (visual(&first, &area, &pixels)?, Some(pixels))
        }
        Err(reason) => return Err(reason),
    };
    let (latest, rect) = observe()?;
    if first.window != latest.window || area != rect {
        return Err("Окно «Телефона» переместилось или изменило размер. Повторите после остановки анимации.".into());
    }
    let (choice, id) = match (resolve(&latest, &rect), pixels.as_ref()) {
        (Ok((c, id)), None) => (c, Some(id)),
        (Err(e), Some(img)) if e == MISSING => (visual(&latest, &rect, img)?, None),
        (Err(e), _) => return Err(e),
        (Ok(_), Some(_)) => {
            return Err(
                "«Телефон» обновил список кнопок. Снова попросите нажать «Позвонить».".into(),
            );
        }
    };
    initial.verify(&choice)?;
    Ok((latest, choice, id))
}

const TTL: Duration = Duration::from_secs(20);
pub struct Pending {
    choice: Choice,
    created: Instant,
}
impl Pending {
    pub fn new(choice: Choice) -> Self {
        Self {
            choice,
            created: Instant::now(),
        }
    }
    pub fn name(&self) -> &str {
        self.choice.name()
    }
    #[cfg(target_os = "macos")]
    pub(super) fn number(&self) -> Option<&str> {
        self.choice.number.as_deref()
    }
    pub fn check(&self, current: &Choice) -> Result<()> {
        if self.created.elapsed() >= TTL {
            return Err("Время подтверждения истекло. Снова попросите нажать «Позвонить».".into());
        }
        self.choice.verify(current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::Rect;
    fn node(role: Role, name: &str, x: i32, y: i32) -> Node {
        Node {
            role,
            name: name.into(),
            value: String::new(),
            focused: false,
            web: false,
            x,
            y,
        }
    }
    const PERSON: &str = "Мария Орлова";
    fn example() -> (Screen, Rect) {
        // Recreate the structure of Phone's search results, not a click map.
        let mut field = node(Role::Search, "Search", 810, 30);
        field.value = PERSON.into();
        field.focused = true;
        let s = Screen {
            window: Window {
                app: App::Phone,
                id: 15,
                pid: 44,
            },
            url: String::new(),
            title: "Phone".into(),
            nodes: vec![
                field,
                node(Role::Text, "Contacts", 55, 75),
                node(Role::Text, PERSON, 130, 118),
                node(Role::Button, "FaceTime Video", 424, 118),
                node(Role::Button, "Call", 461, 118),
                node(Role::Text, "Calls", 45, 162),
                node(Role::Text, PERSON, 130, 201),
                node(Role::Button, "Call", 461, 205),
                node(Role::Text, "Voicemails", 64, 248),
                node(Role::Text, PERSON, 130, 288),
                node(Role::Button, "Call", 461, 292),
                node(Role::Text, PERSON, 130, 344),
                node(Role::Button, "Call", 461, 349),
            ],
        };
        (
            s,
            Rect {
                x: 0,
                y: 0,
                width: 1000,
                height: 620,
            },
        )
    }
    #[test]
    fn local_phrase_is_not_a_planner_permission() {
        for s in [
            "Проверь кнопку Позвонить",
            "Покажи кнопку «Позвонить»",
            "Найди кнопку Позвонить",
        ] {
            assert_eq!(request(s), Some(Request::Inspect));
        }
        for raw in [
            r#"Нажми кнопку "Позвонить"."#,
            "Джарвис, нажми на кнопку «Позвонить».",
            "Агент нажми позвонить",
            "В Телефоне нажми трубку",
            "Нажми кнопку Call",
        ] {
            assert_eq!(request(raw), Some(Request::Preview), "{raw}");
        }
        for raw in [
            "не нажимай позвонить",
            "нажми кнопку видеозвонок",
            "нажми позвонить и подтверждаю звонок",
            "скажи подтверждаю звонок",
            "да",
            "да, звони",
            "в браузере нажми позвонить",
            "покажи куда нажать позвонить",
            "наблюдай за окном нажми позвонить",
            "подтверждаю звонок и ещё раз",
            "Агент подтверждаю звонок",
        ] {
            assert_eq!(request(raw), None, "{raw}");
        }
        assert_eq!(
            request("Джарвис, подтверждаю звонок."),
            Some(Request::Confirm)
        );
        assert_eq!(request("Отмена!"), Some(Request::Cancel));
        assert!(super::super::intent::web_step("нажми кнопку Позвонить").is_err());
        assert!(super::super::intent::web_step("нажми кнопку Call").is_err());
        assert!(
            super::super::parse("Открой телефон и найди контакт Мама и позвони")
                .unwrap()
                .is_err()
        );
    }
    #[test]
    fn cellular_call_requires_one_matching_number_and_card() {
        let (mut s, area) = example();
        let num = "+12025550100";
        assert!(numbered(&s, &area, PERSON, num).is_err());
        s.nodes.push(node(Role::Text, PERSON, 720, 190));
        let mut b = node(Role::Button, "phone, +1 (202) 555-0100, Call", 720, 310);
        s.nodes.push(b.clone());
        let (choice, _) = numbered(&s, &area, PERSON, num).unwrap();
        assert_eq!(choice.point(), (720, 310));
        assert!(numbered(&s, &area, PERSON, "+12025550101").is_err());
        assert!(numbered(&s, &area, "Другой контакт", num).is_err());
        s.nodes.push(b.clone());
        assert!(numbered(&s, &area, PERSON, num).is_err());
        s.nodes.pop();
        s.nodes.pop();
        b.value = "Title-Call_FaceTime-Call".into();
        s.nodes.push(b);
        assert!(numbered(&s, &area, PERSON, num).is_err());
    }
    #[test]
    fn selects_audio_only_in_contacts() {
        let (mut s, mut area) = example();
        for n in &mut s.nodes {
            n.x -= 1400;
            n.y += 110;
        }
        area.x -= 1400;
        area.y += 110;
        s.nodes.reverse();
        assert_eq!(s.nodes.iter().filter(|n| n.name == "Call").count(), 4);
        let (c, i) = resolve(&s, &area).unwrap();
        assert_eq!(c.name(), PERSON);
        assert_eq!(c.point(), (461 - 1400, 118 + 110));
        assert_eq!(s.nodes[i].name, "Call");
        assert!(super::super::match_contact(&s, PERSON).unwrap());
    }
    #[test]
    fn localized_names_and_identifiers() {
        let (mut s, r) = example();
        s.nodes[1].name = "Контакты".into();
        s.nodes[5].name = "Вызовы".into();
        s.nodes[8].name = "Голосовая почта".into();
        s.nodes[3].name = "Call".into();
        s.nodes[3].value = "videoCallButton".into();
        for v in [
            "Позвонить",
            "Аудиовызов",
            "Call Мария Орлова",
            "Позвонить Мария Орлова",
            "audioCallButton",
            "phone.fill",
        ] {
            s.nodes[4].name = v.into();
            assert_eq!(resolve(&s, &r).unwrap().1, 4, "{v}");
        }
        s.nodes[4].name = "icon".into();
        s.nodes[4].value = "Позвонить\ncallButton".into();
        assert_eq!(resolve(&s, &r).unwrap().1, 4);
        s.nodes[4].value = "Call другой контакт\ncallButton".into();
        assert!(resolve(&s, &r).is_err());
    }
    #[test]
    fn no_fallback_to_video_history_or_guessing() {
        let (s, r) = example();
        for i in [0, 1, 2, 4] {
            let mut f = s.clone();
            f.nodes.remove(i);
            assert!(resolve(&f, &r).is_err(), "{i}");
        }
        for app in [
            App::Browser,
            App::Application,
            App::Contacts,
            App::PhoneLink,
        ] {
            let mut f = s.clone();
            f.window.app = app;
            assert!(resolve(&f, &r).is_err());
        }
        let mut f = s.clone();
        f.nodes[4].web = true;
        assert!(resolve(&f, &r).is_err());
        let mut f = s.clone();
        f.nodes[0].value = "Мария".into();
        assert!(resolve(&f, &r).is_err());
        let mut f = s.clone();
        f.nodes[0].value.clear();
        assert!(resolve(&f, &r).is_err());
        let mut f = s.clone();
        f.nodes.push(node(Role::Text, PERSON, 135, 150));
        assert!(resolve(&f, &r).is_err());
        let mut f = s.clone();
        f.nodes.push(node(Role::Button, "Call", 400, 117));
        assert!(resolve(&f, &r).is_err());
        let mut f = s.clone();
        f.nodes[4].value = "FaceTime".into();
        assert!(resolve(&f, &r).is_err());
        let mut f = s.clone();
        f.nodes[4].y += 29;
        assert!(resolve(&f, &r).is_err());
    }
    #[test]
    fn confirmation_pins_the_window_and_the_exact_control() {
        let (s, r) = example();
        let c = resolve(&s, &r).unwrap().0;
        let mut pending = Pending::new(c.clone());
        assert!(pending.check(&resolve(&s, &r).unwrap().0).is_ok());
        let mut other = s.clone();
        other.window.id += 1;
        assert!(pending.check(&resolve(&other, &r).unwrap().0).is_err());
        let mut f = s.clone();
        f.window.pid += 1;
        assert!(pending.check(&resolve(&f, &r).unwrap().0).is_err());
        let mut f = s.clone();
        f.nodes[2].name = "Другой".into();
        f.nodes[0].value = "Другой".into();
        assert!(pending.check(&resolve(&f, &r).unwrap().0).is_err());
        let mut f = s.clone();
        f.nodes[4].x += 8;
        assert!(pending.check(&resolve(&f, &r).unwrap().0).is_err());
        pending.created = Instant::now() - TTL;
        assert!(pending.check(&c).is_err());
    }
}

#[cfg(test)]
mod stability_tests {
    use super::*;
    fn sample() -> (Screen, protocol::Rect) {
        let make = |role, name: &str, x, y| Node {
            role,
            name: name.into(),
            value: if role == Role::Search {
                "Анна".into()
            } else {
                String::new()
            },
            web: false,
            focused: false,
            x,
            y,
        };
        let s = Screen {
            window: Window {
                app: App::Phone,
                id: 17,
                pid: 94,
            },
            title: "Phone".into(),
            url: String::new(),
            nodes: vec![
                make(Role::Search, "Search", 260, 14),
                make(Role::Text, "Contacts", 41, 40),
                make(Role::Text, "Анна", 89, 76),
                make(Role::Button, "Video", 198, 76),
                make(Role::Button, "Call", 236, 76),
                make(Role::Text, "Calls", 40, 101),
                make(Role::Text, "Анна", 89, 120),
                make(Role::Button, "Call", 236, 120),
            ],
        };
        (
            s,
            protocol::Rect {
                x: 0,
                y: 0,
                width: 300,
                height: 140,
            },
        )
    }
    fn glyphs() -> Pixels {
        let mut rgb = vec![0; 300 * 140 * 3];
        for y in 0..12 {
            for x in 0..16 {
                let start = ((70 + y) * 300 + 190 + x) * 3;
                rgb[start..start + 3].copy_from_slice(&[0, 135, 255]);
            }
            for x in 0..12 {
                if (x < 4 && y < 8) || (x >= 4 && y >= 8) || (x == 4 && y == 7) {
                    let start = ((70 + y) * 300 + 230 + x) * 3;
                    rgb[start..start + 3].copy_from_slice(&[0, 135, 255]);
                }
            }
        }
        Pixels {
            rgb,
            width: 300,
            height: 140,
        }
    }
    #[test]
    fn named_press_uses_latest_index_and_tolerates_subpixel_rounding() {
        let (s, area) = sample();
        let before = Pending::new(resolve(&s, &area).unwrap().0);
        let mut latest = s.clone();
        latest.nodes[4].x += 2;
        latest.nodes[2].y -= 1;
        latest.nodes.reverse();
        let mut seq = [s, latest].into_iter();
        let (view, choice, id) = acquire(
            || Ok((seq.next().unwrap(), area)),
            |_, _| panic!("no pixels needed"),
        )
        .unwrap();
        assert_eq!(view.nodes[id.unwrap()].x, 238);
        assert!(before.check(&choice).is_ok());
    }
    #[test]
    fn visual_preview_needs_no_pointer_and_pins_first_contact() {
        let (mut s, area) = sample();
        s.nodes.remove(4);
        let mut count = 0;
        let (_, choice, idx) = acquire(
            || Ok((s.clone(), area)),
            |_, _| {
                count += 1;
                Ok(glyphs())
            },
        )
        .unwrap();
        assert_eq!(count, 1);
        assert!(idx.is_none());
        assert_eq!(choice.point(), (236, 76));
        assert_eq!(choice.name(), "Анна");
        let mut other = s.clone();
        other.nodes[0].value = "Ирина".into();
        other.nodes[2].name = "Ирина".into();
        let mut seq = [s.clone(), other.clone()].into_iter();
        assert!(acquire(|| Ok((seq.next().unwrap(), area)), |_, _| Ok(glyphs())).is_err());
        assert!(
            Pending::new(choice)
                .check(&visual(&other, &area, &glyphs()).unwrap())
                .is_err()
        );
        let mut seq = [s.clone(), s].into_iter();
        let mut moved = area;
        moved.x += 1;
        let mut areas = [area, moved].into_iter();
        assert!(
            acquire(
                || Ok((seq.next().unwrap(), areas.next().unwrap())),
                |_, _| Ok(glyphs())
            )
            .is_err()
        );
    }
    #[test]
    fn new_metadata_or_different_button_cannot_use_pending_confirmation() {
        let (s, area) = sample();
        let pending = Pending::new(resolve(&s, &area).unwrap().0);
        for action in 0..4 {
            let mut next = s.clone();
            match action {
                0 => next.nodes[4].value = "callButton".into(),
                1 => next.nodes[4].x += 3,
                2 => next.window.pid += 1,
                _ => next.nodes[2].y += 3,
            }
            assert!(pending.check(&resolve(&next, &area).unwrap().0).is_err());
        }
    }
}
