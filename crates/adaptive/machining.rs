//! Orthographic material pass, baked once by Cargo. The transparent cutouts
//! admit the animated light field. All dimensions below are in millimetres.
use std::f32::consts::{PI, TAU};
fn smooth(x: f32) -> f32 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn band(x: f32, c: f32, w: f32) -> f32 {
    let d = (x - c) / w;
    1. / (1. + d * d)
}
fn repeat(x: f32, period: f32) -> f32 {
    (x + period * 0.5).rem_euclid(period) - period * 0.5
}
fn sample(x: f32, y: f32) -> [f32; 4] {
    let r = x.hypot(y);
    if r > 99.4 {
        return [0.; 4];
    }
    let a = y.atan2(x);
    let z = repeat(a, TAU / 12.);
    let u = r * z.sin();
    let v = r * z.cos();
    let grain = ((x * 43.13 + y * 71.89).sin() * 313.22).fract();
    let lathe = (r * 27.).sin() * 0.03 + (r * 57.).cos() * 0.04 + grain * 0.073;
    let reflection = |t: f32| {
        let c = (t + 2.17).cos();
        0.26 + 0.29 * c.abs()
            + 0.23 * c
            + 0.59 * c.abs().powi(19)
            + 0.34 * (t - 0.18).cos().abs().powi(38)
            + 0.4 * (t + 1.23).cos().max(0.).powi(35)
    };
    let steel = |b: f32| {
        let f = b * (1. + lathe);
        [f * 0.83, f * 0.91, f, 1.]
    };
    let rim = |p: f32, t: f32| {
        let c = (t + 2.23).cos();
        0.06 + 0.45 * (0.6 + 0.4 * c) + 0.62 * band(p, 0.28 + 0.2 * c, 0.12)
    };
    let face = reflection(a);
    let ring = |start: f32, end: f32, bevel: f32, k: f32| {
        let p = (r - start) / bevel;
        let q = (end - r) / bevel;
        if p < 1. {
            steel(k * rim(p, a + PI))
        } else if q < 1. {
            steel(k * rim(q, a))
        } else {
            steel(k * face * (0.48 + 0.14 * band(p, 1., 1.)))
        }
    };
    let cold = |alpha: f32| [0.01, 0.035, 0.06, alpha];
    let bolt = |x: f32, y: f32, d: f32| {
        let b = x.hypot(y) / d;
        let t = y.atan2(x);
        if b > 0.88 {
            steel(0.06 + 0.52 * (t + a - 0.8).cos().max(0.))
        } else if b > 0.76 {
            steel(0.035)
        } else if b > 0.59 {
            steel(rim((0.76 - b) * 5., a + t))
        } else if b * repeat(t + 0.16, PI / 3.).cos() < 0.31 {
            steel(0.021 + 0.09 * band(b, 0.3, 0.03))
        } else {
            steel(0.33 * reflection(t + a))
        }
    };
    if r > 96.4 {
        return ring(96.4, 99.4, 1.15, 0.79);
    }
    if r > 95.5 {
        return steel(0.045);
    }
    if r > 87.5 {
        let d = (v - 91.3).hypot(u);
        if d < 2.8 {
            return bolt(v - 91.3, u, 2.8);
        }
        if u.abs() < 0.45 || (z.abs() > 0.248 && r < 94.) {
            return steel(0.048);
        }
        if r > 90. && r < 93.3 && (5.0..19.).contains(&u.abs()) {
            let slat = repeat(u - r * 0.25, 2.3);
            return steel(if slat > 0.5 { 0.5 * face } else { 0.047 });
        }
        return ring(87.5, 95.5, 0.82, 0.78);
    }
    if r > 86.1 {
        return steel(0.06);
    }
    if r > 83.9 {
        return ring(83.9, 86.1, 0.64, 1.15);
    }
    // Twelve iron pole pieces with retaining plates and wound enamel wire.
    if r > 57.0 {
        let t = u.abs();
        if t < 8.9 && v > 58. && v < 83. {
            let s = repeat(u + 0.05 * v, 1.96);
            let wire = (1. - (s * 1.03).powi(2)).max(0.).sqrt();
            let b = (0.23 + 0.72 * band(v, 65., 2.3) + 0.52 * band(v, 78., 2.8) + 0.25 * face)
                * (0.33 + 0.54 * wire + 0.65 * band(s, -0.27, 0.22))
                * (1. + grain * 0.15);
            // Enamel catches a narrow white reflection. The retaining bars cast
            // a soft shadow near the ends of each winding.
            let shade = 0.63 + 0.37 * smooth((v - 58.).min(83. - v) / 2.4);
            let shine = band(s, -0.29, 0.135) * (0.12 * face + 0.13 * band(v, 65., 3.));
            return [
                shade * (b * 0.81 + shine),
                shade * (b * 0.454 + shine * 0.92),
                shade * (b * 0.28 + shine * 0.84),
                1.,
            ];
        }
        if t < 11. && v > 56.7 && v < 83.6 {
            return steel((0.12 + 0.40 * band(t, 9.5, 0.47) + 0.22 * band(v, 82., 0.55)) * face);
        }
        if r < 60.2 || r > 81.5 {
            return steel(0.09 + 0.34 * band(r, 59.7, 0.25) + 0.47 * band(r, 81.7, 0.37));
        }
        let occlusion =
            0.75 * band(t, 10.9, 1.05) + 0.5 * band(r, 60.1, 0.7) + 0.51 * band(r, 81.5, 0.85);
        if (r - 67.5).abs() < 0.48 || (r - 75.).abs() < 0.39 {
            return cold(0.6);
        }
        let white = 0.42 * band(r, 71.5, 4.0);
        if occlusion > 0.15 {
            return cold(occlusion.min(1.));
        }
        return [0.88, 0.97, 1., white + (0.04 * grain).abs()];
    }
    if r > 54.8 {
        return ring(54.8, 57., 0.8, 1.3);
    }
    if r > 46.5 {
        if (v - 50.7).hypot(u) < 2.26 {
            return bolt(v - 50.7, u, 2.26);
        }
        if u.abs() > 5. && r > 49. && r < 52.4 {
            if repeat(a, TAU / 120.).abs() < 0.007 {
                return steel(face * 0.6);
            }
            return cold(0.73);
        }
        return ring(46.5, 54.8, 0.84, 0.74);
    }
    if r > 44.6 {
        return steel(0.06 + 0.29 * band(r, 45.3, 0.2));
    }
    if r > 42. {
        return ring(42., 44.6, 0.94, 1.24);
    }
    // Iris blades overlap in the optical well. The last two rings are
    // shadowed by the outer collet and backlit by the central emitter.
    if r > 29. {
        let t = repeat(a + r * 0.018, TAU / 36.);
        let b = (0.084 + (t + 0.088) * 0.82 + 0.33 * band(t, -0.063, 0.011))
            * reflection(a + 0.55)
            * (0.48 + 0.52 * smooth((42. - r) / 3.));
        if t > 0.059 && r > 31. && r < 40. {
            return cold(0.28);
        }
        return steel(b + 0.04 * band(r, 30., 1.7));
    }
    if r > 26.4 {
        return ring(26.4, 29., 1., 0.95);
    }
    if r > 24. {
        return cold(0.22);
    }
    if r > 21.5 {
        return ring(21.5, 24., 1., 0.7);
    }
    let h = 0.95 * (1. - smooth((r - 5.) / 16.)) + 0.23 * band(r, 17.4, 1.25);
    [0.94, 0.99, 1., h]
}

// Store linear light premultiplied by coverage until PNG export. This avoids
// dark halos around the transparent apertures when shrinking the faceplate.
type Pixel = [f32; 4];
fn linear(c: f32) -> f32 {
    let c = c.clamp(0., 1.);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}
fn srgb(c: f32) -> u8 {
    let c = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1. / 2.4) - 0.055
    };
    (c * 255. + 0.5) as u8
}

fn master(n: usize) -> Vec<Pixel> {
    let mut surface = vec![[0.; 4]; n * n];
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(6));
    let chunk = n.div_ceil(threads) * n;
    let pitch = 200. / n as f32;
    std::thread::scope(|scope| {
        for (index, pixels) in surface.chunks_mut(chunk).enumerate() {
            scope.spawn(move || {
                for (offset, p) in pixels.iter_mut().enumerate() {
                    let i = index * chunk + offset;
                    let x = (i % n) as f32;
                    let y = (i / n) as f32;
                    // Rotated 4-sample pattern covers four positions on both axes.
                    for (dx, dy) in [
                        (0.375, 0.125),
                        (0.875, 0.375),
                        (0.125, 0.625),
                        (0.625, 0.875),
                    ] {
                        let c = sample((x + dx) * pitch - 100., (y + dy) * pitch - 100.);
                        let coverage = c[3].clamp(0., 1.) * 0.25;
                        for k in 0..3 {
                            p[k] += linear(c[k]) * coverage;
                        }
                        p[3] += coverage;
                    }
                }
            });
        }
    });
    surface
}

// Exact area weights, including fractional edge samples. Compute them just
// once per axis. Each octave is derived from the unquantised master.
fn reduce(src: &[Pixel], n: usize, side: usize) -> Vec<Pixel> {
    let axis: Vec<Vec<(usize, f32)>> = (0..side)
        .map(|i| {
            let start = i * n;
            let end = start + n;
            (start / side..end.div_ceil(side))
                .map(|k| {
                    let span = end.min((k + 1) * side) - start.max(k * side);
                    (k, span as f32 / n as f32)
                })
                .collect()
        })
        .collect();
    let mut out = Vec::with_capacity(side * side);
    for row in &axis {
        for col in &axis {
            let mut p = [0.; 4];
            for &(y, wy) in row {
                for &(x, wx) in col {
                    let c = src[y * n + x];
                    for j in 0..4 {
                        p[j] += c[j] * (wx * wy);
                    }
                }
            }
            out.push(p);
        }
    }
    out
}

fn write_png(path: &std::path::Path, side: usize, surface: &[Pixel]) {
    let mut bytes = Vec::with_capacity(side * side * 4);
    for &[r, g, b, a] in surface {
        if a < 0.5 / 255. {
            bytes.extend_from_slice(&[0; 4]);
        } else {
            bytes.extend_from_slice(&[
                srgb(r / a),
                srgb(g / a),
                srgb(b / a),
                (a * 255. + 0.5) as u8,
            ]);
        }
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut enc = png::Encoder::new(file, side as u32, side as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(&bytes).unwrap();
    writer.finish().unwrap();
}

pub fn bake() {
    // Includes 120 pt and 240 px for the remote, 16–48 px for the
    // collapsed island, and up to 720 pt at 3x for the desktop view.
    const SIZES: &[usize] = &[
        2160, 1728, 1440, 1200, 1080, 900, 720, 600, 540, 480, 432, 384, 360, 320, 288, 256, 240,
        216, 192, 180, 160, 144, 128, 120, 108, 96, 80, 72, 64, 56, 48, 44, 40, 36, 32, 28, 24, 20,
        16,
    ];
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let mut index = String::from("&[\n");
    let mut n = SIZES[0];
    let mut base = master(n);
    for &side in SIZES {
        while n.is_multiple_of(2) && n / 2 >= side {
            base = reduce(&base, n, n / 2);
            n /= 2;
        }
        let name = format!("housing-{side}.png");
        let layer;
        let pixels = if n == side {
            &base
        } else {
            layer = reduce(&base, n, side);
            &layer
        };
        write_png(&out.join(&name), side, pixels);
        index.push_str(&format!(
            "    ({side}, include_bytes!(\"{name}\") as &[u8]),\n"
        ));
    }
    index.push_str("]\n");
    std::fs::write(out.join("reactor_layers.rs"), index).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coverage_survives_fractional_reduction() {
        let mut pixels = vec![[0.; 4]; 9];
        pixels[4] = [1., 0., 0., 1.];
        for p in reduce(&pixels, 3, 2) {
            assert!((p[3] - 1. / 9.).abs() < 1e-6);
            assert_eq!(srgb(p[0] / p[3]), 255);
        }
    }
    #[test]
    fn light_round_trip() {
        for b in 0..=255u8 {
            assert_eq!(srgb(linear(b as f32 / 255.)), b);
        }
    }
}
