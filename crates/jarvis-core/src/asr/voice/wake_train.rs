use std::path::PathBuf;

/// Каталог позитивных сэмплов (`train/jarvis`) и hold-out (`train/jarvis_test`).
pub fn sample_dirs() -> (PathBuf, PathBuf) {
    let base = crate::io::paths::train_dir();
    (base.join("jarvis"), base.join("jarvis_test"))
}
