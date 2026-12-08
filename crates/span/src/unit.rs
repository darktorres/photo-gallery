//! Units and correlation (F8, F13, Q4): the file, folder or batch a thread is working on, the per-unit timer that sums
//! the steps closed under it, and the outlier record a slow unit leaves.
//!
//! A [`UnitScope`] is a timer of its class that also sets the thread's current unit ([`current_unit`]), so the
//! subscriber can tag the thread's events with it and the trace stream can tag its records. While a unit scope is open,
//! every step that closes as its direct child (one level below it on the thread's step stack) is summed into the unit's
//! breakdown by name; nested unit scopes keep their own breakdowns. When the scope closes, its class has `outlier_ms`
//! above zero and the unit took at least that long, one `info` event is emitted (target `pg_span::unit`, message
//! `<class>.slow`) with the unit, its label, its time, its CPU time and the breakdown. The label closure runs only then,
//! so a fast unit costs no formatting.
//!
//! The breakdown lives in a fixed per-thread array ([`UNIT_DEPTH`] nested units, [`BREAKDOWN`] step names each, the rest
//! summed as `other`), so a unit never allocates until it is reported.

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::time::Duration;

use crate::clock;
use crate::names;
use crate::tally::{Class, Owner, TallyHandle, Timer};
use crate::trace::{self, TraceOp};

/// What a thread is working on: the correlation id its records carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    /// A file, by its catalog id.
    File(u64),
    /// A file the scan knows only by its identity on a volume, before it has a catalog id.
    Identity {
        /// The volume's id.
        volume: u64,
        /// The file's reference on the volume (the NTFS file reference, the inode).
        file_ref: u64,
    },
    /// A folder, by its catalog id.
    Folder(u64),
    /// A batch, by its number in the pass.
    Batch(u64),
    /// Anything else, by an id its emitter defines.
    Other(u64),
}

impl Unit {
    /// The unit's kind in the records: `file`, `identity`, `folder`, `batch` or `other`.
    pub fn kind_name(self) -> &'static str {
        match self {
            Unit::File(_) => "file",
            Unit::Identity { .. } => "identity",
            Unit::Folder(_) => "folder",
            Unit::Batch(_) => "batch",
            Unit::Other(_) => "other",
        }
    }

    /// The unit as its kind code (1 file, 2 identity, 3 folder, 4 batch, 5 other; 0 is "no unit" in the trace
    /// stream), its first id and its second id (the file reference of an identity, else 0).
    pub fn parts(self) -> (u8, u64, u64) {
        match self {
            Unit::File(id) => (1, id, 0),
            Unit::Identity { volume, file_ref } => (2, volume, file_ref),
            Unit::Folder(id) => (3, id, 0),
            Unit::Batch(id) => (4, id, 0),
            Unit::Other(id) => (5, id, 0),
        }
    }

    /// The unit of `parts`' output, or `None` for kind 0 or a kind this version does not know.
    pub fn from_parts(kind: u8, a: u64, b: u64) -> Option<Unit> {
        match kind {
            1 => Some(Unit::File(a)),
            2 => Some(Unit::Identity { volume: a, file_ref: b }),
            3 => Some(Unit::Folder(a)),
            4 => Some(Unit::Batch(a)),
            5 => Some(Unit::Other(a)),
            _ => None,
        }
    }
}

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
struct Frame {
    /// The step names, in first-seen order.
    steps: [StepSum; BREAKDOWN],
    /// The steps of the names past the array.
    other: StepSum,
}

impl Frame {
    const EMPTY: Frame = Frame { steps: [StepSum::EMPTY; BREAKDOWN], other: StepSum::EMPTY };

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
    /// The thread's current unit.
    static CURRENT: Cell<Option<Unit>> = const { Cell::new(None) };
    /// The step level whose pops are the innermost open unit's direct children ([`NO_LEVEL`] when none): checked on
    /// every pop, so a thread with no unit open pays one thread-local load.
    static CHILD_LEVEL: Cell<u32> = const { Cell::new(NO_LEVEL) };
    /// The open units' breakdowns.
    static UNITS: RefCell<Units> = const { RefCell::new(Units { depth: 0, frames: [Frame::EMPTY; UNIT_DEPTH] }) };
}

/// The calling thread's current unit: the innermost open [`UnitScope`]'s, if any.
pub fn current_unit() -> Option<Unit> {
    CURRENT.try_with(Cell::get).ok().flatten()
}

/// Records that the unit `from` became `to` (the scan's identity of a file became its catalog id): one pair of trace
/// records, so a reader can follow a file from its listing to its thumbnail. Nothing when the trace stream is off.
pub fn link_units(from: Unit, to: Unit) {
    if trace::enabled() {
        trace::emit(TraceOp::LinkFrom, 0, Some(from), 0);
        trace::emit(TraceOp::LinkTo, 0, Some(to), 0);
    }
}

/// A step closed at `level` after `ns`: summed into the innermost unit's breakdown when it is that unit's direct child,
/// and written to the trace stream as the unit's step when the stream is on.
pub(crate) fn child_closed(level: u32, code: u32, ns: u64) {
    if CHILD_LEVEL.try_with(Cell::get).unwrap_or(NO_LEVEL) != level {
        return;
    }
    let _ = UNITS.try_with(|units| {
        if let Ok(mut units) = units.try_borrow_mut() {
            let innermost = units.depth.checked_sub(1);
            if let Some(frame) = innermost.and_then(|i| units.frames.get_mut(i)) {
                frame.add(code, ns);
            }
        }
    });
    if trace::enabled() {
        trace::emit(TraceOp::Step, code, current_unit(), ns / 1000);
    }
}

/// Opens a breakdown whose children close at `child_level`. Returns the previous child level, for the close.
fn open_frame(child_level: u32) -> u32 {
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
fn close_frame(previous_level: u32) -> Option<Frame> {
    let _ = CHILD_LEVEL.try_with(|c| c.set(previous_level));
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
        let previous = CURRENT.try_with(|c| c.replace(Some(unit))).ok().flatten();
        let timer = Timer::begin(owner, class, Some(unit));
        let child_level = match timer.token() {
            Some(token) => token.level.saturating_add(1),
            None => crate::pulse::step_depth_here(),
        };
        let previous_level = open_frame(child_level);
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
        let breakdown = close_frame(self.previous_level);
        let _ = CURRENT.try_with(|c| c.set(self.previous));
        let class = self.timer.class();
        let finished = self.timer.finish();
        let Some(dur) = finished.dur else { return };
        if trace::enabled() {
            trace::emit(TraceOp::UnitEnd, names::code(class.name), Some(self.unit), clock::ns_of(dur) / 1000);
        }
        if class.outlier_ms > 0 && dur >= Duration::from_millis(u64::from(class.outlier_ms)) {
            report_slow(class, self.unit, self.label, dur, finished.cpu_ns, breakdown.as_ref());
        }
    }
}

/// The outlier event of a slow unit.
fn report_slow(
    class: Class,
    unit: Unit,
    label: &dyn Fn() -> String,
    dur: Duration,
    cpu_ns: Option<u64>,
    breakdown: Option<&Frame>,
) {
    let label = label();
    let steps = breakdown.map(steps_text).unwrap_or_default();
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
        steps = steps.as_str(),
        "{}.slow",
        class.name
    );
}

/// A breakdown as `name=ms,…`, the longest first, with `other` for the names past the array.
fn steps_text(frame: &Frame) -> String {
    let mut sums: Vec<StepSum> = frame.steps.iter().copied().filter(|s| s.code != 0).collect();
    sums.sort_by_key(|s| std::cmp::Reverse(s.ns));
    let mut text = String::new();
    for sum in &sums {
        if !text.is_empty() {
            text.push(',');
        }
        let _ = write!(text, "{}={:.1}", names::name(sum.code).unwrap_or("?"), clock::ms_of_ns(sum.ns));
    }
    if frame.other.count > 0 {
        if !text.is_empty() {
            text.push(',');
        }
        let _ = write!(text, "other={:.1}", clock::ms_of_ns(frame.other.ns));
    }
    text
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

    #[test]
    fn a_unit_round_trips_through_its_parts() {
        for unit in [
            Unit::File(7),
            Unit::Identity { volume: 3, file_ref: u64::MAX },
            Unit::Folder(1),
            Unit::Batch(2),
            Unit::Other(9),
        ] {
            let (kind, a, b) = unit.parts();
            assert_eq!(Unit::from_parts(kind, a, b), Some(unit));
        }
        assert_eq!(Unit::from_parts(0, 1, 2), None);
    }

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
        assert!(steps_text(&frame).ends_with("other=2.0"));
    }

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
