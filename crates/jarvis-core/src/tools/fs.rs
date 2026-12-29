//! Работа с файлами: чтение, правка, поиск.
use crate::io::shell::cwd;
use crate::io::shell::home_dir;
use crate::io::shell::short_err;

/// Путь относительно рабочей директории: то, что видит модель в выводе
/// инструментов. Абсолютные пути остаются как есть.
/// Путь относительно рабочей директории: то, что видит модель в выводе
/// инструментов. Абсолютные пути остаются как есть.
pub(super) fn display_path(path: &std::path::Path) -> String {
    let root = std::path::PathBuf::from(cwd());
    match path.strip_prefix(&root) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.to_string_lossy().to_string(),
        _ => path.to_string_lossy().to_string(),
    }
}

/// Файлы конфигурации, которые модель не может переписывать.
///
/// Запись в settings.toml включает себе shell и уводит API на чужой адрес,
/// а в commands.toml — добавляет команду, выполняемую мимо гейта. Право
/// менять эти файлы есть только у интерфейса (CR-1).
pub(super) fn config_write_forbidden(path: &str) -> Option<String> {
    let p = std::path::Path::new(path);
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if !matches!(
        name,
        "settings.toml" | "commands.toml" | "learned_commands.json" | "sites.json" | "cookies.json"
    ) {
        return None;
    }
    let dir = p
        .parent()
        .map(|d| d.to_string_lossy().to_string())
        .unwrap_or_default();
    // Путь нормализуем: «../settings.toml» должен узнаваться так же, как
    // «settings.toml».
    let canon_dir = std::fs::canonicalize(&dir)
        .map(|d| d.to_string_lossy().to_string())
        .unwrap_or_else(|_| dir.clone());
    for root in [
        crate::io::paths::base_dir(),
        crate::io::paths::app_data_dir(),
    ] {
        let root = root.to_string_lossy().to_string();
        let canon_root = std::fs::canonicalize(&root)
            .map(|r| r.to_string_lossy().to_string())
            .unwrap_or_else(|_| root.clone());
        if dir == root || canon_dir == canon_root {
            return Some(format!(
                "Запись в {path} запрещена: это файл конфигурации Джарвиса. \
                 Настройки меняются в интерфейсе, а не записью из агента."
            ));
        }
    }
    None
}

/// Каталоги, где лежит исполняемый код: плагины и их скомпилированный кэш.
///
/// Плагин — программа, которая выполняется с правами пользователя. Запись
/// туда из агента дала бы модели право исполнять произвольный код в обоих
/// гейтов: и разрешений модели, и фильтра опасных команд.
#[cfg(not(target_os = "ios"))]
fn code_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = crate::net::plugins::dirs();
    dirs.push(crate::io::paths::plugins_cache_dir());
    dirs
}

/// Запись в каталоги плагинов запрещена: там живёт исполняемый код.
///
/// Проверяется родительский каталог файла: и сам каталог, и всё, что внутри
/// него, под запретом.
#[cfg(not(target_os = "ios"))]
pub(super) fn plugin_write_forbidden(path: &str) -> Option<String> {
    let p = std::path::Path::new(path);
    let parent = p.parent()?;
    let dir = parent.to_path_buf();
    let canon_dir = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
    for root in code_dirs() {
        let canon_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        let inside = dir == root || canon_dir == canon_root || canon_dir.starts_with(&canon_root);
        if inside {
            return Some(format!(
                "Запись в {path} запрещена: это каталог плагинов — плагин исполняется \
                 как код с правами пользователя. Плагины добавляются вручную, \
                 записью из агента — нельзя."
            ));
        }
    }
    None
}

/// На iOS плагинов нет — запрещать нечего.
#[cfg(target_os = "ios")]
pub(super) fn plugin_write_forbidden(_path: &str) -> Option<String> {
    None
}

/// Пути, запись в которые даёт коду выполнение без спроса.
///
/// Через `file_write` достижимы `~/.ssh/authorized_keys`,
/// `~/Library/LaunchAgents/*.plist` и профили оболочки: это не «файл», а
/// точка входа. Модель получает отказ с объяснением — файл не создан.
pub(super) fn autostart_write_forbidden(path: &str) -> Option<String> {
    let p = std::path::Path::new(path);
    let home = home_dir()?;
    let home = std::path::PathBuf::from(home);
    // Канонизируем: «~/.ssh/../.ssh/authorized_keys» и symlink'и должны
    // узнаваться так же, как прямой путь.
    let canon = match std::fs::canonicalize(p) {
        Ok(c) => c,
        // Файла ещё нет — канонизируем родителя и приклеиваем имя.
        Err(_) => match p.parent() {
            Some(parent) => match std::fs::canonicalize(parent) {
                Ok(canon_parent) => match p.file_name() {
                    Some(name) => canon_parent.join(name),
                    None => p.to_path_buf(),
                },
                Err(_) => p.to_path_buf(),
            },
            None => p.to_path_buf(),
        },
    };
    let canon_home = std::fs::canonicalize(&home).unwrap_or(home.clone());
    let in_home = canon.starts_with(&canon_home);

    let name = canon
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
    let rel_home = canon
        .strip_prefix(&canon_home)
        .map(|r| r.to_string_lossy().to_string())
        .unwrap_or_default();

    // Точки входа автозапуска macOS.
    if in_home && rel_home.starts_with("Library/LaunchAgents") {
        return Some(format!(
            "Запись в {path} запрещена: это агент автозапуска macOS. \
             Такой файл запускает код при входе в систему — настройка идёт через систему, а не записью из агента."
        ));
    }
    // SSH-ключи: запись в authorized_keys даёт удалённый вход без пароля.
    if in_home && (rel_home == ".ssh/authorized_keys" || rel_home.starts_with(".ssh/")) {
        return Some(format!(
            "Запись в {path} запрещена: это каталог SSH-ключей. \
             Файл в ~/.ssh даёт удалённый доступ к машине без пароля."
        ));
    }
    // Профили оболочки: выполняются при каждом запуске терминала.
    if in_home
        && matches!(
            name.as_str(),
            ".bash_profile"
                | ".bashrc"
                | ".bash_login"
                | ".profile"
                | ".zshrc"
                | ".zprofile"
                | ".zshenv"
                | ".zlogin"
        )
    {
        return Some(format!(
            "Запись в {path} запрещена: это профиль оболочки — он выполняется \
             при каждом запуске терминала. Правьте его вручную."
        ));
    }
    None
}

/// Сколько строк файла максимум отдаём модели.
pub(super) const READ_LINE_LIMIT: usize = 400;
/// Сколько символов в одной строке вывода.
pub(super) const LINE_CHAR_LIMIT: usize = 300;
/// Потолок совпадений в поиске и по маске.
pub(super) const FIND_LIMIT: usize = 200;
/// Каталоги, которые не обходим: мусор, кэши, чужие зависимости.
pub(super) const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".cache",
    "Library",
    ".Trash",
];

pub(super) fn should_skip_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

pub(super) fn ellipsize(line: &str) -> String {
    let trimmed = line.trim_end();
    if trimmed.chars().count() <= LINE_CHAR_LIMIT {
        return trimmed.to_string();
    }
    let cut: String = trimmed.chars().take(LINE_CHAR_LIMIT).collect();
    format!("{cut}…")
}

/// Отдаёт строки файла с номерами — так модель может сослаться на место,
/// которое собирается править через `file_edit`.
pub fn read_lines(content: &str, offset: Option<usize>, limit: Option<usize>) -> String {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        return "Файл пустой".to_string();
    }
    let start = offset.unwrap_or(1).max(1).min(lines.len());
    let count = limit.unwrap_or(READ_LINE_LIMIT).clamp(1, READ_LINE_LIMIT);
    let end = (start - 1 + count).min(lines.len());
    let width = end.to_string().len();
    let mut out = String::new();
    for (i, line) in lines[start - 1..end].iter().enumerate() {
        let num = start + i;
        out.push_str(&format!("{num:>width$}| {}\n", ellipsize(line)));
    }
    if end < lines.len() {
        out.push_str(&format!(
            "…всего {} строк, показаны {start}–{end}. Продолжи с offset={}",
            lines.len(),
            end + 1
        ));
    }
    out.trim_end().to_string()
}

/// Заменяет фрагмент в тексте и сообщает, сколько замен сделано. `old` обязан
/// встречаться: иначе модель правила файл по памяти, а не по факту, и
/// молчаливая «успешная» правка недопустима.
pub fn apply_edit(
    content: &str,
    old: &str,
    new: &str,
    all: bool,
) -> Result<(String, usize), String> {
    if old.is_empty() {
        return Err("пустой фрагмент для замены".into());
    }
    let count = content.matches(old).count();
    if count == 0 {
        return Err(format!(
            "Фрагмент не найден: {}. Прочитай файл и возьми текст оттуда.",
            short_err(old, 80)
        ));
    }
    if count > 1 && !all {
        return Err(format!(
            "Фрагмент встречается {count} раз — уточни его или поставь all=true"
        ));
    }
    Ok(if all {
        (content.replace(old, new), count)
    } else {
        (content.replacen(old, new, 1), 1)
    })
}

/// Содержимое каталога с типами и размерами: одни имена ничего не говорят
/// модели о том, что перед ней.
#[cfg(test)]
pub(super) fn list_dir(path: &str) -> std::io::Result<String> {
    list_dir_with_paths(path, &mut Vec::new())
}

pub(super) fn list_dir_with_paths(
    path: &str,
    paths: &mut Vec<std::path::PathBuf>,
) -> std::io::Result<String> {
    let root = std::path::Path::new(path);
    let mut entries: Vec<(bool, u64, String, std::path::PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let meta = entry.metadata().ok();
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        entries.push((is_dir, size, name, entry.path()));
    }
    if entries.is_empty() {
        return Ok("Пусто".to_string());
    }
    // Каталоги вперёд, дальше по имени — предсказуемый порядок.
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    let total = entries.len();
    let list: Vec<String> = entries
        .iter()
        .take(FIND_LIMIT)
        .map(|(is_dir, size, name, path)| {
            paths.push(path.clone());
            if *is_dir {
                format!("{name}/")
            } else {
                format!("{name} ({} б)", size)
            }
        })
        .collect();
    let mut out = list.join("\n");
    if total > FIND_LIMIT {
        out.push_str(&format!("\n…всего {total} записей"));
    }
    Ok(out)
}

/// Обходит дерево и собирает только текстовые файлы разумного размера.
pub(super) fn walk_files<F>(root: &std::path::Path, mut visit: F) -> std::io::Result<()>
where
    F: FnMut(&std::path::Path) -> bool,
{
    pub(super) fn recurse<F>(
        dir: &std::path::Path,
        depth: usize,
        visit: &mut F,
    ) -> std::io::Result<()>
    where
        F: FnMut(&std::path::Path) -> bool,
    {
        if depth > 12 {
            return Ok(());
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => return Ok(()),
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                if should_skip_dir(&name) {
                    continue;
                }
                recurse(&path, depth + 1, visit)?;
            } else if !visit(&path) {
                return Ok(());
            }
        }
        Ok(())
    }
    recurse(root, 0, &mut visit)
}

/// Поиск подстроки в файле или дереве. Возвращает готовый отчёт для модели с
/// номерами строк: без них правка найденного места — угадывание.
pub fn search_in_path(root: &str, query: &str, context: usize) -> std::io::Result<String> {
    search_in_path_with_paths(root, query, context, &mut Vec::new())
}

pub(super) fn search_in_path_with_paths(
    root: &str,
    query: &str,
    context: usize,
    paths: &mut Vec<std::path::PathBuf>,
) -> std::io::Result<String> {
    if query.trim().is_empty() {
        return Ok(String::new());
    }
    let root_path = std::path::Path::new(root);
    let mut out = String::new();
    let mut hits = 0usize;

    let mut scan = |file: &std::path::Path| -> bool {
        let Ok(meta) = std::fs::metadata(file) else {
            return true;
        };
        if meta.len() > 2 * 1024 * 1024 {
            return true;
        }
        let Ok(content) = std::fs::read_to_string(file) else {
            return true;
        };
        let lines: Vec<&str> = content.lines().collect();
        let mut reported: Vec<usize> = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            if !line.contains(query) {
                continue;
            }
            if paths.last().is_none_or(|last| last != file) {
                paths.push(file.to_path_buf());
            }
            let file_label = display_path(file);
            if reported.is_empty() && !out.is_empty() {
                out.push('\n');
            }
            let from = i.saturating_sub(context);
            let to = (i + context + 1).min(lines.len());
            for (j, ctx_line) in lines[from..to].iter().enumerate() {
                let num = from + j + 1;
                if num == i + 1 && !reported.contains(&num) {
                    out.push_str(&format!("{}:{num}: {}\n", file_label, ellipsize(ctx_line)));
                } else if num != i + 1 {
                    out.push_str(&format!("{}:{num}-  {}\n", file_label, ellipsize(ctx_line)));
                }
            }
            if !reported.contains(&(i + 1)) {
                reported.push(i + 1);
            }
            hits += 1;
            if hits >= FIND_LIMIT {
                out.push_str(&format!("…остановился на {FIND_LIMIT} совпадениях\n"));
                return false;
            }
        }
        true
    };

    if root_path.is_file() {
        scan(root_path);
    } else {
        walk_files(root_path, &mut scan)?;
    }
    Ok(out.trim_end().to_string())
}

/// Простое сопоставление маски имени: `*`, `?` и `**` как «любая глубина».
pub(super) fn glob_match(pattern: &str, name: &str) -> bool {
    pub(super) fn inner(p: &[u8], n: &[u8]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            Some((b'*', rest)) => {
                // `**` схлопываем: для имён файлов этого достаточно.
                let rest = if rest.first() == Some(&b'*') {
                    &rest[1..]
                } else {
                    rest
                };
                if !rest.contains(&b'*') && !rest.contains(&b'?') {
                    // Хвост без своих звёздочек: он должен быть суффиксом.
                    // Иначе «*.rs» ошибочно матчил бы «main.rss».
                    return n.ends_with(rest);
                }
                (0..=n.len()).any(|skip| inner(rest, &n[skip..]))
            }
            Some((b'?', rest)) => !n.is_empty() && inner(rest, &n[1..]),
            Some((c, rest)) => n.first() == Some(c) && inner(rest, &n[1..]),
        }
    }
    inner(pattern.as_bytes(), name.as_bytes())
}

/// Поиск файлов по маске имени.
pub fn glob_in_path(root: &str, pattern: &str) -> std::io::Result<String> {
    glob_in_path_with_paths(root, pattern, &mut Vec::new())
}

pub(super) fn glob_in_path_with_paths(
    root: &str,
    pattern: &str,
    paths: &mut Vec<std::path::PathBuf>,
) -> std::io::Result<String> {
    let root_path = std::path::Path::new(root);
    let mut names = Vec::new();
    if root_path.is_file() {
        names.push((display_path(root_path), root_path.to_owned()));
    } else {
        walk_files(root_path, &mut |file: &std::path::Path| {
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let rel = display_path(file);
            // Сначала как есть. Если ничего не нашли — второй проход без учёта
            // регистра: пользователь говорит «найди readme», а файл README.
            if glob_match(pattern, &name) || glob_match(pattern, &rel) {
                names.push((rel, file.to_owned()));
            }
            names.len() < FIND_LIMIT
        })?;
        if names.is_empty() {
            let lower = pattern.to_lowercase();
            walk_files(root_path, &mut |file: &std::path::Path| {
                let name = file
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                let rel = display_path(file).to_lowercase();
                if glob_match(&lower, &name) || glob_match(&lower, &rel) {
                    names.push((display_path(file), file.to_owned()));
                }
                names.len() < FIND_LIMIT
            })?;
        }
    }
    names.sort();
    let (labels, ordered): (Vec<_>, Vec<_>) = names.into_iter().unzip();
    paths.extend(ordered);
    Ok(labels.join("\n"))
}

pub fn humanize_seconds(s: u64) -> String {
    if s < 60 {
        format!("{} {}", s, plural(s, "секунду", "секунды", "секунд"))
    } else if s < 3600 {
        let m = s / 60;
        let rem = s % 60;
        if rem == 0 {
            format!("{} {}", m, plural(m, "минуту", "минуты", "минут"))
        } else {
            format!(
                "{} {} {} {}",
                m,
                plural(m, "минуту", "минуты", "минут"),
                rem,
                plural(rem, "секунду", "секунды", "секунд")
            )
        }
    } else {
        let h = s / 3600;
        let m = (s % 3600) / 60;
        if m == 0 {
            format!("{} {}", h, plural(h, "час", "часа", "часов"))
        } else {
            format!(
                "{} {} {} {}",
                h,
                plural(h, "час", "часа", "часов"),
                m,
                plural(m, "минуту", "минуты", "минут")
            )
        }
    }
}

pub(super) fn plural(
    n: u64,
    one: &'static str,
    few: &'static str,
    many: &'static str,
) -> &'static str {
    if n % 10 == 1 && n % 100 != 11 {
        one
    } else if (2..=4).contains(&(n % 10)) && !(11..=14).contains(&(n % 100)) {
        few
    } else {
        many
    }
}
