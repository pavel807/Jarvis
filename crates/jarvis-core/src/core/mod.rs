//! Ядро ассистента: роутер, текст, память, факты, контакты и выбор.
//!
//! Модули этой группы не зависят от движка и интерфейса: они дают чистые
//! функции и типы, которыми пользуются исполнитель команд, инструменты и
//! интеграции.

pub use crate::net::channel;
pub use crate::store::choice;
pub(crate) mod clock;
pub use crate::foundation::contacts;
pub use crate::net::contact_cache;
pub mod facts;
pub mod learned;
pub use crate::net::message_request;
pub use crate::store::memory;
pub mod router;
pub use crate::foundation::text;

pub use crate::workflow::batch;
pub mod pc;
pub use crate::agent::pc_intent;
pub use crate::foundation::phrases;
