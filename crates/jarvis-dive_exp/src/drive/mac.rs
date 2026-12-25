//! Native macOS boundary for the local foreground driver. All CF values stay on this thread.
use super::*;
use std::ffi::{CStr, c_void};
use std::ptr::{null, null_mut};
type Ref = *const c_void;
const UTF8: u32 = 0x08000100;
#[repr(C)]
#[derive(Default, Copy, Clone)]
struct Point {
    x: f64,
    y: f64,
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(v: Ref);
    fn CFRetain(v: Ref) -> Ref;
    fn CFHash(v: Ref) -> usize;
    fn CFEqual(a: Ref, b: Ref) -> u8;
    fn CFGetTypeID(v: Ref) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFArrayGetTypeID() -> usize;
    fn CFStringCreateWithBytes(
        a: Ref,
        p: *const u8,
        len: isize,
        encoding: u32,
        external: u8,
    ) -> Ref;
    fn CFStringGetCString(v: Ref, ptr: *mut u8, len: isize, encoding: u32) -> u8;
    fn CFArrayGetCount(v: Ref) -> isize;
    fn CFArrayGetValueAtIndex(v: Ref, i: isize) -> Ref;
    fn CFURLCreateWithBytes(a: Ref, p: *const u8, len: isize, encoding: u32, base: Ref) -> Ref;
    fn CFURLGetTypeID() -> usize;
    fn CFURLGetString(v: Ref) -> Ref;
    static kCFBooleanTrue: Ref;
    static kCFBooleanFalse: Ref;
}
#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXUIElementCreateSystemWide() -> Ref;
    fn AXUIElementGetPid(el: Ref, pid: *mut i32) -> i32;
    fn AXUIElementGetTypeID() -> usize;
    fn AXUIElementCopyAttributeValue(el: Ref, key: Ref, v: *mut Ref) -> i32;
    fn AXUIElementSetAttributeValue(el: Ref, key: Ref, v: Ref) -> i32;
    fn AXUIElementSetMessagingTimeout(el: Ref, seconds: f32) -> i32;
    fn AXUIElementCopyElementAtPosition(el: Ref, x: f32, y: f32, v: *mut Ref) -> i32;
    fn AXValueGetTypeID() -> usize;
    fn AXValueGetValue(v: Ref, kind: u32, out: *mut c_void) -> u8;
    fn CGEventCreateMouseEvent(src: Ref, kind: u32, where_: Point, button: u32) -> Ref;
    fn CGEventCreateKeyboardEvent(src: Ref, key: u16, down: u8) -> Ref;
    fn CGEventSetFlags(event: Ref, flags: u64);
    fn CGEventKeyboardSetUnicodeString(event: Ref, len: usize, units: *const u16);
    fn CGEventPost(tap: u32, event: Ref);
    fn CGEventSourceKeyState(state: i32, key: u16) -> u8;
}
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSOpenCFURLRef(url: Ref, launched: *mut Ref) -> i32;
}
unsafe extern "C" {
    fn proc_pidpath(pid: i32, path: *mut c_void, capacity: u32) -> i32;
}

struct Obj(Ref);
impl Drop for Obj {
    fn drop(&mut self) {
        // SAFETY: Obj owns one non-null Create, Copy or Retain reference.
        unsafe { CFRelease(self.0) }
    }
}
impl Obj {
    fn owned(p: Ref) -> Option<Self> {
        if p.is_null() { None } else { Some(Self(p)) }
    }
    fn string(s: &str) -> Option<Self> {
        // SAFETY: CF copies the byte slice during this call.
        Self::owned(unsafe {
            CFStringCreateWithBytes(null(), s.as_ptr(), s.len() as isize, UTF8, 0)
        })
    }
    fn attr(&self, key: &str) -> Option<Self> {
        let k = Self::string(key)?;
        let mut value = null();
        // SAFETY: self is an AX element. k and the out pointer are valid through the copy.
        if unsafe { AXUIElementCopyAttributeValue(self.0, k.0, &mut value) } != 0 {
            return None;
        }
        Self::owned(value)
    }
    fn text(&self, key: &str) -> String {
        let Some(v) = self.attr(key) else {
            return String::new();
        };
        let mut bytes = [0u8; 2048];
        // SAFETY: check the object type before either conversion. URL owns its string.
        unsafe {
            let s = if CFGetTypeID(v.0) == CFURLGetTypeID() {
                CFURLGetString(v.0)
            } else {
                v.0
            };
            if !s.is_null()
                && CFGetTypeID(s) == CFStringGetTypeID()
                && CFStringGetCString(s, bytes.as_mut_ptr(), bytes.len() as isize, UTF8) != 0
            {
                return CStr::from_bytes_until_nul(&bytes)
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
            }
        }
        String::new()
    }
    fn bool_is(&self, key: &str, want: bool) -> bool {
        // SAFETY: compare valid CF object and CFBoolean singleton by identity.
        self.attr(key).is_some_and(|v| unsafe {
            v.0 == if want {
                kCFBooleanTrue
            } else {
                kCFBooleanFalse
            }
        })
    }
    fn xy(&self, key: &str, kind: u32) -> Option<Point> {
        let v = self.attr(key)?;
        let mut p = Point::default();
        // SAFETY: CGPoint and CGSize are two doubles on the supported 64-bit targets.
        if !matches!(kind, 1 | 2)
            || unsafe {
                CFGetTypeID(v.0) != AXValueGetTypeID()
                    || AXValueGetValue(v.0, kind, (&mut p as *mut Point).cast()) == 0
            }
        {
            return None;
        }
        Some(p)
    }
    fn same(&self, b: &Self) -> bool {
        // SAFETY: both owned CF objects are live.
        unsafe { CFEqual(self.0, b.0) != 0 }
    }
    fn child_of(&self, parent: &Self) -> bool {
        if self.same(parent) {
            return true;
        }
        let mut next = self.attr("AXParent");
        for _ in 0..10 {
            let Some(at) = next else { break };
            if at.same(parent) {
                return true;
            }
            next = at.attr("AXParent");
        }
        false
    }
}
fn launch(url: &str) -> Result<()> {
    // SAFETY: CFURL copies the bytes and LSOpen does not need an output URL.
    unsafe {
        let u = Obj::owned(CFURLCreateWithBytes(
            null(),
            url.as_ptr(),
            url.len() as isize,
            UTF8,
            null(),
        ))
        .ok_or("Некорректный адрес")?;
        if LSOpenCFURLRef(u.0, null_mut()) == 0 {
            Ok(())
        } else {
            Err("macOS не открыла приложение.".into())
        }
    }
}
fn system() -> Result<Obj> {
    // SAFETY: both calls take no pointers.
    unsafe {
        if AXIsProcessTrusted() == 0 {
            return Err("Разрешите Джарвису Универсальный доступ в настройках macOS.".into());
        }
        Obj::owned(AXUIElementCreateSystemWide()).ok_or("Нет доступа к интерфейсу.".into())
    }
}
fn select_front(general: bool) -> Result<(Window, Obj, Obj, String)> {
    let sys = system()?;
    let app = sys.attr("AXFocusedApplication").ok_or(CHANGED)?;
    let mut pid = 0;
    let mut buf = [0u8; 4096];
    // SAFETY: app owns the focused AX application and the process path buffer is writable.
    unsafe {
        AXUIElementSetMessagingTimeout(app.0, 0.5);
        if AXUIElementGetPid(app.0, &mut pid) != 0
            || pid <= 0
            || proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) <= 0
        {
            return Err(CHANGED.into());
        }
    }
    let path = CStr::from_bytes_until_nul(&buf)
        .map_err(|_| CHANGED)?
        .to_string_lossy();
    let name = path.rsplit('/').next().unwrap_or_default();
    let kind = match name {
        "Phone" if path.starts_with("/System/Applications/") => App::Phone,
        "Contacts" | "Address Book" if path.starts_with("/System/Applications/") => App::Contacts,
        "Safari"
        | "Google Chrome"
        | "Google Chrome Canary"
        | "Microsoft Edge"
        | "Brave Browser"
        | "firefox"
        | "Firefox"
        | "Arc"
        | "Yandex"
        | "Yandex Browser"
        | "Vivaldi"
        | "Opera"
        | "Chromium"
        | "Safari Technology Preview"
        | "Zen"
        | "Orion" => App::Browser,
        _ if general => App::Application,
        _ => return Err("На переднем плане нет поддерживаемого браузера или телефона.".into()),
    };
    let win = app
        .attr("AXFocusedWindow")
        .or_else(|| app.attr("AXMainWindow"))
        .ok_or(CHANGED)?;
    // SAFETY: hash the live window object, never its title (which changes on navigation).
    let id = unsafe { CFHash(win.0) };
    Ok((
        Window {
            pid: pid as u32,
            id,
            app: kind,
        },
        app,
        win,
        name.into(),
    ))
}
fn front() -> Result<(Window, Obj, Obj)> {
    select_front(false).map(|(w, a, f, _)| (w, a, f))
}
impl Native {
    pub fn browser() -> Option<(Window, String)> {
        let (w, _, _, name) = select_front(false).ok()?;
        (w.app == App::Browser).then_some((w, name))
    }
}
struct Tree {
    screen: Screen,
    refs: Vec<Obj>,
    seen: usize,
    until: Instant,
    area: bool,
    secure: bool,
}
impl Tree {
    fn visit(&mut self, el: &Obj, inside: bool, depth: usize) {
        if depth > 40 || self.seen >= 1300 || Instant::now() > self.until {
            return;
        }
        self.seen += 1;
        let raw = el.text("AXRole");
        if raw == "AXSecureTextField" {
            self.secure = true;
            return;
        }
        if raw.is_empty()
            || matches!(raw.as_str(), "AXMenuBar" | "AXMenu" | "AXSecureTextField")
            || el.bool_is("AXHidden", true)
        {
            return;
        }
        let web = inside || raw == "AXWebArea";
        if raw == "AXWebArea" && !inside {
            if self.area {
                return;
            }
            self.area = true;
            let url = el.text("AXURL");
            if !url.is_empty() {
                self.screen.url = url
            }
        }
        let role = match raw.as_str() {
            "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField" => {
                let sub = el.text("AXSubrole");
                if sub == "AXSecureTextField" {
                    self.secure = true;
                    return;
                }
                Some(if sub == "AXSearchField" || raw == "AXSearchField" {
                    Role::Search
                } else {
                    Role::Edit
                })
            }
            "AXButton" | "AXMenuButton" | "AXPopUpButton" | "AXCheckBox" | "AXSwitch" => {
                Some(Role::Button)
            }
            "AXLink" => Some(Role::Link),
            "AXRadioButton" | "AXTabButton" => Some(Role::Tab),
            "AXRow" | "AXCell" | "AXOutlineRow" | "AXListItem" => Some(Role::Row),
            "AXStaticText" | "AXText" => Some(Role::Text),
            _ => None,
        };
        if let Some(role) = role
            && !el.bool_is("AXEnabled", false)
            && let (Some(p), Some(size)) = (el.xy("AXPosition", 1), el.xy("AXSize", 2))
            && size.x > 1.
            && size.y > 1.
        {
            let field = matches!(role, Role::Search | Role::Edit);
            let mut name = el.text("AXTitle");
            if name.is_empty() {
                name = el.text("AXDescription")
            }
            if field {
                let hint = el.text("AXPlaceholderValue");
                if !hint.is_empty() && hint != name {
                    name = format!("{name} {hint}").trim().into()
                }
            }
            if name.is_empty() && !field {
                name = el.text("AXValue")
            }
            if name.is_empty() && (field || role == Role::Button) {
                name = el.text("AXIdentifier")
            }
            if field || !name.is_empty() {
                let n = Node {
                    role,
                    name,
                    value: if field {
                        el.text("AXValue")
                    } else if role == Role::Link {
                        el.text("AXURL")
                    } else {
                        String::new()
                    },
                    focused: field && el.bool_is("AXFocused", true),
                    web,
                    x: (p.x + size.x / 2.).round() as i32,
                    y: (p.y + size.y / 2.).round() as i32,
                };
                // SAFETY: keep this AX reference alive exactly as long as the snapshot.
                if let Some(r) = Obj::owned(unsafe { CFRetain(el.0) }) {
                    self.refs.push(r);
                    self.screen.nodes.push(n)
                }
            }
        }
        if matches!(role, Some(Role::Text | Role::Edit | Role::Search)) {
            return;
        }
        let children = if matches!(
            raw.as_str(),
            "AXTable" | "AXOutline" | "AXList" | "AXScrollArea" | "AXWebArea"
        ) {
            el.attr("AXVisibleChildren")
                .or_else(|| el.attr("AXChildren"))
        } else {
            el.attr("AXChildren")
        };
        let Some(children) = children else { return };
        // SAFETY: the array owns each checked child for the traversal. Retain before borrowing recursively.
        unsafe {
            if CFGetTypeID(children.0) != CFArrayGetTypeID() {
                return;
            }
            for i in 0..CFArrayGetCount(children.0) {
                if self.seen >= 1300 || Instant::now() > self.until {
                    break;
                }
                let c = CFArrayGetValueAtIndex(children.0, i);
                if c.is_null() || CFGetTypeID(c) != AXUIElementGetTypeID() {
                    continue;
                }
                if let Some(child) = Obj::owned(CFRetain(c)) {
                    self.visit(&child, web, depth + 1)
                }
            }
        }
    }
}
fn keyboard(code: u16, flags: u64, text: &[u16]) -> Result<()> {
    for down in [1, 0] {
        // SAFETY: event is owned. UTF-16 data only needs to live until the call returns.
        unsafe {
            let ev = Obj::owned(CGEventCreateKeyboardEvent(null(), code, down)).ok_or(CHANGED)?;
            CGEventSetFlags(ev.0, flags);
            if !text.is_empty() {
                CGEventKeyboardSetUnicodeString(ev.0, text.len(), text.as_ptr())
            }
            CGEventPost(0, ev.0);
        }
    }
    Ok(())
}
#[derive(Default)]
pub struct Native {
    refs: Vec<Obj>,
    enabled: Option<u32>,
    expected: Option<App>,
}
impl Native {
    fn check(&self, s: &Screen, node: &Node, typing: bool) -> Result<()> {
        let (w, app, win) = front()?;
        if w != s.window || self.escape() {
            return Err(CHANGED.into());
        }
        let i = s.nodes.iter().position(|v| v == node).ok_or(CHANGED)?;
        let target = self.refs.get(i).ok_or(CHANGED)?;
        if !target.child_of(&win) && !target.attr("AXWindow").is_some_and(|a| a.same(&win)) {
            return Err(CHANGED.into());
        }
        if typing {
            let focus = app.attr("AXFocusedUIElement").ok_or(CHANGED)?;
            if !focus.same(target)
                || focus.text("AXSubrole") == "AXSecureTextField"
                || !node.searchable()
            {
                return Err(CHANGED.into());
            }
        } else {
            let mut ptr = null();
            let sys = system()?;
            // SAFETY: checked system-wide AX object and a valid owned out pointer.
            if unsafe {
                AXUIElementCopyElementAtPosition(sys.0, node.x as f32, node.y as f32, &mut ptr)
            } != 0
            {
                return Err(CHANGED.into());
            }
            let hit = Obj::owned(ptr).ok_or(CHANGED)?;
            if !hit.child_of(target) {
                return Err("Элемент перекрыт или сместился.".into());
            }
        }
        Ok(())
    }
}
impl Desktop for Native {
    fn launch(&mut self, t: &Target) -> Result<()> {
        system()?;
        self.expected = Some(match t {
            Target::Phone if std::path::Path::new("/System/Applications/Phone.app").is_dir() => {
                App::Phone
            }
            Target::Phone | Target::Contacts => App::Contacts,
            Target::Browser(_) => App::Browser,
        });
        match t {
            Target::Phone if std::path::Path::new("/System/Applications/Phone.app").is_dir() => {
                launch("file:///System/Applications/Phone.app/")
            }
            Target::Phone | Target::Contacts => launch("file:///System/Applications/Contacts.app/"),
            Target::Browser(Some(h)) => launch(&format!("https://{h}/")),
            Target::Browser(None) => Ok(()),
        }
    }
    fn snapshot(&mut self) -> Result<Screen> {
        let (window, app, win) = front()?;
        if self.expected.is_some_and(|kind| kind != window.app) {
            return Err("Целевое окно не появилось на переднем плане.".into());
        }
        self.read(window, &app, &win, false)
    }
    fn escape(&self) -> bool {
        // SAFETY: read only the current Escape state.
        unsafe { CGEventSourceKeyState(0, 53) != 0 }
    }
    fn send(&mut self, s: &Screen, action: Input<'_>) -> Result<()> {
        const CMD: u64 = 1 << 20;
        match action {
            Input::Click(n) => {
                self.check(s, n, false)?;
                let p = Point {
                    x: n.x as f64,
                    y: n.y as f64,
                };
                for k in [5, 1, 2] {
                    // SAFETY: CGEventPost borrows each owned mouse event.
                    unsafe {
                        let e =
                            Obj::owned(CGEventCreateMouseEvent(null(), k, p, 0)).ok_or(CHANGED)?;
                        CGEventPost(0, e.0);
                    }
                }
            }
            Input::Replace(n, text) => {
                self.check(s, n, true)?;
                if !n.value.is_empty() {
                    keyboard(0, CMD, &[])?;
                    std::thread::sleep(Duration::from_millis(40));
                    self.check(s, n, true)?
                }
                let mut chunk = Vec::new();
                for ch in text.chars() {
                    if chunk.len() >= 16 {
                        self.check(s, n, true)?;
                        keyboard(0, 0, &chunk)?;
                        chunk.clear()
                    }
                    chunk.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
                }
                if !chunk.is_empty() {
                    self.check(s, n, true)?;
                    keyboard(0, 0, &chunk)?
                }
            }
            Input::Submit(n) => {
                self.check(s, n, true)?;
                keyboard(36, 0, &[])?
            }
            Input::Scroll(_) | Input::Back => {
                if front()?.0 != s.window {
                    return Err(CHANGED.into());
                }
                match action {
                    Input::Back => keyboard(33, CMD, &[])?,
                    Input::Scroll(d) => keyboard(if d > 0 { 121 } else { 116 }, 0, &[])?,
                    _ => unreachable!(),
                }
            }
        }
        Ok(())
    }
}

/// Primitives for the existing, separately reviewed GPUI input panel.
pub mod manual {
    use super::*;
    unsafe extern "C" {
        fn CGEventSetIntegerValueField(ev: Ref, field: u32, value: i64);
        fn CGEventCreateScrollWheelEvent(
            source: Ref,
            units: u32,
            axes: u32,
            delta: i32,
            ...
        ) -> Ref;
    }
    fn foreground() -> Result<(i32, Obj)> {
        let app = system()?.attr("AXFocusedApplication").ok_or(CHANGED)?;
        let mut pid = 0;
        // SAFETY: the focused application lives through the synchronous pid lookup.
        if unsafe { AXUIElementGetPid(app.0, &mut pid) } != 0 || pid <= 0 {
            return Err(CHANGED.into());
        }
        Ok((pid, app))
    }
    fn ready() -> Result<(i32, Obj)> {
        if Native::default().escape() {
            return Err(STOP.into());
        }
        foreground()
    }
    pub fn type_text(text: &str) -> Result<()> {
        let (pid, app) = ready()?;
        let focused = app.attr("AXFocusedUIElement").ok_or(CHANGED)?;
        if focused.text("AXSubrole") == "AXSecureTextField"
            || focused.text("AXRole") == "AXSecureTextField"
        {
            return Err("Ввод в поле пароля запрещён.".into());
        }
        let flush = |chunk: &[u16]| -> Result<()> {
            let (current, app) = ready()?;
            if current != pid
                || !app
                    .attr("AXFocusedUIElement")
                    .is_some_and(|el| el.same(&focused))
            {
                return Err(CHANGED.into());
            }
            keyboard(0, 0, chunk)
        };
        let mut chunk = Vec::new();
        for c in text.chars() {
            if chunk.len() >= 16 {
                flush(&chunk)?;
                chunk.clear();
            }
            chunk.extend_from_slice(c.encode_utf16(&mut [0; 2]));
        }
        if !chunk.is_empty() {
            flush(&chunk)?
        }
        Ok(())
    }
    pub fn chord(keys: &[String]) -> Result<()> {
        let mut flags = 0;
        let mut main = None;
        for k in keys {
            let code = match k.as_str() {
                "super" => {
                    flags |= 1 << 20;
                    continue;
                }
                "shift" => {
                    flags |= 1 << 17;
                    continue;
                }
                "ctrl" => {
                    flags |= 1 << 18;
                    continue;
                }
                "alt" => {
                    flags |= 1 << 19;
                    continue;
                }
                "enter" => 36,
                "esc" => 53,
                "tab" => 48,
                "space" => 49,
                "backspace" => 51,
                "delete" => 117,
                "insert" => 114,
                "home" => 115,
                "end" => 119,
                "pageup" => 116,
                "pagedown" => 121,
                "left" => 123,
                "right" => 124,
                "down" => 125,
                "up" => 126,
                "capslock" => 57,
                "f1" => 122,
                "f2" => 120,
                "f3" => 99,
                "f4" => 118,
                "f5" => 96,
                "f6" => 97,
                "f7" => 98,
                "f8" => 100,
                "f9" => 101,
                "f10" => 109,
                "f11" => 103,
                "f12" => 111,
                key if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() => {
                    // ANSI virtual keys, indexed by ASCII letter or digit.
                    const LETTERS: [u16; 26] = [
                        0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17,
                        32, 9, 13, 7, 16, 6,
                    ];
                    const DIGITS: [u16; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
                    let b = key.as_bytes()[0].to_ascii_lowercase();
                    if b.is_ascii_digit() {
                        DIGITS[(b - b'0') as usize]
                    } else {
                        LETTERS[(b - b'a') as usize]
                    }
                }
                _ => return Err("Неизвестная клавиша".into()),
            };
            if main.replace(code).is_some() {
                return Err("Лишняя клавиша".into());
            }
        }
        ready()?;
        keyboard(main.ok_or("Нет основной клавиши")?, flags, &[])
    }
    pub fn point(x: i32, y: i32, button: u32, count: u8) -> Result<()> {
        let (pid, _) = ready()?;
        let p = Point {
            x: x as f64,
            y: y as f64,
        };
        let (down, up) = match button {
            0 => (1, 2),
            1 => (3, 4),
            2 => (25, 26),
            _ => return Err("Неизвестная кнопка".into()),
        };
        let check = || -> Result<()> {
            let sys = system()?;
            let mut hit = null();
            // SAFETY: the out pointer is initialised, and CF ownership is balanced by Obj.
            if unsafe { AXUIElementCopyElementAtPosition(sys.0, x as f32, y as f32, &mut hit) } != 0
            {
                return Err(CHANGED.into());
            }
            let el = Obj::owned(hit).ok_or(CHANGED)?;
            let mut owner = 0;
            // SAFETY: checked, live element and writable pid.
            if unsafe { AXUIElementGetPid(el.0, &mut owner) } != 0
                || owner != pid
                || ready()?.0 != pid
            {
                return Err(CHANGED.into());
            }
            Ok(())
        };
        let post = |kind, index| -> Result<()> {
            // SAFETY: CGEventPost borrows the event. Field 1 is kCGMouseEventClickState.
            unsafe {
                let ev =
                    Obj::owned(CGEventCreateMouseEvent(null(), kind, p, button)).ok_or(CHANGED)?;
                if index > 0 {
                    CGEventSetIntegerValueField(ev.0, 1, index)
                }
                CGEventPost(0, ev.0);
            }
            Ok(())
        };
        check()?;
        post(5, 0)?;
        for index in 1..=count {
            check()?;
            post(down, index as i64)?;
            post(up, index as i64)?;
        }
        Ok(())
    }
    pub fn scroll(vertical: i32, horizontal: i32) -> Result<()> {
        ready()?;
        // SAFETY: two signed 32-bit wheel values correspond to the declared axis count.
        unsafe {
            let ev = Obj::owned(CGEventCreateScrollWheelEvent(
                null(),
                1,
                2,
                vertical,
                horizontal,
            ))
            .ok_or(CHANGED)?;
            CGEventPost(0, ev.0);
        }
        Ok(())
    }
}

impl Native {
    fn read(&mut self, window: Window, app: &Obj, win: &Obj, private: bool) -> Result<Screen> {
        if window.app == App::Browser && self.enabled != Some(window.pid) {
            let key = Obj::string("AXManualAccessibility").ok_or(CHANGED)?;
            // SAFETY: request Chromium's public accessibility tree, no page scripts.
            unsafe {
                AXUIElementSetAttributeValue(app.0, key.0, kCFBooleanTrue);
            }
            self.enabled = Some(window.pid);
        }
        let mut t = Tree {
            screen: Screen {
                window,
                url: win.text("AXDocument"),
                title: win.text("AXTitle"),
                nodes: vec![],
            },
            refs: vec![],
            seen: 0,
            until: Instant::now() + Duration::from_secs(2),
            area: false,
            secure: false,
        };
        t.visit(win, false, 0);
        if private && t.secure {
            return Err("Окно содержит защищённое поле. Анализ остановлен.".into());
        }
        if t.seen >= 1300 || Instant::now() > t.until {
            return Err("Дерево интерфейса слишком большое. Уточните окно или страницу.".into());
        }
        self.refs = t.refs;
        Ok(t.screen)
    }
}

use super::pilot::{Action, Op, Rect as Area};
#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementPerformAction(item: Ref, action: Ref) -> i32;
}
/// Hold the original AX window, never look up the frontmost app again.
pub struct Bound {
    pub(super) process: String,
    native: Native,
    window: Window,
    app: Obj,
    win: Obj,
}
impl Bound {
    pub fn select() -> Result<Self> {
        let (window, app, win, name) = select_front(true)?;
        check_process(window.pid, &name)?;
        Ok(Self {
            process: name,
            native: Native::default(),
            window,
            app,
            win,
        })
    }
    pub fn observe(&mut self) -> Result<(Screen, Area)> {
        let mut pid = 0;
        // SAFETY: win is retained and the pid out pointer is stack-owned.
        if unsafe { AXUIElementGetPid(self.win.0, &mut pid) } != 0
            || pid as u32 != self.window.pid
            || self.win.bool_is("AXMinimized", true)
        {
            return Err(CHANGED.into());
        }
        let p = self.win.xy("AXPosition", 1).ok_or(CHANGED)?;
        let size = self.win.xy("AXSize", 2).ok_or(CHANGED)?;
        let rect = Area {
            x: p.x.round() as i32,
            y: p.y.round() as i32,
            width: size.x.round() as u32,
            height: size.y.round() as u32,
        };
        if rect.width < 48 || rect.height < 48 {
            return Err(CHANGED.into());
        }
        let s = self
            .native
            .read(self.window.clone(), &self.app, &self.win, true)?;
        Ok((s, rect))
    }
    pub fn apply(&self, s: &Screen, a: &Action) -> Result<()> {
        if s.window != self.window || self.native.escape() {
            return Err(CHANGED.into());
        }
        let n = s.nodes.get(a.id).ok_or(CHANGED)?;
        let el = self.native.refs.get(a.id).ok_or(CHANGED)?;
        if !el.child_of(&self.win) && !el.attr("AXWindow").is_some_and(|w| w.same(&self.win)) {
            return Err(CHANGED.into());
        }
        if el.bool_is("AXEnabled", false)
            || el.text("AXSubrole") == "AXSecureTextField"
            || el.text("AXRole") == "AXSecureTextField"
        {
            return Err(CHANGED.into());
        }
        let p = el.xy("AXPosition", 1).ok_or(CHANGED)?;
        let size = el.xy("AXSize", 2).ok_or(CHANGED)?;
        if ((p.x + size.x / 2.).round() as i32).abs_diff(n.x) > 2
            || ((p.y + size.y / 2.).round() as i32).abs_diff(n.y) > 2
        {
            return Err(CHANGED.into());
        }
        let action = |e: &Obj, name: &str| -> Result<()> {
            let k = Obj::string(name).ok_or(CHANGED)?;
            // SAFETY: both AX element and its action string are retained for this call.
            let code = unsafe { AXUIElementPerformAction(e.0, k.0) };
            if code == 0 {
                Ok(())
            } else {
                Err(format!("Элемент не поддерживает {name} ({code})."))
            }
        };
        match &a.op {
            Op::Press => action(el, "AXPress"),
            Op::Submit => action(el, "AXConfirm"),
            Op::Write(t) => {
                if el.text("AXValue") != n.value {
                    return Err(CHANGED.into());
                }
                let k = Obj::string("AXValue").ok_or(CHANGED)?;
                let val = Obj::string(t).ok_or(CHANGED)?;
                // SAFETY: AXValue receives an owned CFString in a previously checked field.
                if unsafe { AXUIElementSetAttributeValue(el.0, k.0, val.0) } == 0 {
                    Ok(())
                } else {
                    Err("Поле отклонило фоновый ввод.".into())
                }
            }
            Op::Scroll(dir) => {
                let cmd = if *dir > 0 {
                    "AXScrollDownByPage"
                } else {
                    "AXScrollUpByPage"
                };
                let mut parent = el.attr("AXParent");
                for _ in 0..15 {
                    let Some(e) = parent else { break };
                    if e.same(&self.win) {
                        break;
                    }
                    if matches!(
                        e.text("AXRole").as_str(),
                        "AXScrollArea" | "AXWebArea" | "AXList" | "AXTable"
                    ) {
                        return action(&e, cmd);
                    }
                    parent = e.attr("AXParent")
                }
                Err("Не вижу область прокрутки.".into())
            }
        }
    }
}
