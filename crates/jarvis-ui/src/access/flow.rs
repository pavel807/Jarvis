//! Permission sequencing. Passive refresh never fires a native prompt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Microphone,
    Events,
    Sound,
    Screen,
    Control,
}
use Kind::*;
pub const STEPS: [Kind; 5] = [Microphone, Events, Sound, Screen, Control];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Unknown,
    Needed,
    Blocked,
    Allowed,
    TapOpened,
    Unavailable,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Scan,
    All,
    One(Kind),
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Microphone => "Микрофон",
            Events => "Автоматизация",
            Sound => "Системный звук",
            Screen => "Запись экрана",
            Control => "Универсальный доступ",
        }
    }
    pub fn detail(self) -> &'static str {
        match self {
            Microphone => "Голос и фраза «Джарвис»",
            Events => "Работа с окнами через System Events",
            Sound => "Спектр музыки в острове",
            Screen => "Анализ окна в Dive",
            Control => "Управление кнопками и полями",
        }
    }
    pub fn pane(self) -> &'static str {
        match self {
            Microphone => "Microphone",
            Events => "Automation",
            Sound | Screen => "ScreenCapture",
            Control => "Accessibility",
        }
    }
    pub fn index(self) -> usize {
        self as usize
    }
}

pub fn should_ask(mode: Mode, kind: Kind, current: Status) -> bool {
    if mode == Mode::Scan || matches!(mode,Mode::One(k) if k!=kind) {
        return false;
    }
    matches!(
        current,
        Status::Needed | Status::Unknown | Status::Unavailable
    )
}

pub fn bundled(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    if !exe.ends_with("Contents/MacOS/Jarvis") {
        return None;
    }
    let app = exe.ancestors().nth(3)?;
    (app.extension() == Some(std::ffi::OsStr::new("app"))).then(|| app.to_owned())
}
pub fn auto_setup(bundled: bool, first: Option<&std::ffi::OsStr>) -> bool {
    bundled && first == Some(std::ffi::OsStr::new("--setup-permissions"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn passive_scan_never_prompts() {
        for k in STEPS {
            for s in [
                Status::Unknown,
                Status::Needed,
                Status::Blocked,
                Status::Allowed,
                Status::TapOpened,
                Status::Unavailable,
            ] {
                assert!(!should_ask(Mode::Scan, k, s));
            }
        }
    }
    #[test]
    fn skip_approved_and_denied_permissions() {
        for k in STEPS {
            for s in [Status::Allowed, Status::Blocked, Status::TapOpened] {
                assert!(!should_ask(Mode::All, k, s));
            }
            assert!(should_ask(Mode::All, k, Status::Needed));
        }
    }
    #[test]
    fn retry_requests_only_selected_access() {
        let picked = STEPS
            .into_iter()
            .filter(|k| should_ask(Mode::One(Screen), *k, Status::Needed))
            .collect::<Vec<_>>();
        assert_eq!(picked, vec![Screen]);
    }
    #[test]
    fn permission_prompts_require_explicit_setup() {
        let setup = Some(std::ffi::OsStr::new("--setup-permissions"));
        assert!(!auto_setup(true, None));
        assert!(!auto_setup(true, Some(std::ffi::OsStr::new("--dive"))));
        assert!(auto_setup(true, setup));
        assert!(!auto_setup(false, setup));
    }
    #[test]
    fn resolves_the_exact_bundle_with_spaces() {
        assert_eq!(
            bundled(std::path::Path::new(
                "/My Apps/Jarvis.app/Contents/MacOS/Jarvis"
            )),
            Some("/My Apps/Jarvis.app".into())
        );
        assert_eq!(
            bundled(std::path::Path::new("target/debug/jarvis-ui")),
            None
        );
    }
    #[test]
    fn both_media_permissions_share_the_macos_pane() {
        assert_eq!(Screen.pane(), Sound.pane());
        assert_ne!(Microphone.pane(), Sound.pane());
    }
}
