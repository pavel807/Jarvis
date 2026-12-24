//! Cross-platform focus: reading and activating the frontmost application.
//!
//! - macOS: `osascript` (AppleScript / System Events)
//! - Windows: PowerShell `AppActivate` + `GetForegroundWindow`
//! - Linux: `xdotool` / `wmctrl`
//!
//! The host can override with a native source.

/// Info about the frontmost app.
#[derive(Debug, Clone)]
pub struct FrontApp {
    pub name: String,
    pub pid: i32,
    pub bundle_id: Option<String>,
}

impl FrontApp {
    pub fn new(name: impl Into<String>, pid: i32) -> Self {
        Self {
            name: name.into(),
            pid,
            bundle_id: None,
        }
    }
}

// ---------------------------------------------------------------- macOS
#[cfg(target_os = "macos")]
pub fn front_app() -> Option<FrontApp> {
    let out = std::process::Command::new("osascript")
        .args(["-e", "tell application \"System Events\" to get name of first process whose frontmost is true"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if name.is_empty() {
        return None;
    }
    Some(FrontApp {
        name,
        pid: 0,
        bundle_id: None,
    })
}

#[cfg(target_os = "macos")]
pub fn bring_to_front(name: &str) -> Option<FrontApp> {
    let name = applescript_escape(name.trim())?;
    let status = std::process::Command::new("osascript")
        .args(["-e", &format!("tell application \"{name}\" to activate")])
        .status()
        .ok()?;
    if status.success() { front_app() } else { None }
}

/// Escape an application name for an AppleScript string literal; reject
/// empty names and control characters (newlines could break the script).
#[cfg(target_os = "macos")]
fn applescript_escape(name: &str) -> Option<String> {
    if name.is_empty() || name.chars().any(|c| c.is_control()) {
        return None;
    }
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c => out.push(c),
        }
    }
    Some(out)
}

// ---------------------------------------------------------------- Windows
#[cfg(target_os = "windows")]
pub fn front_app() -> Option<FrontApp> {
    let script = r#"Add-Type -AssemblyName System.Windows.Forms;
$p = Get-Process | Where-Object { $_.MainWindowHandle -ne 0 } | Sort-Object StartTime -Descending | Select-Object -First 1;
if ($p) { $p.ProcessName }"#;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .output()
        .ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if name.is_empty() {
        return None;
    }
    Some(FrontApp {
        name,
        pid: 0,
        bundle_id: None,
    })
}

#[cfg(target_os = "windows")]
pub fn bring_to_front(name: &str) -> Option<FrontApp> {
    let name = name.trim();
    if name.is_empty() || name.chars().any(|c| c.is_control()) {
        return None;
    }
    // PowerShell single-quoted string: double `'` to prevent script injection.
    let escaped = name.replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.Interaction]::AppActivate('{escaped}')"
    );
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .status()
        .ok()?;
    if status.success() { front_app() } else { None }
}

// ---------------------------------------------------------------- Linux
#[cfg(target_os = "linux")]
pub fn front_app() -> Option<FrontApp> {
    // Try xdotool first (X11), then wmctrl.
    if let Ok(out) = std::process::Command::new("xdotool")
        .arg("getactivewindow")
        .arg("getwindowname")
        .output()
    {
        if out.status.success() {
            let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !name.is_empty() {
                return Some(FrontApp {
                    name,
                    pid: 0,
                    bundle_id: None,
                });
            }
        }
    }
    if let Ok(out) = std::process::Command::new("wmctrl").arg("-l").output() {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(line) = text.lines().next() {
                let mut name = String::new();
                for word in line.split_whitespace().skip(3) {
                    if !name.is_empty() {
                        name.push(' ');
                    }
                    name.push_str(word);
                }
                if !name.is_empty() {
                    return Some(FrontApp {
                        name,
                        pid: 0,
                        bundle_id: None,
                    });
                }
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
pub fn bring_to_front(name: &str) -> Option<FrontApp> {
    // wmctrl -a "name" activates a window by title substring.
    if let Ok(s) = std::process::Command::new("wmctrl")
        .args(["-a", name])
        .status()
    {
        if s.success() {
            return front_app();
        }
    }
    // Fallback: xdotool search + windowactivate.
    if let Ok(out) = std::process::Command::new("xdotool")
        .args(["search", "--name", name])
        .output()
    {
        if out.status.success() {
            if let Some(id) = String::from_utf8_lossy(&out.stdout).lines().next() {
                let _ = std::process::Command::new("xdotool")
                    .args(["windowactivate", id.trim()])
                    .status();
                return front_app();
            }
        }
    }
    None
}

// ---------------------------------------------------------------- fallback
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub fn front_app() -> Option<FrontApp> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub fn bring_to_front(_name: &str) -> Option<FrontApp> {
    None
}
