use gpui_kit::*;

/// Custom, top-anchored notch surface.
///
/// The shape always stays attached to the top edge of the display: its top
/// corners are concave "ears" that blend into the screen edge, while the bottom
/// corners are convex. During expansion the ears flare wider and the bottom
/// corners round out as the panel grows downward from the notch (it never sits
/// below the menu bar as a detached window).
pub struct NotchShape {
    pub rect: Bounds<Pixels>,
    /// Radius of the concave top corners.
    pub ear_radius: Pixels,
    /// Radius of the convex bottom corners.
    pub bottom_radius: Pixels,
    pub color: Hsla,
    pub shadow: Hsla,
}

impl NotchShape {
    pub fn paint(&self, window: &mut Window) {
        let b = self.rect;
        let x = b.origin.x.as_f32();
        let y = b.origin.y.as_f32();
        let w = b.size.width.as_f32();
        let h = b.size.height.as_f32();
        if w <= 0.0 || h <= 0.0 {
            return;
        }

        let ear = self.ear_radius.as_f32().min(w * 0.5).min(h * 0.5);
        let bottom = self
            .bottom_radius
            .as_f32()
            .min(w * 0.5)
            .min((h - ear).max(0.0));

        // Soft elevation shadow below the top-anchored surface (only once the
        // island has started expanding).
        if self.shadow.a > 0.001 {
            let shadow_corners = Corners {
                top_left: px(0.0),
                top_right: px(0.0),
                bottom_right: px(bottom),
                bottom_left: px(bottom),
            };
            window.paint_drop_shadows(
                b,
                shadow_corners,
                &[BoxShadow::new(px(0.0), px(6.0), self.shadow).blur_radius(px(18.0))],
            );
        }

        let mut fill = PathBuilder::fill();
        trace_notch(&mut fill, x, y, w, h, ear, bottom);
        if let Ok(path) = fill.build() {
            // A single solid fill covers the entire top edge, including the
            // hardware cutout. There is deliberately no stroke or gradient.
            window.paint_path(path, self.color);
        }
    }
}

fn trace_notch(path: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, ear: f32, bottom: f32) {
    let p = |px_x: f32, px_y: f32| point(px(px_x), px(px_y));

    let ear = ear.min(w * 0.5).max(0.0);
    let bottom = bottom
        .min(((w - ear * 2.0) * 0.5).max(0.0))
        .min((h - ear).max(0.0));

    // Starts at the top-left outer corner, full-width along the screen edge,
    // with concave fillets that curve inward to the panel's vertical sides.
    path.move_to(p(x, y));
    path.curve_to(p(x + ear, y + ear), p(x + ear, y));

    // Left side down to the convex bottom-left corner.
    path.line_to(p(x + ear, y + h - bottom));
    path.curve_to(p(x + ear + bottom, y + h), p(x + ear, y + h));

    // Bottom edge across to the convex bottom-right corner.
    path.line_to(p(x + w - ear - bottom, y + h));
    path.curve_to(p(x + w - ear, y + h - bottom), p(x + w - ear, y + h));

    // Right side up and concave fillet back out to the top-right corner.
    path.line_to(p(x + w - ear, y + ear));
    path.curve_to(p(x + w, y), p(x + w - ear, y));

    path.close();
}
