//! Приложения macOS: алиасы, запуск, закрытие, AppleScript.
use crate::platform::COMMON_ALIASES;
use crate::platform::fuzzy_app_match;
use crate::platform::lookup_alias;
use crate::platform::process_matches;
use std::collections::HashMap;
use std::process::Command;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::Duration;
use std::time::Instant;

/// Частые русские названия → фрагмент настоящего имени приложения/процесса.
/// Пользователь говорит «сверни хром», а процесс называется «Google Chrome».
/// Остальное покрывает транслитерация («телеграм» → «telegram»).
pub(super) const APP_ALIASES: &[(&str, &str)] = &[
    ("браузер", "Safari"),
    ("сафари", "Safari"),
    ("музыка", "Music"),
    ("почта", "Mail"),
    ("мессенджер", "Messages"),
    ("сообщения", "Messages"),
    ("итерминал", "iTerm"),
    ("терминал", "Terminal"),
    ("калькулятор", "Calculator"),
    ("календарь", "Calendar"),
    ("заметки", "Notes"),
    ("карты", "Maps"),
    ("часы", "Clock"),
    ("напоминания", "Reminders"),
    ("фейстайм", "FaceTime"),
    ("фотографии", "Photos"),
    ("просмотр", "Preview"),
    ("настройки", "System Settings"),
];

/// Русское название из просьбы → каноничное имя, если оно есть в словарях
/// ОС и общем («гугл хром» → «Google Chrome»).
pub fn alias(word: &str) -> Option<&'static str> {
    lookup_alias(word, &[APP_ALIASES, COMMON_ALIASES])
}

// =========================================================================
// AppleScript
// =========================================================================

pub(crate) fn osascript(script: &str) -> Result<String, String> {
    // 1. Прямой путь: NSAppleScript в процессе Джарвиса. Системный запрос на
    //    автоматизацию приходит от самого приложения — его можно выдать один
    //    раз, и он действует на все последующие скрипты.
    if let Some(result) = crate::net::applescript::run(script) {
        return result.map(|out| out.trim().to_string());
    }

    // 2. Запасной путь: внешний osascript. Нужен, когда in-process режим
    //    отключён переменной окружения для отладки.
    match Command::new("osascript").args(["-e", script]).output() {
        Ok(out) if out.status.success() => {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() {
                format!(
                    "osascript завершился с кодом {}",
                    out.status.code().unwrap_or(-1)
                )
            } else {
                // В сообщении AppleScript первая строка — сам текст ошибки,
                // позиция вроде «36:82:» только мешает.
                let line = err.lines().next().unwrap_or(&err);
                match line.split_once(": ") {
                    Some((_, msg)) if !msg.is_empty() => msg.to_string(),
                    _ => line.to_string(),
                }
            })
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Отказ macOS на управление приложением почти всегда означает отсутствие
/// разрешения, а не поломку. Переводим типовые случаи на человеческий и
/// сразу подсказываем, где включить.
pub(crate) fn friendly_access_error(err: &str) -> String {
    let lower = err.to_lowercase();
    if lower.contains("assistive access") || lower.contains("assistiveaccess") {
        "macOS не разрешает управлять окнами. Системные настройки → Конфиденциальность и безопасность → Универсальный доступ — включи Jarvis".into()
    } else if lower.contains("send keystrokes") || lower.contains("not allowed to send") {
        "macOS не разрешает нажимать клавиши. Системные настройки → Конфиденциальность и безопасность → Универсальный доступ — включи Jarvis".into()
    } else if lower.contains("not authorized") || lower.contains("-1743") {
        "macOS не разрешает автоматизацию этого приложения. Системные настройки → Конфиденциальность и безопасность → Автоматизация — разреши Jarvis".into()
    } else if lower.contains("privilege violation") || lower.contains("-10004") {
        "macOS не даёт доступ к этому приложению. Системные настройки → Конфиденциальность и безопасность → Автоматизация — разреши Jarvis".into()
    } else if lower.contains("javascript")
        || lower.contains("applescript") && lower.contains("allow")
    {
        "В Safari выключен JavaScript из Apple Events. Включи: Safari → Настройки → \
         Дополнения → «Показывать функции для веб-разработчиков», затем меню \
         «Разработка» → «Разрешить JavaScript из Apple Events»"
            .into()
    } else if lower.contains("application isn't running") || lower.contains("-600") {
        "Приложение не запущено".into()
    } else {
        err.to_string()
    }
}

/// Отказ в автоматизации: одинаков для любого приложения, поэтому винить
/// конкретный браузер в нём нельзя — иначе пользователь пойдёт искать музыку
/// не там, где она играет.
pub(super) fn is_permission_error(err: &str) -> bool {
    let lower = err.to_lowercase();
    lower.contains("privilege violation")
        || lower.contains("-10004")
        || lower.contains("not authorized")
        || lower.contains("-1743")
}

/// Общая подсказка про автоматизацию: одна причина — одно объяснение.
pub(super) fn permission_hint() -> String {
    "macOS не даёт Jarvis управлять другими приложениями. Системные настройки → \
     Конфиденциальность и безопасность → Автоматизация — разреши Jarvis нужные \
     приложения (браузер и «Музыку»)"
        .to_string()
}

/// Экранирование строки для AppleScript-литерала.
pub(crate) fn applescript_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

// =========================================================================
// Приложения
// =========================================================================

/// Запущено ли приложение: pgrep по имени процесса, затем по пути главного
/// исполняемого файла бандла — у части приложений имя процесса не совпадает
/// с названием («Code» vs «Visual Studio Code»).
///
/// Искать просто `{name}.app` нельзя: `pgrep -f` матчит и аргументы, а внутри
/// бандла почти всегда висят фоновые расширения (`Notes.app/Contents/PlugIns/
/// …appex`) — из-за них закрытые Заметки считались «уже открытыми», и окно
/// не появлялось. Приложением считаем только главный исполняемый файл:
/// `…/{name}.app/Contents/MacOS/…`.
pub fn app_running(name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    let pgrep = |args: &[&str]| {
        Command::new("pgrep")
            .args(args)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    pgrep(&["-x", name]) || pgrep(&["-f", &format!("/{name}\\.app/Contents/MacOS/")])
}

/// Список установленных приложений: сканируем каталоги бандлов.
/// Результат кэшируется на минуту — установка приложения раз в сессию
/// не требует пересканирования на каждую просьбу.
pub(super) fn bundle_names() -> Vec<String> {
    pub(super) static CACHE: OnceLock<Mutex<Option<(Instant, Vec<String>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, names)) = guard.as_ref()
            && at.elapsed() < Duration::from_secs(60)
        {
            return names.clone();
        }
    }

    let mut bundles: Vec<String> = Vec::new();
    let mut roots: Vec<std::path::PathBuf> =
        vec!["/Applications".into(), "/System/Applications".into()];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(std::path::PathBuf::from(home).join("Applications"));
    }
    for root in &roots {
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let file = entry.file_name();
                if let Some(stem) = file.to_string_lossy().strip_suffix(".app") {
                    bundles.push(stem.to_string());
                }
            }
        }
    }
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), bundles.clone()));
    bundles
}

/// Настоящее установленное приложение по русской/приблизительной просьбе.
/// `None` — такого приложения нет: вызывающий код не должен подменять его
/// файлом, папкой или сайтом.
/// Каталог установленных приложений для контекста агента.
/// Записи базы приложений: на этой платформе пока каталог не собирается.
pub fn app_db_entries() -> Vec<(String, String, String)> {
    Vec::new()
}

pub fn app_catalog() -> Vec<String> {
    let mut names = bundle_names();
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
    let bundles = bundle_names();
    let find = |pred: &dyn Fn(&String) -> bool| -> Option<String> {
        bundles.iter().find(|b| pred(b)).cloned()
    };
    for variant in crate::platform::name_variants(want) {
        let hit = find(&|b| b.to_lowercase() == variant.to_lowercase())
            .or_else(|| find(&|b| process_matches(b, &variant)))
            .or_else(|| alias(&variant).and_then(|target| find(&|b| process_matches(b, target))))
            // Нечёткий подбор последним: «энкубик слайсер некст» →
            // AnycubicSlicerNext. Точное вхождение транслита тут не работает —
            // слова просьбы и имя бандла различаются буквами (slaiser/slicer).
            .or_else(|| fuzzy_app_match(&variant, &bundles));
        if hit.is_some() {
            return hit;
        }
    }
    None
}

/// Настоящее имя приложения по русской/приблизительной просьбе: ищем по
/// каталогам приложений («хром» → «Google Chrome»). Ничего не нашлось —
/// возвращаем как есть: `open -a` честно сообщит, что приложения нет.
/// Положительные результаты кэшируются: имена бандлов за сессию не меняются.
pub fn app_resolve(name: &str) -> String {
    let want = name.trim();
    if want.is_empty() {
        return want.to_string();
    }

    pub(super) static RESOLVED: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let cache = RESOLVED.get_or_init(|| Mutex::new(HashMap::new()));
    let key = want.to_lowercase();
    if let Some(hit) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return hit.clone();
    }

    let result = match app_lookup(want) {
        Some(b) => {
            cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, b.clone());
            b
        }
        None => want.to_string(),
    };
    result
}

/// Открывает приложение. `Ok` — уже открыто или открылось (подтверждено
/// процессом); `Err` — честная причина.
pub fn app_open(name: &str) -> Result<String, String> {
    let name = app_resolve(name);
    let was_running = app_running(&name);
    // `open -a` и запускает закрытое приложение, и выводит на передний план
    // запущенное: окно закрывают, процесс живёт — «уже открыт» без окна
    // оставлял бы пользователя с пустым экраном (как на Linux: просьба
    // «открой» при запущенном приложении значит «покажи окно»).
    match Command::new("open").args(["-a", &name]).status() {
        Ok(s) if s.success() => {
            // Статус «ок» ещё не гарантия: ждём появления процесса до 3 сек.
            for _ in 0..6 {
                if app_running(&name) {
                    return Ok(if was_running {
                        format!("{name} уже открыт — вывел на передний план")
                    } else {
                        format!("Открыл {name}")
                    });
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            Err(format!(
                "Не удалось открыть {name}: приложение не запустилось"
            ))
        }
        Ok(_) => Err(format!("Не удалось открыть {name}: приложение не найдено")),
        Err(e) => Err(format!("Не удалось открыть {name}: {e}")),
    }
}

/// Просит приложение закрыться — без ожидания.
///
/// Ключевой момент: `osascript ... to quit` нельзя ждать. Premiere с
/// несохранённым проектом показывает модальное окно и не завершается, а
/// `output()` висит до бесконечности — голосовой ассистент при этом молчит и
/// выглядит сломанным. Поэтому запрос отправляется в фоне и не блокирует.
/// `false` — приложение не запущено, закрывать нечего.
pub fn app_quit(name: &str) -> bool {
    let requested = name.trim();
    if requested.is_empty() {
        return false;
    }
    // «Закрой телеграм» → настоящий бандл Telegram, иначе AppleScript
    // ищет приложение с русским именем и молча ничего не делает.
    let resolved = app_lookup(requested)
        .or_else(|| alias(requested).map(str::to_string))
        .unwrap_or_else(|| requested.to_string());
    let app = resolved.trim();
    if app.is_empty() || !app_running(app) {
        return false;
    }
    println!("🛑 Закрываю: {app}");

    // Имя приложения — из пользовательской речи, значит может содержать
    // кавычки: без экранирования скрипт разваливается (или хуже —
    // выполняет то, что модель подставила).
    let script = format!("tell application \"{}\" to quit", applescript_escape(app));
    if let Err(e) = Command::new("osascript")
        .args(["-e", &script])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        eprintln!("⚠️ Не удалось отправить запрос на выход {app}: {e}");
        return false;
    }
    true
}

// =========================================================================
// Окна
// =========================================================================

/// Найти процесс по имени. Модель пишет «терминал», а процесс называется
/// `Terminal`, пользователь говорит «хром», а процесс — `Google Chrome`:
/// сначала точное совпадение, затем вхождение, затем словарь русских
/// названий и транслитерация.
/// `Err` — не удалось даже спросить System Events (например, нет разрешения
/// на автоматизацию): такую причину нельзя выдавать за «приложение не найдено»,
/// иначе пользователь ищет опечатку вместо галочки в Системных настройках.
pub(super) fn find_process(name: &str) -> Result<Option<String>, String> {
    let want = name.trim();
    if want.is_empty() {
        return Ok(None);
    }
    let script = r#"tell application "System Events" to get name of every application process whose background only is false"#;
    let out = osascript(script)?;
    let names: Vec<String> = out
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let find = |pred: &dyn Fn(&String) -> bool| names.iter().find(|n| pred(n)).cloned();
    // Точное совпадение важнее вхождения: «Safari» и «Safari Technology
    // Preview» — разные приложения, и пользователь просил первое. Падежные
    // формы («телеграма», «хрома») проверяем отдельными вариантами.
    for variant in crate::platform::name_variants(want) {
        let hit = find(&|n| n.to_lowercase() == variant.to_lowercase())
            .or_else(|| find(&|n| n.to_lowercase().contains(&variant.to_lowercase())))
            .or_else(|| alias(&variant).and_then(|target| find(&|n| process_matches(n, target))))
            .or_else(|| find(&|n| process_matches(n, &variant)))
            .or_else(|| fuzzy_app_match(&variant, &names));
        if hit.is_some() {
            return Ok(hit);
        }
    }
    Ok(None)
}

pub(super) fn active_process() -> Result<Option<String>, String> {
    let out = osascript(
        r#"tell application "System Events" to get name of first application process whose frontmost is true"#,
    )?;
    let name = out.trim().to_string();
    Ok((!name.is_empty() && name != "System Events").then_some(name))
}

/// Рабочая область экрана — для «развернуть на весь экран».
pub(super) fn screen_bounds() -> Option<(i32, i32, i32, i32)> {
    let out = osascript(r#"tell application "Finder" to get bounds of window of desktop"#).ok()?;
    let nums: Vec<i32> = out
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    match nums.as_slice() {
        [x1, y1, x2, y2] => Some((*x1, *y1, *x2, *y2)),
        _ => None,
    }
}

/// Имя процесса самого Джарвиса (jarvis-app / jarvis-cli).
pub(super) fn own_process_name() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    exe.file_stem()?.to_str().map(|s| s.to_string())
}
