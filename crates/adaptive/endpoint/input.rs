//! Typed input for one local desktop action. No background key state.
use windows::Win32::{
    Foundation::POINT,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

fn send(events: &[INPUT]) -> Result<(), String> {
    // SAFETY: contiguous, initialized INPUT records are borrowed only during SendInput.
    if !events.is_empty()
        && unsafe { SendInput(events, size_of::<INPUT>() as i32) } == events.len() as u32
    {
        Ok(())
    } else {
        Err("Windows не приняла ввод. Проверьте права активного окна.".into())
    }
}
fn key_event(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}
pub fn type_text(text: &str) -> Result<(), String> {
    let mut events = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        events.push(key_event(0, unit, KEYEVENTF_UNICODE));
        events.push(key_event(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
    send(&events)
}
fn vk(key: &str) -> Option<u16> {
    Some(match key {
        "ctrl" => 0x11,
        "shift" => 0x10,
        "alt" => 0x12,
        "super" => 0x5b,
        "enter" => 13,
        "esc" => 27,
        "tab" => 9,
        "space" => 32,
        "backspace" => 8,
        "delete" => 46,
        "insert" => 45,
        "home" => 36,
        "end" => 35,
        "pageup" => 33,
        "pagedown" => 34,
        "up" => 38,
        "down" => 40,
        "left" => 37,
        "right" => 39,
        "capslock" => 20,
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => {
            k.as_bytes()[0].to_ascii_uppercase() as u16
        }
        k => {
            0x6f + k
                .strip_prefix('f')?
                .parse::<u16>()
                .ok()
                .filter(|n| (1..=12).contains(n))?
        }
    })
}
pub fn chord(keys: &[String]) -> Result<(), String> {
    let mut keys = keys
        .iter()
        .map(|k| vk(k))
        .collect::<Option<Vec<_>>>()
        .ok_or("Неизвестная клавиша")?;
    keys.sort_by_key(|k| !matches!(k, 0x10..=0x12 | 0x5b));
    let mut events = Vec::with_capacity(2 * keys.len());
    for (k, up) in keys
        .iter()
        .map(|k| (*k, false))
        .chain(keys.iter().rev().map(|k| (*k, true)))
    {
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if matches!(k, 33..=40 | 45 | 46 | 91) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        events.push(key_event(k, 0, flags));
    }
    send(&events)
}
fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                mouseData: data as u32,
                ..Default::default()
            },
        },
    }
}
pub fn point(x: i32, y: i32, button: u8, count: u8) -> Result<(), String> {
    // SAFETY: all window handles are borrowed. Refuse clipped or off-screen points.
    unsafe {
        let pos = POINT { x, y };
        let hit = GetAncestor(WindowFromPoint(pos), GA_ROOT);
        if hit.0.is_null() || hit != GetForegroundWindow() {
            return Err("Точка вне активного окна".into());
        }
        SetCursorPos(x, y).map_err(|e| e.to_string())?;
        let mut after = POINT::default();
        GetCursorPos(&mut after).map_err(|e| e.to_string())?;
        if after != pos
            || GetAncestor(WindowFromPoint(after), GA_ROOT) != hit
            || hit != GetForegroundWindow()
        {
            return Err("Окно или положение курсора изменилось".into());
        }
    }
    if count == 0 {
        return Ok(());
    }
    let (down, up) = match button {
        0 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        1 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        2 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        _ => return Err("Кнопка мыши недоступна".into()),
    };
    let events = [mouse(down, 0), mouse(up, 0)].repeat(count as usize);
    send(&events)
}
pub fn scroll(horizontal: bool, steps: i32) -> Result<(), String> {
    send(&[mouse(
        if horizontal {
            MOUSEEVENTF_HWHEEL
        } else {
            MOUSEEVENTF_WHEEL
        },
        steps.clamp(-100, 100) * 120,
    )])
}
