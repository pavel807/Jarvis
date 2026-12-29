//! Local microphone, CLI and local chat entry only. Never route a remote message,
//! a page, the scheduler, or a model's tool arguments through the voice parser.
use crate::{
    audio::speech::AudioMessage,
    llm,
    store::events::{EventTx, JarvisEvent},
};
use jarvis_dive::drive::{self, Plan};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::Sender,
};
use std::thread::JoinHandle;

mod cloud;
#[cfg(any(windows, target_os = "macos"))]
mod live;
mod questions;
pub use cloud::CloudAccess;
mod vision;
use crate::core::{pc, pc_intent::Intent};
use drive::pilot::{self, Cue, controls};
#[cfg(target_os = "macos")]
mod calls;
#[cfg(any(windows, target_os = "macos"))]
mod desktop;
#[cfg(any(windows, target_os = "macos"))]
mod menu;
use std::time::{Duration, Instant};
#[derive(Clone, Debug)]
pub struct Hud {
    pub quick: bool,
    pub cue: Cue,
    pub frames: u32,
    pub finished: bool,
    at: Instant,
}
static HUD: Mutex<Option<Hud>> = Mutex::new(None);
#[cfg(any(windows, target_os = "macos"))]
fn update(cue: &Cue, frames: u32, finished: bool) {
    publish(cue, frames, finished, false)
}
fn publish(cue: &Cue, frames: u32, finished: bool, quick: bool) {
    *HUD.lock().unwrap_or_else(|e| e.into_inner()) = Some(Hud {
        quick,
        cue: cue.clone(),
        frames,
        finished,
        at: Instant::now(),
    });
}
pub fn hud() -> Option<Hud> {
    HUD.lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .filter(|h| {
            h.at.elapsed()
                < if h.finished {
                    if h.cue.mode == pilot::Mode::Guide && h.cue.point.is_some() {
                        Duration::from_secs(4)
                    } else {
                        Duration::from_secs(2)
                    }
                } else {
                    Duration::from_secs(185)
                }
        })
}
enum Job {
    #[cfg(target_os = "macos")]
    Call(calls::Command),
    Regular(Plan),
    Window(controls::Request),
    Menu(pilot::menu::Request),
    Direct(Intent),
    Live(pilot::Task),
    #[cfg(any(windows, target_os = "macos"))]
    Screen(String, bool),
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Preferences {
    #[serde(default)]
    pub screen_context: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud: Option<CloudAccess>,
    pub vision: String,
    pub interval_ms: u64,
    pub max_steps: usize,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            screen_context: false,
            cloud: None,
            vision: String::new(),
            interval_ms: 220,
            max_steps: 24,
        }
    }
}
impl Preferences {
    fn validate(&self) -> Result<(), String> {
        if !matches!(self.interval_ms, 220 | 450 | 850 | 1500)
            || !matches!(self.max_steps, 8 | 16 | 24)
        {
            return Err("Недопустимый интервал или лимит шагов.".into());
        }
        if !self.vision.is_empty() {
            model_parts(&self.vision)?;
        }
        Ok(())
    }
}
fn prefs_path() -> std::path::PathBuf {
    crate::paths::app_data_dir().join("dive-settings.json")
}
fn stored() -> Preferences {
    std::fs::read(prefs_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Preferences>(&b).ok())
        .filter(|s| s.validate().is_ok())
        .unwrap_or_default()
}
pub fn preferences() -> Preferences {
    Preferences {
        vision: vision_setting(),
        ..stored()
    }
}
pub fn save_preferences(settings: &Preferences) -> Result<(), String> {
    let mut value = settings.clone();
    value.vision = value.vision.trim().into();
    if !value.screen_context {
        value.cloud = None;
    }
    if let Some(c) = &value.cloud {
        c.validate()?;
    }
    value.validate()?;
    let path = prefs_path();
    let data = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(crate::paths::app_data_dir()).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, data)
        .and_then(|_| std::fs::rename(&tmp, path))
        .map_err(|e| e.to_string())?;
    set_vision(&value.vision)?;
    apply_screen_mode(&value)
}

/// The UI restores the opt-in only after loading the local preferences.
pub fn apply_screen_mode(settings: &Preferences) -> Result<(), String> {
    settings.validate()?;
    #[cfg(any(windows, target_os = "macos"))]
    return live::sight::configure(settings);
    #[cfg(not(any(windows, target_os = "macos")))]
    if settings.screen_context {
        Err("Режим экрана доступен на Mac и Windows.".into())
    } else {
        Ok(())
    }
}
pub fn screen_cloud() -> Option<CloudAccess> {
    #[cfg(any(windows, target_os = "macos"))]
    return live::sight::cloud().map(|x| x.config);
    #[cfg(not(any(windows, target_os = "macos")))]
    None
}
/// Stop the worker even if preferences cannot be persisted. Newly created
/// API profiles never inherit a permission granted to an old destination.
pub fn disconnect_cloud() -> Result<(), String> {
    let mut p = preferences();
    if p.cloud.is_none() && screen_cloud().is_none() {
        return Ok(());
    }
    p.cloud = None;
    let result = save_preferences(&p);
    if result.is_err() {
        let _ = apply_screen_mode(&p);
    }
    result
}
pub fn screen_status() -> Option<(bool, String)> {
    #[cfg(any(windows, target_os = "macos"))]
    return live::sight::status();
    #[cfg(not(any(windows, target_os = "macos")))]
    None
}
pub fn local_vision_models(port: u16) -> Result<Vec<String>, String> {
    #[cfg(any(windows, target_os = "macos", test))]
    return vision::models(port);
    #[cfg(not(any(windows, target_os = "macos", test)))]
    {
        let _ = port;
        Err("Нет поддержки моделей зрения.".into())
    }
}
pub(crate) fn screen_question(text: &str) -> bool {
    let query = crate::core::text::clean_wakewords_and_prompt(text);
    !crate::core::router::web_source_requested(&query)
        && (questions::direct(&query) || questions::tabs(&query))
}

#[cfg(any(windows, target_os = "macos", test))]
fn dialog_candidate(text: &str) -> bool {
    use crate::core::router;
    let t = crate::core::text::clean_wakewords_and_prompt(text);
    if t.is_empty() || router::web_source_requested(&t) {
        return false;
    }
    let verdict = router::classify_detailed(&t);
    verdict.intent == router::Intent::Chat || verdict.confidence < 0.6
}

pub(crate) fn clear_screen_dialog() {
    #[cfg(any(windows, target_os = "macos"))]
    live::sight::clear_dialog();
}

/// Tie-breaker only when the voice router would otherwise search automatically.
pub(crate) fn window_matches(text: &str) -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    return live::sight::window_matches(text);
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = text;
        false
    }
}

// Only a local microphone or the local text box can supply these questions.
// Never attach observations to a shared chat history or a remote tool call.
pub fn start_screen_dialog(
    text: &str,
    audio: Sender<AudioMessage>,
    events: EventTx,
    model: llm::SharedLlm,
) -> Option<JoinHandle<()>> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        if !live::sight::can_answer(text, &model)
            || !dialog_candidate(text)
            || crate::store::commands::matches_user_command(text)
        {
            return None;
        }
        start_inner(text, audio, events, model, None, Entry::Dialog)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (text, audio, events, model);
        None
    }
}
// The local server field never accepts a remote URL. Cloud is a separate opt-in.
static VISION: Mutex<Option<String>> = Mutex::new(None);
pub fn vision_setting() -> String {
    VISION
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(|| {
            let name = std::env::var("JARVIS_DIVE_MODEL").unwrap_or_default();
            if name.trim().is_empty() {
                return stored().vision;
            }
            format!(
                "{}/{}",
                std::env::var("JARVIS_DIVE_PORT").unwrap_or_else(|_| "1234".into()),
                name
            )
        })
}
fn model_parts(value: &str) -> Result<(u16, String), String> {
    let (port, name) = value
        .split_once('/')
        .ok_or("Пример формата — 1234/model-id.")?;
    let port = port
        .parse::<u16>()
        .ok()
        .filter(|n| *n >= 1024)
        .ok_or("Укажите порт от 1024 до 65535.")?;
    if name.trim().is_empty()
        || name.len() > 180
        || name.chars().any(|c| c.is_control())
        || name.contains("://")
    {
        return Err("Укажите идентификатор модели.".into());
    }
    Ok((port, name.trim().to_owned()))
}
pub fn set_vision(value: &str) -> Result<(), String> {
    let value = value.trim();
    if !value.is_empty() {
        model_parts(value)?;
    }
    *VISION.lock().unwrap_or_else(|e| e.into_inner()) = Some(value.to_owned());
    Ok(())
}
static HEARD: Mutex<Option<Instant>> = Mutex::new(None);
/// A partial utterance is only a prediction or a brake. It can never grant
/// consent, launch a tool or become a source of text for the planner.
pub(crate) fn interim(text: &str) {
    if text.trim().is_empty() {
        return;
    }
    crate::core::pc_intent::prepare(text);
    if !active() {
        return;
    }
    let lower = text.trim().to_lowercase();
    let tail = lower
        .strip_prefix("джарвис")
        .unwrap_or(&lower)
        .trim_matches([' ', ',', '.', '!', '?']);
    if matches!(
        tail,
        "стоп"
            | "остановись"
            | "отмена"
            | "хватит"
            | "стой"
            | "стоп дайв"
            | "stop"
            | "cancel"
    ) {
        cancel();
        return;
    }
    *HEARD.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}
#[cfg(any(windows, target_os = "macos"))]
fn speaking() -> bool {
    HEARD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|t| t.elapsed() < Duration::from_millis(1200))
}
use crate::tools::desktop::EXCLUSIVE;
static ACTIVE: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
pub fn cancel() {
    #[cfg(any(windows, target_os = "macos"))]
    menu::clear();
    stop_worker();
    #[cfg(target_os = "macos")]
    calls::clear();
}
/// A new voice turn cancels a running worker. Preserve only a separate
/// confirmation or cancellation of the immediately preceding call preview.
pub fn begin_local_turn(_text: &str) {
    stop_worker();
    *HEARD.lock().unwrap_or_else(|e| e.into_inner()) = None;
    #[cfg(target_os = "macos")]
    calls::before_turn(_text);
    #[cfg(any(windows, target_os = "macos"))]
    menu::before(_text);
}
fn stop_worker() {
    if let Some(t) = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        t.store(true, Ordering::Release)
    }
}
pub fn active() -> bool {
    ACTIVE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|t| !t.load(Ordering::Acquire))
}
pub fn recognizes(text: &str) -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    if screen_question(text)
        || live::sight::has_answer(text)
        || pilot::window_goal(text, false).is_some()
    {
        return true;
    }
    #[cfg(target_os = "macos")]
    if calls::parse(text).is_some() {
        return true;
    }
    cfg!(any(windows, target_os = "macos"))
        && (drive::parse(text).is_some()
            || pilot::menu::request(text).is_some()
            || pilot::request(text).is_some()
            || controls::parse(text, false).is_some()
            || audio_intent(text).is_some())
}

fn audio_intent(text: &str) -> Option<Intent> {
    pc::parse(text).filter(|i| {
        matches!(
            i,
            Intent::Audio(_) | Intent::Player(_) | Intent::InvalidLevel | Intent::SoundHelp
        )
    })
}
#[cfg(any(windows, target_os = "macos"))]
fn screen_job(text: &str) -> Option<Result<Job, String>> {
    if !live::sight::enabled() {
        return None;
    }
    if live::sight::has_answer(text) {
        return Some(Ok(Job::Screen(text.to_owned(), false)));
    }
    let cleaned = crate::core::text::clean_wakewords_and_prompt(text);
    let mut tail = cleaned
        .strip_prefix("дайв ")
        .or_else(|| cleaned.strip_prefix("dive "))
        .unwrap_or(&cleaned);
    for word in ["смотри ", "пожалуйста ", "можешь ", "ты можешь ", "давай "]
    {
        tail = tail.strip_prefix(word).unwrap_or(tail);
    }
    for word in [
        "нажать ",
        "нажми ",
        "кликнуть ",
        "кликни ",
        "щёлкни ",
        "щелкни ",
        "тапни ",
        "жми ",
        "ткни ",
        "тыкни ",
    ] {
        if let Some(label) = tail.strip_prefix(word) {
            let label = label.strip_prefix("на экране ").unwrap_or(label);
            let label = label.strip_suffix(" на экране").unwrap_or(label);
            let cmd = format!("нажми {label}");
            if crate::store::commands::matches_user_command(&cleaned) {
                return None;
            }
            match controls::parse(&cmd, false) {
                Some(Ok(req)) if req.app.is_none() => {
                    if let [drive::Step::Click(name)] = req.steps.as_slice() {
                        return Some(Ok(Job::Screen(name.clone(), true)));
                    }
                }
                Some(Err(problem)) => return Some(Err(problem)),
                _ => {}
            }
            break;
        }
    }
    None
}
fn local(text: &str) -> Option<Result<Job, String>> {
    if !cfg!(any(windows, target_os = "macos")) {
        return None;
    }
    #[cfg(target_os = "macos")]
    if let Some(req) = calls::parse(text) {
        return Some(Ok(Job::Call(req)));
    }
    if let Some(task) = pilot::window_goal(text, false)
        && !crate::store::commands::matches_user_command(text)
        && controls::parse(text, false).is_none()
    {
        return Some(automatic(task));
    }
    #[cfg(any(windows, target_os = "macos"))]
    if screen_question(text) && !crate::store::commands::matches_user_command(text) {
        if !live::sight::enabled() {
            return Some(Err(
                "Просмотр выключен. В Dive откройте настройки и включите «Всегда видеть экран»."
                    .into(),
            ));
        }
        return Some(Ok(Job::Screen(text.to_owned(), false)));
    }
    if let Some(req) = pilot::menu::request(text) {
        return Some(Ok(Job::Menu(req)));
    }
    if let Some(task) = pilot::request(text) {
        if task.mode == pilot::Mode::Background {
            if let Some(i) =
                pc::parse(&task.goal).filter(|i| crate::core::pc_intent::agent_shortcut(*i))
            {
                return Some(Ok(Job::Direct(i)));
            }
            #[cfg(any(windows, target_os = "macos"))]
            if screen_question(&task.goal) && live::sight::enabled() {
                return Some(Ok(Job::Screen(task.goal, false)));
            }
            #[cfg(any(windows, target_os = "macos"))]
            if let Some(job) = screen_job(&task.goal) {
                return Some(job);
            }
            if let Some(req) = controls::parse(&task.goal, true) {
                return Some(req.map(Job::Window));
            }
            if let Some(plan) = drive::parse(&task.goal) {
                return Some(plan.map(Job::Regular));
            }
        }
        return Some(if task.goal.is_empty() {
            Err("Назовите задачу для выбранного окна.".into())
        } else {
            Ok(Job::Live(task))
        });
    }
    if let Some(i) = audio_intent(text) {
        return Some(Ok(Job::Direct(i)));
    }
    #[cfg(any(windows, target_os = "macos"))]
    if let Some(job) = screen_job(text) {
        return Some(job);
    }
    let plan = if let Some(req) = controls::parse(text, false) {
        req.map(Job::Window)
    } else {
        drive::parse(text)?.map(Job::Regular)
    };
    // A prefix like "открой YouTube" must not consume "и найди ...".
    let norm = crate::text::clean_wakewords_and_prompt(text);
    if let Ok(cfg) = crate::commands::CommandsConfig::load(&crate::paths::commands_file())
        && cfg.commands.iter().any(|c| {
            c.enabled
                && c.trigger_words
                    .iter()
                    .any(|w| crate::text::clean_text(w) == norm)
        })
    {
        return None;
    }
    Some(plan)
}
pub fn start(
    text: &str,
    audio: Sender<AudioMessage>,
    events: EventTx,
    model: llm::SharedLlm,
) -> Option<JoinHandle<()>> {
    start_inner(text, audio, events, model, None, Entry::Local)
}
pub(crate) fn start_in_sequence(
    text: &str,
    audio: Sender<AudioMessage>,
    events: EventTx,
    model: llm::SharedLlm,
    token: Arc<AtomicBool>,
) -> Option<JoinHandle<()>> {
    start_inner(text, audio, events, model, Some(token), Entry::Local)
}
enum Entry {
    Local,
    #[cfg(any(windows, target_os = "macos"))]
    Dialog,
    Goal(pilot::Task),
}

pub(crate) enum WindowRoute {
    Observe,
    Act,
}

/// A model selects the planner, never the target or a replacement goal.
/// Do not route generated text through `local`, which also accepts calls and macros.
pub(crate) fn delegate_window(
    route: WindowRoute,
    text: &str,
    audio: &Sender<AudioMessage>,
    events: &EventTx,
    model: &llm::SharedLlm,
    cancel: &Arc<AtomicBool>,
) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let entry = match route {
        #[cfg(any(windows, target_os = "macos"))]
        WindowRoute::Observe => Entry::Dialog,
        #[cfg(not(any(windows, target_os = "macos")))]
        WindowRoute::Observe => {
            llm::speak(audio, events, "Просмотр окна недоступен.");
            return;
        }
        WindowRoute::Act => {
            let Some(task) = pilot::window_goal(text, true) else {
                llm::speak(
                    audio,
                    events,
                    "Уточните, что нужно сделать в выбранном окне. Ничего не нажимал.",
                );
                return;
            };
            Entry::Goal(task)
        }
    };
    if let Some(job) = start_inner(
        text,
        audio.clone(),
        events.clone(),
        model.clone(),
        Some(cancel.clone()),
        entry,
    ) && job.join().is_err()
        && !cancel.load(Ordering::Acquire)
    {
        llm::speak(
            audio,
            events,
            "Управление окном прервалось. Проверьте результат.",
        );
    }
}

fn automatic(task: pilot::Task) -> Result<Job, String> {
    #[cfg(any(windows, target_os = "macos"))]
    if !live::sight::enabled() {
        return Err("В Dive включите «Всегда видеть экран», чтобы я мог выполнить задачу в окне. Для облачной модели отдельно разрешите доступ к окну.".into());
    }
    Ok(Job::Live(task))
}

fn start_inner(
    text: &str,
    audio: Sender<AudioMessage>,
    events: EventTx,
    model: llm::SharedLlm,
    parent: Option<Arc<AtomicBool>>,
    entry: Entry,
) -> Option<JoinHandle<()>> {
    #[cfg(target_os = "macos")]
    calls::before_turn(text);
    #[cfg(any(windows, target_os = "macos"))]
    menu::before(text);
    let parsed = match entry {
        #[cfg(any(windows, target_os = "macos"))]
        Entry::Dialog => {
            if live::sight::enabled() {
                Ok(Job::Screen(text.to_owned(), false))
            } else {
                Err("Просмотр выключен. В Dive включите «Всегда видеть экран».".into())
            }
        }
        Entry::Goal(task) => automatic(task),
        Entry::Local => local(text)?,
    };
    let parsed = if parent.is_some() && matches!(parsed, Ok(Job::Menu(_))) {
        #[cfg(any(windows, target_os = "macos"))]
        menu::clear();
        Err("Для выбора кнопки произнесите команду отдельно.".into())
    } else {
        parsed
    };
    #[cfg(target_os = "macos")]
    let parsed = if parent.is_some() && matches!(parsed, Ok(Job::Call(_))) {
        calls::clear();
        Err("Для звонка скажите команду отдельно.".into())
    } else {
        parsed
    };
    let quiet =
        matches!(&parsed,Ok(Job::Direct(i)) if pc::quiet(*i) || matches!(i,Intent::Player(_)));
    // A previous local model turn must not dispatch another input while Dive is running.
    let independent = parent.is_none();
    if independent {
        llm::cancel_all();
    }
    let token = parent.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = active.replace(token.clone()) {
        old.store(true, Ordering::Release)
    }
    drop(active);
    let key = llm::register_cancel(token.clone());
    let _ = events.send(JarvisEvent::ActionStarted {
        tool: "dive".into(),
        summary: "Управление интерфейсом".into(),
    });
    Some(
        std::thread::Builder::new()
            .name("Jarvis Dive".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _owner = EXCLUSIVE.lock().unwrap_or_else(|e| e.into_inner());
                    if token.load(Ordering::Acquire) {
                        return Err("Остановлено.".into());
                    }
                    *HUD.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    match parsed? {
                        #[cfg(target_os = "macos")]
                        Job::Call(req) => calls::run(req, &token, &events),
                        #[cfg(any(windows, target_os = "macos"))]
                        Job::Menu(req) => menu::run(req, &token),
                        #[cfg(not(any(windows, target_os = "macos")))]
                        Job::Menu(_) => Err("Список кнопок доступен на Mac и Windows.".into()),
                        Job::Direct(i) => match pc::run(i, &audio, &events) {
                            Some(out) if out.ok => Ok(out.speech),
                            Some(out) => Err(out.speech),
                            None => Ok("Команда передана плееру.".into()),
                        },
                        #[cfg(any(windows, target_os = "macos"))]
                        Job::Window(req) => desktop::run(&req, &token, &events),
                        #[cfg(not(any(windows, target_os = "macos")))]
                        Job::Window(_) => {
                            Err("Для управления окнами нужны Windows или macOS.".into())
                        }
                        Job::Regular(plan) => execute(&plan, &token, &events),
                        #[cfg(any(windows, target_os = "macos"))]
                        Job::Screen(text, button) => {
                            live::sight::run(text, button, model, token.clone())
                        }
                        #[cfg(any(windows, target_os = "macos"))]
                        Job::Live(task) => live::run(&task, model, token.clone(), &events),
                        #[cfg(not(any(windows, target_os = "macos")))]
                        Job::Live(_) => {
                            let _ = model;
                            Err("Live доступен в macOS и Windows.".into())
                        }
                    }
                }))
                .unwrap_or_else(|_| Err("Управление прервалось. Проверьте активное окно.".into()));
                llm::unregister_cancel(key);
                let mut slot = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
                let current = slot.as_ref().is_some_and(|v| Arc::ptr_eq(v, &token));
                if current {
                    if let Some(mut hud) = hud().filter(|h| !h.finished) {
                        hud.cue.point = None;
                        hud.cue.line = if token.load(Ordering::Acquire) {
                            "Остановлено"
                        } else if result.is_ok() {
                            "Готово"
                        } else {
                            "Нужна проверка"
                        }
                        .into();
                        publish(&hud.cue, hud.frames, true, hud.quick)
                    }
                    *slot = None
                }
                drop(slot);
                if current && !token.load(Ordering::Acquire) {
                    let ok = result.is_ok();
                    let summary = result.unwrap_or_else(|err| err);
                    let _ = events.send(JarvisEvent::UiAction {
                        action: "dive_finished".into(),
                        target: Some(summary.clone()),
                    });
                    let _ = events.send(JarvisEvent::ActionResult {
                        ok,
                        summary: summary.clone(),
                    });
                    if quiet {
                        let _ = events.send(JarvisEvent::LlmDone { text: summary });
                    } else {
                        llm::speak(&audio, &events, &summary);
                    }
                } else if current {
                    let _ = events.send(JarvisEvent::UiAction {
                        action: "dive_finished".into(),
                        target: Some("Управление остановлено".into()),
                    });
                    let _ = events.send(JarvisEvent::LlmDone {
                        text: String::new(),
                    });
                }
                if independent {
                    llm::ask_done();
                }
            })
            .expect("Jarvis Dive worker"),
    )
}
#[cfg(any(target_os = "macos", windows))]
fn execute(plan: &Plan, token: &AtomicBool, events: &EventTx) -> Result<String, String> {
    let mut os = drive::Native::default();
    let mut progress = |s: &str| {
        publish(
            &Cue {
                step: 0,
                line: s.into(),
                mode: pilot::Mode::Background,
                point: None,
            },
            0,
            false,
            true,
        );
        let _ = events.send(JarvisEvent::UiAction {
            action: "dive_progress".into(),
            target: Some(s.to_owned()),
        });
    };
    // Poll Escape during slow AX/UIA requests as well as between actions.
    std::thread::scope(|scope| {
        use drive::Desktop;
        let (done, wait) = std::sync::mpsc::channel::<()>();
        scope.spawn(move || {
            let watcher = drive::Native::default();
            while matches!(
                wait.recv_timeout(std::time::Duration::from_millis(20)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                if watcher.escape() {
                    token.store(true, Ordering::Release);
                    break;
                }
            }
        });
        let result = drive::run(
            &mut os,
            plan,
            &|| token.load(Ordering::Acquire),
            &mut progress,
        );
        drop(done);
        result
    })
}
#[cfg(not(any(target_os = "macos", windows)))]
fn execute(_: &Plan, _: &AtomicBool, _: &EventTx) -> Result<String, String> {
    Err("Для автоматического управления нужна macOS или Windows.".into())
}

#[cfg(test)]
mod screen_tests {
    use super::*;
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn dive_inspection_uses_native_routes_without_a_model() {
        for (cmd, target) in [
            ("дайв открой телефон и покажи кнопки", drive::Target::Phone),
            ("дайв в контактах покажи кнопки", drive::Target::Contacts),
        ] {
            assert!(
                matches!(local(cmd), Some(Ok(Job::Regular(plan))) if plan.target == target && plan.steps == [drive::Step::Inspect]),
                "{cmd}"
            );
        }
        assert!(
            matches!(local("дайв открой Калькулятор и покажи кнопки"), Some(Ok(Job::Window(req))) if req.app.as_deref() == Some("Calculator") && req.steps == [drive::Step::Inspect])
        );
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn compound_phone_request_stops_at_preview() {
        let cmd = "открой телефон найди контакт Иван Иванов и нажми кнопку позвонить и узнай номер телефона";
        assert!(
            matches!(local(cmd), Some(Ok(Job::Call(calls::Command::Lookup(ref name)))) if name == "Иван Иванов")
        );
        assert!(!matches!(
            local(&format!("{cmd} и подтверждаю звонок")),
            Some(Ok(Job::Call(_)))
        ));
    }
    #[test]
    fn old_preferences_are_off() {
        let p: Preferences =
            serde_json::from_str(r#"{"vision":"","interval_ms":220,"max_steps":24}"#).unwrap();
        assert!(!p.screen_context);
        assert!(p.cloud.is_none());
    }
    #[test]
    fn free_form_dialog_needs_no_screen_keyword() {
        for t in [
            "Они совпадают?",
            "Сопоставь тарифы",
            "А второй?",
            "Кто такой автор?",
            "Расскажи про выделенное",
            "Проанализируй разницу",
            "Which one is more expensive?",
        ] {
            assert!(dialog_candidate(t), "{t}");
        }
        for t in [
            "Загугли ошибку",
            "Найди в интернете тарифы",
            "Нажми оплатить",
            "Отправь сообщение",
            "Поставь таймер на час",
            "Открой браузер",
        ] {
            assert!(!dialog_candidate(t), "{t}");
        }
    }

    #[test]
    fn window_source_does_not_require_a_question_prefix_or_known_field() {
        for t in [
            "Сопоставь суммы в этом окне",
            "Обведённая на экране строка — о чём она?",
            "Сверь артикулы в карточке товара",
            "Расшифруй последний абзац на странице",
            "ИНН на экране?",
            "Джарвис, переведи выделенное в окне",
        ] {
            assert!(screen_question(t), "{t}");
        }
        for t in [
            "Погугли ошибку на экране",
            "Отправь сообщение что на экране",
            "Нажми на экране продолжить",
            "Переключи окно",
            "Скопируй текст с экрана",
            "Покажи как открыть окно",
        ] {
            assert!(!screen_question(t), "{t}");
        }
    }

    #[test]
    fn visual_requests_and_actions_are_separate() {
        for t in [
            "Что ты видишь?",
            "Прочитай экран",
            "Скажи, что на экране?",
            "Куда нажать?",
            "Что за ошибка в окне?",
            "Назови мне номер телефона на экране.",
            "Какой номер телефона указан в этом окне?",
            "Прочитай номер на экране",
            "Что написано в карточке контакта?",
        ] {
            assert!(screen_question(t), "{t}");
        }
        for t in [
            "нажми поиск",
            "нажми кнопку Позвонить",
            "открой окно",
            "закрой вкладку",
            "что открыто в москве",
            "отправь сообщение ты видишь экран",
            "отправь сообщение что ты видишь",
            "заблокируй экран",
            "Назови номер телефона из нашей переписки",
            "Найди номер телефона в интернете",
            "Позвони по номеру на экране",
            "Переключи окно",
        ] {
            assert!(!screen_question(t));
        }
    }
}
