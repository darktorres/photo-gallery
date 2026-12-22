//! A unit's breakdown (F8): while a unit scope is open, every step that closes as its direct child (one level below it
//! on the thread's step stack) is summed by name; nested unit scopes keep their own breakdowns. The tallies' timers hand
//! each closed step here ([`child_closed`]), which also writes it to the trace stream as the unit's step. The time the
//! thread waited on a user's pause while a unit was open is kept with its breakdown too ([`paused`]), for the unit's
//! close to take out of its time (F21: a pause is not the unit's work, and made a paused folder look slow).
//!
//! The breakdown lives in a fixed per-thread array ([`UNIT_DEPTH`] nested units, [`BREAKDOWN`] step names each, the rest
//! summed as `other`), so a unit never allocates until it is reported.

use std::cell::{Cell, RefCell};

use crate::clock;
use crate::names;
use crate::trace::{self, TraceOp};
use crate::unit::current_unit;

/// Nested unit scopes per thread that keep a breakdown; deeper ones still time, tag and report, without the breakdown.
pub const UNIT_DEPTH: usize = 8;

/// Step names one unit's breakdown keeps; the steps of any further name are summed as `other`.
pub const BREAKDOWN: usize = 12;

/// One step name's sum in a breakdown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct StepSum {
    /// The step's name code (0: the slot is free).
    code: u32,
    /// The summed time.
    ns: u64,
    /// The occurrences.
    count: u32,
}

impl StepSum {
    const EMPTY: StepSum = StepSum { code: 0, ns: 0, count: 0 };

    fn add(&mut self, ns: u64) {
        self.ns = self.ns.saturating_add(ns);
        self.count = self.count.saturating_add(1);
    }
}

/// One open unit's breakdown.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    /// The step names, in first-seen order.
    steps: [StepSum; BREAKDOWN],
    /// The steps of the names past the array.
    other: StepSum,
    /// The time the thread waited on a user's pause while the unit was open ([`paused`]), kept out of the unit's time.
    paused_ns: u64,
}

impl Frame {
    const EMPTY: Frame = Frame { steps: [StepSum::EMPTY; BREAKDOWN], other: StepSum::EMPTY, paused_ns: 0 };

    /// The time the thread waited on a user's pause while the unit was open.
    pub(crate) fn paused_ns(&self) -> u64 {
        self.paused_ns
    }

    fn add(&mut self, code: u32, ns: u64) {
        for slot in &mut self.steps {
            if slot.code == code {
                slot.add(ns);
                return;
            }
            if slot.code == 0 {
                *slot = StepSum { code, ns: 0, count: 0 };
                slot.add(ns);
                return;
            }
        }
        self.other.add(ns);
    }

    /// The breakdown as `name=ms,…`, the longest first, with `other` for the names past the array.
    pub(crate) fn text(&self) -> String {
        let mut sums: Vec<StepSum> = self.steps.iter().copied().filter(|s| s.code != 0).collect();
        sums.sort_by_key(|s| std::cmp::Reverse(s.ns));
        let mut text = String::new();
        for sum in &sums {
            if !text.is_empty() {
                text.push(',');
            }
            text.push_str(&format!("{}={:.1}", names::name(sum.code).unwrap_or("?"), clock::ms_of_ns(sum.ns)));
        }
        if self.other.count > 0 {
            if !text.is_empty() {
                text.push(',');
            }
            text.push_str(&format!("other={:.1}", clock::ms_of_ns(self.other.ns)));
        }
        text
    }
}

/// The thread's open units' breakdowns.
struct Units {
    /// Open unit scopes that asked for a frame, including those past the array.
    depth: usize,
    /// The frames, outermost first.
    frames: [Frame; UNIT_DEPTH],
}

/// No unit frame is open (or the innermost one keeps no breakdown).
const NO_LEVEL: u32 = u32::MAX;

thread_local! {
    /// The step level whose pops are the innermost open unit's direct children ([`NO_LEVEL`] when none): checked on
    /// every pop, so a thread with no unit open pays one thread-local load.
    static CHILD_LEVEL: Cell<u32> = const { Cell::new(NO_LEVEL) };
    /// The open units' breakdowns.
    static UNITS: RefCell<Units> = const { RefCell::new(Units { depth: 0, frames: [Frame::EMPTY; UNIT_DEPTH] }) };
}

/// A step closed at `level` after `ns`: summed into the innermost unit's breakdown when it is that unit's direct child,
/// and written to the trace stream as the unit's step when the stream is on.
pub(crate) fn child_closed(level: u32, code: u32, ns: u64) {
    if CHILD_LEVEL.try_with(Cell::get).unwrap_or(NO_LEVEL) != level {
        return;
    }
    // A thread at teardown has no open unit to add to.
    UNITS
        .try_with(|units| {
            if let Ok(mut units) = units.try_borrow_mut() {
                let innermost = units.depth.checked_sub(1);
                if let Some(frame) = innermost.and_then(|i| units.frames.get_mut(i)) {
                    frame.add(code, ns);
                }
            }
        })
        .unwrap_or_default();
    if trace::enabled() {
        trace::emit(TraceOp::Step, code, current_unit(), ns / 1000);
    }
}

/// The thread waited `ns` on a user's pause: added to every open unit's paused time (an outer unit's too, since the
/// pause is inside it as well), which its close takes out of its time. A unit nested past [`UNIT_DEPTH`] keeps no frame,
/// so its own time keeps the pause.
pub(crate) fn paused(ns: u64) {
    // A thread at teardown has no open unit to charge.
    UNITS
        .try_with(|units| {
            if let Ok(mut units) = units.try_borrow_mut() {
                let open = units.depth.min(UNIT_DEPTH);
                for frame in units.frames.iter_mut().take(open) {
                    frame.paused_ns = frame.paused_ns.saturating_add(ns);
                }
            }
        })
        .unwrap_or_default();
}

/// Opens a breakdown whose children close at `child_level`. Returns the previous child level, for the close.
pub(crate) fn open_frame(child_level: u32) -> u32 {
    let kept = UNITS
        .try_with(|units| {
            let Ok(mut units) = units.try_borrow_mut() else { return false };
            let depth = units.depth;
            units.depth = depth.saturating_add(1);
            match units.frames.get_mut(depth) {
                Some(frame) => {
                    *frame = Frame::EMPTY;
                    true
                }
                None => false,
            }
        })
        .unwrap_or(false);
    CHILD_LEVEL.try_with(|c| c.replace(if kept { child_level } else { NO_LEVEL })).unwrap_or(NO_LEVEL)
}

/// Closes the innermost breakdown and restores the previous child level; returns the breakdown if it was kept.
pub(crate) fn close_frame(previous_level: u32) -> Option<Frame> {
    CHILD_LEVEL.try_with(|c| c.set(previous_level)).unwrap_or_default();
    UNITS
        .try_with(|units| {
            let mut units = units.try_borrow_mut().ok()?;
            let depth = units.depth.checked_sub(1)?;
            units.depth = depth;
            units.frames.get(depth).copied()
        })
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_breakdown_keeps_its_names_and_sums_the_rest_as_other() {
        let mut frame = Frame::EMPTY;
        let codes: Vec<u32> = (0..BREAKDOWN + 2).map(|i| u32::try_from(i).unwrap() + 1_000_000).collect();
        for code in &codes {
            frame.add(*code, 1_000_000);
        }
        frame.add(codes[0], 2_000_000);
        assert_eq!(frame.steps[0].count, 2);
        assert_eq!(frame.steps[0].ns, 3_000_000);
        assert_eq!(frame.other.count, 2);
        assert!(frame.text().ends_with("other=2.0"));
    }
}
