//! A process-wide sum that many threads move: the scan's gauges (`scan.pool_pending`, `scan.frames_ram`,
//! `scan.seen_rows`, ...), each a walk's or a pool's share, added and taken back as it changes.
//!
//! Each thread that moves a gauge keeps a slot of its own, which only that thread writes: a change is a load and a store
//! on the thread's counter, with no read-modify-write shared between threads. A reader adds the slots up. The arithmetic
//! wraps: each share adds and takes back the same amounts, so the true sum is never negative, and the wrapped slots add
//! up to it exactly. A thread's slot leaves the registry when the thread ends, its value folded into the ended sum, so
//! the registry holds one slot per live thread that has moved the gauge.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A process-wide sum, held as one slot per thread that moved it (see the module docs).
pub(crate) struct Gauge {
    registry: Mutex<Registry>,
}

/// A gauge's slots: the live threads' slots, and the sum of the ended threads' slots.
struct Registry {
    /// One slot per live thread that has moved the gauge.
    slots: Vec<Arc<AtomicU64>>,
    /// The slots of the threads that ended, summed (wrapping).
    ended: u64,
}

/// This thread's slot of one gauge. It is dropped when the thread's thread-local is, when the thread ends, and then its
/// value leaves the gauge's registry for the ended sum.
struct Mine {
    gauge: &'static Gauge,
    slot: Arc<AtomicU64>,
}

thread_local! {
    /// This thread's slots, one for each gauge it has moved.
    static MINE: RefCell<Vec<Mine>> = const { RefCell::new(Vec::new()) };
}

impl Gauge {
    /// A gauge at zero.
    pub(crate) const fn new() -> Gauge {
        Gauge { registry: Mutex::new(Registry { slots: Vec::new(), ended: 0 }) }
    }

    /// Adds `n` (wrapping) to the gauge, on this thread's slot.
    pub(crate) fn add(&'static self, n: u64) {
        let added = MINE.try_with(|mine| {
            let mut mine = mine.borrow_mut();
            match mine.iter().find(|own| std::ptr::eq(own.gauge, self)) {
                Some(own) => own.slot.store(own.slot.load(Ordering::Relaxed).wrapping_add(n), Ordering::Relaxed),
                None => {
                    let slot = Arc::new(AtomicU64::new(n));
                    self.lock().slots.push(Arc::clone(&slot));
                    mine.push(Mine { gauge: self, slot });
                }
            }
        });
        // This thread's slots are already gone (it is ending): the change goes to the ended sum, under the lock.
        if added.is_err() {
            let mut registry = self.lock();
            registry.ended = registry.ended.wrapping_add(n);
        }
    }

    /// Takes `n` (wrapping) from the gauge, on this thread's slot.
    pub(crate) fn sub(&'static self, n: u64) {
        self.add(n.wrapping_neg());
    }

    /// Moves this owner's share of the gauge from `was` to `now`, on this thread's slot.
    pub(crate) fn change(&'static self, was: u64, now: u64) {
        self.add(now.wrapping_sub(was));
    }

    /// The gauge's sum: the ended threads' sum and every live thread's slot, added up.
    pub(crate) fn get(&self) -> u64 {
        let registry = self.lock();
        registry.slots.iter().fold(registry.ended, |sum, slot| sum.wrapping_add(slot.load(Ordering::Relaxed)))
    }

    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the slot of an ended thread out of the registry, its value folded into the ended sum.
    fn retire(&self, slot: &Arc<AtomicU64>) {
        let mut registry = self.lock();
        if let Some(at) = registry.slots.iter().position(|live| Arc::ptr_eq(live, slot)) {
            let gone = registry.slots.swap_remove(at);
            registry.ended = registry.ended.wrapping_add(gone.load(Ordering::Relaxed));
        }
    }
}

impl Drop for Mine {
    fn drop(&mut self) {
        self.gauge.retire(&self.slot);
    }
}

#[cfg(test)]
mod tests {
    use super::Gauge;

    /// Threads add their shares and take some back; their sum is read whole after they end, and a share changed on this
    /// thread moves it too.
    #[test]
    fn the_threads_shares_add_up_after_they_end() {
        static SUM: Gauge = Gauge::new();
        let handles: Vec<_> = (1..=4u64)
            .map(|n| {
                std::thread::spawn(move || {
                    SUM.add(n);
                    SUM.sub(1);
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("a thread moves the gauge without panicking");
        }
        assert_eq!(SUM.get(), 10 - 4);
        SUM.change(6, 2);
        assert_eq!(SUM.get(), 2);
        SUM.change(2, 0);
        assert_eq!(SUM.get(), 0);
    }
}
