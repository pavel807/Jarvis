use super::*;

impl JarvisView {
    pub(super) fn render_integrations(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let plugins = self.plugins.clone().into_iter().map(|plugin| {
            let status = plugin.error.clone().unwrap_or_else(|| "Загружен".into());
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .whitespace_normal()
                                .child(plugin.name),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(if plugin.error.is_some() {
                                    p.danger
                                } else {
                                    p.accent
                                })
                                .child(status),
                        ),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.text_muted)
                        .whitespace_normal()
                        .child(plugin.description),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.text_faint)
                        .whitespace_normal()
                        .child(format!(
                            "{} · capabilities: {}",
                            plugin.source,
                            plugin.capabilities.join(", ")
                        )),
                )
        });
        #[cfg(not(target_os = "macos"))]
        let permissions = self.permissions.clone().into_iter().map(|permission| {
            div()
                .flex()
                .items_start()
                .gap_3()
                .p_3()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55))
                .child(
                    svg()
                        .path(if permission.granted {
                            "icons/shield-check.svg"
                        } else {
                            "icons/shield-alert.svg"
                        })
                        .size(px(19.))
                        .text_color(if permission.granted {
                            p.accent
                        } else {
                            p.ember
                        }),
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
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(permission.title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(permission.purpose),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(if permission.granted {
                                    p.accent
                                } else {
                                    p.text_muted
                                })
                                .child(if permission.granted {
                                    "Разрешено".to_string()
                                } else {
                                    permission.remedy
                                }),
                        ),
                )
        });
        #[cfg(target_os = "macos")]
        let permission_panel = self.access_panel(cx);
        #[cfg(not(target_os = "macos"))]
        let permission_panel = self
            .panel(
                "Разрешения системы",
                "Проверка доступов, необходимых голосовому и системному контуру.",
            )
            .children(permissions);
        let telegram = self.telegram_chats.clone().into_iter().map(|chat| {
            let name = if chat.name.is_empty() {
                format!("Chat {}", chat.chat_id)
            } else {
                chat.name.clone()
            };
            let access = if chat.blocked {
                "Заблокирован"
            } else if chat.allowed {
                "Разрешён"
            } else {
                "Ожидает разрешения"
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .p_3()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.55))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(div().text_sm().text_color(p.text).child(name))
                        .child(div().text_xs().text_color(p.text_muted).child(format!(
                            "{} · {}",
                            chat.username.unwrap_or_default(),
                            access
                        ))),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .min_w_0()
            .child(page_heading(
                "СВЯЗЬ / 06",
                "Интеграции",
                "Разрешения, плагины Spark и Telegram.",
            ))
            .child(permission_panel)
            .child(
                self.panel(
                    "Плагины",
                    "Загруженные локальные инструменты. Ошибки загрузки показаны явно.",
                )
                .children(plugins),
            )
            .child(
                self.panel("Telegram", "Обнаруженные чаты и текущая политика доступа.")
                    .children(telegram),
            )
            .child(
                Button::new("reload-integrations")
                    .label("Обновить интеграции")
                    .on_click(cx.listener(|this, _, _, cx| {
                        #[cfg(not(target_os = "macos"))]
                        {
                            this.permissions = backend::permissions_list();
                        }
                        #[cfg(target_os = "macos")]
                        this.access.refresh();
                        this.telegram_chats = backend::telegram_chats();
                        backend::plugins_load_async(&this.backend);
                        this.notify(ToastKind::Info, "Интеграции обновляются", cx);
                    })),
            )
            .into_any_element()
    }
}
