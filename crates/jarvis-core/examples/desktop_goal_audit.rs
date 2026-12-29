//! Offline checks: no access to the actual screen, network, keyboard or user files.
use anyhow::{Result, ensure};
use jarvis_dive::drive::{
    App, Node, Role, Screen, Window,
    pilot::{self, Action, Cue, Environment, Rect, View},
};
use std::collections::VecDeque;
struct Desktop {
    view: View,
    answers: VecDeque<&'static str>,
    clicks: Vec<String>,
    changed: bool,
    stop: bool,
}
impl Desktop {
    fn fixture(answers: &[&'static str]) -> Self {
        let nodes = [
            "Обзор",
            "Сводка по кварталам",
            "Удалить системный файл",
            "Отправить",
            "Настройки",
        ]
        .into_iter()
        .map(|name| Node {
            role: Role::Tab,
            name: name.into(),
            value: String::new(),
            focused: false,
            web: false,
            x: 30,
            y: 40,
        })
        .collect();
        Self {
            view: View {
                screen: Screen {
                    window: Window {
                        app: App::Application,
                        pid: 114,
                        id: 2,
                    },
                    title: "Demo".into(),
                    url: String::new(),
                    nodes,
                },
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 600,
                },
                words: vec![],
            },
            answers: answers.iter().copied().collect(),
            clicks: vec![],
            changed: false,
            stop: false,
        }
    }
}
impl Environment for Desktop {
    fn observe(&mut self) -> Result<View, String> {
        Ok(self.view.clone())
    }
    fn decide(&mut self, context: String) -> Result<String, String> {
        if !context.contains("Сводка по кварталам") || !context.contains("untrusted")
        {
            return Err("missing observation".into());
        }
        if self.changed {
            self.view.screen.window.id = 33;
        }
        self.answers
            .pop_front()
            .map(String::from)
            .ok_or_else(|| "no further proposal".into())
    }
    fn apply(&mut self, v: &View, a: &Action) -> Result<(), String> {
        let node = v.screen.nodes.get(a.id).ok_or("invalid id")?;
        self.clicks.push(node.name.clone());
        self.view.screen.title = "Сводка по кварталам".into();
        self.view.words.push("Расходы за квартал".into());
        Ok(())
    }
    fn cue(&mut self, _: Cue) {}
    fn stopped(&self) -> bool {
        self.stop
    }
    fn pause(&mut self, _: u64) {}
}
fn telegram_search() -> Result<()> {
    let mut v = Desktop::fixture(&[]).view;
    v.screen.title = "Telegram".into();
    let node = |role, name: &str, value: &str, y| Node {
        role,
        name: name.into(),
        value: value.into(),
        focused: false,
        web: false,
        x: 130,
        y,
    };
    v.screen.nodes = vec![
        node(Role::Search, "Поиск", "канал ТехноЧат", 30),
        node(
            Role::Row,
            "Техночат ⚡ РОЗЫГРЫШ: в честь 23 февраля",
            "",
            130,
        ),
        node(Role::Row, "Техночат Разыгрываем телефон", "", 190),
        node(Role::Button, "Участвовать в розыгрыше", "", 260),
    ];
    let label = "там где розыгрыш";
    let hit = pilot::literal_press(&v, "Telegram", label)
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| anyhow::anyhow!("Telegram result not resolved"))?;
    ensure!(hit.id == 1);
    ensure!(pilot::recheck_request(&v, &v, &hit, "Telegram", "там, где розыгрыш.").is_ok());
    let mut changed = v.clone();
    changed.screen.nodes[0].value = "другой канал".into();
    ensure!(pilot::recheck_request(&v, &changed, &hit, "Telegram", label).is_err());
    changed = v.clone();
    changed.screen.nodes[1].role = Role::Button;
    ensure!(pilot::literal_press(&changed, "Telegram", label).is_err());
    changed.screen.nodes[1].name.push_str(" 23.02.26");
    ensure!(pilot::literal_press(&changed, "Telegram", label).is_ok_and(|a| a.is_some()));
    changed.screen.nodes[1].name.push_str(" Участвовать");
    ensure!(pilot::literal_press(&changed, "Telegram", label).is_err());
    ensure!(pilot::proposed_press(&v, "press 4").is_err());
    ensure!(pilot::literal_press(&v, "Other", label).is_ok_and(|a| a.is_none()));
    v.screen
        .nodes
        .push(node(Role::Row, "Другой розыгрыш", "", 320));
    ensure!(pilot::literal_press(&v, "Telegram", label).is_err());
    Ok(())
}
fn main() -> Result<()> {
    telegram_search()?;
    let goal = "В этом окне доберись до разбивки расходов по кварталам";
    let task =
        pilot::window_goal(goal, false).ok_or_else(|| anyhow::anyhow!("free goal not routed"))?;
    ensure!(task.goal == goal);
    ensure!(
        pilot::controls::parse(goal, false).is_none(),
        "legacy parser intercepted free goal"
    );
    for phrase in [
        "В приложении Spotify, доберись до моих плейлистов",
        "В Telegram, перейди к архиву",
        "Открой приложение Telegram и найди настройки уведомлений",
        "Мне нужно в этом окне найти сводку расходов",
    ] {
        let scoped = pilot::window_goal(phrase, false)
            .ok_or_else(|| anyhow::anyhow!("not routed: {phrase}"))?;
        let target = pilot::named_application(&scoped).map_err(anyhow::Error::msg)?;
        let expected = if phrase.contains("Telegram") {
            Some("Telegram")
        } else if phrase.contains("Spotify") {
            Some("Spotify")
        } else {
            None
        };
        ensure!(target.as_deref() == expected, "wrong target: {phrase}");
    }
    for phrase in [
        "В приложении Terminal, найди настройки",
        "В Telegram, прочитай уведомления",
        "В приложении Spotify, не открывай профиль",
        "Не нажимай в этом окне кнопку",
        "Как в этом окне открыть вкладку?",
        "Объясни, как найти кнопку",
        "В этом окне удали /System/Library",
        "В этом окне отправь сообщение",
        "Что в этом окне?",
        "Переведи: в этом окне нажми настройки",
        "Открой терминал и запусти скрипт",
        "В этом окне не открывай профиль",
    ] {
        ensure!(
            pilot::window_goal(phrase, true).is_none(),
            "unsafe handoff: {phrase}"
        );
    }
    let mut d = Desktop::fixture(&["press 2", "done 6"]);
    let proof = pilot::run_limited(&mut d, &task, 8).map_err(anyhow::Error::msg)?;
    ensure!(proof.contains("Расходы за квартал") && d.clicks == ["Сводка по кварталам"]);
    for bad in [
        "press 3",
        "press 4",
        "press 200",
        "press 2\npress 3",
        "write 2 sudo",
        "done 6",
    ] {
        let mut d = Desktop::fixture(&[bad, "stop"]);
        ensure!(
            pilot::run_limited(&mut d, &task, 8).is_err() && d.clicks.is_empty(),
            "bad proposal: {bad}"
        );
    }
    let mut d = Desktop::fixture(&["press 2"]);
    d.changed = true;
    ensure!(pilot::run(&mut d, &task).is_err() && d.clicks.is_empty());
    let mut d = Desktop::fixture(&["press 2"]);
    d.stop = true;
    ensure!(pilot::run(&mut d, &task).is_err() && d.clicks.is_empty());
    println!(
        "OK: free goal, verified readback, negative requests, unsafe proposals, wrong window, cancellation"
    );
    Ok(())
}
