//! Линковка prebuilt-библиотеки audio.cpp (C API) — TTS OmniVoice идёт
//! в процессе, без внешнего CLI.
//!
//! Откуда берётся библиотека:
//! 1. `AUDIOCPP_LIB_DIR` — каталог с `libaudiocpp.{dylib,so}` / `audiocpp.dll`
//!    (+ `audiocpp.lib` на Windows). Его задаёт CI-сборка;
//! 2. иначе архив `audio-<ver>-lib-<платформа>-<бэкенд>` скачивается один раз
//!    с релизов audio.cpp в `<репо>/models/audiocpp/lib/` и распаковывается;
//! 3. на Linux ARM64 готового ассета нет: там библиотеку собирают из
//!    исходников (tools/audiocpp/build_audiocpp.sh) и передают `AUDIOCPP_LIB_DIR`.
//!
//! Разделяемая библиотека копируется рядом с бинарником (rpath
//! `@loader_path` / `$ORIGIN`; на Windows DLL ищется рядом с exe), поэтому
//! артефакт самодостаточен: ни CLI, ни отдельных зависимостей ставить не надо.

use std::path::{Path, PathBuf};

/// Минимальная версия audio.cpp, совместимая с нашим C API.
///
/// GigaAM-v4 (Zapformer) и потоковый OmniVoice появились в v0.9.7, а
/// потоковое распознавание GigaAM-v4 (сессия mode="streaming" с опцией
/// gigaam_asr.future_context_ms) — в v0.9.8: на более старых нет ни
/// `audiocpp_stream_push`, ни семейства моделей gigaam_asr — приложение
/// собралось бы, но озвучка и распознавание не работали бы.
const MIN_VERSION: (u32, u32, u32) = (0, 9, 8);

/// Фолбэк на случай, когда сеть недоступна (сборка офлайн): последняя
/// заведомо рабочая версия.
const FALLBACK_VERSION: &str = "v0.9.8";

/// Версия audio.cpp для сборки.
///
/// Порядок: явное переопределение `AUDIOCPP_VERSION` → последний релиз на
/// GitHub → фолбэк (сеть недоступна). Версия из репозитория больше не
/// зашита: релиз audio.cpp выходит, и сборка подхватывает его сама.
fn resolve_version() -> String {
    if let Ok(v) = std::env::var("AUDIOCPP_VERSION") {
        let v = v.trim().to_string();
        if !v.is_empty() {
            println!("cargo:rerun-if-env-changed=AUDIOCPP_VERSION");
            return v;
        }
    }
    match latest_release() {
        Ok(tag) => tag,
        Err(e) => {
            println!(
                "cargo:warning=jarvis-core: не удалось узнать последний релиз audio.cpp ({e}); \
                 беру {FALLBACK_VERSION}"
            );
            FALLBACK_VERSION.to_string()
        }
    }
}

/// Тег последнего релиза audio.cpp через GitHub API.
fn latest_release() -> Result<String, String> {
    let url = "https://api.github.com/repos/0xShug0/audio.cpp/releases/latest";
    let resp = ureq::get(url)
        .call()
        .map_err(|e| format!("GET {url}: {e}"))?;
    if resp.status().as_u16() != 200 {
        return Err(format!("GET {url}: HTTP {}", resp.status()));
    }
    let body = resp
        .into_body()
        .read_to_string()
        .map_err(|e| format!("прочитать ответ: {e}"))?;
    json_string_field(&body, "tag_name").ok_or_else(|| "в ответе нет tag_name".to_string())
}

/// Значение строкового поля JSON без serde: ищем "поле": "значение".
fn json_string_field(json: &str, field: &str) -> Option<String> {
    let needle = format!("\"{field}\"");
    let start = json.find(&needle)? + needle.len();
    let rest = json[start..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Разбор тега "v0.9.8" в (major, minor, patch).
fn parse_version(tag: &str) -> Option<(u32, u32, u32)> {
    let t = tag.trim().trim_start_matches('v');
    let mut parts = t.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

/// Функции C API, без которых приложение не запустится (линкер не найдёт
/// символ) или не заработает озвучка с распознаванием.
const REQUIRED_SYMBOLS: &[&str] = &[
    "audiocpp_abi_version",
    "audiocpp_build_version",
    "audiocpp_registry_create",
    "audiocpp_model_load",
    "audiocpp_session_run",
    "audiocpp_stream_start",
    "audiocpp_stream_push",
    "audiocpp_stream_next_event",
    "audiocpp_stream_finish",
    "audiocpp_stream_policy",
    "audiocpp_stream_set_event_callback",
    "audiocpp_session_backend",
    "audiocpp_result_text",
    "audiocpp_result_audio",
    "audiocpp_result_named_audio",
];

/// Семейства моделей, без которых голос не работает: их спеки должны быть
/// вшиты в библиотеку (AUDIOCPP_DEPLOYMENT_BUILD=ON), иначе рантайм падает
/// с "model spec not found for family 'omnivoice'".
const REQUIRED_FAMILIES: &[&str] = &["gigaam_asr", "omnivoice"];

/// Проверка совместимости библиотеки: нужные символы C API на месте и спеки
/// моделей вшиты. Сборка падает здесь — с понятным текстом, а не позже в
/// рантайме у пользователя.
fn check_compatible(lib: &Path) -> Result<(), String> {
    let bytes = std::fs::read(lib).map_err(|e| format!("прочитать {}: {e}", lib.display()))?;
    let hay = String::from_utf8_lossy(&bytes);
    let missing: Vec<&str> = REQUIRED_SYMBOLS
        .iter()
        .copied()
        .filter(|sym| !hay.contains(sym))
        .collect();
    if !missing.is_empty() {
        return Err(format!("нет функций C API: {}", missing.join(", ")));
    }
    let no_specs: Vec<&str> = REQUIRED_FAMILIES
        .iter()
        .copied()
        .filter(|family| !hay.contains(family))
        .collect();
    if !no_specs.is_empty() {
        return Err(format!(
            "в библиотеку не вшиты спеки моделей: {} (собери с AUDIOCPP_DEPLOYMENT_BUILD=ON)",
            no_specs.join(", ")
        ));
    }
    Ok(())
}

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
        (
            "macos",
            if target.contains("aarch64") {
                "aarch64"
            } else {
                "x86_64"
            },
        )
    } else if target.contains("aarch64") {
        ("linux", "aarch64")
    } else {
        ("linux", "x86_64")
    };
    (os, arch)
}

/// Платформенная часть имени релизного ассета библиотеки.
fn asset_platform() -> Option<&'static str> {
    match target_os_arch() {
        ("macos", "aarch64") => Some("macos-arm64-metal"),
        ("macos", "x86_64") => Some("macos-x64-metal"),
        ("linux", "x86_64") => Some("ubuntu-x64-cpu-portable"),
        ("windows", "x86_64") => Some("windows-x64-cpu-portable"),
        // Linux ARM64: готового ассета нет, библиотеку собирают из исходников.
        _ => None,
    }
}

/// Имя ассета библиотеки заданной версии:
/// audio-v0.9.8-lib-macos-arm64-metal.tar.gz (на Windows — .zip).
fn asset_name(version: &str, platform: &str) -> String {
    let ext = if platform.starts_with("windows") {
        "zip"
    } else {
        "tar.gz"
    };
    format!("audio-{version}-lib-{platform}.{ext}")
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

/// zip (Windows): распаковываем крейтом, без внешних `unzip`/PowerShell —
/// на Windows у них бывает несовместимый набор модулей и перегрузок .NET.
fn extract_zip(archive: &Path, dest: &Path) -> Result<(), String> {
    let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    zip.extract(dest).map_err(|e| e.to_string())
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
                .is_some_and(|f| {
                    let name=f.to_string_lossy();
                    name.starts_with(prefix) || cfg!(windows) &&
                        (name.starts_with("ggml") || name.starts_with("libggml")) && name.ends_with(".dll")
                })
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

    // Версия библиотеки: последний релиз audio.cpp (или переопределение
    // переменной окружения). Старше минимума не берём — API не совпадёт.
    let version = resolve_version();
    if let Some(v) = parse_version(&version) {
        if v < MIN_VERSION {
            panic!(
                "audio.cpp {version} старее нужной v{}.{}.{}: в ней нет потокового \
                 GigaAM-v4 и OmniVoice. Возьми последний релиз.",
                MIN_VERSION.0, MIN_VERSION.1, MIN_VERSION.2
            );
        }
    } else {
        println!("cargo:warning=jarvis-core: не разобрал версию audio.cpp «{version}»");
    }
    // Информация, а не предупреждение: версия библиотеки видна при
    // сборке с -vv, но обычный вывод cargo остаётся чистым.
    println!("jarvis-core: audio.cpp {version}");

    let lib_path = find_file(&lib_dir, lib_file);
    let lib_path = match lib_path {
        Some(p) => p,
        None => {
            let Some(platform) = asset_platform() else {
                // Нет готового ассета и нет AUDIOCPP_LIB_DIR: оставляем
                // сборку без TTS (крейт компилируется, tts_omnivoice
                // становится заглушкой, но CLI/GUI/ASR работают).
                return;
            };
            if let Err(e) = std::fs::create_dir_all(&lib_dir) {
                panic!("не создать {}: {e}", lib_dir.display());
            }
            // Сначала ассет последней версии; если его нет (релиз вышел без
            // прекомпилированной библиотеки) — откат на заведомо рабочую.
            let mut versions = vec![version.as_str()];
            if version != FALLBACK_VERSION {
                versions.push(FALLBACK_VERSION);
            }
            let mut tried: Vec<String> = Vec::new();
            let mut found = None;
            for ver in versions {
                let asset = asset_name(ver, platform);
                let url =
                    format!("https://github.com/0xShug0/audio.cpp/releases/download/{ver}/{asset}");
                println!("cargo:warning=jarvis-core: скачиваю {asset} (библиотека audio.cpp)...");
                let archive = lib_dir.join("download.bin");
                match download_archive(&url, &archive) {
                    Ok(()) => {
                        let extract_result = if asset.ends_with(".zip") {
                            extract_zip(&archive, &lib_dir)
                        } else {
                            extract_tar_gz(&archive, &lib_dir)
                        };
                        let _ = std::fs::remove_file(&archive);
                        let path = extract_result
                            .ok()
                            .and_then(|_| find_file(&lib_dir, lib_file));
                        match path {
                            Some(path) => {
                                found = Some(path);
                                break;
                            }
                            None => tried.push(format!("{asset}: библиотеки в архиве нет")),
                        }
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&archive);
                        tried.push(format!("{asset}: {e}"));
                    }
                }
            }
            let Some(found) = found else {
                panic!(
                    "Не скачать библиотеку audio.cpp: {}\n\
                     Собери её из исходников: tools/audiocpp/build_audiocpp.sh (или укажи \
                     AUDIOCPP_LIB_DIR с каталогом библиотеки; AUDIOCPP_SKIP_LINK=1 — сборка без TTS)",
                    tried.join("; ")
                );
            };
            found
        }
    };

    // Совместимость: нужные символы C API и вшитые спеки моделей. Сборка
    // падает здесь, с понятным текстом, а не у пользователя в рантайме.
    if let Err(e) = check_compatible(&lib_path) {
        panic!(
            "Библиотека audio.cpp несовместима ({}): {e}\n\
             Нужна версия >= v{}.{}.{} с C API (стриминг + GigaAM-v4). \
             Пересобери: tools/audiocpp/build_audiocpp.sh",
            lib_path.display(),
            MIN_VERSION.0,
            MIN_VERSION.1,
            MIN_VERSION.2
        );
    }

    let lib_parent = lib_path.parent().unwrap_or(Path::new(".")).to_path_buf();
    println!("cargo:rustc-link-search=native={}", lib_parent.display());
    println!("cargo:rustc-link-lib=dylib=audiocpp");
    if let Some(import) = import_lib {
        let import_path=find_file(&lib_dir,import)
            .unwrap_or_else(||panic!("Missing {import} in {}",lib_dir.display()));
        println!("cargo:rustc-link-search=native={}",import_path.parent().unwrap().display());
    }

    // Библиотека рядом с бинарником: rpath по месту запуска.
    match target_os_arch().0 {
        "macos" => {
            println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path");
            // Упакованное приложение: библиотека лежит в Contents/Resources
            // рядом с payload — без этого rpath загрузчик её не найдёт.
            println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Resources");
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
                let _ = std::fs::copy(
                    variant,
                    examples.join(variant.file_name().unwrap_or_default()),
                );
            }
            println!("cargo:rerun-if-changed={}", variant.display());
        }
    }

    println!("cargo:rustc-cfg=audiocpp_linked");
}
