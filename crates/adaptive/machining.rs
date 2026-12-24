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
            return [b * 0.81, b * 0.454, b * 0.28, 1.];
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
pub fn bake() {
    // 720 logical points at 2× Retina resolution.
    const SIZE: u32 = 1440;
    let path = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("housing.png");
    let mut enc = png::Encoder::new(std::fs::File::create(path).unwrap(), SIZE, SIZE);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut data = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for j in 0..SIZE {
        for i in 0..SIZE {
            let mut sum = [0.; 4];
            for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let f = 200. / SIZE as f32;
                let col = sample((i as f32 + dx) * f - 100., (j as f32 + dy) * f - 100.);
                for k in 0..3 {
                    sum[k] += col[k].clamp(0., 1.) * col[3];
                }
                sum[3] += col[3];
            }
            for c in &sum[..3] {
                data.push((255. * c / sum[3].max(0.001)) as u8);
            }
            data.push((sum[3] * 63.75) as u8);
        }
    }
    enc.write_header().unwrap().write_image_data(&data).unwrap();
}
