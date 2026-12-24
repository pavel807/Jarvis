//! Исполнение действий: события, фокус, маппинг координат.

pub mod events;
pub mod executor;
pub mod focus;
pub mod mapping;
pub mod resolver;

pub use events::{HeldState, OSEvent};
pub use executor::ExecResult;
pub use resolver::{Found, NoopResolver, Resolver};
