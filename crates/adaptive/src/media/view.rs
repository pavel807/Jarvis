use crate::{
    app::IslandApp,
    media::now_playing::MediaState,
    theme::ThemeColors,
    widgets::custom_button::{Icon, button, control},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub fn render(
    app: &IslandApp,
    theme: ThemeColors,
    cx: &mut Context<IslandApp>,
) -> impl IntoElement + use<> {
    let media = &app.media;
    let playing = media.is_playing();
    let (label, icon) = if playing {
        ("Пауза", Icon::Pause)
    } else {
        ("Воспроизвести", Icon::Play)
    };
    let jump = |id: &'static str, text: &'static str, label: &'static str, delta: f64| {
        let (hover, press) = app.buttons.values(id);
        button(id, cx)
            .accessibility_label(label)
            .w(px(37.0))
            .h(px(32.0))
            .rounded_full()
            .bg(theme.active.opacity(0.5 * hover + 0.5 * press))
            .text_color(theme.secondary.blend(theme.primary.opacity(hover)))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(12.0))
            .child(text)
            .on_click(cx.listener(move |app, _, _, _| app.media.skip(delta)))
    };
    let controls = if media.has_info() {
        let seekable = media.duration() > 0.0;
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(if seekable { 11.0 } else { 16.0 }))
            .when(seekable, |el| {
                el.child(jump("back-ten", "−10", "Назад на 10 секунд", -10.0))
            })
            .child(
                control(
                    "previous",
                    "Предыдущий трек",
                    Icon::Previous,
                    theme,
                    app,
                    cx,
                )
                .on_click(cx.listener(|app, _, _, _| app.media.previous())),
            )
            .child(
                control("play", label, icon, theme, app, cx)
                    .on_click(cx.listener(|app, _, _, _| app.media.toggle())),
            )
            .child(
                control("next", "Следующий трек", Icon::Next, theme, app, cx)
                    .on_click(cx.listener(|app, _, _, _| app.media.next())),
            )
            .when(seekable, |el| {
                el.child(jump("ahead-ten", "+10", "Вперёд на 10 секунд", 10.0))
            })
    } else {
        audio_controls(app, theme, cx)
    };
    let wash = |image, alpha| {
        div()
            .absolute()
            .left_0()
            .top_0()
            .size_full()
            .rounded(px(22.0))
            .overflow_hidden()
            .opacity(alpha * 0.13 * app.auto_mix)
            .child(
                img(image)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .rounded(px(22.0)),
            )
    };
    let art = &media.artwork;
    div()
        .flex()
        .flex_col()
        .justify_between()
        .relative()
        .overflow_hidden()
        .w(px(288.0))
        .h_full()
        .rounded(px(22.0))
        .p(px(16.0))
        .bg(linear_gradient(
            145.0,
            linear_color_stop(theme.ink, 0.0),
            linear_color_stop(theme.on_accent.blend(theme.flare.opacity(0.085)), 1.0),
        ))
        .border_1()
        .border_color(theme.accent.opacity(0.12))
        .when_some(
            art.previous
                .as_ref()
                .and_then(Option::as_ref)
                .filter(|_| app.auto_mix > 0.0),
            |el, a| el.child(wash(a.backdrop.clone(), 1.0 - art.mix)),
        )
        .when_some(
            art.current.as_ref().filter(|_| app.auto_mix > 0.0),
            |el, a| el.child(wash(a.backdrop.clone(), art.mix)),
        )
        .child(info_row(app, theme, cx))
        .child(timeline(
            media,
            theme,
            app.eq_mix,
            app.link.sound.read().label(),
            cx,
        ))
        .child(controls)
}

fn audio_controls(app: &IslandApp, theme: ThemeColors, cx: &mut Context<IslandApp>) -> Div {
    let media = &app.media;
    let volume = |id: &'static str, text: &'static str, label: &'static str, step: f32| {
        let (hover, press) = app.buttons.values(id);
        button(id, cx)
            .disabled(app.link.sound.read().level.is_none())
            .accessibility_label(label)
            .size(px(36.0))
            .rounded_full()
            .bg(theme.active.opacity(0.5 + 0.3 * hover + 0.2 * press))
            .flex()
            .items_center()
            .justify_center()
            .text_color(theme.primary)
            .text_size(px(20.0))
            .child(text)
            .on_click(cx.listener(move |app, _, _, cx| {
                app.link
                    .sound
                    .send(crate::sound::Change::Step((step * 100.).round() as i16));
                cx.notify();
            }))
    };
    let mid = if media.can_mute() {
        let (hover, press) = app.buttons.values("source-mute");
        let label = if media.muted() {
            "Вернуть звук"
        } else {
            "Без звука"
        };
        div().child(
            button("source-mute", cx)
                .accessibility_label(label)
                .h(px(36.0))
                .w(px(118.0))
                .rounded_full()
                .bg(theme
                    .accent
                    .blend(theme.primary.opacity(0.20 * hover))
                    .blend(theme.on_accent.opacity(0.20 * press)))
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.on_accent)
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label)
                .on_click(cx.listener(|app, _, _, cx| {
                    app.media.toggle_mute();
                    cx.notify();
                })),
        )
    } else {
        div().child(
            button("resume-session", cx)
                .accessibility_label("Продолжить воспроизведение в системном плеере")
                .h(px(36.))
                .w(px(118.))
                .rounded_full()
                .bg(theme.accent)
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.on_accent)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.))
                .child("Продолжить")
                .on_click(cx.listener(|app, _, _, _| app.media.play())),
        )
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(46.0))
        .child(volume("quieter", "−", "Уменьшить громкость системы", -0.05))
        .child(mid)
        .child(volume("louder", "+", "Увеличить громкость системы", 0.05))
}

fn info_row(
    app: &IslandApp,
    theme: ThemeColors,
    cx: &mut Context<IslandApp>,
) -> impl IntoElement + use<> {
    let media = &app.media;
    let status = if media.muted() {
        "БЕЗ ЗВУКА"
    } else if media.audio_only() {
        "ЗВУК"
    } else if media.is_playing() {
        "ИГРАЕТ"
    } else if media.has_info() {
        "ПАУЗА"
    } else {
        "АУДИО"
    };
    let title = media.title().or_else(|| media.source_name()).unwrap_or(
        if media.audio_only() || media.has_info() {
            "Системный звук"
        } else {
            "Нет трека"
        },
    );
    let byline = media
        .artist()
        .or_else(|| media.album())
        .unwrap_or(if media.audio_only() {
            "Без данных о треке"
        } else if media.has_info() {
            "Медиасессия системы"
        } else {
            "Включи музыку или видео"
        });
    let album = if media.artist().is_some() {
        media.album()
    } else {
        None
    };
    let second = album.or_else(|| {
        if media.title().is_some() {
            media.source_name()
        } else {
            None
        }
    });
    let text = |value: &str, points: f32, color: Hsla| {
        div()
            .text_color(color)
            .text_size(px(points))
            .line_height(px(points + 3.0))
            .whitespace_nowrap()
            .text_ellipsis()
            .overflow_hidden()
            .child(value.to_owned())
    };
    let mut tag = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(19.0))
        .child(text(status, 10.0, theme.accent).font_weight(FontWeight::SEMIBOLD));
    if media.can_cycle() {
        let (hover, press) = app.buttons.values("source");
        tag = tag.child(
            button("source", cx)
                .accessibility_label("Сменить источник звука")
                .h(px(19.0))
                .px(px(7.0))
                .rounded_full()
                .bg(theme.active.opacity(0.5 + 0.3 * hover + 0.2 * press))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.0))
                .text_color(theme.primary)
                .child(format!("{}  ↻", media.selection_name()))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.media.cycle();
                    cx.notify();
                })),
        );
    }
    let mut info = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(2.0))
        .child(tag)
        .child(text(title, 15.0, theme.primary).font_weight(FontWeight::SEMIBOLD))
        .child(text(byline, 12.0, theme.secondary));
    if let Some(value) = second {
        info = info.child(text(value, 11.0, theme.secondary.opacity(0.85)));
    }
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(13.0))
        .w_full()
        .child(cover(media, theme, 70.0))
        .child(info)
}

pub fn cover(media: &MediaState, theme: ThemeColors, side: f32) -> impl IntoElement {
    let base = div()
        .size(px(side))
        .flex_none()
        .rounded(px(side * 0.21))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center();
    if let Some(artwork) = &media.artwork.current {
        let layer = |artwork, alpha| {
            div()
                .absolute()
                .left_0()
                .top_0()
                .size_full()
                .opacity(alpha)
                .child(img(artwork).size_full().object_fit(ObjectFit::Cover))
        };
        base.relative()
            .bg(theme.ink)
            .when_some(
                media.artwork.previous.as_ref().and_then(Option::as_ref),
                |el, old| el.child(layer(old.cover.clone(), 1.0)),
            )
            .child(layer(artwork.cover.clone(), media.artwork.mix))
    } else {
        // Original record sleeve for sessions that don't provide artwork.
        let mut disc = div()
            .size(px(side * 0.78))
            .rounded_full()
            .bg(theme.on_accent)
            .flex()
            .items_center()
            .justify_center()
            .relative();
        if side > 36.0 {
            for factor in [0.46, 0.56, 0.66] {
                disc = disc.child(
                    div()
                        .absolute()
                        .size(px(side * factor))
                        .rounded_full()
                        .top(px(side * (0.78 - factor) * 0.5))
                        .left(px(side * (0.78 - factor) * 0.5))
                        .border_1()
                        .border_color(theme.accent.opacity(0.18)),
                );
            }
        }
        base.bg(linear_gradient(
            135.0,
            linear_color_stop(theme.accent, 0.0),
            linear_color_stop(theme.flare, 1.0),
        ))
        .child(
            disc.child(
                div()
                    .size(px(side * 0.30))
                    .rounded_full()
                    .bg(theme.accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(px(side * 0.08))
                            .rounded_full()
                            .bg(theme.on_accent),
                    ),
            ),
        )
    }
}

fn timeline(
    media: &MediaState,
    theme: ThemeColors,
    eq_mix: f32,
    volume: String,
    cx: &mut Context<IslandApp>,
) -> impl IntoElement + use<> {
    use std::{cell::Cell, rc::Rc};
    let progress = media.preview.unwrap_or_else(|| media.progress_fraction());
    let dragging = media.preview.is_some();
    let known = media.duration() > 0.0;
    let elapsed = if dragging {
        time(media.duration() * progress as f64)
    } else if let Some(note) = media.message() {
        note.to_owned()
    } else if media.has_info() {
        time(media.elapsed())
    } else if media.can_mute() {
        format!("Громкость  ·  {volume}")
    } else if media.audio_only() {
        "Общий выход".into()
    } else {
        String::new()
    };
    let total = if known {
        time(media.duration())
    } else if media.eq_failed() {
        "EQ !".into()
    } else {
        String::new()
    };
    let bands = media.bands();
    // Read the painted rectangle, including animated offsets and display scale.
    let hit = Rc::new(Cell::new(None::<Bounds<Pixels>>));
    let painted = hit.clone();
    let wave = canvas(
        move |bounds, _, _| painted.set(Some(bounds)),
        move |b, _, window, _| {
            let step = b.size.width.as_f32() / bands.len() as f32;
            let y = b.origin.y;
            if eq_mix > 0.0 {
                for (i, band) in bands.iter().enumerate() {
                    let h = 2.0 + 20.0 * (band * band * 1.4).min(1.0);
                    let x = b.origin.x + px(step * i as f32 + 0.5 * (step - 2.6));
                    let color = theme
                        .spectrum(i as f32 / (bands.len() - 1) as f32)
                        .opacity((0.35 + 0.65 * band) * eq_mix);
                    let rect = Bounds::new(point(x, y + px(11.0 - h / 2.0)), size(px(2.6), px(h)));
                    window.paint_quad(fill(rect, color).corner_radii(px(1.3)));
                }
            }
            let rail_y = y + px(18.0 + 9.0 * eq_mix);
            let width = b.size.width;
            let track = |w| Bounds::new(point(b.origin.x, rail_y), size(w, px(3.0)));
            if known || eq_mix < 1.0 {
                let alpha = if known { 0.19 } else { 0.19 * (1.0 - eq_mix) };
                window.paint_quad(
                    fill(track(width), theme.primary.opacity(alpha)).corner_radii(px(1.5)),
                );
            }
            if known {
                let w = width * progress;
                if progress > 0.0 {
                    window.paint_quad(
                        fill(
                            track(w),
                            linear_gradient(
                                90.0,
                                linear_color_stop(theme.accent, 0.0),
                                linear_color_stop(theme.flare, 1.0),
                            ),
                        )
                        .corner_radii(px(1.5)),
                    );
                }
                let dot = px(if dragging { 10.0 } else { 7.0 });
                let x = b.origin.x + (width - dot) * progress;
                window.paint_quad(
                    fill(
                        Bounds::new(point(x, rail_y + px(1.5) - dot * 0.5), size(dot, dot)),
                        theme.flare,
                    )
                    .corner_radii(dot * 0.5),
                );
            }
        },
    )
    .w_full()
    .h(px(34.0));
    let mut seek = div().w_full().child(wave);
    if known {
        let fraction = move |x: Pixels| {
            let b = hit.get()?;
            (b.size.width > px(0.0))
                .then(|| ((x - b.origin.x).as_f32() / b.size.width.as_f32()).clamp(0.0, 1.0))
        };
        let begin = fraction.clone();
        let drag = fraction.clone();
        seek = seek
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, event: &MouseDownEvent, _, cx| {
                    app.media.preview = begin(event.position.x);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |app, event: &MouseMoveEvent, _, cx| {
                if app.media.preview.is_some() {
                    app.media.preview = drag(event.position.x);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |app, event: &MouseUpEvent, _, cx| {
                    if let Some(value) = app.media.preview.take() {
                        app.media.seek(fraction(event.position.x).unwrap_or(value));
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|app, _, _, cx| {
                    if app.media.preview.take().is_some() {
                        cx.notify();
                    }
                }),
            );
    }
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(px(2.0))
        .child(seek)
        .child(
            div()
                .flex()
                .flex_row()
                .justify_between()
                .text_color(theme.secondary)
                .text_size(px(11.0))
                .child(elapsed)
                .child(total),
        )
}

fn time(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}
