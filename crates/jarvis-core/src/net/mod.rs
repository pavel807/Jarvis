//! Внешние интеграции и сетевой слой: веб-поиск, MCP, Telegram, погода,
//! сообщения, плагины Spark, права доступа, наблюдение и журнал.

pub mod applescript;
pub mod logging;
pub mod mcp;
pub mod messaging;
pub mod net_guard;
pub mod observe;
pub mod permissions;
#[cfg(not(target_os = "ios"))]
pub mod plugins;
pub mod telegram;
pub mod telegram_api;
pub mod telegram_channels;
pub mod weather;
pub mod web;
