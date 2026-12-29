//! Windows: реализация платформенного слоя поверх PowerShell (Windows
//! PowerShell 5.1 есть на любой системе) и Win32 через Add-Type.
//!
//! Строки, приходящие от пользователя (имена, текст буфера, заголовки окон),
//! передаются в PowerShell только в UTF-8 → base64: консольные кодировки
//! (cp1251/cp866) иначе превращают русский текст в мусор, а кавычки — в
//! инъекцию в скрипт. Вывод PowerShell всегда переключается на UTF-8.
//!
//! Музыка: GlobalSystemMediaTransportControls (SMTC) — тот же механизм, что
//! у системных кнопок медиа; если SMTC недоступен, честно деградируем до
//! нажатия медиа-клавиши, не выдавая это за проверенный успех.

use crate::platform::{COMMON_ALIASES, fuzzy_app_match, lookup_alias, process_matches};
use std::process::{Command, Stdio};
use std::time::Duration;

// =========================================================================
// Словарь русских названий приложений (Windows)
// =========================================================================

const APP_ALIASES: &[(&str, &str)] = &[
    ("блокнот", "notepad"),
    ("проводник", "explorer"),
    ("терминал", "wt"),
    ("калькулятор", "calc"),
    ("панель управления", "control"),
];

pub fn alias(word: &str) -> Option<&'static str> {
    lookup_alias(word, &[APP_ALIASES, COMMON_ALIASES])
}

// =========================================================================
// Базовая инфраструктура PowerShell
// =========================================================================

/// UTF-8 → base64 (RFC 4648): единственный безопасный способ протащить
/// русский текст и кавычки внутрь PowerShell-скрипта.
pub fn b64(s: &str) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub(crate) fn ps_command(script: &str) -> Command {
    let full = format!(
        "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8;$ErrorActionPreference='Stop';{script}"
    );
    let mut cmd = Command::new("powershell");
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &full]);
    cmd
}

/// Выполняет PowerShell и возвращает stdout. Всё, что не уложилось в код 0
/// или напечатало пустоту при явной ошибке, — Err с человеческой причиной.
pub(crate) fn ps_run(script: &str) -> Result<String, String> {
    let out = ps_command(script)
        .output()
        .map_err(|e| format!("powershell недоступен: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("powershell завершился с ошибкой")
            .trim()
            .to_string();
        Err(line)
    }
}

/// `$w = <base64-декодированная строка>` — прелюдия каждого скрипта.
fn want_var(b64_payload: &str) -> String {
    format!("$want=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{b64_payload}'));")
}

/// Общий кусок скрипта: найти процесс по имени.
/// Точное совпадение ProcessName, затем все токены просьбы в ProcessName или
/// заголовке окна. `$procs` должен быть уже определён вызывающим скриптом.
const FIND_PROC: &str = r#"
$tokens=@($want.ToLower().Split(' ') | Where-Object { $_.Length -ge 2 });
$hit=$null;
$hit=@($procs | Where-Object { $_.ProcessName.ToLower() -eq $want.ToLower() }) | Select-Object -First 1;
if (-not $hit -and $tokens.Count -gt 0) {
$hit=@($procs | Where-Object { $p=$_; $pn=$p.ProcessName.ToLower(); $tt=(''+$p.MainWindowTitle).ToLower(); @($tokens | Where-Object { -not ($pn.Contains($_) -or $tt.Contains($_)) }).Count -eq 0 }) | Select-Object -First 1;
}
"#;

// =========================================================================
// Win32: общий заголовок P/Invoke для окон
// =========================================================================

/// Заголовок переднего окна: подтверждение вкладочных хоткеев.
fn windows_front_window_title() -> Option<String> {
    let script = r#"
Add-Type -Namespace JT -Name W -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, System.Text.StringBuilder t, int c);' | Out-Null
$h=[JT.W]::GetForegroundWindow();
if ($h -eq [IntPtr]::Zero) { '' }
else { $b=New-Object System.Text.StringBuilder 512; [void][JT.W]::GetWindowText($h,$b,512); $b.ToString() }
"#;
    ps_run(script)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

const WIN32_HEADER: &str = r#"
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public class JWin {
  [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
}
'@
"#;

/// SW_* константы ShowWindowAsync.
fn sw_flag(action: &str) -> Option<u32> {
    match action {
        "minimize" => Some(6),
        // Полноэкранный режим — прерогатива самого приложения; честный
        // максимум, который мы можем гарантировать, — разворот окна.
        "maximize" | "fullscreen" => Some(3),
        "restore" => Some(9),
        _ => None,
    }
}

// =========================================================================
// Приложения
// =========================================================================

/// Список из меню «Пуск»: (отображаемое имя, AppID). Кэш на сессию.
fn start_apps() -> Vec<(String, String)> {
    static CACHE: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            ps_run("Get-StartApps | ForEach-Object { ('{0}|{1}' -f $_.Name, $_.AppID) }")
                .map(|out| parse_start_apps(&out))
                .unwrap_or_default()
        })
        .clone()
}

/// Разбор вывода Get-StartApps: «Имя|AppID» по строке.
pub fn parse_start_apps(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter_map(|line| {
            let (name, appid) = line.split_once('|')?;
            let name = name.trim();
            if name.is_empty() || appid.trim().is_empty() {
                return None;
            }
            Some((name.to_string(), appid.trim().to_string()))
        })
        .collect()
}

/// Dive only accepts exact catalog names. Do not start a program from PATH,
/// match a window title, or pass speech as a command line.
pub(crate) fn activate_dive(name: &str) -> Result<(), String> {
    use jarvis_dive::drive::pilot::controls::matches_process;
    let process = match name {
        "Calculator" => "CalculatorApp",
        "Apple Music" => "AppleMusic",
        _ => name,
    };
    let focus = [
        WIN32_HEADER,
        &want_var(&b64(process)),
        r#"
$wins=@(Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.ProcessName -eq $want });
if ($wins.Count -gt 1) { 'MULTIPLE' }
elseif ($wins.Count -eq 1) {
  $h=$wins[0].MainWindowHandle;
  if ([JWin]::IsIconic($h)) { [void][JWin]::ShowWindowAsync($h,9) }
  [void][JWin]::SetForegroundWindow($h);
  'FOCUS'
} else { 'MISSING' }
"#,
    ]
    .concat();
    match ps_run(&focus)?.as_str() {
        "FOCUS" => return Ok(()),
        "MULTIPLE" => return Err(format!("Выберите нужное окно {name}.")),
        "MISSING" => {}
        _ => return Err("Не удалось проверить открытые окна.".into()),
    }
    let mut entries = start_apps()
        .into_iter()
        .filter(|(label, _)| matches_process(name, label));
    let (_, id) = entries.next().ok_or_else(|| {
        format!("Не нашёл «{name}» в меню «Пуск». Откройте приложение и скажите «В текущем окне…».")
    })?;
    if entries.next().is_some() {
        return Err(format!(
            "В меню «Пуск» несколько приложений «{name}». Выберите окно вручную."
        ));
    }
    let script = format!(
        r"{} Start-Process ('shell:AppsFolder\' + $want) -ErrorAction Stop",
        want_var(&b64(&id))
    );
    ps_run(&script).map(|_| ())
}

fn find_start_app(want: &str) -> Option<(String, String)> {
    let apps = start_apps();
    for variant in crate::platform::name_variants(want) {
        let want_lower = variant.to_lowercase();
        let hit = apps
            .iter()
            .find(|(name, _)| name.to_lowercase() == want_lower)
            .cloned()
            .or_else(|| {
                alias(&variant).and_then(|target| {
                    apps.iter()
                        .find(|(name, _)| process_matches(name, target))
                        .cloned()
                })
            })
            .or_else(|| {
                apps.iter()
                    .find(|(name, _)| process_matches(name, &variant))
                    .cloned()
            })
            .or_else(|| {
                let names: Vec<String> = apps.iter().map(|(n, _)| n.clone()).collect();
                fuzzy_app_match(&variant, &names)
                    .and_then(|hit| apps.iter().find(|(name, _)| *name == hit).cloned())
            });
        if hit.is_some() {
            return hit;
        }
    }
    None
}

/// Запущено ли приложение: tasklist по точному имени и по маске (быстро),
/// затем сопоставление по процессам через PowerShell (для отображаемых имён
/// вроде «Google Chrome» при процессе chrome.exe).
pub fn app_running(name: &str) -> bool {
    let base = name.trim().trim_end_matches(".exe");
    if base.is_empty() {
        return false;
    }
    let tasklist = |filter: &str| -> bool {
        Command::new("tasklist")
            .args(["/FI", filter, "/NH"])
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .to_lowercase()
                    .contains(&format!("{}.exe", base.to_lowercase()))
            })
            .unwrap_or(false)
    };
    if tasklist(&format!("IMAGENAME eq {base}.exe")) {
        return true;
    }
    if base.chars().count() >= 4 && tasklist(&format!("IMAGENAME eq {base}*")) {
        return true;
    }

    // Отображаемое имя: сверяем токены с именами процессов.
    let script = format!(
        "{}{}if ($hit) {{ 'YES' }} else {{ 'NO' }}",
        want_var(&b64(base)),
        r#"
$procs=@(Get-Process);
$tokens=@($want.ToLower().Split(' ') | Where-Object { $_.Length -ge 4 });
$hit=$null;
if ($tokens.Count -gt 0) {
$hit=@($procs | Where-Object { $p=$_; $pn=$p.ProcessName.ToLower(); @($tokens | Where-Object { $pn.Contains($_) }).Count -gt 0 }) | Select-Object -First 1;
}
"#
    );
    ps_run(&script)
        .map(|out| out.trim() == "YES")
        .unwrap_or(false)
}

/// Настоящее установленное приложение из меню «Пуск». `None` — такого
/// приложения нет: подменять его файлом или сайтом нельзя.
/// Каталог установленных приложений для контекста агента.
/// Записи базы приложений: каталог «Пуск» (имя, AppID, AppID). Разбор
/// ярлыков до пути .exe не нужен: запуск и так идёт через AppID.
pub fn app_db_entries() -> Vec<(String, String, String)> {
    start_apps()
        .into_iter()
        .map(|(name, appid)| (name, appid.clone(), appid))
        .collect()
}

pub fn app_catalog() -> Vec<String> {
    let mut names: Vec<String> = start_apps().into_iter().map(|(n, _)| n).collect();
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
    find_start_app(want).map(|(display, _)| display)
}

/// Имя приложения по русской/приблизительной просьбе (для быстрых путей).
pub fn app_resolve(name: &str) -> String {
    let want = name.trim();
    if want.is_empty() {
        return want.to_string();
    }
    if let Some(display) = app_lookup(want) {
        return display;
    }
    if let Some(target) = alias(want) {
        return target.to_string();
    }
    want.to_string()
}

fn ps_start_direct(exe: &str) -> bool {
    let script = format!(
        "{}try {{ Start-Process $want -ErrorAction Stop; 'STARTED' }} catch {{ 'NOMATCH' }}",
        want_var(&b64(exe))
    );
    matches!(ps_run(&script).as_deref(), Ok("STARTED"))
}

/// ProgId браузера по умолчанию из реестра → исполняемый файл (chrome,
/// msedge…) или SHELL — «определить точно не вышло, откроем через оболочку».
fn default_browser_prog() -> Option<String> {
    let script = r#"
$prog=(Get-ItemProperty 'HKCU:\SOFTWARE\Microsoft\Windows\Shell\Associations\UrlAssociations\http\UserChoice' -ErrorAction Stop).ProgId;
if ($prog -like '*Chrome*') { 'chrome' }
elseif ($prog -like '*Edge*' -or $prog -like '*MSEdge*') { 'msedge' }
elseif ($prog -like '*Firefox*') { 'firefox' }
elseif ($prog -like '*Opera*') { 'opera' }
elseif ($prog -like '*Brave*') { 'brave' }
elseif ($prog -like '*Yandex*') { 'browser' }
else { 'SHELL' }
"#;
    ps_run(script)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Открыть браузер по умолчанию: известный процесс — с подтверждением,
/// иначе — через оболочку по URL (она сама вызовет браузер по умолчанию).
fn open_default_browser() -> Result<String, String> {
    let prog = default_browser_prog().unwrap_or_else(|| "SHELL".to_string());
    if prog == "SHELL" {
        let script = "try { Start-Process 'https://example.com' -ErrorAction Stop; 'STARTED' } catch { 'NOMATCH' }";
        return if ps_run(script).as_deref() == Ok("STARTED") {
            Ok("Открыл браузер".to_string())
        } else {
            Err("Не удалось открыть браузер по умолчанию".to_string())
        };
    }
    if !ps_start_direct(&prog) {
        return Err(format!("Не удалось открыть браузер по умолчанию ({prog})"));
    }
    // Как и с приложениями: статус запуска — не гарантия, ждём процесс.
    for _ in 0..6 {
        if app_running(&prog) {
            return Ok("Открыл браузер".to_string());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err(format!(
        "Не удалось открыть браузер по умолчанию ({prog}): процесс не появился"
    ))
}

/// Открывает приложение: прямой Start-Process (App Paths), затем запись из
/// меню «Пуск» (shell:AppsFolder). Успех подтверждается процессом, кроме
/// пути через AppsFolder: там AppID не даёт имени процесса, и запуск
/// считается успешным по факту передачи оболочке.
pub fn app_open(name: &str) -> Result<String, String> {
    let want = name.trim();
    if want.is_empty() {
        return Err("Пустое имя приложения".to_string());
    }
    if crate::core::text::compact_name(want) == "браузер" {
        return open_default_browser();
    }

    let canonical = alias(want).unwrap_or(want).to_string();

    // 1. Имя без пробелов — прямой запуск (chrome, notepad, msedge…).
    if !canonical.contains(' ') && !canonical.contains('.') {
        if app_running(&canonical) {
            return Ok(format!("{canonical} уже открыт"));
        }
        if ps_start_direct(&canonical) {
            for _ in 0..6 {
                if app_running(&canonical) {
                    return Ok(format!("Открыл {canonical}"));
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            return Err(format!(
                "Не удалось открыть {canonical}: приложение не запустилось"
            ));
        }
    }

    // 2. Отображаемое имя из меню «Пуск».
    if let Some((display, appid)) = find_start_app(&canonical) {
        if app_running(&display) {
            return Ok(format!("{display} уже открыт"));
        }
        let script = format!(
            r"{}try {{ Start-Process ('shell:AppsFolder\' + $want) -ErrorAction Stop; 'STARTED' }} catch {{ 'NOMATCH' }}",
            want_var(&b64(&appid))
        );
        if ps_run(&script).as_deref() == Ok("STARTED") {
            return Ok(format!("Открыл {display}"));
        }
    }

    // 3. Последний токен: «Google Chrome» → chrome.
    if let Some(last) = canonical.split_whitespace().last()
        && last != canonical
        && ps_start_direct(last)
    {
        for _ in 0..6 {
            if app_running(last) {
                return Ok(format!("Открыл {last}"));
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    Err(format!(
        "Не удалось открыть {want}: приложение не найдено среди установленных"
    ))
}

/// Просит приложение закрыться: вежливое CloseMainWindow; приложения без
/// главного окна (трей: Telegram, Discord) закрываются Stop-Process — иначе
/// «закрой X» для них не работал бы вообще. `false` — процесс не найден.
pub fn app_quit(name: &str) -> bool {
    let requested = name.trim();
    if requested.is_empty() {
        return false;
    }
    let app = app_lookup(requested)
        .or_else(|| alias(requested).map(str::to_string))
        .unwrap_or_else(|| requested.to_string());
    let script = format!(
        "{}{}{}",
        want_var(&b64(&app)),
        r#"
$procs=@(Get-Process);
"#,
        r#"
$tokens=@($want.ToLower().Split(' ') | Where-Object { $_.Length -ge 3 });
$hit=@($procs | Where-Object { $_.ProcessName.ToLower() -eq $want.ToLower() }) | Select-Object -First 1;
if (-not $hit) {
$hit=@($procs | Where-Object { $p=$_; $pn=$p.ProcessName.ToLower(); @($tokens | Where-Object { -not $pn.Contains($_) }).Count -eq 0 }) | Select-Object -First 1;
}
if (-not $hit) { 'NOTFOUND' }
else {
if (-not $hit.CloseMainWindow()) { Stop-Process -Id $hit.Id -ErrorAction SilentlyContinue | Out-Null; 'FORCED' }
else { 'SENT' }
}
"#
    );
    match ps_run(&script) {
        Ok(out) if out.trim() == "NOTFOUND" => false,
        Ok(out) => {
            println!("🛑 Закрываю: {app} ({})", out.trim());
            true
        }
        Err(e) => {
            eprintln!("⚠️ Не удалось отправить запрос на выход {app}: {e}");
            false
        }
    }
}

// =========================================================================
// Окна
// =========================================================================

/// Общий скрипт над окном найденного процесса. `$hit` — процесс, `$act` —
/// действие; печатает «имя|заголовок» или NOTFOUND.
const WINDOW_ACT: &str = r#"
if (-not $hit) { 'NOTFOUND' }
else {
$h=$hit.MainWindowHandle;
if ($act -eq 'minimize') { [JWin]::ShowWindowAsync($h, 6) | Out-Null }
elseif ($act -eq 'maximize' -or $act -eq 'fullscreen') { [JWin]::ShowWindowAsync($h, 3) | Out-Null }
elseif ($act -eq 'restore') { [JWin]::ShowWindowAsync($h, 9) | Out-Null }
elseif ($act -eq 'close') { $hit.CloseMainWindow() | Out-Null }
elseif ($act -eq 'focus') { [JWin]::SetForegroundWindow($h) | Out-Null }
('{0}|{1}' -f $hit.ProcessName, $hit.MainWindowTitle)
}
"#;

fn act_on_want(want: &str, action: &str) -> Result<(String, String), String> {
    // `action` приходит только из фиксированного набора window_control —
    // инъекция через него невозможна.
    let script = format!(
        "{}{}\n$act='{}';\n$procs=@(Get-Process | Where-Object {{ $_.MainWindowHandle -ne 0 }});\n{}{}",
        WIN32_HEADER,
        want_var(&b64(want)),
        action,
        FIND_PROC,
        WINDOW_ACT
    );
    let out = ps_run(&script)?;
    if out.trim() == "NOTFOUND" {
        return Err(want.to_string());
    }
    let (proc, title) = out.split_once('|').unwrap_or((out.as_str(), ""));
    Ok((proc.trim().to_string(), title.trim().to_string()))
}

fn act_on_own_window(action: &str) -> String {
    let me = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .unwrap_or_default();
    if me.is_empty() {
        return "Моё окно не запущено — я в фоне. Скажи, чьё окно свернуть".to_string();
    }
    match act_on_want(&me, action) {
        Ok((name, _)) => window_speech(action, &name),
        Err(_) => "Моё окно не запущено — я в фоне. Скажи, чьё окно свернуть".to_string(),
    }
}

fn act_on_active(action: &str) -> String {
    let script = format!(
        "{}{}",
        WIN32_HEADER,
        r#"
$h=[JWin]::GetForegroundWindow();
$pid2=[uint32]0; [void][JWin]::GetWindowThreadProcessId($h, [ref]$pid2);
$pr=Get-Process -Id $pid2 -ErrorAction SilentlyContinue;
if (-not $pr) { 'NONE' }
else {
$act=__ACT__;
if ($act -eq 'minimize') { [JWin]::ShowWindowAsync($h, 6) | Out-Null }
elseif ($act -eq 'maximize' -or $act -eq 'fullscreen') { [JWin]::ShowWindowAsync($h, 3) | Out-Null }
elseif ($act -eq 'restore') { [JWin]::ShowWindowAsync($h, 9) | Out-Null }
elseif ($act -eq 'close') { $pr.CloseMainWindow() | Out-Null }
elseif ($act -eq 'focus') { [JWin]::SetForegroundWindow($h) | Out-Null }
$pr.ProcessName
}
"#
        .replace("__ACT__", &format!("'{action}'"))
    );
    match ps_run(&script) {
        Ok(out) if out.trim() == "NONE" => "Не нашёл активное приложение с окном".to_string(),
        Ok(out) => window_speech(action, out.trim()),
        Err(e) => format!("Ошибка: {e}"),
    }
}

fn window_speech(action: &str, name: &str) -> String {
    match action {
        "minimize" => format!("свернул окно {name}"),
        "maximize" => format!("развернул окно {name}"),
        // На Windows «полный экран» — режим самого приложения (F11 и т.п.);
        // максимум, который можно гарантировать снаружи, — разворот окна.
        "fullscreen" => format!("развернул окно {name}"),
        "restore" => format!("вернул окно {name} в обычный размер"),
        "close" => format!("закрыл окно {name}"),
        "focus" => format!("Переключился на {name}"),
        other => format!("Не могу выполнить действие с окном: {other}"),
    }
}

/// Действие над окном браузера: сначала браузер по умолчанию из реестра,
/// затем — распространённые, пока какой-нибудь не окажется среди открытых.
/// Имя «браузер» само по себе процесс не называет, поэтому вслепую не ищем.
fn act_on_browser_window(action: &str) -> String {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(prog) = default_browser_prog().filter(|p| p != "SHELL") {
        candidates.push(prog);
    }
    for c in ["chrome", "msedge", "firefox", "brave", "opera", "browser"] {
        if !candidates.iter().any(|x| x == c) {
            candidates.push(c.to_string());
        }
    }
    for candidate in candidates {
        if let Ok((name, _)) = act_on_want(&candidate, action) {
            return window_speech(action, &name);
        }
    }
    "Не нашёл окно браузера среди открытых".to_string()
}

fn window_list() -> String {
    let script = "Get-Process | Where-Object { $_.MainWindowTitle } | Select-Object -First 12 | ForEach-Object { ('{0}: {1}' -f $_.ProcessName, $_.MainWindowTitle) }";
    match ps_run(script) {
        Ok(out) if out.trim().is_empty() => "Открытых окон не нашёл".to_string(),
        Ok(out) => out
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(12)
            .collect::<Vec<_>>()
            .join("; "),
        Err(e) => format!("Ошибка: {e}"),
    }
}

pub fn window_control(action: &str, app: Option<&str>) -> String {
    if action == "list" {
        return window_list();
    }
    // Вкладки браузера — клавиатура активному окну (Ctrl+W/T…),
    // оконная система не нужна: кроссплатформенно через SendInput.
    let (verb, _) = action.trim().split_once(' ').unwrap_or((action.trim(), ""));
    if matches!(
        verb,
        "tab_close" | "tab_close_all" | "tab_restore" | "tab_next" | "tab_prev" | "tab_new"
    ) {
        return super::tab_action_via_hotkey(verb, &windows_front_window_title);
    }
    if sw_flag(action).is_none() && action != "close" && action != "focus" {
        return format!("Не могу выполнить действие с окном: {action}");
    }

    match app {
        Some(wanted) if crate::platform::is_self_window_target(wanted) => {
            return window_control(action, None);
        }
        Some(wanted)
            if [
                "активное",
                "активную",
                "активный",
                "это",
                "текущее",
                "active",
            ]
            .contains(&wanted.trim().to_lowercase().as_str()) =>
        {
            act_on_active(action)
        }
        // «Сверни окно браузера» — окно браузера по умолчанию, а не нечто
        // первое попавшееся.
        Some(wanted) if crate::core::text::compact_name(wanted) == "браузер" => {
            act_on_browser_window(action)
        }
        Some(wanted) => {
            let target = alias(wanted).unwrap_or(wanted).to_string();
            match act_on_want(&target, action) {
                Ok((name, _)) => window_speech(action, &name),
                Err(_) => format!("Приложение {wanted} не найдено среди открытых"),
            }
        }
        None => act_on_own_window(action),
    }
}

/// Оконная команда без выбора: Win32 через PowerShell отдаёт только главное
/// окно процесса (`MainWindowTitle`), поэтому отдельных окон одного
/// приложения здесь не видно — предлагать выбор не из чего.
/// Категорий .desktop на этой ОС нет: терминал ищется по именам.
pub fn terminal_category_names() -> Vec<String> {
    Vec::new()
}

pub fn window_control_checked(
    action: &str,
    app: Option<&str>,
) -> crate::platform::WindowControlOutcome {
    crate::platform::WindowControlOutcome::Done(window_control(action, app))
}

/// Действие над выбранным окном. На Windows список окон не различает окна
/// одного процесса, так что адресуем приложение целиком.
pub fn window_control_target(action: &str, app: &str, _title: &str) -> String {
    window_control(action, Some(app))
}

// =========================================================================
// Музыка: SMTC (кнопки медиа системы)
// =========================================================================

/// Какую клавишу нажать, если SMTC недоступен. VK-коды медиа-клавиш.
fn media_vk(action: &str) -> u8 {
    match action {
        "next" => 0xB0,
        "previous" => 0xB1,
        "stop" => 0xB2,
        _ => 0xB3, // play/pause
    }
}

fn send_media_key(action: &str) -> bool {
    let script = format!(
        r#"
Add-Type -Namespace JB -Name K -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, System.UIntPtr dwExtraInfo);'
try {{
[JB.K]::keybd_event({vk},0,0,[System.UIntPtr]::Zero);
[JB.K]::keybd_event({vk},0,2,[System.UIntPtr]::Zero);
'KEY'
}} catch {{ 'FAIL' }}
"#,
        vk = media_vk(action)
    );
    matches!(ps_run(&script).as_deref(), Ok("KEY"))
}

/// Real window handle and PID, not just the executable name.
pub fn active_window() -> Option<(String, String)> {
    jarvis_endpoint::foreground()
}
pub fn music_status() -> Option<String> {
    let status=ps_run(r#"
Add-Type -AssemblyName System.Runtime.WindowsRuntime | Out-Null
$t=[Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager,Windows.Media.Control,ContentType=WindowsRuntime]
$m=([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
$task=$m.MakeGenericMethod($t).Invoke($null,@($t::RequestAsync()))
if($task.Wait(2000)){$s=$task.Result.GetCurrentSession();if($s){$s.GetPlaybackInfo().PlaybackStatus.ToString()}}
"#).ok()?.to_lowercase();
    matches!(status.as_str(), "playing" | "paused" | "stopped").then_some(status)
}

/// Выполнить JavaScript на активной вкладке браузера.
pub fn browser_js(
    _code: &str,
    _app: Option<&str>,
    _expect: Option<&str>,
    _goal: crate::platform::PlaybackGoal,
) -> Result<super::BrowserJsOutcome, String> {
    Err("Скрипты отключены. Для навигации укажите видимую кнопку или поле поиска.".to_string())
}

/// Прочитать отрисованную страницу из браузера. На Windows — нет; вызывающий
/// код возьмёт HTTP-версию.
pub fn read_browser_page(_url: &str) -> Result<Option<(String, String)>, String> {
    Ok(None)
}

/// Нужен ли ручной вход в аккаунт: вне macOS браузерного слоя нет —
/// проверять нечего, поэтому и останавливать нечего.
pub fn login_required() -> Option<String> {
    None
}

/// Current Windows media session.
pub fn music_playing(_app: Option<&str>) -> Option<bool> {
    music_status().map(|s| s == "playing")
}

/// Проверка «не угадывай адрес»: вне macOS браузерного слоя нет.
pub fn check_navigable_url(_url: &str) -> Result<(), String> {
    Ok(())
}

pub fn music_control(action: &str, _app: Option<&str>) -> Result<String, String> {
    let action_word = match action {
        "play" => "TryPlayAsync",
        "pause" | "stop" => "TryPauseAsync",
        "next" => "TrySkipNextAsync",
        "previous" => "TrySkipPreviousAsync",
        other => return Err(format!("Не понимаю действие плеера: {other}")),
    };

    let script = format!(
        r#"
try {{
Add-Type -AssemblyName System.Runtime.WindowsRuntime | Out-Null;
$asTaskGeneric=([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' }})[0];
function Await($op, $t) {{
$task=$asTaskGeneric.MakeGenericMethod($t).Invoke($null, @($op));
if (-not $task.Wait(3000)) {{ throw 'SMTC timeout' }};
$task.Result
}};
$mgrType=[Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager,Windows.Media.Control,ContentType=WindowsRuntime];
$mgr=Await ($mgrType::RequestAsync()) $mgrType;
$session=$mgr.GetCurrentSession();
if (-not $session) {{ 'NONE' }}
else {{
$before=''+$session.GetPlaybackInfo().PlaybackStatus;
$accepted=Await ($session.{action_word}()) ([bool]);
if (-not $accepted) {{ 'REFUSED'; return }};
Start-Sleep -Milliseconds 120;
$after=''+$session.GetPlaybackInfo().PlaybackStatus;
('{{0}}|{{1}}' -f $before, $after)
}}
}} catch {{ 'NOAPI' }}
"#
    );

    match ps_run(&script)?.trim() {
        "NONE" => Err("Сейчас ничего не играет — управлять нечем".to_string()),
        "REFUSED" => Err("Плеер отклонил команду".into()),
        "NOAPI" => {
            if matches!(action, "next" | "previous" | "stop") && send_media_key(action) {
                let said = match action {
                    "play" => "Отправил плееру команду «играть»",
                    "pause" => "Отправил плееру команду «пауза»",
                    "stop" => "Отправил плееру команду «стоп»",
                    "next" => "Отправил плееру команду «следующий трек»",
                    _ => "Отправил плееру команду «предыдущий трек»",
                };
                Ok(said.to_string())
            } else {
                Err("Не удалось отправить команду плееру".to_string())
            }
        }
        line => {
            let (before, after) = line
                .split_once('|')
                .ok_or_else(|| format!("Неожиданный ответ системы: {line}"))?;
            let (before, after) = (before.trim(), after.trim());
            if matches!(action, "pause" | "stop") && before == "Paused" {
                return Err("Музыка уже на паузе".to_string());
            }
            if action == "play" && before == "Playing" {
                return Err("Музыка уже играет".to_string());
            }
            let expected_change = match action {
                "play" => before != "Playing",
                "pause" | "stop" => before != "Paused" && before != "Stopped",
                _ => true,
            };
            if expected_change && !matches!(action, "next" | "previous") && after == before {
                return Err(format!(
                    "Команда ушла в плеер, но состояние не изменилось ({after})"
                ));
            }
            let said = match action {
                "play" => "Включаю музыку",
                "pause" => "Поставил на паузу",
                "stop" => "Остановил музыку",
                "next" => "Следующий трек",
                _ => "Предыдущий трек",
            };
            Ok(said.to_string())
        }
    }
}

// =========================================================================
// Системные действия
// =========================================================================

/// Shared with the island and main window.
pub fn set_volume(percent: u8) -> bool {
    jarvis_endpoint::change_volume(Some(percent.min(100)), 0)
}
pub fn get_volume() -> Option<u8> {
    jarvis_endpoint::system_sound().0
}

pub fn set_brightness(percent: u8) -> bool {
    let script = format!(
        r#"
$m=@(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods -ErrorAction Stop);
if ($m.Count -eq 0) {{ throw 'нет управляемого дисплея' }};
$m | ForEach-Object {{ $null = $_.WmiSetBrightness(1, {percent}) }};
'OK'
"#
    );
    matches!(ps_run(&script).as_deref(), Ok("OK"))
}

pub fn screenshot() -> Option<String> {
    capture_screen(crate::io::paths::temp_path("jarvis_screenshot.png"), false)
}
pub(crate) fn capture_screen(path: String, primary: bool) -> Option<String> {
    // Старый файл не должен сойти за свежий снимок.
    let _ = std::fs::remove_file(&path);
    let script = format!(
        r#"
Add-Type -AssemblyName System.Windows.Forms,System.Drawing | Out-Null;
Add-Type -Namespace JD -Name Dpi -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();' | Out-Null;
[JD.Dpi]::SetProcessDPIAware() | Out-Null;
$b=if ({primary}) {{ [System.Windows.Forms.Screen]::PrimaryScreen.Bounds }} else {{ [System.Windows.Forms.SystemInformation]::VirtualScreen }};
$bmp=New-Object System.Drawing.Bitmap $b.Width, $b.Height;
$g=[System.Drawing.Graphics]::FromImage($bmp);
$g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size);
$p=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}'));
$bmp.Save($p, [System.Drawing.Imaging.ImageFormat]::Png);
'OK'
"#,
        b64(&path),
        primary = if primary { "$true" } else { "$false" }
    );
    match ps_run(&script) {
        Ok(_) if std::path::Path::new(&path).exists() => Some(path),
        _ => None,
    }
}

pub fn lock_screen() -> bool {
    Command::new("rundll32")
        .args(["user32.dll,LockWorkStation"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn sleep_now() -> bool {
    // 0,1,0 = приостановить, не переходить в спящий режим принудительно
    // и не требовать подтверждения.
    Command::new("rundll32")
        .args(["powrprof.dll,SetSuspendState", "0,1,0"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn notify(title: &str, body: &str) -> bool {
    // Процесс живёт ~6 секунд, чтобы всплывающее уведомление успело
    // появиться; запускается в фоне, чтобы не тормозить ответ.
    let script = format!(
        r#"
Add-Type -AssemblyName System.Windows.Forms | Out-Null;
$t=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}'));
$b=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}'));
$ni=New-Object System.Windows.Forms.NotifyIcon;
$ni.Icon=[System.Drawing.SystemIcons]::Information;
$ni.Visible=$true;
$ni.ShowBalloonTip(5000, $t, $b, [System.Windows.Forms.ToolTipIcon]::Info);
Start-Sleep -Milliseconds 5500;
$ni.Dispose();
"#,
        b64(title),
        b64(body)
    );
    ps_command(&script)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()
        .is_ok()
}

pub fn clipboard_read() -> Option<String> {
    ps_run("Get-Clipboard -Raw").ok()
}

pub fn clipboard_write(text: &str) -> bool {
    let script = format!(
        "Set-Clipboard -Value ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}'))); 'OK'",
        b64(text)
    );
    matches!(ps_run(&script).as_deref(), Ok("OK"))
}

pub fn system_info() -> String {
    let script = r#"
$os=Get-CimInstance Win32_OperatingSystem;
('OS:{0} {1}, Arch:{2}' -f $os.Caption.Trim(), $os.Version, $env:PROCESSOR_ARCHITECTURE)
"#;
    ps_run(script).unwrap_or_else(|_| "Информация недоступна".to_string())
}

// =========================================================================
// Приложения Apple-экосистемы на Windows не существуют — честно
// =========================================================================

pub fn send_message(to: &str, _text: &str) -> Result<String, String> {
    Err(format!(
        "Отправка сообщений через системное приложение не поддерживается на Windows ({to})"
    ))
}

/// Контактов, которым можно написать, на Windows нет: «Сообщения» — это
/// macOS. Писать можно только в Telegram.
pub fn known_contacts() -> Vec<String> {
    Vec::new()
}

fn save_record(folder: &str, ext: &str, body: &str) -> Result<std::path::PathBuf, String> {
    use std::{fs, io::Write};
    let dir = crate::io::paths::app_data_dir().join(folder);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!(
        "{}-{}.{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S-%f"),
        std::process::id(),
        ext
    ));
    let mut file = fs::File::create_new(&path).map_err(|e| e.to_string())?;
    file.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn add_note(title: &str, body: &str) -> Result<String, String> {
    let path = save_record("Notes", "txt", &format!("{title}\r\n\r\n{body}\r\n"))?;
    Ok(format!("Заметка сохранена в {}", path.display()))
}
pub fn create_event(title: &str, date: &str, time: &str) -> Result<String, String> {
    use chrono::{Local, NaiveDate, NaiveTime, Utc};
    let day = if date.trim().is_empty() {
        Local::now().date_naive()
    } else {
        NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d").map_err(|_| "Уточните дату события")?
    };
    let hour =
        NaiveTime::parse_from_str(time.trim(), "%H:%M").map_err(|_| "Уточните время события")?;
    let start = day.and_time(hour).format("%Y%m%dT%H%M%S");
    let now = Utc::now();
    let title = title
        .replace('\\', "\\\\")
        .replace(['\r', '\n'], " ")
        .replace(',', "\\,")
        .replace(';', "\\;");
    let draft = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Jarvis//Pulse//RU\r\nBEGIN:VEVENT\r\nUID:{}@jarvis.local\r\nDTSTAMP:{}\r\nDTSTART:{start}\r\nDURATION:PT1H\r\nSUMMARY:{title}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        now.timestamp_micros(),
        now.format("%Y%m%dT%H%M%SZ")
    );
    let path = save_record("Calendar", "ics", &draft)?;
    Ok(format!(
        "Подготовил файл события для импорта в календарь: {}",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encodes_utf8() {
        assert_eq!(b64("hello"), "aGVsbG8=");
        assert_eq!(b64(""), "");
        assert_eq!(b64("hi!"), "aGkh");
        // Кириллица — два байта UTF-8 на букву: «ё» → 0xD1 0x91 → «0ZE=».
        assert_eq!(b64("ё"), "0ZE=");
    }

    #[test]
    fn start_apps_parse_pairs() {
        let out = "Google Chrome|Chrome\n\
                   Calculator|Microsoft.WindowsCalculator_8wekyb3d8bbwe!App\n\
                   мусор без разделителя\n";
        let apps = parse_start_apps(out);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].0, "Google Chrome");
        assert_eq!(apps[1].1, "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
    }

    #[test]
    fn media_vk_maps_actions() {
        assert_eq!(media_vk("next"), 0xB0);
        assert_eq!(media_vk("previous"), 0xB1);
        assert_eq!(media_vk("stop"), 0xB2);
        assert_eq!(media_vk("pause"), 0xB3);
        assert_eq!(media_vk("play"), 0xB3);
    }
}

// =========================================================================
// Тонкие настройки системы: звук, медиа, оформление, сеть, питание
//

pub fn set_mute(muted: bool) -> Result<String, String> {
    if !jarvis_endpoint::system_mute(Some(muted)) || is_muted() != Some(muted) {
        return Err("Системный звук не изменился".into());
    }
    Ok(if muted {
        "Звук выключен"
    } else {
        "Звук включён"
    }
    .into())
}
pub fn is_muted() -> Option<bool> {
    jarvis_endpoint::system_sound().1
}
pub fn media_key(action: &str) -> Result<String, String> {
    let action = match action {
        "prev" => "previous",
        "toggle" | "play_pause" => "toggle",
        "play" | "pause" | "previous" | "next" | "stop" => action,
        _ => return Err("Неизвестная медиаклавиша".into()),
    };
    if send_media_key(action) {
        Ok("Команда отправлена плееру".into())
    } else {
        Err("Медиаклавиша недоступна".into())
    }
}
const THEME: &str = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
pub fn set_dark_mode(enabled: bool) -> Result<String, String> {
    ps_run(&format!(
        r#"
$p='{THEME}'
Set-ItemProperty -Path $p -Name AppsUseLightTheme -Type DWord -Value {v}
Set-ItemProperty -Path $p -Name SystemUsesLightTheme -Type DWord -Value {v}
'OK'
"#,
        v = u8::from(!enabled)
    ))?;
    if dark_mode_enabled() != Some(enabled) {
        return Err("Не удалось проверить тему Windows".into());
    }
    Ok("Тема Windows изменена. Некоторым приложениям нужен перезапуск.".into())
}
pub fn dark_mode_enabled() -> Option<bool> {
    match ps_run(&format!(
        "(Get-ItemProperty -Path '{THEME}').AppsUseLightTheme"
    ))
    .ok()?
    .trim()
    {
        "0" => Some(true),
        "1" => Some(false),
        _ => None,
    }
}

pub fn toggle_focus_mode() -> Result<String, String> {
    open::that("ms-settings:notifications").map_err(|e| e.to_string())?;
    Ok("Открыл параметры уведомлений. Выберите режим «Не беспокоить».".into())
}
fn change_radio(wifi: bool, enabled: bool) -> Result<String, String> {
    let name = if wifi { "Wi-Fi" } else { "Bluetooth" };
    if jarvis_endpoint::radio(wifi, Some(enabled)) != Some(enabled) {
        return Err(format!(
            "Не удалось переключить {name}. Проверьте устройство и разрешения Windows."
        ));
    }
    Ok(format!(
        "{} {}",
        name,
        if enabled {
            "включён"
        } else {
            "выключен"
        }
    ))
}
pub fn set_wifi(enabled: bool) -> Result<String, String> {
    change_radio(true, enabled)
}
pub fn wifi_enabled() -> Option<bool> {
    jarvis_endpoint::radio(true, None)
}
pub fn set_bluetooth(enabled: bool) -> Result<String, String> {
    change_radio(false, enabled)
}
pub fn bluetooth_enabled() -> Option<bool> {
    jarvis_endpoint::radio(false, None)
}
pub fn power_action(action: &str) -> Result<String, String> {
    match action {
        "sleep" if sleep_now() => Ok("Переход в спящий режим".into()),
        "lock" if lock_screen() => Ok("Экран заблокирован".into()),
        "shutdown" | "restart" | "logout" | "reboot" => {
            ps_run("$s=New-Object -ComObject Shell.Application; $s.ShutdownWindows(); 'OK'")?;
            Ok("Выберите действие и подтвердите его в окне Windows.".into())
        }
        _ => Err("Действие питания недоступно".into()),
    }
}
