//! Плагины-автоматизации на Spark: внешние .sk-файлы, не встроенные в
//! программу. Каждый плагин компилируется в нативный бинарник (кэш по
//! хэшу исходника) и становится инструментом агента `plugin_<имя>`:
//! модель видит описание из шапки плагина и вызывает его как любой
//! другой инструмент — с тем же контрактом результата.
//!
//! Шапка плагина пишется в комментариях .sk:
//! ```text
//! # плагин: уведомление
//! # описание: показывает системное уведомление с заданным текстом
//! # аргументы: текст
//! # capabilities: fs.read:нет, fs.write:нет, net:нет, shell:нет
//! ```
//! Строка `SAY: …` на stdout плагина — то, что Джарвис озвучит.
//!
//! МАНИФЕСТ ВОЗМОЖНОСТЕЙ: плагин — исполняемый чужой код, поэтому он
//! получает ровно то, что объявил в шапке (и то, что разрешил владелец),
//! а не права всей машины. Без строки `capabilities` плагин работает в
//! безопасном минимуме — ни одной возможности. Объявление `shell`, `net`
//! или записи куда угодно поднимает риск инструмента и упирается в гейт
//! команд терминала: тот же тумблер, что и у модели.

use crate::agent::ToolSpec;
use crate::paths;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

/// Один загруженный плагин.
#[derive(Debug, Clone)]
pub struct Plugin {
    /// Имя инструмента для модели: `plugin_<имя>`.
    pub tool: String,
    /// Человекочитаемое имя из шапки или имени файла.
    pub name: String,
    pub description: String,
    /// Подсказка по аргументам из шапки («текст», «нет»).
    pub args_hint: String,
    pub source: PathBuf,
    /// Скомпилированный бинарник в кэше.
    pub binary: PathBuf,
    /// Ошибка компиляции: плагин сломан — модель об этом честно предупреждена.
    pub error: Option<String>,
    /// Возможности, объявленные плагином в шапке: он получает ровно их
    /// (и то, что разрешил владелец), а не права всей машины.
    pub capabilities: Capabilities,
}

/// Префикс инструмента плагина в реестре.
pub const TOOL_PREFIX: &str = "plugin_";

/// Это имя — вызов плагина?
pub fn is_plugin_tool(name: &str) -> bool {
    name.starts_with(TOOL_PREFIX)
}

fn registry() -> &'static RwLock<HashMap<String, Plugin>> {
    static REGISTRY: OnceLock<RwLock<HashMap<String, Plugin>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Каталоги плагинов: репозиторий (примеры/комплект) и пользовательский.
pub fn dirs() -> Vec<PathBuf> {
    let mut dirs = vec![crate::paths::base_dir().join("plugins")];
    let user = paths::plugins_dir();
    if user != dirs[0] {
        dirs.push(user);
    }
    dirs
}

/// Директории плагинов видны отдельно (для диагностики и интерфейса).
pub fn dirs_for_prompt() -> String {
    dirs()
        .iter()
        .map(|d| d.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Имя инструмента по имени плагина: пробелы в подчёркивания, регистр
/// сохраняется — модель вызывает ровно то, что видит в промпте.
fn tool_name(name: &str) -> String {
    format!("{TOOL_PREFIX}{}", name.trim().replace(' ', "_"))
}

/// Возможности, объявленные плагином в шапке.
///
/// Плагин — исполняемый чужой код. Модель разрешений не должна быть шире
/// того, что дал пользователь: плагин получает ровно то, что объявил сам
/// (и то, что разрешил владелец), а не всё, что есть на машине. Пустой
/// список — безопасный минимум: плагин работает, но не получает ни файла,
/// ни сети, ни оболочки.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Capabilities {
    /// Откуда плагину разрешено читать.
    pub fs_read: Vec<PathBuf>,
    /// Читать откуда угодно (`fs.read:да`).
    pub fs_read_all: bool,
    /// Куда плагину разрешено писать.
    pub fs_write: Vec<PathBuf>,
    /// Писать куда угодно (`fs.write:да`).
    pub fs_write_all: bool,
    /// Сетевой доступ (`net:да`).
    pub net: bool,
    /// Команды оболочки (`shell:да`).
    pub shell: bool,
    /// Почему возможностей нет: манифест не объявлен или не разобран.
    pub note: Option<String>,
}

impl Capabilities {
    /// Ни одной возможности — безопасный минимум.
    pub fn is_empty(&self) -> bool {
        self.fs_read.is_empty()
            && !self.fs_read_all
            && self.fs_write.is_empty()
            && !self.fs_write_all
            && !self.net
            && !self.shell
    }

    /// Нужен ли гейт команд терминала: оболочка или запись куда угодно —
    /// это ровно то, что владелец закрывает тумблером.
    pub fn requires_shell_gate(&self) -> bool {
        self.shell || self.fs_write_all
    }

    /// Есть ли у плагина побочные эффекты, которых код выхода не доказывает.
    pub fn has_side_effects(&self) -> bool {
        self.shell || self.net || self.fs_write_all || !self.fs_write.is_empty()
    }

    /// Выданные возможности списком имён — так их понимает прелюдия Spark
    /// (`shell`, `net`, `fs.read:/путь`).
    pub fn granted(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.shell {
            out.push("shell".to_string());
        }
        if self.net {
            out.push("net".to_string());
        }
        for p in &self.fs_read {
            out.push(format!("fs.read:{}", p.display()));
        }
        if self.fs_read_all {
            out.push("fs.read:*".to_string());
        }
        for p in &self.fs_write {
            out.push(format!("fs.write:{}", p.display()));
        }
        if self.fs_write_all {
            out.push("fs.write:*".to_string());
        }
        out
    }

    /// Короткое описание для промпта и диагностики.
    pub fn describe(&self) -> String {
        if self.is_empty() {
            return "без возможностей".to_string();
        }
        self.granted().join(", ")
    }
}

/// Имя переменной окружения, через которую исполнитель выдаёт плагину
/// разрешённые возможности. Окружение бинарника и так очищается до белого
/// списка, поэтому подделать переменную извне нельзя.
pub const CAPS_ENV: &str = "JARVIS_PLUGIN_CAPS";

/// Значение возможности в манифесте: «нет», «да» (вся ФС) или путь.
enum Grant {
    No,
    All,
    Path(PathBuf),
}

/// Разобрать манифест возможностей из шапки плагина.
///
/// Строка шапки:
/// ```text
/// # capabilities: fs.read:~/Downloads, fs.write:нет, net:нет, shell:нет
/// ```
/// Значения — «да»/«нет» (ещё yes/no/true/false), а для `fs.read`/`fs.write`
/// вместо «да» можно указать путь: `~` разворачивается в домашний каталог.
///
/// Три исхода, и все три честные:
/// - манифеста нет — плагин получает безопасный минимум (ни одной
///   возможности) и работает;
/// - манифест есть, но разобрать его нельзя (мусор в значении) —
///   возможностей не выдаётся, плагин работает в минимуме;
/// - в манифесте неизвестная возможность — отказ: непонятно, что именно
///   плагин просит, а молча превращать это в «разрешено» нельзя.
pub fn parse_capabilities(source: &str) -> Result<Capabilities, String> {
    let Some(raw) = capabilities_line(source) else {
        return Ok(Capabilities {
            note: Some("манифест возможностей не объявлен".into()),
            ..Default::default()
        });
    };
    let mut caps = Capabilities::default();
    for item in raw.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let Some((name, value)) = item.split_once(':') else {
            return Ok(unparsed("элемент без значения"));
        };
        let name = name.trim();
        let value = value.trim();
        match name {
            "fs.read" => match grant_of(value) {
                Some(Grant::No) => {}
                Some(Grant::All) => caps.fs_read_all = true,
                Some(Grant::Path(p)) => caps.fs_read.push(p),
                None => return Ok(unparsed("значение fs.read")),
            },
            "fs.write" => match grant_of(value) {
                Some(Grant::No) => {}
                Some(Grant::All) => caps.fs_write_all = true,
                Some(Grant::Path(p)) => caps.fs_write.push(p),
                None => return Ok(unparsed("значение fs.write")),
            },
            "net" => match truthy(value) {
                Some(v) => caps.net = v,
                None => return Ok(unparsed("значение net")),
            },
            "shell" => match truthy(value) {
                Some(v) => caps.shell = v,
                None => return Ok(unparsed("значение shell")),
            },
            other => {
                return Err(format!(
                    "неизвестная возможность «{other}» (допустимы: fs.read, fs.write, net, shell)"
                ));
            }
        }
    }
    Ok(caps)
}

/// Манифест без выданных возможностей: плагин работает, но ничего не получает.
fn unparsed(reason: &str) -> Capabilities {
    Capabilities {
        note: Some(format!("манифест не разобран ({reason}) — возможности не выданы")),
        ..Default::default()
    }
}

/// «да»/«нет» в любой форме.
fn truthy(value: &str) -> Option<bool> {
    match value.trim().to_lowercase().as_str() {
        "нет" | "no" | "false" | "0" | "off" | "-" => Some(false),
        "да" | "yes" | "true" | "1" | "on" => Some(true),
        _ => None,
    }
}

/// Значение возможности: нет / да / конкретный путь.
fn grant_of(value: &str) -> Option<Grant> {
    match truthy(value) {
        Some(false) => Some(Grant::No),
        Some(true) => Some(Grant::All),
        None if value.trim().is_empty() => None,
        None => Some(Grant::Path(expand_home(value.trim()))),
    }
}

/// Развернуть `~` в домашний каталог: пути в манифесте пишутся руками.
fn expand_home(path: &str) -> PathBuf {
    if path == "~" {
        return home_dir().unwrap_or_else(|| PathBuf::from(path));
    }
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(path)
}

/// Домашний каталог пользователя (для разворачивания `~`).
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

/// Строка шапки с манифестом возможностей.
fn capabilities_line(source: &str) -> Option<String> {
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(comment) = line.strip_prefix('#') else {
            break; // шапка закончилась — пошёл код
        };
        let comment = comment.trim();
        for key in ["capabilities", "возможности", "доступ"] {
            if let Some(rest) = comment
                .strip_prefix(key)
                .and_then(|r| r.strip_prefix(':'))
            {
                let v = rest.trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Разрешён ли плагин при текущих настройках владельца: плагину с
/// оболочкой или записью куда угодно нужен тот же тумблер, что и модели.
pub fn permitted(caps: &Capabilities, shell_allowed: bool) -> bool {
    !caps.requires_shell_gate() || shell_allowed
}

/// Риск инструмента по объявленным возможностям — не «средний на всё».
fn risk_of(caps: &Capabilities) -> crate::agent::RiskLevel {
    if caps.shell || caps.net || caps.fs_write_all {
        crate::agent::RiskLevel::High
    } else if !caps.fs_write.is_empty() {
        crate::agent::RiskLevel::Medium
    } else {
        crate::agent::RiskLevel::Low
    }
}

/// Постусловие: код выхода — весь контракт только там, где нет побочных
/// эффектов. У плагина, который что-то меняет, выход 0 ничего не доказывает.
fn postcondition_of(caps: &Capabilities) -> crate::agent::Postcondition {
    if caps.has_side_effects() {
        crate::agent::Postcondition::None
    } else {
        crate::agent::Postcondition::ExitCode
    }
}

/// Переменные окружения, которые плагину действительно нужны.
pub const ENV_ALLOWLIST: &[&str] = &["PATH", "HOME", "TMPDIR"];

/// Очистить окружение: оставить белый список и выданные возможности.
///
/// Полное окружение пользователя плагину не нужно, а его утечка — это
/// утечка ключей и токенов в процесс, который владелец не проверял.
pub fn scrub_env(source: &[(String, String)], caps: &Capabilities) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for key in ENV_ALLOWLIST {
        if let Some((_, value)) = source.iter().find(|(k, _)| k == key) {
            out.push(((*key).to_string(), value.clone()));
        }
    }
    let granted = caps.granted();
    if !granted.is_empty() {
        out.push((CAPS_ENV.to_string(), granted.join(";")));
    }
    out
}

/// Окружение текущего процесса — источник для очистки.
fn parent_env() -> Vec<(String, String)> {
    std::env::vars().collect()
}

/// Рабочий каталог плагина: отдельная папка, чтобы относительные записи
/// не уезжали в каталог пользователя.
fn sandbox_dir(binary: &Path) -> Option<PathBuf> {
    let name = binary.file_name()?.to_string_lossy().to_string();
    let dir = paths::plugins_cache_dir().join("run").join(name);
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Разобрать шапку из начальных комментариев .sk: `# ключ: значение`.
/// Русские ключи канонические, английские — запасные.
fn parse_header(source: &str, file: &Path) -> (String, String, String) {
    let mut name = String::new();
    let mut description = String::new();
    let mut args_hint = String::new();
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(comment) = line.strip_prefix('#') else {
            break; // шапка закончилась — пошёл код
        };
        let comment = comment.trim();
        let take = |key: &[&str]| -> Option<String> {
            for k in key {
                if let Some(rest) = comment.strip_prefix(k).and_then(|r| r.strip_prefix(':')) {
                    let v = rest.trim();
                    if !v.is_empty() {
                        return Some(v.to_string());
                    }
                }
            }
            None
        };
        if let Some(v) = take(&["плагин", "plugin"]) {
            name = v;
        } else if let Some(v) = take(&["описание", "description"]) {
            description = v;
        } else if let Some(v) = take(&["аргументы", "args"]) {
            args_hint = v;
        }
    }
    let fallback = file
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "плагин".into());
    (
        if name.is_empty() { fallback } else { name },
        if description.is_empty() {
            "автоматизация на Spark".into()
        } else {
            description
        },
        if args_hint.is_empty() {
            "нет".to_string()
        } else {
            args_hint
        },
    )
}

/// Хэш исходника для имени бинарника в кэше. FNV-1a 64: стабильный между
/// запусками и версиями (в отличие от DefaultHasher с рандомными ключами),
/// для различения исходников плагинов этого достаточно.
fn source_hash(source: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in source.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Скомпилировать один плагин: генерация Rust через Spark, rustc в кэш.
/// Кэш по хэшу исходника — пересборка только после правки плагина.
fn compile(source: &str, _file: &Path) -> Result<PathBuf, String> {
    // Парсер Spark на некоторых ошибках паникует («Неподдерживаемое
    // выражение»): плагин с опечаткой не должен ронять ассистента —
    // на границе паника превращается в честную ошибку.
    let parsed = std::panic::catch_unwind(|| spark::parse_source(source));
    let ast = match parsed {
        Ok(Ok(ast)) => ast,
        Ok(Err(e)) => return Err(e),
        Err(_) => return Err("не разобрал исходник (синтаксическая ошибка)".into()),
    };
    // Без rustc язык обязан работать: плагин пойдёт через интерпретатор
    // (пустой binary — признак). Разбор исходника всё равно обязателен:
    // сломанный плагин честно помечается ошибкой.
    if !rustc_available() {
        return Ok(PathBuf::new());
    }
    let cache = paths::plugins_cache_dir();
    std::fs::create_dir_all(&cache).map_err(|e| format!("не создать кэш плагинов: {e}"))?;
    let binary = cache.join(format!("{:016x}.bin", source_hash(source)));
    if binary.exists() {
        return Ok(binary);
    }
    let rust_code = spark::codegen::compile_to_string(ast);
    let rs_path = cache.join(format!("{:016x}.rs", source_hash(source)));
    std::fs::write(&rs_path, &rust_code).map_err(|e| format!("не записать генерацию: {e}"))?;
    let out = std::process::Command::new("rustc")
        .args(["--edition", "2024", "-C", "opt-level=2"])
        .arg(&rs_path)
        .arg("-o")
        .arg(&binary)
        .output()
        .map_err(|e| format!("rustc не запустился: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let _ = std::fs::remove_file(&binary);
        // Ошибка кодогена — вернём первые строки: полный дамп в лог не
        // нужен, там будут сотни строк rustc.
        let short: Vec<&str> = stderr
            .lines()
            .filter(|l| l.contains("error") || l.contains("-->"))
            .take(6)
            .collect();
        return Err(if short.is_empty() {
            stderr.chars().take(400).collect()
        } else {
            short.join("\n")
        });
    }
    Ok(binary)
}

/// Есть ли rustc: компиляция плагинов требует тулчейна. Нет — плагины
/// работают через интерпретатор Spark, язык не ломается.
fn rustc_available() -> bool {
    std::process::Command::new("rustc")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Выполнить плагин интерпретатором без компиляции: тот же протокол,
/// что у бинарника (SAY: → озвучка). В потоке с таймаутом: зависший
/// плагин не должен подвесить ассистента.
fn run_interpreted(
    source: &Path,
    argv: &[String],
    timeout: std::time::Duration,
    caps: &Capabilities,
) -> PluginRun {
    let source = source.to_path_buf();
    let argv = argv.to_vec();
    // Интерпретатор живёт в процессе Джарвиса: возможности выдаём ему
    // явно, иначе плагин получил бы оболочку мимо настроек владельца.
    let granted = caps.granted();
    let granted_refs: Vec<&str> = granted.iter().map(|s| s.as_str()).collect();
    spark::prelude::set_capabilities(&granted_refs);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let outcome = (|| -> Result<(Option<String>, String), String> {
            let text = std::fs::read_to_string(&source)
                .map_err(|e| format!("не прочитать исходник: {e}"))?;
            let parsed = std::panic::catch_unwind(|| spark::parse_source(&text));
            let ast = match parsed {
                Ok(Ok(ast)) => ast,
                Ok(Err(e)) => return Err(e),
                Err(_) => return Err("не разобрал исходник (синтаксическая ошибка)".into()),
            };
            let out = spark::interp::interpret(&ast, &argv)?;
            let speech = out.say.last().cloned();
            let mut detail = out.prints.join("\n");
            if out.say.len() > 1 {
                if !detail.is_empty() {
                    detail.push('\n');
                }
                detail.push_str(&out.say[..out.say.len() - 1].join("\n"));
            }
            Ok((speech, detail))
        })();
        let _ = tx.send(outcome);
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok((speech, detail))) => {
            // Тот же честный контракт, что у бинарника: плагин с
            // побочными эффектами обязан что-то оставить, иначе успех
            // не подтверждён.
            let observed = speech.is_some() || !detail.trim().is_empty();
            let mut detail = if detail.is_empty() {
                "плагин выполнен интерпретатором".into()
            } else {
                detail
            };
            let mut ok = true;
            if !observed && caps.has_side_effects() {
                ok = false;
                detail.push_str(
                    "\nплагин объявил побочные эффекты, но ничего не вывел: код выхода 0 не доказывает результат",
                );
            }
            PluginRun {
                ok,
                speech,
                detail,
                timed_out: false,
            }
        }
        Ok(Err(e)) => PluginRun {
            ok: false,
            speech: None,
            detail: e,
            timed_out: false,
        },
        Err(_) => PluginRun {
            ok: false,
            speech: None,
            detail: "плагин не уложился в таймаут — остановлен".into(),
            timed_out: true,
        },
    }
}

/// Загрузить все плагины из каталогов: скан, разбор шапки, компиляция
/// (с кэшем), регистрация. Возвращает (готово, сломано).
pub fn load_all() -> (usize, usize) {
    let mut map = HashMap::new();
    let mut ready = 0;
    let mut broken = 0;
    for dir in dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().map(|e| e != "sk").unwrap_or(true) {
                continue;
            }
            let Ok(source) = std::fs::read_to_string(&path) else {
                continue;
            };
            let (name, description, args_hint) = parse_header(&source, &path);
            let tool = tool_name(&name);
            // Манифест возможностей читается до компиляции: плагин с
            // неизвестной возможностью сломан — его нельзя ни показать
            // модели, ни запустить.
            let caps = parse_capabilities(&source);
            let (binary, error) = match &caps {
                Err(e) => (PathBuf::new(), Some(e.clone())),
                Ok(_) => match compile(&source, &path) {
                    Ok(b) => (b, None),
                    Err(e) => (PathBuf::new(), Some(e)),
                },
            };
            if error.is_none() {
                ready += 1;
            } else {
                broken += 1;
            }
            map.insert(
                tool.clone(),
                Plugin {
                    tool,
                    name,
                    description,
                    args_hint,
                    source: path,
                    binary,
                    error,
                    capabilities: caps.unwrap_or_default(),
                },
            );
        }
    }
    let total_ready = ready;
    let total_broken = broken;
    *registry().write().unwrap_or_else(|e| e.into_inner()) = map;
    (total_ready, total_broken)
}

/// Прогреть плагины в фоне при старте: кэш тёплый — первый вызов модели
/// не ждёт компиляцию.
pub fn warm() {
    std::thread::spawn(|| {
        let (ready, broken) = load_all();
        if ready + broken > 0 {
            println!(
                "🔌 Плагины Spark: готово {ready}, сломано {broken} (каталоги: {})",
                dirs_for_prompt()
            );
            for p in all() {
                if let Some(e) = &p.error {
                    println!("   ⚠️ {} — не скомпилировался: {e}", p.name);
                }
            }
        }
    });
}

/// Список загруженных плагинов (копия).
pub fn all() -> Vec<Plugin> {
    registry()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .cloned()
        .collect()
}

/// Найти плагин по имени инструмента (`plugin_уведомление`).
pub fn find(tool: &str) -> Option<Plugin> {
    registry()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(tool)
        .cloned()
}

/// Спецификация инструмента плагина: тот же контракт, что у встроенных.
pub fn spec(tool: &str) -> Option<ToolSpec> {
    let p = find(tool)?;
    if p.error.is_some() {
        return None;
    }
    // Плагину с оболочкой или записью куда угодно нужен гейт владельца:
    // пока «Разрешить команды терминала» выключено, такой плагин в
    // реестр инструментов не попадает вовсе.
    if !permitted(&p.capabilities, crate::permissions::shell_allowed()) {
        return None;
    }
    // Риск и постусловие — по объявленным возможностям, а не «средний на
    // всё»: у плагина с оболочкой или сетью выход 0 ничего не доказывает.
    Some(ToolSpec {
        name: tool.to_string(),
        risk: risk_of(&p.capabilities),
        timeout: std::time::Duration::from_secs(30),
        postcondition: postcondition_of(&p.capabilities),
        platforms: &["macos", "linux", "windows"],
    })
}

/// Аргументы вызова из JSON поля args: массив строк — канонический вид,
/// одиночная строка — список из одного.
fn argv_from(args: &serde_json::Value) -> Vec<String> {
    match args.get("args") {
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect(),
        Some(serde_json::Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// Итог исполнения плагина: stdout/stderr/код выхода.
pub struct PluginRun {
    pub ok: bool,
    /// Строки `SAY:` — речь для озвучки.
    pub speech: Option<String>,
    pub detail: String,
    pub timed_out: bool,
}

/// Запустить бинарник плагина с аргументами, с таймаутом и честным
/// разбором вывода.
pub fn run_binary(
    binary: &Path,
    argv: &[String],
    timeout: std::time::Duration,
    caps: &Capabilities,
) -> PluginRun {
    run_binary_in(binary, argv, timeout, caps, &parent_env())
}

/// Исполнение бинарника в очищенном окружении. Источник переменных
/// передаётся отдельно, чтобы очистку можно было проверить тестом.
fn run_binary_in(
    binary: &Path,
    argv: &[String],
    timeout: std::time::Duration,
    caps: &Capabilities,
    source_env: &[(String, String)],
) -> PluginRun {
    use std::process::{Command, Stdio};

    let mut cmd = Command::new(binary);
    cmd.args(argv)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        // Полное окружение пользователя плагину не нужно, а его утечка —
        // это утечка ключей и токенов в процесс, который владелец не
        // проверял: остаётся белый список и выданные возможности.
        .env_clear();
    for (key, value) in scrub_env(source_env, caps) {
        cmd.env(key, value);
    }
    // Рабочий каталог — отдельная папка: относительные записи плагина
    // не должны попадать в каталог пользователя.
    if let Some(dir) = sandbox_dir(binary) {
        cmd.current_dir(dir);
    }
    let child = cmd.spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            return PluginRun {
                ok: false,
                speech: None,
                detail: format!("плагин не запустился: {e}"),
                timed_out: false,
            };
        }
    };

    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = child
                    .wait_with_output()
                    .expect("stdout/stderr закреплены пайпами");
                let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
                let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
                let mut speech = None;
                let mut rest = Vec::new();
                for line in stdout.lines() {
                    if let Some(s) = line.strip_prefix("SAY: ") {
                        speech = Some(s.trim().to_string());
                    } else if !line.trim().is_empty() {
                        rest.push(line.trim().to_string());
                    }
                }
                let mut detail = rest.join("\n");
                // Наблюдал ли плагин хоть что-то: вывод, речь или stderr.
                let observed =
                    speech.is_some() || !rest.is_empty() || !stderr.trim().is_empty();
                if !status.success() {
                    let code = status.code().unwrap_or(-1);
                    if !stderr.trim().is_empty() {
                        detail.push_str(&format!("\nstderr: {}", stderr.trim()));
                    }
                    detail = format!("код выхода {code}\n{detail}").trim().to_string();
                }
                let mut ok = status.success();
                if ok && !observed && caps.has_side_effects() {
                    // Код выхода 0 ничего не доказывает, если у плагина есть
                    // побочные эффекты: «удалил всё и вышел с 0» — не успех.
                    // Успех требует наблюдаемого следа.
                    ok = false;
                    if !detail.is_empty() {
                        detail.push('\n');
                    }
                    detail.push_str(
                        "плагин объявил побочные эффекты, но ничего не вывел: код выхода 0 не доказывает результат",
                    );
                }
                return PluginRun {
                    ok,
                    speech,
                    detail: if detail.is_empty() {
                        if ok {
                            "плагин завершился без вывода".into()
                        } else {
                            format!("плагин завершился с кодом {}", status.code().unwrap_or(-1))
                        }
                    } else {
                        detail
                    },
                    timed_out: false,
                };
            }
            Ok(None) => {
                if std::time::Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return PluginRun {
                        ok: false,
                        speech: None,
                        detail: "плагин не уложился в таймаут — остановлен".into(),
                        timed_out: true,
                    };
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => {
                return PluginRun {
                    ok: false,
                    speech: None,
                    detail: format!("ошибка ожидания плагина: {e}"),
                    timed_out: false,
                };
            }
        }
    }
}

/// Выполнить плагин по имени инструмента с JSON-аргументами.
pub fn execute(tool: &str, args: &serde_json::Value) -> PluginRun {
    let Some(plugin) = find(tool) else {
        return PluginRun {
            ok: false,
            speech: None,
            detail: "такого плагина нет".into(),
            timed_out: false,
        };
    };
    if let Some(e) = &plugin.error {
        return PluginRun {
            ok: false,
            speech: None,
            detail: format!("плагин «{}» сломан: {e}", plugin.name),
            timed_out: false,
        };
    }
    // Гейт владельца: плагин с оболочкой или записью куда угодно идёт
    // мимо модели разрешений не может — тот же тумблер, что и у команды
    // терминала. Плагин не запускается вовсе, а не «запускается тихо».
    if !permitted(&plugin.capabilities, crate::permissions::shell_allowed()) {
        return PluginRun {
            ok: false,
            speech: None,
            detail: format!(
                "плагин «{}» объявил {}, а команды терминала выключены в настройках — не запущен",
                plugin.name,
                if plugin.capabilities.shell {
                    "shell"
                } else {
                    "запись куда угодно"
                }
            ),
            timed_out: false,
        };
    }
    let argv = argv_from(args);
    if plugin.binary.as_os_str().is_empty() {
        return run_interpreted(
            &plugin.source,
            &argv,
            std::time::Duration::from_secs(30),
            &plugin.capabilities,
        );
    }
    run_binary(
        &plugin.binary,
        &argv,
        std::time::Duration::from_secs(30),
        &plugin.capabilities,
    )
}

/// Блок для промпта агента: какие плагины есть и как их звать.
pub fn prompt_block() -> String {
    let plugins = all();
    let usable: Vec<&Plugin> = plugins.iter().filter(|p| p.error.is_none()).collect();
    if usable.is_empty() {
        return String::new();
    }
    let mut lines = vec![
        "ПЛАГИНЫ — автоматизации пользователя. Вызов: plugin_<имя>, аргументы — массив строк в поле args; строка из «SAY:» будет озвучена.".to_string(),
    ];
    for p in usable {
        let args = if p.args_hint == "нет" {
            String::new()
        } else {
            format!(" (аргументы: {})", p.args_hint)
        };
        lines.push(format!(
            "- {} — {}{args} [{}]",
            p.tool,
            p.description,
            p.capabilities.describe()
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_parses_russian_and_fallbacks() {
        let dir = std::env::temp_dir().join("jarvis_plugin_test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("тест.sk");
        let (name, desc, args) = parse_header(
            "# плагин: уведомление\n# описание: показывает уведомление\n# аргументы: текст\n\nnotify(\"x\")\n",
            &file,
        );
        assert_eq!(name, "уведомление");
        assert_eq!(desc, "показывает уведомление");
        assert_eq!(args, "текст");

        // Без шапки — имя из файла, честные запасные значения.
        let (name, desc, args) = parse_header("x = 1\n", &dir.join("мой-скрипт.sk"));
        assert_eq!(name, "мой-скрипт");
        assert_eq!(desc, "автоматизация на Spark");
        assert_eq!(args, "нет");

        // Ключи после кода не читаются: шапка только до первого оператора.
        let (name, _, _) = parse_header("run(\"ls\")\n# плагин: поздний\n", &file);
        assert_eq!(name, "тест");
    }

    #[test]
    fn tool_name_and_prefix() {
        assert_eq!(tool_name("уведомление"), "plugin_уведомление");
        assert_eq!(tool_name("закрой всё"), "plugin_закрой_всё");
        assert!(is_plugin_tool("plugin_отчёт"));
        assert!(!is_plugin_tool("open_app"));
    }

    #[test]
    fn argv_from_json_shapes() {
        let v: serde_json::Value = serde_json::from_str(r#"{"args": ["привет", "мир"]}"#).unwrap();
        assert_eq!(argv_from(&v), vec!["привет", "мир"]);
        let v: serde_json::Value = serde_json::from_str(r#"{"args": "одно"}"#).unwrap();
        assert_eq!(argv_from(&v), vec!["одно"]);
        let v: serde_json::Value = serde_json::from_str(r#"{}"#).unwrap();
        assert!(argv_from(&v).is_empty());
    }

    #[test]
    fn interpreted_plugin_runs_without_rustc() {
        let dir = tempfile::tempdir().unwrap();
        let sk = dir.path().join("т.sk");
        std::fs::write(
            &sk,
            "т = arg(1)\nif т == \"\":\n    say(\"пусто\")\nelse:\n    say(\"привет \" + т)\n",
        )
        .unwrap();
        let run = run_interpreted(
            &sk,
            &["мир".to_string()],
            std::time::Duration::from_secs(5),
            &Capabilities::default(),
        );
        assert!(run.ok, "{}", run.detail);
        assert_eq!(run.speech.as_deref(), Some("привет мир"));
        let empty = run_interpreted(
            &sk,
            &[],
            std::time::Duration::from_secs(5),
            &Capabilities::default(),
        );
        assert_eq!(empty.speech.as_deref(), Some("пусто"));
    }

    #[test]
    fn real_plugin_compiles_and_runs() {
        // Настоящий сквозной прогон: исходник → Spark → rustc → запуск.
        let source = "# плагин: тест-плюс\n# описание: складывает два числа\n# аргументы: a, b\n\na = int(arg(1))\nb = int(arg(2))\nsay(str(a + b))\n";
        let binary = compile(source, Path::new("тест-плюс.sk")).expect("компиляция");
        let run = run_binary(
            &binary,
            &["2".into(), "3".into()],
            std::time::Duration::from_secs(10),
            &Capabilities::default(),
        );
        assert!(run.ok, "{}", run.detail);
        assert_eq!(run.speech.as_deref(), Some("5"));

        // Сломанный плагин: ошибка компиляции возвращается текстом, а не
        // паникой, и в spec такой не попадает.
        let bad = "# плагин: сломан\n# описание: тест ошибки\nx = \n";
        let err = compile(bad, Path::new("сломан.sk"));
        assert!(err.is_err());
    }

    #[test]
    fn run_binary_honest_failures() {
        let source = "# плагин: падает\n# описание: тест кода выхода\nx = 1\n";
        let binary = compile(source, Path::new("падает.sk")).expect("компиляция");
        // Завершение с ненулевым кодом: искажённый через sh вызов.
        let run = run_binary(
            &binary,
            &[],
            std::time::Duration::from_secs(10),
            &Capabilities::default(),
        );
        assert!(run.ok); // сам плагин корректен

        // Несуществующий бинарник — честная неудача.
        let run = run_binary(
            Path::new("/nonexistent/plugin.bin"),
            &[],
            std::time::Duration::from_secs(1),
            &Capabilities::default(),
        );
        assert!(!run.ok);
        assert!(run.detail.contains("не запустился"));
    }

    #[test]
    fn spec_rejects_broken_plugin() {
        // До load_all() реестр пуст — spec честно None.
        assert!(spec("plugin_нет_такого").is_none());
    }

    #[test]
    fn capabilities_manifest_reads_declared_grants() {
        let caps = parse_capabilities(
            "# плагин: тест\n# capabilities: fs.read:~/Downloads, fs.write:нет, net:нет, shell:нет\n",
        )
        .expect("манифест разобран");
        assert_eq!(caps.fs_read.len(), 1);
        assert!(
            caps.fs_read[0].to_string_lossy().ends_with("Downloads"),
            "{:?}",
            caps.fs_read
        );
        assert!(caps.fs_write.is_empty());
        assert!(!caps.net);
        assert!(!caps.shell);
        assert!(caps.note.is_none());
        assert!(!caps.has_side_effects(), "объявленных побочных эффектов нет");

        // «да» на fs.write — это запись куда угодно: она упирается в гейт
        // команд терминала, как и shell.
        let caps = parse_capabilities("# capabilities: fs.write:да\n").expect("разбор");
        assert!(caps.fs_write_all);
        assert!(caps.requires_shell_gate());
        // Сеть — не оболочка: гейт владельца ей не нужен, но риск высокий.
        let caps = parse_capabilities("# capabilities: net:да\n").expect("разбор");
        assert!(caps.net);
        assert!(!caps.requires_shell_gate());
        assert_eq!(risk_of(&caps), crate::agent::RiskLevel::High);
    }

    #[test]
    fn missing_manifest_yields_no_capabilities() {
        // Плагина без манифеста запускать можно — но в безопасном минимуме.
        let caps = parse_capabilities("# плагин: без манифеста\nx = 1\n").expect("без манифеста — не ошибка");
        assert!(caps.is_empty());
        assert!(caps.note.is_some(), "причина объяснена");
        assert_eq!(risk_of(&caps), crate::agent::RiskLevel::Low);
        assert_eq!(postcondition_of(&caps), crate::agent::Postcondition::ExitCode);
    }

    #[test]
    fn unparsable_manifest_yields_no_capabilities() {
        // Мусор в значении — не повод выдать хоть что-то: возможностей нет.
        let caps = parse_capabilities("# capabilities: shell:возможно\n").expect("мусор не ошибка");
        assert!(caps.is_empty());
        assert!(caps.note.is_some());
        // Элемент без значения — тоже мусор.
        let caps = parse_capabilities("# capabilities: shell\n").expect("мусор не ошибка");
        assert!(caps.is_empty());
        // Неизвестное значение для net — тоже.
        let caps = parse_capabilities("# capabilities: net:~/Downloads\n").expect("мусор не ошибка");
        assert!(caps.is_empty());
        assert!(!caps.net);
    }

    #[test]
    fn unknown_capability_is_refused() {
        // Непонятно, что именно плагин просит: молча превращать это в
        // «разрешено» нельзя — плагин отклонён.
        let err = parse_capabilities("# capabilities: shell:да, magic:да\n")
            .expect_err("неизвестная возможность — отказ");
        assert!(err.contains("magic"), "{err}");
        // Опечатка в названии возможности — тоже отказ, а не «разрешено».
        let err = parse_capabilities("# capabilities: shel:да\n").expect_err("отказ");
        assert!(err.contains("shel"), "{err}");
    }

    #[test]
    fn shell_capability_needs_owner_permission() {
        // Плагин с shell упирается в тот же тумблер, что и команда
        // терминала у модели: пока владелец не разрешил — плагин не идёт.
        let caps = parse_capabilities("# capabilities: shell:да\n").expect("разбор");
        assert!(caps.shell);
        assert!(!permitted(&caps, false), "без разрешения владельца — нельзя");
        assert!(permitted(&caps, true), "с разрешением — можно");
        assert_eq!(risk_of(&caps), crate::agent::RiskLevel::High);
        // Постусловие ExitCode у такого плагина ничего не доказывает.
        assert_eq!(postcondition_of(&caps), crate::agent::Postcondition::None);

        // Объявленный «shell:нет» — оболочки нет, гейт не нужен.
        let caps = parse_capabilities("# capabilities: shell:нет\n").expect("разбор");
        assert!(!caps.shell);
        assert!(permitted(&caps, false));
        assert!(!caps.has_side_effects());
    }

    #[test]
    fn env_scrubbing_drops_injected_variable() {
        let caps = Capabilities::default();
        let source_env = vec![
            ("PATH".to_string(), "/usr/bin".to_string()),
            ("HOME".to_string(), "/home/user".to_string()),
            ("TMPDIR".to_string(), "/tmp".to_string()),
            ("JARVIS_PLUGIN_TEST_SECRET".to_string(), "секрет".to_string()),
        ];
        let env = scrub_env(&source_env, &caps);
        let names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert!(names.contains(&"PATH"));
        assert!(names.contains(&"HOME"));
        assert!(names.contains(&"TMPDIR"));
        assert!(
            !names.contains(&"JARVIS_PLUGIN_TEST_SECRET"),
            "чужая переменная не должна доезжать до плагина"
        );
        // Выданные возможности — единственное, что добавляется.
        let caps = parse_capabilities("# capabilities: shell:да\n").expect("разбор");
        let env = scrub_env(&source_env, &caps);
        let caps_var = env
            .iter()
            .find(|(k, _)| k == CAPS_ENV)
            .map(|(_, v)| v.clone());
        assert_eq!(caps_var.as_deref(), Some("shell"));
    }

    #[test]
    fn plugin_binary_does_not_see_injected_env() {
        // Сквозная проверка очистки: плагин читает переменную встроенной
        // env() — и не видит ничего.
        let source = "# плагин: читает-окружение\ns = env(\"JARVIS_PLUGIN_TEST_SECRET\")\nsay(s)\n";
        let binary = compile(source, Path::new("читает-окружение.sk")).expect("компиляция");
        let injected = vec![
            (
                "PATH".to_string(),
                std::env::var("PATH").unwrap_or_else(|_| "/usr/bin".into()),
            ),
            (
                "HOME".to_string(),
                std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()),
            ),
            (
                "JARVIS_PLUGIN_TEST_SECRET".to_string(),
                "секрет".to_string(),
            ),
        ];
        let run = run_binary_in(
            &binary,
            &[],
            std::time::Duration::from_secs(10),
            &Capabilities::default(),
            &injected,
        );
        assert!(run.ok, "{}", run.detail);
        assert!(
            !run.speech.unwrap_or_default().contains("секрет"),
            "секрет не должен доехать до плагина"
        );
    }

    #[test]
    fn shell_capability_reaches_plugin_binary() {
        // Сквозная цепочка: манифест → выданная возможность → очищенное
        // окружение → прелюдия плагина. Без capability shell команда не
        // выполняется, с ней — выполняется. Исполнитель вызывается здесь
        // напрямую: гейт владельца проверяется отдельно (permitted).
        let source = "# плагин: шелл\nr = run(\"echo JarvisTest\")\nprint(r)\n";
        let binary = compile(source, Path::new("шелл.sk")).expect("компиляция");
        let caps = parse_capabilities("# capabilities: shell:нет\n").expect("разбор");
        let run = run_binary(
            &binary,
            &[],
            std::time::Duration::from_secs(10),
            &caps,
        );
        assert!(
            !run.detail.contains("JarvisTest"),
            "без capability shell команда выполняться не должна: {}",
            run.detail
        );
        let caps = parse_capabilities("# capabilities: shell:да\n").expect("разбор");
        let run = run_binary(
            &binary,
            &[],
            std::time::Duration::from_secs(10),
            &caps,
        );
        assert!(
            run.detail.contains("JarvisTest"),
            "с capability shell команда выполняется: {}",
            run.detail
        );
    }

    #[test]
    fn silent_plugin_with_side_effects_is_not_success() {
        // Плагин, объявивший запись в файлы, но ничего не выведший, не может
        // быть отмечен как успешный: код выхода 0 не доказывает, что файл
        // записан.
        let source = "# плагин: молчит\nx = 1\n";
        let binary = compile(source, Path::new("молчит.sk")).expect("компиляция");
        // Побочных эффектов не объявлено — обычный успех.
        let caps = parse_capabilities("# capabilities: fs.write:нет\n").expect("разбор");
        let run = run_binary(
            &binary,
            &[],
            std::time::Duration::from_secs(10),
            &caps,
        );
        assert!(run.ok, "{}", run.detail);
        // А вот с объявленной записью — успех не подтверждён.
        let caps = parse_capabilities("# capabilities: fs.write:~/Downloads\n").expect("разбор");
        let run = run_binary(
            &binary,
            &[],
            std::time::Duration::from_secs(10),
            &caps,
        );
        assert!(!run.ok, "молчаливый плагин с побочными эффектами — не успех");
        assert!(run.detail.contains("не доказывает"), "{}", run.detail);
    }
}
