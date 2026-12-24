//! Журнал активности: что Джарвис делал.
//!
//! Записи живут на диске (`activity.jsonl` в каталоге данных приложения).
//! Файл — источник правды: перезапуск приложения не стирает историю.

use jarvis_core::events::JarvisEvent;
use jarvis_core::paths;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Больше 500 строк журнал не хранит: старые вытесняются.
const MAX_LINES: usize = 500;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// Запись журнала.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEntry {
    pub id: String,
    /// "user" | "assistant" | "action" | "system" | "error" | "download".
    pub kind: String,
    pub title: Option<String>,
    pub text: String,
    /// Миллисекунды с начала эпохи.
    pub at: u64,
    pub detail: Option<String>,
    pub ok: Option<bool>,
}

/// Файл журнала рядом с остальными данными приложения.
pub fn path() -> PathBuf {
    paths::app_data_dir().join("activity.jsonl")
}

/// Новая запись с текущим временем и уникальным идентификатором.
pub fn entry(
    kind: &str,
    title: Option<String>,
    text: impl Into<String>,
    detail: Option<String>,
    ok: Option<bool>,
) -> ActivityEntry {
    ActivityEntry {
        id: new_id(),
        kind: kind.to_string(),
        title,
        text: text.into(),
        at: now_ms(),
        detail,
        ok,
    }
}

/// Запись журнала по событию ядра.
///
/// Потоковые куски ответа и уровень звука в журнал не попадают: это шум,
/// а не история.
pub fn entry_from_event(event: &JarvisEvent) -> Option<ActivityEntry> {
    let (kind, title, text, ok) = match event {
        JarvisEvent::Transcript { text } => ("user", Some("Голос".to_string()), text.clone(), None),
        JarvisEvent::Reply { text } | JarvisEvent::LlmDone { text } => {
            ("assistant", Some("Ответ".to_string()), text.clone(), None)
        }
        JarvisEvent::ActionStarted { tool, summary } => {
            ("action", Some(tool.clone()), summary.clone(), None)
        }
        JarvisEvent::ActionResult { ok, summary } => (
            "action",
            Some(if *ok {
                "Готово".to_string()
            } else {
                "Не выполнено".to_string()
            }),
            summary.clone(),
            Some(*ok),
        ),
        JarvisEvent::Error { message } => {
            ("error", Some("Ошибка".to_string()), message.clone(), None)
        }
        JarvisEvent::WakeWordDetected { name, score } => (
            "system",
            Some("Активация".to_string()),
            format!("{name} ({score:.2})"),
            None,
        ),
        JarvisEvent::CommandNotFound { text } => (
            "system",
            Some("Команда не найдена".to_string()),
            text.clone(),
            None,
        ),
        JarvisEvent::TimerStarted {
            label,
            seconds,
            kind,
            ..
        } => (
            "system",
            Some("Таймер".to_string()),
            format!("{label} · {seconds} с · {}", kind_name(*kind)),
            None,
        ),
        JarvisEvent::TimerFired {
            label,
            seconds,
            kind,
            ..
        } => (
            "system",
            Some("Таймер сработал".to_string()),
            format!("{label} · {seconds} с · {}", kind_name(*kind)),
            None,
        ),
        JarvisEvent::DownloadProgress { what, percent } => {
            ("download", Some(what.clone()), format!("{percent}%"), None)
        }
        _ => return None,
    };
    Some(entry(kind, title, text, None, ok))
}

/// Журнал с диска, свежие записи первыми.
pub fn load() -> Vec<ActivityEntry> {
    let Ok(content) = std::fs::read_to_string(path()) else {
        return Vec::new();
    };
    let mut entries: Vec<ActivityEntry> = content
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    entries.reverse();
    entries
}

// A single FIFO keeps user messages and replies in order. Never scan the
// history file from the audio event pump or from the GPUI thread.
use std::sync::{OnceLock, mpsc};
enum Job {
    Append(ActivityEntry),
    Clear(mpsc::Sender<()>),
    Flush(mpsc::Sender<()>),
}
static WRITER: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
fn writer() -> &'static mpsc::Sender<Job> {
    WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for job in rx {
                match job {
                    Job::Append(entry) => {
                        if let Err(err) = write_entry(&entry) {
                            eprintln!("Jarvis journal: {err}");
                        }
                    }
                    Job::Clear(done) => {
                        remove_journal();
                        let _ = done.send(());
                    }
                    Job::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        tx
    })
}
pub fn append(entry: &ActivityEntry) {
    let _ = writer().send(Job::Append(entry.clone()));
}
pub fn clear() {
    let (tx, rx) = mpsc::channel();
    if writer().send(Job::Clear(tx)).is_ok() {
        let _ = rx.recv_timeout(std::time::Duration::from_secs(1));
    }
}
pub fn flush() {
    if let Some(writer) = WRITER.get() {
        let (tx, rx) = mpsc::channel();
        if writer.send(Job::Flush(tx)).is_ok() {
            let _ = rx.recv_timeout(std::time::Duration::from_millis(400));
        }
    }
}
/// Дописать запись в журнал и подрезать файл до `MAX_LINES`.
fn write_entry(entry: &ActivityEntry) -> std::io::Result<()> {
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let line = serde_json::to_string(entry).map_err(|e| std::io::Error::other(e.to_string()))?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    writeln!(file, "{line}")?;
    drop(file);
    trim(&path);
    Ok(())
}

/// Очистить журнал.
fn remove_journal() {
    let path = path();
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
}

fn trim(path: &Path) {
    let Ok(content) = std::fs::read_to_string(path) else {
        return;
    };
    let lines: Vec<&str> = content.lines().collect();
    if lines.len() <= MAX_LINES {
        return;
    }
    let mut kept = lines[lines.len() - MAX_LINES..].join("\n");
    kept.push('\n');
    let _ = std::fs::write(path, kept);
}

fn new_id() -> String {
    format!("{}-{}", now_ms(), SEQ.fetch_add(1, Ordering::SeqCst))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn kind_name(kind: jarvis_core::events::TimerKind) -> &'static str {
    match kind {
        jarvis_core::events::TimerKind::Timer => "таймер",
        jarvis_core::events::TimerKind::Alarm => "будильник",
    }
}
