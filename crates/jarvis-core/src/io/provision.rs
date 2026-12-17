//! Первый запуск: распаковка ресурсов приложения в каталог данных.
//!
//! Ядро едет вместе с приложением, и в бандле лежит архив `payload/` с
//! конфигом команд, звуками и ассетами. При первом запуске архив
//! распаковывается в каталог данных пользователя — один раз, по маркеру.
//!
//! Модуль живёт в ядре, а не в оболочке: оболочка (Tauri-приложение)
//! и консольный запуск разворачивают ресурсы одинаково, и правила одни.
//!
//! Тяжёлые модели (LLM, распознавание, озвучка) в архив не входят: их
//! приложение качает отдельно в системную папку моделей.

use crate::io::paths;
use crate::store::events::{EventTx, JarvisEvent};
use std::path::{Path, PathBuf};

/// Имя архива с ресурсами внутри бандла.
const PAYLOAD_ARCHIVE: &str = "jarvis-data.tar.gz";

/// Маркер: архив уже распакован.
const MARKER: &str = ".jarvis_provisioned";

/// Распаковать ресурсы при первом запуске.
///
/// `resource_dir` — каталог с ресурсами приложения (у Tauri это
/// `Contents/Resources` в `.app`, рядом с бинарником в пакетах deb/AppImage).
/// Если архиста нет, функция молча выходит: приложение должно работать и
/// без него (данные пользователя на месте, а звуки не критичны).
///
/// Возвращает `true`, если ресурсы были распакованы.
pub fn provision_data(events: &EventTx, resource_dir: Option<&Path>) -> bool {
    let home = paths::base_dir();
    // Маркер — собственная метка: после успешной распаковки повторно не
    // распаковываем.
    let marker = home.join(MARKER);
    if marker.exists() {
        return false;
    }
    let Some(payload) = find_payload(resource_dir) else {
        return false;
    };

    let _ = events.send(JarvisEvent::Log {
        message: "Первый запуск: распаковываю ресурсы (один раз)…".into(),
    });
    if let Err(e) = std::fs::create_dir_all(&home) {
        let _ = events.send(JarvisEvent::Error {
            message: format!("Не удалось создать {}: {e}", home.display()),
        });
        return false;
    }

    match unpack(&payload, &home) {
        Ok(()) => {
            let _ = std::fs::write(&marker, "1");
            let _ = events.send(JarvisEvent::Log {
                message: "Ресурсы распакованы.".into(),
            });
            true
        }
        Err(e) => {
            let _ = events.send(JarvisEvent::Error {
                message: format!("Распаковка не удалась: {e}"),
            });
            false
        }
    }
}

/// Распаковать tar.gz в каталог.
fn unpack(archive: &Path, dest: &Path) -> Result<(), String> {
    let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut tar = tar::Archive::new(decoder);
    tar.unpack(dest).map_err(|e| e.to_string())
}

/// Найти архив ресурсов рядом с приложением.
///
/// Раскладка зависит от платформы и упаковщика:
/// - macOS `.app`: `Contents/Resources/payload/`;
/// - Windows/Linux: `payload/` рядом с бинарником;
/// - deb/AppImage: `../lib/<имя>/payload/`.
pub fn find_payload(resource_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = resource_dir?;
    [
        dir.join("payload").join(PAYLOAD_ARCHIVE),
        dir.join("../Resources/payload").join(PAYLOAD_ARCHIVE),
        dir.join("../lib/jarvis/payload").join(PAYLOAD_ARCHIVE),
        dir.join("../lib/Jarvis/payload").join(PAYLOAD_ARCHIVE),
    ]
    .into_iter()
    .find(|candidate| candidate.exists())
}

/// Каталог ресурсов приложения по умолчанию: рядом с бинарником.
///
/// В собранном Tauri-приложении бинарник лежит в `Contents/MacOS`, а
/// ресурсы — в `Contents/Resources`; этот путь ищет и то, и другое.
pub fn resource_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
}
