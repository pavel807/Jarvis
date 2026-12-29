use super::*;

impl JarvisView {
    /// Compact JARVIS emblem machined from native GPUI surfaces: metal housing,
    /// recessed bezel ring, dark glass lens and one pulsing energized core.
    pub(super) fn render_orb_stage(
        &self,
        diameter: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = crate::theme::palette();
        let main = if self.status.paused {
            rgb(0x687382).into()
        } else {
            p.energy
        };
        let secondary = if self.status.paused {
            main
        } else {
            p.energy_hot
        };
        div()
            .id("voice-orb")
            .relative()
            .flex_none()
            .size(px(diameter))
            .rounded_full()
            .cursor_pointer()
            .child(reactor::core(diameter, self.frame, main, secondary))
            .on_hover(cx.listener(|v, over, _, cx| {
                v.orb_hover = *over;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.orb_press_started = Some(Instant::now());
                    this.orb_long_press_triggered = false;
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let held = this
                        .orb_press_started
                        .take()
                        .is_some_and(|started| started.elapsed() >= Duration::from_millis(560));
                    if held {
                        this.orb_long_press_triggered = true;
                        this.toggle_pause(cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.orb_press_started = None;
                    this.orb_long_press_triggered = false;
                    cx.notify();
                }),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if this.orb_long_press_triggered {
                    this.orb_long_press_triggered = false;
                } else {
                    this.activate_orb(cx);
                }
            }))
    }

    pub(super) fn render_level_meter(&self) -> impl IntoElement {
        // AudioLevel { source: "mic" } is emitted by the always-on core
        // capture loop, not only by push-to-talk. TTS uses the same channel.
        let p = crate::theme::palette();
        let raw = if self.status.paused {
            0.
        } else {
            self.visual_mic_level
                .max(self.visual_tts_level)
                .clamp(0.0, 1.0)
        };
        let level = if raw < 0.028 {
            0.0
        } else {
            ((raw - 0.028) / 0.972).clamp(0.0, 1.0)
        };
        let active = level > 0.018;
        let phase = self.tick as f32 * 0.34;
        let bar_color = p.accent;
        let pulse_color = p.accent_hover;
        let baseline_color = p.border_strong;
        canvas(
            |bounds, _, _| bounds,
            move |_, bounds, window, _| {
                let left = bounds.origin.x + px(12.0);
                let right = bounds.origin.x + px(228.0);
                let mid_y = bounds.origin.y + px(12.0);
                if !active {
                    // True silence is a stable, perfectly straight baseline.
                    let mut baseline = PathBuilder::stroke(px(1.25));
                    baseline.move_to(point(left, mid_y));
                    baseline.line_to(point(right, mid_y));
                    if let Ok(path) = baseline.build() {
                        window.paint_path(path, baseline_color.opacity(0.55));
                    }
                    return;
                }

                let count = 37;
                let spread = 204.0;
                for index in 0..count {
                    let position = index as f32 / (count - 1) as f32;
                    let centered = position - 0.5;
                    let envelope = (1.0 - centered.abs() * 1.86).max(0.08);
                    let carrier = (phase + index as f32 * 0.52).sin();
                    let detail = (phase * 1.61 + index as f32 * 0.23).cos();
                    let modulation = (0.66 + carrier * 0.22 + detail * 0.12).clamp(0.32, 1.0);
                    let height = (2.2 + level * 18.5 * envelope * modulation).min(23.0);
                    let x = bounds.origin.x + px(14.0 + position * spread);
                    let mut bar = round_stroke(if index % 2 == 0 { 2.1 } else { 1.5 });
                    bar.move_to(point(x, mid_y - px(height * 0.5)));
                    bar.line_to(point(x, mid_y + px(height * 0.5)));
                    if let Ok(path) = bar.build() {
                        let alpha = (0.30 + level * 0.64).clamp(0.0, 0.95);
                        let color = if index % 3 == 0 {
                            pulse_color
                        } else {
                            bar_color
                        };
                        window.paint_path(path, color.opacity(alpha));
                    }
                }
            },
        )
        .w(px(240.0))
        .h(px(24.0))
    }

    pub(super) fn render_caption(&self, cx: &mut Context<Self>) -> Div {
        let p = crate::theme::palette();
        let mut panel = div().flex_none().w_full().flex().flex_col().px_1().gap_2();
        let pending = !self.partial_transcript.trim().is_empty();
        let user = if pending {
            Some((self.partial_transcript.as_str(), 1.))
        } else {
            self.last_user_caption.as_ref().and_then(|(text, at)| {
                layout::caption_alpha(at.elapsed().as_secs_f32(), false, text.chars().count())
                    .map(|alpha| (text.as_str(), alpha))
            })
        };
        let answer = self
            .last_assistant_caption
            .as_ref()
            .filter(|_| !pending)
            .and_then(|(text, at)| {
                let speaking = self
                    .link
                    .voice()
                    .get()
                    .is_some_and(|s| s.mode == Mode::Speaking);
                layout::caption_alpha(at.elapsed().as_secs_f32(), speaking, text.chars().count())
                    .map(|alpha| (text.as_str(), alpha))
            });
        // Keep the latest answer at the top of the scrollable region. The
        // full exchange stays available even on a compact desktop window.
        let (body, alpha, is_reply) = if let Some((t, a)) = answer {
            (t, a, true)
        } else if let Some((t, a)) = user {
            (t, a, false)
        } else {
            return panel;
        };
        let heading = if is_reply {
            "ОТВЕТ"
        } else if pending {
            "СЛУШАЮ"
        } else {
            "ВЫ СКАЗАЛИ"
        };
        panel = panel.child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .w_full()
                .gap_1()
                .p_3()
                .rounded_xl()
                .border_1()
                .border_color(p.accent.opacity(alpha * 0.23))
                .bg(p.surface_raised.opacity(alpha * 0.87))
                .child(
                    div()
                        .flex()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(3.))
                                .h(px(12.))
                                .rounded_full()
                                .bg(p.accent.opacity(alpha)),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.accent.opacity(alpha))
                                .child(heading),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .id("caption-history")
                                .cursor_pointer()
                                .text_xs()
                                .text_color(p.text_soft.opacity(alpha))
                                .child("История ↗")
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.sheet = Some(Sheet::History);
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(15.))
                        .line_height(px(21.))
                        .text_color(p.text.opacity(alpha))
                        .whitespace_normal()
                        .child(body.to_owned()),
                ),
        );
        panel
    }
}
