//! Local-only JSONL log of timings and events. Nothing ever leaves the machine.
//!
//! Ported from `freefall/telemetry.py`. One file per session under `runs/`.
//! Each line is a JSON object with `t` (session seconds), `type` and fields.
//! Frames are not stored, only their sizes and timestamps. Typed text is
//! stored, so treat `runs/` as private.

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use serde_json::Value;

use crate::clock::SessionClock;
use crate::redact::redact;

fn default_session_id() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (hh, mm, ss) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    // Short stable-ish suffix without a rand dependency.
    let mut x = u64::try_from(now.as_nanos()).unwrap_or(u64::MAX)
        ^ (u64::from(std::process::id()) << 17)
        ^ 0x9E37_79B9_7F4A_7C15;
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    format!(
        "{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}-{:06x}",
        x & 0xFFFFFF
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let month = u32::try_from(m).unwrap_or(1);
    let day = u32::try_from(d).unwrap_or(1);
    (if m <= 2 { y + 1 } else { y }, month, day)
}

/// Session ids become file names under `runs_dir`: keep them to a single
/// safe path component so a caller cannot escape the directory.
fn valid_session_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && id.len() <= 128
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A JSON string scrubbed of secrets before it reaches the run log
/// (rust-skills: obs-no-sensitive-data).
struct RedactedStr<'a>(&'a str);

impl Serialize for RedactedStr<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&redact(self.0, &[]))
    }
}

/// A `Value` serialized with every nested string scrubbed. Avoids cloning
/// the value just to redact it.
struct RedactedValue<'a>(&'a Value);

impl Serialize for RedactedValue<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::String(s) => serializer.serialize_str(&redact(s, &[])),
            Value::Array(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(&RedactedValue(item))?;
                }
                seq.end()
            }
            Value::Object(map) => {
                let mut m = serializer.serialize_map(Some(map.len()))?;
                for (k, v) in map {
                    m.serialize_entry(k, &RedactedValue(v))?;
                }
                m.end()
            }
            other => other.serialize(serializer),
        }
    }
}

/// One telemetry record serialized without copying its fields.
struct EventRecord<'a> {
    t: f64,
    kind: &'a str,
    fields: &'a [(&'a str, Value)],
}

impl Serialize for EventRecord<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(2 + self.fields.len()))?;
        map.serialize_entry("t", &self.t)?;
        map.serialize_entry("type", self.kind)?;
        for (k, v) in self.fields {
            map.serialize_entry(k, &RedactedValue(v))?;
        }
        map.end()
    }
}

/// String-valued telemetry fields, borrowing the strings.
struct EventStringsRecord<'a> {
    t: f64,
    kind: &'a str,
    fields: &'a [(&'a str, String)],
}

impl Serialize for EventStringsRecord<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(2 + self.fields.len()))?;
        map.serialize_entry("t", &self.t)?;
        map.serialize_entry("type", self.kind)?;
        for (k, v) in self.fields {
            map.serialize_entry(k, &RedactedStr(v))?;
        }
        map.end()
    }
}

/// Local JSONL telemetry log.
pub struct Telemetry {
    pub clock: SessionClock,
    pub session_id: String,
    pub enabled: bool,
    pub path: Option<PathBuf>,
    file: Mutex<Option<File>>,
}

impl Telemetry {
    /// Open a run log under `runs_dir`. Errors opening the file are returned
    /// (the Python constructor also raises).
    pub fn open(
        runs_dir: impl AsRef<Path>,
        clock: SessionClock,
        session_id: Option<String>,
        enabled: bool,
    ) -> std::io::Result<Self> {
        let session_id = session_id.unwrap_or_else(default_session_id);
        if !valid_session_id(&session_id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid telemetry session id",
            ));
        }
        let mut path = None;
        let mut file = None;
        if enabled {
            let dir = runs_dir.as_ref();
            std::fs::create_dir_all(dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            }
            let p = dir.join(format!("{session_id}.jsonl"));
            #[cfg(unix)]
            let f = {
                use std::os::unix::fs::OpenOptionsExt;
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .mode(0o600)
                    .open(&p)?
            };
            #[cfg(not(unix))]
            let f = OpenOptions::new().create(true).append(true).open(&p)?;
            path = Some(p);
            file = Some(f);
        }
        Ok(Self {
            clock,
            session_id,
            enabled,
            path,
            file: Mutex::new(file),
        })
    }

    /// Create a telemetry log with a fresh session clock.
    pub fn new(
        runs_dir: impl AsRef<Path>,
        session_id: Option<String>,
        enabled: bool,
    ) -> std::io::Result<Self> {
        Self::open(runs_dir, SessionClock::new(), session_id, enabled)
    }

    fn write_json_line<T: Serialize>(&self, record: &T) {
        let Ok(mut line) = serde_json::to_string(record) else {
            return;
        };
        line.push('\n');
        let mut guard = self.file.lock().unwrap_or_else(|e| e.into_inner());
        let Some(fh) = guard.as_mut() else {
            return;
        };
        let _ = fh.write_all(line.as_bytes());
        let _ = fh.flush();
    }

    /// Append one event with fields. `t` is session seconds.
    pub fn event(&self, type_: &str, fields: &[(&str, Value)]) {
        let t = (self.clock.now() * 10_000.0).round() / 10_000.0;
        let record = EventRecord {
            t,
            kind: type_,
            fields,
        };
        self.write_json_line(&record);
    }

    /// Convenience: string-valued fields.
    pub fn event_strings(&self, type_: &str, fields: &[(&str, String)]) {
        let t = (self.clock.now() * 10_000.0).round() / 10_000.0;
        let record = EventStringsRecord {
            t,
            kind: type_,
            fields,
        };
        self.write_json_line(&record);
    }

    pub fn close(&self) {
        let mut g = self.file.lock().unwrap_or_else(|e| e.into_inner());
        *g = None;
    }
}

/// Error reading a run log record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRecordError {
    pub line: usize,
    pub message: String,
    pub unterminated: bool,
}

impl fmt::Display for RunRecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for RunRecordError {}

/// Read events in order, identifying a possibly interrupted final write.
pub fn iter_run(path: impl AsRef<Path>) -> Result<Vec<Value>, RunRecordError> {
    let fh = File::open(path).map_err(|e| RunRecordError {
        line: 0,
        message: e.to_string(),
        unterminated: false,
    })?;
    let mut reader = BufReader::new(fh);
    let mut out = Vec::new();
    let mut raw = Vec::new();
    let mut lineno = 0usize;
    loop {
        raw.clear();
        let n = reader
            .read_until(b'\n', &mut raw)
            .map_err(|e| RunRecordError {
                line: lineno + 1,
                message: e.to_string(),
                unterminated: false,
            })?;
        if n == 0 {
            break;
        }
        lineno += 1;
        // Windows PowerShell may prepend a BOM to the file, never to each record.
        if lineno == 1 && raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
            raw.drain(..3);
        }
        if raw.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        let unterminated = !raw.ends_with(b"\n");
        let line = match std::str::from_utf8(&raw) {
            Ok(s) => s,
            Err(e) => {
                let unexpected_eof = e.error_len().is_none();
                return Err(RunRecordError {
                    line: lineno,
                    message: "invalid UTF-8".into(),
                    unterminated: unterminated && unexpected_eof,
                });
            }
        };
        let record: Value = serde_json::from_str(line).map_err(|_| RunRecordError {
            line: lineno,
            message: "invalid JSON record".into(),
            unterminated,
        })?;
        let valid = record.get("type").is_some_and(Value::is_string);
        if !valid {
            return Err(RunRecordError {
                line: lineno,
                message: "expected an event object with a string type".into(),
                unterminated: false,
            });
        }
        out.push(record);
    }
    Ok(out)
}

/// Read all events from a run log.
pub fn read_run(path: impl AsRef<Path>) -> Result<Vec<Value>, RunRecordError> {
    iter_run(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_events() {
        let dir = tempfile::tempdir().unwrap();
        let tel = Telemetry::new(dir.path(), Some("session".into()), true).unwrap();
        tel.event(
            "frame",
            &[("seq", Value::from(3)), ("w", Value::from(1280))],
        );
        tel.event("done", &[("summary", Value::from("ok"))]);
        tel.close();
        let path = tel.path.clone().unwrap();
        let rows = read_run(&path).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["type"], "frame");
        assert_eq!(rows[0]["seq"], 3);
        assert!(rows[0]["t"].is_number());
        assert_eq!(rows[1]["summary"], "ok");
    }

    #[test]
    fn rejects_path_traversal_session_id() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["../escape", "a/b", "..", "", ".hidden", "a\\b"] {
            let err = Telemetry::new(dir.path(), Some(bad.to_string()), true)
                .err()
                .expect("invalid session id must be rejected");
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{bad:?}");
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn redacts_secrets_in_fields() {
        let dir = tempfile::tempdir().unwrap();
        let tel = Telemetry::new(dir.path(), Some("redact".into()), true).unwrap();
        tel.event_strings(
            "err",
            &[("detail", "Bearer abcdef1234567890 failed".to_string())],
        );
        tel.close();
        let rows = read_run(tel.path.as_ref().unwrap()).unwrap();
        let detail = rows[0]["detail"].as_str().unwrap();
        assert!(!detail.contains("abcdef1234567890"), "{detail}");
        assert!(detail.contains("[redacted]"), "{detail}");
    }

    #[test]
    fn disabled_telemetry_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let tel = Telemetry::new(dir.path(), Some("off".into()), false).unwrap();
        assert!(tel.path.is_none());
        tel.event("x", &[]);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn iter_run_reports_partial_last_line() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("r.jsonl");
        std::fs::write(&p, "{\"type\":\"a\"}\n{\"type\":").unwrap();
        let err = iter_run(&p).unwrap_err();
        assert_eq!(err.line, 2);
        assert!(err.unterminated);
    }

    #[test]
    fn iter_run_handles_bom() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("r.jsonl");
        std::fs::write(&p, b"\xEF\xBB\xBF{\"type\":\"a\"}\n").unwrap();
        let rows = read_run(&p).unwrap();
        assert_eq!(rows.len(), 1);
    }
}
