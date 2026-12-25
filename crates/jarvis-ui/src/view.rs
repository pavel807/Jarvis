//! Main Jarvis desktop view.
//!
//! Presentation is kept here; all engine operations are delegated to
//! `backend`, which in turn uses the public `jarvis-core` API.

use crate::activity::{self, ActivityEntry};
use crate::backend::{
    self, Backend, ModelCardDto, PluginDto, SettingsDto, StatusDto, TaskDto, TimerDto, ToastKind,
    UiMessage,
};
use crate::downloads::{Downloads, State as Transfer};
use crate::layout;
use crate::ptt;
use crate::theme::Palette;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use jarvis_core::events::JarvisEvent;
use jarvis_island::{
    bridge::{Action as IslandAction, Link, Mode, PanelRequest, Signal, Transport},
    orbit::{Drive, Frame},
    reactor,
    sound::Change,
};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sheet {
    Text,
    History,
    Launcher,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Overview,
    Models,
    Tasks,
    Activity,
    Integrations,
    Settings,
    Dive,
}

impl Screen {
    fn title(self) -> &'static str {
        match self {
            Self::Overview => "Голосовой центр",
            Self::Models => "Модели",
            Self::Tasks => "Задачи и таймеры",
            Self::Activity => "Журнал",
            Self::Integrations => "Интеграции",
            Self::Settings => "Настройки",
            Self::Dive => "Компьютерное управление",
        }
    }
}

#[derive(Clone)]
struct ChatLine {
    role: ChatRole,
    text: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChatRole {
    User,
    Assistant,
    System,
}

struct PendingChoice {
    id: u64,
    prompt: String,
    options: Vec<(usize, String)>,
}

#[cfg(feature = "dive")]
#[path = "dive.rs"]
mod dive;

#[cfg(target_os = "macos")]
#[path = "access.rs"]
mod access;

pub struct JarvisView {
    #[cfg(target_os = "macos")]
    access: access::Setup,
    #[cfg(feature = "dive")]
    dive: dive::Panel,
    link: Link,
    frame: Frame,
    drive: Drive,
    intro: Instant,
    welcome: bool,
    last_mic: Instant,
    last_tts: Instant,
    stopwatch: Option<Instant>,
    elapsed: Duration,
    backend: Backend,
    screen: Screen,
    sheet: Option<Sheet>,
    pill_mode: bool,
    dark_mode: bool,
    #[cfg(debug_assertions)]
    debug_overlay: bool,
    last_user_caption: Option<(String, Instant)>,
    last_assistant_caption: Option<(String, Instant)>,
    was_speaking: bool,
    wake_pulse_until: Option<Instant>,
    orb_press_started: Option<Instant>,
    orb_hover: bool,
    orb_long_press_triggered: bool,
    status: StatusDto,
    settings: SettingsDto,
    models: Vec<ModelCardDto>,
    downloads: Downloads,
    activity: Vec<ActivityEntry>,
    tasks: Vec<TaskDto>,
    timers: Vec<TimerDto>,
    schedules: Vec<backend::ScheduleDto>,
    plugins: Vec<PluginDto>,
    #[cfg(not(target_os = "macos"))]
    permissions: Vec<backend::PermissionDto>,
    telegram_chats: Vec<backend::TelegramChatDto>,
    chat: Vec<ChatLine>,
    streaming_text: String,
    partial_transcript: String,
    pending_choice: Option<PendingChoice>,
    toast: Option<(ToastKind, String)>,
    ptt_active: bool,
    opening: bool,
    abandon_open: bool,
    voice_processing: bool,
    tick: u64,
    mic_level: f32,
    tts_level: f32,
    visual_mic_level: f32,
    visual_tts_level: f32,
    volume_drag: Option<u8>,
    normal_window_width: f32,
    normal_window_height: f32,
    composer: Entity<InputState>,
    task_input: Entity<InputState>,
    timer_input: Entity<InputState>,
    timer_label_input: Entity<InputState>,
    schedule_prompt_input: Entity<InputState>,
    schedule_time_input: Entity<InputState>,
    assistant_input: Entity<InputState>,
    wake_input: Entity<InputState>,
    local_model_input: Entity<InputState>,
    cloud_model_input: Entity<InputState>,
    provider: String,
    cloud_preset_input: Entity<InputState>,
    cloud_url_input: Entity<InputState>,
    cloud_key_input: Entity<InputState>,
    cloud_scope_input: Entity<InputState>,
    cloud_folder_input: Entity<InputState>,
    cloud_models: Vec<String>,
    cloud_models_seq: u64,
    cloud_models_loading: bool,
    _subscriptions: Vec<Subscription>,
}

impl JarvisView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, pill_mode: bool, link: Link) -> Self {
        let backend = Backend::init();
        let status = backend.status();
        let settings = backend.settings_dto();

        let composer = cx.new(|cx| InputState::new(window, cx).placeholder("Напишите команду…"));
        let task_input = cx.new(|cx| InputState::new(window, cx).placeholder("Новая задача"));
        let timer_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("60")
                .default_value("60")
        });
        let timer_label_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Название таймера")
                .default_value("Таймер")
        });
        let schedule_prompt_input = cx
            .new(|cx| InputState::new(window, cx).placeholder("Что нужно выполнить по расписанию"));
        let schedule_time_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("09:00")
                .default_value("09:00")
        });
        let assistant_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Имя ассистента")
                .default_value(settings.assistant_name.clone())
        });
        let wake_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Слово активации")
                .default_value(settings.wake_word.clone())
        });
        let local_model_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Имя локальной модели")
                .default_value(settings.llm_local_model.clone())
        });
        let cloud_model_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("ID облачной модели")
                .default_value(settings.llm_cloud_model.clone())
        });
        let cloud_preset_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("yandex / openai / gigachat")
                .default_value(settings.llm_preset.clone())
        });
        let cloud_url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://provider.example/v1")
                .default_value(settings.llm_base_url.clone())
        });
        let cloud_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("API key")
                .default_value(settings.llm_api_key.clone())
                .masked(true)
        });
        let cloud_scope_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("PERS / B2B / CORP")
                .default_value(settings.llm_scope.clone())
        });
        let cloud_folder_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Folder ID для Yandex GPT")
                .default_value(settings.llm_folder_id.clone())
        });

        let input_subscription =
            cx.subscribe_in(&composer, window, |view, state, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let prompt = state.read(cx).value().trim().to_string();
                    if !prompt.is_empty() {
                        ptt::invalidate(&view.backend.ptt);
                        view.voice_processing = true;
                        backend::send_chat(&view.backend, &prompt);
                        view.chat.push(ChatLine {
                            role: ChatRole::User,
                            text: prompt.clone(),
                        });
                        view.last_user_caption = Some((prompt, Instant::now()));
                        view.last_assistant_caption = None;
                        view.sheet = None;
                        view.screen = Screen::Overview;
                        state.update(cx, |input, cx| input.set_value("", window, cx));
                        cx.notify();
                    }
                }
            });
        let debug_subscription = cx.observe_keystrokes(|view, event, _window, cx| {
            let modifiers = event.keystroke.modifiers;
            let key = event.keystroke.key.to_ascii_lowercase();
            if key == "escape" {
                jarvis_core::dive::cancel();
                #[cfg(feature = "dive")]
                if view.screen == Screen::Dive {
                    view.dive.stop();
                }
                view.sheet = None;
                cx.notify();
            }
            if key == "d" && modifiers.platform && modifiers.shift {
                #[cfg(debug_assertions)]
                {
                    view.debug_overlay = !view.debug_overlay;
                    cx.notify();
                }
            }
            if key == "k" && modifiers.platform && !modifiers.shift {
                view.screen = Screen::Overview;
                view.sheet = Some(Sheet::Launcher);
                cx.notify();
            }
        });
        let _subscriptions = vec![input_subscription, debug_subscription];

        backend::models_status_async(&backend);
        backend::plugins_load_async(&backend);

        let was_speaking = backend.shared.speaking_flag().load(Ordering::SeqCst);
        let dark_mode = crate::theme::is_dark();
        let close = backend.shared.clone();
        window.on_window_should_close(cx, move |_, _| backend::quit_now(Some(&close)));
        let mut view = Self {
            #[cfg(feature = "dive")]
            dive: dive::Panel::new(window, cx),
            link,
            frame: Frame::default(),
            drive: Drive::default(),
            intro: Instant::now(),
            welcome: std::env::args_os()
                .skip(1)
                .all(|a| a != "--dive" && a != "--setup-permissions")
                && !jarvis_core::paths::app_data_dir()
                    .join("welcome-v1")
                    .is_file(),
            last_mic: Instant::now(),
            last_tts: Instant::now(),
            stopwatch: None,
            elapsed: Duration::ZERO,
            backend,
            screen: Screen::Overview,
            sheet: None,
            pill_mode,
            dark_mode,
            #[cfg(debug_assertions)]
            debug_overlay: false,
            last_user_caption: None,
            last_assistant_caption: None,
            was_speaking,
            wake_pulse_until: None,
            orb_press_started: None,
            orb_hover: false,
            orb_long_press_triggered: false,
            status,
            provider: match settings.llm_preset.as_str() {
                "yandex" | "gigachat" | "evolution" => settings.llm_preset.clone(),
                _ if settings.llm_base_url.trim_end_matches('/') == "https://api.openai.com/v1" => {
                    "openai".to_owned()
                }
                _ => "custom".to_owned(),
            },
            settings,
            models: Vec::new(),
            downloads: Downloads::default(),
            activity: activity::load(),
            tasks: backend::tasks_list(),
            timers: Vec::new(),
            schedules: backend::schedule_list(),
            plugins: Vec::new(),
            #[cfg(target_os = "macos")]
            access: access::Setup::new(),
            #[cfg(not(target_os = "macos"))]
            permissions: backend::permissions_list(),
            telegram_chats: backend::telegram_chats(),
            chat: Vec::new(),
            streaming_text: String::new(),
            partial_transcript: String::new(),
            pending_choice: None,
            toast: None,
            ptt_active: false,
            opening: false,
            abandon_open: false,
            voice_processing: false,
            tick: 0,
            mic_level: 0.0,
            tts_level: 0.0,
            visual_mic_level: 0.0,
            visual_tts_level: 0.0,
            volume_drag: None,
            normal_window_width: 412.0,
            normal_window_height: 692.0,
            composer,
            task_input,
            timer_input,
            timer_label_input,
            schedule_prompt_input,
            schedule_time_input,
            assistant_input,
            wake_input,
            local_model_input,
            cloud_model_input,
            cloud_preset_input,
            cloud_url_input,
            cloud_key_input,
            cloud_scope_input,
            cloud_folder_input,
            cloud_models: Vec::new(),
            cloud_models_seq: 0,
            cloud_models_loading: false,
            _subscriptions,
        };

        // One UI clock drives visual interpolation at the display cadence.
        // Receive commands every frame. Keep system queries off the hot path.
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                if !matches!(
                    handle.update(cx, |_, window, cx| this.update(cx, |view, cx| {
                        if view.last_mic.elapsed() > Duration::from_millis(220) {
                            view.mic_level = 0.;
                        }
                        if view.last_tts.elapsed() > Duration::from_millis(220) {
                            view.tts_level = 0.;
                        }
                        view.tick = view.tick.wrapping_add(1);
                        // Smooth the microphone/TTS envelope instead of drawing
                        // raw event samples directly (reduces visible jitter).
                        let mic_target = if view.mic_level < 0.028 {
                            0.0
                        } else {
                            view.mic_level
                        };
                        let mic_smoothing = if mic_target > view.visual_mic_level {
                            0.44
                        } else {
                            0.22
                        };
                        view.visual_mic_level +=
                            (mic_target - view.visual_mic_level) * mic_smoothing;
                        let tts_smoothing = if view.tts_level > view.visual_tts_level {
                            0.40
                        } else {
                            0.24
                        };
                        view.visual_tts_level +=
                            (view.tts_level - view.visual_tts_level) * tts_smoothing;
                        if view.visual_mic_level < 0.004 {
                            view.visual_mic_level = 0.0;
                        }
                        if view.visual_tts_level < 0.004 {
                            view.visual_tts_level = 0.0;
                        }
                        view.poll_backend(window, cx);
                        view.step(window, cx);
                        // A low-rate notification also keeps reduced-motion status and meters current.
                        if view.screen == Screen::Overview || view.pill_mode {
                            cx.notify();
                        }
                    })),
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
            anyhow::Ok(())
        })
        .detach();

        view.timers = backend::timers_list(&view.backend.shared);
        view
    }

    fn show_island(&self, _page: usize, _cx: &mut Context<Self>) {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.link.request.set(Some(PanelRequest::Show(_page)));
            if !self.link.visible.get() {
                jarvis_island::open(_cx, self.link.clone());
            }
        }
    }
    fn reveal(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        if self.pill_mode {
            self.toggle_mini_mode(window, cx);
        }
        self.sheet = None;
        self.screen = screen;
        cx.activate(true);
        window.activate_window();
        cx.notify();
    }
    pub(crate) fn ui_command(
        &mut self,
        action: &str,
        target: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(action, "dive_progress" | "dive_finished") {
            #[cfg(feature = "dive")]
            if self.screen == Screen::Dive {
                self.dive.status = target.unwrap_or("…").to_owned();
            }
            // Moving Jarvis to the front here would steal the target's keyboard focus.
            self.voice_processing = action == "dive_progress";
            self.last_assistant_caption =
                Some((format!("Dive · {}", target.unwrap_or("…")), Instant::now()));
            cx.notify();
            return;
        }
        if action == "dive" {
            self.voice_processing = false;
            #[cfg(feature = "dive")]
            self.dive.set(target.unwrap_or(""), window, cx);
            self.reveal(Screen::Dive, window, cx);
            return;
        }
        let sound = match action {
            "sound_up" => Some(Change::Step(5)),
            "sound_down" => Some(Change::Step(-5)),
            "sound_mute" => Some(Change::Mute(Some(true))),
            "sound_unmute" => Some(Change::Mute(Some(false))),
            "sound_set" => target
                .and_then(|s| s.parse::<u8>().ok())
                .filter(|n| *n <= 100)
                .map(Change::Set),
            _ => None,
        };
        if sound.is_some() || action == "sound_read" {
            let state = self.link.sound.read();
            self.voice_processing = false;
            let response = match sound {
                Some(change) => {
                    self.link.sound.send(change);
                    "Запрос отправлен на аудиовыход".to_string()
                }
                None if state.muted == Some(true) => "Системный звук выключен".into(),
                None if state.level.is_some() => format!("Громкость системы — {}", state.label()),
                None => "Громкость этого выхода недоступна".into(),
            };
            backend::local_answer(
                &self.backend.shared,
                response,
                action == "sound_read" && self.settings.tts_speak_answers,
            );
            return;
        }
        let transport = match action {
            "player_pause" => Some(Transport::Pause),
            "player_play" => Some(Transport::Play),
            "player_next" => Some(Transport::Next),
            "player_previous" => Some(Transport::Previous),
            "player_forward" => Some(Transport::Skip(10)),
            "player_back" => Some(Transport::Skip(-10)),
            _ => None,
        };
        if let Some(command) = transport {
            self.voice_processing = false;
            let response = if !self.link.visible.get() {
                self.show_island(2, cx);
                if matches!(command, Transport::Play | Transport::Pause) && self.link.visible.get()
                {
                    self.link.control(command);
                    "Команда передана системному плееру."
                } else {
                    "Открываю остров. Повторите команду после подключения плеера."
                }
            } else if matches!(command, Transport::Skip(_))
                && !self
                    .link
                    .track
                    .borrow()
                    .as_ref()
                    .is_some_and(|t| t.seekable)
            {
                "Для перемотки нужен трек с известной длительностью."
            } else if self.link.track.borrow().is_none() && !matches!(command, Transport::Play) {
                "Нет активной медиасессии. Выберите «Медиа» на острове или запустите плеер."
            } else {
                self.link.control(command);
                "Команда передана системному плееру."
            };
            backend::local_answer(&self.backend.shared, response.into(), false);
            return;
        }
        match action {
            "island" | "collapse" | "remote" | "tasks" | "identify" | "focus" | "watch_start"
            | "watch_stop" | "watch_reset" => {
                let reply = match action {
                    "island" => {
                        self.show_island(0, cx);
                        "Открываю остров".into()
                    }
                    "collapse" => {
                        self.link.request.set(Some(PanelRequest::Collapse));
                        "Сворачиваю остров".into()
                    }
                    "remote" => {
                        self.show_island(2, cx);
                        "Открываю пульт".into()
                    }
                    "tasks" => {
                        self.reveal(Screen::Tasks, window, cx);
                        "Ваши задачи".into()
                    }
                    "focus" => {
                        let count = self.timers.len();
                        self.start_quick_timer(25, cx);
                        if self.timers.len() > count {
                            "Таймер на 25 минут запущен".into()
                        } else {
                            "Не удалось запустить таймер".into()
                        }
                    }
                    "identify" => self
                        .link
                        .track
                        .borrow()
                        .as_ref()
                        .map(|t| {
                            let verb = if t.playing {
                                "Сейчас играет"
                            } else {
                                "На паузе"
                            };
                            format!("{verb} {} — {}", t.title, t.artist)
                                .chars()
                                .take(240)
                                .collect::<String>()
                        })
                        .unwrap_or_else(|| {
                            "Нет данных о треке. Проверьте остров и системный плеер.".into()
                        }),
                    _ => {
                        if action == "watch_start" {
                            self.stopwatch.get_or_insert_with(Instant::now);
                        } else if let Some(t) = self.stopwatch.take() {
                            self.elapsed += t.elapsed();
                        }
                        if action == "watch_reset" {
                            self.elapsed = Duration::ZERO;
                        }
                        self.reveal(Screen::Tasks, window, cx);
                        match action {
                            "watch_start" => "Секундомер запущен".into(),
                            "watch_reset" => "Секундомер сброшен".into(),
                            _ => format!("Прошло {} секунд", self.elapsed.as_secs()),
                        }
                    }
                };
                self.voice_processing = false;
                backend::local_answer(&self.backend.shared, reply, self.settings.tts_speak_answers);
            }
            "open_view" | "open_settings" => {
                let screen = match target {
                    Some("activity") => Screen::Activity,
                    Some("models" | "brain") => Screen::Models,
                    Some("integrations") => Screen::Integrations,
                    Some("tasks") => Screen::Tasks,
                    _ if action == "open_settings" => Screen::Settings,
                    _ => Screen::Overview,
                };
                self.reveal(screen, window, cx);
            }
            "close_settings" => self.reveal(Screen::Overview, window, cx),
            "mini_on" | "mini_off" | "toggle_mini" => {
                if action == "toggle_mini" || (action == "mini_on") != self.pill_mode {
                    self.toggle_mini_mode(window, cx);
                }
            }
            "pause" | "resume" | "toggle_pause" => {
                if action == "toggle_pause" || (action == "pause") != self.backend.shared.paused() {
                    self.toggle_pause(cx);
                }
            }
            "tts_on" | "tts_off" | "toggle_tts" => {
                let mut next = self.settings.clone();
                next.tts_speak_answers = if action == "toggle_tts" {
                    !next.tts_speak_answers
                } else {
                    action == "tts_on"
                };
                if !next.tts_speak_answers {
                    self.backend.shared.stop_speech();
                }
                self.persist_settings(next, cx);
            }
            "open_palette" => {
                self.reveal(Screen::Overview, window, cx);
                self.sheet = Some(Sheet::Text);
                self.composer
                    .update(cx, |state, cx| state.focus(window, cx));
            }
            "close_palette" => self.sheet = None,
            _ => {}
        }
    }
    fn finish_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.welcome = false;
        let dir = jarvis_core::paths::app_data_dir();
        if let Err(e) =
            std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("welcome-v1"), b"1"))
        {
            eprintln!("Не удалось сохранить статус знакомства с Jarvis — {e}");
        }
        #[cfg(target_os = "macos")]
        if self.access.pending_start() {
            self.access_tick(window, cx);
            return;
        }
        self.reveal(Screen::Settings, window, cx);
    }
    fn render_welcome(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let reduce = cx.reduce_motion();
        if !reduce {
            window.request_animation_frame();
        }
        let t = if reduce {
            3.
        } else {
            self.intro.elapsed().as_secs_f32()
        };
        let ramp = |start: f32, duration: f32| {
            let f = ((t - start) / duration).clamp(0., 1.);
            f * f * (3. - 2. * f)
        };
        let available = f32::from(window.viewport_size().height);
        let max = (available * 0.35).clamp(98., 208.);
        let diameter = max * (0.77 + 0.23 * ramp(0., 1.05));
        let marks = div()
            .flex()
            .gap_2()
            .items_center()
            .children((0..3).map(|i| {
                let progress = ramp(i as f32 * 0.65, 0.65);
                div()
                    .relative()
                    .w(px(52.))
                    .h(px(3.))
                    .rounded_full()
                    .bg(p.surface_raised)
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(p.energy)
                            .w(px(52. * progress)),
                    )
            }));
        let label = if t < 0.7 {
            "Знакомство с Jarvis"
        } else if t < 1.38 {
            "Голос  ·  Модели  ·  Dive"
        } else if cfg!(target_os = "macos") {
            "Начнём с настроек доступа"
        } else {
            "Выберите голос и модель"
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(p.bg_bottom)
            .text_color(p.text)
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(max))
                    .child(div().relative().size(px(diameter)).child(reactor::core(
                        diameter,
                        self.frame,
                        p.energy,
                        p.energy_hot,
                    ))),
            )
            .child(
                div()
                    .opacity(ramp(0.12, 0.58))
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("J A R V I S"),
            )
            .child(
                div()
                    .opacity(ramp(0.23, 0.52))
                    .text_sm()
                    .text_color(p.text_soft)
                    .child(label),
            )
            .child(marks)
            .child(
                Button::new("welcome-next")
                    .compact()
                    .label("К настройке")
                    .on_click(cx.listener(|v, _, window, cx| v.finish_welcome(window, cx))),
            )
            .into_any_element()
    }
    fn step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome
            && self.intro.elapsed()
                >= Duration::from_millis(if cx.reduce_motion() { 650 } else { 2350 })
        {
            self.finish_welcome(window, cx);
        }
        #[cfg(target_os = "macos")]
        self.access_tick(window, cx);
        #[cfg(feature = "dive")]
        if self.screen == Screen::Dive {
            self.dive.poll(window, cx);
        } else {
            self.dive.stop_if_busy();
        }
        if let Some(action) = self.link.take() {
            match action {
                IslandAction::Activate => self.activate_orb(cx),
                IslandAction::Pause => self.toggle_pause(cx),
                IslandAction::Show => self.reveal(Screen::Overview, window, cx),
                IslandAction::Timer if self.timers.is_empty() => self.start_quick_timer(5, cx),
                IslandAction::Timer => self.reveal(Screen::Tasks, window, cx),
            }
        }
        let now = Instant::now();
        let mode = if self.status.paused {
            Mode::Paused
        } else if self.was_speaking {
            Mode::Speaking
        } else if self.ptt_active
            || !self.partial_transcript.is_empty()
            || self.wake_pulse_until.is_some_and(|t| t > now)
        {
            Mode::Listening
        } else if self.voice_processing || !self.streaming_text.is_empty() {
            Mode::Thinking
        } else if !self.status.engine_running || !self.status.mic_granted {
            Mode::Offline
        } else {
            Mode::Idle
        };
        let level = match mode {
            Mode::Speaking => self.visual_tts_level,
            Mode::Listening => self.visual_mic_level,
            _ => 0.,
        };
        self.link.voice.set(Some(Signal { mode, level }));
        self.link
            .timer
            .set(self.timers.iter().map(|t| t.remaining_secs).min());
        if self.screen == Screen::Tasks && self.stopwatch.is_some() && self.tick % 3 == 0 {
            cx.notify();
        }
    }

    fn poll_backend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let messages = self.backend.drain();
        let had_messages = !messages.is_empty();
        for message in messages {
            match message {
                UiMessage::MicStarted(result) => {
                    self.opening = false;
                    match result {
                        Ok(_) if self.abandon_open || self.status.paused => {
                            ptt::cancel(&self.backend.ptt)
                        }
                        Ok(_) => {
                            self.ptt_active = true;
                            self.voice_processing = false;
                            self.toast = None;
                        }
                        Err(error) => {
                            self.toast = Some((ToastKind::Error, error));
                        }
                    }
                }
                UiMessage::Event(event) => self.handle_event(event, window, cx),
                UiMessage::Activity(entry) => {
                    self.activity.insert(0, entry);
                    self.activity.truncate(500);
                }
                UiMessage::ModelsLoaded { seq, models } => {
                    if self.backend.catalog_seq.load(Ordering::Relaxed) == seq {
                        self.models = models;
                    }
                }
                UiMessage::ModelProgress { name, percent } => self.downloads.update(&name, percent),
                UiMessage::ModelFinished { name, result } => {
                    if result.is_ok() {
                        let current = self.backend.settings_dto();
                        if current.llm_local_model == name {
                            self.local_model_input
                                .update(cx, |field, cx| field.set_value(name.as_str(), window, cx));
                            self.settings = current;
                        }
                        if let Some(m) = self.models.iter_mut().find(|m| m.name == name) {
                            m.installed = true;
                        }
                    }
                    self.downloads.finish(&name, result);
                    backend::models_status_async(&self.backend);
                }
                UiMessage::CloudModels { seq, result } if seq == self.cloud_models_seq => {
                    self.cloud_models_loading = false;
                    match result {
                        Ok(items) => {
                            let count = items.len();
                            self.cloud_models = items;
                            self.toast = Some((
                                ToastKind::Success,
                                format!("Получено облачных моделей: {count}"),
                            ));
                        }
                        Err(error) => self.toast = Some((ToastKind::Error, error)),
                    }
                }
                UiMessage::CloudModels { .. } => {}
                UiMessage::SettingsSaved(Ok(settings)) => {
                    self.settings = settings;
                    self.toast = Some((ToastKind::Success, "Настройки сохранены".into()));
                }
                UiMessage::SettingsSaved(Err(error)) => {
                    self.toast = Some((ToastKind::Error, error))
                }
                UiMessage::ActivityCleared => self.activity.clear(),
                UiMessage::PluginsLoaded(plugins) => self.plugins = plugins,
            }
        }

        let mut status_changed = false;
        if self.tick % 8 == 0 {
            let latest = self.backend.status();
            status_changed = self.status.engine_running != latest.engine_running
                || self.status.paused != latest.paused
                || self.status.llm_status != latest.llm_status
                || self.status.tts_ready != latest.tts_ready
                || self.status.llm_model != latest.llm_model
                || self.status.mic_granted != latest.mic_granted;
            self.status = latest;
        }
        let speaking_now = self.backend.shared.speaking_flag().load(Ordering::SeqCst);
        let speaking_changed = speaking_now != self.was_speaking;
        self.was_speaking = speaking_now;
        let wake_pulse_visible = self
            .wake_pulse_until
            .is_some_and(|until| Instant::now() < until);

        if self.tick % 30 == 0 && !self.timers.is_empty() {
            self.timers = backend::timers_list(&self.backend.shared);
            if self.screen == Screen::Tasks {
                cx.notify();
            }
        }
        if self.tick % 60 == 0 && self.screen == Screen::Tasks {
            cx.notify();
            self.tasks = backend::tasks_list();
            self.schedules = backend::schedule_list();
        }

        if had_messages
            || status_changed
            || speaking_changed
            || wake_pulse_visible
            || (self.tick % 15 == 0 && self.screen == Screen::Models && self.downloads.busy())
        {
            cx.notify();
        }
    }

    fn handle_event(&mut self, event: JarvisEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            JarvisEvent::Transcript { text } => {
                self.partial_transcript.clear();
                self.last_user_caption = Some((text.clone(), Instant::now()));
                self.chat.push(ChatLine {
                    role: ChatRole::User,
                    text,
                });
            }
            JarvisEvent::PartialTranscript { text } => self.partial_transcript = text,
            JarvisEvent::Reply { text } => {
                self.voice_processing = false;
                self.last_assistant_caption = Some((text.clone(), Instant::now()));
                if self
                    .chat
                    .last()
                    .is_none_or(|line| line.role != ChatRole::Assistant || line.text != text)
                {
                    self.chat.push(ChatLine {
                        role: ChatRole::Assistant,
                        text,
                    });
                }
            }
            // A stream event is a replaceable draft, never a chat message.
            JarvisEvent::LlmChunk { .. } => {
                self.voice_processing = true;
            }
            JarvisEvent::LlmDone { text } => {
                self.partial_transcript.clear();
                self.voice_processing = false;
                let answer = text;
                self.streaming_text.clear();
                if !answer.trim().is_empty() {
                    self.last_assistant_caption = Some((answer.clone(), Instant::now()));
                }
                if !answer.trim().is_empty()
                    && self
                        .chat
                        .last()
                        .is_none_or(|line| line.role != ChatRole::Assistant || line.text != answer)
                {
                    self.chat.push(ChatLine {
                        role: ChatRole::Assistant,
                        text: answer,
                    });
                }
            }
            JarvisEvent::Error { message } => {
                self.voice_processing = false;
                self.streaming_text.clear();
                self.partial_transcript.clear();
                self.toast = Some((ToastKind::Error, message.clone()));
                self.chat.push(ChatLine {
                    role: ChatRole::System,
                    text: message,
                });
            }
            JarvisEvent::ChoiceRequested {
                choice_id,
                prompt,
                options,
            } => {
                self.reveal(Screen::Overview, window, cx);
                self.pending_choice = Some(PendingChoice {
                    id: choice_id,
                    prompt,
                    options: options
                        .into_iter()
                        .map(|option| (option.index, option.label))
                        .collect(),
                });
            }
            JarvisEvent::ChoiceResolved { .. } => self.pending_choice = None,
            JarvisEvent::LlmStatus { status } => {
                if status == "thinking" {
                    self.voice_processing = true;
                }
                self.status.llm_status = status;
            }
            JarvisEvent::MicPermission { granted } => {
                if granted {
                    self.toast = Some((ToastKind::Success, "Доступ к микрофону разрешён".into()));
                } else {
                    self.toast = Some((ToastKind::Warning, "Нужен доступ к микрофону".into()));
                }
                #[cfg(not(target_os = "macos"))]
                {
                    self.permissions = backend::permissions_list();
                }
            }
            JarvisEvent::DownloadProgress { what, percent } => {
                self.toast = Some((ToastKind::Info, format!("{what}: {percent}%")));
            }
            JarvisEvent::TimerStarted { .. }
            | JarvisEvent::TimerStopped { .. }
            | JarvisEvent::TimerFired { .. } => {
                self.timers = backend::timers_list(&self.backend.shared);
            }
            JarvisEvent::UiAction { action, target } => {
                self.ui_command(&action, target.as_deref(), window, cx);
            }
            JarvisEvent::ActionStarted { tool, summary } => {
                self.toast = Some((ToastKind::Info, format!("{tool}: {summary}")));
            }
            JarvisEvent::ActionResult { ok, summary } => {
                self.toast = Some((
                    if ok {
                        ToastKind::Success
                    } else {
                        ToastKind::Warning
                    },
                    summary,
                ));
            }
            JarvisEvent::WakeWordDetected { .. } => {
                self.wake_pulse_until = Some(Instant::now() + Duration::from_millis(560));
            }
            JarvisEvent::StateChanged { state } => {
                self.toast = Some((ToastKind::Info, state));
            }
            JarvisEvent::CommandNotFound { text } => self.chat.push(ChatLine {
                role: ChatRole::System,
                text: format!("Команда не найдена: {text}"),
            }),
            JarvisEvent::CommandMatched { name } => {
                self.toast = Some((ToastKind::Success, format!("Команда: {name}")))
            }
            JarvisEvent::TopicResumed { topic } => {
                self.toast = Some((ToastKind::Info, format!("Продолжаем: {topic}")))
            }
            JarvisEvent::OpenUtils { tab } => {
                if tab == "calendar" && cfg!(any(target_os = "macos", target_os = "windows")) {
                    self.show_island(1, cx);
                } else {
                    self.reveal(Screen::Tasks, window, cx);
                }
            }
            JarvisEvent::CloseUtils => {
                self.link.request.set(Some(PanelRequest::Collapse));
                self.screen = Screen::Overview;
                self.sheet = None;
            }
            JarvisEvent::ReactorIntro => {
                self.intro = Instant::now();
                self.reveal(Screen::Overview, window, cx);
            }
            JarvisEvent::Log { .. } => {}
            JarvisEvent::RouterVerdict {
                intent, confidence, ..
            } => {
                self.toast = Some((
                    ToastKind::Info,
                    format!("Маршрут: {intent} · уверенность {confidence:.2}"),
                ));
            }
            JarvisEvent::ToolParseFailed { reason, .. } => {
                self.toast = Some((
                    ToastKind::Warning,
                    format!("Не разобран вызов инструмента: {reason}"),
                ))
            }
            JarvisEvent::AudioLevel { level, source } => {
                if !level.is_finite() {
                    return;
                }
                if source == "mic" {
                    self.last_mic = Instant::now();
                }
                if source == "tts" {
                    self.last_tts = Instant::now();
                }
                match source.as_str() {
                    "mic" => {
                        self.mic_level = if level < 0.028 {
                            0.0
                        } else {
                            level.clamp(0.0, 1.0)
                        }
                    }
                    "tts" => {
                        self.tts_level = if level < 0.018 {
                            0.0
                        } else {
                            level.clamp(0.0, 1.0)
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn notify(&mut self, kind: ToastKind, message: impl Into<String>, cx: &mut Context<Self>) {
        self.toast = Some((kind, message.into()));
        cx.notify();
    }

    fn send_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.composer.read(cx).value().trim().to_string();
        if prompt.is_empty() {
            return;
        }
        ptt::invalidate(&self.backend.ptt);
        self.voice_processing = true;
        backend::send_chat(&self.backend, &prompt);
        self.chat.push(ChatLine {
            role: ChatRole::User,
            text: prompt.clone(),
        });
        self.last_user_caption = Some((prompt, Instant::now()));
        self.last_assistant_caption = None;
        self.composer
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.sheet = None;
        self.screen = Screen::Overview;
        cx.notify();
    }

    fn toggle_ptt(&mut self, cx: &mut Context<Self>) {
        if self.ptt_active {
            match ptt::stop(&self.backend.ptt, &self.backend.shared) {
                Ok(()) => {
                    self.ptt_active = false;
                    self.partial_transcript.clear();
                    self.mic_level = 0.0;
                    self.voice_processing = true;
                    self.toast =
                        Some((ToastKind::Info, "Запись завершена · распознаю речь".into()));
                }
                Err(error) => self.toast = Some((ToastKind::Error, error)),
            }
        } else {
            if self.opening {
                return;
            }
            self.opening = true;
            self.abandon_open = false;
            let state = self.backend.ptt.clone();
            let events = self.backend.shared.events();
            let tx = self.backend.sender();
            std::thread::spawn(move || {
                let result = ptt::start(&state, &events);
                let _ = tx.send(UiMessage::MicStarted(result));
            });
        }
        cx.notify();
    }

    fn activate_orb(&mut self, cx: &mut Context<Self>) {
        if self.backend.shared.speaking_flag().load(Ordering::SeqCst) {
            self.backend.shared.stop_speech();
            self.notify(ToastKind::Info, "Остановлено", cx);
        } else if self.ptt_active {
            self.toggle_ptt(cx);
        } else if self.voice_processing || !self.streaming_text.is_empty() {
            ptt::invalidate(&self.backend.ptt);
            self.backend.shared.cancel_llm();
            jarvis_core::llm::cancel_all();
            self.voice_processing = false;
            self.streaming_text.clear();
            self.notify(ToastKind::Info, "Запрос отменён", cx);
        } else if self.status.paused {
            self.backend.shared.set_paused(false);
            self.status.paused = false;
            self.notify(ToastKind::Info, "Ассистент продолжает работу", cx);
        } else {
            self.toggle_ptt(cx);
        }
    }

    fn toggle_mini_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pill_mode {
            self.pill_mode = false;
            window.resize(size(
                px(self.normal_window_width),
                px(self.normal_window_height),
            ));
            self.notify(ToastKind::Info, "Обычный режим", cx);
        } else {
            let viewport = window.viewport_size();
            self.normal_window_width = viewport.width.as_f32().max(340.);
            self.normal_window_height = viewport.height.as_f32().max(460.);
            self.pill_mode = true;
            self.sheet = None;
            self.screen = Screen::Overview;
            window.resize(size(px(304.0), px(88.0)));
            self.notify(ToastKind::Info, "Мини-режим", cx);
        }
        cx.notify();
    }

    fn start_quick_timer(&mut self, minutes: u64, cx: &mut Context<Self>) {
        let label = format!("Таймер · {minutes} мин");
        match backend::timer_start(&self.backend.shared, &label, minutes.saturating_mul(60)) {
            Ok(()) => {
                self.timers = backend::timers_list(&self.backend.shared);
                self.sheet = None;
                self.notify(
                    ToastKind::Success,
                    format!("Таймер на {minutes} минут запущен"),
                    cx,
                );
            }
            Err(error) => self.notify(ToastKind::Error, error, cx),
        }
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let paused = !self.backend.shared.paused();
        self.backend.shared.set_paused(paused);
        self.status.paused = paused;
        if paused {
            self.abandon_open = true;
            self.partial_transcript.clear();
            // A pause must leave no live capture or output running behind the UI.
            if self.ptt_active {
                ptt::cancel(&self.backend.ptt);
                self.ptt_active = false;
                self.mic_level = 0.0;
            }
            ptt::invalidate(&self.backend.ptt);
            self.backend.shared.cancel_llm();
            jarvis_core::llm::cancel_all();
            self.backend.shared.stop_speech();
            self.voice_processing = false;
            self.streaming_text.clear();
        }
        self.notify(
            ToastKind::Info,
            if paused {
                "Пауза"
            } else {
                "Ассистент продолжает работу"
            },
            cx,
        );
    }

    fn add_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.task_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        match backend::task_add(&text) {
            Ok(task) => {
                self.tasks.insert(0, task);
                self.task_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.notify(ToastKind::Success, "Задача добавлена", cx);
            }
            Err(error) => self.notify(ToastKind::Error, error, cx),
        }
    }

    fn add_timer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seconds = self.timer_input.read(cx).value().trim().parse::<u64>();
        let label = self.timer_label_input.read(cx).value().trim().to_string();
        match seconds {
            Ok(seconds) => match backend::timer_start(&self.backend.shared, &label, seconds) {
                Ok(()) => {
                    self.timers = backend::timers_list(&self.backend.shared);
                    self.timer_input
                        .update(cx, |state, cx| state.set_value("60", window, cx));
                    self.notify(ToastKind::Success, "Таймер запущен", cx);
                }
                Err(error) => self.notify(ToastKind::Error, error, cx),
            },
            Err(_) => self.notify(ToastKind::Error, "Введи длительность в секундах", cx),
        }
    }

    fn add_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self
            .schedule_prompt_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let time = self.schedule_time_input.read(cx).value().trim().to_string();
        match backend::schedule_add(
            &prompt,
            jarvis_core::schedule::Schedule::Daily { hhmm: time },
        ) {
            Ok(_) => {
                self.schedules = backend::schedule_list();
                self.schedule_prompt_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.notify(ToastKind::Success, "Ежедневная задача создана", cx);
            }
            Err(error) => self.notify(ToastKind::Error, error, cx),
        }
    }

    fn save_profile(&mut self, cx: &mut Context<Self>) {
        let mut next = self.settings.clone();
        next.assistant_name = self.assistant_input.read(cx).value().trim().to_string();
        next.wake_word = self.wake_input.read(cx).value().trim().to_string();
        backend::save_settings_async(&self.backend, next.clone());
        self.settings = next;
        cx.notify();
    }

    fn persist_settings(&mut self, next: SettingsDto, cx: &mut Context<Self>) {
        self.settings = next.clone();
        backend::save_settings_async(&self.backend, next);
        cx.notify();
    }

    fn choose_provider(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        use jarvis_core::llm::endpoints::*;
        if id == self.provider {
            return;
        }
        let (preset, url, model, scope) = match id {
            "yandex" => (id, YANDEX_BASE_URL, YANDEX_DEFAULT_MODEL, ""),
            "evolution" => (id, EVOLUTION_BASE_URL, EVOLUTION_DEFAULT_MODEL, ""),
            "gigachat" => (
                id,
                GIGACHAT_BASE_URL,
                GIGACHAT_DEFAULT_MODEL,
                GIGACHAT_DEFAULT_SCOPE,
            ),
            "openai" => (id, "https://api.openai.com/v1", "", ""),
            "custom" => ("openai", "", "", ""),
            _ => return,
        };
        // Changes to the destination never carry over another provider's credentials.
        let saved = &self.settings;
        let same = preset == saved.llm_preset
            && !url.is_empty()
            && saved.llm_base_url.trim_end_matches('/') == url;
        for (field, value) in [
            (&self.cloud_preset_input, preset),
            (&self.cloud_url_input, url),
            (
                &self.cloud_model_input,
                if same {
                    saved.llm_cloud_model.as_str()
                } else {
                    model
                },
            ),
            (
                &self.cloud_key_input,
                if same { saved.llm_api_key.as_str() } else { "" },
            ),
            (
                &self.cloud_scope_input,
                if same {
                    saved.llm_scope.as_str()
                } else {
                    scope
                },
            ),
            (
                &self.cloud_folder_input,
                if same {
                    saved.llm_folder_id.as_str()
                } else {
                    ""
                },
            ),
        ] {
            field.update(cx, |state, cx| {
                state.set_value(value.to_owned(), window, cx)
            });
        }
        self.provider = id.into();
        self.cloud_models_seq = self.cloud_models_seq.wrapping_add(1);
        self.cloud_models_loading = false;
        self.cloud_models.clear();
        cx.notify();
    }

    fn refresh_cloud_models(&mut self, cx: &mut Context<Self>) {
        self.cloud_models_seq = self.cloud_models_seq.wrapping_add(1);
        self.cloud_models_loading = true;
        let seq = self.cloud_models_seq;
        backend::list_cloud_models_async(
            &self.backend,
            seq,
            self.cloud_preset_input.read(cx).value().trim().to_string(),
            self.cloud_url_input.read(cx).value().trim().to_string(),
            self.cloud_key_input.read(cx).value().to_string(),
            self.cloud_scope_input.read(cx).value().trim().to_string(),
            self.cloud_folder_input.read(cx).value().trim().to_string(),
        );
        self.notify(
            ToastKind::Info,
            "Запрашиваю список моделей у провайдера…",
            cx,
        );
    }

    fn save_model_settings(&mut self, cx: &mut Context<Self>) {
        let mut next = self.settings.clone();
        next.llm_local_model = self.local_model_input.read(cx).value().trim().to_string();
        next.llm_cloud_model = self.cloud_model_input.read(cx).value().trim().to_string();
        next.llm_preset = self.cloud_preset_input.read(cx).value().trim().to_string();
        next.llm_base_url = self.cloud_url_input.read(cx).value().trim().to_string();
        next.llm_api_key = self.cloud_key_input.read(cx).value().to_string();
        next.llm_scope = self.cloud_scope_input.read(cx).value().trim().to_string();
        next.llm_folder_id = self.cloud_folder_input.read(cx).value().trim().to_string();
        next.llm_model = if next.llm_source == "cloud" {
            next.llm_cloud_model.clone()
        } else {
            next.llm_local_model.clone()
        };
        self.persist_settings(next, cx);
    }

    fn page_heading(&self, eyebrow: &str, title: &str, description: &str) -> impl IntoElement {
        let p = crate::theme::palette();
        let icon_path = match title {
            "Модели" => "icons/model.svg",
            "Задачи и таймеры" => "icons/tasks.svg",
            "Журнал активности" => "icons/activity.svg",
            "Интеграции" => "icons/integrations.svg",
            "Настройки" => "icons/settings.svg",
            "Dive" | "Компьютерное управление" => "icons/dive.svg",
            _ => "icons/overview.svg",
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .w(px(46.))
                    .h(px(46.))
                    .rounded_xl()
                    .border_1()
                    .border_color(p.accent.opacity(0.26))
                    .bg(p.accent_soft)
                    .shadow(vec![
                        BoxShadow::new(px(0.0), px(2.0), p.shadow.opacity(0.30))
                            .blur_radius(px(6.0)),
                    ])
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(svg().path(icon_path).size(px(24.)).text_color(p.accent)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.accent)
                            .child(eyebrow.to_uppercase()),
                    )
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(title.to_string()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child(description.to_string()),
                    ),
            )
    }

    fn panel(&self, title: &str, description: &str) -> Div {
        let p = crate::theme::palette();
        card(p).child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_muted)
                        .child(description.to_string()),
                ),
        )
    }

    /// Compact JARVIS emblem machined from native GPUI surfaces: metal housing,
    /// recessed bezel ring, dark glass lens and one pulsing energized core.
    fn render_orb_stage(&self, diameter: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = crate::theme::palette();
        let main = if self.status.paused {
            rgb(0x687382).into()
        } else {
            p.energy
        };
        let secondary = if self.status.paused {
            main
        } else {
            p.energy_hot
        };
        div()
            .id("voice-orb")
            .relative()
            .flex_none()
            .size(px(diameter))
            .rounded_full()
            .cursor_pointer()
            .child(reactor::core(diameter, self.frame, main, secondary))
            .on_hover(cx.listener(|v, over, _, cx| {
                v.orb_hover = *over;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.orb_press_started = Some(Instant::now());
                    this.orb_long_press_triggered = false;
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let held = this
                        .orb_press_started
                        .take()
                        .is_some_and(|started| started.elapsed() >= Duration::from_millis(560));
                    if held {
                        this.orb_long_press_triggered = true;
                        this.toggle_pause(cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.orb_press_started = None;
                    this.orb_long_press_triggered = false;
                    cx.notify();
                }),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if this.orb_long_press_triggered {
                    this.orb_long_press_triggered = false;
                } else {
                    this.activate_orb(cx);
                }
            }))
    }

    fn render_level_meter(&self) -> impl IntoElement {
        // AudioLevel { source: "mic" } is emitted by the always-on core
        // capture loop, not only by push-to-talk. TTS uses the same channel.
        let p = crate::theme::palette();
        let raw = if self.status.paused {
            0.
        } else {
            self.visual_mic_level
                .max(self.visual_tts_level)
                .clamp(0.0, 1.0)
        };
        let level = if raw < 0.028 {
            0.0
        } else {
            ((raw - 0.028) / 0.972).clamp(0.0, 1.0)
        };
        let active = level > 0.018;
        let phase = self.tick as f32 * 0.34;
        let bar_color = p.accent;
        let pulse_color = p.accent_hover;
        let baseline_color = p.border_strong;
        canvas(
            |bounds, _, _| bounds,
            move |_, bounds, window, _| {
                let left = bounds.origin.x + px(12.0);
                let right = bounds.origin.x + px(228.0);
                let mid_y = bounds.origin.y + px(12.0);
                if !active {
                    // True silence is a stable, perfectly straight baseline.
                    let mut baseline = PathBuilder::stroke(px(1.25));
                    baseline.move_to(point(left, mid_y));
                    baseline.line_to(point(right, mid_y));
                    if let Ok(path) = baseline.build() {
                        window.paint_path(path, baseline_color.opacity(0.55));
                    }
                    return;
                }

                let count = 37;
                let spread = 204.0;
                for index in 0..count {
                    let position = index as f32 / (count - 1) as f32;
                    let centered = position - 0.5;
                    let envelope = (1.0 - centered.abs() * 1.86).max(0.08);
                    let carrier = (phase + index as f32 * 0.52).sin();
                    let detail = (phase * 1.61 + index as f32 * 0.23).cos();
                    let modulation = (0.66 + carrier * 0.22 + detail * 0.12).clamp(0.32, 1.0);
                    let height = (2.2 + level * 18.5 * envelope * modulation).min(23.0);
                    let x = bounds.origin.x + px(14.0 + position * spread);
                    let mut bar = round_stroke(if index % 2 == 0 { 2.1 } else { 1.5 });
                    bar.move_to(point(x, mid_y - px(height * 0.5)));
                    bar.line_to(point(x, mid_y + px(height * 0.5)));
                    if let Ok(path) = bar.build() {
                        let alpha = (0.30 + level * 0.64).clamp(0.0, 0.95);
                        let color = if index % 3 == 0 {
                            pulse_color
                        } else {
                            bar_color
                        };
                        window.paint_path(path, color.opacity(alpha));
                    }
                }
            },
        )
        .w(px(240.0))
        .h(px(24.0))
    }

    fn render_caption(&self) -> impl IntoElement {
        let p = crate::theme::palette();
        let live_user = if !self.partial_transcript.trim().is_empty() {
            Some((self.partial_transcript.clone(), 1.0))
        } else {
            self.last_user_caption.as_ref().and_then(|(text, at)| {
                let elapsed = at.elapsed().as_secs_f32();
                (elapsed < 8.0).then(|| {
                    (
                        text.clone(),
                        if elapsed < 5.0 {
                            1.0
                        } else {
                            ((8.0 - elapsed) / 3.0).clamp(0.0, 1.0)
                        },
                    )
                })
            })
        };
        let live_assistant = self.last_assistant_caption.as_ref().and_then(|(text, at)| {
            let elapsed = at.elapsed().as_secs_f32();
            (elapsed < 8.0).then(|| {
                (
                    text.clone(),
                    if elapsed < 5.0 {
                        1.0
                    } else {
                        ((8.0 - elapsed) / 3.0).clamp(0.0, 1.0)
                    },
                )
            })
        });

        let mut captions = div().flex().flex_col().w_full().gap_2().px_1();
        if let Some((text, alpha)) = live_user {
            captions = captions.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(p.accent.opacity(0.28))
                    .bg(p.surface_raised.opacity(0.88 * alpha))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(4.0))
                                    .h(px(12.0))
                                    .rounded_full()
                                    .bg(p.accent.opacity(alpha)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.accent.opacity(alpha))
                                    .child("ВЫ СКАЗАЛИ"),
                            ),
                    )
                    .child(
                        div()
                            .text_lg()
                            .text_color(p.text.opacity(alpha))
                            .whitespace_normal()
                            .child(text),
                    ),
            );
        }
        if let Some((text, alpha)) = live_assistant {
            captions = captions.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(p.border)
                    .bg(p.surface.opacity(0.88 * alpha))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(4.0))
                                    .h(px(12.0))
                                    .rounded_full()
                                    .bg(p.accent.opacity(0.65 * alpha)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_muted.opacity(alpha))
                                    .child("ОТВЕТ"),
                            ),
                    )
                    .child(
                        div()
                            .text_base()
                            .text_color(p.text_soft.opacity(alpha))
                            .whitespace_normal()
                            .child(text),
                    ),
            );
        }
        captions
    }

    fn render_text_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        sheet_card(p)
            .id("text-sheet")
            .with_animation(
                "text-sheet-enter",
                Animation::new(Duration::from_millis(240)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                |element, progress| element.opacity(progress),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                svg()
                                    .path("icons/keyboard.svg")
                                    .size(px(17.))
                                    .text_color(p.accent),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_soft)
                                    .child("ТЕКСТОВАЯ КОМАНДА"),
                            ),
                    )
                    .child(
                        div()
                            .id("close-text-sheet")
                            .cursor_pointer()
                            .hover(|style| style.bg(p.surface_hover).border_color(p.accent))
                            .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
                            .px_2()
                            .py_1()
                            .rounded_lg()
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.text_muted)
                            .child("Закрыть")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sheet = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(Input::new(&self.composer).w_full())
            .child(
                div().flex().justify_end().child(
                    Button::new("send-sheet-command")
                        .primary()
                        .label("Отправить")
                        .on_click(cx.listener(|this, _, window, cx| this.send_message(window, cx))),
                ),
            )
            .into_any_element()
    }

    fn render_history_sheet(&self, height: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let mut list = div()
            .id("history-sheet-scroll")
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .min_h_0()
            .max_h(px(layout::list_height(height, 530.)))
            .overflow_y_scroll();
        for line in self.chat.iter().rev().take(100) {
            let (label, color) = match line.role {
                ChatRole::User => ("ВЫ", p.accent),
                ChatRole::Assistant => ("ОТВЕТ", p.ember),
                ChatRole::System => ("СИСТЕМА", p.text_muted),
            };
            list = list.child(
                div()
                    .flex_none()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(p.border)
                    .bg(p.surface_inset.opacity(0.55))
                    .child(div().text_xs().text_color(color).child(label))
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text_soft)
                            .whitespace_normal()
                            .child(line.text.clone()),
                    ),
            );
        }
        if self.chat.is_empty() {
            list = list.child(
                div()
                    .p_2()
                    .text_sm()
                    .text_color(p.text_muted)
                    .child("История пока пуста"),
            );
        }
        sheet_card(p)
            .id("history-sheet")
            .with_animation(
                "history-sheet-enter",
                Animation::new(Duration::from_millis(240)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                |element, progress| element.opacity(progress),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                svg()
                                    .path("icons/history.svg")
                                    .size(px(17.))
                                    .text_color(p.accent),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_soft)
                                    .child("ИСТОРИЯ КОМАНД"),
                            ),
                    )
                    .child(
                        div()
                            .id("close-history-sheet")
                            .cursor_pointer()
                            .hover(|style| style.bg(p.surface_hover).border_color(p.accent))
                            .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
                            .px_2()
                            .py_1()
                            .rounded_lg()
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.text_muted)
                            .child("Закрыть")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sheet = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(list)
            .into_any_element()
    }

    fn render_launcher_sheet(&self, height: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let paused = self.status.paused;
        let quick_tile = |icon_path: &'static str, label: &'static str| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .child(svg().path(icon_path).size(px(17.)).text_color(p.accent))
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_soft)
                        .whitespace_nowrap()
                        .child(label),
                )
        };
        let quick_actions = div()
            .grid()
            .grid_cols(2)
            .gap_2()
            .child(
                Button::new("launcher-voice")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile("icons/microphone.svg", "Голосовая команда"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sheet = None;
                        this.screen = Screen::Overview;
                        this.activate_orb(cx);
                    })),
            )
            .child(
                Button::new("launcher-timer-5")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile("icons/timer.svg", "Таймер · 5 минут"))
                    .on_click(cx.listener(|this, _, _, cx| this.start_quick_timer(5, cx))),
            )
            .child(
                Button::new("launcher-timer-15")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile("icons/timer.svg", "Таймер · 15 минут"))
                    .on_click(cx.listener(|this, _, _, cx| this.start_quick_timer(15, cx))),
            )
            .child(
                Button::new("launcher-mini")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile("icons/overview.svg", "Мини-режим"))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_mini_mode(window, cx))),
            )
            .child(
                Button::new("launcher-stop-speech")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile("icons/stop.svg", "Остановить речь"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.backend.shared.stop_speech();
                        this.notify(ToastKind::Info, "Озвучивание остановлено", cx);
                    })),
            )
            .child(
                Button::new("launcher-pause")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile(
                        "icons/shield-check.svg",
                        if paused {
                            "Продолжить"
                        } else {
                            "Пауза"
                        },
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sheet = None;
                        this.toggle_pause(cx);
                    })),
            );

        let mut destinations = div().flex_none().flex().flex_col().gap_1();
        for (id, label, icon_path, target) in [
            (
                "launcher-models",
                "Модели",
                "icons/model.svg",
                Screen::Models,
            ),
            (
                "launcher-tasks",
                "Задачи и таймеры",
                "icons/tasks.svg",
                Screen::Tasks,
            ),
            (
                "launcher-activity",
                "Журнал активности",
                "icons/activity.svg",
                Screen::Activity,
            ),
            (
                "launcher-integrations",
                "Интеграции",
                "icons/integrations.svg",
                Screen::Integrations,
            ),
            (
                "launcher-dive",
                "Компьютерное управление",
                "icons/dive.svg",
                Screen::Dive,
            ),
            (
                "launcher-settings",
                "Настройки",
                "icons/settings.svg",
                Screen::Settings,
            ),
        ] {
            destinations = destinations.child(
                div()
                    .id(id)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .p_1()
                    .rounded_xl()
                    .hover(|style| style.bg(p.surface_hover))
                    .active(|style| style.bg(p.accent_soft_strong))
                    .child(
                        div()
                            .w(px(30.))
                            .h(px(30.))
                            .rounded_lg()
                            .bg(p.accent_soft)
                            .border_1()
                            .border_color(p.accent.opacity(0.22))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(svg().path(icon_path).size(px(16.)).text_color(p.accent)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_left()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(label),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.screen = target;
                        this.sheet = None;
                        cx.notify();
                    })),
            );
        }

        let launcher_body = div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .id("launcher-list")
            .min_h_0()
            .max_h(px(layout::list_height(height, 410.)))
            .overflow_y_scroll()
            .child(quick_actions.flex_none())
            .child(div().h(px(1.)).w_full().bg(p.border))
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child("ПАНЕЛИ JARVIS"),
            )
            .child(destinations);

        sheet_card(p)
            .id("launcher-sheet")
            .border_color(p.border_strong)
            .max_h(px((height - 60.).max(140.)))
            .with_animation(
                "launcher-panel-enter",
                Animation::new(Duration::from_millis(220)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                |element, progress| element.opacity(progress),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child("Меню запуска"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .child("Быстрые действия · ⌘K"),
                            ),
                    )
                    .child(
                        div()
                            .id("close-launcher")
                            .cursor_pointer()
                            .hover(|style| style.bg(p.surface_hover).border_color(p.accent))
                            .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
                            .px_2()
                            .py_1()
                            .rounded_lg()
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.text_soft)
                            .child("Закрыть")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sheet = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(launcher_body)
            .into_any_element()
    }

    fn render_pending_choice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = crate::theme::palette();
        let choice = self.pending_choice.as_ref()?;
        let choice_id = choice.id;
        let mut options = div().flex().flex_col().gap_2();
        for (index, label) in choice.options.iter() {
            let index = *index as u64;
            options = options.child(
                Button::new(format!("resolve-choice-{choice_id}-{index}"))
                    .label(label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(error) =
                            backend::resolve_choice(&this.backend.shared, choice_id, Some(index))
                        {
                            this.toast = Some((ToastKind::Error, error));
                        }
                        this.pending_choice = None;
                        cx.notify();
                    })),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .w_full()
                .gap_2()
                .p_3()
                .rounded_xl()
                .bg(p.ember_soft)
                .border_1()
                .border_color(p.ember.opacity(0.40))
                .child(div().text_xs().text_color(p.ember).child("НУЖЕН ВЫБОР"))
                .child(
                    div()
                        .text_sm()
                        .text_color(p.text)
                        .whitespace_normal()
                        .child(choice.prompt.clone()),
                )
                .child(options)
                .child(
                    div()
                        .id("cancel-pending-choice")
                        .cursor_pointer()
                        .hover(|style| style.bg(p.surface_hover).border_color(p.accent))
                        .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
                        .self_start()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .text_xs()
                        .text_color(p.text_muted)
                        .child("Отмена")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = backend::resolve_choice(&this.backend.shared, choice_id, None);
                            this.pending_choice = None;
                            cx.notify();
                        })),
                ),
        )
    }

    fn system_bar(&self, cx: &mut Context<Self>) -> Div {
        use std::{cell::Cell, rc::Rc};
        let p = crate::theme::palette();
        let audio = self.link.sound.read();
        let muted = audio.muted == Some(true);
        let value = self.volume_drag.or(audio.level);
        let hit = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let paint = hit.clone();
        let color = if muted { p.text_muted } else { p.accent };
        let bar = canvas(
            move |bounds, _, _| paint.set(Some(bounds)),
            move |b, _, window, _| {
                let width = b.size.width;
                let y = b.origin.y + b.size.height * 0.5;
                let rail = |width| Bounds::new(point(b.origin.x, y - px(2.)), size(width, px(4.)));
                window.paint_quad(fill(rail(width), p.border_strong).corner_radii(px(2.)));
                if let Some(percent) = value {
                    let x = width * (percent as f32 / 100.);
                    window.paint_quad(fill(rail(x), color).corner_radii(px(2.)));
                    let knob = Bounds::new(
                        point(b.origin.x + x - px(5.), y - px(5.)),
                        size(px(10.), px(10.)),
                    );
                    window.paint_quad(fill(knob, color).corner_radii(px(5.)));
                }
            },
        )
        .w_full()
        .h(px(28.));
        let pos = move |x: Pixels| {
            let b = hit.get()?;
            layout::fraction(x.as_f32(), b.origin.x.as_f32(), b.size.width.as_f32())
                .map(|n| (n * 100.).round() as u8)
        };
        let begin = pos.clone();
        let rail = div()
            .flex_1()
            .min_w_0()
            .child(bar)
            .when(value.is_some(), |d| {
                d.cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                            if let Some(n) = begin(e.position.x) {
                                v.volume_drag = Some(n);
                                v.link.sound.send(Change::Set(n));
                                cx.notify();
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
                        if v.volume_drag.is_some()
                            && e.pressed_button == Some(MouseButton::Left)
                            && let Some(n) = pos(e.position.x)
                            && v.volume_drag != Some(n)
                        {
                            v.volume_drag = Some(n);
                            v.link.sound.send(Change::Set(n));
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|v, _, _, cx| {
                            v.volume_drag = None;
                            cx.notify();
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|v, _, _, cx| {
                            if v.volume_drag.take().is_some() {
                                cx.notify();
                            }
                        }),
                    )
            });
        let step = |id: &'static str, ch: &'static str, n: i16| {
            div()
                .id(id)
                .flex_none()
                .size(px(25.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.text_soft)
                .text_size(px(17.))
                .child(ch)
                .when(value.is_some(), |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(p.surface_hover))
                        .on_click(cx.listener(move |v, _, _, _| v.link.sound.send(Change::Step(n))))
                })
        };
        let label = if audio.failed {
            "Ошибка".to_owned()
        } else if let Some(n) = value {
            format!("{n}%")
        } else {
            "Внешн.".into()
        };
        div()
            .flex()
            .items_center()
            .flex_none()
            .w_full()
            .h(px(34.))
            .gap_2()
            .child(
                icon_btn(
                    "system-mute",
                    if muted {
                        "icons/muted.svg"
                    } else {
                        "icons/speaker.svg"
                    },
                    p,
                )
                .when(audio.muted.is_some(), |d| {
                    d.on_click(cx.listener(|v, _, _, _| v.link.sound.send(Change::Mute(None))))
                })
                .when(audio.muted.is_none(), |d| d.opacity(0.4)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child(if cfg!(windows) { "ПК" } else { "Mac" }),
            )
            .child(step("system-down", "−", -5))
            .child(rail)
            .child(step("system-up", "+", 5))
            .child(div().w(px(48.)).text_xs().text_color(color).child(label))
    }

    fn player(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let p = crate::theme::palette();
        let row = div()
            .flex()
            .gap_3()
            .items_center()
            .w_full()
            .h(px(66.))
            .flex_none()
            .px_3()
            .bg(p.surface_raised.opacity(0.79))
            .rounded(px(18.))
            .border_1()
            .border_color(p.border);
        let music = self.link.track.borrow();
        let Some(track) = music.as_ref() else {
            let time = self.link.timer.get();
            let pending = self.tasks.iter().filter(|t| !t.done).count();
            return row
                .child(
                    div()
                        .id("quick-time")
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.78))
                        .child(glyph("icons/timer.svg", p.accent, 20.))
                        .child(
                            div().text_sm().child(
                                time.map(format_duration)
                                    .unwrap_or_else(|| "Таймер на 5 мин".into()),
                            ),
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if time.is_none() {
                                v.start_quick_timer(5, cx);
                            } else {
                                v.screen = Screen::Tasks;
                                cx.notify();
                            }
                        })),
                )
                .child(div().w(px(1.)).h(px(22.)).bg(p.border))
                .child(
                    div()
                        .id("quick-tasks")
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.78))
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(glyph("icons/tasks.svg", p.accent, 20.))
                        .child(div().text_sm().child(format!("Задачи  ·  {pending}")))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.screen = Screen::Tasks;
                            cx.notify();
                        })),
                );
        };
        let mut cover = div()
            .size(px(44.))
            .flex_none()
            .rounded(px(10.))
            .overflow_hidden()
            .bg(p.accent_soft)
            .flex()
            .items_center()
            .justify_center();
        cover = if let Some(art) = &track.art {
            cover.child(img(art.clone()).size_full())
        } else {
            cover.child(glyph("icons/activity.svg", p.accent, 22.))
        };
        let text = |t: &str| {
            div()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(t.to_owned())
        };
        let meta = div()
            .id("track")
            .cursor_pointer()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                text(&track.title)
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(text(&track.artist).text_xs().text_color(p.text_muted))
            .on_click(cx.listener(|v, _, _, cx| v.show_island(2, cx)));
        let seek = track.seekable && width >= 500.;
        let jump = |id: &'static str, label: &'static str, delta| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(39.))
                .h(px(32.))
                .rounded_full()
                .cursor_pointer()
                .hover(|d| d.bg(p.surface_hover).text_color(p.accent))
                .text_xs()
                .text_color(p.text_soft)
                .child(label)
                .on_click(cx.listener(move |v, _, _, _| v.link.control(Transport::Skip(delta))))
        };
        let keys = div()
            .flex()
            .flex_none()
            .items_center()
            .when(seek, |d| d.child(jump("skip-back", "−10", -10)))
            .children(
                [
                    ("previous-song", "icons/previous.svg", Transport::Previous),
                    (
                        "play-song",
                        if track.playing {
                            "icons/pause.svg"
                        } else {
                            "icons/play.svg"
                        },
                        Transport::Toggle,
                    ),
                    ("next-song", "icons/next.svg", Transport::Next),
                ]
                .map(|(id, icon, action)| {
                    icon_btn(id, icon, p)
                        .on_click(cx.listener(move |v, _, _, _| v.link.control(action)))
                }),
            )
            .when(seek, |d| d.child(jump("skip-forward", "+10", 10)));
        row.child(cover).child(meta).child(keys)
    }

    fn render_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let state = self.link.voice.get().unwrap_or_default().mode;
        let name = if self.opening {
            "Подключаю микрофон"
        } else {
            match state {
                Mode::Idle => "Я на связи",
                Mode::Listening => "Слушаю",
                Mode::Thinking => "Думаю",
                Mode::Speaking => "Отвечаю",
                Mode::Paused => "На паузе",
                Mode::Offline if !self.status.mic_granted => "Микрофон недоступен",
                Mode::Offline => "Движок не запущен",
            }
        };
        let help = match state {
            Mode::Listening if self.ptt_active => "Нажмите ещё раз, чтобы отправить".into(),
            Mode::Listening => "Говорите, я слушаю".into(),
            Mode::Speaking => "Нажмите на реактор, чтобы прервать ответ".into(),
            Mode::Thinking => "Нажмите на реактор, чтобы отменить запрос".into(),
            Mode::Paused => "Нажмите на реактор, чтобы продолжить".into(),
            Mode::Idle if !self.status.wake_word.is_empty() => {
                format!("Скажите «{}» или нажмите на реактор", self.status.wake_word)
            }
            Mode::Idle => "Нажмите на реактор и говорите".into(),
            Mode::Offline if !self.status.mic_granted => {
                "Разрешите доступ в настройках системы или напишите команду".into()
            }
            Mode::Offline => "Откройте меню и проверьте раздел «Модели»".into(),
        };
        let controls = div()
            .flex()
            .items_center()
            .gap_1()
            .when(cfg!(any(target_os = "macos", target_os = "windows")), |d| {
                d.child(
                    icon_btn("island", "icons/island.svg", p)
                        .on_click(cx.listener(|v, _, _, cx| v.show_island(0, cx))),
                )
            })
            .child(
                icon_btn(
                    "theme-switch",
                    if p.dark {
                        "icons/sun.svg"
                    } else {
                        "icons/moon.svg"
                    },
                    p,
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.dark_mode = !v.dark_mode;
                    crate::theme::apply(v.dark_mode, cx);
                    cx.notify();
                })),
            )
            .child(
                icon_btn("menu", "icons/more.svg", p).on_click(cx.listener(|v, _, _, cx| {
                    v.sheet = Some(Sheet::Launcher);
                    cx.notify();
                })),
            );
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px_4()
            .h(px(58.))
            .when(cfg!(target_os = "macos"), |d| d.pl(px(91.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .child(glyph("icons/jarvis.svg", p.accent, 26.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child("J A R V I S"),
                    ),
            )
            .child(controls);
        let label = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_size(px(23.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
            .child(
                div()
                    .text_sm()
                    .text_center()
                    .text_color(p.text_soft)
                    .child(help),
            )
            .child(self.render_level_meter());
        let viewport = window.viewport_size();
        let h = viewport.height.as_f32();
        let w = viewport.width.as_f32();
        let d = layout::diameter(w, h, self.pending_choice.is_some());
        let mut body = div()
            .flex_none()
            .max_w(px(900.))
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .px_4()
            .gap_3()
            .pt(px(16.
                + if self.pending_choice.is_some() {
                    0.
                } else {
                    ((h - 404. - d) * 0.4).clamp(0., 128.)
                }))
            .pb_2()
            .child(self.render_orb_stage(d, cx))
            .child(label);
        if let Some(choice) = self.render_pending_choice(cx) {
            body = body.child(choice);
        }
        if state == Mode::Offline && self.pending_choice.is_none() {
            let mic_missing = !self.status.mic_granted;
            body=body.child(div().id("setup-shortcut").flex().items_center().gap_2().px_3().py_2()
                .cursor_pointer().rounded_full().bg(p.accent_soft).text_sm().text_color(p.accent)
                .child(glyph(if mic_missing{"icons/microphone.svg"}else{"icons/model.svg"},p.accent,17.))
                .child(if mic_missing{"Доступ к микрофону"}else{"Открыть модели"})
                .on_click(cx.listener(move|v,_,_,cx|{
                    if mic_missing{
                        #[cfg(windows)]
                        let _=std::process::Command::new("explorer.exe").arg("ms-settings:privacy-microphone").spawn();
                        #[cfg(target_os="macos")]
                        if jarvis_core::mic_access::request()=="denied" {
                            let _=std::process::Command::new("open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone").spawn();
                        }
                        v.screen=Screen::Integrations;
                    }else{v.screen=Screen::Models;}
                    cx.notify();
                })));
        }
        body = body.child(self.render_caption());
        if let Some((kind, msg)) = &self.toast
            && matches!(kind, ToastKind::Warning | ToastKind::Error)
        {
            body = body.child(
                div()
                    .id("alert")
                    .cursor_pointer()
                    .p_2()
                    .rounded_lg()
                    .w_full()
                    .bg(p.danger_soft)
                    .text_color(p.danger)
                    .text_sm()
                    .whitespace_normal()
                    .child(msg.clone())
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.toast = None;
                        cx.notify();
                    })),
            );
        }
        #[cfg(debug_assertions)]
        if self.debug_overlay {
            body = body.child(div().text_xs().child(format!(
                "MIC {:.2}    TTS {:.2}    FFT {:.2}",
                self.visual_mic_level,
                self.visual_tts_level,
                self.link.music.get()
            )));
        }
        let dock = div()
            .flex()
            .flex_none()
            .w_full()
            .items_center()
            .justify_between()
            .children(
                [
                    ("text", "icons/keyboard.svg", "Написать"),
                    ("history", "icons/history.svg", "История"),
                    ("tasks", "icons/tasks.svg", "Задачи"),
                    ("settings", "icons/settings.svg", "Настройки"),
                ]
                .map(|(id, path, title)| {
                    div()
                        .id(id)
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .py_2()
                        .rounded_xl()
                        .cursor_pointer()
                        .hover(|s| s.bg(p.surface_hover))
                        .active(|s| s.bg(p.accent_soft))
                        .child(glyph(path, p.text_soft, 20.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.text_muted)
                                .child(title),
                        )
                        .on_click(cx.listener(move |v, _, window, cx| {
                            match id {
                                "text" => {
                                    v.sheet = Some(Sheet::Text);
                                    v.composer.update(cx, |state, cx| state.focus(window, cx));
                                }
                                "history" => v.sheet = Some(Sheet::History),
                                "tasks" => v.screen = Screen::Tasks,
                                _ => v.screen = Screen::Settings,
                            }
                            cx.notify();
                        }))
                }),
            );
        let footer = div()
            .w_full()
            .max_w(px(760.))
            .self_center()
            .flex()
            .flex_col()
            .flex_none()
            .px_4()
            .pb_3()
            .gap_2()
            .child(self.player(w, cx))
            .when(
                cfg!(any(target_os = "macos", target_os = "windows")),
                |el| el.child(self.system_bar(cx)),
            )
            .child(dock);
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(linear_gradient(180., p.bg_top, p.bg_bottom))
            .text_color(p.text)
            .child(header)
            .child(
                div()
                    .id("live-panel")
                    .flex()
                    .flex_col()
                    .items_center()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(footer);
        if let Some(sheet) = self.sheet {
            let panel = match sheet {
                Sheet::Text => self.render_text_sheet(cx),
                Sheet::Launcher => self.render_launcher_sheet(h, cx),
                Sheet::History => self.render_history_sheet(h, cx),
            };
            root = root
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .id("veil")
                        .occlude()
                        .bg(Hsla::black().opacity(0.48))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.sheet = None;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(14.))
                        .left(px(((w - 560.) / 2.).max(12.)))
                        .right(px(((w - 560.) / 2.).max(12.)))
                        .occlude()
                        .child(panel),
                );
        }
        root.into_any_element()
    }
    fn render_pill(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let mode = self.link.voice.get().unwrap_or_default().mode;
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .bg(linear_gradient(155., p.bg_top, p.bg_bottom))
            .text_color(p.text)
            .when(cfg!(target_os = "macos"), |d| d.pl(px(85.)))
            .child(self.render_orb_stage(57., cx))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
                    .child(div().text_xs().text_color(p.accent).child("J A R V I S"))
                    .child(div().text_sm().child(mode.label())),
            )
            .child(
                icon_btn("expand", "icons/expand.svg", p).on_click(cx.listener(
                    |v, _, window, cx| {
                        if v.pill_mode {
                            v.toggle_mini_mode(window, cx);
                        } else {
                            window
                                .resize(size(window.viewport_size().width.max(px(412.)), px(692.)));
                        }
                    },
                )),
            )
            .into_any_element()
    }

    fn render_models(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let cards = self.models.clone().into_iter().map(|model| {
            let name = model.name.clone();
            let title = model.title.clone();
            let role = match model.role.as_str() {
                "llm" => "Языковая модель",
                "asr" => "Распознавание речи",
                "tts" => "Синтез речи",
                _ => "Модель",
            };
            let state = self.downloads.get(&name);
            let busy = matches!(state, Some(Transfer::Running { .. }));
            let error = if let Some(Transfer::Failed(message)) = state {
                Some(message.clone())
            } else {
                None
            };
            let selected = model.role == "llm"
                && self.settings.llm_source == "local"
                && self.settings.llm_local_model == name;
            let mut bar = None;
            let status = match state {
                Some(Transfer::Running { started, pct }) => {
                    let elapsed = started.elapsed().as_secs();
                    let clock = format!("{}:{:02}", elapsed / 60, elapsed % 60);
                    match pct {
                        None => format!("Подключение · {clock}"),
                        Some(0) => format!("Получаю данные · {clock}"),
                        Some(n) => {
                            bar = Some(*n);
                            if *n == 99 {
                                format!("Завершаю · {n}% · {clock}")
                            } else {
                                format!("Загрузка · {n}% · {clock}")
                            }
                        }
                    }
                }
                Some(Transfer::Failed(_)) if !model.installed => "Загрузка не удалась".into(),
                _ if model.installed => {
                    let label = if selected {
                        match self.status.llm_status.as_str() {
                            "failed" => "Не удалось запустить",
                            "loading" => "Запускаю модель",
                            "ready" if self.status.llm_model.as_deref() == Some(&name) => {
                                "Подключена"
                            }
                            _ => "Установлена",
                        }
                    } else {
                        "Установлена"
                    };
                    format!("{label} · {} МБ", model.size_mb)
                }
                _ if model.size_mb > 0 => format!("Скачать ≈ {} МБ", model.size_mb),
                _ => "Не установлена".into(),
            };
            let note = model.note.clone().unwrap_or_default();
            let installed = model.installed;
            let model_for_download = name.clone();
            let model_for_remove = name.clone();
            let mut actions = div().flex().items_center().justify_end().gap_2().w_full();
            if busy {
                let progress = bar.map(|x| x as f32 / 100.).unwrap_or(0.);
                actions = actions.child(
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .bg(p.accent_soft)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative(progress))
                                .bg(p.accent),
                        ),
                );
            } else if installed {
                if model.role == "llm" {
                    let selected_name = name.clone();
                    let is_selected = selected && self.status.llm_status != "failed";
                    actions = actions.child(
                        Button::new(format!("select-{name}"))
                            .label(if is_selected {
                                "Выбрана"
                            } else {
                                "Использовать"
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let mut next = this.settings.clone();
                                next.llm_local_model = selected_name.clone();
                                next.llm_source = "local".into();
                                next.llm_model = selected_name.clone();
                                this.downloads.clear(&selected_name);
                                if this.settings.llm_source == "local"
                                    && this.settings.llm_local_model == selected_name
                                    && this.status.llm_status == "failed"
                                {
                                    this.backend.shared.llm_reload();
                                    cx.notify();
                                    return;
                                }
                                this.local_model_input.update(cx, |state, cx| {
                                    state.set_value(selected_name.as_str(), window, cx)
                                });
                                this.persist_settings(next, cx);
                            })),
                    );
                }
                actions = actions.child(
                    Button::new(format!("remove-{name}"))
                        .label("Удалить")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match backend::remove_model(&model_for_remove) {
                                Ok(()) => {
                                    this.downloads.clear(&model_for_remove);
                                    backend::models_status_async(&this.backend);
                                    this.notify(ToastKind::Success, "Модель удалена", cx);
                                }
                                Err(error) => this.notify(ToastKind::Error, error, cx),
                            }
                        })),
                );
            } else {
                actions = actions.child(
                    Button::new(format!("download-{name}"))
                        .primary()
                        .label(if error.is_some() {
                            "Повторить"
                        } else {
                            "Скачать"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.downloads.begin(&model_for_download) {
                                return;
                            }
                            if let Err(e) =
                                backend::download_model(&this.backend, &model_for_download)
                            {
                                this.downloads.finish(&model_for_download, Err(e));
                            }
                            cx.notify();
                        })),
                );
            }
            card(p)
                .gap_2()
                .p_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .w(px(38.))
                                .h(px(38.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_lg()
                                .border_1()
                                .border_color(p.accent.opacity(0.22))
                                .bg(p.accent_soft)
                                .child(
                                    svg()
                                        .path("icons/model.svg")
                                        .size(px(20.))
                                        .text_color(p.accent),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if error.is_some() {
                                            p.danger
                                        } else if installed || busy {
                                            p.accent
                                        } else {
                                            p.text_muted
                                        })
                                        .whitespace_normal()
                                        .child(format!("{role} · {status}")),
                                ),
                        ),
                )
                .when(!note.is_empty(), |row| {
                    row.child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .whitespace_normal()
                            .child(note),
                    )
                })
                .when_some(error, |row, message| {
                    row.child(
                        div()
                            .text_xs()
                            .whitespace_normal()
                            .text_color(p.danger)
                            .child(message),
                    )
                })
                .child(actions)
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .min_w_0()
            .child(self.page_heading(
                "РЕСУРСЫ / 03",
                "Модели",
                "Локальные LLM, распознавание речи и синтез голоса.",
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child(format!("{} элементов каталога", self.models.len())),
                    )
                    .child(
                        Button::new("refresh-model-list")
                            .compact()
                            .label("Обновить")
                            .on_click(cx.listener(|this, _, _, cx| {
                                backend::models_status_async(&this.backend);
                                this.notify(ToastKind::Info, "Каталог обновляется", cx);
                            })),
                    ),
            )
            .children(cards)
            .into_any_element()
    }

    fn render_tasks(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let section_title = |text: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(3.)).h(px(14.)).rounded_full().bg(p.accent))
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(text),
                )
        };
        let tasks = self.tasks.clone().into_iter().map(|task| {
            let id = task.id;
            let complete = task.done;
            let text = task.text.clone();
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .p_2()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55));
            row = row.child(
                Button::new(format!("task-toggle-{id}"))
                    .compact()
                    .label(if complete { "✓" } else { "○" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match backend::task_set_done(id, !complete) {
                            Ok(()) => {
                                this.tasks = backend::tasks_list();
                                cx.notify();
                            }
                            Err(error) => this.notify(ToastKind::Error, error, cx),
                        }
                    })),
            );
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(if complete { p.text_faint } else { p.text })
                    .when(complete, |el| el.line_through())
                    .child(text),
            );
            row.child(
                Button::new(format!("task-remove-{id}"))
                    .compact()
                    .label("Удалить")
                    .on_click(
                        cx.listener(move |this, _, _, cx| match backend::task_remove(id) {
                            Ok(()) => {
                                this.tasks = backend::tasks_list();
                                cx.notify();
                            }
                            Err(error) => this.notify(ToastKind::Error, error, cx),
                        }),
                    ),
            )
        });
        let timers = self.timers.clone().into_iter().map(|timer| {
            let id = timer.id;
            let label = timer.label.clone();
            let remaining = format_duration(timer.remaining_secs);
            div()
                .flex()
                .items_center()
                .gap_2()
                .p_2()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55))
                .child(
                    svg()
                        .path("icons/timer.svg")
                        .size(px(17.))
                        .text_color(p.accent),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_sm().text_color(p.text).child(label))
                        .child(div().text_xs().text_color(p.text_muted).child(remaining)),
                )
                .child(
                    Button::new(format!("timer-stop-{id}"))
                        .compact()
                        .label("Стоп")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match backend::timer_cancel(&this.backend.shared, id) {
                                Ok(()) => {
                                    this.timers = backend::timers_list(&this.backend.shared);
                                    this.notify(ToastKind::Success, "Таймер остановлен", cx);
                                }
                                Err(error) => this.notify(ToastKind::Error, error, cx),
                            }
                        })),
                )
        });
        let schedules = self.schedules.clone().into_iter().map(|schedule| {
            let id = schedule.id;
            div()
                .flex()
                .items_start()
                .gap_2()
                .p_2()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55))
                .child(
                    svg()
                        .path("icons/calendar.svg")
                        .size(px(17.))
                        .text_color(p.accent),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_sm().text_color(p.text).child(schedule.prompt))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(schedule.when),
                        ),
                )
                .child(
                    Button::new(format!("schedule-remove-{id}"))
                        .compact()
                        .label("Удалить")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if backend::schedule_remove(id) {
                                this.schedules = backend::schedule_list();
                                this.notify(ToastKind::Success, "Расписание удалено", cx);
                            } else {
                                this.notify(ToastKind::Warning, "Задача расписания не найдена", cx);
                            }
                        })),
                )
        });

        let elapsed = self.elapsed + self.stopwatch.map_or(Duration::ZERO, |t| t.elapsed());
        let watch = card(p).child(section_title("Секундомер")).child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().text_lg().text_color(p.accent).child(format!(
                    "{:02}:{:02}.{}",
                    elapsed.as_secs() / 60,
                    elapsed.as_secs() % 60,
                    elapsed.subsec_millis() / 100
                )))
                .child(
                    Button::new("sw-toggle")
                        .label(if self.stopwatch.is_some() {
                            "Пауза"
                        } else {
                            "Старт"
                        })
                        .on_click(cx.listener(|v, _, _, cx| {
                            if let Some(start) = v.stopwatch.take() {
                                v.elapsed += start.elapsed();
                            } else {
                                v.stopwatch = Some(Instant::now());
                            }
                            cx.notify();
                        })),
                )
                .child(Button::new("sw-reset").label("Сброс").on_click(cx.listener(
                    |v, _, _, cx| {
                        v.stopwatch = None;
                        v.elapsed = Duration::ZERO;
                        cx.notify();
                    },
                ))),
        );
        let mut task_panel = card(p).child(section_title("Список задач")).child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(Input::new(&self.task_input).w_full())
                .child(
                    Button::new("add-task")
                        .primary()
                        .label("Добавить")
                        .on_click(cx.listener(|this, _, window, cx| this.add_task(window, cx))),
                ),
        );
        if self.tasks.is_empty() {
            task_panel = task_panel.child(
                div()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child("Пока нет задач."),
            );
        }
        task_panel = task_panel.children(tasks);

        let timer_panel = card(p)
            .child(section_title("Таймер"))
            .child(Input::new(&self.timer_label_input))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Input::new(&self.timer_input).w(px(120.)))
                    .child(div().text_xs().text_color(p.text_muted).child("секунд"))
                    .child(
                        Button::new("start-timer")
                            .primary()
                            .label("Запустить")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_timer(window, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child("Активные таймеры"),
            )
            .children(timers);

        let schedule_panel = card(p)
            .child(section_title("Ежедневное расписание"))
            .child(Input::new(&self.schedule_prompt_input))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Input::new(&self.schedule_time_input).w(px(110.)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child("каждый день"),
                    )
                    .child(
                        Button::new("add-schedule")
                            .primary()
                            .label("Создать")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_schedule(window, cx)),
                            ),
                    ),
            )
            .children(schedules);

        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .min_w_0()
            .child(self.page_heading(
                "ПЛАНИРОВАНИЕ / 04",
                "Задачи и таймеры",
                "Планируйте дела, запускайте таймеры и задавайте расписание.",
            ))
            .child(watch)
            .child(timer_panel)
            .child(task_panel)
            .child(schedule_panel)
            .into_any_element()
    }

    fn render_activity(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let entries = self.activity.iter().map(|entry| {
            let status = match entry.kind.as_str() {
                "error" => p.danger,
                "assistant" | "action" => p.accent,
                "download" => p.text_muted,
                _ => p.text_faint,
            };
            div()
                .flex()
                .items_start()
                .gap_3()
                .p_3()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .child(div().w(px(7.)).h(px(7.)).mt_2().rounded_full().bg(status))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text)
                                        .child(
                                            entry
                                                .title
                                                .clone()
                                                .unwrap_or_else(|| entry.kind.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_faint)
                                        .whitespace_nowrap()
                                        .child(format_activity_time(entry.at)),
                                ),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.text_soft)
                                .whitespace_normal()
                                .child(entry.text.clone()),
                        )
                        .when_some(entry.detail.clone(), |row, detail| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .whitespace_normal()
                                    .child(detail),
                            )
                        }),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .min_w_0()
            .child(self.page_heading(
                "НАБЛЮДЕНИЕ / 05",
                "Журнал активности",
                "До 500 последних событий ядра хранятся локально в activity.jsonl.",
            ))
            .child(
                div().flex().justify_end().child(
                    Button::new("clear-activity")
                        .compact()
                        .label("Очистить журнал")
                        .on_click(cx.listener(|this, _, _, cx| {
                            activity::clear();
                            this.activity.clear();
                            let _ = this.backend.sender().send(UiMessage::ActivityCleared);
                            this.notify(ToastKind::Success, "Журнал очищен", cx);
                        })),
                ),
            )
            .child(
                div()
                    .id("activity-list")
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(entries),
            )
            .into_any_element()
    }

    fn render_integrations(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let plugins = self.plugins.clone().into_iter().map(|plugin| {
            let status = plugin.error.clone().unwrap_or_else(|| "Загружен".into());
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .whitespace_normal()
                                .child(plugin.name),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(if plugin.error.is_some() {
                                    p.danger
                                } else {
                                    p.accent
                                })
                                .child(status),
                        ),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.text_muted)
                        .whitespace_normal()
                        .child(plugin.description),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.text_faint)
                        .whitespace_normal()
                        .child(format!(
                            "{} · capabilities: {}",
                            plugin.source,
                            plugin.capabilities.join(", ")
                        )),
                )
        });
        #[cfg(not(target_os = "macos"))]
        let permissions = self.permissions.clone().into_iter().map(|permission| {
            div()
                .flex()
                .items_start()
                .gap_3()
                .p_3()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55))
                .child(
                    svg()
                        .path(if permission.granted {
                            "icons/shield-check.svg"
                        } else {
                            "icons/shield-alert.svg"
                        })
                        .size(px(19.))
                        .text_color(if permission.granted {
                            p.accent
                        } else {
                            p.ember
                        }),
                )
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
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(permission.title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(permission.purpose),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(if permission.granted {
                                    p.accent
                                } else {
                                    p.text_muted
                                })
                                .child(if permission.granted {
                                    "Разрешено".to_string()
                                } else {
                                    permission.remedy
                                }),
                        ),
                )
        });
        #[cfg(target_os = "macos")]
        let permission_panel = self.access_panel(cx);
        #[cfg(not(target_os = "macos"))]
        let permission_panel = self
            .panel(
                "Разрешения системы",
                "Проверка доступов, необходимых голосовому и системному контуру.",
            )
            .children(permissions);
        let telegram = self.telegram_chats.clone().into_iter().map(|chat| {
            let name = if chat.name.is_empty() {
                format!("Chat {}", chat.chat_id)
            } else {
                chat.name.clone()
            };
            let access = if chat.blocked {
                "Заблокирован"
            } else if chat.allowed {
                "Разрешён"
            } else {
                "Ожидает разрешения"
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .p_3()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(div().text_sm().text_color(p.text).child(name))
                        .child(div().text_xs().text_color(p.text_muted).child(format!(
                            "{} · {}",
                            chat.username.unwrap_or_default(),
                            access
                        ))),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .min_w_0()
            .child(self.page_heading(
                "СВЯЗЬ / 06",
                "Интеграции",
                "Разрешения, плагины Spark и Telegram.",
            ))
            .child(permission_panel)
            .child(
                self.panel(
                    "Плагины",
                    "Загруженные локальные инструменты. Ошибки загрузки показаны явно.",
                )
                .children(plugins),
            )
            .child(
                self.panel("Telegram", "Обнаруженные чаты и текущая политика доступа.")
                    .children(telegram),
            )
            .child(
                Button::new("reload-integrations")
                    .label("Обновить интеграции")
                    .on_click(cx.listener(|this, _, _, cx| {
                        #[cfg(not(target_os = "macos"))]
                        {
                            this.permissions = backend::permissions_list();
                        }
                        #[cfg(target_os = "macos")]
                        this.access.refresh();
                        this.telegram_chats = backend::telegram_chats();
                        backend::plugins_load_async(&this.backend);
                        this.notify(ToastKind::Info, "Интеграции обновляются", cx);
                    })),
            )
            .into_any_element()
    }

    fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let picker = div().flex().flex_wrap().gap_2().children(
            [
                ("yandex", "YandexGPT"),
                ("gigachat", "GigaChat"),
                ("evolution", "Cloud.ru"),
                ("openai", "OpenAI"),
                ("custom", "Другой API"),
            ]
            .map(|(id, label)| {
                let b = Button::new(format!("provider-{id}")).compact().label(label);
                let b = if self.provider == id { b.primary() } else { b };
                b.on_click(cx.listener(move |v, _, window, cx| v.choose_provider(id, window, cx)))
            }),
        );
        let field_label = |text: &'static str| div().text_xs().text_color(p.text_muted).child(text);
        let section = |title: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(3.)).h(px(14.)).rounded_full().bg(p.accent))
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(title),
                )
        };
        let toggle_row = |id: &'static str, label: &'static str, note: &'static str, on: bool| {
            let track = div()
                .flex()
                .flex_none()
                .items_center()
                .rounded_full()
                .p(px(3.))
                .w(px(42.))
                .h(px(24.))
                .bg(if on { p.accent } else { p.border_strong })
                .when(on, |d| d.justify_end())
                .child(div().rounded_full().size(px(18.)).bg(if on {
                    p.accent_ink
                } else {
                    p.text
                }));
            div()
                .flex()
                .items_center()
                .w_full()
                .gap_3()
                .py_2()
                .px_2()
                .rounded_xl()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.text)
                                .whitespace_normal()
                                .child(label),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .whitespace_normal()
                                .child(note),
                        ),
                )
                .child(
                    track
                        .id(id)
                        .cursor_pointer()
                        .hover(|d| d.opacity(0.82))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let mut next = v.settings.clone();
                            match id {
                                "toggle-tts" => next.tts_speak_answers = !next.tts_speak_answers,
                                "toggle-telegram" => next.telegram_execute = !next.telegram_execute,
                                "toggle-llm-source" => {
                                    next.llm_source = if next.llm_source == "cloud" {
                                        "local"
                                    } else {
                                        "cloud"
                                    }
                                    .into()
                                }
                                _ => return,
                            }
                            v.persist_settings(next, cx);
                        })),
                )
        };
        let nav_item = |id: &'static str, label: String, icon: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_2()
                .w_full()
                .px_2()
                .py_2()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.45))
                .hover(|style| {
                    style
                        .bg(p.surface_hover)
                        .border_color(p.accent.opacity(0.45))
                })
                .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
                .child(
                    div()
                        .w(px(26.))
                        .h(px(26.))
                        .rounded_md()
                        .bg(p.accent_soft)
                        .border_1()
                        .border_color(p.accent.opacity(0.20))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(svg().path(icon).size(px(14.)).text_color(p.accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_left()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(label),
                )
                .child(div().text_sm().text_color(p.text_faint).child("→"))
        };
        let nav_models = nav_item("settings-models", "Модели".into(), "icons/model.svg").on_click(
            cx.listener(|this, _, _, cx| {
                this.screen = Screen::Models;
                cx.notify();
            }),
        );
        let nav_tasks = nav_item(
            "settings-tasks",
            "Задачи и таймеры".into(),
            "icons/tasks.svg",
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.screen = Screen::Tasks;
            cx.notify();
        }));
        let nav_activity = nav_item(
            "settings-activity",
            "Журнал активности".into(),
            "icons/activity.svg",
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.screen = Screen::Activity;
            cx.notify();
        }));
        let nav_integrations = nav_item(
            "settings-integrations",
            "Интеграции".into(),
            "icons/integrations.svg",
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.screen = Screen::Integrations;
            cx.notify();
        }));
        let nav_dive = nav_item(
            "settings-dive",
            "Компьютерное управление".into(),
            "icons/dive.svg",
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.screen = Screen::Dive;
            cx.notify();
        }));
        let pause_label = if self.status.paused {
            "Продолжить работу ассистента".to_string()
        } else {
            "Приостановить ассистента".to_string()
        };
        let nav_pause = nav_item(
            "settings-pause",
            pause_label,
            if self.status.paused {
                "icons/shield-check.svg"
            } else {
                "icons/stop.svg"
            },
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx)));
        div().w_full().flex().flex_col().gap_3().min_w_0()
            .child(self.page_heading("УПРАВЛЕНИЕ", "Настройки", "Профиль, голос, модели и система."))
            .child(card(p)
                .child(field_label("ПАНЕЛЬ УПРАВЛЕНИЯ"))
                .child(div().flex().flex_col().gap_2()
                    .child(nav_models)
                    .child(nav_tasks)
                    .child(nav_activity)
                    .child(nav_integrations)
                    .child(nav_dive)
                    .child(nav_pause)))
            .child(card(p)
                .child(section("Профиль ассистента"))
                .child(div().text_xs().text_color(p.text_muted).child("Имя и фраза активации используются голосовым движком."))
                .child(field_label("Имя ассистента"))
                .child(Input::new(&self.assistant_input).w_full())
                .child(field_label("Слово активации"))
                .child(Input::new(&self.wake_input).w_full())
                .child(Button::new("save-profile").primary().label("Сохранить профиль")
                    .on_click(cx.listener(|this, _, _, cx| this.save_profile(cx)))))
            .child(card(p)
                .child(section("Голос и модель"))
                .child(toggle_row("toggle-tts","Озвучивать ответы","Читать ответы голосом Джарвиса",self.settings.tts_speak_answers))
                .child(toggle_row("toggle-llm-source","Облачная модель",if self.settings.llm_source=="cloud"{"Запросы получает выбранный провайдер"}else{"Ответы генерируются на этом компьютере"},self.settings.llm_source=="cloud"))
                .child(div().text_xs().text_color(p.text_muted).child(format!("Текущая модель: {}", self.status.llm_model.clone().unwrap_or_else(|| "не выбрана".into())))))
            .child(card(p)
                .child(section("Провайдеры и модели"))
                .child(div().text_xs().text_color(p.text_muted).child("Выберите провайдера, укажите ключ и сохраните модель. Для ответов через API включите «Облачная модель». Локальный профиль сохранится."))
                .child(field_label("Локальная LLM"))
                .child(Input::new(&self.local_model_input).w_full())
                .child(field_label("Облачный провайдер"))
                .child(picker)
                .when(self.provider=="custom",|card|card.child(field_label("Адрес совместимого API")).child(Input::new(&self.cloud_url_input).w_full()))
                .when(self.provider!="custom",|card|card.child(div().text_xs().text_color(p.text_muted).whitespace_normal().child(self.cloud_url_input.read(cx).value().to_string())))
                .child(field_label("API-ключ · скрыт"))
                .child(Input::new(&self.cloud_key_input).w_full())
                .when(self.provider=="gigachat",|card|card.child(field_label("GigaChat scope")).child(Input::new(&self.cloud_scope_input).w_full()))
                .when(self.provider=="yandex",|card|card.child(field_label("ID каталога Яндекса")).child(Input::new(&self.cloud_folder_input).w_full()))
                .child(field_label("Облачная модель"))
                .child(Input::new(&self.cloud_model_input).w_full())
                .child(div().flex().flex_col().gap_2().w_full()
                    .child(Button::new("fetch-cloud-models").label(if self.cloud_models_loading { "Запрашиваю…" } else { "Получить список моделей" })
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_cloud_models(cx))))
                    .child(Button::new("save-model-settings").primary().label("Сохранить модели")
                        .on_click(cx.listener(|this, _, _, cx| this.save_model_settings(cx)))))
                .child(div().flex().flex_col().gap_1().children(self.cloud_models.iter().take(30).enumerate().map(|(index, model)| {
                    let selected = model.clone();
                    Button::new(format!("choose-cloud-model-{index}")).compact().label(model.chars().take(52).collect::<String>())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.cloud_model_input.update(cx, |state, cx| state.set_value(selected.as_str(), window, cx));
                            cx.notify();
                        }))
                }))))
            .child(card(p)
                .child(section("Разрешения"))
                .child(div().text_sm().text_color(p.accent).child("Агент · Файлы только для чтения"))
                .child(div().text_xs().text_color(p.text_muted).whitespace_normal().child("Доступны поиск, чтение и открытие документов. Запись, удаление и произвольные скрипты отключены."))
                .child(toggle_row("toggle-telegram","Команды из Telegram","Выполнять запросы из разрешённых чатов",self.settings.telegram_execute))
                .child(div().text_xs().whitespace_normal().text_color(p.text_muted).child("Включайте удалённое управление только для доверенных чатов.")))
            .child(Button::new("open-data-folder").label("Открыть папку данных Jarvis")
                .on_click(cx.listener(|_, _, _, _| backend::open_path(&jarvis_core::paths::app_data_dir().display().to_string()))))
            .into_any_element()
    }

    #[cfg(not(feature = "dive"))]
    fn render_dive(&mut self, _cx: &mut Context<Self>) -> AnyElement {
        div()
            .child("Включите компонент dive при сборке jarvis-ui")
            .into_any_element()
    }
}

impl Render for JarvisView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let signal = self.link.voice.get().unwrap_or_default();
        let reduce = cx.reduce_motion();
        let input = if signal.mode.active() {
            signal.level
        } else {
            self.link.music.get()
        };
        self.frame = self.drive.animate(
            Instant::now(),
            input,
            signal.mode.motion(),
            self.orb_hover,
            self.orb_press_started.is_some(),
            reduce,
        );
        self.frame.ignition = if reduce {
            0.
        } else {
            (1. - self.intro.elapsed().as_secs_f32() / 1.35).max(0.)
        };
        self.frame.hold = self
            .orb_press_started
            .map_or(0., |t| (t.elapsed().as_secs_f32() / 0.56).min(1.));
        self.link.rotor.set(Some(self.frame));
        if !reduce && (self.pill_mode || self.screen == Screen::Overview) && self.sheet.is_none() {
            window.request_animation_frame();
        }
        crate::theme::tint(self.link.colors.get());
        let p = crate::theme::palette();
        if self.welcome && !self.pill_mode && window.viewport_size().height >= px(328.) {
            return self.render_welcome(window, cx);
        }
        if self.pill_mode || window.viewport_size().height < px(328.) {
            return self.render_pill(cx);
        }
        if self.screen == Screen::Overview {
            return self.render_overview(window, cx);
        }

        let title = self.screen.title();
        let screen_id: u32 = match self.screen {
            Screen::Overview => 0,
            Screen::Models => 1,
            Screen::Tasks => 2,
            Screen::Activity => 3,
            Screen::Integrations => 4,
            Screen::Settings => 5,
            Screen::Dive => 6,
        };
        let back = div()
            .id("management-back")
            .cursor_pointer()
            .hover(|style| style.bg(p.surface_hover).border_color(p.accent))
            .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_xl()
            .border_1()
            .border_color(p.border)
            .bg(p.surface_raised)
            .child(
                svg()
                    .path("icons/back.svg")
                    .size(px(16.))
                    .text_color(p.text_soft),
            )
            .child(div().text_xs().text_color(p.text_soft).child("Назад"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.screen = Screen::Overview;
                this.sheet = None;
                cx.notify();
            }));
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .w_full()
            .min_w_0()
            .h(px(58.0))
            .px_3()
            .py_2()
            .when(cfg!(target_os = "macos"), |d| d.pl(px(87.)))
            .bg(p.surface.opacity(0.55))
            .border_b_1()
            .border_color(p.border)
            .child(back)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .flex_1()
                    .min_w_0()
                    .text_center()
                    .text_ellipsis()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .child(title.to_string()),
            )
            .child(
                div()
                    .id("management-theme-toggle")
                    .cursor_pointer()
                    .hover(|style| style.bg(p.surface_hover).border_color(p.accent))
                    .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
                    .w(px(30.))
                    .h(px(30.))
                    .rounded_full()
                    .border_1()
                    .border_color(p.border)
                    .bg(p.surface_raised)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path(if self.dark_mode {
                                "icons/sun.svg"
                            } else {
                                "icons/moon.svg"
                            })
                            .size(px(15.))
                            .text_color(p.accent),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dark_mode = !this.dark_mode;
                        crate::theme::apply(this.dark_mode, cx);
                        cx.notify();
                    })),
            );
        let content = match self.screen {
            Screen::Overview => self.render_overview(window, cx),
            Screen::Models => self.render_models(cx),
            Screen::Tasks => self.render_tasks(cx),
            Screen::Activity => self.render_activity(cx),
            Screen::Integrations => self.render_integrations(cx),
            Screen::Settings => self.render_settings(cx),
            Screen::Dive => self.render_dive(cx),
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .bg(linear_gradient(180.0, p.bg_top, p.bg_bottom))
            .text_color(p.text)
            .child(header)
            .child(
                div()
                    .id(("management-scroll", screen_id))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .overflow_y_scroll()
                    .with_animation(
                        ("management-screen", screen_id),
                        Animation::new(Duration::from_millis(200))
                            .with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                        |element, progress| element.opacity(progress),
                    )
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(800.))
                            .self_center()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .p_3()
                            .child(content),
                    ),
            )
            .into_any_element()
    }
}

fn linear_gradient(angle: f32, from: Hsla, to: Hsla) -> Background {
    gpui_kit::linear_gradient(
        angle,
        linear_color_stop(from, 0.0),
        linear_color_stop(to, 1.0),
    )
}

fn card(p: Palette) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_2xl()
        .border_1()
        .border_color(p.border)
        .bg(p.surface)
        .shadow(vec![
            BoxShadow::new(px(0.0), px(2.0), p.shadow.opacity(0.30)).blur_radius(px(8.0)),
        ])
}

fn sheet_card(p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .w_full()
        .p_4()
        .rounded_2xl()
        .border_1()
        .border_color(p.border_strong)
        .bg(p.surface_raised)
        .shadow(vec![
            BoxShadow::new(
                px(0.0),
                px(10.0),
                p.shadow.opacity(if p.dark { 0.60 } else { 0.25 }),
            )
            .blur_radius(px(26.0)),
        ])
}

fn glyph(path: &'static str, tint: Hsla, d: f32) -> impl IntoElement {
    svg().path(path).size(px(d)).text_color(tint)
}
fn icon_btn(id: &'static str, path: &'static str, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(34.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(p.surface_hover))
        .active(|s| s.bg(p.accent_soft_strong))
        .child(glyph(path, p.text_soft, 18.))
}

fn format_activity_time(at_ms: u64) -> String {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(at_ms);
    let elapsed = now_ms.saturating_sub(at_ms) / 1000;
    if elapsed < 60 {
        "только что".to_string()
    } else if elapsed < 3600 {
        format!("{} мин назад", elapsed / 60)
    } else if elapsed < 86_400 {
        format!("{} ч назад", elapsed / 3600)
    } else {
        format!("{} дн назад", elapsed / 86_400)
    }
}

fn round_stroke(width: f32) -> PathBuilder {
    PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 4.0,
    }))
}

fn format_duration(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}
