//! Shared faceplate. A static material pass masks an animated light source.
use crate::orbit::Frame;

use gpui_kit::*;
use std::{
    f32::consts::TAU,
    sync::{Arc, OnceLock},
};

static LEVELS: &[(u32, &[u8])] = include!(concat!(env!("OUT_DIR"), "/reactor_layers.rs"));

fn level(diameter: f32, scale: f32) -> usize {
    let target = (diameter * scale).round() as u32;
    LEVELS
        .iter()
        .enumerate()
        .min_by_key(|(_, (side, _))| side.abs_diff(target))
        .unwrap()
        .0
}

struct Housing;
impl Asset for Housing {
    type Source = usize;
    type Output = Option<Arc<RenderImage>>;
    fn load(index: usize, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move {
            Image::from_bytes(ImageFormat::Png, LEVELS[index].1.to_vec())
                .to_image_data(renderer)
                .ok()
        }
    }
}

fn shell(d: f32, scale: f32, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    // Decode on the asset executor. A small permanent preview prevents a bare
    // light field on startup, while resizing or when moving between displays.
    static PREVIEW: OnceLock<Option<Arc<RenderImage>>> = OnceLock::new();
    let preview = || {
        PREVIEW
            .get_or_init(|| {
                Image::from_bytes(ImageFormat::Png, LEVELS[level(240., 1.)].1.to_vec())
                    .to_image_data(cx.svg_renderer())
                    .ok()
            })
            .clone()
    };
    let index = level(d, scale);
    if LEVELS[index].0 == 240 {
        return preview();
    }
    let fallback = preview();
    window
        .use_asset::<Housing>(&index, cx)
        .flatten()
        .or(fallback)
}

#[derive(IntoElement)]
struct Reactor {
    d: f32,
    frame: Frame,
    main: Hsla,
    detail: Hsla,
}

pub fn core(d: f32, frame: Frame, main: Hsla, detail: Hsla) -> impl IntoElement + use<> {
    Reactor {
        d,
        frame,
        main,
        detail,
    }
}

impl RenderOnce for Reactor {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            d,
            frame,
            main,
            detail,
        } = self;
        let scale = window.scale_factor().max(0.5);
        let physical = (d * scale).round().max(1.);
        let d = physical / scale;
        let housing = shell(d, scale, window, cx);
        // Keep chord error below a tenth of a device pixel at every scale.
        let segments = move |radius: f32, angle: f32| {
            (angle.abs() * (radius.abs() * physical / 1.4).sqrt())
                .ceil()
                .clamp(1., 420.) as usize
        };
        let r = d * 0.5;
        let power = (0.16
            + 0.11 * frame.pulse
            + 0.42 * frame.level
            + 0.10 * frame.hover
            + 0.14 * frame.beat)
            * (1. - 0.78 * frame.sleep);
        // Continuous with the drive's phase wrap. Never animate the housing or
        // change the parent footprint. The iris contracts before the rim lights.
        let wake = 1. - frame.ignition;
        let ease = |v: f32| v * v * (3. - 2. * v);
        let awake = ease(wake) * (1. - frame.sleep * 0.9);
        let breath = (frame.phase * 1.5).sin() * awake;
        let squeeze = (0.012 * breath + 0.016 * frame.level + 0.008 * frame.hover) * awake
            - 0.032 * frame.ignition;
        let glide = frame.phase + 0.13 * (frame.phase * 2.).sin() + 0.25 * frame.hover;
        let white = Hsla::white();
        let hot = main.blend(white.opacity(0.65));
        let dark: Hsla = rgb(0x02050a).into();
        let field = canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                let center = b.origin + point(px(r), px(r));
                let polar =
                    |a: f32, s: f32| center + point(px(a.cos() * s * r), px(a.sin() * s * r));
                let mut arc = |s: f32, a: f32, len: f32, w: f32, col: Hsla| {
                    if col.a < 0.008 {
                        return;
                    }
                    let mut path = PathBuilder::stroke(px((w * r).max(0.8 / scale)));
                    let n = segments(s, len).max(3);
                    path.move_to(polar(a, s));
                    for i in 1..=n {
                        path.line_to(polar(a + len * i as f32 / n as f32, s));
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, col);
                    }
                };
                for i in 0..12 {
                    let a = TAU * (i as f32 + 0.5) / 12.;
                    let wave = 0.5 + 0.5 * (2. * a - frame.phase * 2.).cos();
                    let tint = main.blend(detail.opacity(0.56 * wave));
                    // Staggered travel within the existing twelve apertures.
                    let start = (i + 3) % 12;
                    let lit = ease((wake * 15. - start as f32).clamp(0., 1.));
                    let shift = 0.034 * (1. - lit)
                        + awake * (wave - 0.5) * (0.012 + 0.016 * frame.voice)
                        + squeeze * 0.21;
                    let twist =
                        (3. * a - glide * 2.).sin() * (0.012 + 0.018 * frame.compute) * awake;
                    let sweep = 0.45 + 0.086 * lit;
                    arc(
                        0.71 + shift,
                        a + twist - sweep * 0.5,
                        sweep,
                        0.26,
                        tint.opacity((0.56 + 0.33 * wave) * lit),
                    );
                    arc(
                        0.71 + shift,
                        a + twist - sweep * 0.5,
                        sweep,
                        0.082 + 0.018 * wave + 0.014 * frame.beat,
                        hot.opacity(power * 0.66 * lit),
                    );
                    if physical >= 112. {
                        arc(
                            0.705 + shift,
                            a + twist - 0.26,
                            0.52,
                            0.009,
                            white.opacity(0.65 * lit),
                        );
                        arc(
                            0.626 + shift,
                            a + twist - 0.26,
                            0.52,
                            0.018,
                            hot.opacity(0.52 * lit),
                        );
                    }
                }
                arc(0.355 + squeeze * 0.38, 0., TAU, 0.142, main.opacity(0.37));
                for n in 0..(if physical < 56. { 0 } else { 3 }) {
                    let a = n as f32 * TAU / 3. + glide;
                    for k in 0..5 {
                        arc(
                            0.355 + squeeze * 0.38,
                            a - 0.19 * k as f32,
                            0.19,
                            0.143,
                            hot.opacity((5 - k) as f32 * 0.125),
                        );
                    }
                }
                arc(0.25 + squeeze, 0., TAU, 0.045, hot);
                arc(0.155 + squeeze * 0.5, 0., TAU, 0.155, main);
                arc(
                    0.105 + squeeze * 0.4,
                    0.,
                    TAU,
                    0.163,
                    hot.opacity(0.5 + power * 0.48),
                );
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size(px(d));
        let lens_scale =
            0.165 + squeeze * 0.52 + 0.027 * power + 0.014 * frame.beat - 0.032 * frame.sleep;
        let lens = div()
            .absolute()
            .size(px(d * lens_scale))
            .top(px(d * (1. - lens_scale) * 0.5))
            .left(px(d * (1. - lens_scale) * 0.5))
            .rounded_full()
            .bg(white.opacity(0.46 + power * 0.58))
            .shadow(vec![
                BoxShadow::new(px(0.), px(0.), main.opacity(0.64 + 0.3 * power))
                    .blur_radius(px(r * (0.39 + power * 0.16))),
                BoxShadow::new(px(0.), px(0.), white.opacity(0.56 + 0.4 * power))
                    .blur_radius(px(r * 0.14)),
            ]);
        // Geometry is drawn over the machined casing so thin highlights stay crisp at any DPI.
        let optics = canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                let center = b.origin + point(px(r), px(r));
                let polar =
                    |a: f32, s: f32| center + point(px(a.cos() * s * r), px(a.sin() * s * r));
                let mut line = |start: f32, end: f32, a: f32, len: f32, w: f32, col: Hsla| {
                    if col.a < 0.008 {
                        return;
                    }
                    let steps = segments(start.max(end), len);
                    let mut path = PathBuilder::stroke(px((r * w).max(0.88 / scale)));
                    path.move_to(polar(a, start));
                    for i in 1..=steps {
                        let f = i as f32 / steps as f32;
                        path.line_to(polar(a + len * f, start + (end - start) * f));
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, col);
                    }
                };
                let light = (1. - frame.ignition) * (1. - frame.sleep * 0.9);
                let phase = glide;
                // Orbiting edge glints, two counter-rotating tracks and a proximity highlight.
                for i in 0..3 {
                    let a = phase + i as f32 * TAU / 3.;
                    line(
                        0.94,
                        0.94,
                        a,
                        0.35 + 0.28 * frame.hover,
                        0.009,
                        hot.opacity(light * (0.34 + 0.42 * frame.hover)),
                    );
                    line(
                        0.463,
                        0.463,
                        -a + 0.12 * breath,
                        0.15 + frame.compute * 0.84,
                        0.017,
                        detail.opacity(light * (0.33 + 0.5 * frame.compute)),
                    );
                    line(
                        0.51,
                        0.51,
                        a * 2. - 0.15 * breath,
                        0.48,
                        0.012,
                        white.opacity(light * frame.compute * 0.8),
                    );
                }
                // Sonar on speech input, an echo on each state change and on press.
                for (t, intensity) in [
                    ((frame.clock * 1.5).fract(), frame.scan),
                    (frame.burst, 0.78),
                ] {
                    let radius = 0.16 + 0.79 * t;
                    line(
                        radius,
                        radius,
                        0.,
                        TAU,
                        0.012,
                        hot.opacity(light * intensity * (1. - t).powi(2)),
                    );
                }
                let n = if physical >= 224. {
                    48
                } else if physical >= 80. {
                    24
                } else {
                    0
                };
                let energy = (frame.level + 0.28 * frame.beat).min(1.);
                for i in 0..n {
                    let a = i as f32 * TAU / n as f32;
                    let f = 0.5 + 0.5 * (5. * a - 4. * phase).sin() * (3. * a + 2. * phase).cos();
                    let eq = energy * f * (0.058 + 0.03 * frame.voice);
                    let alpha = light * (0.10 + 0.75 * energy + 0.12 * frame.hover);
                    line(
                        0.275 + squeeze,
                        0.284 + squeeze + eq,
                        a - 0.05 * glide,
                        0.,
                        0.011,
                        hot.opacity(alpha),
                    );
                }
                if frame.voice > 0.01 {
                    for i in 0..2 {
                        let t = (frame.clock * 2. + i as f32 * 0.5).fract();
                        let radius = 0.21 + t * 0.23;
                        line(
                            radius,
                            radius,
                            0.,
                            TAU,
                            0.012,
                            main.opacity(light * frame.voice * energy * (1. - t)),
                        );
                    }
                }
                let radius = 0.964 + 0.017 * frame.hover;
                line(
                    radius,
                    radius,
                    0.,
                    TAU,
                    0.007,
                    main.opacity(0.43 * frame.hover),
                );
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size(px(d));
        let hold = canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                if frame.hold <= 0. {
                    return;
                }
                let mut path = PathBuilder::stroke(px(2.));
                let steps = segments(1., TAU * frame.hold);
                for i in 0..=steps {
                    let a = TAU * (frame.hold * i as f32 / steps as f32 - 0.25);
                    let pos = b.origin + point(px(r + a.cos() * r), px(r + a.sin() * r));
                    if i == 0 {
                        path.move_to(pos)
                    } else {
                        path.line_to(pos)
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, hot);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size(px(d));
        div()
            .relative()
            .flex_none()
            .size(px(d))
            .rounded_full()
            .bg(dark.blend(main.opacity(0.17 + power * 0.26)))
            .shadow(vec![
                BoxShadow::new(px(0.), px(r * 0.10), dark.opacity(0.85)).blur_radius(px(r * 0.22)),
                BoxShadow::new(px(0.), px(0.), main.opacity(0.10 + power * 0.24))
                    .blur_radius(px(r * 0.57)),
            ])
            .child(field)
            .children(housing.map(|face| img(face).absolute().top_0().left_0().size(px(d))))
            .child(lens)
            .child(optics)
            .child(hold)
    }
}
#[cfg(test)]
mod tests {
    use super::{LEVELS, level};
    #[test]
    fn native_layers_match_screen_density() {
        for (pt, scale, px) in [
            (16., 1., 16),
            (20., 2., 40),
            (24., 2., 48),
            (119., 2., 240),
            (122., 2., 240),
            (720., 3., 2160),
        ] {
            assert_eq!(LEVELS[level(pt, scale)].0, px);
        }
        for &(side, png) in LEVELS {
            assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), side);
            assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), side);
        }
    }
}
