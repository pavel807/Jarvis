//! Coordinate mapping: screen <-> screenshot pixels <-> norm1000.
//!
//! The model speaks `norm1000` (0-1000) coordinates; the OS speaks
//! global screen pixels; the screenshot is scaled to a fixed long edge.

use crate::types::Frame;

/// Mapping for one frame.
pub struct Mapping {
    pub width: i32,
    pub height: i32,
    /// Global screen offset of the captured display (multi-monitor).
    pub origin_x: i32,
    pub origin_y: i32,
}

/// Rounded, range-clamped f64 -> i32 conversion for screen coordinates.
fn round_i32(v: f64) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    let clamped = v.round().clamp(f64::from(i32::MIN), f64::from(i32::MAX));
    // Clamped into i32's range above, so the cast is exact for the integer part.
    clamped as i32
}

fn px_to_norm(value: i32, extent: i32) -> i32 {
    let extent = i64::from(extent.max(1));
    let scaled = i64::from(value).saturating_mul(1000) / extent;
    i32::try_from(scaled).unwrap_or(if scaled < 0 { i32::MIN } else { i32::MAX })
}

impl Mapping {
    pub fn for_frame(frame: &Frame) -> Self {
        let (ox, oy) = frame
            .display
            .as_ref()
            .map(|d| (round_i32(d.x), round_i32(d.y)))
            .unwrap_or((0, 0));
        Self {
            width: frame.width,
            height: frame.height,
            origin_x: ox,
            origin_y: oy,
        }
    }

    /// Global screen pixels -> screenshot pixels (subtract display origin).
    pub fn to_shot(&self, gx: f64, gy: f64) -> (i32, i32) {
        (
            round_i32(gx - f64::from(self.origin_x)),
            round_i32(gy - f64::from(self.origin_y)),
        )
    }

    /// Screenshot pixels -> global screen pixels (add display origin).
    pub fn to_global(&self, sx: i32, sy: i32) -> (f64, f64) {
        (
            f64::from(sx) + f64::from(self.origin_x),
            f64::from(sy) + f64::from(self.origin_y),
        )
    }

    /// norm1000 -> screenshot pixels.
    pub fn norm1000_to_px(&self, x: i32, y: i32) -> (i32, i32) {
        let scale = |v: i32, extent: i32| -> i32 {
            let out = i64::from(v).saturating_mul(i64::from(extent)) / 1000;
            i32::try_from(out).unwrap_or(if out < 0 { i32::MIN } else { i32::MAX })
        };
        (scale(x, self.width), scale(y, self.height))
    }

    /// Screenshot pixels -> norm1000.
    pub fn px_to_norm1000(&self, sx: i32, sy: i32) -> (i32, i32) {
        (px_to_norm(sx, self.width), px_to_norm(sy, self.height))
    }

    /// Clamp norm1000 to [0, 1000].
    pub fn clamp_norm(&self, x: i32, y: i32) -> (i32, i32) {
        (x.clamp(0, 1000), y.clamp(0, 1000))
    }
}
