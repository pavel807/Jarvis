//! Sparse acoustic echo cancellation. Only samples delivered to the device are references.
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
const RATE: usize = 16000;
const WINDOW: usize = RATE / 50; // 20 ms
const DELAY: usize = RATE * 2 / 5; // 400 ms
const HISTORY: usize = RATE * 7 / 10; // extra space for queued microphone frames

#[derive(Default)]
struct Ring {
    pcm: VecDeque<f32>,
    rate: usize,
    phase: usize,
    sum: f32,
    count: u16,
    clock: u64,
    quiet: usize,
    updated: Option<Instant>,
}
#[derive(Clone)]
pub struct Playback {
    ring: Arc<Mutex<Ring>>,
    gap: Arc<AtomicBool>,
}
impl Default for Playback {
    fn default() -> Self {
        Self {
            ring: Arc::new(Mutex::new(Ring {
                pcm: VecDeque::from(vec![0.; HISTORY]),
                quiet: HISTORY,
                ..Ring::default()
            })),
            gap: Arc::default(),
        }
    }
}
impl Playback {
    /// Nonblocking output tap. A missed callback breaks continuity; never splice two unrelated blocks.
    pub fn push(&self, interleaved: &[f32], rate: usize, channels: usize) {
        let Ok(width) = u16::try_from(channels) else {
            return;
        };
        if width == 0 || !(8000..=384000).contains(&rate) {
            return;
        }
        let Ok(mut ring) = self.ring.try_lock() else {
            self.gap.store(true, Ordering::Release);
            return;
        };
        let r = &mut *ring;
        if self.gap.swap(false, Ordering::AcqRel) || r.rate != rate {
            r.pcm.iter_mut().for_each(|s| *s = 0.);
            r.quiet = HISTORY;
            r.phase = 0;
            r.sum = 0.;
            r.count = 0;
            r.rate = rate;
            r.clock = r.clock.saturating_add(2 * RATE as u64);
        }
        // Integrate device frames over each sample interval, carrying fractional phase across callbacks.
        for frame in interleaved.chunks_exact(channels) {
            r.sum += frame.iter().sum::<f32>() / f32::from(width);
            r.count = r.count.saturating_add(1);
            r.phase += RATE;
            if r.phase < rate {
                continue;
            }
            let sample = r.sum / f32::from(r.count);
            r.sum = 0.;
            r.count = 0;
            while r.phase >= rate {
                r.phase -= rate;
                r.pcm.pop_front();
                r.pcm.push_back(sample);
                r.clock = r.clock.saturating_add(1);
                r.quiet = if sample.abs() > 0.0001 {
                    0
                } else {
                    r.quiet.saturating_add(1)
                };
            }
        }
        r.updated = Some(Instant::now());
    }
    pub fn filter(&self) -> EchoFilter {
        EchoFilter {
            playback: self.clone(),
            snapshot: Vec::with_capacity(HISTORY),
            raw: VecDeque::with_capacity(WINDOW),
            window: Vec::with_capacity(WINDOW),
            next: None,
            pending: None,
        }
    }
}

pub struct EchoFilter {
    playback: Playback,
    snapshot: Vec<f32>,
    raw: VecDeque<f32>,
    window: Vec<f32>,
    next: Option<u64>,
    pending: Option<(u64, f32)>,
}
#[derive(Default, Clone, Copy)]
struct Match {
    start: usize,
    score: f32,
    gain: f32,
}

// Score is squared normalized correlation, independent of speaker volume and polarity.
fn fit(input: &[f32], reference: &[f32], start: usize, stride: usize) -> Match {
    let Some(samples) = reference.get(start..).and_then(|x| x.get(..input.len())) else {
        return Match::default();
    };
    let (mut xy, mut xx, mut yy) = (0., 0., 0.);
    for (&x, &y) in samples.iter().zip(input).step_by(stride) {
        xy += x * y;
        xx += x * x;
        yy += y * y;
    }
    if xx < 1e-6 || yy < 1e-7 || xy.abs() > 4. * xx {
        return Match::default();
    }
    Match {
        start,
        score: xy * xy / (xx * yy),
        gain: xy / xx,
    }
}
fn best(input: &[f32], reference: &[f32], low: usize, high: usize) -> Match {
    let mut peak = Match::default();
    for start in low..=high {
        let m = fit(input, reference, start, 4);
        if m.score > peak.score {
            peak = m;
        }
    }
    if peak.score == 0. {
        return peak;
    }
    fit(input, reference, peak.start, 1)
}
fn subtract(input: &mut [f32], reference: &[f32], m: Match) {
    if let Some(samples) = reference.get(m.start..) {
        for (s, x) in input.iter_mut().zip(samples) {
            *s -= m.gain * x;
        }
    }
}
fn energy(x: &[f32]) -> f32 {
    x.iter().map(|v| v * v).sum()
}
impl EchoFilter {
    /// Input and output: mono 16 kHz. Keep a separate alignment for each microphone stream.
    pub fn process(&mut self, mic: &mut [f32]) {
        if mic.is_empty() {
            return;
        }
        let clock = {
            let Ok(r) = self.playback.ring.lock() else {
                return;
            };
            if r.quiet >= DELAY + WINDOW + mic.len().min(HISTORY)
                || r.updated
                    .is_none_or(|t| t.elapsed() > Duration::from_millis(500))
            {
                self.next = None;
                self.pending = None;
                self.raw.clear();
                return;
            }
            self.snapshot.clear();
            let (a, b) = r.pcm.as_slices();
            self.snapshot.extend_from_slice(a);
            self.snapshot.extend_from_slice(b);
            r.clock
        };
        let base = clock.saturating_sub(HISTORY as u64);
        // Older samples cannot be aligned reliably with this snapshot.
        let skip = mic.len().saturating_sub(HISTORY - DELAY - WINDOW);
        let Some(mic) = mic.get_mut(skip..) else {
            return;
        };
        let mut end = HISTORY - mic.len();
        for frame in mic.chunks_mut(WINDOW) {
            end = end.saturating_add(frame.len());
            for &s in frame.iter() {
                if self.raw.len() == WINDOW {
                    self.raw.pop_front();
                }
                self.raw.push_back(s);
            }
            let Some(high) = end.checked_sub(self.raw.len()) else {
                continue;
            };
            let low = high.saturating_sub(DELAY);
            let predicted = self
                .next
                .and_then(|n| n.checked_sub(base))
                .and_then(|n| usize::try_from(n).ok())
                .and_then(|n| n.checked_sub(self.raw.len() - frame.len()))
                .filter(|&n| (low..=high).contains(&n));
            self.next = predicted.map(|n| base.saturating_add((n + self.raw.len()) as u64));
            let tentative = self.pending.take();
            if self.raw.len() < 128 || energy(frame) < 1e-6 {
                continue;
            }
            self.window.clear();
            self.window.extend(&self.raw);
            let y = &mut self.window;
            let x = &self.snapshot;
            let mut direct = predicted
                .map(|n| best(y, x, n.saturating_sub(2), high.min(n + 2)))
                .unwrap_or_default();
            // Reacquire across 400 ms only when the tracked path no longer explains the input.
            if direct.score < 0.32 {
                let found = best(y, x, low, high);
                // A sustained vowel can match a pitch period in unrelated speech.
                // Confirm a new delay and polarity on the following frame before using it.
                if found.score > 0.44 {
                    let at = base.saturating_add(found.start as u64);
                    let aligned = tentative.is_some_and(|(expected, gain)| {
                        expected.abs_diff(at.saturating_add((y.len() - frame.len()) as u64)) <= 2
                            && (0.4..2.5).contains(&(found.gain / gain))
                    });
                    if aligned || found.score > 0.96 {
                        direct = found;
                        self.next = Some(at.saturating_add(y.len() as u64));
                    } else {
                        self.pending = Some((at.saturating_add(y.len() as u64), found.gain));
                    }
                }
            }
            if direct.score < 0.12 {
                continue;
            }
            if direct.score >= 0.60 {
                self.next = Some(base.saturating_add((direct.start + y.len()) as u64));
            }
            let before = energy(y);
            subtract(y, x, direct);
            // Fit two early reflections only on echo-dominated frames. Independent speech must not train taps.
            if direct.score > 0.52 {
                for _ in 0..2 {
                    if energy(y) < before * 0.005 {
                        break;
                    }
                    let reflected = best(
                        y,
                        x,
                        direct.start.saturating_sub(480),
                        high.min(direct.start + 12),
                    );
                    if reflected.score < 0.26 {
                        break;
                    }
                    subtract(y, x, reflected);
                }
            }
            let residual = energy(y);
            if let Some(clean) = y.get(y.len() - frame.len()..) {
                if energy(clean) > energy(frame) {
                    continue;
                }
                if residual < before * 0.055 && energy(clean) < energy(frame) * 0.10 {
                    frame.fill(0.);
                } else {
                    frame.copy_from_slice(clean);
                }
            }
        }
    }
}
