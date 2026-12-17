//! Выполнение внешних команд и рабочий каталог агента.
//!
//! Модуль листовой: и инструмент `shell`, и системные
//! команды пользователя, и настройки должны уметь запускать команду, не
//! завися друг от друга.

use crate::io::paths;
use crate::tools::tool_call::ToolOutcome;
use std::time::Duration;

/// Опасная ли команда: подстроки и структурный разбор.
///
/// Проверка живёт в `tool_guard`: там же и список подстрок, и разбор
/// структуры, и разворот полезной нагрузки интерпретатора (`sh -c "…"`).
/// Блокируем только реально разрушительные команды — всё остальное на
/// усмотрение модели и пользователя.
pub fn is_dangerous(s: &str) -> bool {
    crate::tools::tool_guard::is_dangerous_command(s)
}

/// Превращает путь из аргументов инструмента в абсолютный: `~` — домашний
/// каталог, относительный — от рабочей директории.
pub fn resolve_path(path: &str) -> String {
    resolve_path_from(path, &cwd())
}

/// То же, но с явной базой: без глобального состояния, поэтому проверяемо в
/// тестах и переиспользуемо.
pub fn resolve_path_from(path: &str, base: &str) -> String {
    let expanded = expand_path(path.trim());
    let p = std::path::Path::new(&expanded);
    if p.is_absolute() {
        return expanded;
    }
    std::path::PathBuf::from(base)
        .join(p)
        .to_string_lossy()
        .to_string()
}

pub fn run_shell(cmd: &str) -> Result<String, String> {
    // Реализация — в platform::shell: POSIX sh на Unix, cmd на Windows.
    crate::platform::shell::run(cmd, Duration::from_secs(30))
}

/// Достаёт конечную цель `cd` из команды оболочки: «ли команда меняет
/// директорию и на какую». Понимает `cd foo`, `cd "с пробелами"`, `cd ~/x`,
/// `cd A && ls`, `cd A; cd B`. `cd` без аргумента и `cd -` игнорируются.
pub fn parse_cd_target(cmd: &str) -> Option<String> {
    let mut target: Option<String> = None;
    for part in cmd.split(['&', ';', '|', '\n']) {
        let part = part.trim();
        let rest = match part
            .strip_prefix("cd ")
            .or_else(|| part.strip_prefix("cd\t"))
        {
            Some(r) => r.trim(),
            None => continue,
        };
        // Берём только до следующего слова-разделителя: `cd dir arg` не бывает.
        let raw = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => {
                let tail = &rest[q.len_utf8()..];
                tail.split(q).next().unwrap_or("").to_string()
            }
            _ => rest.split_whitespace().next().unwrap_or("").to_string(),
        };
        let raw = raw.trim();
        if raw.is_empty() || raw == "-" || raw.starts_with('$') {
            continue;
        }
        let resolved = resolve_path(raw);
        if std::path::Path::new(&resolved).is_dir() {
            target = Some(resolved);
        }
    }
    target
}

/// Задать рабочую директорию. Пустая строка или несуществующий путь — сброс
/// на корень данных. Возвращает то, что реально применилось.
pub fn set_cwd(path: &str) -> String {
    let candidate = expand_path(path.trim());
    let resolved = if candidate.is_empty() {
        None
    } else {
        let p = std::path::PathBuf::from(&candidate);
        p.is_dir().then(|| p.canonicalize().unwrap_or(p))
    };
    let mut guard = cwd_cell().lock().unwrap_or_else(|e| e.into_inner());
    *guard = resolved;
    drop(guard);
    cwd()
}

/// Рабочая директория ассистента.
///
/// Раньше её не было: `file_read` и `shell` смотрели в каталог запуска
/// процесса, поэтому «прочитай README» из приложения не находил ничего, а
/// цепочку `cd проект && ls` нельзя было собрать. Теперь директория одна на
/// весь агентный цикл: `cd` в shell её меняет, а относительные пути всех
/// файловых инструментов считаются от неё.
fn cwd_cell() -> &'static std::sync::Mutex<Option<std::path::PathBuf>> {
    static CWD: std::sync::OnceLock<std::sync::Mutex<Option<std::path::PathBuf>>> =
        std::sync::OnceLock::new();
    CWD.get_or_init(|| std::sync::Mutex::new(None))
}

/// Текущая рабочая директория. По умолчанию — корень данных Джарвиса.
pub fn cwd() -> String {
    let guard = cwd_cell().lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        Some(p) => p.to_string_lossy().to_string(),
        None => paths::base_dir().to_string_lossy().to_string(),
    }
}

pub fn expand_path(path: &str) -> String {
    if path.starts_with("~/") || path == "~" {
        let home = home_dir();
        if let Some(h) = home {
            if path == "~" {
                return h;
            }
            let rest = &path[2..];
            return format!("{h}/{rest}");
        }
    }
    path.to_string()
}

pub fn home_dir() -> Option<String> {
    // Windows не задаёт HOME — там дом USERPROFILE (как в paths.rs).
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| h.to_string_lossy().to_string())
}

pub fn short_err(s: &str, limit: usize) -> String {
    let one_line = s.trim().replace('\n', " ");
    one_line.chars().take(limit).collect()
}

/// Выполнить команду из пользовательского commands.toml.
///
/// Это команда самого владельца, а не модель: гейт `shell_allowed` (он про
/// модель) её не касается, но опасные команды блокируются теми же
/// правилами, что и у модели (HI-1).
pub fn execute_user_shell(cmd: &str) -> ToolOutcome {
    if is_dangerous(cmd) {
        return ToolOutcome::fail_with_detail(
            "Опасная команда заблокирована",
            format!("Команда не выполнена: {cmd}"),
        );
    }
    match run_shell(cmd) {
        Ok(out) => {
            if let Some(dir) = parse_cd_target(cmd)
                && std::path::Path::new(&dir).is_dir()
            {
                set_cwd(&dir);
            }
            let trimmed = out.trim();
            if trimmed.is_empty() {
                ToolOutcome::with_detail("Готово", "команда выполнена, вывода нет")
            } else {
                ToolOutcome::with_detail("Готово", trimmed.chars().take(800).collect::<String>())
            }
        }
        Err(e) => ToolOutcome::fail_with_detail(format!("Не удалось: {}", short_err(&e, 160)), e),
    }
}
