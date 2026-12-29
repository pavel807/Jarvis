mod calendar;
mod collapsed;
mod expanded;
mod remote;
mod studio;

use crate::{
    animations,
    app::{IslandApp, PanelView},
};
use gpui_kit::{prelude::FluentBuilder, *};

pub fn content(
    app: &PanelView,
    frame: animations::Frame,
    rect: Bounds<Pixels>,
    cx: &mut Context<IslandApp>,
) -> Div {
    let (c, s) = (app.compact, app.visible);
    let theme = app.colors;
    let left = rect.origin.x;
    let p = frame.p;
    let open = c.at(1.0);
    // Keep the rectangular content mask inside the curved sides while opening.
    let inset = px(s.ear);
    div()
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
                    .child(collapsed::render(app, c.height, theme)),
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
                    .child(expanded::render(app, c.height, theme, p, cx)),
            )
        })
}
