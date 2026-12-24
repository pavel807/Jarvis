use crate::{
    app::IslandApp, calendar::view as calendar, theme::ThemeColors, widgets::custom_button::button,
};
use gpui_kit::{base::Button, prelude::FluentBuilder, *};

fn pill(
    id: &'static str,
    text: impl Into<SharedString>,
    width: f32,
    theme: ThemeColors,
    app: &IslandApp,
    cx: &Context<IslandApp>,
) -> Button {
    let (hover, press) = app.buttons.values(id);
    button(id, cx)
        .h(px(28.0))
        .w(px(width))
        .rounded(px(9.0))
        .bg(theme.active.opacity(0.45 + hover * 0.35 + press * 0.2))
        .text_size(px(12.0))
        .text_color(theme.primary)
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
}

pub fn render(
    app: &IslandApp,
    theme: ThemeColors,
    cx: &mut Context<IslandApp>,
) -> impl IntoElement + use<> {
    let mix = app.remote_mix;
    let tabs = div()
        .relative()
        .flex()
        .flex_row()
        .w_full()
        .h(px(28.0))
        .rounded(px(10.0))
        .bg(theme.primary.opacity(0.075))
        .child(
            div()
                .absolute()
                .top(px(2.0))
                .left(px(2.0 + 73.33 * mix))
                .w(px(73.33))
                .h(px(24.0))
                .rounded(px(8.0))
                .bg(theme.accent.opacity(0.17)),
        )
        .children(
            [
                ("reactor-tab", "Реактор", 0),
                ("calendar-tab", "Дата", 1),
                ("remote-tab", "Пульт", 2),
            ]
            .map(|(id, name, remote)| {
                let active = app.page == remote;
                let (hover, _) = app.buttons.values(id);
                button(id, cx)
                    .selected(active)
                    .accessibility_label(name)
                    .w(px(74.66))
                    .h(px(28.0))
                    .rounded(px(9.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if active {
                        theme.accent
                    } else {
                        theme.secondary.blend(theme.primary.opacity(hover))
                    })
                    .child(name)
                    .when(remote == 2 && app.media.timer_left().is_some(), |el| {
                        el.child(
                            div()
                                .ml(px(6.0))
                                .size(px(5.0))
                                .rounded_full()
                                .bg(theme.accent),
                        )
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.page = remote;
                        cx.notify();
                    }))
            }),
        );
    let mut body = div().relative().w_full().h(px(192.0)).overflow_hidden();
    // Only the requested page is interactive. The ink follows the selected tab.
    let id = app.page;
    let page = match id {
        1 => calendar::render(app, theme, cx).into_any_element(),
        2 => tools(app, theme, cx).into_any_element(),
        _ => instrument(app, theme, cx).into_any_element(),
    };
    body = body.child(div().size_full().child(page).with_animation(
        ("instrument-tab", id),
        Animation::new(std::time::Duration::from_millis(170)),
        |el, t| el.opacity(0.38 + 0.62 * t),
    ));
    div()
        .flex()
        .flex_col()
        .w(px(224.0))
        .h_full()
        .gap(px(8.0))
        .child(tabs)
        .child(body)
}

fn tools(app: &IslandApp, theme: ThemeColors, cx: &Context<IslandApp>) -> Div {
    let media = &app.media;
    let row = || {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .w_full()
    };
    let label = |s: &str| {
        div()
            .text_color(theme.primary)
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .child(s.to_owned())
    };
    use crate::sound::Change;
    let audio = app.link.sound.read();
    let caption = audio.label();
    let volume = row()
        .child(label(&format!("Звук  {caption}")))
        .child(
            pill("vol-minus", "−", 32., theme, app, cx)
                .disabled(audio.level.is_none())
                .on_click(cx.listener(|app, _, _, _| app.link.sound.send(Change::Step(-5)))),
        )
        .child(
            pill(
                "vol-mute",
                if audio.muted == Some(true) {
                    "Вернуть"
                } else {
                    "Тишина"
                },
                67.,
                theme,
                app,
                cx,
            )
            .disabled(audio.muted.is_none())
            .on_click(cx.listener(|app, _, _, _| app.link.sound.send(Change::Mute(None)))),
        )
        .child(
            pill("vol-plus", "+", 32., theme, app, cx)
                .disabled(audio.level.is_none())
                .on_click(cx.listener(|app, _, _, _| app.link.sound.send(Change::Step(5)))),
        );
    let left = media.timer_left();
    let status = left
        .map(|s| format!("{:02}:{:02}", s / 60, s % 60))
        .unwrap_or_else(|| {
            if media.can_time() {
                "минуты".into()
            } else {
                "нет сессии".into()
            }
        });
    let clock = row().child(label("Таймер сна")).child(
        div()
            .text_size(px(11.0))
            .text_color(if left.is_some() {
                theme.accent
            } else {
                theme.secondary
            })
            .child(status),
    );
    let choices = row().children(
        [
            ("sleep-15", "15", 15),
            ("sleep-30", "30", 30),
            ("sleep-60", "60", 60),
            ("sleep-off", "Выкл", 0),
        ]
        .map(|(id, label, minutes)| {
            let available = if minutes == 0 {
                left.is_some()
            } else {
                media.can_time()
            };
            pill(id, label, 51.0, theme, app, cx)
                .disabled(!available)
                .text_color(if available {
                    theme.primary
                } else {
                    theme.muted
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.media.set_timer(minutes);
                    cx.notify();
                }))
        }),
    );
    let copy = pill("copy-title", "Скопировать трек", 224.0, theme, app, cx)
        .disabled(media.title().is_none())
        .text_color(if media.title().is_some() {
            theme.accent
        } else {
            theme.muted
        })
        .on_click(cx.listener(|app, _, _, cx| {
            if let Some(text) = app.media.track_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                app.media.copied();
                cx.notify();
            }
        }));
    let source = media.source_name().unwrap_or(if media.has_info() {
        "Медиасессия системы"
    } else {
        "Системный звук"
    });
    div()
        .size_full()
        .flex()
        .flex_col()
        .justify_between()
        .pt(px(3.0))
        .child(volume)
        .child(div().w_full().h(px(1.0)).bg(theme.border))
        .child(clock)
        .child(choices)
        .child(copy)
        .child(
            div()
                .w_full()
                .whitespace_nowrap()
                .text_ellipsis()
                .overflow_hidden()
                .text_size(px(11.0))
                .text_color(theme.secondary)
                .child(format!("Источник · {source}")),
        )
}

fn instrument(app: &IslandApp, theme: ThemeColors, cx: &Context<IslandApp>) -> Div {
    use crate::{bridge::Action, reactor};
    let voice = app.link.voice.get();
    let caption = voice.map_or("Открыть плеер", |v| v.mode.label());
    let button_title = if voice.is_some() {
        "Открыть JARVIS"
    } else {
        "Открыть плеер"
    };
    let hover = app.buttons.values("island-rotor");
    let integrated = voice.is_some();
    let orb = button("island-rotor", cx)
        .accessibility_label(if voice.is_some() {
            "Голосовая команда"
        } else {
            "Открыть плеер"
        })
        .size(px(if integrated { 126. } else { 148. }))
        .rounded_full()
        .child(reactor::core(
            (if integrated { 119. } else { 139. }) + hover.0 * 3. - hover.1 * 6.,
            app.frame,
            theme.accent,
            theme.flare,
        ))
        .on_click(cx.listener(|app, _, _, cx| {
            if app.link.voice.get().is_some() {
                app.link.send(Action::Activate);
            } else {
                crate::studio::show(app, cx);
            }
        }));
    let footer = button("open-jarvis", cx)
        .accessibility_label(button_title)
        .w(px(188.))
        .h(px(26.0))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .rounded_full()
        .bg(theme
            .accent
            .opacity(0.08 + 0.06 * app.buttons.values("open-jarvis").0))
        .text_color(theme.accent)
        .child(if voice.is_some() {
            format!("{caption}  ·  JARVIS  ↗")
        } else {
            format!("{caption}  ↗")
        })
        .on_click(cx.listener(|app, _, _, cx| {
            if app.link.voice.get().is_some() {
                app.link.send(Action::Show);
            } else {
                crate::studio::show(app, cx);
            }
        }));
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_between()
        .when(integrated, |el| {
            let paused = voice.is_some_and(|s| s.mode == crate::bridge::Mode::Paused);
            let timer = app.link.timer.get();
            let state = timer
                .map(|s| format!("{:02}:{:02}  ↗", s / 60, s % 60))
                .unwrap_or_else(|| "+ 5 мин".into());
            el.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        pill(
                            "assist-pause",
                            if paused {
                                "Продолжить"
                            } else {
                                "Пауза"
                            },
                            102.,
                            theme,
                            app,
                            cx,
                        )
                        .on_click(cx.listener(|app, _, _, _| app.link.send(Action::Pause))),
                    )
                    .child(
                        pill("assist-time", state, 94., theme, app, cx)
                            .on_click(cx.listener(|app, _, _, _| app.link.send(Action::Timer))),
                    ),
            )
        })
        .pt(px(if integrated { 2. } else { 8. }))
        .pb(px(2.))
        .child(orb)
        .child(footer)
}
