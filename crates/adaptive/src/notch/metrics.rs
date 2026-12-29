use super::outline::Outline;
use gpui_kit::*;

pub const SIDE_MARGIN: f32 = 18.0;
pub const BOTTOM_MARGIN: f32 = 24.0;

pub fn compact() -> Outline {
    #[cfg(windows)]
    {
        Outline::desktop()
    }
    #[cfg(not(windows))]
    {
        let screen = super::window::screen_metrics();
        Outline::compact(screen.notch_width, screen.notch_height)
    }
}

pub fn expanded_window_size() -> Size<Pixels> {
    let s = compact().at(1.0);
    size(
        px(s.width + SIDE_MARGIN * 2.0),
        px(s.height + BOTTOM_MARGIN),
    )
}
