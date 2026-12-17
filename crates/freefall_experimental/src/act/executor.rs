//! Command executor: turns parsed line-commands into real OS events.
//!
//! `ShellSink` is a cross-platform implementation that shells out to the
//! platform's automation tools. This minimal stub provides the types and
//! trait surface that the `act` module and host code compile against.

use serde_json::Value;

use crate::types::{Command, Frame, OSEvent};

/// Re-export ExecResult from types.
pub use crate::types::ExecResult;

/// Trait the host implements to post OS events.
pub trait CommandSink: Send + Sync {
    /// Run one command. The frame is borrowed so the drive loop does not
    /// clone the JPEG payload for every command.
    fn execute(&mut self, cmd: &Command, frame: Option<&Frame>) -> ExecResult;
    fn release_all(&mut self) -> Vec<OSEvent>;
}

/// A no-op sink that logs commands but does nothing.
pub struct NopSink;

impl CommandSink for NopSink {
    fn execute(&mut self, _cmd: &Command, _frame: Option<&Frame>) -> ExecResult {
        ExecResult { ok: false, message: String::from("noop") }
    }
    fn release_all(&mut self) -> Vec<OSEvent> {
        Vec::new()
    }
}

/// Cross-platform sink that posts real OS events via shell tools.
/// (Behavior stubbed for compile; host provides native sink at runtime.)
pub struct ShellSink {
    held_keys: Vec<String>,
    held_mouse: Option<String>,
}

impl ShellSink {
    pub fn new() -> Self {
        Self { held_keys: Vec::new(), held_mouse: None }
    }
}

impl Default for ShellSink {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandSink for ShellSink {
    fn execute(&mut self, _cmd: &Command, _frame: Option<&Frame>) -> ExecResult {
        ExecResult { ok: false, message: String::from("stub execute") }
    }
    fn release_all(&mut self) -> Vec<OSEvent> {
        Vec::new()
    }
}
