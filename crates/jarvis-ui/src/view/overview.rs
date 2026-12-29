use super::*;

impl JarvisView {
    pub(super) fn render_overview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = crate::theme::palette();
        let state = self.link.voice().get().unwrap_or_default().mode;
        let greeting = format!("Привет, {}", self.settings.user_name);
        let name = if self.opening {
            "Подключаю микрофон"
        } else {
            match state {
                Mode::Idle if !self.settings.user_name.is_empty() => &greeting,
                Mode::Idle => "Я на связи",
                Mode::Listening => "Слушаю",
                Mode::Thinking => "Думаю",
                Mode::Speaking => "Отвечаю",
                Mode::Paused => "На паузе",
                Mode::Offline if !self.voice_checked => "Проверяю Jarvis Voice",
                Mode::Offline if !self.status.tts_ready => "Текстовый режим",
                Mode::Offline if !self.status.mic_granted => "Микрофон недоступен",
                Mode::Offline => "Движок не запущен",
            }
        };
        let help = match state {
            Mode::Listening if self.ptt_active => "Нажмите ещё раз, чтобы отправить".into(),
            Mode::Listening => "Говорите, я слушаю".into(),
            Mode::Speaking => "Нажмите на реактор, чтобы прервать ответ".into(),
            Mode::Thinking => "Нажмите на реактор, чтобы отменить запрос".into(),
            Mode::Paused => "Нажмите на реактор, чтобы продолжить".into(),
            Mode::Idle if !self.status.wake_word.is_empty() => {
                format!("Скажите «{}» или нажмите на реактор", self.status.wake_word)
            }
            Mode::Idle => "Нажмите на реактор и говорите".into(),
            Mode::Offline if !self.status.tts_ready => {
                "Напишите команду или настройте голос в Jarvis Voice".into()
            }
            Mode::Offline if !self.status.mic_granted => {
                "Разрешите доступ в настройках системы или напишите команду".into()
            }
            Mode::Offline => "Проверьте голосовой режим в настройках".into(),
        };
        let controls = div()
            .flex()
            .items_center()
            .gap_1()
            .when(cfg!(any(target_os = "macos", target_os = "windows")), |d| {
                d.child(
                    icon_btn("island", "icons/island.svg", p)
                        .on_click(cx.listener(|v, _, _, cx| v.show_island(0, cx))),
                )
            })
            .child(
                icon_btn(
                    "theme-switch",
                    if p.dark {
                        "icons/sun.svg"
                    } else {
                        "icons/moon.svg"
                    },
                    p,
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.dark_mode = !v.dark_mode;
                    crate::theme::apply(v.dark_mode, cx);
                    cx.notify();
                })),
            )
            .child(
                icon_btn("menu", "icons/more.svg", p).on_click(cx.listener(|v, _, _, cx| {
                    v.sheet = Some(Sheet::Launcher);
                    cx.notify();
                })),
            );
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px_4()
            .h(px(58.))
            .when(cfg!(target_os = "macos"), |d| d.pl(px(91.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .child(glyph("icons/jarvis.svg", p.accent, 26.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child("J A R V I S"),
                    ),
            )
            .child(controls);
        let ambient = jarvis_core::dive::screen_status();
        let screen_on = ambient.is_some();
        let label = div()
            .flex()
            .flex_col()
            .w_full()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_size(px(23.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_center()
                    .child(name.to_owned()),
            )
            .child(
                div()
                    .text_sm()
                    .text_center()
                    .text_color(p.text_soft)
                    .child(help),
            )
            .when_some(ambient, |d, (ready, summary)| {
                let tint = if ready { p.accent } else { p.text_soft };
                d.child(
                    div()
                        .id("screen-activity")
                        .cursor_pointer()
                        .flex()
                        .max_w_full()
                        .items_center()
                        .gap_1()
                        .rounded_full()
                        .bg(p.accent_soft)
                        .px_2()
                        .py_1()
                        .child(div().size(px(6.)).flex_none().rounded_full().bg(tint))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(11.))
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .overflow_hidden()
                                .text_color(tint)
                                .child(format!("Экран · {summary}")),
                        )
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.screen = Screen::Dive;
                            cx.notify();
                        })),
                )
            })
            .child(self.render_level_meter());
        let viewport = window.viewport_size();
        let h = viewport.height.as_f32();
        let w = viewport.width.as_f32();
        let d = layout::overview_diameter(
            w,
            h - if screen_on { 28. } else { 0. },
            self.pending_choice.is_some(),
        );
        let stage = div()
            .flex_none()
            .max_w(px(900.))
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .px_4()
            .gap_3()
            .pt(px(8. + ((h - 512. - d) * 0.32).clamp(0., 100.)))
            .pb_2()
            .child(self.render_orb_stage(d, cx))
            .child(label);
        let mut body = div()
            .flex_none()
            .max_w(px(900.))
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .px_4()
            .gap_2()
            .pb_2();
        if let Some(choice) = self.render_pending_choice(cx) {
            body = body.child(choice);
        }
        if state == Mode::Offline && self.pending_choice.is_none() {
            let mic_missing = self.status.tts_ready && !self.status.mic_granted;
            body=body.child(div().id("setup-shortcut").flex().items_center().gap_2().px_3().py_2()
                .cursor_pointer().rounded_full().bg(p.accent_soft).text_sm().text_color(p.accent)
                .child(glyph(if mic_missing{"icons/microphone.svg"}else{"icons/model.svg"},p.accent,17.))
                .child(if mic_missing{"Доступ к микрофону"}else{"Настроить Jarvis Voice"})
                .on_click(cx.listener(move|v,_,_,cx|{
                    if mic_missing{
                        #[cfg(windows)]
                        let _=std::process::Command::new("explorer.exe").arg("ms-settings:privacy-microphone").spawn();
                        #[cfg(target_os="macos")]
                        if jarvis_core::mic_access::request()=="denied" {
                            let _=std::process::Command::new("open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone").spawn();
                        }
                        v.screen=Screen::Integrations;
                    }else{v.screen=Screen::Settings;}
                    cx.notify();
                })));
        }
        body = body.child(self.render_caption(cx));
        if let Some((kind, msg)) = &self.toast
            && matches!(kind, ToastKind::Warning | ToastKind::Error)
        {
            body = body.child(
                div()
                    .id("alert")
                    .cursor_pointer()
                    .p_2()
                    .rounded_lg()
                    .w_full()
                    .bg(p.danger_soft)
                    .text_color(p.danger)
                    .text_sm()
                    .whitespace_normal()
                    .child(msg.clone())
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.toast = None;
                        cx.notify();
                    })),
            );
        }
        #[cfg(debug_assertions)]
        if self.debug_overlay {
            body = body.child(div().text_xs().child(format!(
                "MIC {:.2}    TTS {:.2}    FFT {:.2}",
                self.visual_mic_level,
                self.visual_tts_level,
                self.link.music().get()
            )));
        }
        let dock = div()
            .flex()
            .flex_none()
            .w_full()
            .items_center()
            .justify_between()
            .children(
                [
                    ("text", "icons/keyboard.svg", "Написать"),
                    ("history", "icons/history.svg", "История"),
                    ("tasks", "icons/tasks.svg", "Задачи"),
                    ("settings", "icons/settings.svg", "Настройки"),
                ]
                .map(|(id, path, title)| {
                    div()
                        .id(id)
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .py_2()
                        .rounded_xl()
                        .cursor_pointer()
                        .hover(|s| s.bg(p.surface_hover))
                        .active(|s| s.bg(p.accent_soft))
                        .child(glyph(path, p.text_soft, 20.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.text_muted)
                                .child(title),
                        )
                        .on_click(cx.listener(move |v, _, window, cx| {
                            match id {
                                "text" => {
                                    v.sheet = Some(Sheet::Text);
                                    v.composer.update(cx, |state, cx| state.focus(window, cx));
                                }
                                "history" => v.sheet = Some(Sheet::History),
                                "tasks" => v.screen = Screen::Tasks,
                                _ => v.screen = Screen::Settings,
                            }
                            cx.notify();
                        }))
                }),
            );
        let footer = div()
            .w_full()
            .max_w(px(760.))
            .self_center()
            .flex()
            .flex_col()
            .flex_none()
            .px_4()
            .pb_3()
            .pt_2()
            .gap_2()
            .child(self.player(w, cx))
            .when(
                cfg!(any(target_os = "macos", target_os = "windows")),
                |el| el.child(self.system_bar(cx)),
            )
            .child(dock);
        let handle = &self.scrolls.pages[Screen::Overview as usize];
        let scroll = div()
            .id("live-panel")
            .track_scroll(handle)
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let center = if h >= 610. {
            div()
                .w_full()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .child(stage)
                .child(
                    scroll_frame(handle, scroll.child(body), p)
                        .flex_1()
                        .overflow_hidden(),
                )
                .into_any_element()
        } else {
            scroll_frame(handle, scroll.child(stage).child(body), p)
                .overflow_hidden()
                .flex_1()
                .into_any_element()
        };
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(linear_gradient(180., p.bg_top, p.bg_bottom))
            .text_color(p.text)
            .child(header)
            .child(center)
            .child(footer);
        if let Some(sheet) = self.sheet {
            let panel = match sheet {
                Sheet::Text => self.render_text_sheet(cx),
                Sheet::Launcher => self.render_launcher_sheet(h, cx),
                Sheet::History => self.render_history_sheet(h, cx),
                Sheet::PcCommands => self.render_pc_sheet(h, cx),
            };
            root = root
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .id("veil")
                        .occlude()
                        .bg(Hsla::black().opacity(0.48))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.sheet = None;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(14.))
                        .left(px(((w - 560.) / 2.).max(12.)))
                        .right(px(((w - 560.) / 2.).max(12.)))
                        .occlude()
                        .child(panel),
                );
        }
        root.into_any_element()
    }
    pub(super) fn render_pill(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let mode = self.link.voice().get().unwrap_or_default().mode;
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .bg(linear_gradient(155., p.bg_top, p.bg_bottom))
            .text_color(p.text)
            .when(cfg!(target_os = "macos"), |d| d.pl(px(85.)))
            .child(self.render_orb_stage(57., cx))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
                    .child(div().text_xs().text_color(p.accent).child("J A R V I S"))
                    .child(div().text_sm().child(mode.label())),
            )
            .child(
                icon_btn("expand", "icons/expand.svg", p).on_click(cx.listener(
                    |v, _, window, cx| {
                        if v.pill_mode {
                            v.toggle_mini_mode(window, cx);
                        } else {
                            window
                                .resize(size(window.viewport_size().width.max(px(412.)), px(692.)));
                        }
                    },
                )),
            )
            .into_any_element()
    }
}
