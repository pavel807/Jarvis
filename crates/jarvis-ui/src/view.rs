//! Main Jarvis desktop view.
//!
//! Presentation is kept here; all engine operations are delegated to
//! `backend`, which in turn uses the public `jarvis-core` API.

mod activity_log;
mod controls;
mod events;
mod integrations;
mod models;
mod navigation;
mod orb;
mod overview;
mod player;
mod preferences;
mod sheets;
mod tasks;
mod welcome;
use welcome::Launch;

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
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sheet {
    Text,
    History,
    PcCommands,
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

/// The view owns the handles so animated renders never reset a drag or share
/// the position of two different sheets.
#[derive(Default)]
struct Scrolls {
    pages: [ScrollHandle; 7],
    history: ScrollHandle,
    commands: ScrollHandle,
    launcher: ScrollHandle,
}
impl Scrolls {
    fn current(&self, screen: Screen, sheet: Option<Sheet>) -> Option<&ScrollHandle> {
        match sheet {
            Some(Sheet::Text) => None,
            Some(Sheet::History) => Some(&self.history),
            Some(Sheet::PcCommands) => Some(&self.commands),
            Some(Sheet::Launcher) => Some(&self.launcher),
            None => Some(&self.pages[screen as usize]),
        }
    }
}

fn scroll_frame(handle: &ScrollHandle, content: impl IntoElement, p: Palette) -> Div {
    use gpui_kit::base::{Scrollbar, ScrollbarMode};
    let bar = Scrollbar::vertical(handle)
        .mode(if cfg!(windows) {
            ScrollbarMode::Always
        } else {
            ScrollbarMode::Hover
        })
        .styles(|style| {
            style
                .track(|s| {
                    s.width(px(14.))
                        .bg(p.surface_inset.opacity(0.35))
                        .border_color(p.border.opacity(0.4))
                })
                .track_hover(|s| s.bg(p.surface_inset))
                .thumb(|s| {
                    s.width(px(7.))
                        .inset(px(3.))
                        .radius(px(6.))
                        .min_length(px(30.))
                        .bg(p.text_soft.opacity(0.62))
                })
                .thumb_hover(|s| s.width(px(9.)).inset(px(2.)).bg(p.accent))
                .thumb_active(|s| s.width(px(9.)).inset(px(2.)).bg(p.accent_active))
        });
    div()
        .relative()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .min_h_0()
        .child(content)
        .child(bar)
}

pub struct JarvisView {
    #[cfg(target_os = "macos")]
    access: access::Setup,
    #[cfg(feature = "dive")]
    dive: Entity<dive::Panel>,
    link: Link,
    scrolls: Scrolls,
    media_queue: std::collections::VecDeque<(Transport, Instant)>,
    frame: Frame,
    drive: Drive,
    intro: Instant,
    launch: Launch,
    voice_checked: bool,
    user_input: Entity<InputState>,
    last_mic: Instant,
    last_tts: Instant,
    stopwatch: Option<Instant>,
    elapsed: Duration,
    backend: Backend,
    ptt: std::sync::Arc<ptt::PttState>,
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
    local_model_choice: String,
    local_picker_open: bool,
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
        #[cfg(any(windows, target_os = "macos"))]
        {
            use jarvis_island::sound;
            jarvis_core::core::pc::install_sound(
                sound::system_sound,
                sound::change_volume,
                sound::system_mute,
            );
        }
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
        let user_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Ваше имя")
                .default_value(settings.user_name.clone())
        });
        let user_subscription =
            cx.subscribe_in(&user_input, window, |view, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && view.launch == Launch::Name {
                    view.confirm_name(window, cx);
                }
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
        let local_model_choice = settings.llm_local_model.clone();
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
                        ptt::invalidate(&view.ptt);
                        view.voice_processing = true;
                        view.backend.send_chat(&prompt);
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
        let owner = window.window_handle();
        let debug_subscription = cx.observe_keystrokes(move |view, event, window, cx| {
            if window.window_handle() != owner {
                return;
            }
            let modifiers = event.keystroke.modifiers;
            let key = event.keystroke.key.to_ascii_lowercase();
            if view.launch != Launch::Done {
                if key == "escape" {
                    view.finish_welcome(window, cx);
                }
                return;
            }
            if !modifiers.control
                && !modifiers.platform
                && !modifiers.alt
                && !modifiers.shift
                && matches!(
                    key.as_str(),
                    "pageup" | "pagedown" | "page-up" | "page-down"
                )
                && !view.pill_mode
                && let Some(h) = view.scrolls.current(view.screen, view.sheet)
            {
                let position = h.offset();
                let next = layout::page_offset(
                    position.y.as_f32(),
                    h.max_offset().y.as_f32(),
                    h.bounds().size.height.as_f32(),
                    key.ends_with("down"),
                );
                h.set_offset(point(position.x, px(next)));
                cx.notify();
                return;
            }
            if cfg!(windows)
                && modifiers.alt
                && key == "left"
                && !modifiers.control
                && !modifiers.shift
            {
                if view.sheet.is_some() {
                    view.sheet = None;
                } else {
                    view.screen = Screen::Overview;
                }
                cx.notify();
                return;
            }
            if key == "escape" {
                jarvis_core::dive::cancel();
                #[cfg(feature = "dive")]
                if view.screen == Screen::Dive {
                    view.dive.update(cx, |panel, cx| {
                        panel.stop();
                        cx.notify();
                    });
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
            if key == "k"
                && (if cfg!(windows) {
                    modifiers.control
                } else {
                    modifiers.platform
                })
                && !modifiers.shift
                && !modifiers.alt
            {
                view.screen = Screen::Overview;
                view.sheet = Some(Sheet::Launcher);
                cx.notify();
            }
        });
        let _subscriptions = vec![input_subscription, user_subscription, debug_subscription];

        backend.refresh_models();
        backend::plugins_load_async(&backend);

        let was_speaking = backend.speaking();
        let dark_mode = crate::theme::is_dark();
        let close = backend.shared_handle();
        window.on_window_should_close(cx, move |_, _| backend::quit_now(Some(&close)));
        let mut view = Self {
            #[cfg(feature = "dive")]
            dive: cx.new(|cx| dive::Panel::new(window, backend.shared_handle(), cx)),
            link,
            scrolls: Scrolls::default(),
            media_queue: Default::default(),
            frame: Frame::default(),
            drive: Drive::default(),
            intro: Instant::now(),
            launch: Launch::new(pill_mode, cx.reduce_motion()),
            voice_checked: false,
            user_input,
            last_mic: Instant::now(),
            last_tts: Instant::now(),
            stopwatch: None,
            elapsed: Duration::ZERO,
            backend,
            ptt: Default::default(),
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
            local_model_choice,
            local_picker_open: false,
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
                        if view.launch == Launch::Done
                            && (view.screen == Screen::Overview || view.pill_mode)
                        {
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

        view.timers = view.backend.timers_list();
        view
    }

    fn show_island(&self, _page: usize, _cx: &mut Context<Self>) {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.link.request().set(Some(PanelRequest::Show(_page)));
            if !self.link.visible().get() {
                jarvis_island::open(_cx, self.link.clone());
            }
        }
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

    #[cfg(feature = "dive")]
    fn render_dive(&self, _cx: &mut Context<Self>) -> AnyElement {
        self.dive.clone().into_any_element()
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
        let signal = self.link.voice().get().unwrap_or_default();
        let reduce = cx.reduce_motion();
        let input = if signal.mode.active() {
            signal.level
        } else {
            self.link.music().get()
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
        self.link.rotor().set(Some(self.frame));
        if self.launch == Launch::Done
            && !reduce
            && (self.pill_mode || self.screen == Screen::Overview)
            && self.sheet.is_none()
        {
            window.request_animation_frame();
        }
        crate::theme::tint(self.link.colors().get());
        let p = crate::theme::palette();
        if self.launch != Launch::Done && !self.pill_mode {
            return self.render_welcome(window, cx);
        }
        if self.pill_mode || window.viewport_size().height < px(328.) {
            return self.render_pill(cx);
        }
        if self.screen == Screen::Overview {
            return self.render_overview(window, cx);
        }

        let title = self.screen.title();
        let screen_id = self.screen as u32;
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
            .flex_none()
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
        let handle = &self.scrolls.pages[self.screen as usize];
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
                scroll_frame(
                    handle,
                    div()
                        .id(("management-scroll", screen_id))
                        .track_scroll(handle)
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
                                .pr(px(20.))
                                .child(content),
                        ),
                    p,
                )
                .flex_1(),
            )
            .into_any_element()
    }
}

fn page_heading(eyebrow: &str, title: &str, description: &str) -> impl IntoElement {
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
                    BoxShadow::new(px(0.0), px(2.0), p.shadow.opacity(0.30)).blur_radius(px(6.0)),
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
