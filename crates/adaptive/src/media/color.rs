// Quantize the image into coarse hue families. Rank each family by area
// and chroma so a black background doesn't bury a small, vivid subject.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Colors {
    pub main: u32,
    pub detail: u32,
}

pub fn extract(pixels: impl IntoIterator<Item = [u8; 4]>) -> Option<Colors> {
    let mut groups = [[0.0_f32; 4]; 25];
    for [r, g, b, a] in pixels {
        if a < 96 {
            continue;
        }
        let [r, g, b] = [r, g, b].map(|x| x as f32 / 255.0);
        let hi = r.max(g).max(b);
        let low = r.min(g).min(b);
        let d = hi - low;
        let hue = if d < 0.065 {
            0.0
        } else if hi == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if hi == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        let bin = if d < 0.065 {
            24
        } else {
            (hue * 4.0).round() as usize % 24
        };
        let w = if bin == 24 {
            0.005
        } else {
            d.sqrt() * (0.4 + hi)
        };
        let group = &mut groups[bin];
        for (sum, channel) in group.iter_mut().zip([r, g, b, 1.0]) {
            *sum += w * channel;
        }
    }
    let (index, &dominant) = groups
        .iter()
        .enumerate()
        .max_by(|a, b| a.1[3].total_cmp(&b.1[3]))?;
    if dominant[3] <= 0.0 {
        return None;
    }
    if index == 24 {
        return Some(Colors {
            main: 0xe9ebf1,
            detail: 0xa8b5c7,
        });
    }
    let main = lift(dominant);
    // Ignore neighbours in the hue wheel and tiny compression artifacts.
    let other = groups[..24]
        .iter()
        .enumerate()
        .filter(|(i, g)| {
            let d = index.abs_diff(*i);
            (3..=21).contains(&d) && g[3] > 0.045 * dominant[3]
        })
        .max_by(|a, b| a.1[3].total_cmp(&b.1[3]));
    let detail = other.map(|(_, g)| lift(*g)).unwrap_or_else(|| {
        // A single-color sleeve gets a lighter analogous second tone.
        let [r, g, b, _] = dominant;
        lift([
            0.60 * r + 0.40 * b,
            0.60 * g + 0.40 * r,
            0.60 * b + 0.40 * g,
            1.0,
        ])
    });
    Some(Colors { main, detail })
}

// Stable local fallback for a track without a sleeve. No web lookup.
pub fn from_track(title: &str, artist: Option<&str>) -> Colors {
    let seed = artist
        .unwrap_or_default()
        .bytes()
        .chain([0])
        .chain(title.bytes())
        .fold(0usize, |x, b| x.wrapping_mul(31).wrapping_add(b as usize));
    let choices = [
        (0x7ae6ff, 0xbfafff),
        (0xfda3c5, 0xffcb89),
        (0x7bf4cc, 0x93c5fc),
        (0xd9b7ff, 0xf9a8d4),
        (0xffbd91, 0xfda4af),
        (0xc5ed86, 0x6ee7d6),
        (0xf9d58f, 0x9be5ff),
        (0x9dbfff, 0xddb3ff),
    ];
    let (main, detail) = choices[seed % choices.len()];
    Colors { main, detail }
}

fn lift([r, g, b, _]: [f32; 4]) -> u32 {
    let scale = r.max(g).max(b).max(0.001);
    let [r, g, b] = [r, g, b].map(|v| v / scale);
    // Lift dark blues and reds to keep controls legible on a black panel.
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let white = ((0.64 - luma) / (1.001 - luma)).clamp(0.10, 0.84);
    let [r, g, b] = [r, g, b].map(|x| ((x * (1.0 - white) + white) * 250.0).round() as u32);
    (r << 16) | (g << 8) | b
}

#[cfg(test)]
mod tests {
    use super::*;
    fn accent(pixels: impl IntoIterator<Item = [u8; 4]>) -> Option<u32> {
        extract(pixels).map(|p| p.main)
    }
    #[test]
    fn two_distinct_hues_survive() {
        let input = std::iter::repeat_n([240, 12, 10, 255], 100)
            .chain(std::iter::repeat_n([12, 38, 245, 255], 60));
        let c = extract(input).unwrap();
        assert!(c.main >> 16 > (c.main & 255) + 60);
        assert!(c.detail & 255 > (c.detail >> 16) + 60);
        assert_eq!(from_track("Лето", Some("А")), from_track("Лето", Some("А")));
        assert_ne!(from_track("Лето", None), from_track("Ночь", None));
    }
    #[test]
    fn extracts_red_on_black_ignoring_transparency() {
        let c = accent(
            std::iter::repeat_n([0, 0, 0, 255], 80)
                .chain(std::iter::repeat_n([200, 15, 12, 255], 10))
                .chain(std::iter::repeat_n([0, 255, 0, 0], 500)),
        )
        .unwrap();
        assert!((c >> 16) > (c & 255) + 60);
        assert!(accent([[1, 2, 3, 0]]).is_none());
    }
    #[test]
    fn blue_and_grayscale_remain_visible() {
        let c = accent([[0, 0, 60, 255]]).unwrap();
        assert!((c & 255) > (c >> 16) + 60);
        assert!(c >> 16 > 95);
        let grey = accent([[0, 0, 0, 255]]).unwrap();
        assert!(grey & 255 > 130);
        assert!((grey >> 16).abs_diff(grey & 255) < 10);
    }
}
