//! Each thread's open steps: a fixed-depth stack on its [`Pulse`](crate::Pulse) that the thread's timers push and pop,
//! and that the watchdog reads while the steps run (F1).
//!
//! The stack is single-writer: only the owning thread pushes and pops, with relaxed stores; the watchdog reads it from
//! another thread with no lock. Each frame is guarded by a sequence number (odd while the owner rewrites the frame, even
//! once it is whole), so a reader that raced a rewrite sees the mismatch and reads the frame again instead of mixing two
//! steps' fields. A push is a handful of relaxed stores and one release fence; a pop is two loads and a store.
//!
//! The stack has [`STEP_DEPTH`] frames. A thread that opens more steps than that still counts them (the depth goes on
//! rising, and the pops bring it back down in order), but the frames past the last are not recorded: the watchdog sees
//! the outer [`STEP_DEPTH`] steps and the true depth.
//!
//! A timer dropped out of order (an outer step closed while an inner one is still open) truncates the stack to the
//! outer step's level; the inner timer's later pop finds its frame gone or rewritten (the sequence number it was given
//! no longer matches) and leaves the stack alone.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};

use crate::unit::Unit;

/// Frames recorded per thread. Deeper steps are counted, not recorded.
pub const STEP_DEPTH: usize = 16;

/// How a step's time relates to its thread's time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepKind {
    /// The step partitions its thread's time: two exclusive steps of one thread never overlap, so their times add up to
    /// the thread's accounted time (a folder's listing, a batch's write).
    Exclusive,
    /// The step runs inside another step and is part of its time (a transaction's hold inside a batch's write).
    Nested,
    /// Not a step: a count of items through a stage (count and items only, never timed, never on the step stack).
    Flow,
}

impl StepKind {
    /// The kind's name in the records: `exclusive`, `nested` or `flow`.
    pub fn as_str(self) -> &'static str {
        match self {
            StepKind::Exclusive => "exclusive",
            StepKind::Nested => "nested",
            StepKind::Flow => "flow",
        }
    }

    /// The kind's code in a frame (never 0, so a frame's tag is never 0).
    fn code(self) -> u32 {
        match self {
            StepKind::Exclusive => 1,
            StepKind::Nested => 2,
            StepKind::Flow => 3,
        }
    }

    /// The kind of a frame's code.
    fn of_code(code: u32) -> StepKind {
        match code {
            1 => StepKind::Exclusive,
            2 => StepKind::Nested,
            _ => StepKind::Flow,
        }
    }
}

/// One open step of a thread, as the watchdog reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenStep {
    /// The step's class name (`scan.relist`).
    pub name: &'static str,
    /// Whether the step partitions the thread's time or is nested in another step.
    pub kind: StepKind,
    /// When the step started, on the [`mono_ms`](crate::mono_ms) clock.
    pub since_ms: u64,
    /// The items the step has reported so far ([`Timer::add_items`](crate::Timer::add_items)), live.
    pub items: u64,
    /// The unit the step works on: its own (a [`UnitScope`](crate::UnitScope)'s), or else the nearest enclosing open
    /// step's.
    pub unit: Option<Unit>,
}

/// Bits of a frame's tag that hold the name code; the kind is above them.
const CODE_BITS: u32 = 28;

/// One frame of the stack. Every field is an atomic so the watchdog can read it without a lock.
struct Frame {
    /// Odd while the owner rewrites the frame, even when it is whole; a push moves it on by two.
    seq: AtomicU32,
    /// The name code (low 28 bits) and the kind (the bits above).
    tag: AtomicU32,
    /// The step's start, in microseconds on the `mono_us` clock.
    since_us: AtomicU64,
    /// The items reported so far.
    items: AtomicU64,
    /// The unit's kind code (0 for none).
    unit_kind: AtomicU32,
    /// The unit's first id.
    unit: AtomicU64,
    /// The unit's second id (the file reference of an identity).
    unit2: AtomicU64,
}

impl Frame {
    fn new() -> Frame {
        Frame {
            seq: AtomicU32::new(0),
            tag: AtomicU32::new(0),
            since_us: AtomicU64::new(0),
            items: AtomicU64::new(0),
            unit_kind: AtomicU32::new(0),
            unit: AtomicU64::new(0),
            unit2: AtomicU64::new(0),
        }
    }
}

/// A thread's step stack (held by its pulse).
pub(crate) struct Steps {
    /// Open steps, counting those past the recorded frames.
    depth: AtomicU32,
    /// The recorded frames, outermost first.
    frames: [Frame; STEP_DEPTH],
}

/// What a push hands back, so the pop and the live item updates find the same frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StepToken {
    /// The frame's level (0 for the outermost step); may be past the recorded frames.
    pub(crate) level: u32,
    /// The frame's sequence number after the push: a pop or an update applies only while it still matches.
    seq: u32,
    /// The step's name code, for the unit breakdown at the pop.
    pub(crate) code: u32,
}

impl Steps {
    /// An empty stack.
    pub(crate) fn new() -> Steps {
        Steps { depth: AtomicU32::new(0), frames: std::array::from_fn(|_| Frame::new()) }
    }

    /// Open steps now, including those past the recorded frames.
    pub(crate) fn depth(&self) -> u32 {
        self.depth.load(Ordering::Relaxed)
    }

    /// Pushes a step. Called only by the owning thread.
    pub(crate) fn push(&self, code: u32, kind: StepKind, since_us: u64, unit: Option<Unit>) -> StepToken {
        let level = self.depth.load(Ordering::Relaxed);
        let Some(frame) = usize::try_from(level).ok().and_then(|l| self.frames.get(l)) else {
            // Past the recorded frames: counted, not recorded.
            self.depth.store(level.saturating_add(1), Ordering::Release);
            return StepToken { level, seq: 0, code };
        };
        let writing = frame.seq.load(Ordering::Relaxed).wrapping_add(1);
        frame.seq.store(writing, Ordering::Relaxed);
        // The odd sequence number is visible before any field changes.
        fence(Ordering::Release);
        frame.tag.store((code & ((1 << CODE_BITS) - 1)) | (kind.code() << CODE_BITS), Ordering::Relaxed);
        frame.since_us.store(since_us, Ordering::Relaxed);
        frame.items.store(0, Ordering::Relaxed);
        match unit {
            Some(unit) => {
                let (kind, a, b) = unit.parts();
                frame.unit_kind.store(u32::from(kind), Ordering::Relaxed);
                frame.unit.store(a, Ordering::Relaxed);
                frame.unit2.store(b, Ordering::Relaxed);
            }
            None => frame.unit_kind.store(0, Ordering::Relaxed),
        }
        let whole = writing.wrapping_add(1);
        frame.seq.store(whole, Ordering::Release);
        self.depth.store(level.saturating_add(1), Ordering::Release);
        StepToken { level, seq: whole, code }
    }

    /// The frame of `token`, if it is recorded and still the token's.
    fn frame_of(&self, token: StepToken) -> Option<&Frame> {
        let frame = self.frames.get(usize::try_from(token.level).ok()?)?;
        (frame.seq.load(Ordering::Relaxed) == token.seq).then_some(frame)
    }

    /// Pops the step of `token`: the stack goes back to the token's level, unless an outer step was already popped (the
    /// stack is below the level) or the frame was rewritten since. Called only by the owning thread.
    pub(crate) fn pop(&self, token: StepToken) {
        let depth = self.depth.load(Ordering::Relaxed);
        if depth <= token.level {
            return;
        }
        let recorded = usize::try_from(token.level).is_ok_and(|l| l < STEP_DEPTH);
        if recorded && self.frame_of(token).is_none() {
            return;
        }
        self.depth.store(token.level, Ordering::Release);
    }

    /// Sets the live item count of the step of `token`. Called only by the owning thread.
    pub(crate) fn set_items(&self, token: StepToken, items: u64) {
        if let Some(frame) = self.frame_of(token) {
            frame.items.store(items, Ordering::Relaxed);
        }
    }

    /// The recorded open steps, outermost first. Lock-free: a frame being rewritten is read again (a few times), and a
    /// frame that never settles is left out of this reading.
    pub(crate) fn read(&self) -> Vec<OpenStep> {
        let depth = usize::try_from(self.depth.load(Ordering::Acquire)).unwrap_or(usize::MAX).min(STEP_DEPTH);
        let mut steps = Vec::with_capacity(depth);
        let mut inherited: Option<Unit> = None;
        for frame in self.frames.iter().take(depth) {
            let Some(mut step) = read_frame(frame) else { continue };
            match step.unit {
                Some(unit) => inherited = Some(unit),
                None => step.unit = inherited,
            }
            steps.push(step);
        }
        steps
    }
}

/// One frame read whole, or `None` when the owner kept rewriting it during the attempts.
fn read_frame(frame: &Frame) -> Option<OpenStep> {
    for _ in 0..8 {
        let before = frame.seq.load(Ordering::Acquire);
        if before % 2 == 1 {
            std::hint::spin_loop();
            continue;
        }
        let tag = frame.tag.load(Ordering::Relaxed);
        let since_us = frame.since_us.load(Ordering::Relaxed);
        let items = frame.items.load(Ordering::Relaxed);
        let unit_kind = frame.unit_kind.load(Ordering::Relaxed);
        let unit = frame.unit.load(Ordering::Relaxed);
        let unit2 = frame.unit2.load(Ordering::Relaxed);
        // The field reads complete before the second read of the sequence number.
        fence(Ordering::Acquire);
        if frame.seq.load(Ordering::Relaxed) != before {
            continue;
        }
        let name = crate::names::name(tag & ((1 << CODE_BITS) - 1)).unwrap_or("?");
        let unit = u8::try_from(unit_kind).ok().and_then(|kind| Unit::from_parts(kind, unit, unit2));
        return Some(OpenStep {
            name,
            kind: StepKind::of_code(tag >> CODE_BITS),
            since_ms: since_us / 1000,
            items,
            unit,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(name: &'static str) -> u32 {
        crate::names::code(name)
    }

    #[test]
    fn a_push_is_listed_and_a_pop_removes_it() {
        let steps = Steps::new();
        let outer = steps.push(code("steps.test.outer"), StepKind::Exclusive, 5_000, Some(Unit::Folder(9)));
        let inner = steps.push(code("steps.test.inner"), StepKind::Nested, 7_000, None);
        steps.set_items(inner, 42);
        let open = steps.read();
        assert_eq!(open.len(), 2);
        assert_eq!(open[0].name, "steps.test.outer");
        assert_eq!(open[0].since_ms, 5);
        assert_eq!(open[1].kind, StepKind::Nested);
        assert_eq!(open[1].items, 42);
        assert_eq!(open[1].unit, Some(Unit::Folder(9)), "an inner step shows its enclosing unit");
        steps.pop(inner);
        assert_eq!(steps.read().len(), 1);
        steps.pop(outer);
        assert!(steps.read().is_empty());
        assert_eq!(steps.depth(), 0);
    }

    #[test]
    fn a_stack_deeper_than_the_frames_counts_and_pops_in_order() {
        let steps = Steps::new();
        let deep = STEP_DEPTH + 5;
        let name = code("steps.test.deep");
        let tokens: Vec<StepToken> = (0..deep).map(|_| steps.push(name, StepKind::Exclusive, 1, None)).collect();
        assert_eq!(steps.depth(), u32::try_from(deep).unwrap_or(0));
        assert_eq!(steps.read().len(), STEP_DEPTH, "only the recorded frames are listed");
        for token in tokens.iter().rev() {
            steps.pop(*token);
        }
        assert_eq!(steps.depth(), 0);
        let again = steps.push(code("steps.test.after"), StepKind::Exclusive, 1, None);
        assert_eq!(again.level, 0);
        assert_eq!(steps.read()[0].name, "steps.test.after");
    }

    #[test]
    fn an_out_of_order_pop_does_not_reopen_or_close_another_step() {
        let steps = Steps::new();
        let outer = steps.push(code("steps.test.a"), StepKind::Exclusive, 1, None);
        let inner = steps.push(code("steps.test.b"), StepKind::Exclusive, 2, None);
        steps.pop(outer);
        assert_eq!(steps.depth(), 0, "the outer pop truncates the stack");
        let next = steps.push(code("steps.test.c"), StepKind::Exclusive, 3, None);
        let next_inner = steps.push(code("steps.test.d"), StepKind::Exclusive, 4, None);
        steps.pop(inner);
        assert_eq!(steps.depth(), 2, "the stale inner pop finds its frame rewritten and leaves the stack alone");
        steps.pop(next_inner);
        steps.pop(next);
        assert_eq!(steps.depth(), 0);
    }

    #[test]
    fn a_reader_on_another_thread_sees_whole_frames() {
        let steps = std::sync::Arc::new(Steps::new());
        let writer = std::sync::Arc::clone(&steps);
        let names = [code("steps.test.x"), code("steps.test.y")];
        let handle = std::thread::spawn(move || {
            for i in 0..20_000u64 {
                let pick = usize::try_from(i % 2).unwrap_or(0);
                let token = writer.push(names[pick], StepKind::Exclusive, i * 1000, Some(Unit::File(i)));
                writer.set_items(token, i);
                writer.pop(token);
            }
        });
        for _ in 0..2_000 {
            for step in steps.read() {
                // The frame's fields belong to one push: its start, items and unit were written together.
                let Some(Unit::File(id)) = step.unit else { panic!("a torn unit: {step:?}") };
                assert_eq!(step.since_ms, id);
                assert!(step.items == 0 || step.items == id, "items from another push: {step:?}");
            }
        }
        handle.join().unwrap();
    }
}
