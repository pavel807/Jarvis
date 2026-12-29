use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Exact response of three identical first-order filters in series.
/// A target change preserves position, velocity and acceleration. All three
/// states stay between the endpoints, even through repeated reversals.
#[derive(Clone, Copy, Default)]
struct Response {
    first: f32,
    second: f32,
    value: f32,
}

impl Response {
    fn step(&mut self, goal: bool, seconds: f32, rate: f32, reduce: bool) -> bool {
        let target = if goal { 1.0 } else { 0.0 };
        let a = self.first - target;
        let b = self.second - target;
        let c = self.value - target;
        if reduce || a.abs().max(b.abs()).max(c.abs()) < 0.00015 {
            self.first = target;
            self.second = target;
            self.value = target;
            return false;
        }
        // Never repay a long pause (e.g. display wake) in one frame.
        let q = rate * seconds.clamp(0.0, 0.025);
        let decay = (-q).exp();
        self.first = target + decay * a;
        self.second = target + decay * (b + q * a);
        self.value = (target + decay * (c + q * (b + 0.5 * q * a))).clamp(0.0, 1.0);
        true
    }
}

pub fn smoothstep(start: f32, end: f32, value: f32) -> f32 {
    let x = ((value - start) / (end - start)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[derive(Default)]
pub struct Panel {
    response: Response,
    last: Option<Instant>,
    open: bool,
    outside_since: Option<Instant>,
}

impl Panel {
    pub fn open(&self) -> bool {
        self.open
    }

    /// The grace period only applies to exit. Entering the compact island
    /// should start the transition on the first frame.
    pub fn pointer(&mut self, inside: bool, now: Instant) -> bool {
        if inside {
            self.outside_since = None;
        } else if self.open {
            let since = *self.outside_since.get_or_insert(now);
            if now.duration_since(since) < Duration::from_millis(90) {
                return false;
            }
        }
        if self.open == inside {
            return false;
        }
        self.open = inside;
        self.last.get_or_insert(now);
        true
    }

    pub fn frame(&mut self, now: Instant, reduce: bool) -> Frame {
        let dt = self
            .last
            .map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        let moving = self.response.step(self.open, dt.min(0.020), 16.8, reduce);
        self.last = moving.then_some(now);
        let p = self.response.value;
        Frame {
            p,
            moving,
            compact: 1.0 - smoothstep(0.12, 0.66, p),
            content: smoothstep(0.13, 0.78, p),
        }
    }
}

pub struct Frame {
    pub p: f32,
    pub moving: bool,
    pub compact: f32,
    pub content: f32,
}

#[derive(Default)]
struct ButtonMotion {
    hover: Response,
    press: Response,
    over: bool,
    held: bool,
    pulse: bool,
}

#[derive(Default)]
pub struct Buttons {
    states: HashMap<&'static str, ButtonMotion>,
    last: Option<Instant>,
}

impl Buttons {
    pub fn hover(&mut self, id: &'static str, over: bool) {
        let state = self.states.entry(id).or_default();
        state.over = over;
        if !over {
            state.held = false;
        }
    }

    pub fn press(&mut self, id: &'static str, held: bool) {
        let state = self.states.entry(id).or_default();
        state.held = held;
        // A click can start and finish between two display updates.
        state.pulse |= held;
    }

    pub fn release_all(&mut self) {
        for state in self.states.values_mut() {
            state.over = false;
            state.held = false;
            state.pulse = false;
        }
    }

    pub fn values(&self, id: &'static str) -> (f32, f32) {
        self.states
            .get(id)
            .map_or((0.0, 0.0), |state| (state.hover.value, state.press.value))
    }

    pub fn frame(&mut self, now: Instant, reduce: bool) -> bool {
        let dt = self
            .last
            .map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        let mut moving = false;
        self.states.retain(|_, state| {
            let hovering = state.hover.step(state.over, dt, 47.0, reduce);
            let held = state.held || (state.pulse && !reduce);
            let pressing = state.press.step(held, dt, 66.0, reduce);
            if state.press.value >= 0.5 || reduce {
                state.pulse = false;
            }
            moving |= hovering || pressing;
            state.over || held || hovering || pressing
        });
        self.last = moving.then_some(now);
        moving
    }
}

/// Holds the outgoing content across layout changes. The clock belongs to
/// the data change so remounting a view never restarts the fade.
pub struct Crossfade<T> {
    current: T,
    previous: Option<T>,
    mix: f32,
    elapsed: f32,
    last: Instant,
}

impl<T> Crossfade<T> {
    pub fn new(current: T) -> Self {
        Self {
            current,
            previous: None,
            mix: 1.0,
            elapsed: 0.0,
            last: Instant::now(),
        }
    }

    pub fn layers<'a, U>(&'a self, project: impl Fn(&'a T) -> U) -> (Option<U>, U, f32) {
        (
            self.previous.as_ref().map(&project),
            project(&self.current),
            self.mix,
        )
    }

    pub fn edit(&mut self, change: impl FnOnce(&mut T))
    where
        T: Copy + PartialEq,
    {
        let mut next = self.current;
        change(&mut next);
        if next != self.current {
            self.replace(next);
        }
    }

    pub fn replace(&mut self, next: T) {
        let old = std::mem::replace(&mut self.current, next);
        if self.previous.is_none() || self.mix >= 0.5 {
            self.previous = Some(old);
        }
        self.mix = 0.0;
        self.elapsed = 0.0;
        self.last = Instant::now();
    }

    pub fn frame(&mut self, now: Instant, reduce: bool) -> bool {
        if self.previous.is_none() {
            return false;
        }
        self.elapsed += now.duration_since(self.last).as_secs_f32().min(0.025);
        self.last = now;
        self.mix = if reduce {
            1.0
        } else {
            smoothstep(0.0, 0.19, self.elapsed)
        };
        if self.mix == 1.0 {
            self.previous = None;
        }
        self.previous.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(t: u64) -> Duration {
        Duration::from_millis(t)
    }

    #[test]
    fn same_curve_at_sixty_and_pro_motion() {
        let start = Instant::now();
        let simulate = |hz: u32| {
            let mut panel = Panel::default();
            assert!(panel.pointer(true, start));
            let mut prev = 0.0;
            let mut samples = Vec::new();
            for frame in 0..=hz {
                let t = Duration::from_secs_f64(frame as f64 / hz as f64);
                let f = panel.frame(start + t, false);
                assert!(f.p >= prev && f.p <= 1.0);
                assert!(f.p - prev < 5.5 / hz as f32);
                assert!(f.compact + f.content > 0.65);
                if frame % (hz / 60) == 0 {
                    samples.push(f.p);
                }
                prev = f.p;
            }
            assert_eq!(prev, 1.0);
            assert!(!panel.frame(start + ms(1001), false).moving);
            samples
        };
        let sixty = simulate(60);
        let fast = simulate(120);
        for (a, b) in sixty.iter().zip(fast) {
            assert!((a - b).abs() < 0.0002);
        }
        assert!((0.87..0.89).contains(&sixty[18]));
    }

    #[test]
    fn leaving_then_reentering_reverses_without_reset() {
        let mut panel = Panel::default();
        let t = Instant::now();
        assert!(panel.pointer(true, t));
        for n in 1..=50 {
            panel.frame(t + ms(n * 16), false);
        }
        assert!(!panel.pointer(false, t + ms(801)));
        assert!(!panel.pointer(true, t + ms(860)));
        assert!(panel.open());
        assert!(!panel.pointer(false, t + ms(890)));
        assert!(panel.pointer(false, t + ms(980)));
        let mut prev = 1.0;
        for i in 1..=7 {
            let f = panel.frame(t + ms(980 + i * 16), false);
            assert!(f.p < prev && f.p > 0.0);
            prev = f.p;
        }
        let reenter = t + ms(1092);
        assert!(panel.pointer(true, reenter));
        let p = panel.frame(reenter, false).p;
        assert!((p - prev).abs() < 0.00001);
        // Initial velocity still points inwards before easing back out.
        assert!(panel.frame(reenter + ms(1), false).p < p);
        for i in 1..=90 {
            let f = panel.frame(reenter + ms(i * 10), false);
            assert!((0.0..=1.0).contains(&f.p));
            assert!((f.p - prev).abs() < 0.056);
            prev = f.p;
        }
        assert_eq!(prev, 1.0);
    }

    #[test]
    fn long_stalls_never_skip_the_transition() {
        let t = Instant::now();
        let mut panel = Panel::default();
        panel.pointer(true, t);
        let f = panel.frame(t + ms(850), false);
        assert!(f.moving && f.p > 0.0 && f.p < 0.02);
        let f = panel.frame(t + ms(870), true);
        assert!(!f.moving && f.p == 1.0);
        panel.pointer(false, t + ms(900));
        panel.pointer(false, t + ms(990));
        let f = panel.frame(t + ms(990), true);
        assert!(!f.moving && f.p == 0.0);
    }

    #[test]
    fn rapid_retargets_stay_bounded_at_irregular_frame_intervals() {
        let mut response = Response::default();
        let mut elapsed = 0;
        for n in 0..1250 {
            let dt = [0.008, 0.017, 0.013, 0.005, 0.042, 0.009][n % 6];
            let prev = response.value;
            response.step((elapsed / 87) % 2 == 0, dt, 20.0, false);
            assert!((0.0..=1.0).contains(&response.value));
            assert!((response.value - prev).abs() < 5.5 * dt.min(0.025));
            elapsed += (dt * 1000.0) as i32;
        }
        for _ in 0..75 {
            response.step(false, 0.016, 20.0, false);
        }
        assert_eq!(response.value, 0.0);
    }

    #[test]
    fn short_click_is_visible_and_does_not_stick() {
        let mut buttons = Buttons::default();
        let now = Instant::now();
        buttons.hover("play", true);
        buttons.press("play", true);
        buttons.press("play", false);
        let mut peak = 0.0_f32;
        for i in 0..80 {
            buttons.frame(now + ms(8 * i), false);
            peak = peak.max(buttons.values("play").1);
        }
        assert!((0.50..0.95).contains(&peak));
        assert_eq!(buttons.values("play"), (1.0, 0.0));
        buttons.release_all();
        for i in 80..160 {
            buttons.frame(now + ms(8 * i), false);
        }
        assert_eq!(buttons.values("play"), (0.0, 0.0));
        assert!(buttons.states.is_empty());
    }

    #[test]
    fn fade_finishes_and_drops_old_content() {
        let mut mix = Crossfade::new("one");
        mix.replace("two");
        let start = mix.last;
        assert_eq!(mix.previous, Some("one"));
        for i in 1..=5 {
            mix.frame(start + ms(i * 19), false);
        }
        assert!((mix.mix - 0.5).abs() < 0.001);
        for i in 6..=11 {
            mix.frame(start + ms(i * 19), false);
        }
        assert_eq!(mix.previous, None);
        assert_eq!(mix.mix, 1.0);
        mix.replace("three");
        assert!(!mix.frame(Instant::now(), true));
        assert_eq!(mix.current, "three");
    }
}
