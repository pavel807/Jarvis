use crate::{
    app::IslandApp,
    media::view as player,
    notch::outline::{GAP, HEADER_EXTRA, PANEL_HEIGHT},
    theme::{Palette, ThemeColors},
    widgets::custom_button::{Icon, button, control},
};
use chrono::{Datelike, Local};
use gpui_kit::*;

pub fn render(
    app: &IslandApp,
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
            app.media.toggle_eq();
            cx.notify();
        }));
    // Only the two edges of the header are occupied. The camera stays clear.
    let (hover, press) = app.buttons.values("go-today");
    let header = div()
        .opacity(super::animations::smoothstep(0.48, 0.93, progress))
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
                        app.pinned = !app.pinned;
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
                            app.page = 1;
                            app.change_month(|cal| {
                                *cal = crate::calendar::state::CalendarState::today()
                            });
                            cx.notify();
                        })),
                ),
        )
        .child(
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
                            app.palette = palette;
                            palette.save();
                            cx.notify();
                        }))
                }))
                .child(div().mx(px(2.0)).w(px(1.0)).h(px(12.0)).bg(theme.border))
                .child(
                    control("exit", "Закрыть остров", Icon::Power, theme, app, cx).on_click(
                        cx.listener(|app, _, window, cx| {
                            if app.link.voice.get().is_some() {
                                app.link.visible.set(false);
                                app.link.track.take();
                                app.link.transport.take();
                                app.link.colors.set(None);
                                app.link.music.set(0.0);
                                window.remove_window();
                            } else {
                                cx.quit();
                            }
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
