//! Commands are derived from local speech/text. Page contents never become new instructions.
use super::*;

pub(super) fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || "«»“”\"'.,!?:;".contains(c))
}
pub(super) fn after<'a>(s: &'a str, patterns: &[&str]) -> Option<&'a str> {
    patterns.iter().find_map(|p| {
        s.get(..p.len())
            .filter(|x| x.to_lowercase() == *p)
            .and_then(|_| {
                let tail = &s[p.len()..];
                if tail.chars().next().is_some_and(|c| c.is_alphanumeric()) {
                    None
                } else {
                    Some(trim(tail))
                }
            })
    })
}
fn host_word(s: &str) -> Option<&str> {
    let s = s
        .trim_end_matches('/')
        .strip_prefix("https://")
        .unwrap_or(s.trim_end_matches('/'));
    let h = s.strip_prefix("www.").unwrap_or(s);
    if h.len() > 200
        || !h.contains('.')
        || !h
            .rsplit('.')
            .next()?
            .chars()
            .all(|c| c.is_ascii_alphabetic())
    {
        return None;
    }
    h.split('.')
        .all(|w| {
            !w.is_empty()
                && w.len() <= 63
                && !w.starts_with('-')
                && !w.ends_with('-')
                && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        .then_some(h)
}
pub(super) fn site(name: &str) -> Option<String> {
    let name = clean(name);
    let name = after(&name, &["сайт", "сайте"]).unwrap_or(&name);
    let host = match name {
        "ютуб" | "ютубе" | "ютюб" | "ютюбе" | "youtube" => "youtube.com",
        "яндекс" | "яндексе" | "yandex" => "ya.ru",
        "гугл" | "гугле" | "google" => "google.com",
        "википедия" | "википедию" | "википедии" | "wikipedia" => {
            "ru.wikipedia.org"
        }
        "гитхаб" | "гитхабе" | "github" => "github.com",
        "гитлаб" | "гитлабе" | "gitlab" => "gitlab.com",
        "твич" | "твиче" | "twitch" => "twitch.tv",
        "реддит" | "реддите" | "reddit" => "reddit.com",
        "хабр" | "хабре" | "habr" => "habr.com",
        "саундклауд" | "саундклауде" | "soundcloud" => "soundcloud.com",
        "спотифай" | "spotify" => "open.spotify.com",
        "apple music" | "эппл мьюзик" => "music.apple.com",
        "бинг" | "бинге" | "bing" => "bing.com",
        "duckduckgo" | "дак дак го" => "duckduckgo.com",
        "imdb" => "imdb.com",
        "озон" | "озоне" | "ozon" => "ozon.ru",
        "вк" | "вконтакте" | "vk" => "vk.com",
        "маркет" | "яндекс маркет" | "яндекс маркете" => {
            "market.yandex.ru"
        }
        "рутуб" | "рутубе" | "rutube" => "rutube.ru",
        "яндекс музыка" | "яндекс музыку" | "яндекс музыке" => {
            "music.yandex.ru"
        }
        _ => host_word(name)?,
    };
    Some(host.to_owned())
}
pub(super) fn same_site(host: &str, raw: &str) -> bool {
    let raw = raw.trim().to_ascii_lowercase();
    let actual = raw
        .strip_prefix("https://")
        .unwrap_or(&raw)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    actual == host
        || actual.ends_with(&format!(".{host}")) && !actual.contains(['@', ':'])
        || host == "ya.ru" && matches!(actual, "yandex.ru" | "www.yandex.ru")
}
fn site_prefix(s: &str) -> Option<(String, &str)> {
    for (i, c) in s
        .char_indices()
        .rev()
        .filter(|(_, c)| c.is_whitespace())
        .take(200)
    {
        if let Some(h) = site(&s[..i]) {
            return Some((h, trim(&s[i + c.len_utf8()..])));
        }
    }
    None
}
pub(super) fn restricted(s: &str) -> bool {
    if super::protect::file_action(s) {
        return true;
    }
    let key = clean(s);
    let parts = key.split(|c: char| !c.is_alphanumeric());
    parts.filter(|x| !x.is_empty()).any(|x| {
        [
            "оплат",
            "удали",
            "удале",
            "купить",
            "купи",
            "заказ",
            "подтвер",
            "разреш",
            "соглас",
            "принять",
            "отправ",
            "парол",
            "позвон",
            "звонок",
            "подпис",
            "оформ",
            "скача",
            "сохран",
            "войти",
            "выход",
            "установ",
            "перевести",
            "отпис",
            "заплати",
            "pay",
            "buy",
            "delete",
            "purchase",
            "checkout",
            "password",
            "subscribe",
            "install",
            "download",
            "allow",
            "confirm",
            "send",
            "call",
            "submit",
            "login",
            "logout",
            "accept",
            "sign",
            "remove",
            "order",
            "transfer",
            "опубликов",
            "разрешить",
            "добавить",
            "отключ",
            "заказать",
            "заброни",
            "регистра",
            "удалить",
            "поделиться",
            "publish",
            "post",
            "save",
            "share",
            "register",
            "enable",
            "disable",
            "authorize",
            "booknow",
            "unsubscribe",
            "join",
            "grant",
            "add",
        ]
        .iter()
        .any(|p| x.starts_with(p))
    })
}
fn argument(s: &str) -> Result<String, String> {
    let s = trim(s);
    if s.is_empty()
        || s.chars().count() > 180
        || s.chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return Err("Уточните короткое название или поисковый запрос.".into());
    }
    Ok(s.to_owned())
}
fn contact(s: &str) -> Result<Step, String> {
    let who = argument(after(s, &["с именем", "по имени", "под именем"]).unwrap_or(s))?;
    if who.split_whitespace().count() > 6
        || who.contains(['@', '/', ';'])
        || restricted(&who)
        || clean(&who).contains(" и ")
    {
        return Err("Для поиска назовите только имя контакта.".into());
    }
    Ok(Step::Contact(who))
}
pub(super) fn web_step(s: &str) -> Result<Step, String> {
    try_step(s)?
        .ok_or_else(|| "Уточните действие на сайте. Например, «найди …» или «нажми на …».".into())
}

// Unknown grammar is not a policy refusal. Only the former can be replanned.
pub(super) fn try_step(s: &str) -> Result<Option<Step>, String> {
    if let Some(q) = after(
        s,
        &[
            "найди",
            "найти",
            "поищи",
            "в поиске введи",
            "введи в поиск",
            "вбей в поиск",
            "введи в строку поиска",
            "введи в поле поиска",
            "покажи результаты по запросу",
            "поищи там",
        ],
    ) {
        return Ok(Some(Step::Search(argument(
            after(
                q,
                &[
                    "там",
                    "на этом сайте",
                    "на сайте",
                    "на странице",
                    "в поиске",
                    "по запросу",
                ],
            )
            .unwrap_or(q),
        )?)));
    }
    if let Some(n) = after(
        s,
        &[
            "нажми",
            "нажать",
            "кликни",
            "щелкни",
            "щёлкни",
            "перейди",
            "открой ссылку",
            "открой раздел",
            "выбери",
            "открой",
        ],
    ) {
        let n = argument(
            after(
                n,
                &[
                    "на вкладку",
                    "на пункт меню",
                    "на пункт",
                    "пункт меню",
                    "пункт",
                    "на кнопку",
                    "по кнопке",
                    "кнопку",
                    "по ссылке",
                    "на ссылку",
                    "по",
                    "на",
                    "в раздел",
                    "раздел",
                    "вкладку",
                    "ссылку",
                ],
            )
            .unwrap_or(n),
        )?;
        if restricted(&n) {
            return Err("Завершите это действие вручную. Я остановился перед нажатием.".into());
        }
        return Ok(Some(Step::Click(n)));
    }
    Ok(match clean(s).as_str() {
        "прокрути вниз" | "пролистай вниз" | "листай вниз" => {
            Some(Step::Scroll(1))
        }
        "прокрути вверх" | "пролистай вверх" | "листай вверх" => {
            Some(Step::Scroll(-1))
        }
        "назад" | "вернись назад" => Some(Step::Back),
        _ => None,
    })
}
pub(super) fn split_actions(s: &str) -> Vec<&str> {
    let mut steps = vec![];
    let mut quoted = false;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        if i < start {
            continue;
        }
        if "«»\"“”".contains(c) {
            quoted = !quoted;
            continue;
        }
        if quoted
            || !matches!(c, ' ' | ',' | ';' | '→' | '.')
            || (c == '.' && !s[i + 1..].starts_with(' '))
        {
            continue;
        }
        let rest = trim(&s[i + c.len_utf8()..]);
        let tail = after(
            rest,
            &[
                "и затем",
                "а затем",
                "и потом",
                "а потом",
                "затем",
                "потом",
                "далее",
                "и",
            ],
        )
        .unwrap_or(rest);
        if (c != ' ' || tail.len() != rest.len())
            && after(
                tail,
                &[
                    "найди",
                    "найти",
                    "поищи",
                    "открой",
                    "нажми",
                    "кликни",
                    "перейди",
                    "введи",
                    "выбери",
                    "пролистай",
                    "прокрути",
                    "позвони",
                    "купи",
                    "отправь",
                    "удали",
                    "оплати",
                    "покажи",
                    "нажать",
                    "открыть",
                    "вбей",
                    "на сайте",
                    "найди-ка",
                    "вернись назад",
                    "назад",
                    "листай",
                    "щелкни",
                    "щёлкни",
                ],
            )
            .is_some()
        {
            steps.push(trim(&s[start..i]));
            start = tail.as_ptr() as usize - s.as_ptr() as usize;
        }
    }
    steps.push(trim(&s[start..]));
    steps
}
/// None leaves ordinary Jarvis requests untouched. Recognised but incomplete requests
/// return an error so they cannot fall through to a second executor.
pub(super) fn phone_inspection(input: &str) -> Option<Target> {
    match clean(input).as_str() {
        "покажи кнопки в телефоне" | "покажи кнопки в приложении телефон" => {
            Some(Target::Phone)
        }
        "покажи кнопки в контактах" | "покажи кнопки в приложении контакты" => {
            Some(Target::Contacts)
        }
        _ => None,
    }
}

fn phone_control(s: &str) -> Option<Step> {
    if clean(s) == "покажи кнопки" {
        return Some(Step::Inspect);
    }
    let label = after(s, &["нажми на", "нажми", "кликни на", "открой"])?;
    matches!(
        clean(label).as_str(),
        "поиск" | "поле поиска" | "строку поиска" | "search"
    )
    .then_some(Step::FocusSearch)
}

pub fn parse(input: &str) -> Option<Result<Plan, String>> {
    if input.len() > 4096 {
        return None;
    }
    let norm = input.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s = trim(&norm);
    s = after(s, &["джарвис", "жарвис", "jarvis"]).unwrap_or(s);
    s = after(s, &["пожалуйста"]).unwrap_or(s);
    s = after(s, &["дайв", "dive"]).unwrap_or(s);
    let inspect = |target| {
        Some(Ok(Plan {
            target,
            steps: vec![Step::Inspect],
        }))
    };
    if let Some(target) = phone_inspection(s) {
        return inspect(target);
    }
    let mut parts = split_actions(s);
    // STT often drops both the comma and the conjunction.
    if parts.len() == 1
        && let Some(open) = after(
            s,
            &[
                "открой сайт",
                "открой",
                "открыть",
                "запусти",
                "зайди на",
                "перейди на",
            ],
        )
        && let Some((_, tail)) = site_prefix(open)
        && after(tail, &["найди", "поищи", "нажми", "введи", "прокрути"]).is_some()
    {
        parts = vec![trim(&s[..s.len() - tail.len()]), tail];
    }
    if parts.len() == 1
        && let Some(open) = after(s, &["открой приложение", "открой", "запусти"])
        && let Some(tail) = after(open, &["телефон", "контакты", "phone link"])
        && after(tail, &["найди", "поищи", "покажи"]).is_some()
    {
        let at = tail.as_ptr() as usize - s.as_ptr() as usize;
        parts = vec![trim(&s[..at]), tail];
    }
    if parts.len() > 9 {
        return Some(Err("Выполняю не более восьми действий за раз.".into()));
    }
    let head = *parts.first()?;
    if let Some((target, q)) = after(head, &["в приложении контакты", "в контактах"])
        .map(|q| (Target::Contacts, q))
        .or_else(|| {
            after(head, &["в приложении телефон", "в телефоне"]).map(|q| (Target::Phone, q))
        })
    {
        if parts.len() == 1
            && let Some(step) = phone_control(q)
        {
            return Some(Ok(Plan {
                target,
                steps: vec![step],
            }));
        }
        let n = after(q, &["найди контакт", "поищи контакт", "найди", "поищи"])?;
        if parts.len() != 1 {
            return Some(Err("Поиск контакта выполняется отдельно.".into()));
        }
        return Some(contact(n).map(|op| Plan {
            target,
            steps: vec![op],
        }));
    }
    let open = after(
        head,
        &[
            "открой приложение",
            "запусти приложение",
            "открой",
            "запусти",
            "перейди на",
            "открыть",
            "запустить",
            "зайди на",
            "зайди в",
        ],
    );
    let phone = open.and_then(|x| match clean(x).as_str() {
        "телефон" | "телефоны" | "phone" | "связь с телефоном" | "phone link" => {
            Some(Target::Phone)
        }
        "контакты" | "контакты телефона" | "contacts" => {
            Some(Target::Contacts)
        }
        _ => None,
    });
    if let Some(target) = phone {
        if parts.len() == 1 {
            return Some(Ok(Plan {
                target,
                steps: vec![],
            }));
        }
        if parts.len() > 2 {
            return Some(Err(
                "Выполняю только поиск контакта. Назовите имя без дополнительных действий.".into(),
            ));
        }
        if let Some(step) = parts.get(1).and_then(|op| phone_control(op)) {
            return Some(Ok(Plan {
                target,
                steps: vec![step],
            }));
        }
        let Some(query) = after(parts[1], &["найди", "поищи", "найти", "покажи"])
        else {
            return Some(Err("В Телефоне доступен только поиск контакта.".into()));
        };
        let name = after(
            query,
            &[
                "там контакт",
                "в нём контакт",
                "в нем контакт",
                "в контактах",
                "контакт",
                "номер телефона",
                "контакты",
                "там",
            ],
        )
        .unwrap_or(query);
        return Some(contact(name).map(|op| Plan {
            target,
            steps: vec![op],
        }));
    }
    if let Some((target, name)) = after(
        s,
        &[
            "найди контакт в контактах",
            "найди в контактах",
            "поищи в контактах",
        ],
    )
    .map(|q| (Target::Contacts, after(q, &["контакт"]).unwrap_or(q)))
    .or_else(|| {
        after(
            s,
            &[
                "найди в телефоне контакт",
                "найди контакт в телефоне",
                "найди контакт",
                "покажи контакт",
            ],
        )
        .map(|q| (Target::Phone, q))
    }) {
        return Some(contact(name).map(|op| Plan {
            target,
            steps: vec![op],
        }));
    }
    let mut target = Target::Browser(None);
    let mut steps = vec![];
    if let Some(host) = after(head, &["на сайте"]).and_then(site)
        && parts.len() > 1
    {
        target = Target::Browser(Some(host));
        parts.remove(0);
    } else if let Some(site_name) = open
        && let Some(host) = site(site_name)
    {
        if parts.len() == 1
            && host_word(site_name).is_none()
            && !clean(site_name).starts_with("сайт ")
        {
            return None;
        }
        target = Target::Browser(Some(host));
        parts.remove(0);
    } else if let Some(q) = after(
        head,
        &["найди на", "найди в", "поищи на", "поищи в", "найти на"],
    ) {
        if let Some((host, query)) = site_prefix(q) {
            target = Target::Browser(Some(host));
            steps.push(argument(query).map(Step::Search));
            parts.remove(0);
        } else {
            let query = after(q, &["сайте", "этой странице", "текущем сайте", "странице"])?;
            steps.push(argument(query).map(Step::Search));
            parts.remove(0);
        }
    } else if let Some(q) = after(
        head,
        &[
            "на сайте",
            "на странице",
            "на текущей странице",
            "в браузере",
            "на ютубе",
            "на ютюбе",
        ],
    ) {
        let (host, op) = if clean(head).starts_with("на ют") {
            (Some("youtube.com".to_owned()), q)
        } else {
            site_prefix(q)
                .map(|(h, s)| (Some(h), s))
                .unwrap_or((None, q))
        };
        target = Target::Browser(host);
        steps.push(web_step(op));
        parts.remove(0);
    } else if let Some(q) = after(head, &["найди", "поищи"]) {
        let (query, site_name) = q.rsplit_once(" на ").or_else(|| q.rsplit_once(" в "))?;
        target = Target::Browser(Some(site(site_name)?));
        steps.push(argument(query).map(Step::Search));
        parts.remove(0);
    } else if after(
        head,
        &[
            "нажми на",
            "нажми кнопку",
            "кликни",
            "щелкни по",
            "перейди по ссылке",
            "открой ссылку",
            "прокрути вниз",
            "прокрути вверх",
            "пролистай вниз",
            "пролистай вверх",
            "введи в поиск",
            "введи в поле поиска",
        ],
    )
    .is_none()
    {
        return None;
    }
    for part in parts {
        steps.push(web_step(part))
    }
    if steps.len() > 8 {
        return Some(Err("Укажите до восьми действий на сайте.".into()));
    }
    Some(
        steps
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .map(|steps| Plan { target, steps }),
    )
}

pub(super) fn validate(p: &Plan) -> Result<()> {
    if p.steps.len() > 8 {
        return Err("Слишком много действий.".into());
    }
    match &p.target {
        Target::Phone | Target::Contacts => match p.steps.as_slice() {
            [] | [Step::Inspect | Step::FocusSearch] => Ok(()),
            [Step::Contact(n)] if contact(n)? == p.steps[0] => Ok(()),
            _ => Err("В Телефоне доступен только поиск контакта.".into()),
        },
        Target::Browser(host) => {
            if let Some(h) = host
                && host_word(h) != Some(h.as_str())
            {
                return Err("Проверьте домен сайта.".into());
            }
            for op in &p.steps {
                match op {
                    Step::Search(q) | Step::Fill(q) if argument(q)? == *q => {}
                    Step::Click(n) if !restricted(n) && argument(n)? == *n => {}
                    Step::Scroll(1 | -1) | Step::Back => {}
                    _ => return Err("Это действие нужно выполнить вручную.".into()),
                }
            }
            Ok(())
        }
    }
}
pub(super) fn private_page(url: &str) -> bool {
    let raw = url.to_ascii_lowercase();
    raw.split(['/', '?', '#', '.', '=', '&']).any(|s| {
        matches!(
            s,
            "login"
                | "auth"
                | "password"
                | "sso"
                | "checkout"
                | "payment"
                | "signin"
                | "oauth"
                | "oauth2"
                | "2fa"
                | "passport"
                | "accounts"
                | "signup"
                | "log-in"
                | "sign-in"
        )
    })
}

/// Browser UIA may hide the scheme. Reject internal browser and file URLs.
pub(super) fn origin(raw: &str) -> Option<String> {
    let raw = raw.trim().to_ascii_lowercase();
    let authority = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(&raw)
        .split(['/', '?', '#'])
        .next()?;
    if authority.contains(['@', ':']) {
        return None;
    }
    host_word(authority).map(str::to_owned)
}
