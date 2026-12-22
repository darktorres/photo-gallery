//! The page cache of the catalogs' write connections, as the gauge `catalog.cache_used`: the sum, over the open catalogs, of
//! the cache each connection held when its last write commit began. The reading is taken on the connection's own thread,
//! between statements (`pg_dbfile::cache_used`), so the gauge never waits on a statement. It is as of that commit: a
//! connection that only reads moves it at its next write.
//!
//! Only a [`crate::core::Catalog`]'s connection is tallied: it registers when the catalog is made and leaves when the catalog is dropped.
//! A connection no catalog owns (one being rebuilt, a reader) is never registered, so it is never sampled and leaves nothing.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::Connection;

/// The last reading of each registered connection, by its handle.
static CONNECTIONS: Mutex<BTreeMap<usize, u64>> = Mutex::new(BTreeMap::new());
/// The sum of the readings, kept beside the map for the gauge's read.
static TOTAL: AtomicU64 = AtomicU64::new(0);

/// A connection's registration, held by its [`crate::core::Catalog`]: the entry is removed when this is dropped. Declared before the
/// connection, so the entry is gone before the connection closes and its handle can be reused.
#[derive(Debug)]
pub(crate) struct CacheTally {
    key: usize,
}

impl CacheTally {
    /// Registers `conn`, its entry starting at no cache.
    pub(crate) fn new(conn: &Connection) -> CacheTally {
        let key = pg_dbfile::connection_id(conn);
        // The entry of a handle is removed before the handle can be reused (`Drop`), so the key is new here.
        if lock(&CONNECTIONS).insert(key, 0).is_some() {
            tracing::warn!(key, "catalog: a connection was registered for its cache twice");
        }
        CacheTally { key }
    }
}

impl Drop for CacheTally {
    fn drop(&mut self) {
        let mut map = lock(&CONNECTIONS);
        // Nothing can drop the entry but this registration, so it is there. Drop cannot return an error: a missing entry
        // is logged.
        if map.remove(&self.key).is_none() {
            tracing::warn!(key = self.key, "catalog: a connection's cache tally was not registered");
        }
        store_total(&map);
    }
}

/// Takes the reading of `conn`, called as its write transaction's commit begins (the connection is idle on its thread
/// then). A connection that isn't registered is left alone; a reading that fails keeps the previous one.
pub(crate) fn sample(conn: &Connection) {
    let key = pg_dbfile::connection_id(conn);
    let bytes = match pg_dbfile::cache_used(conn) {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::trace!(%error, "catalog: a connection's cache reading failed");
            return;
        }
    };
    let mut map = lock(&CONNECTIONS);
    if let Some(reading) = map.get_mut(&key) {
        *reading = bytes;
        store_total(&map);
    }
}

/// Registers the gauge `catalog.cache_used` (idempotent, as every gauge is).
pub(crate) fn register_gauge() {
    pg_span::gauge("catalog.cache_used", || TOTAL.load(Ordering::Relaxed));
}

fn store_total(map: &BTreeMap<usize, u64>) {
    TOTAL.store(map.values().fold(0, |total, bytes| total.saturating_add(*bytes)), Ordering::Relaxed);
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reading of `conn`'s entry, if it is registered.
    fn reading(conn: &Connection) -> Option<u64> {
        lock(&CONNECTIONS).get(&pg_dbfile::connection_id(conn)).copied()
    }

    /// A registered connection is sampled at its commit and leaves the registry when its tally is dropped.
    #[test]
    fn a_registered_connection_is_sampled_and_leaves_on_drop() {
        let conn = Connection::open_in_memory().unwrap();
        let tally = CacheTally::new(&conn);
        assert_eq!(reading(&conn), Some(0), "a new registration starts at no cache");
        conn.execute_batch(
            "CREATE TABLE t(v TEXT);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
             INSERT INTO t SELECT printf('%0200d', i) FROM n;",
        )
        .unwrap();
        sample(&conn);
        assert!(reading(&conn).is_some_and(|bytes| bytes > 0), "a written connection holds cache");
        drop(tally);
        assert_eq!(reading(&conn), None, "a dropped catalog leaves the registry");
    }

    /// An open catalog is tallied from its prepare until it is dropped, and a write's commit moves its reading.
    #[test]
    fn a_catalog_is_tallied_from_its_prepare_until_it_is_dropped() {
        let dir = pg_testkit::run_folder("scratch_catalog", "cache-tally").unwrap();
        let path = dir.join("catalog.sqlite");
        let catalog =
            crate::core::Catalog::prepare(&path, crate::test_support::versions(), pg_platform::native::PATH_RULES)
                .unwrap();
        let key = pg_dbfile::connection_id(&catalog.conn);
        assert!(lock(&CONNECTIONS).contains_key(&key), "a prepared catalog is registered");
        crate::transaction::write_transaction(&catalog.conn).unwrap().commit().unwrap();
        assert!(reading(&catalog.conn).is_some_and(|bytes| bytes > 0), "a commit samples the catalog's cache");
        drop(catalog);
        assert!(!lock(&CONNECTIONS).contains_key(&key), "a dropped catalog leaves the registry");
    }

    /// A connection no catalog registered is never tallied, however often it is sampled.
    #[test]
    fn an_unregistered_connection_is_never_tallied() {
        let conn = Connection::open_in_memory().unwrap();
        sample(&conn);
        assert_eq!(reading(&conn), None);
    }
}
