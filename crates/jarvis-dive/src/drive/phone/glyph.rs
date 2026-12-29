//! Window-local verification of the Phone search result's camera + handset pair.
//! There is no global template, fixed screen coordinate, OCR guess or network call.
use super::{Result, protocol::Rect};
pub struct Pixels {
    pub rgb: Vec<u8>,
    pub width: u32,
    pub height: u32,
}
#[derive(Clone, Copy)]
struct Icon {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    handset: bool,
}
fn blue(rgb: &[u8]) -> bool {
    let [r, g, b] = [rgb[0] as i32, rgb[1] as i32, rgb[2] as i32];
    b > 120 && b - r > 68 && g - r > 28 && b - g > 18
}
pub(super) fn detect(img: &Pixels, area: &Rect, person: (i32, i32)) -> Result<(i32, i32)> {
    let (w, h) = (img.width as usize, img.height as usize);
    if !(80..=4096).contains(&w)
        || !(60..=4096).contains(&h)
        || w * h * 3 != img.rgb.len()
        || !area.contains(person.0, person.1)
    {
        return Err("Неверный кадр «Телефона».".into());
    }
    let sx = w as f64 / area.width as f64;
    let sy = h as f64 / area.height as f64;
    if !(0.96..=1.04).contains(&(sx / sy)) {
        return Err("Масштаб окна изменился.".into());
    }
    let y = (person.1 - area.y) as f64 * sy;
    let top = (y - 16. * sy).max(0.) as usize;
    let bottom = ((y + 16. * sy).ceil() as usize).min(h);
    let start = (((person.0 - area.x) as f64 + 5.) * sx) as usize;
    let mut icons = Vec::new();
    let mut group = Vec::<(usize, usize)>::new();
    for x in start..=w {
        let mut seen = false;
        if x < w {
            for j in top..bottom {
                let off = (j * w + x) * 3;
                if blue(&img.rgb[off..off + 3]) {
                    seen = true;
                    group.push((x, j))
                }
            }
        }
        if seen || group.is_empty() {
            continue;
        }
        let left = group[0].0;
        let dx = x - left;
        let t = group.iter().map(|p| p.1).min().unwrap_or(top);
        let dy = 1 + group.iter().map(|p| p.1).max().unwrap_or(t) - t;
        let density = group.len() as f64 / (dx * dy) as f64;
        let aspect = dx as f64 / dy as f64;
        let mut parts = [0usize; 9];
        for &(u, v) in &group {
            parts[(u - left) * 3 / dx + 3 * ((v - t) * 3 / dy)] += 1
        }
        let frac = |i: usize| parts[i] as f64 / group.len() as f64;
        let handset = (0.76..=1.25).contains(&aspect)
            && (0.23..=0.61).contains(&density)
            && frac(0) > 0.115
            && frac(8) > 0.105
            && frac(3) + frac(7) > 0.22
            && frac(2) + frac(6) < 0.11
            && frac(1) + frac(5) < 0.2;
        let camera = (1.14..=1.88).contains(&aspect) && density > 0.62 && frac(4) > 0.065;
        if (handset || camera) && dy >= 6 && (6.0..=23.).contains(&(dy as f64 / sy)) {
            icons.push(Icon {
                x: (left as f64 + dx as f64 * 0.5) / sx,
                y: (t as f64 + dy as f64 * 0.5) / sy,
                w: dx as f64 / sx,
                h: dy as f64 / sy,
                handset,
            });
        }
        group.clear();
    }
    let mut pairs = icons.windows(2).filter_map(|pair| {
        let (a, b) = (pair[0], pair[1]);
        (!a.handset
            && b.handset
            && (a.y - b.y).abs() <= 3.0
            && (b.y - y / sy).abs() <= 9.
            && (0.65..=1.5).contains(&(b.h / a.h))
            && (2.1..=5.1).contains(&((b.x - a.x) / b.w))
            && (19.0..=73.0).contains(&(b.x - a.x)))
        .then_some(b)
    });
    let choice=pairs.next().ok_or("Не различаю камеру и трубку рядом с именем. Разверните окно «Телефона» и оставьте его на переднем плане.")?;
    if pairs.next().is_some() {
        return Err("В этой строке несколько пар значков. Уточните контакт.".into());
    }
    Ok((
        area.x + choice.x.round() as i32,
        area.y + choice.y.round() as i32,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_empty_or_wrong_buffer() {
        let r = Rect {
            x: -101,
            y: 0,
            width: 300,
            height: 140,
        };
        let mut im = Pixels {
            rgb: vec![],
            width: 300,
            height: 140,
        };
        assert!(detect(&im, &r, (-5, 77)).is_err());
        im.rgb = vec![0; 300 * 140 * 3];
        assert!(detect(&im, &r, (-5, 77)).is_err());
    }
    #[test]
    fn pair_not_an_isolated_blue_shape() {
        let r = Rect {
            x: -300,
            y: 50,
            width: 300,
            height: 140,
        };
        let mut im = Pixels {
            rgb: vec![0; 300 * 140 * 3],
            width: 300,
            height: 140,
        };
        let set = |im: &mut Pixels, x: usize, y: usize| {
            let a = (y * 300 + x) * 3;
            im.rgb[a..a + 3].copy_from_slice(&[0, 135, 255]);
        };
        for y in 0..12 {
            for x in 0..12 {
                if (x < 4 && y < 8) || (x >= 4 && y >= 8) || (x == 4 && y == 7) {
                    set(&mut im, 230 + x, 70 + y)
                }
            }
        }
        assert!(detect(&im, &r, (-170, 126)).is_err());
        for y in 0..12 {
            for x in 0..16 {
                set(&mut im, 190 + x, 70 + y)
            }
        }
        assert_eq!(detect(&im, &r, (-170, 126)).unwrap(), (-64, 126));
        assert!(detect(&im, &r, (-170, 93)).is_err());
    }
}
