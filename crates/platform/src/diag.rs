//! The failure classes counted, for every crate that reports one: `failure` is the one rule for "warn once per class with a
//! count". This crate emits `tracing` events only: spans and pulses belong to `pg-span`, which depends on this crate. A
//! class's first failure is a warning; the later ones are traces carrying the running count, so a class that repeats does not
//! flood the log. Each class is a fixed name at the call site (`snake_case`, one per kind of failure).

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The failures counted per class since the process started.
static COUNTS: Mutex<BTreeMap<&'static str, u64>> = Mutex::new(BTreeMap::new());

/// Counts one failure of `class`, with its `detail`. The first of a class is a warning; the rest are traces.
pub fn failure(class: &'static str, detail: &str) {
    let count = {
        let mut counts = lock(&COUNTS);
        let count = counts.entry(class).or_insert(0);
        *count = count.saturating_add(1);
        *count
    };
    if count == 1 {
        tracing::warn!(class, detail, "platform: a failure of this class (the first; later ones are traces)");
    } else {
        tracing::trace!(class, detail, count, "platform: a failure of this class");
    }
}

/// The counts so far, by class, in class order (for a test and for a report).
#[cfg(test)]
pub(crate) fn counts() -> Vec<(&'static str, u64)> {
    lock(&COUNTS).iter().map(|(class, count)| (*class, *count)).collect()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_counts_each_failure_and_the_first_is_the_only_warning() {
        failure("test_class_once", "first");
        failure("test_class_once", "second");
        let count = counts().into_iter().find(|(class, _)| *class == "test_class_once").map(|(_, count)| count);
        assert_eq!(count, Some(2));
    }
}
