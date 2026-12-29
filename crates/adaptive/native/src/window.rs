/// Geometry of the target display and its hardware notch, in macOS points.
#[derive(Clone, Copy, Debug)]
pub struct ScreenMetrics {
    /// Width of the notch cutout (or a sensible fallback on non-notch displays).
    pub notch_width: f32,
    /// Height of the menu bar / safe area at the top of the display.
    pub notch_height: f32,
}

pub use platform::{configure_overlay, pass_through, place_guide, pointer, screen_metrics};

#[cfg(target_os = "macos")]
mod platform {
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSColor, NSPopUpMenuWindowLevel, NSScreen, NSView, NSWindow, NSWindowAnimationBehavior,
        NSWindowCollectionBehavior, NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::ScreenMetrics;
    use gpui_kit::*;

    const FALLBACK_NOTCH_WIDTH: f32 = 180.0;
    const FALLBACK_NOTCH_HEIGHT: f32 = 24.0;

    fn fallback_metrics() -> ScreenMetrics {
        ScreenMetrics {
            notch_width: FALLBACK_NOTCH_WIDTH,
            notch_height: FALLBACK_NOTCH_HEIGHT,
        }
    }

    fn ns_window(window: &Window) -> Option<Retained<NSWindow>> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: GPUI passes its live NSView pointer in the raw window handle.
        let view = unsafe { (handle.ns_view.as_ptr() as *const NSView).as_ref() }?;
        view.window()
    }

    // Live coordinates remain available while the transparent region
    // passes mouse events down to the application underneath.
    pub fn pointer(window: &Window) -> Option<(f32, f32)> {
        let native = ns_window(window)?;
        let p = native.mouseLocationOutsideOfEventStream();
        let size = native.frame().size;
        Some(((p.x - size.width * 0.5) as f32, (size.height - p.y) as f32))
    }

    pub fn pass_through(window: &Window, enabled: bool) {
        if let Some(native) = ns_window(window) {
            native.setIgnoresMouseEvents(enabled);
        }
    }

    pub fn place_guide(window: &Window, point: Option<(i32, i32)>, visible: bool) -> bool {
        let Some(panel) = ns_window(window) else {
            return false;
        };
        if !visible {
            panel.orderOut(None);
            return false;
        }
        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        let screens = NSScreen::screens(mtm).to_vec();
        let Some(first) = screens.first() else {
            return false;
        };
        let top = first.frame().size.height;
        let size = panel.frame().size;
        let (x, y, right) = if let Some((x, y)) = point {
            let x = x as f64;
            let y = top - y as f64;
            let right = screens.iter().any(|d| {
                let r = d.frame();
                x >= r.origin.x
                    && x < r.origin.x + r.size.width
                    && y >= r.origin.y
                    && y < r.origin.y + r.size.height
                    && x + size.width - 25. > r.origin.x + r.size.width
            });
            (
                x - if right { size.width - 25. } else { 25. },
                y - size.height / 2.,
                right,
            )
        } else {
            (
                (first.frame().size.width - size.width) * 0.5,
                top - size.height - 58.,
                false,
            )
        };
        panel.setFrameOrigin(NSPoint::new(x, y));
        panel.setIgnoresMouseEvents(true);
        panel.orderFrontRegardless();
        right
    }

    fn has_notch(screen: &NSScreen) -> bool {
        let insets = screen.safeAreaInsets();
        let left = screen.auxiliaryTopLeftArea();
        let right = screen.auxiliaryTopRightArea();
        insets.top > 0.0 && (left.size.width > 0.0 || right.size.width > 0.0)
    }

    fn target_screen(mtm: MainThreadMarker) -> Option<Retained<NSScreen>> {
        // Prefer the built-in notched display even when another screen is main.
        let screens = NSScreen::screens(mtm).to_vec();
        if let Some(notched) = screens.iter().find(|screen| has_notch(screen)) {
            return Some(notched.clone());
        }
        NSScreen::mainScreen(mtm).or_else(|| screens.into_iter().next())
    }

    pub fn screen_metrics() -> ScreenMetrics {
        let Some(mtm) = MainThreadMarker::new() else {
            return fallback_metrics();
        };
        let Some(screen) = target_screen(mtm) else {
            return fallback_metrics();
        };

        let frame = screen.frame();
        let insets = screen.safeAreaInsets();
        let left = screen.auxiliaryTopLeftArea();
        let right = screen.auxiliaryTopRightArea();

        let notch_width = if left.size.width > 0.0 || right.size.width > 0.0 {
            let width = frame.size.width - left.size.width - right.size.width;
            if width > 80.0 && width < frame.size.width - 100.0 {
                width as f32
            } else {
                FALLBACK_NOTCH_WIDTH
            }
        } else {
            FALLBACK_NOTCH_WIDTH
        };

        let notch_height = if insets.top > 0.0 {
            insets.top as f32
        } else if left.size.height > 0.0 && left.size.width > 0.0 {
            left.size.height as f32
        } else {
            // On non-notch displays use the menu bar height derived from the
            // difference between the frame and the visible frame.
            let visible = screen.visibleFrame();
            let frame_top = frame.origin.y + frame.size.height;
            let visible_top = visible.origin.y + visible.size.height;
            (frame_top - visible_top).clamp(24.0, 40.0) as f32
        };

        ScreenMetrics {
            notch_width,
            notch_height,
        }
    }

    fn apply_frame(ns_window: &NSWindow, size: Size<Pixels>) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(screen) = target_screen(mtm) else {
            return;
        };
        let screen_frame = screen.frame();
        let width = size.width.as_f32() as f64;
        let height = size.height.as_f32() as f64;
        let origin = NSPoint::new(
            screen_frame.origin.x + (screen_frame.size.width - width) * 0.5,
            screen_frame.origin.y + screen_frame.size.height - height,
        );
        let rect = NSRect {
            origin,
            size: NSSize { width, height },
        };
        ns_window.setFrame_display(rect, true);
    }

    /// Turn the GPUI window into a borderless, non-activating overlay pinned
    /// to the top centre of the notched display, above the menu bar.
    pub fn configure_overlay(window: &mut Window, size: Size<Pixels>) {
        let Some(ns_window) = ns_window(window) else {
            return;
        };

        ns_window
            .setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
        ns_window.setLevel(NSPopUpMenuWindowLevel);
        ns_window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        ns_window.setOpaque(false);
        ns_window.setBackgroundColor(Some(&NSColor::clearColor()));
        ns_window.setHasShadow(false);
        ns_window.setHidesOnDeactivate(false);
        ns_window.setMovable(false);
        ns_window.setMovableByWindowBackground(false);
        ns_window.setAcceptsMouseMovedEvents(true);
        ns_window.setAnimationBehavior(NSWindowAnimationBehavior::None);

        apply_frame(&ns_window, size);
        ns_window.orderFrontRegardless();
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    use super::ScreenMetrics;
    use gpui_kit::*;

    pub fn screen_metrics() -> ScreenMetrics {
        ScreenMetrics {
            notch_width: 180.0,
            notch_height: 28.0,
        }
    }

    pub fn pointer(window: &Window) -> Option<(f32, f32)> {
        let p = window.mouse_position();
        Some((
            (p.x - window.viewport_size().width / 2.0).as_f32(),
            p.y.as_f32(),
        ))
    }

    pub fn pass_through(_: &Window, _: bool) {}

    pub fn place_guide(_: &Window, _: Option<(i32, i32)>, _: bool) -> bool {
        false
    }
    pub fn configure_overlay(_window: &mut Window, _size: Size<Pixels>) {}
}

/// Show the same Dock icon on direct Cargo launches as in the signed app.
#[cfg(target_os = "macos")]
pub fn set_dock_icon(bytes: &[u8]) {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    if let Some(icon) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes)) {
        // SAFETY: this is the AppKit thread and the image is non-null and retained.
        unsafe {
            NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&icon));
        }
    }
}

#[cfg(target_os = "windows")]
use super::win::overlay as platform;

#[cfg(windows)]
pub use platform::IslandMask;
