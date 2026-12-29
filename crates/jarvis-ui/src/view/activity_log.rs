use super::*;

impl JarvisView {
    pub(super) fn render_activity(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let entries = self.activity.iter().map(|entry| {
            let status = match entry.kind.as_str() {
                "error" => p.danger,
                "assistant" | "action" => p.accent,
                "download" => p.text_muted,
                _ => p.text_faint,
            };
            div()
                .flex()
                .items_start()
                .gap_3()
                .p_3()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .child(div().w(px(7.)).h(px(7.)).mt_2().rounded_full().bg(status))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text)
                                        .child(
                                            entry
                                                .title
                                                .clone()
                                                .unwrap_or_else(|| entry.kind.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_faint)
                                        .whitespace_nowrap()
                                        .child(format_activity_time(entry.at)),
                                ),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.text_soft)
                                .whitespace_normal()
                                .child(entry.text.clone()),
                        )
                        .when_some(entry.detail.clone(), |row, detail| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .whitespace_normal()
                                    .child(detail),
                            )
                        }),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .min_w_0()
            .child(page_heading(
                "НАБЛЮДЕНИЕ / 05",
                "Журнал активности",
                "До 500 последних событий ядра хранятся локально в activity.jsonl.",
            ))
            .child(
                div().flex().justify_end().child(
                    Button::new("clear-activity")
                        .compact()
                        .label("Очистить журнал")
                        .on_click(cx.listener(|this, _, _, cx| {
                            activity::clear();
                            this.activity.clear();
                            let _ = this.backend.sender().send(UiMessage::ActivityCleared);
                            this.notify(ToastKind::Success, "Журнал очищен", cx);
                        })),
                ),
            )
            .child(
                div()
                    .id("activity-list")
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(entries),
            )
            .into_any_element()
    }
}
