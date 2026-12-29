use crate::window::ScreenMetrics;
use gpui_kit::{Pixels, Size, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::{
    Foundation::{COLORREF, HWND, POINT, RECT},
    Graphics::Gdi::{
        ClientToScreen, CreatePolygonRgn, DeleteObject, ScreenToClient, SetWindowRgn, WINDING,
    },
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
        notch_width: 0.,
        notch_height: 0.,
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
/// The Island is clipped, not toggled between two whole-window mouse modes.
/// SetWindowRgn removes transparent pixels from the OS hit target, including
/// when the application underneath belongs to another process.
#[derive(Default)]
pub struct IslandMask {
    last: Option<([f32; 4], f32, i32, i32, i32)>,
}
impl IslandMask {
    pub fn sync(
        &mut self,
        window: &Window,
        size: [f32; 4],
        outline: impl FnOnce(i32, f32) -> Vec<(i32, i32)>,
    ) -> bool {
        let Some(h) = hwnd(window) else { return false };
        let scale = window.scale_factor();
        let mut origin = POINT::default();
        let mut frame = RECT::default();
        let mut client = RECT::default();
        // SAFETY: all positions are queried on the owning GPUI thread.
        unsafe {
            if GetClientRect(h, &mut client).is_err()
                || GetWindowRect(h, &mut frame).is_err()
                || !ClientToScreen(h, &mut origin).as_bool()
            {
                return false;
            }
        }
        let left = origin.x - frame.left;
        let top = origin.y - frame.top;
        let key = (size, scale, client.right, left, top);
        if self.last == Some(key) {
            return true;
        }
        let points: Vec<_> = outline(client.right, scale)
            .into_iter()
            .map(|(x, y)| POINT {
                x: x + left,
                y: y + top,
            })
            .collect();
        if points.len() < 3 {
            return false;
        }
        // SAFETY: the slice remains live during creation. USER owns the region
        // after successful transfer. On failure we still own it and release it.
        unsafe {
            let region = CreatePolygonRgn(&points, WINDING);
            if region.is_invalid() {
                return false;
            }
            if SetWindowRgn(h, Some(region), false) == 0 {
                let _ = DeleteObject(region.into());
                return false;
            }
        }
        self.last = Some(key);
        true
    }
}

/// Only the visual guide needs a fully transparent input surface.
fn apply_ex_style(h: HWND, pass_through: bool) {
    // SAFETY: only extended styles of our own overlay window are updated.
    unsafe {
        let previous = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let mut style = previous;
        style |= WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_LAYERED.0;
        style = if pass_through {
            style | WS_EX_TRANSPARENT.0
        } else {
            style & !WS_EX_TRANSPARENT.0
        };
        if style == previous {
            return;
        }
        SetWindowLongPtrW(h, GWL_EXSTYLE, style as isize);
        // A layered window shows nothing until given transparency attributes;
        // DirectComposition still renders through it at full opacity.
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
        // Flush the updated extended style so hit testing stops/accepts input
        // immediately instead of using the cached style.
        let _ = SetWindowPos(
            h,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}
pub fn pass_through(window: &Window, enabled: bool) {
    let Some(h) = hwnd(window) else { return };
    apply_ex_style(h, enabled);
}
pub fn configure_overlay(window: &mut Window, _size: Size<Pixels>) {
    let Some(h) = hwnd(window) else { return };
    // SAFETY: z-order and frame of our own fixed overlay. Display coordinates come from GPUI.
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(
            h,
            GWL_EXSTYLE,
            (ex | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize,
        );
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
