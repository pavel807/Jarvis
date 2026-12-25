//! Ядро ассистента: роутер, текст, память, факты, контакты и выбор.
//!
//! Модули этой группы не зависят от движка и интерфейса: они дают чистые
//! функции и типы, которыми пользуются исполнитель команд, инструменты и
//! интеграции.

pub mod channel;
pub mod choice;
pub mod contact_cache;
pub mod contacts;
pub mod facts;
pub mod learned;
pub mod memory;
pub mod message_request;
pub mod router;
pub mod text;

pub mod batch;
pub mod phrases;
