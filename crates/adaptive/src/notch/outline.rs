//! All lengths are logical points. The origin is the centre of the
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
    #[cfg(any(not(windows), test))]
    pub fn compact(notch_width: f32, notch_height: f32) -> Self {
        Self {
            width: notch_width + WING * 2.0,
            height: notch_height,
            ear: 5.0,
            bottom: 11.0,
        }
    }

    /// Windows has no camera cutout. The whole row is available for information.
    #[cfg(any(windows, test))]
    pub fn desktop() -> Self {
        Self {
            width: 256.,
            height: 36.,
            ear: 0.,
            bottom: 14.,
        }
    }

    #[cfg(any(windows, test))]
    pub fn docked(self, t: f32) -> Self {
        let t = t.clamp(0., 1.);
        Self {
            width: self.width + (78. - self.width) * t,
            height: self.height + (6. - self.height) * t,
            ear: 0.,
            bottom: self.bottom + (6. - self.bottom) * t,
        }
    }

    pub fn at(self, progress: f32) -> Self {
        let p = progress.clamp(0.0, 1.0);
        Self {
            width: self.width + (OPEN_WIDTH - self.width) * p,
            height: self.height + (HEADER_EXTRA + GAP + PANEL_HEIGHT + FOOT) * p,
            ear: if self.ear == 0. {
                0.
            } else {
                self.ear + (10.0 - self.ear) * p
            },
            bottom: self.bottom + (30.0 - self.bottom) * p,
        }
    }

    /// Inverse of the two quadratic Beziers in shape::trace_notch.
    /// No rectangular extension below the island or over its shadow.
    pub fn contains(self, dx: f32, y: f32) -> bool {
        (0.0..self.height).contains(&y) && dx.abs() < self.half_width(y)
    }

    fn half_width(self, y: f32) -> f32 {
        let inset = if y < self.ear {
            2.0 * (self.ear * y).sqrt() - y
        } else if y > self.height - self.bottom {
            let from_base = self.height - y;
            self.ear + (self.bottom.sqrt() - from_base.sqrt()).powi(2)
        } else {
            self.ear
        };
        self.width * 0.5 - inset
    }
    /// Rasterize at physical pixel centres. Repeated scan lines share a pair of
    /// vertical edges, so a tall panel still takes only one small Win32 region.
    #[cfg(any(windows, test))]
    pub fn polygon(self, width: i32, scale: f32) -> Vec<(i32, i32)> {
        if width <= 0 || !scale.is_finite() || !(0.25..=16.).contains(&scale) {
            return vec![];
        }
        let center = width as f32 * 0.5;
        let h = (self.height * scale - 0.5).ceil() as i32;
        let half = |row: i32| self.half_width((row as f32 + 0.5) / scale) * scale;
        let mut edge = Vec::new();
        let mut prev = None;
        for row in 0..h {
            let x = ((center - half(row) - 0.5).floor() as i32 + 1).clamp(0, width / 2);
            if prev != Some(x) {
                if let Some(old) = prev {
                    edge.push((old, row));
                }
                edge.push((x, row));
                prev = Some(x);
            }
        }
        if let Some(old) = prev {
            edge.push((old, h));
        }
        let n = edge.len();
        for j in (0..n).rev() {
            let (x, y) = edge[j];
            edge.push((width - x, y));
        }
        edge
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

#[cfg(test)]
mod desktop_tests {
    use super::Outline;
    #[test]
    fn windows_header_and_dock() {
        let c = Outline::desktop();
        assert!(c.contains(0., 22.));
        assert!(!c.contains(0., 37.));
        assert!(!c.contains(-205., 60.));
        assert!(!c.contains(190., 12.));
        assert!(!c.contains(127., 35.));
        assert!(c.at(1.).contains(200., 120.));
        assert!(!c.at(1.).contains(290., c.at(1.).height - 1.));
        let bar = c.at(1.).docked(1.);
        assert_eq!((bar.width, bar.height), (78., 6.));
        assert!(bar.contains(0., 3.));
        assert!(!bar.contains(0., 6.));
        assert!(!bar.contains(40., 1.));
        assert!(bar.polygon(0, 1.).is_empty());
    }
    #[test]
    fn native_polygon_and_painted_surface_agree() {
        for scale in [1., 1.25, 1.5, 1.75, 2., 2.5, 3.] {
            let width = (630.0_f32 * scale).round() as i32;
            for t in [0., 0.12, 0.5, 0.85, 1.] {
                for s in [
                    Outline::desktop().at(t),
                    Outline::desktop().at(1.).docked(t),
                ] {
                    let contour = s.polygon(width, scale);
                    assert!(contour.len() >= 4 && contour.len() <= 512);
                    for y in 0..=(s.height * scale).ceil() as i32 + 1 {
                        let mut edges = Vec::new();
                        for i in 0..contour.len() {
                            let (x1, y1) = contour[i];
                            let (x2, y2) = contour[(i + 1) % contour.len()];
                            assert!(x1 == x2 || y1 == y2);
                            if y1.min(y2) <= y && y < y1.max(y2) {
                                edges.push(x1);
                            }
                        }
                        assert!(edges.len() == 2 || edges.is_empty());
                        edges.sort_unstable();
                        for x in [0, width / 2, width - 1]
                            .into_iter()
                            .chain(edges.iter().flat_map(|x| [x - 1, *x, x + 1]))
                        {
                            let inside = edges.len() == 2 && (edges[0]..edges[1]).contains(&x);
                            let logical = ((x as f32 + 0.5) - width as f32 / 2.) / scale;
                            let row = (y as f32 + 0.5) / scale;
                            assert_eq!(
                                inside,
                                s.contains(logical, row),
                                "scale={scale} p={t} at {x},{y} {s:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}
