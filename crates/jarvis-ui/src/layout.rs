//! Window coordinates are in logical points, including on Retina displays.
pub fn diameter(width: f32, height: f32, choice: bool) -> f32 {
    let side = (width - 32.).max(1.);
    let normal = (width * 0.68)
        .min(height - 404.)
        .clamp(112., 720.)
        .min(side);
    if choice { normal.min(148.) } else { normal }
}
/// Keep room for feedback and controls below the pinned reactor.
pub fn overview_diameter(width: f32, height: f32, choice: bool) -> f32 {
    diameter(width, height, choice).min((height - 510.).clamp(94., 720.))
}
pub fn list_height(height: f32, cap: f32) -> f32 {
    (height - 152.).clamp(56., cap)
}
pub fn fraction(x: f32, start: f32, width: f32) -> Option<f32> {
    if !x.is_finite() || !start.is_finite() || !width.is_finite() || width <= 0. {
        return None;
    }
    Some(((x - start) / width).clamp(0., 1.))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scales_until_limited_by_window() {
        let sizes = [(340., 540.), (412., 692.), (660., 870.), (1140., 1120.)];
        let d = sizes.map(|(w, h)| diameter(w, h, false));
        assert!(d.windows(2).all(|pair| pair[1] > pair[0]));
        for (w, h) in sizes {
            assert!(diameter(w, h, false) <= w - 32.);
            assert!(diameter(w, h, false) <= h - 404.);
        }
        assert!(diameter(1000., 1050., true) <= 148.);
        assert_eq!(diameter(3000., 2100., false), 720.);
    }
    #[test]
    fn feedback_keeps_room_under_the_reactor() {
        assert_eq!(overview_diameter(398., 692., false), 182.);
        for h in [550., 630., 692., 740., 880., 1100.] {
            let d = overview_diameter(412., h, false);
            assert!(d >= 94. && d <= h - 456.);
            assert!(overview_diameter(412., h, true) <= 148.);
        }
    }
    #[test]
    fn history_keeps_header_clear() {
        for h in [330., 480., 680., 1100.] {
            assert!(list_height(h, 530.) + 140. < h);
        }
    }
    #[test]
    fn slider_uses_window_coordinates() {
        assert_eq!(fraction(130., 80., 200.), Some(0.25));
        assert_eq!(fraction(-5., 80., 200.), Some(0.));
        assert_eq!(fraction(500., 80., 200.), Some(1.));
        assert_eq!(fraction(99., 80., 0.), None);
    }
}

/// Page with one line of overlap. GPUI stores the scrolled distance as a negative offset.
pub fn page_offset(offset: f32, limit: f32, viewport: f32, down: bool) -> f32 {
    let dy = (viewport - 28.).max(viewport * 0.75).max(1.);
    (offset + if down { -dy } else { dy }).clamp(-limit.max(0.), 0.)
}
#[test]
fn page_buttons_stop_at_both_ends() {
    assert_eq!(page_offset(0., 900., 228., true), -200.);
    assert_eq!(page_offset(-800., 900., 228., true), -900.);
    assert_eq!(page_offset(-70., 900., 228., false), 0.);
    assert_eq!(page_offset(0., 0., 100., true), 0.);
    assert_eq!(page_offset(-900., 24., 100., false), -24.);
}

/// Longer replies stay readable, including when playback is still in progress.
pub fn caption_alpha(age: f32, speaking: bool, count: usize) -> Option<f32> {
    if speaking {
        return Some(1.);
    }
    let hold = (count as f32 / 14.).clamp(7., 60.);
    let alpha = ((hold + 2. - age) / 2.).clamp(0., 1.);
    (alpha > 0.).then_some(alpha)
}
#[test]
fn captions_survive_playback_and_have_reading_time() {
    assert_eq!(caption_alpha(80., true, 5), Some(1.));
    assert_eq!(caption_alpha(15., false, 240), Some(1.));
    assert_eq!(caption_alpha(8., false, 5), Some(0.5));
    assert_eq!(caption_alpha(10., false, 5), None);
}

/// ActionResult and the final spoken reply may describe the same failure.
pub fn same_feedback(message: &str, caption: &str) -> bool {
    let message = message.trim();
    !message.is_empty() && message == caption.trim()
}
#[test]
fn suppress_only_exact_caption_echoes() {
    assert!(same_feedback("Не вижу кнопку.", " Не вижу кнопку. "));
    assert!(!same_feedback("Не вижу кнопку.", "Другая ошибка."));
    assert!(!same_feedback("Нет доступа", "Нет доступа к микрофону"));
    assert!(!same_feedback("", ""));
}
