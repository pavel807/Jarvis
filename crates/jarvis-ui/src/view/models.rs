use super::*;

impl JarvisView {
    pub(super) fn render_models(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let cards = self.models.clone().into_iter().map(|model| {
            let name = model.name.clone();
            let title = model.title.clone();
            let role = "Языковая модель";
            let state = self.downloads.get(&name);
            let busy = matches!(state, Some(Transfer::Running { .. }));
            let error = if let Some(Transfer::Failed(message)) = state {
                Some(message.clone())
            } else {
                None
            };
            let selected = model.role == "llm"
                && self.settings.llm_source == "local"
                && self.settings.llm_local_model == name;
            let mut bar = None;
            let status = match state {
                Some(Transfer::Running { started, pct }) => {
                    let elapsed = started.elapsed().as_secs();
                    let clock = format!("{}:{:02}", elapsed / 60, elapsed % 60);
                    match pct {
                        None => format!("Подключение · {clock}"),
                        Some(0) => format!("Получаю данные · {clock}"),
                        Some(n) => {
                            bar = Some(*n);
                            if *n == 99 {
                                format!("Завершаю · {n}% · {clock}")
                            } else {
                                format!("Загрузка · {n}% · {clock}")
                            }
                        }
                    }
                }
                Some(Transfer::Failed(_)) if !model.installed => "Загрузка не удалась".into(),
                _ if model.installed => {
                    let label = if selected {
                        match self.status.llm_status.as_str() {
                            "failed" => "Не удалось запустить",
                            "loading" => "Запускаю модель",
                            "ready" if self.status.llm_model.as_deref() == Some(&name) => {
                                "Подключена"
                            }
                            _ => "Установлена",
                        }
                    } else {
                        "Установлена"
                    };
                    format!("{label} · {} МБ", model.size_mb)
                }
                _ if model.size_mb > 0 => format!("Скачать ≈ {} МБ", model.size_mb),
                _ => "Не установлена".into(),
            };
            let note = model.note.clone().unwrap_or_default();
            let installed = model.installed;
            let model_for_download = name.clone();
            let model_for_remove = name.clone();
            let mut actions = div().flex().items_center().justify_end().gap_2().w_full();
            if busy {
                let progress = bar.map(|x| x as f32 / 100.).unwrap_or(0.);
                actions = actions.child(
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .bg(p.accent_soft)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative(progress))
                                .bg(p.accent),
                        ),
                );
            } else if installed {
                if model.role == "llm" {
                    let selected_name = name.clone();
                    let is_selected = selected && self.status.llm_status != "failed";
                    actions = actions.child(
                        Button::new(format!("select-{name}"))
                            .label(if is_selected {
                                "Выбрана"
                            } else {
                                "Использовать"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut next = this.settings.clone();
                                next.llm_local_model = selected_name.clone();
                                next.llm_source = "local".into();
                                next.llm_model = selected_name.clone();
                                this.downloads.clear(&selected_name);
                                if this.settings.llm_source == "local"
                                    && this.settings.llm_local_model == selected_name
                                    && this.status.llm_status == "failed"
                                {
                                    this.backend.llm_reload();
                                    cx.notify();
                                    return;
                                }
                                this.local_model_choice = selected_name.clone();
                                this.local_picker_open = false;
                                this.persist_settings(next, cx);
                            })),
                    );
                }
                actions = actions.child(
                    Button::new(format!("remove-{name}"))
                        .label("Удалить")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match backend::remove_model(&model_for_remove) {
                                Ok(()) => {
                                    this.downloads.clear(&model_for_remove);
                                    this.backend.refresh_models();
                                    this.notify(ToastKind::Success, "Модель удалена", cx);
                                }
                                Err(error) => this.notify(ToastKind::Error, error, cx),
                            }
                        })),
                );
            } else {
                actions = actions.child(
                    Button::new(format!("download-{name}"))
                        .primary()
                        .label(if error.is_some() {
                            "Повторить"
                        } else {
                            "Скачать"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.downloads.begin(&model_for_download) {
                                return;
                            }
                            if let Err(e) =
                                backend::download_model(&this.backend, &model_for_download)
                            {
                                this.downloads.finish(&model_for_download, Err(e));
                            }
                            cx.notify();
                        })),
                );
            }
            card(p)
                .gap_2()
                .p_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .w(px(38.))
                                .h(px(38.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_lg()
                                .border_1()
                                .border_color(p.accent.opacity(0.22))
                                .bg(p.accent_soft)
                                .child(
                                    svg()
                                        .path("icons/model.svg")
                                        .size(px(20.))
                                        .text_color(p.accent),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if error.is_some() {
                                            p.danger
                                        } else if installed || busy {
                                            p.accent
                                        } else {
                                            p.text_muted
                                        })
                                        .whitespace_normal()
                                        .child(format!("{role} · {status}")),
                                ),
                        ),
                )
                .when(!note.is_empty(), |row| {
                    row.child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .whitespace_normal()
                            .child(note),
                    )
                })
                .when_some(error, |row, message| {
                    row.child(
                        div()
                            .text_xs()
                            .whitespace_normal()
                            .text_color(p.danger)
                            .child(message),
                    )
                })
                .child(actions)
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .min_w_0()
            .child(page_heading(
                "РЕСУРСЫ / 03",
                "Модели",
                "Локальные языковые модели для ответов в чате.",
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child(format!("{} элементов каталога", self.models.len())),
                    )
                    .child(
                        Button::new("refresh-model-list")
                            .compact()
                            .label("Обновить")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.backend.refresh_models();
                                this.notify(ToastKind::Info, "Каталог обновляется", cx);
                            })),
                    ),
            )
            .children(cards)
            .into_any_element()
    }
}
