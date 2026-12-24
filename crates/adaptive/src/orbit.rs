//! Time-based motion independent of the display and of the audio callback.
use std::time::Instant;

#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    pub phase: f32,
    pub level: f32,
    pub pulse: f32,
    pub hold: f32,
    pub ignition: f32,
    pub scan: f32,
    pub compute: f32,
    pub voice: f32,
    pub sleep: f32,
    pub hover: f32,
    pub burst: f32,
    pub beat: f32,
    pub clock: f32,
}

#[derive(Default)]
pub struct Drive {
    last: Option<Instant>,
    phase: f32,
    level: f32,
    speed: f32,
    blends: [f32; 5],
    mode: u8,
    pulse_age: f32,
    beat: f32,
    clock: f32,
    started: bool,
    pressed: bool,
}
impl Drive {
    #[cfg(test)]
    pub fn sample(&mut self, now: Instant, input: f32, busy: bool, reduce: bool) -> Frame {
        self.animate(now, input, if busy { 2 } else { 0 }, false, false, reduce)
    }
    // Continuous mix of listening, analysis, speech, standby and pointer light.
    pub fn animate(
        &mut self,
        now: Instant,
        input: f32,
        mode: u8,
        hover: bool,
        pressed: bool,
        reduce: bool,
    ) -> Frame {
        let dt = self
            .last
            .replace(now)
            .map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32())
            .min(0.045);
        let target = if input.is_finite() {
            input.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let previous = self.level;
        let rate = if target > self.level { 19.0 } else { 7.5 };
        self.level += (target - self.level) * (1.0 - (-rate * dt).exp());
        if self.level < 0.001 {
            self.level = 0.0;
        }
        let wanted = [mode == 1, mode == 2, mode == 3, mode == 4, hover];
        for (v, on) in self.blends.iter_mut().zip(wanted) {
            let t = if on { 1. } else { 0. };
            *v += (t - *v) * if reduce { 1. } else { 1. - (-dt * 12.).exp() };
        }
        let [scan, compute, voice, sleep, hover] = self.blends;
        if !self.started || mode != self.mode || pressed && !self.pressed {
            self.pulse_age = 0.;
        }
        self.started = true;
        self.mode = mode;
        self.pressed = pressed;
        self.pulse_age = (self.pulse_age + dt * 1.6).min(1.);
        self.beat =
            (self.beat * (-dt * 5.8).exp()).max(((self.level - previous) * 4.).clamp(0., 1.));
        let desired =
            (0.32 + 0.65 * scan + 2.25 * compute + 0.85 * voice + hover * 0.8 + 1.6 * self.level)
                * (1. - 0.95 * sleep);
        self.speed += (desired - self.speed) * (1.0 - (-dt * 5.0).exp());
        if !reduce {
            self.clock = (self.clock + dt) % 120.;
            self.phase = (self.phase + dt * self.speed) % (std::f32::consts::TAU * 20.0);
        }
        Frame {
            phase: self.phase,
            level: self.level,
            pulse: if reduce {
                0.5
            } else {
                0.5 + 0.5 * (self.phase * 2.0).sin()
            },
            hold: 0.0,
            ignition: 0.,
            scan,
            compute,
            voice,
            sleep,
            hover,
            burst: if reduce { 1. } else { self.pulse_age },
            beat: if reduce { 0. } else { self.beat },
            clock: self.clock,
        }
    }
}
pub fn music_energy(bands: &[f32]) -> f32 {
    if bands.is_empty() {
        return 0.0;
    }
    let total = bands.iter().map(|x| x * x).sum::<f32>() / bands.len() as f32;
    (total.sqrt() * 1.25).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn transitions_keep_rotor_angle() {
        let mut d = Drive::default();
        let t = Instant::now();
        for n in 0..70 {
            d.sample(t + Duration::from_millis(n * 10), 0.7, false, false);
        }
        let before = d.sample(t + Duration::from_millis(700), 0.7, false, false);
        let after = d.sample(t + Duration::from_millis(700), 0.2, true, false);
        assert_eq!(before.phase, after.phase);
        let reduced = d.sample(t + Duration::from_secs(8), f32::NAN, false, true);
        assert_eq!(after.phase, reduced.phase);
        assert!(reduced.level.is_finite());
    }
    #[test]
    fn silence_has_no_music_drive() {
        assert_eq!(music_energy(&[0.0; 56]), 0.0);
        assert_eq!(music_energy(&[]), 0.0);
        assert!(music_energy(&[0.7; 56]) > 0.8);
    }
}

#[cfg(test)]
#[test]
fn mode_blend_preserves_phase_and_reduced_motion() {
    let mut d = Drive::default();
    let t = Instant::now();
    for i in 0..50 {
        d.animate(
            t + std::time::Duration::from_millis(i * 10),
            0.7,
            1,
            true,
            false,
            false,
        );
    }
    let f = d.animate(
        t + std::time::Duration::from_millis(500),
        0.5,
        2,
        false,
        false,
        false,
    );
    assert!(f.scan > 0.8 && f.compute > 0. && f.compute < 0.2 && f.hover > 0.75);
    let b = d.animate(
        t + std::time::Duration::from_secs(2),
        f32::NAN,
        4,
        false,
        false,
        true,
    );
    assert_eq!(f.phase, b.phase);
    assert_eq!(b.burst, 1.);
    assert_eq!(b.sleep, 1.);
}
