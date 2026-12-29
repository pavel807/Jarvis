//! Entry points coordinate the model, native commands and integrations.
//! File selection belongs to a conversation, not to a particular dispatcher.
pub mod agent_loop;
pub mod batch;
#[cfg(not(target_os = "ios"))]
pub mod engine;
pub(crate) mod files;
#[cfg(target_os = "ios")]
pub mod mobile;
pub mod telegram;
