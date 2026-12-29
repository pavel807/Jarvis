use crate::{
    app::{IslandApp, PanelView},
    notch::outline::{GAP, HEADER_EXTRA, PANEL_HEIGHT},
    theme::{Palette, ThemeColors},
    widgets::custom_button::{Icon, button, control},
    widgets::player,
};
use chrono::{Datelike, Local};
use gpui_kit::*;

pub fn render(
    app: &PanelView,
    height: f32,
    theme: ThemeColors,
    progress: f32,
    cx: &mut Context<IslandApp>,
) -> impl IntoElement + use<> {
    let now = Local::now();
    let day =
        ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"][now.weekday().num_days_from_monday() as usize];
    let month = [
        "янв", "фев", "мар", "апр", "мая", "июн", "июл", "авг", "сен", "окт", "ноя", "дек",
    ][now.month0() as usize];
    let date = format!("{day}, {} {month}", now.day());

    let eq_color = theme.accent;
    let (caption, fg) = if app.media.live() {
        ("EQ", eq_color)
    } else if app.media.eq_failed() {
        ("EQ !", rgb(0xFFB387).into())
    } else if app.media.has_info() && app.media.eq_enabled() {
        ("EQ", theme.primary)
    } else {
        ("EQ", theme.secondary)
    };
    let (hover, press) = app.buttons.values("eq");
    let eq = button("eq", cx)
        .accessibility_label("Эквалайзер системного звука")
        .selected(app.media.live())
        .child(caption)
        .h(px(22.0))
        .px(px(5.0))
        .rounded_full()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .flex()
        .items_center()
        .justify_center()
        .bg(fg.opacity(0.12 + 0.10 * hover + 0.09 * press))
        .on_click(cx.listener(|app, _, _, cx| {
            app.toggle_eq();
            cx.notify();
        }));
    // The Mac keeps its camera slot. Windows has room for a compact sound control.
    let (hover, press) = app.buttons.values("go-today");
    let header = div()
        .opacity(crate::animations::smoothstep(0.48, 0.93, progress))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(height + HEADER_EXTRA))
        .pt(px(HEADER_EXTRA))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(
                    control(
                        "pin",
                        if app.pinned {
                            "Открепить остров"
                        } else {
                            "Закрепить остров"
                        },
                        Icon::Pin,
                        theme,
                        app,
                        cx,
                    )
                    .selected(app.pinned)
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toggle_pin();
                        cx.notify();
                    })),
                )
                .child(
                    button("go-today", cx)
                        .accessibility_label("Вернуться к текущему месяцу")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(4.0))
                        .h(px(24.0))
                        .rounded(px(8.0))
                        .bg(theme.active.opacity(0.5 * hover + 0.5 * press))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.primary)
                                .child(now.format("%H:%M").to_string()),
                        )
                        .child(div().size(px(3.0)).rounded_full().bg(theme.accent))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(theme.secondary)
                                .child(date),
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.show_today();
                            cx.notify();
                        })),
                ),
        );
    #[cfg(windows)]
    let header = header.child(windows_tools(app, theme, cx));
    let header = header.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(1.0))
            .child(eq)
            .children(Palette::ALL.into_iter().map(|palette| {
                let selected = palette == app.palette;
                let (hover, press) = app.buttons.values(palette.id());
                let auto = palette == Palette::Auto;
                let color = if auto {
                    theme.accent
                } else {
                    palette.colors().accent
                };
                let swatch = if auto {
                    div()
                        .px(px(4.0))
                        .h(px(20.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .bg(color.opacity(if selected { 0.19 } else { 0.07 }))
                        .text_color(if selected { color } else { theme.secondary })
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Авто")
                } else {
                    div()
                        .size(px(17.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_1()
                        .border_color(color.opacity(if selected { 1.0 } else { 0.0 }))
                        .child(
                            div()
                                .size(px(11.0 + hover - 1.5 * press))
                                .rounded_full()
                                .bg(color),
                        )
                };
                button(palette.id(), cx)
                    .accessibility_label(palette.label())
                    .selected(selected)
                    .w(px(if auto { 36.0 } else { 20.0 }))
                    .h(px(24.0))
                    .bg(theme.hover.opacity(hover))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(swatch)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.select_palette(palette);
                        cx.notify();
                    }))
            }))
            .child(div().mx(px(2.0)).w(px(1.0)).h(px(12.0)).bg(theme.border))
            .child(
                control("exit", "Закрыть остров", Icon::Power, theme, app, cx).on_click(
                    cx.listener(|app, _, window, cx| {
                        app.close(window, cx);
                    }),
                ),
            ),
    );

    div()
        .flex()
        .flex_col()
        .size_full()
        .px(px(30.0))
        .gap(px(GAP))
        .child(header)
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(22.0))
                .h(px(PANEL_HEIGHT))
                .child(player::render(app, theme, cx))
                .child(super::remote::render(app, theme, cx)),
        )
}

#[cfg(windows)]
fn windows_tools(
    app: &PanelView,
    theme: ThemeColors,
    cx: &Context<IslandApp>,
) -> impl IntoElement + use<> {
    use crate::sound::Change;
    let audio = app.sound.read();
    let chip = |id: &'static str, caption: String, label: &'static str, w: f32| {
        let (hover, press) = app.buttons.values(id);
        button(id, cx)
            .accessibility_label(label)
            .flex()
            .items_center()
            .justify_center()
            .w(px(w))
            .h(px(25.))
            .rounded(px(8.))
            .text_color(theme.primary)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(11.))
            .bg(theme.primary.opacity(0.06 + 0.08 * hover + 0.08 * press))
            .child(caption)
    };
    let muted = audio.muted == Some(true);
    let text = if muted {
        "Вкл.".to_string()
    } else {
        audio.label()
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.))
        .child(
            chip("win-vol-down", "−".into(), "Убавить звук Windows", 25.)
                .text_size(px(16.))
                .disabled(audio.level.is_none())
                .on_click(cx.listener(|v, _, _, _| v.change_sound(Change::Step(-5)))),
        )
        .child(
            chip(
                "win-vol",
                text,
                if muted {
                    "Включить звук Windows"
                } else {
                    "Выключить звук Windows"
                },
                45.,
            )
            .text_color(theme.accent)
            .disabled(audio.muted.is_none())
            .on_click(cx.listener(|v, _, _, _| v.change_sound(Change::Mute(None)))),
        )
        .child(
            chip("win-vol-up", "+".into(), "Прибавить звук Windows", 25.)
                .text_size(px(16.))
                .disabled(audio.level.is_none())
                .on_click(cx.listener(|v, _, _, _| v.change_sound(Change::Step(5)))),
        )
        .child(div().w(px(2.)))
        .child(
            chip(
                "win-fold",
                "Скрыть".into(),
                "Свернуть в полоску у верхнего края. Для возврата нажмите на полоску",
                56.,
            )
            .on_click(cx.listener(|v, _, _, cx| {
                v.dock();
                cx.notify();
            })),
        )
}
