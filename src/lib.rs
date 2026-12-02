//! Библиотечная часть приложения Джарвиса.
//!
//! Всё, что не является точкой входа, живёт здесь: логика движка, палитра,
//! WGSL-пекарня спрайтов, 3D-реактор и интерфейс. Так один и тот же код
//! доступен и бинарнику `jarvis`, и примерам (например, превью-рендеру
//! реактора в PNG без запуска окна).
pub mod core3d;
pub mod icons;
pub mod key_button;
pub mod logic;
pub mod scene;
pub mod shader3d;
pub mod shader_sprite;
pub mod sky_data;
pub mod theme;
pub mod tray;
pub mod ui;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

// ===========================================================================
// Общее состояние: единый Arc<Shared> для GPUI-сущностей и действий
// ===========================================================================

static SHARED: OnceLock<Arc<logic::Shared>> = OnceLock::new();

/// Доступ к состоянию движка из GPUI (сущность создаётся после старта).
pub fn shared_state() -> Arc<logic::Shared> {
    SHARED
        .get()
        .cloned()
        .expect("Shared ещё не создан: окно открывается после старта движка")
}

/// Зарегистрировать общее состояние движка (вызывается один раз при старте).
pub fn set_shared_state(shared: Arc<logic::Shared>) {
    let _ = SHARED.set(shared);
}

/// Состояние движка, если оно уже создано (для действий до старта окна).
pub fn try_shared_state() -> Option<Arc<logic::Shared>> {
    SHARED.get().cloned()
}

/// Завершить приложение без аварийного выхода.
///
/// ggml (audio.cpp) при освобождении Metal-устройства требует, чтобы ВСЕ
/// Metal-ресурсы моделей уже были освобождены. Модели живут в потоках
/// движка и TTS и не успевают завершиться к моменту выхода: ggml падает
/// с GGML_ASSERT, macOS показывает «приложение завершилось аварийно».
/// Завершаем процесс напрямую, без рантаймовых деструкторов — буферы
/// освободит ОС.
pub fn quit_now() -> ! {
    use std::io::Write as _;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    unsafe extern "C" {
        fn _exit(code: i32) -> !;
    }
    unsafe { _exit(0) }
}

// ===========================================================================
// Ассеты: каталоги, в которых ищется модель реактора
// ===========================================================================

/// Каталоги, в которых ищутся файлы приложения (модель реактора).
pub fn asset_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    // Распакованный payload (packaged-приложение) и корень репозитория в dev.
    roots.push(jarvis_core::paths::base_dir().join("assets"));
    // Рядом с исполняемым файлом (release-сборка).
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        roots.push(dir.join("assets"));
        // macOS .app: Contents/MacOS/../Resources/assets.
        roots.push(dir.join("../Resources/assets"));
    }
    // cargo run из репозитория: корень крейта.
    roots.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets"));
    roots
}
