//! Внешние интеграции и сетевой слой: веб-поиск, MCP, Telegram, погода,
//! сообщения, плагины Spark, права доступа, наблюдение и журнал.

pub use crate::foundation::applescript;
pub use crate::foundation::logging;
pub mod mcp;
pub mod messaging;
pub use crate::foundation::net_guard;
pub mod observe;
pub use crate::agent::permissions;
#[cfg(not(target_os = "ios"))]
pub mod plugins;
pub use crate::workflow::telegram;
pub mod telegram_api;
pub mod telegram_channels;
pub mod weather;
pub use crate::foundation::web;

pub mod request;

pub mod channel;
pub mod contact_cache;
pub mod message_request;
