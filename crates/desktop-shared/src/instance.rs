//! One window per catalog (STARTUP_PLAN, 4.5). The run that has a catalog open in a window holds a lock on a file in the
//! catalog's folder ([`LOCK_FILE`]) until its process ends, and answers at a local name made from that folder
//! (cpp/instance.cpp) while its window is open. A second run finds the lock held: when the first answers, it shows its
//! window, and the second ends ([`show_other`]); when it doesn't, it is closing (or not listening yet), so the second waits for
//! the lock and asks again meanwhile ([`wait`]).
//!
//! The lock says who has the catalog; the name only reaches them. The lock ends with its process, however it ended. The
//! command-line driver is no window and takes no part, and neither does a screenshot run.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cxx_qt_lib::QString;

use crate::bridges::instance_bridge::ffi;

/// The locked file, in the catalog's folder. It stays when the lock is let go.
const LOCK_FILE: &str = "window.lock";

/// How often a run that waits tries the lock, and how often it asks the one that has it.
const LOCK_EVERY: Duration = Duration::from_millis(50);
const ASK_EVERY: Duration = Duration::from_millis(500);

/// How long the one that has the lock has to answer, in milliseconds: its window's thread answers, which may be busy.
const ANSWER_MS: i32 = 1000;

/// What this run holds: the locked file, and the name it answers at. Until the process ends.
static HELD: Mutex<Option<(File, String)>> = Mutex::new(None);

fn held() -> MutexGuard<'static, Option<(File, String)>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this run may open the catalog in a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Claim {
    /// It may: it has the lock, or the folder takes none.
    Held,
    /// Another run has the lock.
    Busy,
}

/// How a wait for another run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waited {
    /// This run may open the catalog now.
    Held,
    /// The other run showed its window: this one has nothing to do.
    Shown,
    /// The wait was given up.
    Stopped,
}

/// Claims the catalog folder `dir` for this run's window, without waiting. A folder that isn't there, or takes no file, is
/// not refused here: the open says what is wrong with it, better than a lock can.
///
/// The folder's drive can be slow to answer, so this is not called on the GUI thread, and what is held is not locked
/// meanwhile: the GUI thread looks at it ([`serve`]). One claim is made at a time (the opening's).
pub fn claim(dir: &Path) -> Claim {
    if held().is_some() {
        return Claim::Held;
    }
    let file = match OpenOptions::new().create(true).write(true).truncate(false).open(dir.join(LOCK_FILE)) {
        Ok(file) => file,
        Err(e) => {
            tracing::debug!(error = %e, "the catalog's folder takes no window lock");
            return Claim::Held;
        }
    };
    match file.try_lock() {
        Ok(()) => {
            let name = name_of(dir);
            *held() = Some((file, name));
            Claim::Held
        }
        Err(TryLockError::WouldBlock) => Claim::Busy,
        Err(TryLockError::Error(e)) => {
            tracing::warn!(error = %e, "the catalog's window lock can't be taken; a second window is not found");
            Claim::Held
        }
    }
}

/// The local name the run that has the folder `dir` answers at: the same for every way to write the folder's path.
fn name_of(dir: &Path) -> String {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    format!("pg-gallery-{:016x}", pg_platform::drive::stable_hash(dir.as_os_str().as_encoded_bytes()))
}

/// Answers at this run's name from now on, if it has the lock and doesn't already. On the GUI thread, which answers.
pub fn serve() {
    if let Some((_, name)) = held().as_ref()
        && !ffi::instance_listen(&QString::from(name))
    {
        tracing::warn!("this window can't be reached by a second start of the app");
    }
}

/// Stops answering: the window is closing, so a second run waits for the lock instead of showing it. On the GUI thread.
pub fn close() {
    ffi::instance_close();
}

/// Asks the run that has the folder `dir` to show its window. `false` when it doesn't answer. Needs the Qt application.
fn show_other(dir: &Path) -> bool {
    ffi::instance_show_other(&QString::from(&name_of(dir)), ANSWER_MS)
}

/// Claims the catalog folder `dir`, waiting while another run has it: until it lets go, or shows its window after all, or
/// `stopped` says to give up. `waiting` is called once, when there is a wait, and before the other run is asked anything;
/// `unanswered` each time it was asked and didn't answer.
pub fn wait(dir: &Path, stopped: impl Fn() -> bool, waiting: impl FnOnce(), unanswered: impl Fn()) -> Waited {
    let ask = || {
        let shown = show_other(dir);
        if !shown {
            unanswered();
        }
        shown
    };
    wait_with(|| claim(dir), ask, stopped, waiting)
}

fn wait_with(
    claim: impl Fn() -> Claim,
    show_other: impl Fn() -> bool,
    stopped: impl Fn() -> bool,
    waiting: impl FnOnce(),
) -> Waited {
    if claim() == Claim::Held {
        return Waited::Held;
    }
    waiting();
    let mut asked: Option<Instant> = None;
    loop {
        if stopped() {
            return Waited::Stopped;
        }
        if asked.is_none_or(|at| at.elapsed() >= ASK_EVERY) {
            if show_other() {
                return Waited::Shown;
            }
            asked = Some(Instant::now());
        }
        if claim() == Claim::Held {
            return Waited::Held;
        }
        std::thread::sleep(LOCK_EVERY);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// A folder whose lock another handle has is busy, and is this run's once it is let go. Held, it stays held: a second
    /// open of the same run (after a failed one) claims it again.
    #[test]
    fn a_folder_is_one_runs_at_a_time() {
        let dir = pg_testkit::run_folder("scratch_desktop", "instance").unwrap();
        assert_eq!(claim(&dir.join("not-there")), Claim::Held, "the open says that the folder is missing");
        let other = File::create(dir.join(LOCK_FILE)).unwrap();
        other.lock().unwrap();
        assert_eq!(claim(&dir), Claim::Busy);
        drop(other);
        assert_eq!(claim(&dir), Claim::Held);
        assert_eq!(claim(&dir), Claim::Held);
        *held() = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folders_name_is_the_same_however_its_path_is_written() {
        let dir = pg_testkit::run_folder("scratch_desktop", "instance-name").unwrap();
        let sub = dir.join("catalog");
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(name_of(&sub), name_of(&sub.join("..").join("catalog")));
        assert_ne!(name_of(&sub), name_of(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wait_ends_by_the_lock_the_other_window_or_the_stop() {
        let waits = Cell::new(0);
        let waiting = || waits.set(waits.get() + 1);
        assert_eq!(wait_with(|| Claim::Held, || panic!("not asked"), || false, waiting), Waited::Held);
        assert_eq!(waits.get(), 0, "there was no wait");

        let tries = Cell::new(0);
        let freed = || {
            tries.set(tries.get() + 1);
            if tries.get() > 3 { Claim::Held } else { Claim::Busy }
        };
        assert_eq!(wait_with(freed, || false, || false, waiting), Waited::Held);
        assert_eq!(wait_with(|| Claim::Busy, || true, || false, waiting), Waited::Shown);
        assert_eq!(wait_with(|| Claim::Busy, || false, || true, waiting), Waited::Stopped);
        assert_eq!(waits.get(), 3, "each wait is told once");
    }
}
