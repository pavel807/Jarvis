//! First launch and the reusable Mac permission panel. All native requests
//! come from Jarvis, not from a terminal or a helper app.
use super::*;
#[path = "access/flow.rs"]
mod flow;
use flow::{Kind, Mode as Job, STEPS, Status};
use jarvis_core::permissions::macos as os;
use std::{
    path::PathBuf,
    process::Command,
    sync::{
        Arc,
        atomic::AtomicBool,
        mpsc::{self, Receiver},
    },
};

enum Event {
    Checking(Kind),
    Observed(Kind, Status),
    Done,
}

fn observe(k: Kind, ask: bool) -> Status {
    let result = match k {
        Kind::Microphone => os::microphone(ask),
        Kind::Events => os::automation(ask),
        Kind::Control => os::accessibility(ask),
        Kind::Screen => os::screen(ask),
        Kind::Sound => {
            if !ask {
                return Status::Unknown;
            }
            return if jarvis_island::check_audio_tap() {
                Status::TapOpened
            } else {
                Status::Unavailable
            };
        }
    };
    match result {
        os::State::Allowed => Status::Allowed,
        os::State::Missing => Status::Needed,
        os::State::Denied => Status::Blocked,
        os::State::Unavailable => Status::Unavailable,
    }
}

fn sequence(job: Job, send: mpsc::Sender<Event>, stop: Arc<AtomicBool>) {
    let cancelled = || stop.load(Ordering::Acquire);
    for kind in STEPS {
        if cancelled() {
            return;
        }
        if matches!(job, Job::One(k) if k!=kind) || (kind == Kind::Sound && job == Job::Scan) {
            continue;
        }
        let mut state = observe(kind, false);
        if flow::should_ask(job, kind, state) {
            if cancelled() || send.send(Event::Checking(kind)).is_err() {
                return;
            }
            state = observe(kind, true);
            // AVFoundation and AX return before the user answers. Wait for
            // the microphone before proceeding. AX is deliberately last.
            if kind == Kind::Microphone && state == Status::Needed {
                // Do not stall the rest of setup if the OS suppresses a dialog.
                for _ in 0..200 {
                    if state != Status::Needed || cancelled() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(220));
                    state = observe(kind, false);
                }
            }
            if kind == Kind::Screen && state == Status::Needed {
                for _ in 0..15 {
                    if cancelled() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(250));
                    state = observe(kind, false);
                    if state == Status::Allowed {
                        break;
                    }
                }
            }
            if job == Job::All && kind != Kind::Control {
                for _ in 0..if kind == Kind::Sound { 15 } else { 5 } {
                    if cancelled() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(120))
                }
            }
        }
        if send.send(Event::Observed(kind, state)).is_err() {
            return;
        }
    }
    let _ = send.send(Event::Done);
}
fn bundle() -> Option<PathBuf> {
    flow::bundled(&std::env::current_exe().ok()?)
}
fn marker() -> PathBuf {
    jarvis_core::paths::app_data_dir().join("permissions-setup-v1")
}
fn remember() {
    if bundle().is_some() {
        let path = marker();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, b"shown\n");
    }
}
pub(super) struct Setup {
    auto: bool,
    states: [Status; 5],
    asked: [bool; 5],
    current: Option<Kind>,
    work: Option<(Job, Receiver<Event>, Arc<AtomicBool>)>,
    last: Instant,
    notice: Option<String>,
}
impl Setup {
    pub(super) fn pending_start(&self) -> bool {
        self.auto
    }
    pub(super) fn refresh(&mut self) {
        self.begin(Job::Scan)
    }
    pub(super) fn new() -> Self {
        let first = std::env::args_os().nth(1);
        let auto = flow::auto_setup(
            bundle().is_some(),
            marker().exists(),
            first.as_deref() == Some(std::ffi::OsStr::new("--setup-permissions")),
            first.as_deref() == Some(std::ffi::OsStr::new("--dive")),
        );
        Self {
            auto,
            states: [Status::Unknown; 5],
            asked: [false; 5],
            current: None,
            work: None,
            last: Instant::now() - Duration::from_secs(5),
            notice: None,
        }
    }
    fn interactive(&self) -> bool {
        self.work.as_ref().is_some_and(|(m, ..)| *m != Job::Scan)
    }
    fn cancel(&mut self) {
        if let Some((_, _, stop)) = self.work.take() {
            stop.store(true, Ordering::Release)
        }
        self.current = None;
        self.last = Instant::now();
    }
    fn begin(&mut self, job: Job) {
        if self.interactive() {
            return;
        }
        self.cancel();
        if job != Job::Scan {
            self.notice = None;
        }
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        match std::thread::Builder::new()
            .name("Jarvis Access".into())
            .spawn(move || sequence(job, tx, flag))
        {
            Ok(_) => {
                self.work = Some((job, rx, stop));
            }
            Err(_) => {
                self.notice = Some("Не удалось запустить проверку. Повторите попытку.".into())
            }
        }
    }
    fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some((job, rx, _)) = &self.work {
            match rx.try_recv() {
                Ok(Event::Checking(k)) => {
                    self.current = Some(k);
                    self.asked[k.index()] = true;
                    changed = true
                }
                Ok(Event::Observed(k, state)) => {
                    if self.current == Some(k) {
                        self.current = None;
                        changed = true
                    }
                    if self.states[k.index()] != state {
                        self.states[k.index()] = state;
                        changed = true;
                    }
                }
                Ok(Event::Done) => {
                    if *job == Job::All {
                        remember()
                    }
                    changed |= *job != Job::Scan;
                    self.cancel();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.notice = Some("Системная проверка прервалась. Попробуйте ещё раз.".into());
                    self.cancel();
                    changed = true
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        changed
    }
    fn settings(&mut self, k: Kind) {
        let uri = format!(
            "x-apple.systempreferences:com.apple.preference.security?Privacy_{}",
            k.pane()
        );
        let opened = Command::new("/usr/bin/open").arg(uri).spawn().is_ok();
        self.notice=Some(if opened{
            match k{
                Kind::Events=>"В разделе «Автоматизация» раскройте Jarvis и включите System Events.",
                Kind::Screen|Kind::Sound=>"Включите Jarvis в открытом разделе. Если macOS предложит перезапуск, согласитесь.",
                _=>"Включите переключатель Jarvis и вернитесь сюда. Статус обновится автоматически.",
            }
        }else{"Откройте настройки конфиденциальности macOS и выберите Jarvis."}.into());
    }
    fn row_action(&mut self, k: Kind) {
        let status = self.states[k.index()];
        if status == Status::Blocked
            || (self.asked[k.index()]
                && status != Status::Allowed
                && !(k == Kind::Events && status == Status::Unavailable))
        {
            self.settings(k)
        } else {
            self.begin(Job::One(k))
        }
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        self.cancel()
    }
}

impl JarvisView {
    pub(super) fn access_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome {
            return;
        }
        if self.access.auto {
            self.access.auto = false;
            self.reveal(Screen::Integrations, window, cx);
            self.access.begin(Job::All);
        }
        if self.screen != Screen::Integrations {
            if self.access.interactive() {
                remember();
                self.access.cancel();
            }
            return;
        }
        if self.access.poll() {
            cx.notify()
        }
        if self.access.work.is_none() && self.access.last.elapsed() >= Duration::from_millis(1800) {
            self.access.begin(Job::Scan)
        }
    }
    pub(super) fn access_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = crate::theme::palette();
        let active = self.access.interactive();
        let mut panel=card(p).gap_3()
           .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child("JARVIS   /   ДОСТУП"))
           .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).text_color(p.text)
              .child(if active{"Настраиваем доступ"}else{"Разрешения macOS"}))
           .child(div().text_sm().text_color(p.text_muted).whitespace_normal().child(
             if active{"Подтвердите запросы macOS по очереди. Любой из них можно отклонить."}
             else{"«Запросить» покажет запрос macOS, а «Включить» откроет нужный раздел настроек."}));
        let ready = self
            .access
            .states
            .iter()
            .filter(|s| matches!(s, Status::Allowed | Status::TapOpened))
            .count();
        panel = panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_soft)
                            .child(format!("Готово {ready} из 5")),
                    )
                    .child(
                        div().h(px(4.)).rounded_full().bg(p.surface_inset).child(
                            div()
                                .rounded_full()
                                .h_full()
                                .bg(p.energy)
                                .w(gpui::relative(ready as f32 / 5.)),
                        ),
                    ),
            )
            .when(!active, |p| {
                p.child(
                    Button::new("access-pick-model")
                        .compact()
                        .label("Выбрать провайдера и модель")
                        .on_click(cx.listener(|v, _, w, cx| v.reveal(Screen::Settings, w, cx))),
                )
            });
        for k in STEPS {
            let state = self.access.states[k.index()];
            let waiting = self.access.current == Some(k);
            let ok = matches!(state, Status::Allowed | Status::TapOpened);
            let requested = self.access.asked[k.index()];
            let label = if waiting {
                "Ожидание…"
            } else {
                match state {
                    Status::Allowed => "Разрешено",
                    Status::TapOpened => {
                        if active {
                            "Поток создан"
                        } else {
                            "Настройки"
                        }
                    }
                    Status::Blocked => "Включить",
                    Status::Unavailable if k == Kind::Events => "Повторить",
                    _ if requested => "Включить",
                    _ if active => "В очереди",
                    _ => "Запросить",
                }
            };
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .rounded_xl()
                .p_2()
                .bg(p.surface_inset)
                .child(glyph(
                    if ok {
                        "icons/shield-check.svg"
                    } else {
                        "icons/shield-alert.svg"
                    },
                    if ok { p.accent } else { p.ember },
                    17.,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_normal()
                                .text_color(p.text)
                                .child(k.title()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .whitespace_normal()
                                .child(if state == Status::TapOpened {
                                    "Поток создан. Если в острове тишина, проверьте доступ."
                                } else {
                                    k.detail()
                                }),
                        ),
                );
            if state == Status::Allowed || active {
                row = row.child(
                    div()
                        .text_xs()
                        .text_color(if ok || waiting {
                            p.accent
                        } else {
                            p.text_muted
                        })
                        .child(label),
                );
            } else {
                row = row.child(
                    Button::new(format!("access-{}", k.index()))
                        .compact()
                        .label(label)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.access.row_action(k);
                            cx.notify()
                        })),
                );
            }
            panel = panel.child(row);
        }
        let mut actions = div().flex().gap_2().flex_wrap();
        if active {
            actions = actions.child(Button::new("defer-access").label("Позже").on_click(
                cx.listener(|v, _, _, cx| {
                    v.access.cancel();
                    remember();
                    v.screen = Screen::Overview;
                    cx.notify()
                }),
            ));
        } else {
            actions = actions.child(
                Button::new("setup-all")
                    .primary()
                    .label("Настроить доступ")
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.access.begin(Job::All);
                        cx.notify()
                    })),
            );
            if let Some(path) = bundle() {
                actions=actions.child(Button::new("show-bundle").label("Показать Jarvis")
                  .on_click(cx.listener(move|v,_,_,cx|{
                      let revealed=Command::new("/usr/bin/open").arg("-R").arg(&path).spawn().is_ok();
                      v.access.notice=Some(if revealed{"Если Jarvis нет в списке, перетащите выделенный Jarvis.app из Finder в нужный раздел доступа.".into()}else{format!("Путь к Jarvis — {}", path.display())});
                      cx.notify();
                  })));
            }
        }
        if let Some(text) = &self.access.notice {
            panel = panel.child(
                div()
                    .text_sm()
                    .whitespace_normal()
                    .text_color(p.ember)
                    .child(text.clone()),
            );
        }
        panel.child(actions)
          .child(div().text_xs().text_color(p.text_muted).whitespace_normal().child("Для проверки звука Jarvis ненадолго открывает поток без сохранения. При первом управлении другим приложением macOS может спросить разрешение ещё раз."))
    }
}
