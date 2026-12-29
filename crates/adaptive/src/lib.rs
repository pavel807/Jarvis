#![forbid(unsafe_code)]
#[cfg(target_os = "macos")]
pub use island_macos::window::set_dock_icon;
/// Request the same non-muting Core Audio tap used by the spectrum.
/// No samples are read or saved. Success indicates that a tap could start,
/// not that the OS delivered non-silent audio.
#[cfg(target_os = "macos")]
pub fn check_audio_tap() -> bool {
    island_macos::AudioCapture::start(&[], false).is_some()
}
pub mod bridge;
#[cfg(any(windows, target_os = "macos"))]
pub mod guide;
pub mod orbit;
pub mod reactor;
pub mod sound;

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod animations;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod app;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod calendar;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod island;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod media;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod notch;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod theme;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod widgets;

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn open(cx: &mut gpui_kit::App, link: bridge::Link) {
    use gpui_kit::*;
    if link.visible().replace(true) {
        return;
    }
    let state = link.clone();
    // Keep a single backing surface. Changing the native frame mid-hover
    // would invalidate the drawable and move its origin under the cursor.
    let window_size = notch::metrics::expanded_window_size();

    let display_bounds = cx
        .primary_display()
        .map(|d| {
            if cfg!(windows) {
                d.visible_bounds()
            } else {
                d.bounds()
            }
        })
        .unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(1440.0), px(900.0))));

    // Windows keeps the taskbar free. On macOS align with the physical cutout.
    let x = display_bounds.origin.x + (display_bounds.size.width - window_size.width) / 2.0;
    let y = display_bounds.origin.y;

    let bounds = Bounds::new(point(x, y), window_size);

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        is_resizable: false,
        focus: false,
        // Always on top and visible on all Spaces; still receives mouse events.
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };

    let task = cx.open_window(options, move |window, cx| {
        window.set_background_appearance(WindowBackgroundAppearance::Transparent);
        // Native macOS pass: borderless non-activating panel pinned to the
        // notch at the very top of the screen.
        notch::window::configure_overlay(window, window_size);
        // Re-assert the overlay geometry on the first frame in case the
        // platform applied its own initial window frame after creation.
        window.on_next_frame(move |window, _| {
            notch::window::configure_overlay(window, window_size);
        });
        cx.new(|cx| app::IslandApp::new(window, cx, link, island::content))
    });
    cx.spawn(async move |_| {
        if let Err(error) = task.await {
            state.visible().set(false);
            eprintln!("Не удалось открыть остров: {error}");
        }
    })
    .detach();
}

#[cfg(target_os = "linux")]
pub fn linux_icon(png: &[u8]) -> Option<std::sync::Arc<image::RgbaImage>> {
    image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .ok()
        .map(|img| std::sync::Arc::new(img.into_rgba8()))
}
