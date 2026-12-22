//! The write-lock holders: for each database file this process holds the write lock of, the text that says who holds it
//! (its pulse and the time the hold began). The catalog sets an entry when a write transaction begins and clears it when
//! the transaction ends; the watchdog reads every entry into each snapshot and each stall verdict.
//!
//! The registry lives here, not in `pg-log`, because the catalog emits through this crate and must not depend on the
//! subscriber. Nothing here writes a record.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The holders by database file name.
static HOLDERS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// Records who holds the write lock of the database `db` now (`Some`), or that nobody does (`None`).
pub fn set_write_lock_holder(db: &str, holder: Option<String>) {
    let mut holders = lock(&HOLDERS);
    match holder {
        Some(holder) => {
            // Replaces an existing entry as `insert` does; `extend` returns `()`.
            holders.extend([(db.to_string(), holder)]);
        }
        None => {
            // A handful of databases are held at once, so the scan is cheap; `retain` returns `()`.
            holders.retain(|name, _| name.as_str() != db);
        }
    }
}

/// Every held database's holder, by database name, in name order.
pub fn write_lock_holders() -> Vec<(String, String)> {
    lock(&HOLDERS).iter().map(|(db, holder)| (db.clone(), holder.clone())).collect()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_holder_is_listed_until_it_is_released() {
        set_write_lock_holder("holder-test-db", Some("pass.scan".to_string()));
        assert!(write_lock_holders().iter().any(|(db, h)| db == "holder-test-db" && h == "pass.scan"));
        set_write_lock_holder("holder-test-db", None);
        assert!(!write_lock_holders().iter().any(|(db, _)| db == "holder-test-db"));
    }
}
