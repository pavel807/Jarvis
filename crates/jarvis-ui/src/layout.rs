//! Window coordinates are in logical points, including on Retina displays.
pub fn diameter(width: f32, height: f32, choice: bool) -> f32 {
    let side = (width - 32.).max(1.);
    let normal = (width * 0.68)
        .min(height - 404.)
        .clamp(112., 720.)
        .min(side);
    if choice { normal.min(148.) } else { normal }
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
