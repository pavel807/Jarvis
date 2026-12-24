//! Window only. No fallback to the screen DC or capturing areas behind the window.
use super::{Frame, Target};
use std::ffi::c_void;
type Handle = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct Box2 {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
#[derive(Default)]
struct Info {
    size: u32,
    w: i32,
    h: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    byte_count: u32,
    x: i32,
    y: i32,
    used: u32,
    important: u32,
    palette: u32,
}
#[link(name = "user32")]
unsafe extern "system" {
    fn GetWindowThreadProcessId(window: Handle, pid: *mut u32) -> u32;
    fn GetWindowRect(window: Handle, rect: *mut Box2) -> i32;
    fn IsIconic(window: Handle) -> i32;
    fn PrintWindow(window: Handle, dc: Handle, flags: u32) -> i32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(base: Handle) -> Handle;
    fn CreateDIBSection(
        dc: Handle,
        info: *const Info,
        usage: u32,
        bits: *mut Handle,
        section: Handle,
        offset: u32,
    ) -> Handle;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn DeleteObject(object: Handle) -> i32;
    fn DeleteDC(dc: Handle) -> i32;
    fn GdiFlush() -> i32;
}
struct Canvas {
    dc: Handle,
    bitmap: Handle,
    previous: Handle,
}
impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: restore the DC before freeing our own bitmap and DC.
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}
pub fn capture(target: Target, _: &mut Option<u32>, _: bool) -> Result<Frame, String> {
    let hwnd = target.id as Handle;
    let (width, height) = target.size();
    let bad = "Не удалось захватить выбранное окно Windows.";
    // SAFETY: dimensions are bounded before allocation. The top-down BGRA
    // DIB is owned by Canvas and is read only after PrintWindow and GdiFlush.
    unsafe {
        let mut pid = 0;
        let mut r = Box2::default();
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid != target.pid
            || IsIconic(hwnd) != 0
            || GetWindowRect(hwnd, &mut r) == 0
        {
            return Err(bad.into());
        }
        let w = r.right.abs_diff(r.left);
        let h = r.bottom.abs_diff(r.top);
        if !(24..=8192).contains(&w) || !(24..=8192).contains(&h) || w * h > 26_000_000 {
            return Err(bad.into());
        }
        let mut c = Canvas {
            dc: CreateCompatibleDC(std::ptr::null_mut()),
            bitmap: std::ptr::null_mut(),
            previous: std::ptr::null_mut(),
        };
        if c.dc.is_null() {
            return Err(bad.into());
        }
        let info = Info {
            size: 40,
            w: w as i32,
            h: -(h as i32),
            planes: 1,
            bits: 32,
            ..Default::default()
        };
        let mut raw = std::ptr::null_mut();
        c.bitmap = CreateDIBSection(c.dc, &info, 0, &mut raw, std::ptr::null_mut(), 0);
        if c.bitmap.is_null() || raw.is_null() {
            return Err(bad.into());
        }
        c.previous = SelectObject(c.dc, c.bitmap);
        if c.previous.is_null()
            || PrintWindow(hwnd, c.dc, 2) == 0
            || GdiFlush() == 0
            || GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid != target.pid
        {
            return Err(bad.into());
        }
        let bits = std::slice::from_raw_parts(raw as *const u8, (w * h * 4) as usize);
        let mut data = Vec::with_capacity((width * height * 3) as usize);
        for y in 0..height {
            for x in 0..width {
                let i = ((y * h / height * w + x * w / width) * 4) as usize;
                data.extend_from_slice(&[bits[i + 2], bits[i + 1], bits[i]]);
            }
        }
        if data.iter().all(|b| *b <= 2) {
            return Err("Окно вернуло пустой кадр. Приложение может блокировать захват.".into());
        }
        Ok(Frame {
            width,
            height,
            data,
            words: vec![],
        })
    }
}
