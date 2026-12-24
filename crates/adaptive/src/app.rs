use crate::{
    bridge::{Link, Signal},
    orbit::{Drive, Frame, music_energy},
};
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::time::{Duration, Instant};

use crate::calendar::state::CalendarState;
use crate::island::{animations, collapsed, expanded};
use crate::media::now_playing::MediaState;
use crate::notch::{metrics, outline::Outline, shape::NotchShape, window as native};
use crate::theme::{Palette, ThemeColors};

pub struct IslandApp {
    pub calendar: animations::Crossfade<CalendarState>,
    pub media: MediaState,
    pub palette: Palette,
    idle: Palette,
    pub pinned: bool,
    pub page: usize,
    pub link: Link,
    pub frame: Frame,
    pub colors: ThemeColors,
    drive: Drive,
    pub studio: Option<AnyWindowHandle>,
    pub remote_mix: f32,
    pub auto_mix: f32,
    compact: Outline,
    visible: Outline,
    panel: animations::Panel,
    accepts_mouse: bool,
    pub buttons: animations::Buttons,
    pub pause_mix: f32,
    pub eq_mix: f32,
}

impl IslandApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, link: Link) -> Self {
        let compact = metrics::compact();
        // The native backing window never moves. While clicks pass through
        // AppKit doesn't deliver mouse moves, so sample the live pointer.
        // This timer never animates the UI or repaints a stationary island.
        native::pass_through(window, true);
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let mut delay = 12;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let Ok(Ok(next)) = cx.update_window(handle, |_, window, cx| {
                    this.update(cx, |app, cx| app.pointer_changed(window, cx))
                }) else {
                    break;
                };
                delay = next;
            }
        })
        .detach();

        let (mut media, changes, art) = MediaState::new();
        media.refresh();
        let receiver = changes.clone();
        cx.on_release(move |_, _| {
            receiver.close();
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Ok(result) = art.recv().await {
                if this
                    .update(cx, |app, cx| {
                        if app.media.apply_art(result) {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while changes.recv().await.is_ok() {
                if this
                    .update(cx, |this, cx| {
                        this.media.refresh();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // A quiet stream, a paused session and the clock do not need a
        // full layout pass on every sample. Animation frames run separately.
        cx.spawn(async move |this, cx| {
            let mut last_state = None;
            let mut voice = None;
            let mut progress_at = Instant::now();
            loop {
                let Ok(delay) = this.update(cx, |this, cx| {
                    if let Some(page) = this.link.request.take() {
                        match page {
                            crate::bridge::PanelRequest::Show(tab) => {
                                this.pinned = true;
                                this.page = tab.min(2);
                            }
                            crate::bridge::PanelRequest::Collapse => this.pinned = false,
                        }
                        this.panel.pointer(this.pinned, Instant::now());
                        cx.notify();
                    }
                    if let Some(action) = this.link.transport.borrow_mut().pop_front() {
                        use crate::bridge::Transport;
                        match action {
                            Transport::Play => this.media.play(),
                            Transport::Pause => this.media.pause(),
                            Transport::Skip(delta) => this.media.skip(f64::from(delta)),
                            Transport::Toggle => this.media.toggle(),
                            Transport::Next => this.media.next(),
                            Transport::Previous => this.media.previous(),
                        }
                    }
                    this.media.check_timer();
                    let live = this.media.live();
                    let bands_changed = live && this.media.update_bands();
                    let open = this.panel.open();
                    let progress = open && this.media.is_playing();
                    let clock = chrono::Utc::now().timestamp().div_euclid(60);
                    let state = (
                        clock,
                        this.link.timer.get(),
                        this.link.sound.read(),
                        this.media.timer_left(),
                        this.media.message().is_some(),
                    );
                    let signal = this.link.voice.get();
                    let changed = signal != voice;
                    voice = signal;
                    let rotary = (open && this.page == 0
                        || this.studio.is_some()
                        || signal.is_some_and(|s| s.mode.active()))
                        && !cx.reduce_motion();
                    if rotary
                        || changed
                        || bands_changed
                        || last_state != Some(state)
                        || (progress && progress_at.elapsed() >= Duration::from_millis(190))
                    {
                        cx.notify();
                        progress_at = Instant::now();
                    }
                    last_state = Some(state);
                    if live || rotary || signal.is_some() {
                        33
                    } else if progress {
                        200
                    } else {
                        500
                    }
                }) else {
                    break;
                };
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
            }
        })
        .detach();

        Self {
            calendar: animations::Crossfade::new(CalendarState::today()),
            media,
            palette: Palette::load(),
            idle: Palette::idle(),
            pinned: false,
            page: 0,
            link,
            frame: Frame::default(),
            colors: Palette::default().colors(),
            drive: Drive::default(),
            studio: None,
            remote_mix: 0.0,
            auto_mix: 1.0,
            compact,
            visible: compact,
            panel: animations::Panel::default(),
            accepts_mouse: false,
            buttons: animations::Buttons::default(),
            pause_mix: 0.0,
            eq_mix: 0.0,
        }
    }

    pub fn change_month(&mut self, change: impl FnOnce(&mut CalendarState)) {
        let mut next = self.calendar.current;
        change(&mut next);
        if next != self.calendar.current {
            self.calendar.replace(next);
        }
    }

    fn pointer_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> u64 {
        // During retraction the shrinking wings must not reopen the panel.
        let hit = if self.panel.open() {
            self.visible
        } else {
            self.compact
        };
        let pointer = native::pointer(window);
        let inside = pointer.is_some_and(|(x, y)| hit.contains(x, y));
        if self.accepts_mouse != inside {
            native::pass_through(window, !inside);
            self.accepts_mouse = inside;
            if !inside {
                self.buttons.release_all();
                self.media.preview = None;
                cx.notify();
            }
        }
        if self.panel.pointer(inside || self.pinned, Instant::now()) {
            cx.notify();
        }
        if inside {
            16 // catch exit even when the OS stops forwarding motion
        } else if (self.panel.open() && !self.pinned)
            || pointer.is_some_and(|(x, y)| x.abs() < 380.0 && (-50.0..350.0).contains(&y))
        {
            8
        } else {
            24
        }
    }
}

impl Render for IslandApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let reduce = cx.reduce_motion();
        let frame = self.panel.frame(now, reduce);
        let buttons_moving = self.buttons.frame(now, reduce);
        let meter_moving = self.media.animate_bands(now, reduce);
        let cover_moving = self.media.artwork.frame(now, reduce);
        let calendar_moving = self.calendar.frame(now, reduce);
        if frame.moving
            || buttons_moving
            || meter_moving
            || cover_moving
            || calendar_moving
            || (!reduce && (frame.content > 0. && self.page == 0 || self.studio.is_some()))
        {
            window.request_animation_frame();
        }
        let automatic = self.palette == Palette::Auto;
        let palette = if automatic {
            self.media.theme(self.idle.colors())
        } else {
            self.palette.colors()
        };
        let theme = palette.animated("island", window, cx);
        self.colors = theme;
        self.link.colors.set(Some((theme.accent, theme.flare)));
        let energy = if self.media.muted() {
            0.0
        } else {
            music_energy(&self.media.bands())
        };
        self.link.music.set(energy);
        if self.link.voice.get().is_some() {
            let m = &self.media;
            let mut slot = self.link.track.borrow_mut();
            if m.has_info() {
                let name = m.title().unwrap_or("Сейчас играет");
                let artist = m.artist().or(m.source_name()).unwrap_or(if cfg!(windows) {
                    "Windows"
                } else {
                    "macOS"
                });
                let art = m.artwork.current.as_ref().map(|x| x.cover.clone());
                let changed = slot.as_ref().is_none_or(|t| {
                    t.title != name
                        || t.artist != artist
                        || t.playing != m.is_playing()
                        || t.seekable != (m.duration() > 0.)
                        || match (&t.art, &art) {
                            (Some(a), Some(b)) => !std::sync::Arc::ptr_eq(a, b),
                            (None, None) => false,
                            _ => true,
                        }
                });
                if changed {
                    *slot = Some(crate::bridge::Track {
                        title: name.into(),
                        artist: artist.into(),
                        art,
                        playing: m.is_playing(),
                        seekable: m.duration() > 0.,
                    });
                }
            } else {
                *slot = None;
            }
        }
        let Signal { mode, level } = self.link.voice.get().unwrap_or_default();
        let input = if mode.active() { level } else { energy };
        // A minimized main window must not freeze the overlay's animation.
        let (over, down) = self.buttons.values("island-rotor");
        self.frame = self
            .drive
            .animate(now, input, mode.motion(), over > 0.15, down > 0.1, reduce);
        if let Some(shared) = self.link.rotor.get() {
            self.frame.ignition = shared.ignition;
        }
        self.auto_mix = transition(
            "auto-backdrop-mix",
            if automatic { 1.0 } else { 0.0 },
            Transition::new(Duration::from_millis(220)),
            window,
            cx,
        );
        self.remote_mix = transition(
            "remote",
            self.page as f32,
            Transition::new(Duration::from_millis(185)),
            window,
            cx,
        );
        self.pause_mix = transition(
            "play-pause",
            if self.media.is_playing() { 1.0 } else { 0.0 },
            Transition::new(Duration::from_millis(135)),
            window,
            cx,
        );
        self.eq_mix = transition(
            "waveform",
            if self.media.live() { 1.0 } else { 0.0 },
            Transition::new(Duration::from_millis(165)),
            window,
            cx,
        );
        let p = frame.p;
        let c = self.compact;
        let s = c.at(p);
        self.visible = s;
        if frame.moving {
            cx.defer_in(window, |app, window, cx| {
                app.pointer_changed(window, cx);
            });
        }

        let left = (window.viewport_size().width - px(s.width)) / 2.0;
        let rect = Bounds::new(point(left, px(0.0)), size(px(s.width), px(s.height)));
        let surface = surface(s, rect, p, theme);
        let open = c.at(1.0);
        // Keep the rectangular content mask inside the curved sides while opening.
        let inset = px(s.ear);
        let inside = div()
            .absolute()
            .left(left + inset)
            .top_0()
            .w(rect.size.width - inset * 2.0)
            .h(rect.size.height - px((s.bottom - 8.0) * p))
            .overflow_hidden()
            .when(frame.compact > 0.0, |el| {
                el.child(
                    div()
                        .absolute()
                        .left(-inset)
                        .top_0()
                        .w(px(s.width))
                        .h(px(c.height))
                        .opacity(frame.compact)
                        .child(collapsed::render(self, c.height, theme)),
                )
            })
            .when(frame.content > 0.0 || frame.moving, |el| {
                el.child(
                    div()
                        .absolute()
                        .left(px((s.width - open.width) * 0.5) - inset)
                        .top(px(-7.0 * (1.0 - frame.content)))
                        .w(px(open.width))
                        .h(px(open.height))
                        .opacity(frame.content)
                        .child(expanded::render(self, c.height, theme, p, cx)),
                )
            });

        // The overlay only supplies events (including native window exits).
        // Event positions and the overlay's rectangular hover flag are never
        // used as evidence that the actual island has been entered.
        div()
            .relative()
            .size_full()
            .id("island-events")
            .on_mouse_move(cx.listener(|app, _, window, cx| {
                app.pointer_changed(window, cx);
            }))
            .on_hover(cx.listener(|app, _, window, cx| {
                app.pointer_changed(window, cx);
            }))
            .child(surface)
            .child(inside)
    }
}

fn surface(s: Outline, rect: Bounds<Pixels>, p: f32, theme: ThemeColors) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            NotchShape {
                rect: bounds,
                ear_radius: px(s.ear),
                bottom_radius: px(s.bottom),
                color: theme.surface_top,
                shadow: theme.shadow.opacity(p),
            }
            .paint(window);
        },
    )
    .absolute()
    .left(rect.origin.x)
    .top_0()
    .w(rect.size.width)
    .h(rect.size.height)
}
