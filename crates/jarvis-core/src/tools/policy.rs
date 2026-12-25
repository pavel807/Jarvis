//! The model can ask for actions, not select its own capabilities. Always
//! apply this policy at dispatch, including replayed and configured commands.
use super::tool_call::ToolCall as T;
use crate::platform::desktop::DesktopAction as D;
use jarvis_dive_exp::drive::protect;
pub(crate) use jarvis_dive_exp::drive::protect::PROTECTED;
use std::path::Path;

pub fn app_name(name: &str) -> bool {
    let name = name.trim();
    name.len() <= 150
        && name.starts_with(char::is_alphanumeric)
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " ._()-+&'".contains(c))
        && !name.contains("..")
        && ![
            ".command",
            ".bat",
            ".cmd",
            ".ps1",
            ".scpt",
            ".sh",
            ".vbs",
            ".lnk",
            ".desktop",
            ".url",
            ".js",
            ".workflow",
        ]
        .iter()
        .any(|e| name.to_ascii_lowercase().ends_with(e))
}

pub fn browser(name: &str) -> bool {
    matches!(
        name.trim().to_lowercase().as_str(),
        "safari"
            | "сафари"
            | "google chrome"
            | "chrome"
            | "хром"
            | "google chrome canary"
            | "firefox"
            | "mozilla firefox"
            | "файрфокс"
            | "arc"
            | "opera"
            | "опера"
            | "microsoft edge"
            | "edge"
            | "msedge"
            | "brave browser"
            | "brave"
            | "yandex"
            | "яндекс"
            | "яндекс браузер"
            | "yandex browser"
            | "chromium"
            | "vivaldi"
            | "zen"
            | "orion"
            | "safari technology preview"
    )
}

// Resolve links before checking the real target. Only regular documents
// and ordinary directories may reach the default file association handler.
pub fn document(path: &Path) -> Option<std::path::PathBuf> {
    let p = path.canonicalize().ok()?;
    let ext = p
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if p.is_dir() {
        return (!matches!(
            ext.as_str(),
            "app" | "workflow" | "action" | "bundle" | "pkg" | "plugin" | "prefpane" | "scptd"
        ))
        .then_some(p);
    }
    if !p.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if p.metadata().ok()?.permissions().mode() & 0o111 != 0 {
            return None;
        }
    }
    matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "log"
            | "csv"
            | "json"
            | "xml"
            | "pdf"
            | "docx"
            | "pptx"
            | "xlsx"
            | "odt"
            | "ods"
            | "rtf"
            | "png"
            | "jpeg"
            | "heic"
            | "jpg"
            | "webp"
            | "gif"
            | "tiff"
            | "avif"
            | "mp3"
            | "aac"
            | "flac"
            | "wav"
            | "m4a"
            | "mp4"
            | "webm"
            | "mkv"
            | "mov"
            | "m4v"
    )
    .then_some(p)
}

pub fn allowed(call: &T) -> bool {
    match call {
        T::FileWrite { .. }
        | T::FileAppend { .. }
        | T::FileEdit { .. }
        | T::Shell { .. }
        | T::AppleScript { .. }
        | T::BrowserJs { .. }
        | T::PluginRun { .. }
        | T::McpCall { .. } => false,
        T::OpenApp { name } | T::QuitApp { name } => app_name(name),
        T::OpenUrl {
            browser: target, ..
        } => target.as_deref().is_none_or(browser),
        T::UiClick { name, .. } => !name.trim().is_empty() && !protect::file_action(name),
        T::UiType { name, text, .. } => {
            protect::search_label(name) && !text.chars().any(|c| c.is_control())
        }
        T::UiMenu { path, .. } => !path.is_empty() && path.iter().all(|s| protect::navigation(s)),
        T::DesktopInput { action } => match action {
            D::Move { .. } | D::Scroll { .. } => true,
            D::PressKey { key } => protect::safe_key(std::slice::from_ref(key)),
            D::Hotkey { keys } => protect::safe_key(keys),
            D::TypeText { .. } | D::Click { .. } => false,
        },
        T::UiControl { action, .. } => matches!(
            action.as_str(),
            "open_view"
                | "open_settings"
                | "mini_on"
                | "mini_off"
                | "toggle_mini"
                | "pause"
                | "resume"
                | "toggle_pause"
                | "tts_on"
                | "tts_off"
                | "toggle_tts"
                | "open_palette"
                | "close_palette"
        ),
        // OpenPath and RunCommand are checked again after resolution.
        T::OpenPath { .. }
        | T::RunCommand { .. }
        | T::FileList { .. }
        | T::FileRead { .. }
        | T::FileGlob { .. }
        | T::FileSearch { .. }
        | T::SetTimer { .. }
        | T::SetAlarm { .. }
        | T::AlarmStop
        | T::TimerStop
        | T::OpenUtils { .. }
        | T::CloseUtils
        | T::PlayReactorIntro
        | T::SetVolume { .. }
        | T::SetBrightness { .. }
        | T::Screenshot
        | T::LockScreen
        | T::Sleep
        | T::Notify { .. }
        | T::Calc { .. }
        | T::ClipboardRead
        | T::ClipboardWrite { .. }
        | T::SystemInfo
        | T::TaskAdd { .. }
        | T::TaskList
        | T::TaskDone { .. }
        | T::TaskRemove { .. }
        | T::TaskRun { .. }
        | T::TaskOpen
        | T::WebSearch { .. }
        | T::ReadPage { .. }
        | T::Window { .. }
        | T::Wait { .. }
        | T::SendMessage { .. }
        | T::ReadTelegramChannel { .. }
        | T::AddNote { .. }
        | T::CreateEvent { .. }
        | T::MusicControl { .. }
        | T::UiRead
        | T::ScreenRead
        | T::Remember { .. }
        | T::ScheduleAdd { .. }
        | T::ScheduleList
        | T::ScheduleRemove { .. } => true,
    }
}
