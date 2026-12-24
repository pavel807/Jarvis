//! Kill switch: Esc twice within 1 s stops everything. Pure logic + flag.
//!
//! Ported from `freefall/safety/killswitch.py`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Emergency stop triggered by pressing Esc twice quickly; can also be
/// triggered by a caller (Stop button / CLI).
pub struct KillSwitch {
    pub window_s: f64,
    last_esc: Mutex<Option<f64>>,
    stopped: AtomicBool,
    reason: Mutex<Option<String>>,
}

impl Default for KillSwitch {
    fn default() -> Self {
        Self::new()
    }
}

impl KillSwitch {
    pub fn new() -> Self {
        Self::with_window(1.0)
    }

    pub fn with_window(window_s: f64) -> Self {
        Self {
            window_s,
            last_esc: Mutex::new(None),
            stopped: AtomicBool::new(false),
            reason: Mutex::new(None),
        }
    }

    /// Feed an Esc key-down at time `t` (seconds). True if this triggers the
    /// stop.
    pub fn on_escape(&self, t: f64) -> bool {
        // Emergency-stop path must never panic on a poisoned mutex.
        let mut last = self.last_esc.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = *last {
            let dt = t - prev;
            if (0.0..=self.window_s).contains(&dt) {
                *last = None;
                drop(last);
                self.trigger("Esc pressed twice");
                return true;
            }
        }
        *last = Some(t);
        false
    }

    /// Stop for a reason; keeps the first reason.
    pub fn trigger(&self, reason: &str) {
        if !self.stopped.swap(true, Ordering::SeqCst) {
            *self.reason.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason.to_string());
        }
    }

    /// Backwards-compatible explicit stop.
    pub fn stop(&self) {
        self.trigger("Stopped");
    }

    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub fn reason(&self) -> Option<String> {
        self.reason
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Re-arm the switch.
    pub fn reset(&self) {
        self.stopped.store(false, Ordering::SeqCst);
        *self.reason.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.last_esc.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_escape_triggers() {
        let k = KillSwitch::new();
        assert!(!k.on_escape(1.0));
        assert!(!k.stopped());
        assert!(k.on_escape(1.4));
        assert!(k.stopped());
        assert_eq!(k.reason().as_deref(), Some("Esc pressed twice"));
        // After triggering, last Esc is reset; a fresh double-Esc trips the
        // handler again while the first reason is kept.
        assert!(!k.on_escape(2.0));
        assert!(k.on_escape(2.5));
        assert!(k.stopped());
        assert_eq!(k.reason().as_deref(), Some("Esc pressed twice"));
    }

    #[test]
    fn slow_escape_does_not_trigger() {
        let k = KillSwitch::new();
        assert!(!k.on_escape(0.0));
        assert!(!k.on_escape(1.2));
        assert!(!k.on_escape(5.0));
        assert!(k.on_escape(5.9));
        assert!(k.stopped());
    }

    #[test]
    fn trigger_keeps_first_reason() {
        let k = KillSwitch::new();
        k.trigger("first");
        k.trigger("second");
        assert_eq!(k.reason().as_deref(), Some("first"));
    }
}
