//! Приложения Linux: алиасы, .desktop-записи, запуск и закрытие.
use std::process::Command;
use std::time::Duration;
use std::time::Instant;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::path::Path;
use std::process::Stdio;
use crate::platform::COMMON_ALIASES;
use super::windows::class_words;
use super::windows::comm15;
use crate::platform::command_exists;
use crate::platform::fuzzy_app_match;
use crate::platform::lookup_alias;
use super::windows::proc_alive_exact;
use crate::platform::process_matches;
use super::windows::wmctrl_windows;

pub(super) const APP_ALIASES: &[(&str, &str)] = &[
    ("браузер", "Firefox"),
    ("терминал", "Terminal"),
    ("файлы", "Files"),
    ("калькулятор", "Calculator"),
    ("редактор", "Text Editor"),
    ("монитор", "System Monitor"),
    ("музыка", "Rhythmbox"),
];

pub fn alias(word: &str) -> Option<&'static str> {
    lookup_alias(word, &[APP_ALIASES, COMMON_ALIASES])
}

// =========================================================================
// Оболочка запуска утилит
// =========================================================================

pub(super) fn run(bin: &str, args: &[&str]) -> Result<String, String> {
    match Command::new(bin).args(args).output() {
        Ok(out) if out.status.success() => {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let line = err.lines().next().unwrap_or("").to_string();
            Err(if line.is_empty() {
                format!(
                    "{bin} завершился с кодом {}",
                    out.status.code().unwrap_or(-1)
                )
            } else {
                line
            })
        }
        Err(e) => Err(e.to_string()),
    }
}

pub(super) fn run_ok(bin: &str, args: &[&str]) -> bool {
    run(bin, args).is_ok()
}

pub(super) fn in_wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

// =========================================================================
// Приложения: .desktop-файлы и процессы
// =========================================================================

/// Запущено ли приложение с таким именем: точное совпадение имени процесса,
/// затем вхождение в полную строку запуска (`pgrep -f`).
pub fn app_running(name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    let pgrep = |args: &[&str]| {
        Command::new("pgrep")
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    pgrep(&["-x", name]) || pgrep(&["-f", name])
}

/// Запись .desktop: как приложение называется и чем запускается.
#[derive(Clone, Debug)]
pub(super) struct DesktopApp {
    /// Идентификатор для gtk-launch (имя файла без .desktop).
    id: String,
    /// Полный путь к файлу — запасной путь запуска через gio.
    path: String,
    /// Отображаемое имя (Name[ru] или Name).
    pub(super) name: String,
    /// Имя исполняемого файла из Exec (@@@ — не разобрали).
    pub(super) exec_bin: String,
    /// Категория TerminalEmulator: универсальный признак эмулятора
    /// терминала — работает для любого терминала с любым названием.
    pub(super) terminal: bool,
}

/// Каталоги .desktop: системные, пользовательские и экспорт Flatpak/Snap.
pub(super) fn desktop_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = vec![
        "/usr/share/applications".into(),
        "/usr/local/share/applications".into(),
        "/var/lib/flatpak/exports/share/applications".into(),
        "/var/lib/snapd/desktop/applications".into(),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let home = std::path::PathBuf::from(home);
        dirs.push(home.join(".local/share/applications"));
        dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
    }
    dirs
}

/// Разбор .desktop-файла: Name/Name[ru], Exec (берём первое слово до %-кода),
/// отбрасываем Hidden и NoDisplay — это служебные записи, не приложения.
pub(super) fn parse_desktop(path: &Path, id: &str) -> Option<DesktopApp> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut name: Option<String> = None;
    let mut name_ru: Option<String> = None;
    let mut exec: Option<String> = None;
    let mut hidden = false;
    let mut no_display = false;
    let mut is_application = false;
    let mut categories = String::new();

    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "Name" => name = Some(value.to_string()),
            "Name[ru]" => name_ru = Some(value.to_string()),
            "Exec" => exec = Some(value.to_string()),
            "Type" => is_application = value == "Application",
            "Hidden" => hidden = value.eq_ignore_ascii_case("true"),
            "NoDisplay" => no_display = value.eq_ignore_ascii_case("true"),
            "Categories" => categories = value.to_string(),
            _ => {}
        }
    }

    if hidden || no_display || !is_application {
        return None;
    }
    let name = name_ru.or(name)?;
    // Служебные записи без собственного окна (foot --server) в каталог
    // не попадают: модель выбирает из списка и «Foot Server» для неё —
    // правдоподобный терминал, но окна он не создаёт (реальный случай).
    let exec_low = exec.as_deref().unwrap_or_default().to_lowercase();
    let name_low = name.to_lowercase();
    let bin_low = exec_low.split_whitespace().next().unwrap_or_default();
    if exec_low.contains("--server")
        || exec_low.contains("--daemon")
        || bin_low.ends_with("-server")
        || bin_low.ends_with("-daemon")
        || name_low
            .split_whitespace()
            .any(|w| w == "server" || w == "daemon" || w == "сервер")
    {
        return None;
    }
    let exec_bin = exec.as_deref().and_then(exec_binary).unwrap_or_default();
    Some(DesktopApp {
        id: id.to_string(),
        path: path.to_string_lossy().to_string(),
        name,
        exec_bin,
        terminal: categories
            .split(';')
            .any(|c| c.trim() == "TerminalEmulator"),
    })
}

/// Первое исполняемое слово Exec. Пропускает `env` и присваивания
/// `VAR=значение` (так собраны .desktop у многих GNOME-приложений),
/// снимает кавычки.
pub(super) fn exec_binary(exec: &str) -> Option<String> {
    let mut words = exec.split_whitespace().map(|w| w.trim_matches('"'));
    let first = words.next()?;
    if first == "env" {
        for w in words {
            if !w.contains('=') && !w.starts_with('%') {
                return Some(w.to_string());
            }
        }
        return None;
    }
    Some(first.to_string())
}

/// Установленные приложения из .desktop-каталогов. Кэш на минуту: список
/// читается при каждом распознавании имени, а меняется редко.
pub(super) fn desktop_apps() -> Vec<DesktopApp> {
    pub(super) static CACHE: OnceLock<Mutex<Option<(Instant, Vec<DesktopApp>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, apps)) = guard.as_ref()
            && at.elapsed() < Duration::from_secs(60)
        {
            return apps.clone();
        }
    }

    let mut apps = Vec::new();
    for dir in desktop_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.file_name();
            let fname = file.to_string_lossy();
            let Some(id) = fname.strip_suffix(".desktop") else {
                continue;
            };
            if let Some(app) = parse_desktop(&entry.path(), id) {
                apps.push(app);
            }
        }
    }
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), apps.clone()));
    apps
}

/// Найти приложение по русской/приблизительной просьбе: точное имя, потом
/// сопоставление с транслитерацией, потом словарь, потом нечётко по смыслу.
pub(super) fn find_desktop_app(want: &str) -> Option<DesktopApp> {
    let apps = desktop_apps();
    // Терминал — категория, а не имя: «открой терминал» резолвится по
    // установленным эмуляторам. Без этого модель в каталоге видит Foot,
    // не связывает его с «терминалом» и выбирает правдоподобный мусор
    // (реальный случай: вместо терминала открывался Docker).
    if crate::platform::is_terminal_request(want) {
        let names: Vec<String> = apps.iter().map(|a| a.name.clone()).collect();
        let by_category: Vec<String> = apps
            .iter()
            .filter(|a| a.terminal)
            .map(|a| a.name.clone())
            .collect();
        if let Some(name) = crate::platform::terminal_app_name(&names, &by_category) {
            if let Some(app) = apps.iter().find(|a| a.name == name) {
                return Some(app.clone());
            }
        }
    }
    let exact = |pred: &dyn Fn(&DesktopApp) -> bool| apps.iter().find(|a| pred(a)).cloned();
    for variant in crate::platform::name_variants(want) {
        let hit = exact(&|a| a.name.eq_ignore_ascii_case(&variant))
            .or_else(|| exact(&|a| process_matches(&a.name, &variant)))
            .or_else(|| {
                alias(&variant).and_then(|target| {
                    exact(&|a| process_matches(&a.name, target))
                        .or_else(|| exact(&|a| process_matches(&a.exec_bin, target)))
                })
            })
            .or_else(|| {
                // Совпадение по имени бинарника: «код» → Exec=code.
                exact(&|a| process_matches(&a.exec_bin, &variant))
            })
            .or_else(|| {
                let names: Vec<String> = apps.iter().map(|a| a.name.clone()).collect();
                fuzzy_app_match(&variant, &names)
                    .and_then(|hit| apps.iter().find(|a| a.name == hit).cloned())
            });
        if hit.is_some() {
            return hit;
        }
    }
    None
}

/// Текущий браузер по умолчанию (desktop id), если xdg-settings отвечает.
pub(super) fn default_browser_desktop() -> Option<String> {
    run("xdg-settings", &["get", "default-web-browser"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Открывает приложение: gtk-launch по desktop id, gio launch по файлу,
/// затем честная попытка запуска по имени. `Ok` — открылось (процесс
/// появился), `Err` — что именно не вышло.
pub fn app_open(name: &str) -> Result<String, String> {
    let want = name.trim();
    if want.is_empty() {
        return Err("Пустое имя приложения".to_string());
    }

    // «Открой браузер» — системный браузер по умолчанию, а не Firefox вслепую.
    if crate::text::compact_name(want) == "браузер" {
        if let Some(desktop) = default_browser_desktop() {
            let display = desktop.trim_end_matches(".desktop").to_string();
            if command_exists("gtk-launch") && run_ok("gtk-launch", &[&desktop]) {
                return Ok(format!("Открыл {display}"));
            }
            return Err(format!(
                "Не удалось запустить браузер по умолчанию ({desktop}): нет gtk-launch"
            ));
        }
    }

    // Разрешаем имя в .desktop-запись — по ней и запускаем.
    let entry = find_desktop_app(want);
    let display = entry
        .as_ref()
        .map(|a| a.name.clone())
        .unwrap_or_else(|| want.to_string());
    let probe = entry
        .as_ref()
        .map(|a| a.exec_bin.clone())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| want.to_string());
    // pgrep ищет по имени процесса (comm), а в Exec бывает полный путь:
    // /usr/bin/firefox → firefox, иначе точное совпадение не находится.
    let probe_name = Path::new(&probe)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| probe.clone());

    // Приложение уже запущено — это не повод отказывать: просьба «открой»
    // в этом случае означает НОВОЕ ОКНО. Запускаем ещё раз и подтверждаем
    // счётом окон: появилось — честное «открыл новое окно», нет — честное
    // «уже открыт, новое окно не появилось».
    let was_running = proc_alive_exact(&probe_name) || app_running(&display);
    let windows_before = if was_running {
        window_count_for(&display, &probe_name)
    } else {
        0
    };

    // Запуск НЕ через run()/output(): запущенное приложение наследует
    // pipe stdout и держит его открытым — Command::output() ждал бы EOF
    // вечно. Null-потоки + spawn: «запущено» проверяет pgrep следом.
    let launched = match &entry {
        Some(app) if command_exists("gtk-launch") => Command::new("gtk-launch")
            .arg(&app.id)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok(),
        Some(app) if command_exists("gio") => Command::new("gio")
            .args(["launch", &app.path])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok(),
        _ => false,
    } || command_exists(&probe)
        && Command::new(&probe)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok();

    if !launched {
        return match entry {
            Some(app) => Err(format!(
                "Не удалось открыть {}: gtk-launch и gio не сработали",
                app.name
            )),
            None => Err(format!(
                "Не удалось открыть {want}: приложение не найдено среди установленных"
            )),
        };
    }

    // Статус запуска — ещё не гарантия: ждём появления процесса до 3 сек.
    for _ in 0..6 {
        if proc_alive_exact(&probe_name) {
            if !was_running {
                return Ok(format!("Открыл {display}"));
            }
            // Уже запущено: ждём новое окно до 3 сек, итог — по факту.
            for _ in 0..6 {
                std::thread::sleep(Duration::from_millis(500));
                if window_count_for(&display, &probe_name) > windows_before {
                    return Ok(format!("Открыл новое окно {display}"));
                }
            }
            return Ok(format!(
                "{display} уже был открыт — новое окно не появилось"
            ));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err(format!(
        "Не удалось открыть {display}: приложение не запустилось"
    ))
}

/// Сколько открытых окон принадлежит приложению (по имени и процессу).
/// Наблюдение идёт через Hyprland IPC на Wayland и wmctrl на X11.
pub(super) fn window_count_for(display: &str, probe: &str) -> usize {
    let Some(windows) = wmctrl_windows() else {
        return 0;
    };
    windows
        .iter()
        .filter(|w| {
            !w.title.trim().is_empty()
                && (process_matches(&w.class, display)
                    || process_matches(&w.class, probe)
                    || class_words(&w.class)
                        .iter()
                        .any(|c| process_matches(c, display) || process_matches(c, probe)))
        })
        .count()
}

/// Настоящее установленное приложение по русской/приблизительной просьбе.
/// `None` — такого приложения нет: подменять его файлом или сайтом нельзя.
/// Каталог установленных приложений для контекста агента: модель выбирает
/// из реального списка, а не выдумывает имена («Finder» на Linux).
/// Записи базы приложений: (имя, бинарь из Exec, id .desktop). Это и есть
/// «база данных приложений»: сканируется при старте, отдаётся модели в
/// промпт и пишется в JSON — быстро и без повторного обхода каталогов.
pub fn app_db_entries() -> Vec<(String, String, String)> {
    desktop_apps()
        .into_iter()
        .map(|a| (a.name, a.exec_bin.clone(), a.id))
        .collect()
}

/// Имена приложений с категорией TerminalEmulator — универсальный набор
/// терминалов, независимый от названий и оболочек.
pub fn terminal_category_names() -> Vec<String> {
    desktop_apps()
        .into_iter()
        .filter(|a| a.terminal)
        .map(|a| a.name)
        .collect()
}

pub fn app_catalog() -> Vec<String> {
    let mut names: Vec<String> = desktop_apps().into_iter().map(|a| a.name).collect();
    names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names.truncate(40);
    names
}

pub fn app_lookup(name: &str) -> Option<String> {
    let want = name.trim();
    if want.is_empty() {
        return None;
    }
    find_desktop_app(want).map(|app| app.name)
}

/// Имя приложения по русской/приблизительной просьбе (для быстрых путей).
/// Ничего не нашлось — возвращаем вход как есть.
pub fn app_resolve(name: &str) -> String {
    let want = name.trim();
    if want.is_empty() {
        return want.to_string();
    }
    match app_lookup(want) {
        Some(app) => app,
        None => match alias(want) {
            Some(target) => target.to_string(),
            None => want.to_string(),
        },
    }
}

/// Просит приложение закрыться: SIGTERM — вежливо, приложения успевают
/// сохранить состояние. `false` — процесс не найден.
pub fn app_quit(name: &str) -> bool {
    let requested = name.trim();
    if requested.is_empty() {
        return false;
    }
    // Для pkill нужно имя процесса (telegram-desktop), а не русское
    // отображаемое имя или «телеграм» из просьбы.
    let entry = find_desktop_app(requested);
    let display = entry
        .as_ref()
        .map(|a| a.name.clone())
        .unwrap_or_else(|| requested.to_string());
    let exec_path = entry
        .as_ref()
        .map(|a| a.exec_bin.trim().to_string())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| display.clone());
    let probe = Path::new(&exec_path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| exec_path.clone());
    if !app_running(&display) && !proc_alive_exact(&probe) {
        return false;
    }
    println!("🛑 Закрываю: {display}");
    // SIGTERM — вежливый сигнал. Комм процесса обрезается до 15 символов
    // (telegram-desktop → telegram-deskt), поэтому пробуем оба имени, а
    // для -f — полный путь из .desktop: -f по короткому слову цепляет
    // собственные процессы ассистента (bash с именем в аргументах).
    let _ = run_ok("pkill", &["-x", &probe])
        || run_ok("pkill", &["-x", &comm15(&probe)])
        || run_ok("pkill", &["-f", &exec_path])
        || run_ok("pkill", &["-f", &probe]);
    // Успех — не код возврата pkill, а исчезнувший процесс, проверенный
    // ТОЧНЫМ именем (comm), а не широким -f: последний матчит cmdline
    // самой цепочки ассистента и вечно «видит живой» процесс.
    for _ in 0..6 {
        if !proc_alive_exact(&probe) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    // Не ушли сами — SIGKILL, это и есть доведение до результата.
    let _ = run_ok("pkill", &["-9", "-x", &probe])
        || run_ok("pkill", &["-9", "-x", &comm15(&probe)])
        || run_ok("pkill", &["-9", "-f", &exec_path])
        || run_ok("pkill", &["-9", "-f", &probe]);
    for _ in 0..4 {
        if !proc_alive_exact(&probe) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    println!("⚠️ {display}: процесс не завершился после SIGTERM и SIGKILL");
    false
}
