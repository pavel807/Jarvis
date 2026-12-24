#[derive(Default, Debug, Clone, Copy)]
pub struct Playback {
    pub playing: bool,
    pub elapsed: f64,
    pub duration: f64,
    rate: f64,
}

impl Playback {
    pub fn from_session(
        playing: Option<bool>,
        rate: Option<f64>,
        elapsed: Option<f64>,
        duration: Option<f64>,
    ) -> Self {
        let rate = rate.filter(|v| v.is_finite() && *v > 0.0);
        let mut current = Self {
            playing: playing.unwrap_or(rate.is_some()),
            rate: rate.unwrap_or(1.0),
            elapsed: elapsed
                .filter(|v| v.is_finite())
                .unwrap_or_default()
                .max(0.0),
            duration: duration
                .filter(|v| v.is_finite())
                .unwrap_or_default()
                .max(0.0),
        };
        current.elapsed = current.position(0.0);
        current
    }

    pub fn position(&self, age: f64) -> f64 {
        let pos = self.elapsed
            + if self.playing {
                age.max(0.0) * self.rate
            } else {
                0.0
            };
        if self.duration > 0.0 {
            pos.min(self.duration)
        } else {
            pos
        }
    }

    pub fn fraction(&self, age: f64) -> f32 {
        if self.duration > 0.0 {
            (self.position(age) / self.duration) as f32
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pause_beats_old_rate_and_time_is_clamped() {
        let paused = Playback::from_session(Some(false), Some(1.0), Some(25.0), Some(100.0));
        assert_eq!(paused.position(10.0), 25.0);
        assert_eq!(paused.fraction(10.0), 0.25);
        let live = Playback::from_session(None, Some(1.5), Some(5.0), Some(10.0));
        assert_eq!(live.position(2.0), 8.0);
        assert_eq!(live.fraction(22.0), 1.0);
    }
    #[test]
    fn stream_and_bad_data_never_produce_nan() {
        let live = Playback::from_session(Some(true), None, Some(f64::NAN), Some(f64::INFINITY));
        assert_eq!(live.position(3.0), 3.0);
        assert_eq!(live.fraction(2.0), 0.0);
        assert!(!Playback::from_session(None, Some(0.0), None, None).playing);
    }
}

use std::time::{Duration, Instant};

#[derive(Default)]
pub struct SleepTimer {
    deadline: Option<(Instant, String)>,
}

impl SleepTimer {
    pub fn set(&mut self, now: Instant, minutes: u32, source: Option<&str>) {
        self.deadline = source.filter(|_| minutes > 0).map(|id| {
            (
                now + Duration::from_secs(u64::from(minutes) * 60),
                id.to_owned(),
            )
        });
    }
    pub fn remaining(&self, now: Instant) -> Option<u64> {
        self.deadline
            .as_ref()
            .map(|(t, _)| t.saturating_duration_since(now).as_secs_f64().ceil() as u64)
    }
    pub fn cancel_if_changed(&mut self, source: Option<&str>) -> bool {
        if self
            .deadline
            .as_ref()
            .is_some_and(|(_, id)| Some(id.as_str()) != source)
        {
            self.deadline = None;
            return true;
        }
        false
    }
    pub fn fire(&mut self, now: Instant, playing: bool) -> bool {
        if self.remaining(now) != Some(0) {
            return false;
        }
        self.deadline = None;
        playing
    }
}

pub fn shifted(position: f64, delta: f64, duration: f64) -> Option<f64> {
    (position.is_finite() && delta.is_finite() && duration.is_finite() && duration > 0.0)
        .then(|| (position + delta).clamp(0.0, duration))
}

#[cfg(test)]
mod controls_tests {
    use super::*;
    #[test]
    fn timer_pauses_only_once_and_never_resumes() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();
        for playing in [true, false] {
            timer.set(start, 15, Some("player"));
            assert_eq!(timer.remaining(start), Some(900));
            assert!(!timer.fire(start + Duration::from_secs(899), playing));
            let end = start + Duration::from_secs(900);
            assert_eq!(timer.fire(end, playing), playing);
            assert!(!timer.fire(end, true));
        }
    }
    #[test]
    fn switching_sources_or_cancelling_disarms_timer() {
        let t = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(t, 30, Some("p1"));
        assert!(!timer.cancel_if_changed(Some("p1")));
        assert!(timer.cancel_if_changed(Some("p2")));
        assert_eq!(timer.remaining(t), None);
        timer.set(t, 60, Some("p1"));
        timer.set(t, 0, None);
        assert!(!timer.fire(t + Duration::from_secs(3601), true));
    }
    #[test]
    fn short_jumps_stay_in_track() {
        assert_eq!(shifted(4.0, -10.0, 80.0), Some(0.0));
        assert_eq!(shifted(75.0, 10.0, 80.0), Some(80.0));
        assert_eq!(shifted(4.0, 10.0, 0.0), None);
        assert_eq!(shifted(f64::NAN, 10.0, 90.0), None);
    }
}
