//! Delivery boundary. The platform adapter is supplied by the GPUI host.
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
        ExecResult {
            ok: false,
            message: String::from("noop"),
        }
    }
    fn release_all(&mut self) -> Vec<OSEvent> {
        Vec::new()
    }
}

/// Commands are data. Only the typed desktop adapter can dispatch them.
/// No persistent key or mouse state is permitted by this sink.
pub struct DesktopSink<F>(pub F);
impl<F: FnMut(&Command) -> Result<String, String> + Send + Sync> CommandSink for DesktopSink<F> {
    fn execute(&mut self, cmd: &Command, _: Option<&Frame>) -> ExecResult {
        match (self.0)(cmd) {
            Ok(message) => ExecResult { ok: true, message },
            Err(message) => ExecResult { ok: false, message },
        }
    }
    fn release_all(&mut self) -> Vec<OSEvent> {
        Vec::new()
    }
}
