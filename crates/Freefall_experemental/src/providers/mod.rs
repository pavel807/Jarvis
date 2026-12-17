//! Model providers.
//!
//! The `freefall` crate does **not** depend on `jarvis-core` (circular
//! dependency). Instead [`ModelProvider`] is a trait implemented by
//! `jarvis-core::freefall_agent::JarvisLlmProvider` on top of the local LLM
//! engine (burn / uzu / api). No URLs, Ollama or external providers.
//!
//! [`FakeProvider`] scripts replies for tests and offline demos.

use crate::types::{Frame, Message};

pub mod fake;

pub use fake::{FakeProvider, DEFAULT_SCRIPT};

/// A model provider: streaming interface over the local LLM.
pub trait ModelProvider: Send + Sync {
    /// Model name (for logs / UI).
    fn name(&self) -> &str;

    /// Stream a reply: system prompt + history + optional frame, returning
    /// the full reply text.
    fn stream(
        &self,
        system: &str,
        history: &[Message],
        frame: Option<&Frame>,
        ) -> String;
}

/// An "unreadable" assistant message when a reply could not be parsed.
pub fn unreadable_reply() -> Message {
    Message {
        role: crate::types::Role::Assistant,
        content: "[unreadable]".into(),
    }
}

/// Provider that always returns an empty reply (used when no model is
/// configured in a pure-logic test).
pub struct NullProvider;

impl ModelProvider for NullProvider {
    fn name(&self) -> &str {
        "null"
    }

    fn stream(&self, _system: &str, _history: &[Message], _frame: Option<&Frame>) -> String {
        String::new()
    }
}
