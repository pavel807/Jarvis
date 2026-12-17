//! Task store (SQLite): active / queued / done tasks, notes and history.
//!
//! Ported from `freefall/tasks/__init__.py`.

use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS tasks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  title TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('active','queued','done')),
  created REAL NOT NULL,
  updated REAL NOT NULL
;
CREATE TABLE IF NOT EXISTS notes (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id INTEGER,
  text TEXT NOT NULL,
  created REAL NOT NULL
;
CREATE TABLE IF NOT EXISTS history (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id INTEGER,
  session TEXT,
  kind TEXT NOT NULL,
  text TEXT NOT NULL,
  created REAL NOT NULL
;
"#;

/// One task row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub status: String,
}

/// Source of new task ids (`None` → SQLite AUTOINCREMENT). The brain's Hub
/// can pass one shared counter so a task id is never reused while the brain
/// runs.
pub type NextId = Arc<dyn Fn() -> i64 + Send + Sync>;

/// SQLite-backed task store.
pub struct TaskStore {
    db: Connection,
    session: String,
    next_id: Option<NextId>,
}

impl TaskStore {
    /// Open (or create) the store. `":memory:"` creates an in-memory DB.
    pub fn open(
        path: impl AsRef<Path>,
        session: impl Into<String>,
        next_id: Option<NextId>,
        ) -> rusqlite::Result<Self> {
        let path_s = path.as_ref().to_string_lossy().to_string();
        let in_memory = path_s == ":memory:";
        if !in_memory && let Some(parent) = path.as_ref().parent() {
            let _ = std::fs::create_dir_all(parent);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
        let db = Connection::open(&path_s)?;
        // Task titles, notes and history can hold private user text: keep the
        // database file owner-only like the directory above.
        #[cfg(unix)]
        if !in_memory {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(
                path.as_ref(),
                std::fs::Permissions::from_mode(0o600),
            );
        }
        db.execute_batch(SCHEMA)?;
        if in_memory {
            // Sessions publish notes for every task.
            db.execute("CREATE INDEX IF NOT EXISTS notes_by_task ON notes(task_id)", [])?;
        }
        Ok(Self {
            db,
            session: session.into(),
            next_id,
        })
    }

    /// In-memory store with a session label.
    pub fn in_memory(session: impl Into<String>) -> rusqlite::Result<Self> {
        Self::open(":memory:", session, None)
    }

    pub fn close(self) {
        drop(self);
    }

    fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Task> {
        Ok(Task {
            id: r.get(0)?,
            title: r.get(1)?,
            status: r.get(2)?,
        })
    }

    fn now() -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    }

    /// Add a task. It becomes active when `activate` is true or no task is
    /// currently active.
    pub fn add(&mut self, title: &str, activate: bool) -> rusqlite::Result<Task> {
        let now = Self::now();
        let mut status = "queued";
        if activate || self.active()?.is_none() {
            self.deactivate()?;
            status = "active";
        }
        let explicit_id = self.next_id.as_ref().map(|f| f());
        self.db.execute(
            "INSERT INTO tasks (id, title, status, created, updated) VALUES (?,?,?,?,?)",
            params![explicit_id, title, status, now, now],
        )?;
        let id = self.db.last_insert_rowid();
        self.log("task_add", title, Some(id))?;
        Ok(Task {
            id,
            title: title.to_string(),
            status: status.to_string(),
        })
    }

    fn deactivate(&mut self) -> rusqlite::Result<()> {
        self.db.execute(
            "UPDATE tasks SET status='queued', updated=? WHERE status='active'",
            params![Self::now()],
        )?;
        Ok(())
    }

    /// Make `task_id` the single active task.
    pub fn activate(&mut self, task_id: i64) -> rusqlite::Result<Option<Task>> {
        if self.get(task_id)?.is_none() {
            return Ok(None);
        }
        self.deactivate()?;
        self.db.execute(
            "UPDATE tasks SET status='active', updated=? WHERE id=?",
            params![Self::now(), task_id],
        )?;
        self.log("task_activate", "", Some(task_id))?;
        self.get(task_id)
    }

    /// Mark a task done.
    pub fn done(&mut self, task_id: i64) -> rusqlite::Result<Option<Task>> {
        if self.get(task_id)?.is_none() {
            return Ok(None);
        }
        self.db.execute(
            "UPDATE tasks SET status='done', updated=? WHERE id=?",
            params![Self::now(), task_id],
        )?;
        self.log("task_done", "", Some(task_id))?;
        self.get(task_id)
    }

    pub fn get(&self, task_id: i64) -> rusqlite::Result<Option<Task>> {
        self.db
            .query_row(
                "SELECT id, title, status FROM tasks WHERE id=?",
                params![task_id],
                Self::row,
            )
            .optional()
    }

    pub fn active(&self) -> rusqlite::Result<Option<Task>> {
        self.db
            .query_row(
                "SELECT id, title, status FROM tasks WHERE status='active' ORDER BY updated DESC",
                [],
                Self::row,
            )
            .optional()
    }

    /// Tasks in id order, optionally filtered by status.
    pub fn list(&self, status: Option<&str>) -> rusqlite::Result<Vec<Task>> {
        let mut out = Vec::new();
        match status.filter(|s| !s.is_empty()) {
            Some(status) => {
                let mut stmt = self
                    .db
                    .prepare("SELECT id, title, status FROM tasks WHERE status=? ORDER BY id")?;
                let rows = stmt.query_map(params![status], Self::row)?;
                for r in rows {
                    out.push(r?);
                }
            }
            None => {
                let mut stmt = self
                    .db
                    .prepare("SELECT id, title, status FROM tasks ORDER BY id")?;
                let rows = stmt.query_map([], Self::row)?;
                for r in rows {
                    out.push(r?);
                }
            }
        }
        Ok(out)
    }

    /// The last `limit` tasks, in the same order as [`list`].
    pub fn recent(&self, limit: i64) -> rusqlite::Result<Vec<Task>> {
        let mut stmt = self
            .db
            .prepare("SELECT id, title, status FROM tasks ORDER BY id DESC LIMIT ?")?;
        let rows = stmt.query_map(params![limit], Self::row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        out.reverse();
        Ok(out)
    }

    /// Notes are append-only: new note ids and their targets without loading
    /// the text.
    pub fn note_targets_since(&self, note_id: i64) -> rusqlite::Result<Vec<(i64, Option<i64>)>> {
        let mut stmt = self
            .db
            .prepare("SELECT id, task_id FROM notes WHERE id > ? ORDER BY id")?;
        let rows = stmt.query_map(params![note_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Save a note for the active task (or unassigned when there is none).
    pub fn note(&mut self, text: &str, task_id: Option<i64>) -> rusqlite::Result<()> {
        let target = match task_id {
            Some(id) => Some(id),
            None => self.active()?.map(|t| t.id),
        };
        self.note_for(target, text)
    }

    /// Save to the chosen task. An unassigned note stays unassigned.
    pub fn note_for(&mut self, task_id: Option<i64>, text: &str) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO notes (task_id, text, created) VALUES (?,?,?)",
            params![task_id, text, Self::now()],
        )?;
        Ok(())
    }

    /// The newest `limit` notes (or notes for one task) in chronological order.
    pub fn notes(&self, task_id: Option<i64>, limit: i64) -> rusqlite::Result<Vec<String>> {
        let mut out = Vec::new();
        match task_id {
            None => {
                let mut stmt = self
                    .db
                    .prepare("SELECT text FROM notes ORDER BY id DESC LIMIT ?")?;
                let rows = stmt.query_map(params![limit], |r| r.get::<_, String>(0))?;
                for r in rows {
                    out.push(r?);
                }
            }
            Some(id) => {
                let mut stmt = self
                    .db
                    .prepare("SELECT text FROM notes WHERE task_id=? ORDER BY id DESC LIMIT ?")?;
                let rows = stmt.query_map(params![id, limit], |r| r.get::<_, String>(0))?;
                for r in rows {
                    out.push(r?);
                }
            }
        }
        out.reverse();
        Ok(out)
    }

    /// Append a history row.
    pub fn log(
        &mut self,
        kind: &str,
        text: &str,
        task_id: Option<i64>,
        ) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO history (task_id, session, kind, text, created) VALUES (?,?,?,?,?)",
            params![task_id, self.session, kind, text, Self::now()],
        )?;
        Ok(())
    }

    /// A short multi-line summary of unfinished tasks (`none` when empty).
    pub fn summary(&self) -> rusqlite::Result<String> {
        let mut stmt = self
            .db
            .prepare("SELECT id, title, status FROM tasks WHERE status!='done' ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut lines = Vec::new();
        for r in rows {
            let (id, title, status) = r?;
            lines.push(format!("#{id} [{status}] {title}"));
        }
        if lines.is_empty() {
            Ok("none".into())
        } else {
            Ok(lines.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, Ordering};

    #[test]
    fn add_activate_done_cycle() {
        let mut s = TaskStore::in_memory("sess").unwrap();
        let t1 = s.add("first", false).unwrap();
        assert_eq!(t1.status, "active");
        let t2 = s.add("second", false).unwrap();
        assert_eq!(t2.status, "queued");
        assert_eq!(s.active().unwrap().unwrap().id, t1.id);
        let activated = s.activate(t2.id).unwrap().unwrap();
        assert_eq!(activated.status, "active");
        assert_eq!(s.get(t1.id).unwrap().unwrap().status, "queued");
        let done = s.done(t2.id).unwrap().unwrap();
        assert_eq!(done.status, "done");
        assert_eq!(s.list(Some("done")).unwrap().len(), 1);
        assert_eq!(s.summary().unwrap(), format!("#{} [queued] first", t1.id));
        assert_eq!(s.recent(10).unwrap().len(), 2);
    }

    #[test]
    fn notes_and_ids() {
        let counter = Arc::new(AtomicI64::new(100));
        let c2 = counter.clone();
        let next: NextId = Arc::new(move || c2.fetch_add(1, Ordering::SeqCst));
        let mut s = TaskStore::open(":memory:", "sess", Some(next)).unwrap();
        let t = s.add("task", true).unwrap();
        assert_eq!(t.id, 100);
        s.note("remember this", None).unwrap();
        s.note_for(None, "unassigned").unwrap();
        assert_eq!(s.notes(None, 10).unwrap(), vec!["remember this", "unassigned"]);
        assert_eq!(s.notes(Some(100), 10).unwrap(), vec!["remember this"]);
        let targets = s.note_targets_since(0).unwrap();
        assert_eq!(targets, vec![(1, Some(100)), (2, None)]);
    }

    #[test]
    fn persists_to_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("tasks.db");
        {
            let mut s = TaskStore::open(&path, "s1", None).unwrap();
            s.add("persisted", true).unwrap();
        }
        let s = TaskStore::open(&path, "s2", None).unwrap();
        assert_eq!(s.list(None).unwrap()[0].title, "persisted");
    }
}
