use island_macos::{AudioCapture, FFT_SIZE};
/// Number of log-spaced frequency bands rendered in the live spectrum view.
pub const BANDS: usize = 56;

const ZERO_BANDS: [f32; BANDS] = [0.0; BANDS];

pub struct Spectrum {
    pub bands: [f32; BANDS],
    capture: Option<AudioCapture>,
}

impl Spectrum {
    pub fn start(processes: &[u32], muted: bool) -> Self {
        Self {
            capture: AudioCapture::start(processes, muted),
            bands: ZERO_BANDS,
        }
    }

    pub fn active(&self) -> bool {
        self.capture.is_some()
    }

    pub fn update(&mut self) -> bool {
        let Some(capture) = self.capture.as_ref() else {
            return false;
        };
        let mut next = ZERO_BANDS;
        if let Some((frame, pos)) = capture.take()
            && frame.iter().any(|v| v.abs() > 0.000001)
        {
            analyze(&frame, pos, capture.sample_rate(), &mut next);
        }
        let mut changed = false;
        for (level, input) in self.bands.iter_mut().zip(next) {
            let new = input.max(*level * 0.81);
            let new = if new < 0.002 { 0.0 } else { new };
            if (new - *level).abs() > 0.001 {
                *level = new;
                changed = true;
            }
        }
        changed
    }
}

/// Interpolate the latest FFT at presentation time. Fast attack preserves
/// beats, and the longer release avoids flicker between audio callbacks.
pub struct Meter {
    pub levels: [f32; BANDS],
    last: Option<std::time::Instant>,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            levels: ZERO_BANDS,
            last: None,
        }
    }
}

impl Meter {
    pub fn frame(&mut self, now: std::time::Instant, target: &[f32; BANDS], reduce: bool) -> bool {
        let dt = self
            .last
            .map_or(0.0, |t| now.duration_since(t).as_secs_f32())
            .min(0.025);
        let rise = 1.0 - (-dt / 0.031).exp();
        let fall = 1.0 - (-dt / 0.055).exp();
        let mut moving = false;
        for (level, &goal) in self.levels.iter_mut().zip(target) {
            let diff = goal - *level;
            if reduce || diff.abs() < 0.003 {
                *level = goal;
            } else {
                *level += diff * if diff > 0.0 { rise } else { fall };
                moving = true;
            }
        }
        self.last = moving.then_some(now);
        moving
    }
}

/// Computes a log-spaced magnitude spectrum (0..1 per band) from the most
/// recent mono samples. Real Cooley-Tukey FFT with a Hann window.
fn analyze(ring: &[f32; FFT_SIZE], write_pos: usize, sample_rate: f64, out: &mut [f32; BANDS]) {
    let mut re = [0.0f32; FFT_SIZE];
    let mut im = [0.0f32; FFT_SIZE];

    static HANN: std::sync::LazyLock<[f32; FFT_SIZE]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|i| {
            let phase = std::f32::consts::TAU * i as f32 / (FFT_SIZE as f32 - 1.0);
            0.5 - 0.5 * phase.cos()
        })
    });
    let window = &*HANN;
    for i in 0..FFT_SIZE {
        re[i] = ring[(write_pos + i) % FFT_SIZE] * window[i];
    }

    // Bit-reversal permutation.
    let mut j = 0usize;
    for i in 1..FFT_SIZE {
        let mut bit = FFT_SIZE >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    // Iterative radix-2 FFT.
    let mut len = 2usize;
    while len <= FFT_SIZE {
        let angle = -2.0 * std::f64::consts::PI / len as f64;
        let wlen_re = angle.cos() as f32;
        let wlen_im = angle.sin() as f32;
        let mut i = 0usize;
        while i < FFT_SIZE {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            let half = len >> 1;
            for k in 0..half {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + half] * w_re - im[i + k + half] * w_im;
                let v_im = re[i + k + half] * w_im + im[i + k + half] * w_re;
                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + half] = u_re - v_re;
                im[i + k + half] = u_im - v_im;

                let next_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
            }
            i += len;
        }
        len <<= 1;
    }

    // Normalize against the Hann window's coherent gain (0.5) so a full-scale
    // sine peaks at 1.0.
    let norm = 2.0 / (FFT_SIZE as f32 * 0.5);
    let f_min = 40.0_f64;
    let f_max = 14_000.0_f64.min(sample_rate * 0.45);

    for (band, level_out) in out.iter_mut().enumerate() {
        let t0 = band as f64 / BANDS as f64;
        let t1 = (band + 1) as f64 / BANDS as f64;
        let f0 = f_min * (f_max / f_min).powf(t0);
        let f1 = f_min * (f_max / f_min).powf(t1);
        let bin0 = ((f0 * FFT_SIZE as f64 / sample_rate).floor() as usize).max(1);
        let bin1 = ((f1 * FFT_SIZE as f64 / sample_rate).ceil() as usize)
            .max(bin0 + 1)
            .min(FFT_SIZE / 2);

        let mut peak = 0.0f32;
        for bin in bin0..bin1 {
            let mag = (re[bin] * re[bin] + im[bin] * im[bin]).sqrt() * norm;
            if mag > peak {
                peak = mag;
            }
        }

        let db = 20.0 * (peak + 1e-7).log10();
        let level = ((db + 66.0) / 58.0).clamp(0.0, 1.0);
        *level_out = level;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn silence_and_real_tones() {
        let mut bands = ZERO_BANDS;
        analyze(&[0.0; FFT_SIZE], 0, 48000.0, &mut bands);
        assert_eq!(bands, ZERO_BANDS);
        let peak = |freq: f32| {
            let frame =
                std::array::from_fn(|i| (std::f32::consts::TAU * i as f32 * freq / 48000.0).sin());
            let mut out = ZERO_BANDS;
            analyze(&frame, 0, 48000.0, &mut out);
            assert!(out.iter().all(|v| (0.0..=1.0).contains(v)));
            let (index, value) = out
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            assert!(*value > 0.95);
            index
        };
        assert!(peak(187.5) + 10 < peak(3000.0));
    }
}

#[cfg(test)]
mod meter_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn peaks_are_interpolated_and_silence_settles() {
        let mut meter = Meter::default();
        let t = Instant::now();
        let mut input = ZERO_BANDS;
        input[12] = 1.0;
        for i in 0..=10 {
            let old = meter.levels[12];
            meter.frame(t + Duration::from_millis(10 * i), &input, false);
            let level = meter.levels[12];
            assert!(level >= old && level - old < 0.28);
            assert_eq!(meter.levels[13], 0.0);
        }
        assert!(meter.levels[12] > 0.95);
        for i in 11..=50 {
            let old = meter.levels[12];
            meter.frame(t + Duration::from_millis(10 * i), &ZERO_BANDS, false);
            assert!(meter.levels[12] <= old);
        }
        assert_eq!(meter.levels, ZERO_BANDS);
        assert!(!meter.frame(t + Duration::from_millis(510), &input, true));
        assert_eq!(meter.levels, input);
    }
}
