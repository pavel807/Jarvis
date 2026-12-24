use crate::{
    app::IslandApp,
    calendar::state::{CalendarState, DayCell},
    theme::ThemeColors,
    widgets::custom_button::{Icon, control},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const MONTHS: [&str; 12] = [
    "Январь",
    "Февраль",
    "Март",
    "Апрель",
    "Май",
    "Июнь",
    "Июль",
    "Август",
    "Сентябрь",
    "Октябрь",
    "Ноябрь",
    "Декабрь",
];

pub fn render(
    app: &IslandApp,
    theme: ThemeColors,
    cx: &mut Context<IslandApp>,
) -> impl IntoElement + use<> {
    let mix = app.calendar.mix;
    let title = |cal: CalendarState, alpha: f32| {
        div()
            .absolute()
            .left_0()
            .top_0()
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .opacity(alpha)
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.primary)
                    .child(MONTHS[(cal.month - 1) as usize]),
            )
            .child(
                div()
                    .pl(px(7.0))
                    .text_size(px(13.0))
                    .text_color(theme.secondary)
                    .child(cal.year.to_string()),
            )
    };
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .h(px(28.0))
        .pl(px(6.0))
        .child(
            div()
                .relative()
                .flex_1()
                .h_full()
                .when_some(app.calendar.previous, |el, old| {
                    el.child(title(old, 1.0 - mix))
                })
                .child(title(app.calendar.current, mix)),
        )
        .child(
            control("month-prev", "Предыдущий месяц", Icon::Back, theme, app, cx).on_click(
                cx.listener(|app, _, _, cx| {
                    app.change_month(CalendarState::prev_month);
                    cx.notify();
                }),
            ),
        )
        .child(
            control(
                "month-next",
                "Следующий месяц",
                Icon::Forward,
                theme,
                app,
                cx,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.change_month(CalendarState::next_month);
                cx.notify();
            })),
        );

    let grid = |cal: CalendarState, opacity: f32| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .opacity(opacity)
            .children(cal.days().into_iter().map(|day| cell(day, theme)))
    };
    let labels = div().flex().flex_row().h(px(18.0)).children(
        ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                div()
                    .w(px(32.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if index > 4 {
                        theme.accent
                    } else {
                        theme.secondary
                    })
                    .child(name)
            }),
    );
    div()
        .flex()
        .flex_col()
        .w(px(224.0))
        .h_full()
        .gap(px(4.0))
        .child(header)
        .child(labels)
        .child(
            div()
                .relative()
                .w(px(224.0))
                .h(px(138.0))
                .when_some(app.calendar.previous, |el, old| {
                    el.child(grid(old, 1.0 - mix))
                })
                .child(grid(app.calendar.current, mix)),
        )
}

fn cell(day: DayCell, theme: ThemeColors) -> impl IntoElement {
    let base = div()
        .size(px(22.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.0))
        .rounded(px(7.0));
    let label = if day.is_today {
        base.bg(theme.accent)
            .text_color(theme.on_accent)
            .font_weight(FontWeight::SEMIBOLD)
    } else if !day.in_month {
        base.text_color(theme.muted)
    } else if day.is_weekend {
        base.text_color(theme.accent.opacity(0.82))
    } else {
        base.text_color(theme.primary)
    };
    div()
        .w(px(32.0))
        .h(px(23.0))
        .flex()
        .items_center()
        .justify_center()
        .child(label.child(day.day.to_string()))
}
