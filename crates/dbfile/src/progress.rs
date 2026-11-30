//! The progress handler every connection to a database file installs: the cancel check, and the statement ticks that show a
//! long statement moving.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::Connection;

/// The virtual-machine steps between two calls of the handler: the granularity of the cancel check (microseconds of work).
const STEPS_PER_CALL: i32 = 1000;

/// Every this-many calls of the handler moves the thread's SQL counter (`pg_span::sql_tick`): 100 000 steps.
const CALLS_PER_TICK: u32 = 100;

/// Installs the progress handler on `conn`, which replaces any handler it had (SQLite allows one per connection). The
/// handler runs every 1000 virtual-machine steps. On every 100th call it ticks the calling thread's SQL counter, so a long
/// statement shows that it moves (the watchdog's `busy-in-sql` verdict reads it). When `cancel` is given and set, the
/// handler stops the statement, which then fails as interrupted.
pub fn install_progress(conn: &mut Connection, cancel: Option<Arc<AtomicBool>>) -> rusqlite::Result<()> {
    let mut calls: u32 = 0;
    conn.progress_handler(
        STEPS_PER_CALL,
        Some(move || {
            calls = calls.wrapping_add(1);
            if calls.is_multiple_of(CALLS_PER_TICK) {
                pg_span::sql_tick();
            }
            cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long statement is stopped while the cancel flag is set, and runs to its end once the flag is cleared.
    #[test]
    fn cancel_stops_a_long_statement_until_it_is_cleared() {
        let mut conn = Connection::open_in_memory().unwrap();
        let cancel = Arc::new(AtomicBool::new(true));
        install_progress(&mut conn, Some(cancel.clone())).unwrap();
        let long =
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 100000) SELECT count(*) FROM c";
        assert!(conn.query_row(long, [], |r| r.get::<_, i64>(0)).is_err());
        cancel.store(false, Ordering::SeqCst);
        assert_eq!(conn.query_row(long, [], |r| r.get::<_, i64>(0)).unwrap(), 100_000);
    }
}
