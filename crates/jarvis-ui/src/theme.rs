//! Shared light and dark surfaces with a live accent from Now Playing.
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use std::sync::atomic::{AtomicBool, Ordering};

static DARK_MODE: AtomicBool = AtomicBool::new(false);

fn hsl(deg: f32, s: f32, l: f32) -> Hsla {
    hsla(deg / 360.0, s / 100.0, l / 100.0, 1.0)
}

fn hsla_deg(deg: f32, s: f32, l: f32, a: f32) -> Hsla {
    hsla(deg / 360.0, s / 100.0, l / 100.0, a)
}

/// Semantic design tokens shared by every JARVIS surface.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg_top: Hsla,
    pub bg_bottom: Hsla,
    pub surface: Hsla,
    pub surface_raised: Hsla,
    pub surface_inset: Hsla,
    pub surface_hover: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub text: Hsla,
    pub text_soft: Hsla,
    pub text_muted: Hsla,
    pub text_faint: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_active: Hsla,
    pub accent_soft: Hsla,
    pub accent_soft_strong: Hsla,
    pub accent_ink: Hsla,
    pub ember: Hsla,
    pub ember_soft: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub shadow: Hsla,
    // Reactor materials (kept dark in both themes).
    pub energy: Hsla,
    pub energy_hot: Hsla,
    pub dark: bool,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            bg_top: hsl(184.0, 24.0, 7.5),
            bg_bottom: hsl(196.0, 30.0, 3.4),
            surface: hsl(186.0, 20.0, 9.2),
            surface_raised: hsl(186.0, 18.0, 12.5),
            surface_inset: hsl(192.0, 26.0, 5.6),
            surface_hover: hsl(180.0, 24.0, 16.0),
            border: hsla_deg(168.0, 18.0, 68.0, 0.13),
            border_strong: hsla_deg(168.0, 20.0, 74.0, 0.27),
            text: hsl(90.0, 14.0, 93.0),
            text_soft: hsl(160.0, 10.0, 80.0),
            text_muted: hsl(165.0, 12.0, 58.0),
            text_faint: hsl(170.0, 11.0, 40.0),
            accent: hsl(168.0, 72.0, 62.0),
            accent_hover: hsl(167.0, 78.0, 70.0),
            accent_active: hsl(170.0, 68.0, 52.0),
            accent_soft: hsla_deg(168.0, 70.0, 60.0, 0.11),
            accent_soft_strong: hsla_deg(168.0, 70.0, 60.0, 0.21),
            accent_ink: hsl(172.0, 55.0, 6.0),
            ember: hsl(38.0, 76.0, 69.0),
            ember_soft: hsla_deg(38.0, 76.0, 69.0, 0.14),
            danger: hsl(356.0, 80.0, 68.0),
            danger_soft: hsla_deg(356.0, 80.0, 68.0, 0.14),
            shadow: hsla(190.0 / 360.0, 0.30, 0.015, 0.55),
            energy: hsl(170.0, 86.0, 66.0),
            energy_hot: hsl(165.0, 100.0, 92.0),
            dark: true,
        }
    }

    pub fn light() -> Self {
        Self {
            bg_top: hsl(42.0, 30.0, 95.5),
            bg_bottom: hsl(40.0, 28.0, 90.5),
            surface: hsl(42.0, 45.0, 97.5),
            surface_raised: hsl(40.0, 60.0, 99.2),
            surface_inset: hsl(40.0, 24.0, 88.5),
            surface_hover: hsl(42.0, 32.0, 92.0),
            border: hsla_deg(165.0, 15.0, 22.0, 0.14),
            border_strong: hsla_deg(165.0, 16.0, 20.0, 0.27),
            text: hsl(168.0, 46.0, 9.0),
            text_soft: hsl(170.0, 20.0, 24.0),
            text_muted: hsl(165.0, 12.0, 40.0),
            text_faint: hsl(160.0, 10.0, 56.0),
            accent: hsl(170.0, 82.0, 30.0),
            accent_hover: hsl(170.0, 84.0, 26.0),
            accent_active: hsl(172.0, 86.0, 21.0),
            accent_soft: hsla_deg(170.0, 70.0, 32.0, 0.09),
            accent_soft_strong: hsla_deg(170.0, 70.0, 32.0, 0.16),
            accent_ink: hsl(42.0, 55.0, 97.0),
            ember: hsl(30.0, 72.0, 42.0),
            ember_soft: hsla_deg(30.0, 72.0, 42.0, 0.11),
            danger: hsl(354.0, 62.0, 48.0),
            danger_soft: hsla_deg(354.0, 62.0, 48.0, 0.11),
            shadow: hsla(170.0 / 360.0, 0.28, 0.10, 0.20),
            energy: hsl(168.0, 78.0, 58.0),
            energy_hot: hsl(165.0, 96.0, 90.0),
            dark: false,
        }
    }
}

pub fn is_dark() -> bool {
    DARK_MODE.load(Ordering::Relaxed)
}

thread_local! {
    static TINT:std::cell::Cell<Option<(Hsla,Hsla)>>=const{std::cell::Cell::new(None)};
}
pub fn tint(colors: Option<(Hsla, Hsla)>) {
    TINT.set(colors);
}
pub fn palette() -> Palette {
    let mut p = if is_dark() {
        Palette::dark()
    } else {
        Palette::light()
    };
    let (main, secondary) = TINT
        .get()
        .unwrap_or((rgb(0x86e5fc).into(), rgb(0x6294ff).into()));
    p.energy = main;
    p.energy_hot = secondary;
    p.accent = Hsla {
        l: if p.dark {
            main.l.clamp(0.66, 0.82)
        } else {
            0.31
        },
        ..main
    };
    p.accent_soft = p.accent.opacity(0.115);
    p.accent_soft_strong = p.accent.opacity(0.22);
    p.accent_hover = p.accent.blend(Hsla::white().opacity(0.16));
    p.accent_active = p.accent.blend(Hsla::black().opacity(0.12));
    if p.dark {
        let graphite = |c| Hsla::from(rgb(c));
        p.bg_top = graphite(0x0b0e13).blend(main.opacity(0.043));
        p.bg_bottom = graphite(0x050608);
        p.surface = graphite(0x14171c);
        p.surface_raised = graphite(0x1c2026);
        p.surface_inset = graphite(0x0b0e12);
        p.surface_hover = graphite(0x272b31);
        p.text = graphite(0xf4f6fb);
        p.text_muted = graphite(0x99a3b2);
        p.text_soft = graphite(0xc0c7d2);
    }
    p
}

pub fn install(cx: &mut App) {
    let dark = std::env::var("JARVIS_THEME")
        .map(|value| value.eq_ignore_ascii_case("dark"))
        .unwrap_or(true);
    apply(dark, cx);
}

pub fn apply(dark: bool, cx: &mut App) {
    DARK_MODE.store(dark, Ordering::Relaxed);
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    let p = palette();

    Theme::update(cx, |theme| {
        theme.colors.background = p.bg_top;
        theme.colors.foreground = p.text;
        theme.colors.primary = p.accent;
        theme.colors.primary_hover = p.accent_hover;
        theme.colors.primary_active = p.accent_active;
        theme.colors.primary_foreground = p.accent_ink;
        theme.colors.secondary = p.surface_raised;
        theme.colors.secondary_hover = p.surface_hover;
        theme.colors.secondary_active = p.surface_inset;
        theme.colors.secondary_foreground = p.text;
        theme.colors.muted = p.surface_inset;
        theme.colors.muted_foreground = p.text_muted;
        theme.colors.accent = p.accent_soft;
        theme.colors.accent_foreground = p.text;
        theme.colors.border = p.border;
        theme.colors.input = p.surface_inset;
        theme.colors.ring = p.accent;
        theme.colors.selection = p.accent_soft_strong;
        theme.colors.caret = p.accent;
        theme.colors.popover = p.surface_raised;
        theme.colors.popover_foreground = p.text;
        theme.colors.overlay = p.shadow;
        theme.colors.window_border = p.border_strong;
        theme.colors.title_bar = p.bg_top;
        theme.colors.title_bar_border = p.border;
        theme.colors.status_bar = p.bg_top;
        theme.colors.status_bar_border = p.border;
        theme.colors.sidebar = p.surface;
        theme.colors.sidebar_foreground = p.text_muted;

        // Component-level tokens inherit the same physical surfaces so every
        // Button / input / list built by gpui-component matches the instrument.
        theme.colors.button = p.surface_raised;
        theme.colors.button_hover = p.surface_hover;
        theme.colors.button_active = p.surface_inset;
        theme.colors.button_foreground = p.text;
        theme.colors.button_primary = p.accent;
        theme.colors.button_primary_hover = p.accent_hover;
        theme.colors.button_primary_active = p.accent_active;
        theme.colors.button_primary_foreground = p.accent_ink;
        theme.colors.button_secondary = p.surface_raised;
        theme.colors.button_secondary_hover = p.surface_hover;
        theme.colors.button_secondary_active = p.surface_inset;
        theme.colors.button_secondary_foreground = p.text;
        theme.colors.button_danger = p.danger;
        theme.colors.button_danger_hover = p.danger;
        theme.colors.button_danger_active = p.danger;
        theme.colors.button_danger_foreground = p.accent_ink;
        theme.colors.danger = p.danger;
        theme.colors.danger_hover = p.danger;
        theme.colors.danger_active = p.danger;
        theme.colors.danger_foreground = p.accent_ink;
        theme.colors.success = p.accent;
        theme.colors.success_foreground = p.accent_ink;
        theme.colors.warning = p.ember;
        theme.colors.warning_foreground = p.accent_ink;
        theme.colors.info = p.accent;
        theme.colors.info_foreground = p.accent_ink;
        theme.colors.list = p.surface;
        theme.colors.list_hover = p.surface_hover;
        theme.colors.list_active = p.accent_soft;
        theme.colors.list_active_border = p.accent;
        theme.colors.list_even = p.surface;
        theme.colors.list_head = p.surface_inset;
        theme.colors.list_highlight_foreground = p.text;
        theme.colors.scrollbar = p.surface_inset;
        theme.colors.scrollbar_thumb = p.border_strong;
        theme.colors.scrollbar_thumb_hover = p.text_faint;
        theme.colors.switch = p.surface_inset;
        theme.colors.switch_thumb = p.accent;
    });
}
