use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Launch {
    Film,
    Brief,
    Name,
    Voice,
    Done,
}

impl Launch {
    fn initial(seen: bool, reduced: bool) -> Self {
        match (seen, reduced) {
            (false, false) => Self::Film,
            (false, true) => Self::Name,
            (true, false) => Self::Brief,
            (true, true) => Self::Done,
        }
    }
    pub(super) fn new(pill: bool, reduced: bool) -> Self {
        if pill || std::env::args_os().any(|a| a == "--dive" || a == "--setup-permissions") {
            return Self::Done;
        }
        Self::initial(
            jarvis_core::paths::app_data_dir()
                .join("welcome-v2")
                .is_file(),
            reduced,
        )
    }
    fn duration(self) -> Option<f32> {
        match self {
            Self::Film => Some(2.65),
            Self::Brief => Some(0.78),
            _ => None,
        }
    }
}

fn ramp(t: f32, start: f32, end: f32) -> f32 {
    let u = ((t - start) / (end - start)).clamp(0., 1.);
    u * u * (3. - 2. * u)
}

// Draw three phase-offset ribbons. Each sample travels from a voice waveform
// to the corresponding point on the lens rim, in the canvas's local coordinates.
fn ribbons(t: f32, p: Palette) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let radius = f32::from(bounds.size.height) * 0.46;
            let span = f32::from(bounds.size.width) * 0.49;
            for layer in 0..3_u16 {
                let phase = f32::from(layer);
                let mut path = round_stroke(1.6 - 0.35 * phase);
                for i in 0..=144_u16 {
                    let u = f32::from(i) / 144.;
                    let x = 2. * u - 1.;
                    let envelope = (1. - x * x).powi(3);
                    let fold = ramp(t - 0.04 * phase, 0.1, 0.62);
                    let angle = std::f32::consts::TAU * (u + 0.42 * fold + t * 0.13);
                    let wave = (x * 10. + phase * 0.85 - t * 21.).sin() * envelope * 0.38;
                    let r = radius * (1. + phase * 0.06) * (1. - 0.27 * ramp(t, 0.58, 0.94));
                    let at = center
                        + point(
                            px(span * x * (1. - fold) + angle.cos() * r * fold),
                            px(radius * wave * (1. - fold) + angle.sin() * r * fold),
                        );
                    if i == 0 {
                        path.move_to(at);
                    } else {
                        path.line_to(at);
                    }
                }
                if let Ok(path) = path.build() {
                    let color = if layer == 0 { p.accent } else { p.energy };
                    window.paint_path(
                        path,
                        color.opacity((0.95 - 0.28 * phase) * (1. - ramp(t, 0.64, 0.95))),
                    );
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

impl JarvisView {
    pub(super) fn advance_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(duration) = self.launch.duration()
            && (cx.reduce_motion() || self.intro.elapsed().as_secs_f32() >= duration)
        {
            self.end_film(window, cx);
        }
    }
    fn end_film(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.launch == Launch::Film {
            self.launch = Launch::Name;
            self.user_input.update(cx, |s, cx| s.focus(window, cx));
        } else {
            self.launch = Launch::Done;
        }
        cx.notify();
    }
    pub(super) fn finish_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.launch != Launch::Brief {
            let dir = jarvis_core::paths::app_data_dir();
            if let Err(e) = std::fs::create_dir_all(&dir)
                .and_then(|_| std::fs::write(dir.join("welcome-v2"), b"1"))
            {
                self.notify(
                    ToastKind::Error,
                    format!("Не удалось запомнить завершение настройки: {e}"),
                    cx,
                );
            }
        }
        self.launch = Launch::Done;
        window.blur(cx);
        self.reveal(Screen::Overview, window, cx);
    }
    pub(super) fn profile_name(&self, cx: &App) -> String {
        self.user_input
            .read(cx)
            .value()
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(48)
            .collect()
    }
    pub(super) fn confirm_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.settings.clone();
        next.user_name = self.profile_name(cx);
        if next.user_name != self.settings.user_name {
            self.persist_settings(next, cx);
        }
        self.launch = Launch::Voice;
        window.blur(cx);
        cx.notify();
    }
    pub(super) fn voice_panel(&self, cx: &Context<Self>) -> Div {
        let p = crate::theme::palette();
        let mut panel = div().flex().flex_col().gap_3().w_full().text_color(p.text)
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Jarvis Voice"))
            .child(div().text_sm().text_color(p.text_soft).whitespace_normal().child("Распознавание и синтез речи, проверка голоса и поиск по смыслу. Все четыре модели работают на устройстве."));
        match self.downloads.get(backend::VOICE) {
            Some(Transfer::Running { pct, .. }) => {
                let value = pct.unwrap_or(0);
                panel = panel
                    .child(div().text_sm().child(match value {
                        0 => "Проверяю файлы…".into(),
                        99.. => "Завершаю установку…".into(),
                        n => format!("Загрузка · {n}%"),
                    }))
                    .child(
                        div().w_full().h_1().rounded_full().bg(p.accent_soft).child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(p.accent)
                                .w(relative(f32::from(value) / 100.)),
                        ),
                    );
            }
            _ if !self.voice_checked => panel = panel.child("Проверяю установку…"),
            _ if self.status.tts_ready => {
                panel = panel.child(
                    div()
                        .text_sm()
                        .text_color(p.accent)
                        .child("Голосовой пакет установлен"),
                )
            }
            state => {
                if let Some(Transfer::Failed(error)) = state {
                    panel = panel.child(
                        div()
                            .text_sm()
                            .text_color(p.danger)
                            .whitespace_normal()
                            .child(error.clone()),
                    );
                }
                panel = panel.child(div().text_sm().text_color(p.text_soft).whitespace_normal().child("Для голоса нужен весь пакет. С Hugging Face загрузятся только недостающие или повреждённые файлы — до 1,82 ГБ."))
                    .child(Button::new("install-voice").primary().label(if state.is_some() {"Повторить загрузку"} else {"Скачать Jarvis Voice"}).on_click(cx.listener(|v,_,_,cx| {
                        if v.downloads.begin(backend::VOICE) {
                            if let Err(error) = backend::download_model(&v.backend, backend::VOICE) { v.downloads.finish(backend::VOICE,Err(error)); }
                            cx.notify();
                        }
                    })));
            }
        }
        panel
    }
    pub(super) fn render_welcome(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let shell = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(linear_gradient(165., p.bg_top, p.bg_bottom))
            .text_color(p.text);
        if let Some(duration) = self.launch.duration() {
            window.request_animation_frame();
            let t = (self.intro.elapsed().as_secs_f32() / duration).min(1.);
            let d = (f32::from(window.viewport_size().height) * 0.32).clamp(84., 210.);
            let brief = self.launch == Launch::Brief;
            let mut frame = self.frame;
            frame.ignition = 1. - ramp(t, 0.18, 0.7);
            frame.pulse = (t * std::f32::consts::PI).sin();
            let title = if brief && !self.settings.user_name.is_empty() {
                format!("Привет, {}", self.settings.user_name)
            } else {
                "Jarvis".into()
            };
            return shell
                .relative()
                .gap_4()
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w_full()
                        .h(px(d * 1.32))
                        .child(
                            div()
                                .relative()
                                .size(px(d))
                                .opacity(ramp(t, 0.25, 0.65))
                                .child(reactor::core(d, frame, p.energy, p.energy_hot)),
                        )
                        .child(ribbons(t, p)),
                )
                .child(
                    div()
                        .text_3xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_center()
                        .opacity(ramp(t, 0.28, 0.65))
                        .child(title),
                )
                .child(
                    div().absolute().bottom_6().child(
                        Button::new("skip-film")
                            .ghost()
                            .label("Пропустить заставку")
                            .on_click(cx.listener(|v, _, w, cx| v.end_film(w, cx))),
                    ),
                )
                .into_any_element();
        }
        let name_step = self.launch == Launch::Name;
        let greeting = if name_step {
            "Здравствуйте! Я Джарвис".to_owned()
        } else if self.settings.user_name.is_empty() {
            "Настроим голос?".into()
        } else {
            format!("Приятно познакомиться, {}!", self.settings.user_name)
        };
        let content = div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .max_w(rems(26.))
            .px_6()
            .py_8()
            .gap_4()
            .child(div().relative().size(px(106.)).child(reactor::core(
                106.,
                Frame::default(),
                p.energy,
                p.energy_hot,
            )))
            .child(
                div()
                    .text_xl()
                    .text_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(greeting),
            )
            .when(name_step, |d| {
                d.child("Как к вам обращаться?")
                    .child(Input::new(&self.user_input).w_full())
                    .child(
                        Button::new("welcome-next")
                            .primary()
                            .w_full()
                            .label("Продолжить")
                            .on_click(cx.listener(|v, _, w, cx| v.confirm_name(w, cx))),
                    )
            })
            .when(!name_step, |d| d.child(self.voice_panel(cx)))
            .child(
                Button::new("welcome-skip")
                    .ghost()
                    .label(if name_step {
                        "Пропустить настройку"
                    } else if self.status.tts_ready {
                        "Начать"
                    } else if self.downloads.busy() {
                        "Продолжить в фоне"
                    } else {
                        "Настроить позже"
                    })
                    .on_click(cx.listener(|v, _, w, cx| v.finish_welcome(w, cx))),
            )
            .child(
                div()
                    .text_xs()
                    .text_center()
                    .text_color(p.text_soft)
                    .child("Имя и голос можно изменить в настройках."),
            );
        div()
            .id("welcome-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(shell.min_h_full().h_auto().child(content))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::Launch;
    #[test]
    fn setup_never_expires_and_reduced_motion_skips_only_the_film() {
        assert_eq!(Launch::initial(false, true), Launch::Name);
        assert_eq!(Launch::initial(true, true), Launch::Done);
        assert_eq!(Launch::initial(true, false), Launch::Brief);
        assert_eq!(Launch::initial(false, false), Launch::Film);
        assert!(Launch::Name.duration().is_none() && Launch::Voice.duration().is_none());
    }
}
