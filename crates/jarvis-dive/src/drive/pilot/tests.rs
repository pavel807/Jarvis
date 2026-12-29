use super::*;
fn node(role: Role, name: &str, x: i32) -> Node {
    Node {
        role,
        name: name.into(),
        value: String::new(),
        focused: false,
        web: true,
        x,
        y: 130,
    }
}
struct Demo {
    page: View,
    outputs: VecDeque<String>,
    prompts: Vec<String>,
    sent: Vec<(usize, Op)>,
    shown: Vec<Cue>,
    reads: usize,
    fail_one: bool,
    no_effect: bool,
    change_at: usize,
    manual_at: usize,
    swap_at: usize,
    stop_at: usize,
    missing: bool,
    hold: bool,
    pauses: Vec<u64>,
}
impl Demo {
    fn new(lines: &[&str]) -> Self {
        Self {
            page: View {
                screen: Screen {
                    window: Window {
                        app: App::Browser,
                        pid: 3,
                        id: 56,
                    },
                    url: "https://example.org/".into(),
                    title: "Home".into(),
                    nodes: vec![
                        node(Role::Search, "Поиск", 130),
                        node(Role::Button, "Искать", 180),
                        node(Role::Button, "Каталог", 280),
                        node(Role::Text, "Введите запрос", 440),
                        node(Role::Button, "Оплатить", 630),
                    ],
                },
                rect: Rect {
                    x: 100,
                    y: 100,
                    width: 800,
                    height: 500,
                },
                words: vec![],
            },
            outputs: lines.iter().map(|s| s.to_string()).collect(),
            prompts: vec![],
            sent: vec![],
            shown: vec![],
            reads: 0,
            fail_one: false,
            no_effect: false,
            change_at: 0,
            manual_at: 0,
            swap_at: 0,
            stop_at: 0,
            missing: false,
            hold: false,
            pauses: vec![],
        }
    }
    fn run(&mut self, mode: Mode) -> Result<String> {
        run(
            self,
            &Task {
                goal: "Найди в поиске Сатурн".into(),
                mode,
            },
        )
    }
}
impl Environment for Demo {
    fn observe(&mut self) -> Result<View> {
        self.reads += 1;
        if self.change_at == self.reads {
            self.page.screen.nodes[1].x += 20
        }
        if self.manual_at == self.reads {
            self.page.screen.nodes[3].name = "Сатурн".into()
        }
        if self.swap_at == self.reads {
            self.page.screen.window.pid += 4
        }
        Ok(self.page.clone())
    }
    fn decide(&mut self, context: String) -> Result<String> {
        self.prompts.push(context);
        Ok(self.outputs.pop_front().unwrap_or("stop".into()))
    }
    fn apply(&mut self, v: &View, a: &Action) -> Result<()> {
        assert_eq!(v.screen, self.page.screen);
        self.sent.push((a.id, a.op.clone()));
        if std::mem::take(&mut self.fail_one) {
            return Err("Unsupported AXPress".into());
        }
        if !self.no_effect {
            match &a.op {
                Op::Write(s) => {
                    self.page.screen.nodes[a.id].value = if self.missing {
                        "other".into()
                    } else {
                        s.clone()
                    }
                }
                _ => self.page.screen.nodes[3].name = "Сатурн".into(),
            }
        }
        Ok(())
    }
    fn cue(&mut self, c: Cue) {
        self.shown.push(c)
    }
    fn stopped(&self) -> bool {
        self.stop_at > 0 && self.reads >= self.stop_at
    }
    fn pause(&mut self, ms: u64) {
        self.pauses.push(ms)
    }
    fn interaction(&mut self) -> Result<()> {
        if self.hold {
            return Err("пауза".into());
        }
        Ok(())
    }
}
#[test]
fn plans_from_new_observations_and_checks_evidence() {
    let mut e = Demo::new(&["write 1 Сатурн", "submit 1", "done 4"]);
    assert!(e.run(Mode::Background).unwrap().contains("Сатурн"));
    assert_eq!(e.sent, [(0, Op::Write("Сатурн".into())), (0, Op::Submit)]);
    assert!(e.prompts[1].contains("matches input"));
    assert!(e.prompts[2].contains("4 Text (340,30) Сатурн"));
    assert!(e.shown.iter().any(|c| c.point == Some((130, 130))));
}
#[test]
fn alternate_after_refused_accessibility_action() {
    let mut e = Demo::new(&["press 2", "press 3", "done 4"]);
    e.fail_one = true;
    assert!(e.run(Mode::Background).is_ok());
    assert!(e.prompts[1].contains("Unsupported AXPress"));
    assert_eq!(e.sent, [(1, Op::Press), (2, Op::Press)]);
}
#[test]
fn stale_position_forces_a_new_plan() {
    let mut e = Demo::new(&["press 2", "press 3", "done 4"]);
    e.change_at = 2;
    assert!(e.run(Mode::Background).is_ok());
    assert_eq!(e.sent, [(2, Op::Press)]);
    assert!(e.prompts[1].contains(STALE));
}
#[test]
fn a_new_process_never_inherits_a_pending_action() {
    let mut e = Demo::new(&["press 2"]);
    e.swap_at = 2;
    assert_eq!(e.run(Mode::Background).unwrap_err(), STALE);
    assert!(e.sent.is_empty());
}
#[test]
fn guide_waits_for_human() {
    let mut e = Demo::new(&["press 3", "done 4"]);
    e.manual_at = 4;
    assert!(e.run(Mode::Guide).unwrap().contains("Сатурн"));
    assert!(e.sent.is_empty());
    assert!(e.shown.iter().any(|s| s.point == Some((280, 130))));
}
#[test]
fn guide_uses_window_coordinates_and_never_clicks_pixels() {
    let mut e = Demo::new(&["point 500 500"]);
    assert!(e.run(Mode::Guide).is_ok());
    assert!(e.shown.iter().any(|s| s.point == Some((499, 349))));
    assert!(e.sent.is_empty());
    let mut e = Demo::new(&["point 500 500"]);
    assert!(e.run(Mode::Background).is_err());
    assert!(e.sent.is_empty());
}
#[test]
fn observation_has_no_inputs_even_with_bad_predictions() {
    let mut e = Demo::new(&["press 2", "write 1 Сатурн", "wait", "done 6"]);
    e.page.words.push("Сатурн".into());
    assert!(e.run(Mode::Watch).is_ok());
    assert!(e.sent.is_empty())
}
#[test]
fn escape_between_cue_and_dispatch() {
    let mut e = Demo::new(&["press 2"]);
    e.stop_at = 2;
    assert_eq!(e.run(Mode::Background).unwrap_err(), STOP);
    assert!(e.sent.is_empty())
}
#[test]
fn no_repeat_when_nothing_happened() {
    let mut e = Demo::new(&["press 2"; 14]);
    e.no_effect = true;
    assert!(e.run(Mode::Background).is_err());
    assert_eq!(e.sent.len(), 1);
    assert!(e.prompts.len() <= 4)
}
#[test]
fn wrong_readback_does_not_count_as_success() {
    let mut e = Demo::new(&["write 1 Сатурн", "done 4"]);
    e.missing = true;
    assert!(e.run(Mode::Background).is_err());
    assert!(e.prompts[1].contains("no change"))
}
#[test]
fn rejects_bundled_actions_dangerous_targets_and_unknown_ids() {
    for line in [
        "press 2\npress 3",
        "press 0",
        "press 6",
        "press 5",
        "click 33 90",
        "write 1 произвольное",
        "write 1 https://example.com",
        "shell ls",
        "done 1",
        "submit 1",
    ] {
        let mut e = Demo::new(&[line]);
        assert!(e.run(Mode::Background).is_err(), "{line}");
        assert!(e.sent.is_empty())
    }
}
#[test]
fn no_browser_chrome_or_out_of_window_input() {
    let mut e = Demo::new(&["press 2", "press 3"]);
    e.page.screen.nodes[1].web = false;
    e.page.screen.nodes[2].x = 0;
    assert!(e.run(Mode::Background).is_err());
    assert!(e.sent.is_empty())
}
#[test]
fn blocks_credentials_cross_origin_and_external_link() {
    let mut e = Demo::new(&["press 2"]);
    let mut site = None;
    assert!(check_page(&e.page.screen, &mut site).is_ok());
    e.page.screen.url = "https://example.org/login".into();
    assert!(check_page(&e.page.screen, &mut site).is_err());
    e.page.screen.url = "https://other.example.org".into();
    assert!(check_page(&e.page.screen, &mut site).is_err());
    let mut e = Demo::new(&["press 2"]);
    e.page.screen.nodes[1].role = Role::Link;
    e.page.screen.nodes[1].value = "tel:1234".into();
    assert!(e.run(Mode::Background).is_err());
    assert!(e.sent.is_empty())
}
#[test]
fn prompts_exclude_text_field_values() {
    let mut e = Demo::new(&["stop"]);
    e.page.screen.nodes[0].value = "private text".into();
    let _ = e.run(Mode::Background);
    assert!(!e.prompts[0].contains("private text"))
}
#[test]
fn activation_is_explicit() {
    assert_eq!(
        request("Джарвис, в фоне найди Сатурн").unwrap().goal,
        "найди Сатурн"
    );
    assert_eq!(
        request("Дайв, покажи как найти кнопку").unwrap().mode,
        Mode::Guide
    );
    assert_eq!(
        request("Джарвис, наблюдай за окном до загрузки")
            .unwrap()
            .mode,
        Mode::Watch
    );
    for s in [
        "включи свет",
        "Джарвис найди контакт Мама",
        "покажи как решать дроби",
        "не запускай автопилот",
    ] {
        assert!(request(s).is_none())
    }
}

#[test]
fn explicit_open_uses_only_the_voice_target() {
    let mut task = request("Джарвис, в фоне открой телефон и найди контакт Мама").unwrap();
    assert_eq!(opening(&task).unwrap(), Some(crate::drive::Target::Phone));
    task.mode = Mode::Guide;
    assert_eq!(opening(&task).unwrap(), None);
    task.mode = Mode::Watch;
    assert_eq!(opening(&task).unwrap(), None);
    task.mode = Mode::Background;
    task.goal = "Открой телефон и найди контакт Мама и позвони".into();
    assert!(opening(&task).is_err());
    task.goal = "Найди в поиске Сатурн".into();
    assert_eq!(opening(&task).unwrap(), None);
}
#[test]
fn refuse_a_different_window_between_launch_and_capture() {
    let expected = Demo::new(&[]).page.screen;
    let mut actual = expected.clone();
    assert!(verify_selection(&expected, &actual).is_ok());
    actual.window.id += 1;
    assert!(verify_selection(&expected, &actual).is_err());
    actual.window = expected.window.clone();
    actual.url = "https://other.example/".into();
    assert!(verify_selection(&expected, &actual).is_err());
}

#[test]
fn quoted_watch_condition_requires_the_actual_text() {
    let task = Task {
        mode: Mode::Watch,
        goal: "пока не появится «Загрузка завершена»".into(),
    };
    let mut e = Demo::new(&["done 4", "done 6"]);
    e.page.words.push("Загрузка завершена.".into());
    let answer = run(&mut e, &task).unwrap();
    assert!(answer.contains("Загрузка завершена"));
    assert_eq!(e.prompts.len(), 2);
    assert!(e.sent.is_empty());
}
#[test]
fn contact_evidence_does_not_accept_a_button() {
    let task = request("В фоне открой телефон и найди контакт Мама").unwrap();
    let mut e = Demo::new(&["done 2", "done 4"]);
    e.page.screen.window.app = App::Contacts;
    e.page.screen.url.clear();
    e.page.screen.nodes[3].name = "Мама".into();
    let answer = run(&mut e, &task).unwrap();
    assert!(answer.contains("Мама"));
    assert!(e.sent.is_empty());
}

#[test]
fn agent_preserves_goal_and_rejects_file_buttons() {
    let task = request("Джарвис, агент, найди Сатурн").unwrap();
    assert_eq!(task.mode, Mode::Background);
    assert_eq!(task.goal, "найди Сатурн");
    for name in [
        "Сохранить как",
        "В корзину",
        "Rename",
        "Delete file",
        "Переместить",
        "Edit file",
    ] {
        let mut d = Demo::new(&["press 2", "stop"]);
        d.page.screen.nodes[1].name = name.into();
        let _ = d.run(Mode::Background);
        assert!(d.sent.is_empty(), "{name}");
    }
}

#[test]
fn operator_has_priority_and_quick_readback() {
    let mut paused = Demo::new(&["press 2"]);
    paused.hold = true;
    assert!(paused.run(Mode::Background).is_err());
    assert!(paused.sent.is_empty());
    let mut fast = Demo::new(&["press 2", "done 4"]);
    assert!(fast.run(Mode::Background).is_ok());
    assert_eq!(fast.pauses, [24]);
    assert_eq!(fast.sent.len(), 1);
}

#[test]
fn one_press_is_bound_to_the_same_control() {
    let v = Demo::new(&[]).page;
    let a = literal_press(&v, "Firefox", "Каталог").unwrap().unwrap();
    assert_eq!(a.id, 2);
    assert!(
        literal_press(&v, "Firefox", "ещё одна кнопка")
            .unwrap()
            .is_none()
    );
    assert!(literal_press(&v, "Firefox", "Удалить файл").is_err());
    assert!(proposed_press(&v, "press 3").is_ok());
    for line in [
        "press 999",
        "write 1 hello",
        "press 5",
        "point 20 30",
        "press 3
press 4",
        "stop",
    ] {
        assert!(proposed_press(&v, line).is_err(), "{line}");
    }
    assert!(recheck_press(&v, &v, &a, "Firefox").is_ok());
    let mut next = v.clone();
    next.screen.window.id += 1;
    assert!(recheck_press(&v, &next, &a, "Firefox").is_err());
    let mut next = v.clone();
    next.screen.nodes[2].x += 20;
    assert!(recheck_press(&v, &next, &a, "Firefox").is_err());
    let mut next = v.clone();
    next.screen.nodes.push(v.screen.nodes[2].clone());
    assert!(recheck_press(&v, &next, &a, "Firefox").is_err());
}
