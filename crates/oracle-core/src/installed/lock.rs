//! The lock that a command holds while it writes to a download location.

use std::fs::{File, TryLockError};
use std::path::Path;

use crate::installed::RecordError;

/// The name of the file inside a download location that a command locks
/// while it writes to the location.
const LOCK_FILE: &str = ".lock";

/// The lock of a download location, held until the value is dropped.
#[derive(Debug)]
#[must_use = "the location is locked only while the value lives"]
pub struct Lock {
    file: Option<File>,
}

impl Drop for Lock {
    fn drop(&mut self) {
        // A concurrently spawned process may briefly inherit the descriptor
        // before exec closes it. Release the lock itself when this guard ends.
        if let Some(file) = &self.file {
            let _ = file.unlock();
        }
    }
}

/// Locks the download location `root` for a command that writes to it, and
/// creates the folder. On a file system without locks, the location is used
/// without one.
///
/// # Errors
///
/// Returns [`RecordError::Locked`] when another command holds the lock, and
/// [`RecordError::Io`] when the lock file cannot be made.
pub fn lock(root: &Path) -> Result<Lock, RecordError> {
    let io = |path: &Path| {
        let path = path.to_owned();
        move |source| RecordError::Io { path, source }
    };
    std::fs::create_dir_all(root).map_err(io(root))?;
    let path = root.join(LOCK_FILE);
    let file = File::create(&path).map_err(io(&path))?;
    // A command that only looks, through `is_locked`, holds the lock for an
    // instant, so a held lock is asked for once more.
    for attempt in 0..2 {
        match file.try_lock() {
            Ok(()) => return Ok(Lock { file: Some(file) }),
            Err(TryLockError::WouldBlock) if attempt == 0 => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(TryLockError::WouldBlock) => return Err(RecordError::Locked),
            Err(TryLockError::Error(_)) => return Ok(Lock { file: None }),
        }
    }
    Err(RecordError::Locked)
}

/// Returns true when another command holds the lock of the location `root`
/// now, as `download` and `update` do while they write to it.
///
/// The lock is tried for reading and let go at once. A command that starts
/// in that moment asks for the lock once more, so it does not stop for it.
#[must_use]
pub fn is_locked(root: &Path) -> bool {
    // ponytail: a command that starts in that moment finds the lock held and
    // stops; ask only after a problem was found, as `verify` does.
    File::open(root.join(LOCK_FILE)).is_ok_and(|file| match file.try_lock_shared() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(error) => matches!(error, TryLockError::WouldBlock),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    #[test]
    fn a_location_is_locked_by_one_command_at_a_time() {
        let root = fixtures::temp("lock");
        let _ = std::fs::remove_dir_all(&root);
        let never = is_locked(&root);
        let first = lock(&root).unwrap();
        let second = lock(&root);
        let held = is_locked(&root);
        drop(first);
        let third = lock(&root).is_ok();

        assert!(matches!(second, Err(RecordError::Locked)));
        assert!(third);
        // A lock that is let go within an instant, as `is_locked` lets it
        // go, is taken on the second try.
        let brief = lock(&root).unwrap();
        let let_go = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            drop(brief);
        });
        let taken = lock(&root).is_ok();
        let_go.join().unwrap();
        assert!(taken);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!never && held);
    }
}
