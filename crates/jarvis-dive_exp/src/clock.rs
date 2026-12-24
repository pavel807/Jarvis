//! Monotonic session clock and per-action timing marks.
//!
//! Ported from `freefall/clock.py`. Session timestamps are seconds since
//! session start on the monotonic clock; `wall` maps them to wall time.

use std::collections::BTreeMap;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// The six per-action clock names.
pub const CLOCKS: &[&str] = &[
    "observation",
    "transport",
    "inference",
    "dispatch",
    "app_response",
    "feedback",
];

/// Seconds since session start on the monotonic clock.
#[derive(Debug, Clone)]
pub struct SessionClock {
    t0_mono: Instant,
    t0_wall: f64,
}

impl Default for SessionClock {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionClock {
    pub fn new() -> Self {
        Self {
            t0_mono: Instant::now(),
            t0_wall: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0),
        }
    }

    /// Session seconds now.
    pub fn now(&self) -> f64 {
        self.t0_mono.elapsed().as_secs_f64()
    }

    /// Monotonic seconds since `Instant` → session seconds.
    pub fn from_instant(&self, mono: Instant) -> f64 {
        mono.saturating_duration_since(self.t0_mono).as_secs_f64()
    }

    /// Wall-clock unix seconds for a session time.
    pub fn wall(&self, t: f64) -> f64 {
        self.t0_wall + t
    }
}

/// Difference in milliseconds rounded to one decimal, or `None`.
pub fn ms(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(((b - a) * 1000.0 * 10.0).round() / 10.0),
        _ => None,
    }
}

/// Session-clock marks (seconds) for one command. Derived ms via [`clocks`].
#[derive(Debug, Clone, Default)]
pub struct ActionTiming {
    pub turn: i32,
    pub index: i32,
    pub command: String,
    pub frame_t: Option<f64>,
    pub request_t: Option<f64>,
    pub headers_t: Option<f64>,
    pub line_start_t: Option<f64>,
    pub line_done_t: Option<f64>,
    pub dispatched_t: Option<f64>,
    pub app_response_t: Option<f64>,
    pub feedback_t: Option<f64>,
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl ActionTiming {
    pub fn new(turn: i32, index: i32, command: impl Into<String>) -> Self {
        Self {
            turn,
            index,
            command: command.into(),
            ..Self::default()
        }
    }

    /// All derived durations in milliseconds.
    pub fn clocks(&self) -> BTreeMap<&'static str, Option<f64>> {
        let headers = self.headers_t.or(self.request_t);
        let mut out = BTreeMap::new();
        out.insert("observation", ms(self.frame_t, self.request_t));
        out.insert("transport", ms(self.request_t, self.headers_t));
        out.insert("inference", ms(headers, self.line_start_t));
        out.insert("dispatch", ms(self.line_done_t, self.dispatched_t));
        out.insert("app_response", ms(self.dispatched_t, self.app_response_t));
        out.insert("feedback", ms(self.app_response_t, self.feedback_t));
        out.insert("line", ms(self.line_start_t, self.line_done_t));
        out.insert("total", ms(self.frame_t, self.dispatched_t));
        out
    }

    /// One-line clock summary: `obs=12 net=45 ... ms`.
    pub fn format(&self) -> String {
        let c = self.clocks();
        let f = |name: &str, short: &str| {
            let v = c.get(name).copied().flatten();
            format!(
                "{short}={}",
                match v {
                    None => "-".to_string(),
                    Some(x) => format!("{x:.0}"),
                }
            )
        };
        format!(
            "{} {} {} {} {} {} {} {} ms",
            f("observation", "obs"),
            f("transport", "net"),
            f("inference", "inf"),
            f("line", "line"),
            f("dispatch", "disp"),
            f("app_response", "app"),
            f("feedback", "fb"),
            f("total", "total")
        )
    }

    /// JSON representation including derived clocks.
    pub fn to_value(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        map.insert("turn".into(), self.turn.into());
        map.insert("index".into(), self.index.into());
        map.insert("command".into(), self.command.clone().into());
        let mut opt = |key: &str, v: Option<f64>| {
            let val = match v {
                Some(x) => serde_json::Value::from(x),
                None => serde_json::Value::Null,
            };
            map.insert(key.into(), val);
        };
        opt("frame_t", self.frame_t);
        opt("request_t", self.request_t);
        opt("headers_t", self.headers_t);
        opt("line_start_t", self.line_start_t);
        opt("line_done_t", self.line_done_t);
        opt("dispatched_t", self.dispatched_t);
        opt("app_response_t", self.app_response_t);
        opt("feedback_t", self.feedback_t);
        map.insert(
            "extra".into(),
            serde_json::Value::Object(self.extra.clone()),
        );
        let clocks: serde_json::Map<String, serde_json::Value> = self
            .clocks()
            .into_iter()
            .map(|(k, v)| {
                (
                    k.to_string(),
                    v.map(serde_json::Value::from)
                        .unwrap_or(serde_json::Value::Null),
                )
            })
            .collect();
        map.insert("clocks".into(), serde_json::Value::Object(clocks));
        serde_json::Value::Object(map)
    }
}
