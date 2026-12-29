//! All permission requests originate from the signed GUI process. Passive
//! status checks never take screenshots, enumerate windows or send Apple events.
use super::Permission;
use std::ffi::c_void;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Allowed,
    Missing,
    Denied,
    Unavailable,
}

type Ref = *const c_void;

// SAFETY: all symbols are public C APIs/constant references on the deployment target.
#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {}
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {

    fn AXIsProcessTrustedWithOptions(options: Ref) -> u8;
    static kAXTrustedCheckOptionPrompt: Ref;
    static kCFBooleanTrue: Ref;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    fn CFDictionaryCreate(
        allocator: Ref,
        keys: *const Ref,
        values: *const Ref,
        count: isize,
        key_callbacks: Ref,
        value_callbacks: Ref,
    ) -> Ref;
    fn CFRelease(value: Ref);
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn AECreateDesc(kind: u32, data: Ref, size: isize, result: *mut c_void) -> i32;
    fn AEDisposeDesc(desc: *mut c_void) -> i32;
    fn AEDeterminePermissionToAutomateTarget(target: Ref, class: u32, event: u32, ask: u8) -> i32;
}

fn consent(v: bool) -> State {
    if v { State::Allowed } else { State::Missing }
}

pub fn microphone(ask: bool) -> State {
    use crate::voice::mic_access;
    match if ask {
        mic_access::request()
    } else {
        mic_access::status()
    } {
        "authorized" => State::Allowed,
        "pending" => State::Missing,
        "denied" => State::Denied,
        _ => State::Unavailable,
    }
}

pub(crate) const ACCESSIBILITY_HINT: &str = "Включите Jarvis в Системных настройках → Конфиденциальность и безопасность → Универсальный доступ. Если он уже включён, удалите его из списка и добавьте запущенную копию Jarvis.app заново";

/// Prompt only on an explicit screen read in the desktop app, never during a status scan.
pub(crate) fn require_screen_accessibility() -> anyhow::Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static PROMPTED: AtomicBool = AtomicBool::new(false);
    if accessibility(false) == State::Allowed {
        return Ok(());
    }
    if crate::desktop_intent::enabled()
        && !PROMPTED.swap(true, Ordering::Relaxed)
        && accessibility(true) == State::Allowed
    {
        return Ok(());
    }
    anyhow::bail!("{ACCESSIBILITY_HINT}")
}

pub fn accessibility(ask: bool) -> State {
    if crate::agent::auto::ax_native::trusted() {
        return State::Allowed;
    }
    if !ask {
        return State::Missing;
    }
    // SAFETY: both entries point to constant CF objects. The dictionary owns
    // them until CFRelease. AX prompts asynchronously, so the UI polls again.
    unsafe {
        let key = kAXTrustedCheckOptionPrompt;
        let val = kCFBooleanTrue;
        if key.is_null() || val.is_null() {
            return State::Unavailable;
        }
        let options = CFDictionaryCreate(
            std::ptr::null(),
            &key,
            &val,
            1,
            std::ptr::addr_of!(kCFTypeDictionaryKeyCallBacks).cast(),
            std::ptr::addr_of!(kCFTypeDictionaryValueCallBacks).cast(),
        );
        if options.is_null() {
            return State::Unavailable;
        }
        let granted = AXIsProcessTrustedWithOptions(options) != 0;
        CFRelease(options);
        consent(granted)
    }
}

pub fn screen(ask: bool) -> State {
    // SAFETY: the two functions have no pointer arguments. Neither captures a frame.
    unsafe { consent(CGPreflightScreenCaptureAccess() || (ask && CGRequestScreenCaptureAccess())) }
}

const NOT_RUNNING: i32 = -600;
fn system_events_permission(ask: bool) -> i32 {
    const TARGET: &[u8] = b"com.apple.systemevents";
    const ANY: u32 = u32::from_be_bytes(*b"****");
    // Opaque storage for one AEDesc. It consists of a 32-bit type and a
    // handle. Apple sets its alignment, so do not project its fields in Rust.
    let mut storage = [0_u64; 2];
    let desc = storage.as_mut_ptr().cast::<c_void>();
    // SAFETY: storage is aligned and spans at least one AEDesc. The target
    // bytes are static. Only a successful create is paired with dispose.
    unsafe {
        let code = AECreateDesc(
            u32::from_be_bytes(*b"bund"),
            TARGET.as_ptr().cast(),
            TARGET.len() as isize,
            desc,
        );
        if code != 0 {
            return code;
        }
        let code = AEDeterminePermissionToAutomateTarget(desc, ANY, ANY, ask as u8);
        let _ = AEDisposeDesc(desc);
        code
    }
}
/// Apple Events checks can wait for the user. Run on a worker, never on GPUI.
pub fn automation(ask: bool) -> State {
    let mut code = system_events_permission(ask);
    if ask && code == NOT_RUNNING {
        // Launch only the system service. No documents, scripts or user apps.
        if std::process::Command::new("/usr/bin/open")
            .args(["-g", "-b", "com.apple.systemevents"])
            .status()
            .is_ok_and(|s| s.success())
        {
            for _ in 0..10 {
                std::thread::sleep(Duration::from_millis(150));
                code = system_events_permission(true);
                if code != NOT_RUNNING {
                    break;
                }
            }
        }
    }
    match code {
        0 => State::Allowed,
        -1743 => State::Denied,
        -1744 | NOT_RUNNING => State::Missing,
        _ => State::Unavailable,
    }
}

pub(super) fn check() -> Vec<Permission> {
    [
        (
            "accessibility",
            "Универсальный доступ",
            accessibility(false),
            "Управление кнопками и полями",
            "Accessibility",
        ),
        (
            "screen_recording",
            "Запись экрана",
            screen(false),
            "Анализ окна в Dive",
            "ScreenCapture",
        ),
        (
            "automation",
            "Автоматизация",
            automation(false),
            "Управление окнами через System Events",
            "Automation",
        ),
    ]
    .into_iter()
    .map(|(id, title, state, purpose, section)| {
        Permission::new(
            id,
            title,
            state == State::Allowed,
            purpose,
            "Откройте «Интеграции» в Jarvis и нажмите «Настроить доступ».",
            Some(format!(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_{section}"
            )),
        )
    })
    .collect()
}
