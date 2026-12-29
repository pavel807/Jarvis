use crate::{
    bridge::{Link, Signal, Transport},
    orbit::{Drive, Frame, music_energy},
};
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::time::{Duration, Instant};

use crate::animations;
use crate::calendar::state::CalendarState;
use crate::media::now_playing::{MediaState, Scrub};
use crate::notch::{metrics, outline::Outline, shape::NotchShape, window as native};
use crate::theme::{Palette, ThemeColors};

type Content = fn(&PanelView, animations::Frame, Bounds<Pixels>, &mut Context<IslandApp>) -> Div;

pub struct PanelView<'a> {
    pub media: &'a MediaState,
    pub buttons: &'a animations::Buttons,
    pub months: (Option<CalendarState>, CalendarState, f32),
    pub voice: Option<Signal>,
    pub timer: Option<u64>,
    pub sound: &'a crate::sound::Sound,
    pub palette: Palette,
    pub pinned: bool,
    pub page: usize,
    pub frame: Frame,
    pub colors: ThemeColors,
    pub remote_mix: f32,
    pub auto_mix: f32,
    pub pause_mix: f32,
    pub eq_mix: f32,
    pub compact: Outline,
    pub visible: Outline,
}

pub struct IslandApp {
    content: Content,
    calendar: animations::Crossfade<CalendarState>,
    media: MediaState,
    palette: Palette,
    idle: Palette,
    pinned: bool,
    page: usize,
    link: Link,
    frame: Frame,
    colors: ThemeColors,
    drive: Drive,
    studio: Option<AnyWindowHandle>,
    remote_mix: f32,
    auto_mix: f32,
    compact: Outline,
    visible: Outline,
    panel: animations::Panel,
    accepts_mouse: bool,
    #[cfg(windows)]
    mask: native::IslandMask,
    #[cfg(windows)]
    docked: bool,
    buttons: animations::Buttons,
    pause_mix: f32,
    eq_mix: f32,
}

impl IslandApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, link: Link, content: Content) -> Self {
        let compact = metrics::compact();
        // The native backing window never moves. While clicks pass through
        // AppKit doesn't deliver mouse moves, so sample the live pointer.
        // This timer never animates the UI or repaints a stationary island.
        #[cfg(not(windows))]
        native::pass_through(window, true);
        #[cfg(windows)]
        let mask = {
            let mut mask = native::IslandMask::default();
            sync_mask(&mut mask, window, compact);
            mask
        };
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
                    if let Some(page) = this.link.request().take() {
                        match page {
                            crate::bridge::PanelRequest::Show(tab) => {
                                #[cfg(windows)]
                                {
                                    this.docked = false;
                                }
                                this.pinned = true;
                                this.select_page(tab);
                            }
                            crate::bridge::PanelRequest::Collapse => this.pinned = false,
                        }
                        this.panel.pointer(this.pinned, Instant::now());
                        cx.notify();
                    }
                    if let Some(action) = this.link.transport().borrow_mut().pop_front() {
                        this.transport(action);
                    }
                    this.media.check_timer();
                    let live = this.media.live();
                    let bands_changed = live && this.media.update_bands();
                    let open = this.panel.open();
                    let progress = open && this.media.is_playing();
                    let clock = chrono::Utc::now().timestamp().div_euclid(60);
                    let state = (
                        clock,
                        this.link.timer().get(),
                        this.link.sound().read(),
                        this.media.timer_left(),
                        this.media.message().is_some(),
                    );
                    let signal = this.link.voice().get();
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
            content,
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
            #[cfg(windows)]
            mask,
            #[cfg(windows)]
            docked: false,
            buttons: animations::Buttons::default(),
            pause_mix: 0.0,
            eq_mix: 0.0,
        }
    }

    pub fn view(&self) -> PanelView<'_> {
        PanelView {
            media: &self.media,
            buttons: &self.buttons,
            months: self.calendar.layers(|month| *month),
            voice: self.link.voice().get(),
            timer: self.link.timer().get(),
            sound: self.link.sound(),
            palette: self.palette,
            pinned: self.pinned,
            page: self.page,
            frame: self.frame,
            colors: self.colors,
            remote_mix: self.remote_mix,
            auto_mix: self.auto_mix,
            pause_mix: self.pause_mix,
            eq_mix: self.eq_mix,
            compact: self.compact,
            visible: self.visible,
        }
    }

    pub fn change_month(&mut self, change: impl FnOnce(&mut CalendarState)) {
        self.calendar.edit(change);
    }

    pub fn show_today(&mut self) {
        self.page = 1;
        self.change_month(|cal| *cal = CalendarState::today());
    }

    pub fn select_page(&mut self, page: usize) {
        self.page = page.min(2);
    }

    pub fn select_palette(&mut self, palette: Palette) {
        self.palette = palette;
        palette.save();
    }

    pub fn toggle_pin(&mut self) {
        self.pinned = !self.pinned;
    }

    pub fn studio(&self) -> Option<AnyWindowHandle> {
        self.studio
    }

    pub fn attach_studio(&mut self, handle: AnyWindowHandle, cx: &mut Context<Self>) {
        self.studio = Some(handle);
        cx.notify();
    }

    pub fn detach_studio(&mut self) {
        self.studio = None;
    }

    pub fn hover(&mut self, id: &'static str, over: bool) {
        self.buttons.hover(id, over);
    }
    pub fn press(&mut self, id: &'static str, held: bool) {
        self.buttons.press(id, held);
    }

    pub fn transport(&self, action: Transport) {
        self.media.transport(action);
    }

    pub fn toggle_eq(&mut self) {
        self.media.toggle_eq();
    }
    pub fn toggle_mute(&mut self) {
        self.media.toggle_mute();
    }
    pub fn cycle_source(&mut self) {
        self.media.cycle();
    }
    pub fn set_timer(&mut self, minutes: u32) {
        self.media.set_timer(minutes);
    }

    pub fn copy_track(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.media.track_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.media.copied();
            cx.notify();
        }
    }

    pub fn scrub(&mut self, action: Scrub, cx: &mut Context<Self>) {
        if self.media.scrub(action) {
            cx.notify();
        }
    }

    pub fn change_sound(&self, change: crate::sound::Change) {
        self.link.sound().send(change);
    }
    pub fn send(&self, action: crate::bridge::Action) {
        self.link.send(action);
    }
    pub fn integrated(&self) -> bool {
        self.link.voice().get().is_some()
    }

    pub fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.integrated() {
            self.link.closed();
            window.remove_window();
        } else {
            cx.quit();
        }
    }

    #[cfg(windows)]
    pub fn dock(&mut self) {
        self.pinned = false;
        self.docked = true;
        self.buttons.release_all();
        self.media.scrub(Scrub::Cancel);
        self.link.request().set(None);
    }

    fn pointer_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> u64 {
        // During retraction the shrinking wings must not reopen the panel.
        let hit = if self.panel.open() {
            self.visible
        } else {
            self.compact
        };
        #[cfg(windows)]
        let hit = if self.docked { self.visible } else { hit };
        let pointer = native::pointer(window);
        let inside = pointer.is_some_and(|(x, y)| hit.contains(x, y));
        if self.accepts_mouse != inside {
            #[cfg(not(windows))]
            native::pass_through(window, !inside);
            self.accepts_mouse = inside;
            if !inside {
                self.buttons.release_all();
                self.media.scrub(Scrub::Cancel);
                cx.notify();
            }
        }
        let wants_panel = inside || self.pinned;
        #[cfg(windows)]
        let wants_panel = wants_panel && !self.docked;
        if self.panel.pointer(wants_panel, Instant::now()) {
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

#[cfg(windows)]
fn sync_mask(mask: &mut native::IslandMask, window: &Window, s: Outline) -> bool {
    mask.sync(window, [s.width, s.height, s.ear, s.bottom], |w, scale| {
        s.polygon(w, scale)
    })
}

impl Render for IslandApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let reduce = cx.reduce_motion();
        let frame = self.panel.frame(now, reduce);
        let buttons_moving = self.buttons.frame(now, reduce);
        let meter_moving = self.media.animate_bands(now, reduce);
        let cover_moving = self.media.animate_artwork(now, reduce);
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
        self.link.colors().set(Some((theme.accent, theme.flare)));
        let energy = if self.media.muted() {
            0.0
        } else {
            music_energy(&self.media.bands())
        };
        self.link.music().set(energy);
        if self.link.voice().get().is_some() {
            let m = &self.media;
            let mut slot = self.link.track().borrow_mut();
            if m.has_info() {
                let name = m.title().unwrap_or("Сейчас играет");
                let artist = m.artist().or(m.source_name()).unwrap_or(if cfg!(windows) {
                    "Windows"
                } else {
                    "macOS"
                });
                let art = m.cover_image();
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
        let Signal { mode, level } = self.link.voice().get().unwrap_or_default();
        let input = if mode.active() { level } else { energy };
        // A minimized main window must not freeze the overlay's animation.
        let (over, down) = self.buttons.values("island-rotor");
        self.frame = self
            .drive
            .animate(now, input, mode.motion(), over > 0.15, down > 0.1, reduce);
        if let Some(shared) = self.link.rotor().get() {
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
        #[cfg(windows)]
        let folded = transition(
            "windows-edge",
            if self.docked { 1. } else { 0. },
            Transition::new(Duration::from_millis(if reduce { 1 } else { 190 })),
            window,
            cx,
        );
        #[cfg(windows)]
        let s = s.docked(folded);
        self.visible = s;
        // The native region follows each *painted* frame, not the last pointer sample.
        #[cfg(windows)]
        if !sync_mask(&mut self.mask, window, s) {
            // Do not leave an invisible rectangular window above other applications.
            self.link.closed();
            eprintln!("Не удалось ограничить контур Island в Windows. Закрываю панель.");
            window.remove_window();
        }
        if frame.moving {
            cx.defer_in(window, |app, window, cx| {
                app.pointer_changed(window, cx);
            });
        }

        let left = (window.viewport_size().width - px(s.width)) / 2.0;
        let rect = Bounds::new(point(left, px(0.0)), size(px(s.width), px(s.height)));
        let surface = surface(s, rect, p, theme);
        let inside = (self.content)(&self.view(), frame, rect, cx);

        #[cfg(windows)]
        let inside = if self.docked {
            let w = (s.width - 20.).max(4.).min(48.);
            div()
                .id("restore-island")
                .absolute()
                .left(left)
                .top_0()
                .w(px(s.width))
                .h(px(s.height))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(div().w(px(w)).h(px(2.)).rounded_full().bg(theme.accent))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.docked = false;
                    app.panel.pointer(true, Instant::now());
                    cx.notify();
                }))
                .into_any_element()
        } else {
            inside.opacity(1. - folded.clamp(0., 1.)).into_any_element()
        };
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
                shadow: theme.shadow.opacity(if cfg!(windows) { 0. } else { p }),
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
