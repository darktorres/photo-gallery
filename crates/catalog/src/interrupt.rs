//! A long statement that a stop ends while it runs. A leaf module: the index builds (`deferred_ddl`), the rebuild and the
//! compaction (`lifecycle`) run theirs through it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rusqlite::Connection;

use crate::error::Result;

/// How often a statement that runs looks at its stop: the longest a stop waits for the statement to be interrupted, against
/// one of minutes.
const STOP_POLL: Duration = Duration::from_millis(20);

/// Runs `work`, a statement or a few on `conn`, interrupted (`sqlite3_interrupt`, so `work` fails with
/// [`Error::Interrupted`](crate::error::Error::Interrupted)) once `stop` says to stop. A watcher thread asks `stop` every
/// [`STOP_POLL`] until `work` ends, and is joined before this returns, so its interrupt can reach no later statement: one
/// that comes after the statement ended finds none running, and SQLite clears it as the next one starts. For the same
/// reason it interrupts again at each look while `work` goes on: an interrupt that fell between two of its statements did
/// nothing.
///
/// Not every part of a statement can be interrupted: SQLite looks at the flag in its virtual machine and in its sorts, so a
/// checkpoint, and the second half of a `VACUUM` (the copy back into the file), run to their end. The connection's own
/// progress handler (its cancel flag, the statement ticks) is left as it is; it could not do this, since SQLite does not
/// call it in a bare `count(*)`.
///
/// Without a thread for the watcher, `work` runs to its end.
pub(crate) fn interruptible<T>(
    conn: &Connection,
    stop: &(dyn Fn() -> bool + Sync),
    work: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let interrupt = conn.get_interrupt_handle();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let watcher = std::thread::Builder::new().name("sql-stop".to_string()).spawn_scoped(scope, || {
            while !done.load(Ordering::SeqCst) {
                if stop() {
                    interrupt.interrupt();
                }
                std::thread::park_timeout(STOP_POLL);
            }
        });
        let watcher = match watcher {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                tracing::warn!(%error, "no thread to watch for a stop: the statement runs to its end");
                None
            }
        };
        // Set however `work` ends: the scope joins the watcher, which would otherwise wait on a panic of `work` for good.
        let ended = Ended { done: &done, watcher: watcher.as_ref().map(|w| w.thread().clone()) };
        let ran = work();
        drop(ended);
        if let Some(watcher) = watcher {
            // A watcher that panicked (its `stop` did) interrupted nothing more: the statement's own result stands.
            if watcher.join().is_err() {
                tracing::warn!(
                    "the thread that watched for a stop panicked: a stop may not have reached the statement"
                );
            }
        }
        ran
    })
}

/// Tells the watcher that the work has ended, when it is dropped.
struct Ended<'a> {
    done: &'a AtomicBool,
    watcher: Option<std::thread::Thread>,
}

impl Drop for Ended<'_> {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
        if let Some(watcher) = &self.watcher {
            watcher.unpark();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::error::Error;

    /// A statement that would count for hours.
    const LONG: &str = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000000000000)
         SELECT count(*) FROM n";

    /// A stop raised while a statement runs ends it as interrupted, and the connection goes on with its next statement.
    #[test]
    fn a_stop_ends_the_statement_that_runs_and_no_later_one() {
        let conn = Connection::open_in_memory().unwrap();
        let began = Instant::now();
        let stop = || began.elapsed() > Duration::from_millis(50);
        let long = interruptible(&conn, &stop, || Ok(conn.query_row(LONG, [], |r| r.get::<_, i64>(0))?));
        assert!(matches!(long, Err(Error::Interrupted)), "{long:?}");
        assert_eq!(conn.query_row("SELECT 7", [], |r| r.get::<_, i64>(0)).unwrap(), 7);
    }

    /// Work that ends by itself gives its result, whatever `stop` would have said later.
    #[test]
    fn work_that_is_not_stopped_gives_its_result() {
        let conn = Connection::open_in_memory().unwrap();
        let two = interruptible(&conn, &|| false, || Ok(conn.query_row("SELECT 2", [], |r| r.get::<_, i64>(0))?));
        assert_eq!(two.unwrap(), 2);
    }
}
