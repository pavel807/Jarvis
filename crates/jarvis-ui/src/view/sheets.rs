use super::*;

impl JarvisView {
    pub(super) fn render_text_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        sheet_card(p)
            .id("text-sheet")
            .with_animation(
                "text-sheet-enter",
                Animation::new(Duration::from_millis(240)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                |element, progress| element.opacity(progress),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                svg()
                                    .path("icons/keyboard.svg")
                                    .size(px(17.))
                                    .text_color(p.accent),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_soft)
                                    .child("ТЕКСТОВАЯ КОМАНДА"),
                            ),
                    )
                    .child(
                        div()
                            .id("close-text-sheet")
                            .cursor_pointer()
                            .hover(|style| style.bg(p.surface_hover).border_color(p.accent))
                            .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
                            .px_2()
                            .py_1()
                            .rounded_lg()
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.text_muted)
                            .child("Закрыть")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sheet = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(Input::new(&self.composer).w_full())
            .child(
                div().flex().justify_end().child(
                    Button::new("send-sheet-command")
                        .primary()
                        .label("Отправить")
                        .on_click(cx.listener(|this, _, window, cx| this.send_message(window, cx))),
                ),
            )
            .into_any_element()
    }

    pub(super) fn render_history_sheet(&self, height: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let mut list = div()
            .id("history-sheet-scroll")
            .track_scroll(&self.scrolls.history)
            .pr(px(16.))
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .min_h_0()
            .max_h(px(layout::list_height(height, 530.)))
            .overflow_y_scroll();
        for line in self.chat.iter().rev().take(100) {
            let (label, color) = match line.role {
                ChatRole::User => ("ВЫ", p.accent),
                ChatRole::Assistant => ("ОТВЕТ", p.ember),
                ChatRole::System => ("СИСТЕМА", p.text_muted),
            };
            list = list.child(
                div()
                    .flex_none()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(p.border)
                    .bg(p.surface_inset.opacity(0.55))
                    .child(div().text_xs().text_color(color).child(label))
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text_soft)
                            .whitespace_normal()
                            .child(line.text.clone()),
                    ),
            );
        }
        if self.chat.is_empty() {
            list = list.child(
                div()
                    .p_2()
                    .text_sm()
                    .text_color(p.text_muted)
                    .child("История пока пуста"),
            );
        }
        sheet_card(p)
            .id("history-sheet")
            .with_animation(
                "history-sheet-enter",
                Animation::new(Duration::from_millis(240)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                |element, progress| element.opacity(progress),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                svg()
                                    .path("icons/history.svg")
                                    .size(px(17.))
                                    .text_color(p.accent),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_soft)
                                    .child("ИСТОРИЯ КОМАНД"),
                            ),
                    )
                    .child(
                        div()
                            .id("close-history-sheet")
                            .cursor_pointer()
                            .hover(|style| style.bg(p.surface_hover).border_color(p.accent))
                            .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
                            .px_2()
                            .py_1()
                            .rounded_lg()
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.text_muted)
                            .child("Закрыть")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sheet = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(scroll_frame(&self.scrolls.history, list, p))
            .into_any_element()
    }

    pub(super) fn render_pc_sheet(&self, height: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let mut list = div()
            .id("pc-commands-list")
            .track_scroll(&self.scrolls.commands)
            .pr(px(16.))
            .flex()
            .flex_col()
            .w_full()
            .min_h_0()
            .max_h(px(layout::list_height(height, 490.)))
            .overflow_y_scroll()
            .gap_1();
        let mut index = 0usize;
        for &(title, rows) in jarvis_core::core::pc_intent::GROUPS {
            list = list.child(
                div()
                    .flex_none()
                    .mt_2()
                    .px_2()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.accent)
                    .child(title),
            );
            for &(names, _) in rows {
                let phrase = names.split('|').next().unwrap_or("");
                let label = match phrase {
                    "выключи звук" => "выключи звук  ·  mute",
                    "верни звук" => "верни звук  ·  unmute",
                    _ => phrase,
                };
                list = list.child(
                    div()
                        .id(("pc-example", index))
                        .flex_none()
                        .w_full()
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .rounded_lg()
                        .text_sm()
                        .text_color(p.text)
                        .hover(move |style| style.bg(p.accent_soft))
                        .child(label)
                        .on_click(cx.listener(move |v, _, window, cx| {
                            v.sheet = Some(Sheet::Text);
                            v.composer.update(cx, |state, cx| {
                                state.set_value(phrase, window, cx);
                                state.focus(window, cx);
                            });
                            cx.notify();
                        })),
                );
                index += 1;
            }
        }
        sheet_card(p)
            .id("pc-help")
            .max_h(px((height - 60.).max(140.)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child("Команды ПК"),
                    )
                    .child(
                        Button::new("close-pc-help")
                            .label("Закрыть")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.sheet = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(p.text_soft)
                    .whitespace_normal()
                    .child(
                        "Скажите фразу или нажмите, чтобы вставить её в чат. Числа можно менять.",
                    ),
            )
            .child(scroll_frame(&self.scrolls.commands, list, p))
            .into_any_element()
    }

    pub(super) fn render_launcher_sheet(&self, height: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let paused = self.status.paused;
        let quick_tile = |icon_path: &'static str, label: &'static str| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .child(svg().path(icon_path).size(px(17.)).text_color(p.accent))
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_soft)
                        .whitespace_nowrap()
                        .child(label),
                )
        };
        let quick_actions = div()
            .grid()
            .grid_cols(2)
            .gap_2()
            .child(
                Button::new("launcher-voice")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile("icons/microphone.svg", "Голосовая команда"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sheet = None;
                        this.screen = Screen::Overview;
                        this.activate_orb(cx);
                    })),
            )
            .child(
                Button::new("launcher-timer-5")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile("icons/timer.svg", "Таймер · 5 минут"))
                    .on_click(cx.listener(|this, _, _, cx| this.start_quick_timer(5, cx))),
            )
            .child(
                Button::new("launcher-timer-15")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile("icons/timer.svg", "Таймер · 15 минут"))
                    .on_click(cx.listener(|this, _, _, cx| this.start_quick_timer(15, cx))),
            )
            .child(
                Button::new("launcher-mini")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile("icons/overview.svg", "Мини-режим"))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_mini_mode(window, cx))),
            )
            .child(
                Button::new("launcher-stop-speech")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile("icons/stop.svg", "Остановить речь"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.backend.stop_speech();
                        this.notify(ToastKind::Info, "Озвучивание остановлено", cx);
                    })),
            )
            .child(
                Button::new("launcher-pause")
                    .w_full()
                    .h(px(54.0))
                    .rounded_xl()
                    .child(quick_tile(
                        "icons/shield-check.svg",
                        if paused {
                            "Продолжить"
                        } else {
                            "Пауза"
                        },
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sheet = None;
                        this.toggle_pause(cx);
                    })),
            );

        let mut destinations = div().flex_none().flex().flex_col().gap_1();
        for (id, label, icon_path, target) in [
            (
                "launcher-models",
                "Модели",
                "icons/model.svg",
                Screen::Models,
            ),
            (
                "launcher-tasks",
                "Задачи и таймеры",
                "icons/tasks.svg",
                Screen::Tasks,
            ),
            (
                "launcher-activity",
                "Журнал активности",
                "icons/activity.svg",
                Screen::Activity,
            ),
            (
                "launcher-integrations",
                "Интеграции",
                "icons/integrations.svg",
                Screen::Integrations,
            ),
            (
                "launcher-dive",
                "Компьютерное управление",
                "icons/dive.svg",
                Screen::Dive,
            ),
            (
                "launcher-settings",
                "Настройки",
                "icons/settings.svg",
                Screen::Settings,
            ),
        ] {
            destinations = destinations.child(
                div()
                    .id(id)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .p_1()
                    .rounded_xl()
                    .hover(|style| style.bg(p.surface_hover))
                    .active(|style| style.bg(p.accent_soft_strong))
                    .child(
                        div()
                            .w(px(30.))
                            .h(px(30.))
                            .rounded_lg()
                            .bg(p.accent_soft)
                            .border_1()
                            .border_color(p.accent.opacity(0.22))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(svg().path(icon_path).size(px(16.)).text_color(p.accent)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_left()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(label),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.screen = target;
                        this.sheet = None;
                        cx.notify();
                    })),
            );
        }

        let launcher_body = div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .id("launcher-list")
            .track_scroll(&self.scrolls.launcher)
            .pr(px(16.))
            .min_h_0()
            .max_h(px(layout::list_height(height, 410.)))
            .overflow_y_scroll()
            .child(
                Button::new("launch-pc-list")
                    .w_full()
                    .flex_none()
                    .label("Команды ПК · без модели")
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.sheet = Some(Sheet::PcCommands);
                        cx.notify();
                    })),
            )
            .child(quick_actions.flex_none())
            .child(div().h(px(1.)).w_full().bg(p.border))
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child("ПАНЕЛИ JARVIS"),
            )
            .child(destinations);

        sheet_card(p)
            .id("launcher-sheet")
            .border_color(p.border_strong)
            .max_h(px((height - 60.).max(140.)))
            .with_animation(
                "launcher-panel-enter",
                Animation::new(Duration::from_millis(220)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                |element, progress| element.opacity(progress),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child("Меню запуска"),
                            )
                            .child(div().text_xs().text_color(p.text_muted).child(
                                if cfg!(windows) {
                                    "Быстрые действия · Ctrl+K"
                                } else {
                                    "Быстрые действия · ⌘K"
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("close-launcher")
                            .cursor_pointer()
                            .hover(|style| style.bg(p.surface_hover).border_color(p.accent))
                            .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
                            .px_2()
                            .py_1()
                            .rounded_lg()
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.text_soft)
                            .child("Закрыть")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sheet = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(scroll_frame(&self.scrolls.launcher, launcher_body, p))
            .into_any_element()
    }

    pub(super) fn render_pending_choice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = crate::theme::palette();
        let choice = self.pending_choice.as_ref()?;
        let choice_id = choice.id;
        let mut options = div().flex().flex_col().gap_2();
        for (index, label) in choice.options.iter() {
            let index = *index as u64;
            options = options.child(
                Button::new(format!("resolve-choice-{choice_id}-{index}"))
                    .label(label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(error) = this.backend.resolve_choice(choice_id, Some(index)) {
                            this.toast = Some((ToastKind::Error, error));
                        }
                        this.pending_choice = None;
                        cx.notify();
                    })),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .w_full()
                .gap_2()
                .p_3()
                .rounded_xl()
                .bg(p.ember_soft)
                .border_1()
                .border_color(p.ember.opacity(0.40))
                .child(div().text_xs().text_color(p.ember).child("НУЖЕН ВЫБОР"))
                .child(
                    div()
                        .text_sm()
                        .text_color(p.text)
                        .whitespace_normal()
                        .child(choice.prompt.clone()),
                )
                .child(options)
                .child(
                    div()
                        .id("cancel-pending-choice")
                        .cursor_pointer()
                        .hover(|style| style.bg(p.surface_hover).border_color(p.accent))
                        .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
                        .self_start()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .text_xs()
                        .text_color(p.text_muted)
                        .child("Отмена")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.backend.resolve_choice(choice_id, None);
                            this.pending_choice = None;
                            cx.notify();
                        })),
                ),
        )
    }
}
