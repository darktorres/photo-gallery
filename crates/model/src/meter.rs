//! The numbers many threads move and a report reads: a count that only grows ([`Counter`]), the highest value seen
//! ([`Peak`]), and a sum whose parts have owners ([`Gauge`], moved through a [`Share`]).
//!
//! Each is one atomic with only the operations that fit it, and none of them returns the value it replaced: a caller that
//! needs that value, or that orders its work by it (a ticket, a generation), keeps an atomic of its own. The ordering is
//! relaxed: these are meters, and nothing is published through them. A number that must agree with other state belongs
//! under that state's lock, not here.

use core::cell::Cell;
use core::sync::atomic::{AtomicU64, Ordering};

/// Replaces the value of `cell` with what `to` makes of it, in one step seen by every thread.
fn change(cell: &AtomicU64, to: impl Fn(u64) -> u64) {
    let mut now = cell.load(Ordering::Relaxed);
    while let Err(seen) = cell.compare_exchange_weak(now, to(now), Ordering::Relaxed, Ordering::Relaxed) {
        now = seen;
    }
}

/// A count that only grows. It stops at the maximum instead of starting over.
#[derive(Debug, Default)]
pub struct Counter(AtomicU64);

impl Counter {
    /// A counter at zero.
    pub const fn new() -> Counter {
        Counter(AtomicU64::new(0))
    }

    /// Adds `n`.
    pub fn add(&self, n: u64) {
        if n > 0 {
            change(&self.0, |now| now.saturating_add(n));
        }
    }

    /// The count.
    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// The highest value seen, since the start or since the last [`Peak::take`].
#[derive(Debug, Default)]
pub struct Peak(AtomicU64);

impl Peak {
    /// A peak at zero.
    pub const fn new() -> Peak {
        Peak(AtomicU64::new(0))
    }

    /// Raises the peak to `n`, when `n` is higher.
    pub fn raise(&self, n: u64) {
        if n > self.get() {
            change(&self.0, |now| now.max(n));
        }
    }

    /// The peak.
    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }

    /// The peak, which starts over from zero. A value raised meanwhile is in this reading or in the next.
    pub fn take(&self) -> u64 {
        self.0.swap(0, Ordering::Relaxed)
    }
}

/// A sum whose parts have owners. It moves only through the [`Share`]s it hands out, so it is always the sum of what they
/// hold, and a share that is dropped (its owner ended, failed or panicked) has given its part back.
#[derive(Debug, Default)]
pub struct Gauge(AtomicU64);

impl Gauge {
    /// A gauge at zero.
    pub const fn new() -> Gauge {
        Gauge(AtomicU64::new(0))
    }

    /// The sum of the shares.
    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }

    /// A share that holds `n`.
    pub fn share(&self, n: u64) -> Share<'_> {
        let share = Share { gauge: self, held: Cell::new(0) };
        share.set(n);
        share
    }
}

/// One owner's part of a [`Gauge`]. It is kept inside the state it measures, under that state's lock, or it travels with
/// the thing it counts. Dropping it gives its part back.
#[derive(Debug)]
pub struct Share<'a> {
    gauge: &'a Gauge,
    held: Cell<u64>,
}

impl Share<'_> {
    /// Makes this share hold `n`. The gauge moves by the difference in one step, so no reader sees the old part gone and
    /// the new one not yet there. The difference wraps, and so does the sum: a sum that stopped at the maximum would be
    /// left too low when the shares are given back.
    pub fn set(&self, n: u64) {
        let was = self.held.replace(n);
        if was != n {
            change(&self.gauge.0, |now| now.wrapping_add(n.wrapping_sub(was)));
        }
    }

    /// What this share holds.
    pub fn held(&self) -> u64 {
        self.held.get()
    }
}

impl Drop for Share<'_> {
    fn drop(&mut self) {
        self.set(0);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[test]
    fn a_counter_adds_from_every_thread_and_stops_at_the_maximum() {
        let counter = Counter::new();
        std::thread::scope(|scope| {
            let add = || (0..10_000).for_each(|_| counter.add(1));
            for thread in [scope.spawn(add), scope.spawn(add), scope.spawn(add), scope.spawn(add)] {
                thread.join().unwrap();
            }
        });
        assert_eq!(counter.get(), 40_000);
        counter.add(u64::MAX);
        counter.add(2);
        assert_eq!(counter.get(), u64::MAX);
    }

    #[test]
    fn a_peak_only_rises_until_it_is_taken() {
        let peak = Peak::new();
        peak.raise(5);
        peak.raise(3);
        assert_eq!(peak.get(), 5);
        assert_eq!(peak.take(), 5);
        assert_eq!(peak.take(), 0);
    }

    #[test]
    fn a_gauge_is_the_sum_of_its_shares_and_a_dropped_share_is_given_back() {
        let gauge = Gauge::new();
        let first = gauge.share(3);
        let second = gauge.share(4);
        assert_eq!(gauge.get(), 7);
        first.set(1);
        assert_eq!((gauge.get(), first.held()), (5, 1));
        drop(second);
        assert_eq!(gauge.get(), 1);
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = gauge.share(100);
            std::panic::resume_unwind(std::boxed::Box::new("the owner failed"));
        }));
        assert!(unwound.is_err());
        assert_eq!(gauge.get(), 1);
        drop(first);
        assert_eq!(gauge.get(), 0);
    }

    /// Two threads move one share under a lock, as a walk and its workers do. A reader never sees more than the share can
    /// hold: a sum kept in parts, read one after another, would show the part taken off before the part added.
    #[test]
    fn a_reader_never_sees_a_sum_that_no_moment_had() {
        let gauge = Gauge::new();
        let share = Mutex::new(gauge.share(0));
        let step = |by: fn(u64) -> u64| {
            for _ in 0..100_000 {
                let share = share.lock().unwrap();
                share.set(by(share.held()));
            }
        };
        std::thread::scope(|scope| {
            let up = scope.spawn(|| step(|held| (held + 1).min(8)));
            let down = scope.spawn(|| step(|held| held.saturating_sub(1)));
            while !(up.is_finished() && down.is_finished()) {
                assert!(gauge.get() <= 8);
            }
        });
        drop(share);
        assert_eq!(gauge.get(), 0);
    }
}
