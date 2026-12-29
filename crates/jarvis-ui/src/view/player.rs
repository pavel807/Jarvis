use super::*;

impl JarvisView {
    pub(super) fn queue_transport(&mut self, command: Transport) {
        if self.media_queue.len() < 16 {
            self.media_queue.push_back((command, Instant::now()));
            self.flush_player();
        } else {
            self.backend
                .local_answer("Очередь плеера заполнена.".into(), false);
        }
    }

    /// A newly opened island receives its first media session asynchronously.
    /// Wait without blocking the UI. Never repeat an action once submitted.
    pub(super) fn flush_player(&mut self) {
        let Some(&(command, start)) = self.media_queue.front() else {
            return;
        };
        let track = self.link.track().borrow();
        let needs_track = !matches!(command, Transport::Play | Transport::Pause);
        let expired = start.elapsed() >= Duration::from_secs(2);
        let response = if !self.link.visible().get() {
            "Остров недоступен. Проверьте настройки плеера."
        } else if needs_track && track.is_none() {
            if !expired {
                return;
            }
            "Нет активной медиасессии. Запустите плеер."
        } else if matches!(command, Transport::Skip(_))
            && !track.as_ref().is_some_and(|t| t.seekable)
        {
            if !expired {
                return;
            }
            "Для перемотки нужен трек с известной длительностью."
        } else if self.link.transport().borrow().len() >= 16 {
            if !expired {
                return;
            }
            "Плеер занят. Команда не отправлена."
        } else {
            self.link.control(command);
            "Команда передана системному плееру."
        };
        self.media_queue.pop_front();
        self.backend.local_answer(response.into(), false);
    }

    pub(super) fn system_bar(&self, cx: &mut Context<Self>) -> Div {
        use std::{cell::Cell, rc::Rc};
        let p = crate::theme::palette();
        let audio = self.link.sound().read();
        let muted = audio.muted == Some(true);
        let value = self.volume_drag.or(audio.level);
        let hit = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let paint = hit.clone();
        let color = if muted { p.text_muted } else { p.accent };
        let bar = canvas(
            move |bounds, _, _| paint.set(Some(bounds)),
            move |b, _, window, _| {
                let width = b.size.width;
                let y = b.origin.y + b.size.height * 0.5;
                let rail = |width| Bounds::new(point(b.origin.x, y - px(2.)), size(width, px(4.)));
                window.paint_quad(fill(rail(width), p.border_strong).corner_radii(px(2.)));
                if let Some(percent) = value {
                    let x = width * (percent as f32 / 100.);
                    window.paint_quad(fill(rail(x), color).corner_radii(px(2.)));
                    let knob = Bounds::new(
                        point(b.origin.x + x - px(5.), y - px(5.)),
                        size(px(10.), px(10.)),
                    );
                    window.paint_quad(fill(knob, color).corner_radii(px(5.)));
                }
            },
        )
        .w_full()
        .h(px(28.));
        let pos = move |x: Pixels| {
            let b = hit.get()?;
            layout::fraction(x.as_f32(), b.origin.x.as_f32(), b.size.width.as_f32())
                .map(|n| (n * 100.).round() as u8)
        };
        let begin = pos.clone();
        let rail = div()
            .flex_1()
            .min_w_0()
            .child(bar)
            .when(value.is_some(), |d| {
                d.cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                            if let Some(n) = begin(e.position.x) {
                                v.volume_drag = Some(n);
                                v.link.sound().send(Change::Set(n));
                                cx.notify();
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
                        if v.volume_drag.is_some()
                            && e.pressed_button == Some(MouseButton::Left)
                            && let Some(n) = pos(e.position.x)
                            && v.volume_drag != Some(n)
                        {
                            v.volume_drag = Some(n);
                            v.link.sound().send(Change::Set(n));
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|v, _, _, cx| {
                            v.volume_drag = None;
                            cx.notify();
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|v, _, _, cx| {
                            if v.volume_drag.take().is_some() {
                                cx.notify();
                            }
                        }),
                    )
            });
        let step = |id: &'static str, ch: &'static str, n: i16| {
            div()
                .id(id)
                .flex_none()
                .size(px(25.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.text_soft)
                .text_size(px(17.))
                .child(ch)
                .when(value.is_some(), |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(p.surface_hover))
                        .on_click(
                            cx.listener(move |v, _, _, _| v.link.sound().send(Change::Step(n))),
                        )
                })
        };
        let label = if audio.failed {
            "Ошибка".to_owned()
        } else if let Some(n) = value {
            format!("{n}%")
        } else {
            "Внешн.".into()
        };
        div()
            .flex()
            .items_center()
            .flex_none()
            .w_full()
            .h(px(34.))
            .gap_2()
            .child(
                icon_btn(
                    "system-mute",
                    if muted {
                        "icons/muted.svg"
                    } else {
                        "icons/speaker.svg"
                    },
                    p,
                )
                .when(audio.muted.is_some(), |d| {
                    d.on_click(cx.listener(|v, _, _, _| v.link.sound().send(Change::Mute(None))))
                })
                .when(audio.muted.is_none(), |d| d.opacity(0.4)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child(if cfg!(windows) { "ПК" } else { "Mac" }),
            )
            .child(step("system-down", "−", -5))
            .child(rail)
            .child(step("system-up", "+", 5))
            .child(div().w(px(48.)).text_xs().text_color(color).child(label))
    }

    pub(super) fn player(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let p = crate::theme::palette();
        let row = div()
            .flex()
            .gap_3()
            .items_center()
            .w_full()
            .h(px(66.))
            .flex_none()
            .px_3()
            .bg(p.surface_raised.opacity(0.79))
            .rounded(px(18.))
            .border_1()
            .border_color(p.border);
        let music = self.link.track().borrow();
        let Some(track) = music.as_ref() else {
            let time = self.link.timer().get();
            let pending = self.tasks.iter().filter(|t| !t.done).count();
            return row
                .child(
                    div()
                        .id("quick-time")
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.78))
                        .child(glyph("icons/timer.svg", p.accent, 20.))
                        .child(
                            div().text_sm().child(
                                time.map(format_duration)
                                    .unwrap_or_else(|| "Таймер на 5 мин".into()),
                            ),
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if time.is_none() {
                                v.start_quick_timer(5, cx);
                            } else {
                                v.screen = Screen::Tasks;
                                cx.notify();
                            }
                        })),
                )
                .child(div().w(px(1.)).h(px(22.)).bg(p.border))
                .child(
                    div()
                        .id("quick-tasks")
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.78))
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(glyph("icons/tasks.svg", p.accent, 20.))
                        .child(div().text_sm().child(format!("Задачи  ·  {pending}")))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.screen = Screen::Tasks;
                            cx.notify();
                        })),
                );
        };
        let mut cover = div()
            .size(px(44.))
            .flex_none()
            .rounded(px(10.))
            .overflow_hidden()
            .bg(p.accent_soft)
            .flex()
            .items_center()
            .justify_center();
        cover = if let Some(art) = &track.art {
            cover.child(img(art.clone()).size_full())
        } else {
            cover.child(glyph("icons/activity.svg", p.accent, 22.))
        };
        let text = |t: &str| {
            div()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(t.to_owned())
        };
        let meta = div()
            .id("track")
            .cursor_pointer()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                text(&track.title)
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(text(&track.artist).text_xs().text_color(p.text_muted))
            .on_click(cx.listener(|v, _, _, cx| v.show_island(2, cx)));
        let seek = track.seekable && width >= 500.;
        let jump = |id: &'static str, label: &'static str, delta| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(39.))
                .h(px(32.))
                .rounded_full()
                .cursor_pointer()
                .hover(|d| d.bg(p.surface_hover).text_color(p.accent))
                .text_xs()
                .text_color(p.text_soft)
                .child(label)
                .on_click(cx.listener(move |v, _, _, _| v.link.control(Transport::Skip(delta))))
        };
        let keys = div()
            .flex()
            .flex_none()
            .items_center()
            .when(seek, |d| d.child(jump("skip-back", "−10", -10)))
            .children(
                [
                    ("previous-song", "icons/previous.svg", Transport::Previous),
                    (
                        "play-song",
                        if track.playing {
                            "icons/pause.svg"
                        } else {
                            "icons/play.svg"
                        },
                        Transport::Toggle,
                    ),
                    ("next-song", "icons/next.svg", Transport::Next),
                ]
                .map(|(id, icon, action)| {
                    icon_btn(id, icon, p)
                        .on_click(cx.listener(move |v, _, _, _| v.link.control(action)))
                }),
            )
            .when(seek, |d| d.child(jump("skip-forward", "+10", 10)));
        row.child(cover).child(meta).child(keys)
    }
}
