use crate::window::ScreenMetrics;
use gpui_kit::{Pixels, Size, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::ScreenToClient,
    UI::WindowsAndMessaging::*,
};
fn hwnd(window: &Window) -> Option<HWND> {
    let RawWindowHandle::Win32(h) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    Some(HWND(h.hwnd.get() as *mut _))
}
pub fn screen_metrics() -> ScreenMetrics {
    ScreenMetrics {
        notch_width: 132.,
        notch_height: 33.,
    }
}
pub fn pointer(window: &Window) -> Option<(f32, f32)> {
    let h = hwnd(window)?;
    let mut pos = POINT::default();
    let mut rect = RECT::default();
    // SAFETY: HWND borrowed from the current GPUI window, structs live through each call.
    unsafe {
        GetCursorPos(&mut pos).ok()?;
        ScreenToClient(h, &mut pos).ok().ok()?;
        GetClientRect(h, &mut rect).ok()?;
    }
    let scale = window.scale_factor().max(0.5);
    Some((
        (pos.x as f32 - rect.right as f32 * 0.5) / scale,
        pos.y as f32 / scale,
    ))
}
pub fn pass_through(window: &Window, enabled: bool) {
    let Some(h) = hwnd(window) else { return };
    // SAFETY: update only the extended styles of our own non-activating overlay.
    unsafe {
        let style =
            GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0;
        let mask = WS_EX_TRANSPARENT.0;
        SetWindowLongPtrW(
            h,
            GWL_EXSTYLE,
            if enabled { style | mask } else { style & !mask } as isize,
        );
    }
}
pub fn configure_overlay(window: &mut Window, _size: Size<Pixels>) {
    let Some(h) = hwnd(window) else { return };
    // SAFETY: z-order and frame of our own fixed overlay. Display coordinates come from GPUI.
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        SetWindowLongPtrW(
            h,
            GWL_STYLE,
            ((style & !(WS_CAPTION.0 | WS_THICKFRAME.0)) | WS_POPUP.0) as isize,
        );
        let _ = SetWindowPos(
            h,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

pub fn place_guide(window: &Window, point: Option<(i32, i32)>, visible: bool) -> bool {
    let Some(h) = hwnd(window) else { return false };
    pass_through(window, true);
    // SAFETY: position the non-activating Jarvis panel in desktop pixel coordinates.
    unsafe {
        if !visible {
            let _ = ShowWindow(h, SW_HIDE);
            return false;
        }
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() {
            return false;
        }
        let w = r.right - r.left;
        let height = r.bottom - r.top;
        let edge = GetSystemMetrics(SM_CXSCREEN);
        let margin = (25. * window.scale_factor()) as i32;
        let (x, y, right) = if let Some((x, y)) = point {
            let right = x < edge && x + w - margin > edge;
            (
                x - if right { w - margin } else { margin },
                y - height / 2,
                right,
            )
        } else {
            ((edge - w) / 2, (58. * window.scale_factor()) as i32, false)
        };
        let _ = SetWindowPos(
            h,
            Some(HWND_TOPMOST),
            x,
            y,
            0,
            0,
            SWP_SHOWWINDOW | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        right
    }
}
