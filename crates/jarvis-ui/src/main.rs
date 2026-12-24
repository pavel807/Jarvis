#![deny(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod activity;
mod assets;
mod backend;
mod downloads;
mod layout;
#[allow(unsafe_code)]
mod platform_exit;
mod ptt;
mod theme;
mod view;

use gpui_kit::*;

fn main() {
    eprintln!("[Jarvis] startup");
    jarvis_core::init_tuning();
    // Bootstrap sets JARVIS_HOME. Do this before GPUI creates any threads.
    let _ = jarvis_core::paths::bootstrap_home();
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    jarvis_core::desktop_intent::enable();
    let pill_mode = std::env::var_os("JARVIS_PILL").is_some();

    eprintln!("[Jarvis] GPUI application");
    gpui_kit::application()
        .with_assets(assets::JarvisAssets)
        .run(move |cx| {
            eprintln!("[Jarvis] GPUI init");
            gpui_kit::init(cx);
            #[cfg(target_os = "macos")]
            if !std::env::current_exe()
                .ok()
                .is_some_and(|p| p.ends_with("Contents/MacOS/Jarvis"))
            {
                jarvis_island::set_dock_icon(include_bytes!("../../../macos/Reactor.png"));
            }
            theme::install(cx);

            let link = jarvis_island::bridge::Link::default();
            link.voice.set(Some(Default::default()));
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            if std::env::var_os("JARVIS_NO_ISLAND").is_none() {
                eprintln!("[Jarvis] island open");
                jarvis_island::open(cx, link.clone());
            }
            #[cfg(all(feature = "dive", any(windows, target_os = "macos")))]
            jarvis_island::guide::open(cx, || {
                use jarvis_dive_exp::drive::pilot::Mode;
                let state = jarvis_core::dive::hud()?;
                Some(jarvis_island::guide::Badge {
                    step: state.cue.step,
                    frames: state.frames,
                    point: state.cue.point,
                    text: state.cue.line,
                    mode: if state.quick {
                        "АВТО"
                    } else {
                        match state.cue.mode {
                            Mode::Watch => "НАБЛЮДЕНИЕ",
                            Mode::Guide => "ПОДСКАЗКА",
                            Mode::Background => "В ФОНЕ",
                        }
                    },
                    finished: state.finished,
                })
            });
            let (window_width, window_height) = if pill_mode {
                (304.0, 88.0)
            } else {
                (412.0, 692.0)
            };

            let options = WindowOptions {
                #[cfg(target_os = "macos")]
                titlebar: Some(TitlebarOptions {
                    title: Some("Jarvis".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(16.), px(15.))),
                }),
                window_bounds: Some(WindowBounds::centered(
                    None,
                    size(px(window_width), px(window_height)),
                    cx,
                )),
                // Allow the same native window to shrink into the 304×88 pill
                // without creating a second engine/backend instance.
                window_min_size: Some(size(px(304.0), px(88.0))),
                kind: WindowKind::Normal,
                is_resizable: true,
                #[cfg(target_os = "linux")]
                app_id: Some("local.jarvis.adaptive.voice".to_owned()),
                #[cfg(target_os = "linux")]
                icon: jarvis_island::linux_icon(include_bytes!("../assets/app/Jarvis.png")),
                ..WindowOptions::default()
            };

            eprintln!("[Jarvis] desktop open");
            gpui_kit::open_window(options, cx, move |window, cx| {
                eprintln!("[Jarvis] desktop view");
                cx.new(|cx| {
                    let mut view = view::JarvisView::new(window, cx, pill_mode, link);
                    let mut args = std::env::args_os().skip(1);
                    if args.next().is_some_and(|s| s == "--dive") {
                        let task = args
                            .map(|v| v.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join(" ");
                        view.ui_command("dive", Some(&task), window, cx);
                    }
                    view
                })
            })
            .detach_and_log_err(cx);
        });
}
