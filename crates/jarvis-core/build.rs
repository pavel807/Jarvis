//! Линковка prebuilt-библиотеки audio.cpp (C API) — TTS OmniVoice идёт
//! в процессе, без внешнего CLI.
//!
//! Откуда берётся библиотека:
//! 1. `AUDIOCPP_LIB_DIR` — каталог с `libaudiocpp.{dylib,so}` / `audiocpp.dll`
//!    (+ `audiocpp.lib` на Windows). Его задаёт Docker-сборка и CI;
//! 2. иначе архив `audio-<ver>-lib-<платформа>-<бэкенд>` скачивается один раз
//!    с релизов audio.cpp в `<репо>/models/audiocpp/lib/` и распаковывается;
//! 3. на Linux ARM64 готового ассета нет — туда библиотеку собирает
//!    Docker-стадия `audiocpp-arm64` (см. docker/Dockerfile) и передаёт
//!    `AUDIOCPP_LIB_DIR`.
//!
//! Разделяемая библиотека копируется рядом с бинарником (rpath
//! `@loader_path` / `$ORIGIN`; на Windows DLL ищется рядом с exe), поэтому
//! артефакт самодостаточен: ни CLI, ни отдельных зависимостей ставить не надо.

use std::path::{Path, PathBuf};

/// Версия audio.cpp: релизы CLI/библиотек и модели живут под одним тегом.
///
/// ВНИМАНИЕ: prebuilt v0.9.6 не умеет GigaAM-v4 (поддержка приехала в
/// ветке main, коммит d8a3344e). Если библиотека лежит в models/audiocpp/lib
/// (собранная из исходников), всё работает; если её удалить, cargo скачает
/// релиз v0.9.6 — и распознавание GigaAM перестанет работать. Тогда
/// пересобери библиотеку из исходников audio.cpp (см. models/audiocpp).
const AUDIOCPP_VERSION: &str = "v0.9.6";

/// Куда кешируется скачанная библиотека (рядом с моделями в репозитории).
fn default_cache_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|repo| repo.join("models/audiocpp/lib"))
        .unwrap_or_else(|| PathBuf::from("models/audiocpp/lib"))
}

/// (ОС, архитектура) ЦЕЛЕВОЙ платформы: cargo задаёт TARGET для build
/// скриптов, и при кросс-сборке из Linux под Windows он — единственная
/// правда (константы компиляции здесь про хост).
fn target_os_arch() -> (&'static str, &'static str) {
    let target = std::env::var("TARGET").unwrap_or_default();
    let (os, arch) = if target.contains("windows") {
        ("windows", "x86_64")
    } else if target.contains("darwin") {
        ("macos", if target.contains("aarch64") { "aarch64" } else { "x86_64" })
    } else if target.contains("aarch64") {
        ("linux", "aarch64")
    } else {
        ("linux", "x86_64")
    };
    (os, arch)
}

/// Релизный ассет библиотеки под целевую платформу.
fn lib_asset() -> Option<&'static str> {
    match target_os_arch() {
        ("macos", "aarch64") => Some("audio-v0.9.6-lib-macos-arm64-metal.tar.gz"),
        ("macos", "x86_64") => Some("audio-v0.9.6-lib-macos-x64-metal.tar.gz"),
        ("linux", "x86_64") => Some("audio-v0.9.6-lib-ubuntu-x64-cpu-portable.tar.gz"),
        ("windows", "x86_64") => Some("audio-v0.9.6-lib-windows-x64-cpu-portable.zip"),
        // Linux ARM64: библиотеку собирает Docker (стадия audiocpp-arm64).
        _ => None,
    }
}

/// Имя разделяемой библиотеки и (на Windows) импорт-библиотеки.
fn lib_names() -> (&'static str, Option<&'static str>) {
    match target_os_arch().0 {
        "macos" => ("libaudiocpp.dylib", None),
        "linux" => ("libaudiocpp.so", None),
        "windows" => ("audiocpp.dll", Some("audiocpp.lib")),
        _ => ("libaudiocpp.so", None),
    }
}

fn download_archive(url: &str, dest: &Path) -> Result<(), String> {
    let resp = ureq::get(url)
        .call()
        .map_err(|e| format!("GET {url}: {e}"))?;
    if resp.status().as_u16() != 200 {
        return Err(format!("GET {url}: HTTP {}", resp.status()));
    }
    let mut file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    std::io::copy(&mut resp.into_body().into_reader(), &mut file).map_err(|e| e.to_string())?;
    Ok(())
}

/// Распаковка tar.gz своим tar-модулем cargo (crate-ы уже в дереве зависимостей).
fn extract_tar_gz(archive: &Path, dest: &Path) -> Result<(), String> {
    let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut ar = tar::Archive::new(decoder);
    ar.unpack(dest).map_err(|e| e.to_string())
}

/// zip (Windows): на Windows-хосте — PowerShell, на остальных (Docker,
/// кросс-сборка под Windows из Linux) — штатный unzip.
fn extract_zip(archive: &Path, dest: &Path) -> Result<(), String> {
    if std::env::consts::OS != "windows" {
        let status = std::process::Command::new("unzip")
            .args(["-o", &archive.to_string_lossy(), "-d", &dest.to_string_lossy()])
            .status()
            .map_err(|e| format!("не запустить unzip: {e}"))?;
        if status.success() {
            return Ok(());
        }
        return Err("unzip завершился с ошибкой".into());
    }
    let status = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
                archive.display(),
                dest.display()
            ),
        ])
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Expand-Archive завершился с ошибкой".into())
    }
}

/// Все файлы библиотеки (основная + версионные сиблинги-линки содержания).
fn lib_variants(dir: &Path) -> Vec<PathBuf> {
    let prefix = match std::env::consts::OS {
        "windows" => "audiocpp",
        _ => "libaudiocpp",
    };
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .file_name()
                .is_some_and(|f| f.to_string_lossy().starts_with(prefix))
        {
            out.push(path);
        }
    }
    out
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return None;
    };
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && path.file_name().is_some_and(|f| f == name) {
            let mtime = path
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(t, _)| mtime > *t) {
                best = Some((mtime, path));
            }
            continue;
        }
        if path.is_dir()
            && let Some(found) = find_file(&path, name)
        {
            let mtime = found
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(t, _)| mtime > *t) {
                best = Some((mtime, found));
            }
        }
    }
    best.map(|(_, path)| path)
}

fn main() {
    println!("cargo:rerun-if-env-changed=AUDIOCPP_LIB_DIR");
    println!("cargo:rerun-if-env-changed=AUDIOCPP_SKIP_LINK");
    println!("cargo:rustc-check-cfg=cfg(audiocpp_linked)");
    // Таргеты без аудио (например, iOS) собираются без TTS-линковки.
    if std::env::var("AUDIOCPP_SKIP_LINK").is_ok() {
        return;
    }

    let (lib_file, import_lib) = lib_names();
    let lib_dir = match std::env::var("AUDIOCPP_LIB_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(_) => default_cache_dir(),
    };

    let lib_path = find_file(&lib_dir, lib_file);
    let lib_path = match lib_path {
        Some(p) => p,
        None => {
            let Some(asset) = lib_asset() else {
                // Нет готового ассета и нет AUDIOCPP_LIB_DIR: оставляем
                // сборку без TTS (крейт компилируется, tts_omnivoice
                // становится заглушкой, но CLI/GUI/ASR работают).
                return;
            };
            let url = format!(
                "https://github.com/0xShug0/audio.cpp/releases/download/{AUDIOCPP_VERSION}/{asset}"
            );
            println!("cargo:warning=jarvis-core: скачиваю {asset} (библиотека audio.cpp)...");
            if let Err(e) = std::fs::create_dir_all(&lib_dir) {
                panic!("не создать {}: {e}", lib_dir.display());
            }
            let archive = lib_dir.join("download.bin");
            if let Err(e) = download_archive(&url, &archive) {
                panic!(
                    "Не скачать библиотеку audio.cpp: {e}\n\
                     Скачай {asset} из релизов audio.cpp {AUDIOCPP_VERSION} и укажи \
                     AUDIOCPP_LIB_DIR (или AUDIOCPP_SKIP_LINK=1 для сборки без TTS)"
                );
            }
            let extract_result = if asset.ends_with(".zip") {
                extract_zip(&archive, &lib_dir)
            } else {
                extract_tar_gz(&archive, &lib_dir)
            };
            let _ = std::fs::remove_file(&archive);
            let found = extract_result
                .ok()
                .and_then(|_| find_file(&lib_dir, lib_file));
            let Some(found) = found else {
                panic!("Библиотека {lib_file} не найдена в архиве {asset}");
            };
            found
        }
    };

    let lib_parent = lib_path.parent().unwrap_or(Path::new(".")).to_path_buf();
    println!("cargo:rustc-link-search=native={}", lib_parent.display());
    println!("cargo:rustc-link-lib=dylib=audiocpp");
    if let Some(import) = import_lib
        && find_file(&lib_parent, import).is_some()
    {
        println!("cargo:rustc-link-search=native={}", lib_parent.display());
    }

    // Библиотека рядом с бинарником: rpath по месту запуска.
    match target_os_arch().0 {
        "macos" => {
            println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path");
        }
        "linux" => {
            println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
        }
        _ => {}
    }

    // Для dev-запусков (cargo run) кладём библиотеку в каталог профиля
    // target/debug|release: rpath ищет её именно там. Копируем ВСЕ варианты
    // имени (install_name бывает версионным: libaudiocpp.0.dylib) и для
    // примеров — ещё и в target/debug/examples (loader_path примера).
    if let Some(profile_dir) = std::env::var("OUT_DIR").ok().and_then(|out| {
        PathBuf::from(out)
            .ancestors()
            .nth(4)
            .map(|p| p.to_path_buf())
    }) {
        let variants = lib_variants(&lib_parent);
        for variant in &variants {
            let dst = profile_dir.join(variant.file_name().unwrap_or_default());
            let _ = std::fs::copy(variant, &dst);
            let examples = profile_dir.join("examples");
            if examples.is_dir() {
                let _ = std::fs::copy(variant, examples.join(variant.file_name().unwrap_or_default()));
            }
            println!("cargo:rerun-if-changed={}", variant.display());
        }
    }

    println!("cargo:rustc-cfg=audiocpp_linked");
}
