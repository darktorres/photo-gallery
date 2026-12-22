//! The unit scope (F8, F13): a timer of its class that also sets the thread's current unit (`unit`), and the outlier
//! record a slow unit leaves.
//!
//! A [`UnitScope`] sets the thread's current unit, so the subscriber can tag the thread's events with it and the trace
//! stream can tag its records, and opens a breakdown of the steps closed under it (`breakdown`). When the scope closes,
//! its class has `outlier_ms` above zero and the unit took at least that long, one `info` event is emitted (target
//! `pg_span::unit`, message `<class>.slow`) with the unit, its label, its time, its CPU time, its pauses and the
//! breakdown. The label closure runs only then, so a fast unit costs no formatting. A unit's time leaves out the user's
//! pauses its thread waited on while it was open ([`unit_paused`]).

use std::time::Duration;

use crate::breakdown::{self, Frame};
use crate::clock;
use crate::names;
use crate::tally::{Class, Owner, TallyHandle, Timer};
use crate::trace::{self, TraceOp};
use crate::unit::{self, Unit};

/// The calling thread waited `dur` on a user's pause: kept out of the time of every unit open on it (F21). The unit's
/// tally, its trace record and its outlier check see its time less its pauses, and a slow unit's record names them
/// (`paused_ms`), so a folder the user paused in is not reported slow for the pause. The caller still counts the pause
/// where it belongs (the walk's `scan.paused`).
pub fn unit_paused(dur: Duration) {
    breakdown::paused(clock::ns_of(dur));
}

/// Records that the unit `from` became `to` (the scan's identity of a file became its catalog id): one pair of trace
/// records, so a reader can follow a file from its listing to its thumbnail. Nothing when the trace stream is off.
pub fn link_units(from: Unit, to: Unit) {
    if trace::enabled() {
        trace::emit(TraceOp::LinkFrom, 0, Some(from), 0);
        trace::emit(TraceOp::LinkTo, 0, Some(to), 0);
    }
}

/// A unit of work timed as a step of its class (see the module notes). Dropping it closes the unit.
pub struct UnitScope<'a> {
    /// The step timer of the unit's class.
    timer: Timer<'a>,
    /// The unit.
    unit: Unit,
    /// The thread's unit before this one, restored at the close.
    previous: Option<Unit>,
    /// The child level before this one, restored at the close.
    previous_level: u32,
    /// The label, run only for an outlier.
    label: &'a dyn Fn() -> String,
}

impl<'a> UnitScope<'a> {
    /// Opens the unit on the calling thread.
    pub(crate) fn begin(owner: Owner<'a>, class: Class, unit: Unit, label: &'a dyn Fn() -> String) -> UnitScope<'a> {
        let previous = unit::replace_current(Some(unit));
        let timer = Timer::begin(owner, class, Some(unit));
        let child_level = match timer.token() {
            Some(token) => token.level.saturating_add(1),
            None => crate::pulse::step_depth_here(),
        };
        let previous_level = breakdown::open_frame(child_level);
        if trace::enabled() {
            trace::emit(TraceOp::UnitBegin, names::code(class.name), Some(unit), 0);
        }
        UnitScope { timer, unit, previous, previous_level, label }
    }

    /// The unit.
    pub fn unit(&self) -> Unit {
        self.unit
    }

    /// The items this unit processed.
    pub fn items(&mut self, n: u64) {
        self.timer.items(n);
    }

    /// Adds `n` to the items this unit processed; visible live in the thread's open steps.
    pub fn add_items(&mut self, n: u64) {
        self.timer.add_items(n);
    }
}

impl Drop for UnitScope<'_> {
    fn drop(&mut self) {
        let breakdown = breakdown::close_frame(self.previous_level);
        unit::set_current(self.previous);
        let class = self.timer.class();
        // The pauses inside the unit are not its time (`unit_paused`).
        let paused = Duration::from_nanos(breakdown.as_ref().map_or(0, Frame::paused_ns));
        self.timer.exclude(paused);
        self.timer.finish();
        let finished = self.timer.measured();
        let Some(dur) = finished.dur else { return };
        if trace::enabled() {
            trace::emit(TraceOp::UnitEnd, names::code(class.name), Some(self.unit), clock::ns_of(dur) / 1000);
        }
        if class.outlier_ms > 0 && dur >= Duration::from_millis(u64::from(class.outlier_ms)) {
            report_slow(class, self.unit, self.label, dur, finished.cpu_ns, breakdown.as_ref());
        }
    }
}

/// The outlier event of a slow unit: its time is without its pauses, which are given apart (`paused_ms`).
fn report_slow(
    class: Class,
    unit: Unit,
    label: &dyn Fn() -> String,
    dur: Duration,
    cpu_ns: Option<u64>,
    breakdown: Option<&Frame>,
) {
    let label = label();
    let steps = breakdown.map(Frame::text).unwrap_or_default();
    let paused_ms = clock::ms_of_ns(breakdown.map_or(0, Frame::paused_ns));
    let (_, id, id2) = unit.parts();
    let ms = dur.as_secs_f64() * 1000.0;
    // Not measured (the class does not read CPU, or the platform cannot): NaN, which the record writes as null.
    let cpu_ms = cpu_ns.map_or(f64::NAN, clock::ms_of_ns);
    tracing::info!(
        target: "pg_span::unit",
        unit_kind = unit.kind_name(),
        unit = id,
        unit2 = id2,
        label = label.as_str(),
        ms,
        cpu_ms,
        paused_ms,
        steps = steps.as_str(),
        "{}.slow",
        class.name
    );
}

/// Opens a unit of `class` on the calling thread, credited to the nearest enabled scope above its current span (as
/// [`tally_timer`](crate::tally_timer) is). See [`UnitScope`].
pub fn unit_here(class: Class, unit: Unit, label: &dyn Fn() -> String) -> UnitScope<'_> {
    UnitScope::begin(Owner::Here, class, unit, label)
}

impl TallyHandle {
    /// Opens a unit of this handle's class on the calling thread. See [`UnitScope`].
    pub fn unit<'a>(&'a self, unit: Unit, label: &'a dyn Fn() -> String) -> UnitScope<'a> {
        UnitScope::begin(Owner::Handle(self), self.class(), unit, label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unit::current_unit;

    #[test]
    fn the_current_unit_nests_and_restores() {
        let class = Class::step("unit.test.nest");
        assert_eq!(current_unit(), None);
        {
            let _outer = unit_here(class, Unit::Folder(1), &String::new);
            assert_eq!(current_unit(), Some(Unit::Folder(1)));
            {
                let _inner = unit_here(class, Unit::File(2), &String::new);
                assert_eq!(current_unit(), Some(Unit::File(2)));
            }
            assert_eq!(current_unit(), Some(Unit::Folder(1)));
        }
        assert_eq!(current_unit(), None);
    }
}
