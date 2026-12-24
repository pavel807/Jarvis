use crate::{app::IslandApp, theme::ThemeColors};
use gpui_kit::base::Button;
use gpui_kit::*;

#[derive(Clone, Copy)]
pub enum Icon {
    Back,
    Forward,
    Previous,
    Next,
    Play,
    Pause,
    Power,
    Pin,
}

impl Icon {
    fn draw(self, b: Bounds<Pixels>, color: Hsla, window: &mut Window) {
        // Icons use a shared 24 × 24 grid, independent of the installed fonts.
        let scale = b.size.width.as_f32() / 24.0;
        let mirror = matches!(self, Self::Back | Self::Previous);
        let pt = |x: f32, y: f32| {
            let x = if mirror { 24.0 - x } else { x };
            b.origin + point(px(x * scale), px(y * scale))
        };
        let bar = |x: f32, w: f32, window: &mut Window| {
            let left = if mirror { 24.0 - x - w } else { x };
            let origin = b.origin + point(px(left * scale), px(4.0 * scale));
            window.paint_quad(
                fill(
                    Bounds::new(origin, size(px(w * scale), px(16.0 * scale))),
                    color,
                )
                .corner_radii(px(1.25 * scale)),
            );
        };
        let mut path = match self {
            Self::Back | Self::Forward | Self::Power | Self::Pin => PathBuilder::stroke(px(1.7))
                .with_style(PathStyle::Stroke(StrokeOptions {
                    line_width: 1.7,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    miter_limit: 4.0,
                })),
            _ => PathBuilder::fill(),
        };
        match self {
            Self::Back | Self::Forward => {
                path.move_to(pt(9.0, 5.0));
                path.line_to(pt(16.0, 12.0));
                path.line_to(pt(9.0, 19.0));
            }
            Self::Pin => {
                path.move_to(pt(7.0, 3.0));
                path.line_to(pt(17.0, 3.0));
                path.line_to(pt(16.0, 10.0));
                path.line_to(pt(19.0, 14.0));
                path.line_to(pt(5.0, 14.0));
                path.line_to(pt(8.0, 10.0));
                path.close();
                path.move_to(pt(12.0, 14.0));
                path.line_to(pt(12.0, 21.0));
            }
            Self::Power => {
                path.move_to(pt(12.0, 2.5));
                path.line_to(pt(12.0, 11.0));
                path.move_to(pt(7.5, 5.6));
                path.cubic_bezier_to(pt(12.0, 21.0), pt(0.5, 10.0), pt(3.8, 21.0));
                path.cubic_bezier_to(pt(16.5, 5.6), pt(20.2, 21.0), pt(23.5, 10.0));
            }
            Self::Pause => {
                bar(5.5, 4.6, window);
                bar(13.9, 4.6, window);
                return;
            }
            Self::Previous | Self::Next | Self::Play => {
                let shift = if matches!(self, Self::Play) {
                    2.5
                } else {
                    bar(18.5, 3.0, window);
                    0.0
                };
                path.move_to(pt(3.0 + shift, 5.5));
                path.curve_to(pt(5.6 + shift, 4.0), pt(3.0 + shift, 2.5));
                path.line_to(pt(16.5 + shift, 10.5));
                path.curve_to(pt(16.5 + shift, 13.5), pt(19.0 + shift, 12.0));
                path.line_to(pt(5.6 + shift, 20.0));
                path.curve_to(pt(3.0 + shift, 18.5), pt(3.0 + shift, 21.5));
                path.close();
            }
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

/// Keep the outer hit box constant throughout the press and release.
/// The click listener stays on the original accessible Button.
pub fn button(id: &'static str, cx: &Context<IslandApp>) -> Button {
    Button::new(id)
        .cursor_pointer()
        .on_hover(cx.listener(move |app, over: &bool, _, cx| {
            app.buttons.hover(id, *over);
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, _, _, cx| {
                app.buttons.press(id, true);
                cx.notify();
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |app, _, _, cx| {
                app.buttons.press(id, false);
                cx.notify();
            }),
        )
}

pub fn control(
    id: &'static str,
    label: &'static str,
    icon: Icon,
    theme: ThemeColors,
    app: &IslandApp,
    cx: &Context<IslandApp>,
) -> Button {
    let primary = matches!(icon, Icon::Play | Icon::Pause);
    let (side, glyph) = match icon {
        Icon::Play | Icon::Pause => (46.0, 24.0),
        Icon::Back | Icon::Forward => (28.0, 16.0),
        Icon::Power | Icon::Pin => (24.0, 15.0),
        _ => (38.0, 20.0),
    };
    let pinned = matches!(icon, Icon::Pin) && app.pinned;
    let fg = if pinned {
        theme.accent
    } else if primary {
        theme.on_accent
    } else {
        theme.primary
    };
    let (hover, press) = app.buttons.values(id);
    let mix = app.pause_mix;
    let bg = if pinned {
        theme.accent.opacity(0.16 + 0.1 * hover)
    } else if primary {
        theme
            .accent
            .blend(theme.primary.opacity(0.20 * hover))
            .blend(theme.on_accent.opacity(0.20 * press))
    } else {
        theme.active.opacity(0.5 * hover + 0.5 * press)
    };
    let scale = 1.0 + 0.045 * hover - 0.14 * press;
    button(id, cx)
        .accessibility_label(label)
        .size(px(side))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(bg)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    // Transform only the vector artwork. Layout/hit testing stays
                    // pixel-aligned and neighbours don't move under the pointer.
                    let side = px(glyph * scale);
                    let offset = (bounds.size.width - side) * 0.5;
                    let b = Bounds::new(bounds.origin + point(offset, offset), size(side, side));
                    if primary {
                        if mix < 1.0 {
                            Icon::Play.draw(b, fg.opacity(1.0 - mix), window);
                        }
                        if mix > 0.0 {
                            Icon::Pause.draw(b, fg.opacity(mix), window);
                        }
                    } else {
                        icon.draw(b, fg, window);
                    }
                },
            )
            .size(px(glyph)),
        )
}
