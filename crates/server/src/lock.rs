//! The lock that says a server uses a data folder.
//!
//! `serve` holds it for as long as it runs. Whatever must not run beside a
//! server, such as a restore, asks for the same lock and is refused while
//! somebody holds it. It is an advisory lock of the operating system on a
//! file in the data folder, so it goes away with the process, however that
//! ends.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;

/// The name of the lock file in the data folder.
pub const LOCK_FILE: &str = "lafamilia.lock";

#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error(
        "a server is using the data folder {0}: stop it first (or, to read, use `backup`, which may run beside it)"
    )]
    InUse(String),
    #[error("cannot lock the data folder {path}: {reason}")]
    Io { path: String, reason: String },
}

/// Held for as long as this value lives.
#[derive(Debug)]
pub struct DataLock {
    _file: File,
}

impl DataLock {
    /// Takes the lock, making the data folder and the lock file if they are
    /// not there. Fails at once if another process holds it.
    pub fn acquire(data_dir: &Path) -> Result<Self, LockError> {
        let io = |reason: String| LockError::Io {
            path: data_dir.display().to_string(),
            reason,
        };
        std::fs::create_dir_all(data_dir).map_err(|e| io(e.to_string()))?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(data_dir.join(LOCK_FILE))
            .map_err(|e| io(e.to_string()))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(LockError::InUse(data_dir.display().to_string())),
            Err(TryLockError::Error(e)) => Err(io(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_holder_is_refused_until_the_first_lets_go() {
        let dir = tempfile::tempdir().unwrap();
        let first = DataLock::acquire(dir.path()).unwrap();
        assert!(matches!(
            DataLock::acquire(dir.path()),
            Err(LockError::InUse(_))
        ));
        drop(first);
        assert!(DataLock::acquire(dir.path()).is_ok());
    }
}
