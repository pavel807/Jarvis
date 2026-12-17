//! Каталоги сэмплов голосового профиля (фильтр говорящего).
//!
//! Раньше модуль вмещал весь пайплайн обучения wake-слова (.jref/.rpw,
//! синтез негативов, диктант) — метрический путь удалён, детектор CTC
//! работает по слову-активации. Остались пути, которыми пользуется
//! speaker.rs для хранения сэмплов владельца и кеша профиля.

use std::path::PathBuf;

/// Каталог позитивных сэмплов (`train/jarvis`) и hold-out (`train/jarvis_test`).
pub fn sample_dirs() -> (PathBuf, PathBuf) {
    let base = crate::io::paths::train_dir();
    (base.join("jarvis"), base.join("jarvis_test"))
}

/// Записи владельца для профиля фильтра говорящего (`train/voice`).
pub fn voice_samples_dir() -> PathBuf {
    crate::io::paths::train_dir().join("voice")
}
