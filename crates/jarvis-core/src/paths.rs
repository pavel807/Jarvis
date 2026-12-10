//! Централизованные пути к данным Jarvis.
//!
//! Два корня:
//! - **Данные** (`base_dir`): settings.toml, команды, задачник, образцы
//!   голоса. Корень выбирает [`bootstrap_home`] при старте бинарника:
//!   `JARVIS_HOME`, каталог запуска с данными Jarvis либо системная папка
//!   программы. Без bootstrap (тесты) — текущий каталог.
//! - **Модели** (`models_dir`): системная папка программы по правилам ОС —
//!   macOS `~/Library/Application Support/Jarvis`, Linux
//!   `~/.local/share/Jarvis` (XDG), Windows `%APPDATA%\Jarvis`,
//!   iOS `Documents/Jarvis` (видна в приложении «Файлы»). Одна папка
//!   на всю систему, все модели в одном месте; `JARVIS_MODELS_DIR`
//!   переопределяет целиком.

use std::env;
use std::path::{Path, PathBuf};

pub fn base_dir() -> PathBuf {
    env::var_os("JARVIS_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Выбирает корень данных и фиксирует его в `JARVIS_HOME`.
///
/// Вызывается первой строкой `main` у каждого бинарника (GUI и CLI), чтобы
/// программа не зависела от каталога запуска: `commands.toml`, настройки,
/// память и задачник всегда лежат в одном месте — и на следующий запуск
/// находятся там же, откуда бы пользователь ни стартовал.
///
/// Порядок:
/// 1. `JARVIS_HOME` задан явно — уважаем его;
/// 2. текущий каталог содержит данные Jarvis (`commands.toml` или
///    `settings.toml`) — запуск из репозитория или портативной папки;
/// 3. каталог самого исполняемого файла содержит данные — портативная
///    сборка, запущенная двойным щелчком;
/// 4. системная папка программы (`app_data_dir`).
pub fn bootstrap_home() -> PathBuf {
    if let Some(dir) = env::var_os("JARVIS_HOME") {
        let dir = PathBuf::from(dir);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            eprintln!("⚠️ Не создал каталог данных {}: {e:#}", dir.display());
        }
        return dir;
    }

    let has_data =
        |dir: &Path| dir.join("commands.toml").is_file() || dir.join("settings.toml").is_file();
    let root = env::current_dir()
        .ok()
        .filter(|dir| has_data(dir))
        .or_else(|| {
            env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
                .filter(|dir| has_data(dir))
        })
        .unwrap_or_else(app_data_dir);

    if let Err(e) = std::fs::create_dir_all(&root) {
        eprintln!("⚠️ Не создал каталог данных {}: {e:#}", root.display());
    }
    // SAFETY: set_var небезопасен в edition 2024 (гонка с чтением окружения
    // из других потоков). Bootstrap вызывается до запуска рабочих потоков и
    // до первого чтения путей — других записей окружения в этот момент нет.
    unsafe { env::set_var("JARVIS_HOME", &root) };
    root
}

/// Домашний каталог пользователя (для системных папок программы).
fn home_dir() -> Option<PathBuf> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Системная папка данных программы — своя для каждой ОС.
pub fn app_data_dir() -> PathBuf {
    if let Some(dir) = env::var_os("JARVIS_DATA_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "macos")]
    {
        home_dir()
            .map(|h| h.join("Library/Application Support/Jarvis"))
            .unwrap_or_else(base_dir)
    }
    #[cfg(target_os = "linux")]
    {
        let data_home = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home_dir().map(|h| h.join(".local/share")))
            .unwrap_or_else(base_dir);
        data_home.join("Jarvis")
    }
    #[cfg(target_os = "windows")]
    {
        env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| home_dir().map(|h| h.join("AppData/Roaming")))
            .map(|d| d.join("Jarvis"))
            .unwrap_or_else(base_dir)
    }
    // iOS: сэндбокс приложения; Documents доступен пользователю через
    // «Файлы» — модели в отдельной папке видны и управляемы, как на десктопе.
    #[cfg(target_os = "ios")]
    {
        home_dir()
            .map(|h| h.join("Documents/Jarvis"))
            .unwrap_or_else(base_dir)
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "linux",
        target_os = "windows",
        target_os = "ios"
    )))]
    {
        base_dir()
    }
}

/// Каталог моделей: системная папка программы, единая на всю систему.
pub fn models_dir() -> PathBuf {
    env::var_os("JARVIS_MODELS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| app_data_dir().join("models"))
}

/// Перенести модели из старого места (`<JARVIS_HOME>/models`) в системную
/// папку программы. Вызывается при старте движка; после переноса второй раз
/// не срабатывает (старого каталога больше нет). Перекрёстное устройство —
/// переименование не пройдёт, тогда копируем.
pub fn migrate_models() {
    let old = base_dir().join("models");
    let new = models_dir();
    if !old.is_dir() || old == new {
        return;
    }
    if new.exists()
        && std::fs::read_dir(&new)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
    {
        // Новая папка уже занята: ничего не переносим, старую не трогаем.
        return;
    }
    if let Some(parent) = new.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::rename(&old, &new) {
        Ok(()) => println!(
            "📦 Модели перенесены: {} → {}",
            old.display(),
            new.display()
        ),
        Err(_) => match copy_dir_recursive(&old, &new) {
            Ok(()) => {
                let _ = std::fs::remove_dir_all(&old);
                println!(
                    "📦 Модели скопированы: {} → {}",
                    old.display(),
                    new.display()
                );
            }
            Err(e) => eprintln!(
                "⚠️ Не удалось перенести модели из {} в {}: {e:#} — использую старую папку",
                old.display(),
                new.display()
            ),
        },
    }
}

/// Рекурсивное копирование каталога (для переноса между томами).
fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

pub fn resources_dir() -> PathBuf {
    base_dir().join("resources")
}

pub fn train_dir() -> PathBuf {
    base_dir().join("train")
}

pub fn commands_file() -> PathBuf {
    base_dir().join("commands.toml")
}

pub fn settings_file() -> PathBuf {
    base_dir().join("settings.toml")
}

/// Задачник: обычный markdown с чекбоксами, его можно править руками.
pub fn tasks_file() -> PathBuf {
    base_dir().join("tasks.md")
}

pub fn tts_cache_dir() -> PathBuf {
    resources_dir().join("tts_cache")
}

/// Маркер первого запуска: пока файла нет, интерфейс показывает
/// приветственное меню (скачать модели / начать).
///
/// Это единственный источник истины о первом запуске: прежде в настройках
/// был ещё флаг setup_done, но его никто не читал — мастер запускался по
/// файлу, и два механизма спорили между собой.
pub fn first_run_file() -> PathBuf {
    app_data_dir().join("first_run_done")
}

/// Пользовательские плагины-автоматизации (.sk на Spark): системная папка
/// данных — то, что пользователь добавил сам.
pub fn plugins_dir() -> PathBuf {
    app_data_dir().join("plugins")
}

/// Кэш скомпилированных плагинов: бинарник на хэш исходника, чтобы
/// перекомпиляция не съедала время при каждом запуске.
pub fn plugins_cache_dir() -> PathBuf {
    app_data_dir().join("plugins_cache")
}

/// Путь из конфигов (относительные пути отсчитываются от корня данных).
pub fn resolve_data_path(path: &str) -> PathBuf {
    let p = PathBuf::from(path);
    if p.is_absolute() {
        p
    } else {
        base_dir().join(p)
    }
}
/// Путь во временном каталоге системы. Общий для снимков экрана и
/// временных артефактов инструментов.
pub fn temp_path(filename: &str) -> String {
    std::env::temp_dir()
        .join(filename)
        .to_string_lossy()
        .to_string()
}
