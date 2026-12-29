use super::*;

impl JarvisView {
    pub(super) fn render_tasks(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let section_title = |text: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(3.)).h(px(14.)).rounded_full().bg(p.accent))
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(text),
                )
        };
        let tasks = self.tasks.clone().into_iter().map(|task| {
            let id = task.id;
            let complete = task.done;
            let text = task.text.clone();
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .p_2()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55));
            row = row.child(
                Button::new(format!("task-toggle-{id}"))
                    .compact()
                    .label(if complete { "✓" } else { "○" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match backend::task_set_done(id, !complete) {
                            Ok(()) => {
                                this.tasks = backend::tasks_list();
                                cx.notify();
                            }
                            Err(error) => this.notify(ToastKind::Error, error, cx),
                        }
                    })),
            );
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(if complete { p.text_faint } else { p.text })
                    .when(complete, |el| el.line_through())
                    .child(text),
            );
            row.child(
                Button::new(format!("task-remove-{id}"))
                    .compact()
                    .label("Удалить")
                    .on_click(
                        cx.listener(move |this, _, _, cx| match backend::task_remove(id) {
                            Ok(()) => {
                                this.tasks = backend::tasks_list();
                                cx.notify();
                            }
                            Err(error) => this.notify(ToastKind::Error, error, cx),
                        }),
                    ),
            )
        });
        let timers = self.timers.clone().into_iter().map(|timer| {
            let id = timer.id;
            let label = timer.label.clone();
            let remaining = format_duration(timer.remaining_secs);
            div()
                .flex()
                .items_center()
                .gap_2()
                .p_2()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55))
                .child(
                    svg()
                        .path("icons/timer.svg")
                        .size(px(17.))
                        .text_color(p.accent),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_sm().text_color(p.text).child(label))
                        .child(div().text_xs().text_color(p.text_muted).child(remaining)),
                )
                .child(
                    Button::new(format!("timer-stop-{id}"))
                        .compact()
                        .label("Стоп")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match this.backend.timer_cancel(id) {
                                Ok(()) => {
                                    this.timers = this.backend.timers_list();
                                    this.notify(ToastKind::Success, "Таймер остановлен", cx);
                                }
                                Err(error) => this.notify(ToastKind::Error, error, cx),
                            }
                        })),
                )
        });
        let schedules = self.schedules.clone().into_iter().map(|schedule| {
            let id = schedule.id;
            div()
                .flex()
                .items_start()
                .gap_2()
                .p_2()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55))
                .child(
                    svg()
                        .path("icons/calendar.svg")
                        .size(px(17.))
                        .text_color(p.accent),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_sm().text_color(p.text).child(schedule.prompt))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(schedule.when),
                        ),
                )
                .child(
                    Button::new(format!("schedule-remove-{id}"))
                        .compact()
                        .label("Удалить")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if backend::schedule_remove(id) {
                                this.schedules = backend::schedule_list();
                                this.notify(ToastKind::Success, "Расписание удалено", cx);
                            } else {
                                this.notify(ToastKind::Warning, "Задача расписания не найдена", cx);
                            }
                        })),
                )
        });

        let elapsed = self.elapsed + self.stopwatch.map_or(Duration::ZERO, |t| t.elapsed());
        let watch = card(p).child(section_title("Секундомер")).child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().text_lg().text_color(p.accent).child(format!(
                    "{:02}:{:02}.{}",
                    elapsed.as_secs() / 60,
                    elapsed.as_secs() % 60,
                    elapsed.subsec_millis() / 100
                )))
                .child(
                    Button::new("sw-toggle")
                        .label(if self.stopwatch.is_some() {
                            "Пауза"
                        } else {
                            "Старт"
                        })
                        .on_click(cx.listener(|v, _, _, cx| {
                            if let Some(start) = v.stopwatch.take() {
                                v.elapsed += start.elapsed();
                            } else {
                                v.stopwatch = Some(Instant::now());
                            }
                            cx.notify();
                        })),
                )
                .child(Button::new("sw-reset").label("Сброс").on_click(cx.listener(
                    |v, _, _, cx| {
                        v.stopwatch = None;
                        v.elapsed = Duration::ZERO;
                        cx.notify();
                    },
                ))),
        );
        let mut task_panel = card(p).child(section_title("Список задач")).child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(Input::new(&self.task_input).w_full())
                .child(
                    Button::new("add-task")
                        .primary()
                        .label("Добавить")
                        .on_click(cx.listener(|this, _, window, cx| this.add_task(window, cx))),
                ),
        );
        if self.tasks.is_empty() {
            task_panel = task_panel.child(
                div()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child("Пока нет задач."),
            );
        }
        task_panel = task_panel.children(tasks);

        let timer_panel = card(p)
            .child(section_title("Таймер"))
            .child(Input::new(&self.timer_label_input))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Input::new(&self.timer_input).w(px(120.)))
                    .child(div().text_xs().text_color(p.text_muted).child("секунд"))
                    .child(
                        Button::new("start-timer")
                            .primary()
                            .label("Запустить")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_timer(window, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child("Активные таймеры"),
            )
            .children(timers);

        let schedule_panel = card(p)
            .child(section_title("Ежедневное расписание"))
            .child(Input::new(&self.schedule_prompt_input))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Input::new(&self.schedule_time_input).w(px(110.)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child("каждый день"),
                    )
                    .child(
                        Button::new("add-schedule")
                            .primary()
                            .label("Создать")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_schedule(window, cx)),
                            ),
                    ),
            )
            .children(schedules);

        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .min_w_0()
            .child(page_heading(
                "ПЛАНИРОВАНИЕ / 04",
                "Задачи и таймеры",
                "Планируйте дела, запускайте таймеры и задавайте расписание.",
            ))
            .child(watch)
            .child(timer_panel)
            .child(task_panel)
            .child(schedule_panel)
            .into_any_element()
    }
}
