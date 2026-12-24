//! All lengths are logical macOS points. The origin is the centre of the
//! top edge, shared by the painted shape and the native pointer.
pub const WING: f32 = 50.0;
pub const OPEN_WIDTH: f32 = 594.0;
pub const PANEL_HEIGHT: f32 = 228.0;
pub const HEADER_EXTRA: f32 = 6.0;
pub const GAP: f32 = 10.0;
pub const FOOT: f32 = 22.0;

#[derive(Clone, Copy, Debug)]
pub struct Outline {
    pub width: f32,
    pub height: f32,
    pub ear: f32,
    pub bottom: f32,
}

impl Outline {
    pub fn compact(notch_width: f32, notch_height: f32) -> Self {
        Self {
            width: notch_width + WING * 2.0,
            height: notch_height,
            ear: 5.0,
            bottom: 11.0,
        }
    }

    pub fn at(self, progress: f32) -> Self {
        let p = progress.clamp(0.0, 1.0);
        Self {
            width: self.width + (OPEN_WIDTH - self.width) * p,
            height: self.height + (HEADER_EXTRA + GAP + PANEL_HEIGHT + FOOT) * p,
            ear: self.ear + (10.0 - self.ear) * p,
            bottom: self.bottom + (30.0 - self.bottom) * p,
        }
    }

    /// Inverse of the two quadratic Beziers in shape::trace_notch.
    /// No rectangular extension below the island or over its shadow.
    pub fn contains(self, dx: f32, y: f32) -> bool {
        if !(0.0..self.height).contains(&y) {
            return false;
        }
        let inset = if y < self.ear {
            2.0 * (self.ear * y).sqrt() - y
        } else if y > self.height - self.bottom {
            let from_base = self.height - y;
            self.ear + (self.bottom.sqrt() - from_base.sqrt()).powi(2)
        } else {
            self.ear
        };
        dx.abs() < self.width * 0.5 - inset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approach_from_below_never_opens() {
        for h in [24.0, 32.0, 38.0] {
            let c = Outline::compact(180.0, h);
            for offset in 0..400 {
                assert!(!c.contains(0.0, h + offset as f32 * 0.25));
            }
            assert!(c.contains(0.0, h - 0.01));
            assert!(c.contains(0.0, 0.0));
            assert!(!c.contains(0.0, -0.01));
        }
    }

    #[test]
    fn side_wings_are_live_but_transparent_corners_are_not() {
        let c = Outline::compact(180.0, 32.0);
        for sign in [-1.0, 1.0] {
            assert!(c.contains(sign * 115.0, 16.0));
            assert!(!c.contains(sign * 134.0, 31.0));
            assert!(!c.contains(sign * 136.0, 16.0));
            assert!(!c.contains(sign * 140.0, 0.0));
        }
    }

    #[test]
    fn same_pointer_after_window_growth() {
        let c = Outline::compact(180.0, 32.0);
        for frame in 0..=100 {
            let visible = c.at(frame as f32 / 100.0);
            assert!(visible.contains(115.0, 20.0));
            assert!(!visible.contains(visible.width * 0.5 + 2.0, 10.0));
            assert!(!visible.contains(0.0, visible.height));
        }
        assert!(c.at(1.0).contains(200.0, 160.0));
        assert!(!c.contains(200.0, 160.0));
    }

    #[test]
    fn curved_edges_match_painted_beziers() {
        for progress in [0.0, 0.2, 0.5, 0.8, 1.0] {
            let s = Outline::compact(180.0, 32.0).at(progress);
            for step in 1..100 {
                let t = step as f32 / 100.0;
                let top = (s.ear * t * (2.0 - t), s.ear * t * t);
                let base = (
                    s.ear + s.bottom * t * t,
                    s.height - s.bottom * (1.0 - t).powi(2),
                );
                for (inset, y) in [top, base] {
                    let x = s.width * 0.5 - inset;
                    assert!(s.contains(x - 0.02, y));
                    assert!(!s.contains(x + 0.02, y));
                }
            }
        }
    }
}
