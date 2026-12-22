//! The startup stages as the QML sees them: GalleryPage.qml calls `Stages.firstFrame()` (the first frame with the page in it)
//! and `Stages.ready()`. The stages themselves are `pg-trace`'s: this module is the bridge. `ready` is the last stage, and it emits the `startup` report (the stage times from
//! process creation, in the log).

use crate::bridges::trace_bridge::qobject;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use pg_trace::{pg_stage_first_frame, pg_stage_ready};

impl qobject::Stages {
    /// The first frame is on the screen (`Stages.firstFrame()`).
    pub fn first_frame(&self) {
        pg_stage_first_frame();
    }

    /// The window is ready (`Stages.ready()`): the last stage, which writes the `startup` report.
    pub fn ready(&self) {
        pg_stage_ready();
        pg_trace::report();
    }

    /// The window's heartbeat (`Stages.heartbeat()`, Main.qml's timer every [`HEARTBEAT`]), on the GUI thread. It pulses
    /// the GUI thread for the watchdog (`pg_span::tick`), so a GUI thread that stops running its events is a stalled
    /// thread there, and it keeps how late each beat came for the gauge `ui.lag_ms`.
    pub fn heartbeat(&self) {
        pg_span::tick();
        beat(now_ms());
    }
}

/// The period of Main.qml's heartbeat timer (`Stages.heartbeat`).
pub const HEARTBEAT: Duration = Duration::from_secs(1);

/// The clock the beats are on: milliseconds since the first beat's anchor, from 1 (0 is "no beat yet").
static ANCHOR: OnceLock<Instant> = OnceLock::new();

/// When the last beat came ([`ANCHOR`]'s milliseconds; 0 before the first).
static LAST_BEAT_MS: AtomicU64 = AtomicU64::new(0);

/// The latest a beat has come since the gauge was last read, in milliseconds past [`HEARTBEAT`].
static WORST_LAG_MS: AtomicU64 = AtomicU64::new(0);

/// Now, on the beats' clock.
fn now_ms() -> u64 {
    let anchor = *ANCHOR.get_or_init(Instant::now);
    u64::try_from(anchor.elapsed().as_millis()).unwrap_or(u64::MAX).saturating_add(1)
}

/// A beat at `now` (the beats' clock): how late it came is kept for the gauge, which is registered at the first beat.
fn beat(now: u64) {
    let last = LAST_BEAT_MS.swap(now, Ordering::Relaxed);
    if last == 0 {
        pg_span::gauge("ui.lag_ms", || lag_now(now_ms()));
        return;
    }
    // Only the Qt thread beats (`heartbeat`), so no other write can come between this load and the store: the mark is
    // raised exactly as `fetch_max` raises it.
    let late = lateness(last, now);
    if late > WORST_LAG_MS.load(Ordering::Relaxed) {
        WORST_LAG_MS.store(late, Ordering::Relaxed);
    }
}

/// The gauge `ui.lag_ms` at `now`: the latest beat since the last read, or the beat overdue now when it is later (a GUI
/// thread blocked in one event has not beaten, and its lag grows with each read), or the longest a dispatched handler
/// held the thread since the last read, when longer (`pump::take_longest_held_ms`): a stall that ends between two beats
/// delays neither, so the beats alone miss it. Taking it starts the next period.
fn lag_now(now: u64) -> u64 {
    let last = LAST_BEAT_MS.load(Ordering::Relaxed);
    let overdue = if last == 0 { 0 } else { lateness(last, now) };
    WORST_LAG_MS.swap(0, Ordering::Relaxed).max(overdue).max(pg_desktop_core::pump::take_longest_held_ms())
}

/// Takes the trace's anchor before the first stage.
pub fn install() {
    pg_trace::install();
}

/// How late a beat at `now` is after one at `last`: the milliseconds past [`HEARTBEAT`], none when it came in time.
fn lateness(last: u64, now: u64) -> u64 {
    let period = u64::try_from(HEARTBEAT.as_millis()).unwrap_or(u64::MAX);
    now.saturating_sub(last).saturating_sub(period)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A beat is late by what its gap exceeds the period by; one on time or early is not late.
    #[test]
    fn a_beat_is_late_by_what_its_gap_exceeds_the_period_by() {
        assert_eq!(lateness(1_000, 2_000), 0);
        assert_eq!(lateness(1_000, 1_500), 0);
        assert_eq!(lateness(1_000, 2_250), 250);
        assert_eq!(lateness(5_000, 1_000), 0, "a clock that went back is not a lag");
    }
}
