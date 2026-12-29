use crate::{app::PanelView, notch::outline::WING, theme::ThemeColors, widgets::player::cover};
use chrono::{Datelike, Local};
use gpui_kit::*;

pub fn render(app: &PanelView, height: f32, theme: ThemeColors) -> impl IntoElement {
    let now = Local::now();
    let media = app.media;
    let active = media.has_info() || media.audio_only();
    let side = (height - 6.0).clamp(16.0, 24.0);
    let wing = || {
        div()
            .w(px(WING))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
    };
    let voice = app.voice.filter(|v| v.mode.active());
    let left = if voice.is_some() {
        wing().pl(px(6.)).child(crate::reactor::core(
            side,
            app.frame,
            theme.accent,
            theme.flare,
        ))
    } else if active {
        wing().pl(px(6.0)).child(cover(media, theme, side))
    } else {
        wing().pl(px(6.0)).child(
            div()
                .size(px(side))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.accent.opacity(0.17))
                .text_color(theme.accent)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(now.day().to_string()),
        )
    };
    // On Windows use the space between the cover and meter instead of reserving
    // an empty camera slot. The title is bounded even for long, unbroken text.
    #[cfg(windows)]
    let center = {
        let audio = app.sound.read();
        let timer = app.timer.or_else(|| media.timer_left());
        let title = if let Some(signal) = voice {
            format!("Jarvis  ·  {}", signal.mode.label())
        } else if let Some(seconds) = timer {
            format!("Таймер  {:02}:{:02}", seconds / 60, seconds % 60)
        } else if active {
            media
                .title()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| media.source_name())
                .unwrap_or("Системный звук")
                .to_owned()
        } else {
            let day = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"]
                [now.weekday().num_days_from_monday() as usize];
            if audio.muted == Some(true) {
                format!("{day}   ·   Без звука")
            } else if let Some(v) = audio.level {
                format!("{day}   ·   Звук {v}%")
            } else {
                format!("{day}   ·   Jarvis")
            }
        };
        div()
            .flex_1()
            .min_w_0()
            .px(px(3.))
            .text_center()
            .text_color(if voice.is_some() || timer.is_some() {
                theme.accent
            } else {
                theme.primary
            })
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child(title)
    };
    #[cfg(windows)]
    let right = if active && voice.is_none() {
        wing().pr(px(6.)).child(meter(app, theme))
    } else {
        wing()
            .pr(px(6.))
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.primary)
            .child(now.format("%H:%M").to_string())
    };
    #[cfg(not(windows))]
    let right = if let Some(signal) = voice {
        wing()
            .pr(px(6.))
            .text_size(px(9.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.accent)
            .child(signal.mode.label())
    } else if active {
        wing().pr(px(6.0)).child(meter(app, theme))
    } else if let Some(s) = app.timer {
        wing()
            .pr(px(6.))
            .text_size(px(10.))
            .text_color(theme.accent)
            .child(format!("{:02}:{:02}", s / 60, s % 60))
    } else {
        wing()
            .pr(px(6.0))
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.primary)
            .child(now.format("%H:%M").to_string())
    };
    let row = div()
        .size_full()
        .flex()
        .flex_row()
        .justify_between()
        .items_center()
        .child(left);
    #[cfg(windows)]
    let row = row.child(center);
    row.child(right)
}

fn meter(app: &PanelView, theme: ThemeColors) -> impl IntoElement {
    let media = app.media;
    let base = div()
        .relative()
        .w(px(32.0))
        .h(px(18.0))
        .flex()
        .items_center()
        .justify_center();
    if media.muted() {
        return base
            .text_color(theme.accent)
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child("MUTE");
    }
    let playing = if media.audio_only() {
        1.0
    } else {
        app.pause_mix
    };
    let layer = |opacity| {
        div()
            .absolute()
            .left_0()
            .top_0()
            .size_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .opacity(opacity)
    };
    let mut row = layer(app.eq_mix).gap(px(2.0));
    let bands = media.bands();
    let edges = [0, 10, 19, 28, 37, 46, bands.len()];
    for (index, pair) in edges.windows(2).enumerate() {
        let peak = bands[pair[0]..pair[1]].iter().copied().fold(0.0, f32::max);
        let height = 3.0 + 15.0 * (peak * peak * 1.35).min(1.0);
        let tint = theme.spectrum(index as f32 / 5.0);
        row = row.child(div().w(px(2.6)).h(px(height)).rounded_full().bg(tint));
    }
    base.child(row)
        .child(
            layer(1.0 - playing).gap(px(3.0)).children(
                (0..2).map(|_| div().w(px(3.5)).h(px(12.0)).rounded_full().bg(theme.accent)),
            ),
        )
        .child(
            layer((playing - app.eq_mix).max(0.0))
                .child(div().size(px(7.0)).rounded_full().bg(theme.accent)),
        )
}
