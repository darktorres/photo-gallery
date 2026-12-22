//! Gauges: named numbers the watchdog reads on each snapshot (a database's size, the allocator's use). A gauge is a
//! function the owner registers once; the subscriber calls it outside the registry's lock, so a gauge may take its own
//! locks, but it must not emit a record.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A gauge's reader, shared so the registry's lock is not held while it runs.
type Reader = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The registered gauges, by name.
static GAUGES: Mutex<BTreeMap<&'static str, Reader>> = Mutex::new(BTreeMap::new());

/// Registers the gauge `name`, read by `read`. Idempotent: the first registration of a name stays, so a runner that
/// starts twice registers once.
pub fn gauge(name: &'static str, read: impl Fn() -> u64 + Send + Sync + 'static) {
    let mut gauges = lock(&GAUGES);
    if !gauges.contains_key(name) {
        // Stored as `insert` would store it, since the name is absent; `extend` returns `()`.
        let reader: Reader = Arc::new(read);
        gauges.extend([(name, reader)]);
    }
}

/// Every gauge's value now, by name. The readers run after the registry's lock is released.
pub fn read_all() -> Vec<(&'static str, u64)> {
    readers().into_iter().map(|(name, read)| (name, read())).collect()
}

/// The registered readers, copied out under the registry's lock: the lock is released when this returns, so a reader
/// runs without it (a gauge may take its own locks).
fn readers() -> Vec<(&'static str, Reader)> {
    lock(&GAUGES).iter().map(|(n, r)| (*n, Arc::clone(r))).collect()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_registration_of_a_name_stays() {
        gauge("test.gauge.once", || 7);
        gauge("test.gauge.once", || 9);
        let value = read_all().into_iter().find(|(n, _)| *n == "test.gauge.once").map(|(_, v)| v);
        assert_eq!(value, Some(7));
    }
}
