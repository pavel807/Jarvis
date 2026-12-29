//! The stand-alone listening window observes the existing media entity.
//! It owns no capture device, player subscription, or second animation clock.
use crate::{app::IslandApp, reactor, widgets::player};
use gpui_kit::*;

struct Studio {
    owner: Entity<IslandApp>,
}

pub fn show(app: &mut IslandApp, cx: &mut Context<IslandApp>) {
    if let Some(window) = app.studio()
        && window
            .update(cx, |_, window, cx| {
                cx.activate(true);
                window.activate_window();
            })
            .is_ok()
    {
        return;
    }
    let owner = cx.entity();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(390.), px(660.)), cx)),
        window_min_size: Some(size(px(330.), px(552.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Jarvis Island".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        let handle = window.window_handle();
        owner.update(cx, |app, cx| {
            app.attach_studio(handle, cx);
        });
        cx.activate(true);
        window.activate_window();
        cx.new(move |cx: &mut Context<Studio>| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            cx.on_release(|studio, cx| studio.owner.update(cx, |app, _| app.detach_studio()))
                .detach();
            Studio { owner }
        })
    })
    .detach_and_log_err(cx);
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app = self.owner.read(cx).view();
        let theme = app.colors;
        let frame = app.frame;
        let d = (window.viewport_size().height.as_f32() - 371.).clamp(152., 260.);
        let (label, interactive) = if app.media.has_info() {
            (
                if app.media.is_playing() {
                    "Пауза"
                } else {
                    "Воспроизвести"
                },
                true,
            )
        } else if app.media.audio_only() {
            ("Системный звук", false)
        } else {
            ("Нет трека", false)
        };
        let status = if app.media.live() {
            "Живой звук"
        } else if app.media.is_playing() {
            "Играет"
        } else if app.media.has_info() {
            "Пауза"
        } else {
            "Ожидание"
        };
        let controls = self
            .owner
            .update(cx, |app, cx| player::render(&app.view(), theme, cx));
        let orb = div().id("studio-core").rounded_full().child(reactor::core(
            d,
            frame,
            theme.accent,
            theme.flare,
        ));
        let orb = if interactive {
            orb.cursor_pointer()
                .active(|s| s.opacity(0.83))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.owner
                        .read(cx)
                        .transport(crate::bridge::Transport::Toggle)
                }))
        } else {
            orb
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_between()
            .py(px(22.))
            .px(px(20.))
            .bg(linear_gradient(
                152.,
                linear_color_stop(theme.ink, 0.),
                linear_color_stop(rgb(0x050608), 1.),
            ))
            .text_color(theme.primary)
            .child(
                div()
                    .w_full()
                    .max_w(px(334.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .child("J A R V I S"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(12.))
                            .text_color(theme.accent)
                            .child(div().size(px(6.)).rounded_full().bg(theme.accent))
                            .child(status),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(16.))
                    .child(orb)
                    .child(div().text_size(px(12.)).text_color(theme.secondary).child(
                        if interactive {
                            format!("Нажми на реактор · {label}")
                        } else {
                            label.to_string()
                        },
                    )),
            )
            .child(div().flex_none().w(px(288.)).h(px(228.)).child(controls))
    }
}
