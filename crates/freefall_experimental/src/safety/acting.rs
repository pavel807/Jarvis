//! One agent acts on this computer at a time.
//!
//! Ported from `freefall/safety/acting.py`. A run that moves the pointer or
//! types holds an exclusive lock on a fixed file in the user's home,
//! whatever `data_dir` says. Another run that would act refuses to start.

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::PathBuf;

pub const FILE_NAME: &str = "acting.lock";

pub const MESSAGE: &str = "Another Freefall agent is acting on this computer. Stop it first (Esc twice, or Stop in the app), then try again.";

/// Another run holds the acting lock.
#[derive(Debug, Clone)]
pub struct AgentActing {
    pub message: String,
}

impl Default for AgentActing {
    fn default() -> Self {
        Self {
            message: MESSAGE.to_string(),
        }
    }
}

impl fmt::Display for AgentActing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AgentActing {}

/// The lock file cannot be created or opened: the run refuses, since it
/// could not tell whether another one acts.
#[derive(Debug)]
pub struct LockUnavailable {
    pub message: String,
}

impl fmt::Display for LockUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LockUnavailable {}

impl From<LockUnavailable> for AgentActing {
    fn from(v: LockUnavailable) -> Self {
        AgentActing {
            message: v.message,
        }
    }
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Fixed per user: a run cannot pick another lock with --data-dir.
pub fn lock_path() -> PathBuf {
    home_dir().join(".freefall").join(FILE_NAME)
}

/// Holds the acting lock for its lifetime; closing/dropping the file
/// releases it (including on crash).
#[derive(Debug)]
pub struct ActingGuard {
    file: File,
}

impl Drop for ActingGuard {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn lock_unavailable(e: &io::Error) -> AgentActing {
    AgentActing::from(LockUnavailable {
        message: format!(
            "Freefall cannot create its acting lock ({}), so it will not act. Check that your home folder is writable, then try again.",
            e
        ),
    })
}

/// Hold the acting lock for the duration of the returned guard. Returns
/// `AgentActing` at once if another run holds it, `LockUnavailable` if the
/// lock file cannot be opened.
pub fn acting() -> Result<ActingGuard, AgentActing> {
    let path = lock_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| lock_unavailable(&e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let mut opts = OpenOptions::new();
    opts.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(&path).map_err(|e| lock_unavailable(&e))?;
    match file.try_lock() {
        Ok(()) => Ok(ActingGuard { file }),
        Err(std::fs::TryLockError::WouldBlock) => Err(AgentActing::default()),
        // Lock call failed (e.g. unsupported filesystem): refuse.
        Err(std::fs::TryLockError::Error(e)) => Err(lock_unavailable(&e)),
    }
}

/// Hold the acting lock for the block, with a fixed lock path (tests).
pub fn acting_at(path: &std::path::Path) -> Result<ActingGuard, AgentActing> {
    let mut opts = OpenOptions::new();
    opts.create(true).read(true).write(true);
    let file = opts.open(path).map_err(|e| lock_unavailable(&e))?;
    match file.try_lock() {
        Ok(()) => Ok(ActingGuard { file }),
        Err(std::fs::TryLockError::WouldBlock) => Err(AgentActing::default()),
        Err(std::fs::TryLockError::Error(e)) => Err(lock_unavailable(&e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_lock_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("acting.lock");
        let guard = acting_at(&path).unwrap();
        let err = acting_at(&path).unwrap_err();
        assert_eq!(err.to_string(), MESSAGE);
        drop(guard);
        let _guard = acting_at(&path).unwrap();
    }
}
