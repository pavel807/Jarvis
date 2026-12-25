//! Планировщик (brain): цикл, промпт, стриминг.
//!
//! За один ход: берёт новейший кадр, строит контекст, стримит модель,
//! парсит каждую завершённую строку и кладёт в очередь диспетчера, пока
//! модель продолжает писать. Один диспетчер выполняет safety -> executor
//! по порядку.

pub mod drive;
pub mod loop_;
pub mod prompt;
pub mod stream_guard;

pub use drive::Drive;
pub use drive::DriveResult;
pub use loop_::Brain;
pub use prompt::build_context;
