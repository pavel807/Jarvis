//! UI Automation reads only the foreground window. Win32 input stays in jarvis-endpoint.
use super::*;
use jarvis_endpoint::input;
use windows::Win32::{
    Foundation::{HWND, POINT},
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    UI::{Accessibility::*, Input::KeyboardAndMouse::GetAsyncKeyState},
};
#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(
        parent: *mut std::ffi::c_void,
        verb: *const u16,
        file: *const u16,
        args: *const u16,
        dir: *const u16,
        show: i32,
    ) -> isize;
}
fn open(path: &str) -> Result<()> {
    let path = path.encode_utf16().chain([0]).collect::<Vec<_>>();
    // SAFETY: NUL terminated fixed app URI or validated https host. No shell command line.
    if unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    } > 32
    {
        Ok(())
    } else {
        Err("Windows не открыла приложение.".into())
    }
}
fn front() -> Result<(Window, String)> {
    select_front(false).map(|(w, t, _)| (w, t))
}
fn select_front(general: bool) -> Result<(Window, String, String)> {
    let (name, details) = jarvis_endpoint::foreground().ok_or(CHANGED)?;
    let mut pieces = details.splitn(3, " · ");
    let pid = pieces.next().and_then(|v| v.parse().ok()).ok_or(CHANGED)?;
    let id = pieces.next().and_then(|v| v.parse().ok()).ok_or(CHANGED)?;
    let title = pieces.next().unwrap_or("").to_string();
    let app = match name.to_ascii_lowercase().as_str() {
        "phoneexperiencehost" | "yourphone" | "phonelink" => App::PhoneLink,
        "chrome" | "msedge" | "brave" | "firefox" | "opera" | "vivaldi" | "browser" | "arc"
        | "zen" | "chromium" => App::Browser,
        _ if general => App::Application,
        _ => return Err("Откройте браузер или «Связь с телефоном» на переднем плане.".into()),
    };
    Ok((Window { pid, id, app }, title, name))
}
#[derive(Default)]
pub struct Native {
    ui: Option<IUIAutomation>,
    secure: bool,
    refs: Vec<IUIAutomationElement>,
}
fn value(el: &IUIAutomationElement) -> String {
    // SAFETY: requested COM interface matches the pattern identifier. Call only for non-password fields.
    unsafe {
        el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .and_then(|p| p.CurrentValue())
            .map(|v| v.to_string())
            .unwrap_or_default()
    }
}
impl Native {
    pub fn browser() -> Option<(Window, String)> {
        let (w, _) = front().ok()?;
        let (name, _) = jarvis_endpoint::foreground()?;
        (w.app == App::Browser && front().ok()?.0 == w).then_some((w, name))
    }
    #[allow(non_upper_case_globals)]
    fn read(&mut self, window: Window, title: String) -> windows::core::Result<Screen> {
        self.secure = false;
        jarvis_endpoint::init();
        // SAFETY: the worker owns its COM apartment and all UIA interfaces. No COM pointer escapes this worker.
        unsafe {
            if self.ui.is_none() {
                self.ui = Some(CoCreateInstance(
                    &CUIAutomation,
                    None,
                    CLSCTX_INPROC_SERVER,
                )?);
            }
            let ui = self.ui.as_ref().unwrap();
            let root = ui.ElementFromHandle(HWND(window.id as *mut _))?;
            let all = ui.CreateTrueCondition()?;
            let mut url = String::new();
            let web = window.app == App::Browser;
            let parent = if web {
                let cond = ui.CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &windows::Win32::System::Variant::VARIANT::from(UIA_DocumentControlTypeId.0),
                )?;
                let doc = root.FindFirst(TreeScope_Descendants, &cond)?;
                url = value(&doc);
                if url.is_empty() {
                    let fields = ui.CreatePropertyCondition(
                        UIA_ControlTypePropertyId,
                        &windows::Win32::System::Variant::VARIANT::from(UIA_EditControlTypeId.0),
                    )?;
                    let candidates = root.FindAll(TreeScope_Descendants, &fields)?;
                    for i in 0..candidates.Length()?.min(22) {
                        let field = candidates.GetElement(i)?;
                        if field.CurrentIsPassword().map_or(true, |v| v.as_bool()) {
                            continue;
                        }
                        let label = clean(&field.CurrentName().unwrap_or_default().to_string());
                        if [
                            "address and search bar",
                            "адресная строка",
                            "address bar",
                            "адресная и поисковая строка",
                        ]
                        .iter()
                        .any(|key| label.starts_with(key))
                        {
                            url = value(&field);
                            break;
                        }
                    }
                }
                doc
            } else {
                root
            };
            // Batch UIA reads. Repeating the COM round-trip for every property can
            // take longer than the entire navigation timeout on a browser page.
            let request = ui.CreateCacheRequest()?;
            for key in [
                UIA_ControlTypePropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsPasswordPropertyId,
                UIA_IsEnabledPropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_NamePropertyId,
                UIA_HelpTextPropertyId,
                UIA_AutomationIdPropertyId,
                UIA_HasKeyboardFocusPropertyId,
            ] {
                request.AddProperty(key)?;
            }
            let nodes = parent.FindAllBuildCache(TreeScope_Descendants, &all, &request)?;
            let mut screen = Screen {
                window,
                title,
                url,
                nodes: vec![],
            };
            self.refs.clear();
            let until = Instant::now() + Duration::from_secs(3);
            let count = nodes.Length()?;
            if count > 2200 {
                return Err(windows::core::Error::new(
                    windows::core::HRESULT(0x80004005u32 as i32),
                    "Слишком много элементов в окне.",
                ));
            }
            for i in 0..count {
                if Instant::now() > until {
                    return Err(windows::core::Error::new(
                        windows::core::HRESULT(0x800705B4u32 as i32),
                        "Снимок не завершён.",
                    ));
                }
                let Ok(el) = nodes.GetElement(i) else {
                    continue;
                };
                let Ok(raw) = el.CachedControlType() else {
                    continue;
                };
                let role = match raw {
                    UIA_EditControlTypeId | UIA_ComboBoxControlTypeId => Role::Edit,
                    UIA_ButtonControlTypeId
                    | UIA_CheckBoxControlTypeId
                    | UIA_RadioButtonControlTypeId
                    | UIA_MenuItemControlTypeId => Role::Button,
                    UIA_TabItemControlTypeId => Role::Tab,
                    UIA_HyperlinkControlTypeId => Role::Link,
                    UIA_ListItemControlTypeId
                    | UIA_DataItemControlTypeId
                    | UIA_TreeItemControlTypeId => Role::Row,
                    UIA_TextControlTypeId => Role::Text,
                    _ => continue,
                };
                if el.CachedIsPassword().is_ok_and(|v| v.as_bool())
                    && !el.CachedIsOffscreen().is_ok_and(|v| v.as_bool())
                {
                    self.secure = true;
                    continue;
                }
                if el.CachedIsOffscreen().map_or(true, |v| v.as_bool())
                    || el.CachedIsPassword().map_or(true, |v| v.as_bool())
                    || !el.CachedIsEnabled().is_ok_and(|v| v.as_bool())
                {
                    continue;
                }
                let Ok(rect) = el.CachedBoundingRectangle() else {
                    continue;
                };
                if rect.right <= rect.left || rect.bottom <= rect.top {
                    continue;
                }
                let mut name = el.CachedName().unwrap_or_default().to_string();
                let edit = role == Role::Edit;
                if edit {
                    let help = el.CachedHelpText().unwrap_or_default().to_string();
                    let id = el.CachedAutomationId().unwrap_or_default().to_string();
                    name = format!("{name} {help} {id}").trim().into();
                }
                if !edit && name.is_empty() {
                    continue;
                }
                screen.nodes.push(Node {
                    role,
                    name,
                    web,
                    focused: edit && el.CachedHasKeyboardFocus().is_ok_and(|v| v.as_bool()),
                    value: if edit { value(&el) } else { String::new() },
                    x: rect.left.midpoint(rect.right),
                    y: rect.top.midpoint(rect.bottom),
                });
                self.refs.push(el);
            }
            Ok(screen)
        }
    }
    fn automation(&self) -> Result<&IUIAutomation> {
        self.ui.as_ref().ok_or_else(|| CHANGED.to_owned())
    }

    fn element(&self, id: usize) -> Option<&IUIAutomationElement> {
        self.refs.get(id)
    }

    fn check(&self, s: &Screen, node: &Node, typing: bool) -> Result<()> {
        if front()?.0 != s.window || self.escape() {
            return Err(CHANGED.into());
        }
        let el = self
            .element(s.nodes.iter().position(|v| v == node).ok_or(CHANGED)?)
            .ok_or(CHANGED)?;
        let ui = self.automation()?;
        // SAFETY: compare live elements from the same UIA client. Fail closed on stale providers.
        unsafe {
            if typing {
                if !node.searchable()
                    || el.CurrentIsPassword().map_or(true, |b| b.as_bool())
                    || !el.CurrentHasKeyboardFocus().is_ok_and(|v| v.as_bool())
                {
                    return Err(CHANGED.into());
                }
            } else {
                let mut hit = ui
                    .ElementFromPoint(POINT {
                        x: node.x,
                        y: node.y,
                    })
                    .map_err(|_| CHANGED)?;
                let walker = ui.ControlViewWalker().map_err(|_| CHANGED)?;
                for _ in 0..7 {
                    if ui.CompareElements(el, &hit).is_ok_and(|v| v.as_bool()) {
                        return Ok(());
                    }
                    hit = walker.GetParentElement(&hit).map_err(|_| CHANGED)?;
                }
                return Err("Элемент перекрыт или сместился.".into());
            }
        }
        Ok(())
    }
}
impl Desktop for Native {
    fn launch(&mut self, target: &Target) -> Result<()> {
        match target {
            Target::Phone | Target::Contacts => {
                open(r"shell:AppsFolder\Microsoft.YourPhone_8wekyb3d8bbwe!App")
            }
            Target::Browser(Some(h)) => open(&format!("https://{h}/")),
            Target::Browser(None) => Ok(()),
        }
    }
    fn escape(&self) -> bool {
        // SAFETY: read the instantaneous Escape state only.
        unsafe { GetAsyncKeyState(27) < 0 }
    }
    fn snapshot(&mut self) -> Result<Screen> {
        let (w, t) = front()?;
        self.read(w, t)
            .map_err(|e| format!("Windows UI Automation не прочитала окно. {e}"))
    }
    fn send(&mut self, s: &Screen, op: Input<'_>) -> Result<()> {
        self.send_checked(s, op, &|| false)
    }
    fn send_checked(
        &mut self,
        s: &Screen,
        op: Input<'_>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let guard = || {
            if cancelled() || self.escape() {
                Err(STOP.to_owned())
            } else {
                Ok(())
            }
        };
        guard()?;
        if front()?.0 != s.window {
            return Err(CHANGED.into());
        }
        guard()?;
        match op {
            Input::Click(n) => {
                self.check(s, n, false)?;
                guard()?;
                input::point(n.x, n.y, 0, 1)
            }
            Input::Replace(n, q) => {
                self.check(s, n, true)?;
                if !n.value.is_empty() {
                    guard()?;
                    input::chord(&["ctrl".into(), "a".into()])?;
                    self.check(s, n, true)?
                }
                type_chunks(q, cancelled, |part| {
                    self.check(s, n, true)?;
                    guard()?;
                    input::type_text(part)
                })
            }
            Input::Submit(n) => {
                self.check(s, n, true)?;
                guard()?;
                input::chord(&["enter".into()])
            }
            Input::Scroll(d) => input::chord(&[if d > 0 { "pagedown" } else { "pageup" }.into()]),
            Input::Back => input::chord(&["alt".into(), "left".into()]),
        }
    }
}

use super::protocol::{Action, Op, Rect as Area};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsIconic};
pub struct Bound {
    pub(super) process: String,
    native: Native,
    window: Window,
    root: IUIAutomationElement,
}
impl Bound {
    /// Identity only. Permission checks still run in select() and observe().
    pub fn foreground_window() -> Result<Window> {
        select_front(true).map(|w| w.0)
    }
    pub fn select() -> Result<Self> {
        let (window, _, name) = select_front(true)?;
        check_process(window.pid, &name)?;
        jarvis_endpoint::init();
        // SAFETY: both interfaces stay on the worker's initialized COM apartment.
        unsafe {
            let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| e.to_string())?;
            let root = ui
                .ElementFromHandle(HWND(window.id as *mut _))
                .map_err(|e| e.to_string())?;
            Ok(Self {
                process: name,
                window,
                root,
                native: Native {
                    ui: Some(ui),
                    ..Default::default()
                },
            })
        }
    }
    fn checked(&self) -> Result<Area> {
        let hwnd = HWND(self.window.id as *mut _);
        let mut pid = 0;
        // SAFETY: borrowed handle, writable PID, compare the live UIA runtime IDs.
        unsafe {
            if GetWindowThreadProcessId(hwnd, Some(&mut pid)) == 0
                || pid != self.window.pid
                || IsIconic(hwnd).as_bool()
            {
                return Err(CHANGED.into());
            }
            let ui = self.native.automation()?;
            let live = ui.ElementFromHandle(hwnd).map_err(|_| CHANGED)?;
            if !ui
                .CompareElements(&self.root, &live)
                .is_ok_and(|x| x.as_bool())
            {
                return Err(CHANGED.into());
            }
            let r = live.CurrentBoundingRectangle().map_err(|_| CHANGED)?;
            if r.right <= r.left || r.bottom <= r.top {
                return Err(CHANGED.into());
            }
            Ok(Area {
                x: r.left,
                y: r.top,
                width: r.right.abs_diff(r.left),
                height: r.bottom.abs_diff(r.top),
            })
        }
    }
    pub fn observe(&mut self) -> Result<(Screen, Area)> {
        let area = self.checked()?;
        // SAFETY: root is the original live window verified above.
        let title = unsafe { self.root.CurrentName() }
            .map_err(|_| CHANGED)?
            .to_string();
        let s = self
            .native
            .read(self.window.clone(), title)
            .map_err(|e| e.to_string())?;
        if self.native.secure {
            return Err("Окно содержит защищённое поле. Анализ остановлен.".into());
        }
        Ok((s, area))
    }
    pub fn apply(&self, s: &Screen, a: &Action) -> Result<()> {
        self.apply_checked(s, a, || false)
    }
    /// Recheck after any slow accessibility queries and before each write.
    pub fn apply_checked(
        &self,
        s: &Screen,
        a: &Action,
        cancelled: impl Fn() -> bool,
    ) -> Result<()> {
        let check = || -> Result<()> {
            if cancelled() || self.native.escape() {
                return Err("Остановлено.".into());
            }
            Ok(())
        };
        check()?;
        self.checked()?;
        if s.window != self.window {
            return Err(CHANGED.into());
        }
        let n = s.nodes.get(a.id).ok_or(CHANGED)?;
        let el = self.native.element(a.id).ok_or(CHANGED)?;
        // SAFETY: no pointer events or global input. Pattern requests are on the checked UIA element.
        unsafe {
            if !el.CurrentIsEnabled().is_ok_and(|x| x.as_bool())
                || el.CurrentIsOffscreen().map_or(true, |x| x.as_bool())
                || el.CurrentIsPassword().map_or(true, |x| x.as_bool())
            {
                return Err(CHANGED.into());
            }
            let rect = el.CurrentBoundingRectangle().map_err(|_| CHANGED)?;
            if rect.left.midpoint(rect.right).abs_diff(n.x) > 2
                || rect.top.midpoint(rect.bottom).abs_diff(n.y) > 2
            {
                return Err(CHANGED.into());
            }
            let result = match &a.op {
                Op::Write(t) => {
                    if value(el) != n.value {
                        return Err(CHANGED.into());
                    }
                    let pattern = el
                        .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                        .map_err(|_| CHANGED)?;
                    let text = windows::core::BSTR::from(t.as_str());
                    check()?;
                    pattern.SetValue(&text)
                }
                Op::Press => {
                    if let Ok(p) =
                        el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    {
                        check()?;
                        p.Invoke()
                    } else if let Ok(p) =
                        el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                    {
                        check()?;
                        p.Toggle()
                    } else {
                        let pattern = el
                            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                                UIA_SelectionItemPatternId,
                            )
                            .map_err(|_| CHANGED)?;
                        check()?;
                        pattern.Select()
                    }
                }
                Op::Submit => {
                    return Err("Нужна отдельная кнопка поиска, выбери её через press.".into());
                }
                Op::Scroll(d) => {
                    let ui = self.native.automation()?;
                    let walker = ui.ControlViewWalker().map_err(|_| CHANGED)?;
                    let mut here = el.clone();
                    for _ in 0..14 {
                        if let Ok(p) = here
                            .GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
                        {
                            check()?;
                            return p
                                .Scroll(
                                    ScrollAmount_NoAmount,
                                    if *d > 0 {
                                        ScrollAmount_LargeIncrement
                                    } else {
                                        ScrollAmount_LargeDecrement
                                    },
                                )
                                .map_err(|e| e.to_string());
                        }
                        if ui
                            .CompareElements(&self.root, &here)
                            .is_ok_and(|v| v.as_bool())
                        {
                            break;
                        }
                        here = walker.GetParentElement(&here).map_err(|_| CHANGED)?;
                    }
                    return Err("Не вижу области прокрутки.".into());
                }
            };
            result.map_err(|e| format!("Действие UI Automation недоступно. {e}"))
        }
    }
}

#[repr(C)]
struct LastEvent {
    bytes: u32,
    tick: u32,
}
#[link(name = "user32")]
unsafe extern "system" {
    fn GetLastInputInfo(info: *mut LastEvent) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount() -> u32;
}
/// Only an idle duration; no key contents or input hooks.
pub fn recent_input(ms: u64) -> bool {
    let mut sample = LastEvent {
        bytes: std::mem::size_of::<LastEvent>() as u32,
        tick: 0,
    };
    // SAFETY: local output with the Win32 LASTINPUTINFO layout, lifetime of call.
    unsafe {
        GetLastInputInfo(&mut sample) == 0
            || u64::from(GetTickCount().wrapping_sub(sample.tick)) < ms
    }
}

impl Bound {
    /// Enumerate native tabs only. Web ARIA tabs inside a document are unrelated.
    #[allow(non_upper_case_globals)]
    pub fn tab_titles(&self) -> Result<Vec<String>> {
        if self.window.app != App::Browser {
            return Err("Выберите окно браузера.".into());
        }
        self.checked()?;
        let mut titles = Vec::new();
        let ui = self.native.automation()?;
        let mut q = std::collections::VecDeque::from([self.root.clone()]);
        let until = std::time::Instant::now() + std::time::Duration::from_millis(1250);
        let mut remaining = 900;
        // SAFETY: the stored root and UIA interfaces belong to this worker.
        // Only direct children of non-document containers may be enqueued.
        unsafe {
            let all = ui.CreateTrueCondition().map_err(|e| e.to_string())?;
            while let Some(parent) = q.pop_front() {
                let Ok(nodes) = parent.FindAll(TreeScope_Children, &all) else {
                    continue;
                };
                for i in 0..nodes.Length().unwrap_or(0) {
                    if remaining == 0 || titles.len() >= 100 || std::time::Instant::now() >= until {
                        return Ok(titles);
                    }
                    remaining -= 1;
                    let Ok(child) = nodes.GetElement(i) else {
                        continue;
                    };
                    match child.CurrentControlType() {
                        Ok(
                            UIA_DocumentControlTypeId
                            | UIA_EditControlTypeId
                            | UIA_TextControlTypeId
                            | UIA_MenuControlTypeId
                            | UIA_ButtonControlTypeId,
                        )
                        | Err(_) => continue,
                        Ok(UIA_TabItemControlTypeId) => {
                            if let Ok(n) = child.CurrentName() {
                                let name = n.to_string();
                                if !name.trim().is_empty() {
                                    titles.push(name);
                                }
                            }
                        }
                        _ => q.push_back(child),
                    }
                }
            }
        }
        self.checked()?;
        Ok(titles)
    }
}
