use gpui_kit::*;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Palette {
    #[default]
    Auto,
    Tide,
    Iris,
    Apricot,
}

impl Palette {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Tide, Self::Iris, Self::Apricot];

    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Tide => "tide",
            Self::Iris => "iris",
            Self::Apricot => "apricot",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Цвета обложки",
            Self::Tide => "Мята",
            Self::Iris => "Ирис",
            Self::Apricot => "Абрикос",
        }
    }

    fn file() -> Option<PathBuf> {
        Some(
            PathBuf::from(std::env::var_os("HOME")?)
                .join("Library/Application Support/Island/player-palette"),
        )
    }

    pub fn load() -> Self {
        Self::file()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|s| Self::ALL.into_iter().find(|p| p.id() == s.trim()))
            .unwrap_or_default()
    }

    pub fn idle() -> Self {
        Self::file()
            .and_then(|path| std::fs::read_to_string(path.with_file_name("palette")).ok())
            .and_then(|s| Self::ALL.into_iter().find(|p| p.id() == s.trim()))
            .unwrap_or(Self::Tide)
    }

    pub fn save(self) {
        if let Some(path) = Self::file()
            && let Some(parent) = path.parent()
        {
            let _ = std::fs::create_dir_all(parent).and_then(|_| std::fs::write(&path, self.id()));
        }
    }

    pub fn colors(self) -> ThemeColors {
        let (accent, ink, flare) = match self {
            Self::Auto | Self::Tide => (0x78F5C6, 0x12362F, 0x3099EA),
            Self::Iris => (0xC6A7FF, 0x302044, 0xFA609E),
            Self::Apricot => (0xFFB387, 0x40241D, 0xF14564),
        };
        ThemeColors {
            accent: rgb(accent).into(),
            ink: rgb(ink).into(),
            flare: rgb(flare).into(),
            surface_top: rgb(0x000000).into(),
            border: hsla(0.0, 0.0, 1.0, 0.13),
            shadow: hsla(0.0, 0.0, 0.0, 0.48),
            primary: rgb(0xF7F9FA).into(),
            secondary: rgb(0xB4B8C3).into(),
            muted: rgb(0x696C79).into(),
            on_accent: rgb(0x0C1013).into(),
            hover: hsla(0.0, 0.0, 1.0, 0.10),
            active: hsla(0.0, 0.0, 1.0, 0.20),
        }
    }
}

#[derive(Clone, Copy)]
pub struct ThemeColors {
    pub accent: Hsla,
    pub ink: Hsla,
    pub flare: Hsla,
    pub surface_top: Hsla,
    pub border: Hsla,
    pub shadow: Hsla,
    pub primary: Hsla,
    pub secondary: Hsla,
    pub muted: Hsla,
    pub on_accent: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
}

// Blend in RGB, so a change from apricot to iris does not sweep through
// unrelated hues. These three palette colors are always opaque.
#[derive(Clone, Copy, PartialEq)]
struct Tint(Hsla);

impl gpui_kit::base::motion::Interpolate for Tint {
    fn interpolate(&self, target: &Self, progress: f32) -> Self {
        Self(self.0.blend(target.0.opacity(progress)))
    }
}

impl ThemeColors {
    pub fn spectrum(self, fraction: f32) -> Hsla {
        self.accent.blend(self.flare.opacity(fraction))
    }

    pub fn animated(mut self, id: &'static str, window: &mut Window, cx: &mut App) -> Self {
        use gpui_kit::base::motion::{Transition, transition};
        let policy = Transition::new(std::time::Duration::from_millis(220));
        let mut fade = |key: &'static str, color| {
            transition((id, key), Tint(color), policy.clone(), window, cx).0
        };
        self.accent = fade("accent", self.accent);
        self.ink = fade("ink", self.ink);
        self.flare = fade("flare", self.flare);
        self
    }
}
