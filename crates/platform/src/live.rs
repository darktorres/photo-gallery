//! The liveness sidecar of a run's log: `<run>.live`, which the process that writes the log holds locked for as long as it
//! runs. The OS releases the lock when the process ends, however it ends (a crash or a kill included), so a sidecar that
//! is not locked belongs to a process that is gone. The sidecar says whether a process is holding it, not what the process
//! did: the log says that, and a missing sidecar is no evidence either way.
//!
//! The lock is std's `File::try_lock` on both platforms (the same lock `pg-dbfile` takes on its database files). On Windows
//! the sidecar is shared for reading and writing but not deleting, so a locked sidecar cannot be removed.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

use crate::diag;

/// What a run's sidecar says about its process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Liveness {
    /// The sidecar is locked: the process that holds it is running.
    Live,
    /// The sidecar is not locked: its process has ended, cleanly or not.
    Dead,
    /// No verdict: the sidecar is missing, or it can't be opened or locked. Such a run is skipped, never deleted.
    Unknown,
}

/// The lock a process keeps on its `<run>.live` for as long as the value lives. Dropping it, or the process ending, releases
/// the lock.
#[derive(Debug)]
pub struct LiveFile {
    _held: File,
}

impl LiveFile {
    /// Creates the sidecar at `path` if it is missing and takes its lock. An error when the file can't be made or opened,
    /// or when another handle already holds the lock.
    pub fn hold(path: &Path) -> io::Result<LiveFile> {
        let file = open_sidecar(path, true)?;
        match file.try_lock() {
            Ok(()) => Ok(LiveFile { _held: file }),
            Err(TryLockError::WouldBlock) => {
                tracing::trace!(path = %path.display(), "the sidecar is held by another handle: its run is live");
                Err(io::Error::new(io::ErrorKind::WouldBlock, "the run's liveness sidecar is already locked"))
            }
            Err(TryLockError::Error(error)) => Err(error),
        }
    }
}

/// The verdict on the sidecar at `path`: `Live` when another handle holds its lock, `Dead` when the lock is free (the lock
/// is taken and released again here), and `Unknown` for any error, a missing file included.
pub fn liveness(path: &Path) -> Liveness {
    let file = match OpenOptions::new().read(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(path = %path.display(), "no sidecar: no verdict on the run");
            return Liveness::Unknown;
        }
        Err(error) => {
            diag::failure("sidecar_unreadable", &error.to_string());
            return Liveness::Unknown;
        }
    };
    let verdict = match file.try_lock() {
        Ok(()) => {
            // Released at once; the handle's close would release it too, so a failure here is only a trace.
            if let Err(error) = file.unlock() {
                tracing::trace!(path = %path.display(), %error, "the sidecar's probe lock not released now");
            }
            Liveness::Dead
        }
        Err(TryLockError::WouldBlock) => Liveness::Live,
        Err(TryLockError::Error(error)) => {
            diag::failure("sidecar_lock_failed", &error.to_string());
            Liveness::Unknown
        }
    };
    tracing::trace!(path = %path.display(), verdict = ?verdict, "liveness of a run's sidecar");
    verdict
}

/// The exclusive lock on a dead run's sidecar, which the claimant holds while the value lives. Whoever wins the claim is the
/// one process that appends the run's `session_end{died}`; a second claimant finds the lock taken. The caller checks the
/// log for a `session_end` before it appends, since a claim can be won again after the first one ends.
#[derive(Debug)]
pub struct DeadClaim {
    _held: File,
}

/// Claims the dead run whose sidecar is at `path`: `Some` when its lock was free and is now held by the claim, `None` when
/// another handle holds it (a live run, or another claimant). The sidecar must exist; a missing one is an error.
pub fn claim_dead(path: &Path) -> io::Result<Option<DeadClaim>> {
    let file = open_sidecar(path, false)?;
    match file.try_lock() {
        Ok(()) => {
            tracing::trace!(path = %path.display(), "claim won on a dead run's sidecar");
            Ok(Some(DeadClaim { _held: file }))
        }
        Err(TryLockError::WouldBlock) => {
            tracing::trace!(path = %path.display(), "claim lost: another handle holds the sidecar");
            Ok(None)
        }
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// Opens the sidecar at `path` for locking: readable (a lock needs read or write access), appendable, created when
/// `create` is set. On Windows it is shared for reading and writing but not deleting.
fn open_sidecar(path: &Path, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    let options = options.read(true).append(true).create(create);
    #[cfg(windows)]
    let options = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
    };
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{ChildGuard, run_folder};
    use std::time::Duration;

    // The three outcomes, with one process: a second handle on a locked file fails its try_lock with WouldBlock on both
    // platforms, which is what a live process looks like from outside. The dead case is the same sidecar once it is released.
    #[test]
    fn a_held_sidecar_is_live_and_a_released_one_is_dead() {
        let dir = run_folder("scratch_platform", "live").unwrap();
        let path = dir.join("run.live");
        assert_eq!(liveness(&path), Liveness::Unknown, "a missing sidecar is no evidence of death");
        let held = LiveFile::hold(&path).unwrap();
        assert_eq!(liveness(&path), Liveness::Live);
        drop(held);
        assert_eq!(liveness(&path), Liveness::Dead);
        // The probe released its lock again, so the file is still free to claim.
        assert_eq!(liveness(&path), Liveness::Dead);
    }

    #[test]
    fn a_second_hold_on_a_live_sidecar_is_refused() {
        let dir = run_folder("scratch_platform", "live-second").unwrap();
        let path = dir.join("run.live");
        let _held = LiveFile::hold(&path).unwrap();
        let second = LiveFile::hold(&path);
        assert_eq!(second.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    // Only one claimant wins a dead run: while a claim lives, a live run and a second claimant both find the lock taken.
    #[test]
    fn one_claim_wins_a_dead_sidecar_and_a_live_one_is_not_claimable() {
        let dir = run_folder("scratch_platform", "live-claim").unwrap();
        let path = dir.join("run.live");
        let held = LiveFile::hold(&path).unwrap();
        assert!(claim_dead(&path).unwrap().is_none(), "a live run was claimed");
        drop(held);
        let claim = claim_dead(&path).unwrap().expect("a dead run's sidecar is claimable");
        assert!(claim_dead(&path).unwrap().is_none(), "a second claimant won the same run");
        assert_eq!(liveness(&path), Liveness::Live, "a claimed sidecar reads as held");
        drop(claim);
        assert!(claim_dead(&path).unwrap().is_some(), "the claim is released with its guard");
    }

    // The sidecar is shared for reading and writing but not deleting (`open_sidecar`), so a held sidecar cannot be removed
    // until its hold is dropped. Windows only: elsewhere the unlink succeeds with the lock held.
    #[cfg(windows)]
    #[test]
    fn a_held_sidecar_is_shared_for_read_and_write_but_cannot_be_deleted() {
        let dir = run_folder("scratch_platform", "live-delete").unwrap();
        let path = dir.join("run.live");
        let held = LiveFile::hold(&path).unwrap();
        let writer = OpenOptions::new().read(true).write(true).open(&path);
        assert!(writer.is_ok(), "the held sidecar is not shared for writing: {writer:?}");
        let reader = OpenOptions::new().read(true).open(&path);
        assert!(reader.is_ok(), "the held sidecar is not shared for reading: {reader:?}");
        drop((writer, reader));
        assert!(std::fs::remove_file(&path).is_err(), "a held sidecar was deleted");
        assert!(path.exists(), "the refused delete left the sidecar in place");
        drop(held);
        std::fs::remove_file(&path).unwrap();
        assert!(!path.exists(), "a released sidecar is deleted");
    }

    #[test]
    fn a_claim_on_a_missing_sidecar_is_an_error() {
        let dir = run_folder("scratch_platform", "live-missing").unwrap();
        assert!(claim_dead(&dir.join("never.live")).is_err());
    }

    // The oracle as a second handle sees it: while the hold lives, a second handle's try_lock fails and the verdict is Live;
    // a missing sidecar is Unknown; once the hold drops, the lock is free and the verdict is Dead.
    #[test]
    fn a_second_handle_is_refused_the_lock_of_a_held_sidecar() {
        let dir = run_folder("scratch_platform", "live-oracle").unwrap();
        let path = dir.join("run.live");
        assert_eq!(liveness(&dir.join("never.live")), Liveness::Unknown);
        let held = LiveFile::hold(&path).unwrap();
        let other = OpenOptions::new().read(true).open(&path).unwrap();
        assert!(matches!(other.try_lock(), Err(TryLockError::WouldBlock)), "a held sidecar gave a second lock");
        assert_eq!(liveness(&path), Liveness::Live);
        drop(held);
        assert_eq!(liveness(&path), Liveness::Dead);
        other.try_lock().unwrap();
        other.unlock().unwrap();
    }

    /// The child of [`a_sidecar_held_by_a_child_is_live_until_the_child_is_killed`]: with `PLATFORM_CHILD_LIVE` naming a
    /// sidecar, it holds that sidecar, says so, and waits to be killed. Without the variable it returns, so the normal run
    /// does nothing here.
    #[test]
    fn child_holds_a_sidecar() {
        let Some(path) = std::env::var_os("PLATFORM_CHILD_LIVE") else { return };
        let _held = LiveFile::hold(Path::new(&path)).unwrap();
        println!("ready");
        std::thread::sleep(Duration::from_secs(60));
    }

    // A process that is killed while holding its sidecar reads as dead: the OS releases the lock with the process.
    #[test]
    fn a_sidecar_held_by_a_child_is_live_until_the_child_is_killed() {
        let dir = run_folder("scratch_platform", "live-child").unwrap();
        let path = dir.join("run.live");
        let mut child = ChildGuard::start("live::tests::child_holds_a_sidecar", "PLATFORM_CHILD_LIVE", &path);
        assert_eq!(liveness(&path), Liveness::Live, "a running child holds its sidecar");
        child.kill().unwrap();
        assert_eq!(liveness(&path), Liveness::Dead, "a killed child's sidecar is released");
        assert!(claim_dead(&path).unwrap().is_some(), "the dead run is claimable");
    }
}
