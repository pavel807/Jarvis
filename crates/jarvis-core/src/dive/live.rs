//! Lifetime of a local Live task. A single foreground selection is converted
//! to a retained background window. Fresh observations replace the last frame.
use super::*;
#[path = "sight.rs"]
pub(crate) mod sight;
use drive::pilot::{self, Action, Cue, Environment, Rect, Task, View};
use drive::{Bound, Desktop, Native};
use std::sync::mpsc;
use std::time::{Duration, Instant};
#[cfg(target_os = "macos")]
#[path = "apple.rs"]
mod capture;
#[cfg(windows)]
#[path = "microsoft.rs"]
mod capture;

#[derive(Clone, Copy)]
struct Target {
    pid: u32,
    #[cfg(windows)]
    id: usize,
    rect: Rect,
}
impl Target {
    fn size(&self) -> (u32, u32) {
        let scale = 1280. / self.rect.width.max(self.rect.height).max(1280) as f32;
        (
            ((self.rect.width as f32 * scale) as u32).max(1),
            ((self.rect.height as f32 * scale) as u32).max(1),
        )
    }
}
#[derive(Default, PartialEq, Eq)]
struct Frame {
    data: Vec<u8>,
    width: u32,
    height: u32,
    words: Vec<String>,
}

#[derive(Clone)]
enum Model {
    Cloud(cloud::Access),
    Local(llm::SharedLlm),
    Vision(String, u16),
}
impl Model {
    fn settings(local: llm::SharedLlm) -> Result<Self, String> {
        if let Some(access) = sight::cloud() {
            access.config.validate()?;
            return Ok(Self::Cloud(access));
        }
        let setting = vision_setting();
        if !setting.is_empty() {
            let (port, id) = model_parts(&setting)?;
            return Ok(Self::Vision(id, port));
        }
        if cfg!(windows) {
            return Err("Для Live в Windows укажите локальную модель с изображениями в разделе «Модель» панели Dive.".into());
        }
        match llm::active_backend(&local){
 Some(info) if info.backend=="api"=>return Err("Разрешите «Облачная модель» в Dive или выберите локальную модель зрения.".into()),
 None=>return Err("Локальная модель ещё не загрузилась. Дождитесь готовности или укажите модель зрения в Dive.".into()),
 _=>{}
 }
        Ok(Self::Local(local))
    }
    fn ask(
        &self,
        context: String,
        frame: Arc<Frame>,
        cancel: &AtomicBool,
    ) -> Result<String, String> {
        if cancel.load(Ordering::Acquire) {
            return Err("Остановлено.".into());
        }
        match self {
            Self::Cloud(access) => {
                let png = if access.config.text_only {
                    None
                } else {
                    Some(vision::encode(&frame.data, frame.width, frame.height)?)
                };
                access.request(pilot::SYSTEM, &context, png, cloud::Purpose::Action, cancel)
            }
            Self::Local(shared) => {
                llm::dive_local(shared, pilot::SYSTEM, &context, cancel).map_err(|e| e.to_string())
            }
            Self::Vision(id, port) => {
                let encoded = super::vision::encode(&frame.data, frame.width, frame.height)?;
                super::vision::ask(*port, id, pilot::SYSTEM, &context, encoded)
            }
        }
    }
}
struct Session {
    bound: Bound,
    token: Arc<AtomicBool>,
    events: EventTx,
    model: Model,
    started: Instant,
    selected: Option<u32>,
    frame: Arc<Frame>,
    frames: u32,
    observed_at: Instant,
    last_view: Option<(drive::Screen, Rect)>,
    duplicate: bool,
    interval: Duration,
    last: Cue,
    origin: Option<String>,
}
impl Session {
    fn refresh(&mut self, cue: Cue) {
        let step = cue.step;
        let line = cue.line.clone();
        if self.last.line != line || self.last.step != step {
            let _ = self.events.send(JarvisEvent::UiAction {
                action: "dive_progress".into(),
                target: Some(format!("{step} · {line}")),
            });
        }
        self.last = cue;
        update(&self.last, self.frames, false);
    }
}
impl Environment for Session {
    fn observe(&mut self) -> Result<View, String> {
        if self.stopped() {
            return Err("Управление остановлено.".into());
        }
        let (screen, rect) = self.bound.observe()?;
        drive::pilot::check_page(&screen, &mut self.origin)?;
        let target = Target {
            pid: screen.window.pid,
            #[cfg(windows)]
            id: screen.window.id,
            rect,
        };
        let text_mode = matches!(&self.model,Model::Cloud(a) if a.config.text_only);
        let pixels = matches!(self.model, Model::Vision(..))
            || matches!(&self.model,Model::Cloud(a) if !a.config.text_only);
        let image = if text_mode {
            Frame::default()
        } else {
            capture::capture(target, &mut self.selected, pixels)?
        };
        if matches!(self.model, Model::Cloud(_)) {
            let (check, bounds) = self.bound.observe()?;
            if check.window != screen.window
                || bounds != rect
                || check.title != screen.title
                || check.url != screen.url
            {
                return Err("Окно изменилось во время чтения. Шаг отменён.".into());
            }
            pilot::check_page(&check, &mut self.origin)?;
        }
        if self.stopped() {
            return Err("Управление остановлено.".into());
        }
        self.duplicate = self
            .last_view
            .as_ref()
            .is_some_and(|(s, r)| *r == rect && *s == screen)
            && self.frame.as_ref() == &image;
        if !self.duplicate {
            self.last_view = Some((screen.clone(), rect));
            self.frame = Arc::new(image);
            self.frames += 1;
            self.observed_at = Instant::now();
            update(&self.last, self.frames, false);
        }
        Ok(View {
            screen,
            rect,
            words: self.frame.words.clone(),
        })
    }
    fn frame_revision(&self) -> u64 {
        u64::from(self.frames)
    }
    fn same_frame(&self) -> bool {
        self.duplicate
    }
    fn observation_age_ms(&self) -> u128 {
        self.observed_at.elapsed().as_millis()
    }
    fn interaction(&mut self) -> Result<(), String> {
        if !super::speaking() && !drive::recent_input(450) {
            return Ok(());
        }
        let mut cue = self.last.clone();
        cue.line = "Пауза · жду завершения ручного ввода".into();
        cue.point = None;
        self.refresh(cue);
        let start = Instant::now();
        while super::speaking() || drive::recent_input(900) {
            if self.stopped() || start.elapsed() >= Duration::from_secs(12) {
                return Err("Управление передано вам.".into());
            }
            self.pause(40);
        }
        Ok(())
    }
    fn apply(&mut self, v: &View, a: &Action) -> Result<(), String> {
        if self.stopped() {
            return Err("Остановлено.".into());
        }
        if super::speaking() || drive::recent_input(350) {
            return Err("Возобновился ручной ввод. Шаг пропущен.".into());
        }
        self.bound.apply_checked(&v.screen, a, || {
            self.stopped() || super::speaking() || drive::recent_input(350)
        })
    }
    fn decide(&mut self, context: String) -> Result<String, String> {
        let (tx, rx) = mpsc::sync_channel(1);
        let model = self.model.clone();
        let token = self.token.clone();
        let frame = self.frame.clone();
        std::thread::Builder::new()
            .name("Jarvis Planner".into())
            .spawn(move || {
                let result = model.ask(context, frame, &token);
                let _ = tx.send(result);
            })
            .map_err(|e| e.to_string())?;
        // No backlog of frames, no concurrent generations. Apple Vision keeps
        // recognizing the selected window while inference is in progress.
        let start = Instant::now();
        let mut poll = start;
        let interval = self.interval;
        loop {
            if self.stopped() || start.elapsed() > Duration::from_secs(120) {
                self.token.store(true, Ordering::Release);
                return Err("Модель не ответила или запрос отменён.".into());
            }
            let remain = interval.saturating_sub(poll.elapsed());
            match rx.recv_timeout(remain.min(Duration::from_millis(40))) {
                Ok(v) => return v,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("Планировщик прервался.".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if poll.elapsed() >= interval {
                self.observe()?;
                poll = Instant::now()
            }
        }
    }
    fn stopped(&self) -> bool {
        self.token.load(Ordering::Acquire)
            || matches!(&self.model,Model::Cloud(a) if !a.active())
            || self.started.elapsed() >= Duration::from_secs(180)
            || Native::default().escape()
    }
    fn pause(&mut self, ms: u64) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) && !self.stopped() {
            std::thread::sleep(Duration::from_millis(20))
        }
    }
    fn cue(&mut self, cue: Cue) {
        self.refresh(cue)
    }
}
pub(super) fn run(
    task: &Task,
    local: llm::SharedLlm,
    token: Arc<AtomicBool>,
    events: &EventTx,
) -> Result<String, String> {
    let model = Model::settings(local)?;
    let mut cue = Cue {
        step: 0,
        line: "Выбор окна".into(),
        mode: task.mode,
        point: None,
    };
    #[cfg(target_os = "macos")]
    crate::permissions::macos::require_screen_accessibility().map_err(|e| e.to_string())?;
    let app = pilot::named_application(task)?;
    let expected = if app.is_none()
        && let Some(target) = pilot::opening(task)?
    {
        cue.line = "Открываю указанное окно".into();
        update(&cue, 0, false);
        Some(pilot::open_window(
            &mut Native::default(),
            &target,
            &|| token.load(Ordering::Acquire),
        )?)
    } else {
        None
    };
    let mut selection = if let Some(name) = app.as_deref() {
        let os = Native::default();
        Ok(super::desktop::select(
            Some(name),
            &|| token.load(Ordering::Acquire) || os.escape(),
            |line| {
                update(
                    &Cue {
                        line,
                        step: 0,
                        mode: task.mode,
                        point: None,
                    },
                    0,
                    false,
                );
            },
        )?)
    } else {
        Bound::select()
    };
    if selection.is_err() && expected.is_none() {
        'choose: for i in (1..=4).rev() {
            cue.line = format!("Выберите окно · {i} с");
            update(&cue, 0, false);
            let _ = events.send(JarvisEvent::UiAction {
                action: "dive_progress".into(),
                target: Some(cue.line.clone()),
            });
            for tick in 0..20 {
                if token.load(Ordering::Acquire) || Native::default().escape() {
                    return Err("Отменено.".into());
                }
                std::thread::sleep(Duration::from_millis(50));
                if tick % 2 == 1 {
                    selection = Bound::select();
                    if selection.is_ok() {
                        break 'choose;
                    }
                }
            }
        }
    }
    let mut bound = selection?;
    let mut initial_origin = None;
    if let Some(expected) = expected {
        let (actual, _) = bound.observe()?;
        pilot::verify_selection(&expected, &actual)?;
        pilot::check_page(&actual, &mut initial_origin)?;
    }
    cue.line = "Читаю выбранное окно".into();
    update(&cue, 0, false);
    let mut env = Session {
        bound,
        token: token.clone(),
        events: events.clone(),
        model,
        started: Instant::now(),
        selected: None,
        frame: Arc::default(),
        frames: 0,
        observed_at: Instant::now(),
        last_view: None,
        duplicate: false,
        interval: Duration::from_millis(preferences().interval_ms),
        last: cue,
        origin: initial_origin,
    };
    let (done, wait) = mpsc::channel::<()>();
    // The watcher reads Escape only. It never captures typed characters.
    std::thread::Builder::new()
        .name("Jarvis Escape".into())
        .spawn(move || {
            let watcher = Native::default();
            while matches!(
                wait.recv_timeout(Duration::from_millis(20)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                if watcher.escape() {
                    token.store(true, Ordering::Release);
                    break;
                }
            }
        })
        .map_err(|e| format!("Не удалось запустить обработчик Esc: {e}"))?;
    let r = pilot::run_limited(&mut env, task, preferences().max_steps);
    drop(done);
    r
}

#[cfg(target_os = "macos")]
pub(super) fn phone_frame(win: &drive::Window, rect: Rect) -> Result<drive::phone::Pixels, String> {
    if win.app != drive::App::Phone {
        return Err("Выберите «Телефон».".into());
    }
    let frame = capture::capture(Target { pid: win.pid, rect }, &mut None, true).map_err(|e| {
        format!("Не вижу значки в «Телефоне». Разрешите запись экрана для Jarvis. {e}")
    })?;
    Ok(drive::phone::Pixels {
        rgb: frame.data,
        width: frame.width,
        height: frame.height,
    })
}
