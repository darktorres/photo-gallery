//! A connection's setting held at another value while some work runs ([`HeldSetting`]): the sync level of a durable
//! commit, the busy timeout of a checkpoint that must not wait long, the helper threads of an index build. A leaf, below
//! every module that writes.

use std::time::Duration;

use rusqlite::Connection;

/// SQLite's number for `synchronous = FULL` (`OFF` 0, `NORMAL` 1, `FULL` 2, `EXTRA` 3).
const FULL: i64 = 2;

/// A setting of a connection held at a value of its own. Dropped, it gives the connection back the value it had, on every
/// way out of the work: the end, an error, a panic.
#[must_use = "the setting is held only while this is kept"]
pub(crate) struct HeldSetting<'c> {
    conn: &'c Connection,
    /// The pragma that reads and sets it, as a number.
    pragma: &'static str,
    /// What the connection had. None when that was the wanted value: nothing was set, and nothing is given back.
    before: Option<i64>,
}

impl<'c> HeldSetting<'c> {
    /// Holds `conn` at `synchronous = FULL` at least, so that a commit is on the disk when it returns.
    pub(crate) fn synced(conn: &'c Connection) -> rusqlite::Result<HeldSetting<'c>> {
        HeldSetting::set(conn, "synchronous", |had| had.max(FULL))
    }

    /// Holds `conn`'s busy timeout at `limit` at most: a connection set to wait less is not made to wait longer.
    pub(crate) fn busy_at_most(conn: &'c Connection, limit: Duration) -> rusqlite::Result<HeldSetting<'c>> {
        let limit = i64::try_from(limit.as_millis()).unwrap_or(i64::MAX);
        HeldSetting::set(conn, "busy_timeout", |had| had.min(limit))
    }

    /// Lets the sorts of `conn`'s statements use `threads` helper threads.
    pub(crate) fn sort_threads(conn: &'c Connection, threads: i64) -> rusqlite::Result<HeldSetting<'c>> {
        HeldSetting::set(conn, "threads", |_| threads)
    }

    /// Reads the setting `pragma` and sets it to what `wanted` makes of it.
    fn set(
        conn: &'c Connection,
        pragma: &'static str,
        wanted: impl FnOnce(i64) -> i64,
    ) -> rusqlite::Result<HeldSetting<'c>> {
        let had: i64 = conn.pragma_query_value(None, pragma, |r| r.get(0))?;
        let wanted = wanted(had);
        if wanted == had {
            return Ok(HeldSetting { conn, pragma, before: None });
        }
        conn.pragma_update(None, pragma, wanted)?;
        Ok(HeldSetting { conn, pragma, before: Some(had) })
    }
}

impl Drop for HeldSetting<'_> {
    fn drop(&mut self) {
        let Some(before) = self.before else { return };
        // A drop can't return an error. The connection works with either value, only slower or less patiently, so a failed
        // restore is logged and nothing else follows from it.
        if let Err(error) = self.conn.pragma_update(None, self.pragma, before) {
            tracing::warn!(setting = self.pragma, before, %error, "a connection's setting was not put back");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(conn: &Connection, pragma: &str) -> i64 {
        conn.pragma_query_value(None, pragma, |r| r.get(0)).unwrap()
    }

    /// Each setting is given back as the connection had it, not as a constant says, and only for as long as it is held.
    #[test]
    fn a_setting_is_held_and_then_as_it_was() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA synchronous = OFF; PRAGMA busy_timeout = 1234; PRAGMA threads = 2;").unwrap();
        {
            let _synced = HeldSetting::synced(&conn).unwrap();
            let _busy = HeldSetting::busy_at_most(&conn, Duration::from_millis(50)).unwrap();
            let _threads = HeldSetting::sort_threads(&conn, 4).unwrap();
            let held = ["synchronous", "busy_timeout", "threads"].map(|pragma| read(&conn, pragma));
            assert_eq!(held, [FULL, 50, 4]);
        }
        assert_eq!(["synchronous", "busy_timeout", "threads"].map(|pragma| read(&conn, pragma)), [0, 1234, 2]);
    }

    /// A connection that waits less, or syncs more, than the work asks for is left as it is.
    #[test]
    fn a_stricter_setting_is_kept() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA synchronous = EXTRA; PRAGMA busy_timeout = 0;").unwrap();
        {
            let _synced = HeldSetting::synced(&conn).unwrap();
            let _busy = HeldSetting::busy_at_most(&conn, Duration::from_millis(50)).unwrap();
            assert_eq!(["synchronous", "busy_timeout"].map(|pragma| read(&conn, pragma)), [3, 0]);
        }
        assert_eq!(["synchronous", "busy_timeout"].map(|pragma| read(&conn, pragma)), [3, 0]);
    }

    /// Work that panics gives the setting back too.
    #[test]
    fn a_panic_gives_the_setting_back() {
        let conn = Connection::open_in_memory().unwrap();
        let before = read(&conn, "threads");
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _threads = HeldSetting::sort_threads(&conn, before + 3).unwrap();
            assert_eq!(read(&conn, "threads"), before + 3);
            std::panic::resume_unwind(Box::new("the work fails"));
        }));
        assert!(ended.is_err());
        assert_eq!(read(&conn, "threads"), before);
    }
}
