//! One update at a time, whoever started it.

use super::{read_state, running, now};
use std::fs::{File, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

pub const FILE: &str = "update.lock";
/// `held` keeps the lock for an instant: an update that starts then waits instead of being refused.
const PATIENCE: Duration = Duration::from_secs(1);

/// Unlocked when dropped, not only closed: a child another thread is starting shares the file until it runs its program.
pub(super) struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Freed when dropped, and when the process ends.
pub(super) fn take(dir: &Path) -> anyhow::Result<Lock> {
    std::fs::create_dir_all(dir)?;
    let file = File::options().write(true).create(true).truncate(false).open(dir.join(FILE))?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Lock(file)),
            Err(TryLockError::WouldBlock) if start.elapsed() < PATIENCE => std::thread::sleep(Duration::from_millis(20)),
            Err(TryLockError::WouldBlock) => anyhow::bail!("an update is already running"),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

fn held(dir: &Path) -> bool {
    File::open(dir.join(FILE)).is_ok_and(|file| {
        let look = file.try_lock_shared();
        // As in `Lock`: closing alone would leave this look in such a child.
        let _ = file.unlock();
        matches!(look, Err(TryLockError::WouldBlock))
    })
}

pub fn in_progress(dir: &Path) -> bool {
    held(dir) || read_state(dir).is_some_and(|s| running(&s, now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_at_the_lock_never_refuses_an_update() {
        let dir = tempfile::tempdir().unwrap();
        drop(take(dir.path()).unwrap());
        let look = File::open(dir.path().join(FILE)).unwrap();
        look.try_lock_shared().unwrap();
        assert!(!held(dir.path()), "two looks at once");
        let end = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(look);
        });
        let lock = take(dir.path()).unwrap();
        end.join().unwrap();
        assert!(held(dir.path()) && take(dir.path()).is_err());
        drop(lock);
        assert!(!held(dir.path()));
    }

    #[test]
    fn a_copy_of_the_lock_a_child_still_holds_does_not_keep_it() {
        let dir = tempfile::tempdir().unwrap();
        let lock = take(dir.path()).unwrap();
        // What a child another thread is starting holds until it runs its program.
        let copy = lock.0.try_clone().unwrap();
        drop(lock);
        assert!(!held(dir.path()));
        take(dir.path()).unwrap();
        drop(copy);
    }

}
