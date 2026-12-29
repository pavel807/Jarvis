//! Independent, non-key, click-through guide. Only redraw when an event
//! changes or while pulsing the marker. Never observes the user's inputs.
use gpui_kit::*;

use crate::notch::window as native;
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq)]
pub struct Badge {
    pub step: usize,
    pub frames: u32,
    pub point: Option<(i32, i32)>,
    pub text: String,
    pub mode: &'static str,
    pub finished: bool,
}
struct Guide {
    state: Option<Badge>,
    right: bool,
    clock: Instant,
}
pub fn open(cx: &mut App, poll: fn() -> Option<Badge>) {
    let dimensions = size(px(346.), px(86.));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(12.), px(52.)),
            dimensions,
        ))),
        titlebar: None,
        focus: false,
        #[cfg(windows)]
        show: false,
        is_resizable: false,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let task = cx.open_window(options, move |window, cx| {
        window.set_background_appearance(WindowBackgroundAppearance::Transparent);
        native::configure_overlay(window, dimensions);
        native::pass_through(window, true);
        native::place_guide(window, None, false);
        let handle = window.window_handle();
        cx.new(|cx: &mut Context<Guide>| {
            cx.spawn(async move |this, cx| {
                let mut delay = 120;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(delay))
                        .await;
                    let badge = poll();
                    let Ok(Ok(ms)) = cx.update_window(handle, |_, window, cx| {
                        this.update(cx, |v, cx| {
                            if v.state != badge {
                                v.right = native::place_guide(
                                    window,
                                    badge.as_ref().and_then(|b| b.point),
                                    badge.is_some(),
                                );
                                v.state = badge;
                                cx.notify()
                            }
                            if v.state.as_ref().is_some_and(|b| b.point.is_some()) {
                                cx.notify();
                                34
                            } else if v.state.is_some() {
                                80
                            } else {
                                200
                            }
                        })
                    }) else {
                        break;
                    };
                    delay = ms;
                }
            })
            .detach();
            Guide {
                state: None,
                right: false,
                clock: Instant::now(),
            }
        })
    });
    cx.spawn(async move |_| {
        if let Err(error) = task.await {
            eprintln!("Окно подсказок Dive недоступно. {error}")
        }
    })
    .detach();
}
impl Render for Guide {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut layer = div().relative().size_full();
        let Some(state) = &self.state else {
            return layer;
        };
        let accent = if state.finished {
            0xcbd6e8
        } else if state.mode == "ПОДСКАЗКА" {
            0xffbf78
        } else {
            0x77f6cd
        };
        let marker = state.point.is_some();
        let left = if self.right {
            6.
        } else if marker {
            50.
        } else {
            28.
        };
        let t = (self.clock.elapsed().as_secs_f32() * 4.).sin() * 0.5 + 0.5;
        if marker {
            let x = if self.right { 321. } else { 25. };
            for (r, alpha) in [(7., 1.), (12. + 8. * t, 0.82 - t * 0.68)] {
                layer = layer.child(
                    div()
                        .absolute()
                        .left(px(x - r))
                        .top(px(43. - r))
                        .size(px(r * 2.))
                        .rounded_full()
                        .border_2()
                        .border_color(rgb(accent))
                        .opacity(alpha),
                );
            }
        }
        let count = if state.mode == "АВТО" {
            String::new()
        } else if state.step > 0 {
            format!("{:02} / 24", state.step)
        } else {
            "LIVE".into()
        };
        let bottom = if state.finished {
            "DIVE".to_owned()
        } else if state.frames == 0 {
            "ESC".into()
        } else {
            format!("{}  ·  ESC", state.frames)
        };
        // Clip by rendered width. Counting characters cuts wide Cyrillic labels mid-word.
        let label = state.text.clone();
        layer.child(
            div()
                .absolute()
                .left(px(left))
                .top(px(9.))
                .w(px(290.))
                .h(px(68.))
                .rounded(px(18.))
                .bg(rgba(0x0b121af7))
                .border_1()
                .border_color(rgba(0x36505eca))
                .px(px(15.))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(5.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(accent))
                        .child(format!("{}    {}", state.mode, count))
                        .child(div().text_color(rgb(0x9caec2)).child(bottom)),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xf5f8ff))
                        .overflow_hidden()
                        .w_full()
                        .min_w_0()
                        .line_height(px(16.))
                        .max_h(px(32.))
                        .whitespace_normal()
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(label),
                ),
        )
    }
}
