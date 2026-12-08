//! The clock and the timing switch the emitting side shares: the monotonic milliseconds every record carries, and whether
//! the timed tallies time their occurrences. A leaf: the pulses and the tallies read it, and the root re-exports it.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Whether the timed tallies (`Class::timed == false`) time their occurrences: set by the subscriber when a debug
/// directive is in force, so per-file and per-row timing costs nothing in a normal run.
static TIMING: AtomicBool = AtomicBool::new(false);

/// The reference instant for `mono_ms`: the first call anywhere in the process.
static ANCHOR: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Whether the timed tallies time their occurrences now.
pub fn timing() -> bool {
    TIMING.load(Ordering::Relaxed)
}

/// Turns the timed tallies' timing on or off. The subscriber calls this with its filter's reload (any debug directive
/// turns it on).
pub fn set_timing(on: bool) {
    TIMING.store(on, Ordering::Relaxed);
}

/// Milliseconds since the process's first call here, monotonic. The subscriber's `mono_ms` is this clock.
pub fn mono_ms() -> u64 {
    u64::try_from(ANCHOR.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Microseconds since the same anchor as [`mono_ms`]: the open steps' start times and the trace stream's clock.
pub(crate) fn mono_us() -> u64 {
    us_of(Instant::now())
}

/// The instant `at` on the [`mono_us`] clock (0 for an instant before the anchor, which only a caller that read the
/// clock before the first use of this crate can hold).
pub(crate) fn us_of(at: Instant) -> u64 {
    u64::try_from(at.saturating_duration_since(*ANCHOR).as_micros()).unwrap_or(u64::MAX)
}

/// Nanoseconds of a duration, saturated at `u64::MAX` (584 years).
pub(crate) fn ns_of(dur: std::time::Duration) -> u64 {
    u64::try_from(dur.as_nanos()).unwrap_or(u64::MAX)
}

/// Milliseconds of a count of nanoseconds, for the records (a float, as the records hold times).
pub(crate) fn ms_of_ns(ns: u64) -> f64 {
    std::time::Duration::from_nanos(ns).as_secs_f64() * 1000.0
}

/// The calling thread's CPU time (user and kernel) in nanoseconds, where the platform can read it.
pub(crate) fn thread_cpu_ns() -> Option<u64> {
    pg_platform::process::current_thread_cpu_ns()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_ms_does_not_go_back() {
        let a = mono_ms();
        let b = mono_ms();
        assert!(b >= a);
    }

    #[test]
    fn timing_flag_round_trips() {
        let before = timing();
        set_timing(true);
        assert!(timing());
        set_timing(before);
        assert_eq!(timing(), before);
    }
}
