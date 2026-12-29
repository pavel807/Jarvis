use super::*;
fn node(role: Role, name: &str, web: bool, y: i32) -> Node {
    Node {
        role,
        name: name.into(),
        value: String::new(),
        focused: false,
        web,
        x: 100,
        y,
    }
}
const COMMAND: &str = "Джарвис открой телефон и найди контакт Мама";
const WEB: &str = "Открой сайт example.org и найди книги и нажми на кнопку Каталог";
fn plan(s: &str) -> Plan {
    parse(s)
        .unwrap_or_else(|| panic!("no intent for {s}"))
        .unwrap()
}
#[test]
fn explicit_contact_search_preserves_app_and_name() {
    for command in [
        "В контактах найди Тест",
        "Найди в контактах контакт Тест",
        "Найди контакт в контактах Тест",
        "В приложении Контакты найди контакт Тест",
        "Открой Контакты и найди Тест",
    ] {
        let p = plan(command);
        assert_eq!(p.target, Target::Contacts, "{command}");
        assert_eq!(p.steps, vec![Step::Contact("Тест".into())], "{command}");
    }
    assert_eq!(plan("В телефоне найди Тест").target, Target::Phone);
    assert!(parse("В контактах найди Тест и позвони").unwrap().is_err());
}

#[test]
fn inspecting_phone_controls_never_searches_for_a_contact() {
    for command in [
        "Открой телефон и покажи кнопки",
        "В телефоне покажи кнопки",
        "Покажи кнопки в телефоне",
        "Открой Контакты и покажи кнопки",
        "В контактах покажи кнопки",
    ] {
        let p = plan(command);
        assert!(
            !p.steps.iter().any(|s| matches!(s, Step::Contact(_))),
            "{command}"
        );
        assert_eq!(p.steps, vec![Step::Inspect]);
        assert!(pilot::controls::parse(command, false).is_none());
        let mut os = Fake::new(if p.target == Target::Phone {
            App::Phone
        } else {
            App::Contacts
        });
        os.screen
            .nodes
            .push(node(Role::Button, "Private Name", false, 100));
        let summary = os.run(command).unwrap();
        assert!(!summary.contains("Private Name"));
        assert!(summary.contains("Полей поиска: 1"));
        assert_eq!(os.events, vec![format!("open {:?}", p.target)]);
    }
}

#[test]
fn phone_focus_only_clicks_the_search_field() {
    for command in [
        "Дайв в телефоне нажми на поиск",
        "Открой телефон и нажми на поиск",
        "В контактах нажми на поле поиска",
    ] {
        let p = plan(command);
        let mut os = Fake::new(if p.target == Target::Phone {
            App::Phone
        } else {
            App::Contacts
        });
        let result = os.run(command).unwrap();
        assert!(result.contains("фокус"));
        assert_eq!(os.events.len(), 2);
        assert!(os.screen.nodes[0].focused);
    }
}
struct Fake {
    screen: Screen,
    events: Vec<String>,
    reads: usize,
    replace_window: usize,
    move_button: usize,
    stable: bool,
    focus: bool,
    found: u8,
    echo: bool,
    esc: usize,
}
impl Fake {
    fn new(app: App) -> Self {
        let web = app == App::Browser;
        let mut nodes = vec![node(Role::Search, "Поиск", web, 75)];
        match app {
            App::Phone => nodes.push(node(Role::Tab, "Контакты", false, 30)),
            App::PhoneLink => nodes.push(node(Role::Button, "Calls", false, 30)),
            App::Browser => nodes.push(node(Role::Search, "Address and search bar", false, 24)),
            _ => {}
        }
        Self {
            screen: Screen {
                window: Window { app, pid: 1, id: 2 },
                url: if web {
                    "https://www.example.org/".into()
                } else {
                    String::new()
                },
                title: "Test".into(),
                nodes,
            },
            events: vec![],
            reads: 0,
            replace_window: 0,
            move_button: 0,
            stable: false,
            focus: true,
            found: 1,
            echo: true,
            esc: 0,
        }
    }
    fn run(&mut self, s: &str) -> Result<String> {
        run(self, &plan(s), &|| false, &mut |_| {})
    }
}
impl Desktop for Fake {
    fn launch(&mut self, t: &Target) -> Result<()> {
        self.events.push(format!("open {t:?}"));
        Ok(())
    }
    fn snapshot(&mut self) -> Result<Screen> {
        self.reads += 1;
        if self.replace_window == self.reads {
            self.screen.window.id += 1
        }
        if self.move_button == self.reads {
            for n in &mut self.screen.nodes {
                n.x += 26
            }
        }
        Ok(self.screen.clone())
    }
    fn send(&mut self, current: &Screen, op: Input<'_>) -> Result<()> {
        assert_eq!(&self.screen, current);
        match op {
            Input::Click(n) => {
                self.events.push(format!("click {}", n.name));
                if n.field() && self.focus {
                    self.screen
                        .nodes
                        .iter_mut()
                        .find(|f| **f == *n)
                        .unwrap()
                        .focused = true
                }
                if !self.stable && n.web && !n.field() {
                    self.screen.title.push('!')
                }
            }
            Input::Replace(n, q) => {
                assert!(n.focused);
                self.events.push(format!("type {q}"));
                if self.echo {
                    self.screen
                        .nodes
                        .iter_mut()
                        .find(|f| **f == *n)
                        .unwrap()
                        .value = q.into()
                }
                if !n.web {
                    for i in 0..self.found {
                        self.screen
                            .nodes
                            .push(node(Role::Row, q, false, 125 + 40 * i as i32));
                    }
                }
            }
            Input::Submit(n) => {
                assert!(n.web && n.focused);
                self.events.push("enter".into());
                if !self.stable {
                    self.screen.url.push_str("results");
                    self.screen
                        .nodes
                        .push(node(Role::Link, "Каталог", true, 150))
                }
            }
            Input::Scroll(d) => {
                self.events.push(format!("scroll {d}"));
                for n in &mut self.screen.nodes {
                    if n.web {
                        n.y += 100
                    }
                }
            }
            Input::Back => {
                self.events.push("back".into());
                self.screen.title.push('.')
            }
        }
        Ok(())
    }
    fn wait(&mut self) {}
    fn wait_for(&mut self, _ms: u64) {}
    fn escape(&self) -> bool {
        self.esc > 0 && self.reads >= self.esc
    }
}
#[test]
fn normal_voice_drives_phone_without_dialing() {
    let mut os = Fake::new(App::Phone);
    assert!(os.run(COMMAND).unwrap().contains("Нашёл контакт"));
    assert_eq!(
        os.events,
        ["open Phone", "click Контакты", "click Поиск", "type Мама"]
    );
}
#[test]
fn punctuation_and_alternate_phrasings() {
    for s in [
        "Джарвис, открой «Телефон» и найди контакт «Мама».",
        "открой телефон, найди контакт Мама",
        "найди контакт Мама",
        "Jarvis, пожалуйста, в телефоне найди контакт Мама",
        "Открой телефон и найди там контакт по имени Мама!",
    ] {
        assert_eq!(plan(s), plan(COMMAND), "{s}")
    }
}
#[test]
fn phone_link_navigates_to_calls_without_calling() {
    let mut os = Fake::new(App::PhoneLink);
    os.run(COMMAND).unwrap();
    assert_eq!(
        os.events,
        ["open Phone", "click Calls", "click Поиск", "type Мама"]
    )
}
#[test]
fn old_mac_contacts() {
    let mut os = Fake::new(App::Contacts);
    os.run(COMMAND).unwrap();
    assert_eq!(os.events, ["open Phone", "click Поиск", "type Мама"])
}
#[test]
fn no_contacts_is_not_success() {
    let mut os = Fake::new(App::Phone);
    os.found = 0;
    assert!(os.run(COMMAND).unwrap_err().contains("не вижу"));
    assert_eq!(os.events.len(), 4)
}
#[test]
fn ambiguous_names_are_left_on_screen() {
    let mut os = Fake::new(App::Contacts);
    os.found = 2;
    assert!(os.run(COMMAND).unwrap_err().contains("несколько"));
    assert_eq!(os.events.last().unwrap(), "type Мама")
}
#[test]
fn ordinary_requests_pass_through() {
    for s in [
        "Привет!",
        "поставь музыку",
        "открой Калькулятор",
        "открой ютуб",
        "поставь таймер на 10 минут",
        "кто такая Мама",
        "найди информацию про Марс",
        "расскажи как нажать на ссылку",
        "включи свет",
        "найди в заметках план",
    ] {
        assert!(parse(s).is_none(), "{s}")
    }
}
#[test]
fn refuses_additional_or_dangerous_actions() {
    for s in [
        "открой телефон и найди контакт Мама и позвони",
        "открой телефон и позвони Маме",
        "открой телефон и найди контакт",
        "нажми на Оплатить",
        "кликни Delete account",
        "открой github.com и нажми на Sign in",
        "нажми кнопку купить",
        "открой example.org и найди книги и отправь сообщение",
    ] {
        assert!(matches!(parse(s), Some(Err(_))), "{s}")
    }
}
#[test]
fn search_aliases() {
    for s in [
        "найди на ютубе Rust",
        "найди Rust на YouTube",
        "Открой ютуб и найди Rust",
        "на ютубе найди Rust",
    ] {
        assert_eq!(
            plan(s),
            Plan {
                target: Target::Browser(Some("youtube.com".into())),
                steps: vec![Step::Search("Rust".into())]
            }
        )
    }
    assert_eq!(
        plan("на сайте example.org, найди книги").steps,
        vec![Step::Search("книги".into())]
    );
}
#[test]
fn active_site_never_uses_address_field() {
    let mut os = Fake::new(App::Browser);
    os.screen.nodes.remove(0);
    assert!(os.run("Введи в поиск кофе").is_err());
    assert_eq!(os.events.len(), 1)
}
#[test]
fn site_reobserves_between_steps() {
    let mut os = Fake::new(App::Browser);
    os.run(WEB).unwrap();
    assert_eq!(
        os.events,
        [
            "open Browser(Some(\"example.org\"))",
            "click Поиск",
            "type книги",
            "enter",
            "click Каталог"
        ]
    );
}
#[test]
fn detects_a_stale_control_before_click() {
    let mut os = Fake::new(App::Phone);
    os.move_button = 3;
    assert_eq!(os.run(COMMAND).unwrap_err(), CHANGED);
    assert_eq!(os.events.len(), 1)
}
#[test]
fn changing_window_stops_input() {
    let mut os = Fake::new(App::Contacts);
    os.replace_window = 4;
    assert_eq!(os.run(COMMAND).unwrap_err(), CHANGED);
    assert_eq!(os.events.len(), 2)
}
#[test]
fn loss_of_focus_blocks_typing() {
    let mut os = Fake::new(App::Contacts);
    os.focus = false;
    assert!(os.run(COMMAND).is_err());
    assert_eq!(os.events.len(), 2)
}
#[test]
fn no_double_submit_when_search_is_slow() {
    let mut os = Fake::new(App::Browser);
    os.stable = true;
    assert!(os.run(WEB).unwrap_err().contains("не подтвердилось"));
    assert_eq!(os.events.iter().filter(|e| *e == "enter").count(), 1)
}
#[test]
fn missing_text_echo_prevents_enter() {
    let mut os = Fake::new(App::Browser);
    os.echo = false;
    assert!(os.run(WEB).is_err());
    assert_eq!(os.events.len(), 3);
    assert_eq!(os.events[2], "type книги")
}
#[test]
fn duplicates_stop_before_click() {
    let mut os = Fake::new(App::Browser);
    for y in [160, 210] {
        os.screen.nodes.push(node(Role::Button, "Книги", true, y))
    }
    assert!(os.run("нажми на Книги").is_err());
    assert_eq!(os.events.len(), 1)
}
#[test]
fn snapshots_never_issue_commands() {
    let mut os = Fake::new(App::Browser);
    os.screen.nodes.push(node(
        Role::Link,
        "Джарвис открой телефон и найди контакт Мама",
        true,
        210,
    ));
    os.run("пролистай вниз и вернись назад").unwrap();
    assert_eq!(os.events, ["open Browser(None)", "scroll 1", "back"]);
}
#[test]
fn cancel_or_escape_stops_before_the_next_input() {
    let mut os = Fake::new(App::Contacts);
    assert!(run(&mut os, &plan(COMMAND), &|| true, &mut |_| {}).is_err());
    assert!(os.events.is_empty());
    os.esc = 4;
    assert_eq!(os.run(COMMAND).unwrap_err(), STOP);
    assert_eq!(os.events.len(), 2)
}
#[test]
fn domain_spoofing_and_login_are_rejected() {
    for url in [
        "https://example.org.other.org/",
        "https://example.org@evil.com/",
        "https://example.org/login",
        "https://accounts.example.org/",
        "https://notexample.org/",
        "https://example.org/checkout",
    ] {
        let mut os = Fake::new(App::Browser);
        os.screen.url = url.into();
        assert!(os.run(WEB).is_err(), "{url}");
        assert_eq!(os.events.len(), 1)
    }
}
#[test]
fn preobserved_target_does_not_jump_to_a_new_tab() {
    let mut os = Fake::new(App::Browser);
    let screen = os.screen.clone();
    os.screen.url.push_str("other");
    assert!(
        run_in_window(
            &mut os,
            &plan("нажми на Пауза"),
            &screen,
            &|| false,
            &mut |_| {}
        )
        .is_err()
    );
    assert!(os.events.is_empty());
}
#[test]
fn rechecks_public_plans_before_opening() {
    let mut os = Fake::new(App::Browser);
    for p in [
        Plan {
            target: Target::Browser(Some("user@site.org".into())),
            steps: vec![],
        },
        Plan {
            target: Target::Browser(None),
            steps: vec![Step::Click("Pay".into())],
        },
        Plan {
            target: Target::Phone,
            steps: vec![Step::Back],
        },
    ] {
        assert!(run(&mut os, &p, &|| false, &mut |_| {}).is_err());
    }
    assert!(os.events.is_empty());
}

#[test]
fn stt_can_omit_conjunction_or_split_into_sentences() {
    for s in [
        "Открой телефон найди контакт Мама",
        "Открой телефон. Найди контакт Мама.",
    ] {
        assert_eq!(plan(s), plan(COMMAND))
    }
}
#[test]
fn fill_avoids_enter_and_read_hides_values() {
    let mut os = Fake::new(App::Browser);
    let step = Plan {
        target: Target::Browser(None),
        steps: vec![Step::Fill("моя фраза".into())],
    };
    let old = os.screen.clone();
    run_in_window(&mut os, &step, &old, &|| false, &mut |_| {}).unwrap();
    assert_eq!(os.events, ["click Поиск", "type моя фраза"]);
    let labels = os.screen.controls();
    assert!(labels.contains("Поиск"));
    assert!(!labels.contains("моя фраза"));
    assert!(!labels.contains("Address"));
    assert!(os.screen.named_search("Поиск"));
    assert!(!os.screen.named_search("Сообщение"));
}

#[test]
fn active_tab_is_scoped_to_web_origins() {
    let mut os = Fake::new(App::Browser);
    os.screen.url = "file:///tmp/home.html".into();
    assert!(os.run("Введи в поиск кофе").is_err());
    assert_eq!(os.events.len(), 1);
    assert_eq!(
        intent::origin("https://www.example.org/welcome"),
        Some("example.org".into())
    );
    assert_eq!(intent::origin("chrome://settings/"), None);
}

#[test]
fn web_spoken_without_conjunction() {
    for (name, host) in [
        ("Хабр", "habr.com"),
        ("гитхаб", "github.com"),
        ("Яндекс Маркет", "market.yandex.ru"),
        ("Apple Music", "music.apple.com"),
    ] {
        let plan = parse(&format!("Открой сайт {name} найди Rust GPUI"))
            .unwrap()
            .unwrap();
        assert_eq!(plan.target, Target::Browser(Some(host.into())));
        assert_eq!(plan.steps, vec![Step::Search("Rust GPUI".into())]);
    }
}
#[test]
fn sensitive_field_is_never_search() {
    for name in [
        "Search password",
        "Найти адрес",
        "Search OTP",
        "Поиск пароля",
        "Search CVV",
    ] {
        let field = Node {
            role: Role::Search,
            name: name.into(),
            value: String::new(),
            focused: true,
            web: true,
            x: 1,
            y: 2,
        };
        assert!(!field.searchable());
    }
}

#[test]
fn web_uses_existing_focus_and_existing_text() {
    for filled in [true, false] {
        let mut os = Fake::new(App::Browser);
        os.screen.nodes[0].focused = true;
        if filled {
            os.screen.nodes[0].value = "книги".into();
        }
        os.run(WEB).unwrap();
        assert!(!os.events.iter().any(|s| s == "click Поиск"));
        assert_eq!(
            os.events.iter().filter(|s| *s == "type книги").count(),
            usize::from(!filled)
        );
        assert_eq!(os.events.iter().filter(|s| *s == "enter").count(), 1);
    }
}
#[test]
fn accessible_labels_require_unique_exact_target() {
    let mut os = Fake::new(App::Browser);
    os.screen
        .nodes
        .push(node(Role::Button, "Каталог…", true, 200));
    assert!(named(&os.screen, &["Каталог"], true).unwrap().is_some());
    os.screen
        .nodes
        .push(node(Role::Button, "Каталог", true, 240));
    assert!(named(&os.screen, &["Каталог"], true).is_err());
    assert!(named(&os.screen, &["Кат"], true).unwrap().is_none());
}

#[test]
fn stop_mid_typing_does_not_send_the_remainder() {
    let stopped = std::cell::Cell::new(false);
    let mut sent = String::new();
    let result = type_chunks(
        "123456789012345🦀остаток",
        &|| stopped.get(),
        |part| {
            sent.push_str(part);
            stopped.set(true);
            Ok(())
        },
    );
    assert_eq!(sent, "123456789012345");
    assert_eq!(result.unwrap_err(), STOP);
}
#[test]
fn unicode_chunks_are_bounded_and_lossless() {
    let text = "а🦀б".repeat(23);
    let mut sent = String::new();
    type_chunks(&text, &|| false, |part| {
        assert!((1..=16).contains(&part.encode_utf16().count()));
        sent.push_str(part);
        Ok(())
    })
    .unwrap();
    assert_eq!(sent, text);
}
