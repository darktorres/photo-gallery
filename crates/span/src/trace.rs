//! The per-file trace stream (F12, Q1): fixed-width binary records in per-thread rings, drained by one thread of the
//! subscriber into `<run>.trace`. Not through `tracing`: a record is one ring store, cheap enough for every file.
//!
//! **Off until enabled.** Before [`set_trace_enabled`] is called with `true`, every call is a no-op (one relaxed load).
//! The subscriber enables the stream when its drain thread runs, and disables it at shutdown.
//!
//! **Never drops.** Each thread writes into its own ring of [`RING_RECORDS`] records, created on its first record and
//! registered globally. A full ring makes the writer wait for the drain (a condition variable, with a short timeout as a
//! backstop), so no record is lost and no ring grows; each such wait is counted ([`trace_waits`]) and wakes the drain
//! ([`wait_traces`]). Rings are per thread, so the memory is bounded by the threads, never by the library. Turning the
//! stream off releases every waiting writer (its record is then not written: the stream is off). The drain thread
//! itself never traces (its calls are no-ops), so it can never wait on its own ring.
//!
//! **The record.** [`TRACE_RECORD_BYTES`] = 32 bytes, four little-endian `u64` words:
//!
//! | Bytes | Field | Meaning |
//! |---|---|---|
//! | 0..4 | `dt_us: u32` | Microseconds since the thread's previous record (since the chunk's `base_us` for its first record). |
//! | 4..8 | `tag: u32` | Bits 0..24: the name code ([`trace_names`]); bits 24..28: the [`TraceOp`]; bits 28..32: the unit's kind code ([`Unit::parts`], 0 for none). |
//! | 8..16 | `unit: u64` | The unit's first id. |
//! | 16..24 | `unit2: u64` | The unit's second id (an identity's file reference), else 0. |
//! | 24..32 | `value: u64` | The op's value: the caller's value, a duration in µs, or an absolute time. |
//!
//! A gap longer than `u32::MAX` µs (71 minutes) is written as a [`TraceOp::Time`] record whose value is the absolute
//! time (µs on the [`mono_ms`](crate::mono_ms) clock's anchor), followed by the record with `dt_us` 0. A reader adds the
//! deltas to the chunk's `base_us` ([`decode_trace`] does it), so every record has an absolute time without carrying
//! one. A [`TraceOp::LinkFrom`] record is always followed, in the same thread's stream, by its [`TraceOp::LinkTo`].

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::clock;
use crate::names;
use crate::unit::{Unit, current_unit};

/// Bytes in one trace record.
pub const TRACE_RECORD_BYTES: usize = 32;

/// Records one thread's ring holds (128 KiB of records).
pub const RING_RECORDS: usize = 4096;

/// Words in one record.
const WORDS: usize = 4;

/// [`RING_RECORDS`] as a record count.
const CAPACITY: u64 = 4096;

/// What a trace record says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TraceOp {
    /// The absolute time (µs) is `value`: the delta of the record would not fit.
    Time,
    /// A [`trace`] call: `name` and `value` as given, tagged with the thread's current unit.
    Event,
    /// A unit opened: `name` is its class.
    UnitBegin,
    /// A unit closed: `name` is its class, `value` its duration in µs.
    UnitEnd,
    /// A step closed as a direct child of the open unit: `name` is the step's class, `value` its duration in µs.
    Step,
    /// The unit that became the next record's unit ([`link_units`](crate::link_units)).
    LinkFrom,
    /// The unit the previous record's unit became.
    LinkTo,
}

impl TraceOp {
    /// The op's name: `time`, `event`, `unit_begin`, `unit_end`, `step`, `link_from` or `link_to`.
    pub fn as_str(self) -> &'static str {
        match self {
            TraceOp::Time => "time",
            TraceOp::Event => "event",
            TraceOp::UnitBegin => "unit_begin",
            TraceOp::UnitEnd => "unit_end",
            TraceOp::Step => "step",
            TraceOp::LinkFrom => "link_from",
            TraceOp::LinkTo => "link_to",
        }
    }

    /// The op's code in a record's tag.
    pub fn code(self) -> u8 {
        match self {
            TraceOp::Time => 0,
            TraceOp::Event => 1,
            TraceOp::UnitBegin => 2,
            TraceOp::UnitEnd => 3,
            TraceOp::Step => 4,
            TraceOp::LinkFrom => 5,
            TraceOp::LinkTo => 6,
        }
    }

    /// The op of a code, or `None` for a code this version does not know.
    pub fn of_code(code: u8) -> Option<TraceOp> {
        Some(match code {
            0 => TraceOp::Time,
            1 => TraceOp::Event,
            2 => TraceOp::UnitBegin,
            3 => TraceOp::UnitEnd,
            4 => TraceOp::Step,
            5 => TraceOp::LinkFrom,
            6 => TraceOp::LinkTo,
            _ => return None,
        })
    }
}

/// Whether the stream is on.
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Every thread's ring, registered at its creation; a ring whose thread ended is removed once it is drained.
static RINGS: Mutex<Vec<Arc<Ring>>> = Mutex::new(Vec::new());

/// The drain's copy buffer (one ring's records at most), kept between drains.
static DRAIN: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// What the writers ask of the drain, under one lock with the condition variable [`WANTED_SIGNAL`] that wakes the drain.
#[derive(Debug)]
struct Demand {
    /// Set when a ring passes half full or a writer waits: the drain should run now.
    wanted: bool,
    /// Times a writer found its ring full and waited ([`trace_waits`]).
    waits: u64,
}

static DEMAND: Mutex<Demand> = Mutex::new(Demand { wanted: false, waits: 0 });

/// Wakes [`wait_traces`].
static WANTED_SIGNAL: Condvar = Condvar::new();

/// One thread's ring: a single-producer, single-consumer queue of records in atomic words. The owning thread writes
/// records and advances `head`; the drain (one at a time, under [`DRAIN`]) reads them and advances `tail`.
struct Ring {
    /// The writing thread's pulse serial.
    serial: u64,
    /// The writing thread's OS id.
    tid: u64,
    /// The records, [`WORDS`] words each.
    words: Box<[AtomicU64]>,
    /// Records written.
    head: AtomicU64,
    /// Records drained.
    tail: AtomicU64,
    /// The absolute time (µs) before the record at `tail`: the next chunk's base. Only the drain writes it.
    base_us: AtomicU64,
    /// Set while the writer waits for space.
    waiting: AtomicBool,
    /// The writer's wait.
    gate: Mutex<()>,
    /// Signalled by the drain when it frees space.
    space: Condvar,
}

impl Ring {
    fn new(serial: u64, tid: u64, base_us: u64) -> Ring {
        Ring {
            serial,
            tid,
            words: (0..RING_RECORDS * WORDS).map(|_| AtomicU64::new(0)).collect(),
            head: AtomicU64::new(0),
            tail: AtomicU64::new(0),
            base_us: AtomicU64::new(base_us),
            waiting: AtomicBool::new(false),
            gate: Mutex::new(()),
            space: Condvar::new(),
        }
    }

    /// The first word of the record at position `at` (records count from the ring's creation).
    fn slot(at: u64) -> usize {
        usize::try_from(at % CAPACITY).unwrap_or(0).saturating_mul(WORDS)
    }

    fn is_empty(&self) -> bool {
        self.head.load(Ordering::Acquire) == self.tail.load(Ordering::Acquire)
    }

    fn is_full(&self) -> bool {
        self.head.load(Ordering::Relaxed).wrapping_sub(self.tail.load(Ordering::SeqCst)) >= CAPACITY
    }

    /// Writes one record, waiting for the drain while the ring is full. False when the stream was turned off during
    /// the wait (the record is not written).
    fn push(&self, record: [u64; WORDS]) -> bool {
        let mut counted = false;
        loop {
            let head = self.head.load(Ordering::Relaxed);
            let used = head.wrapping_sub(self.tail.load(Ordering::SeqCst));
            if used < CAPACITY {
                let first = Ring::slot(head);
                for (offset, word) in record.iter().enumerate() {
                    if let Some(cell) = self.words.get(first.saturating_add(offset)) {
                        cell.store(*word, Ordering::Relaxed);
                    }
                }
                self.head.store(head.wrapping_add(1), Ordering::Release);
                if used.saturating_add(1) == CAPACITY / 2 {
                    ask_drain(false);
                }
                return true;
            }
            ask_drain(!counted);
            counted = true;
            if !self.wait_for_space() {
                return false;
            }
        }
    }

    /// Waits until the ring has space or the stream is off; true when it has space.
    fn wait_for_space(&self) -> bool {
        let mut gate = lock(&self.gate);
        self.waiting.store(true, Ordering::SeqCst);
        while enabled() && self.is_full() {
            gate = self.space.wait_timeout(gate, Duration::from_millis(10)).unwrap_or_else(PoisonError::into_inner).0;
        }
        self.waiting.store(false, Ordering::SeqCst);
        enabled()
    }

    /// Wakes a waiting writer.
    fn wake(&self) {
        if self.waiting.load(Ordering::SeqCst) {
            let _gate = lock(&self.gate);
            self.space.notify_all();
        }
    }

    /// Moves the ring's records into `buf` and hands them to `sink` as one chunk.
    fn drain(&self, buf: &mut Vec<u8>, sink: &mut dyn FnMut(&TraceChunk<'_>)) {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if head == tail {
            return;
        }
        buf.clear();
        let base = self.base_us.load(Ordering::Relaxed);
        let mut at_us = base;
        let mut position = tail;
        while position != head {
            let first = Ring::slot(position);
            let mut record = [0u64; WORDS];
            for (offset, word) in record.iter_mut().enumerate() {
                *word = self.words.get(first.saturating_add(offset)).map_or(0, |cell| cell.load(Ordering::Relaxed));
            }
            at_us = advance(at_us, &record);
            for word in record {
                buf.extend_from_slice(&word.to_le_bytes());
            }
            position = position.wrapping_add(1);
        }
        self.base_us.store(at_us, Ordering::Relaxed);
        self.tail.store(head, Ordering::SeqCst);
        self.wake();
        sink(&TraceChunk { thread: self.serial, tid: self.tid, base_us: base, records: buf.as_slice() });
    }
}

/// The time after `record`, from the time before it.
fn advance(at_us: u64, record: &[u64; WORDS]) -> u64 {
    let [first, _, _, value] = *record;
    let dt = first & 0xFFFF_FFFF;
    let op = u8::try_from((first >> 56) & 0x0F).unwrap_or(u8::MAX);
    if op == TraceOp::Time.code() { value } else { at_us.saturating_add(dt) }
}

/// The writing side of the calling thread: its ring and the time of its last record.
struct Producer {
    ring: Arc<Ring>,
    last_us: u64,
}

impl Producer {
    /// A new ring for the calling thread, registered for the drain.
    fn new(now_us: u64) -> Producer {
        let (serial, tid) = crate::pulse::current()
            .map_or_else(|| (0, pg_platform::process::current_thread_id()), |p| (p.serial(), p.tid()));
        let ring = Arc::new(Ring::new(serial, tid, now_us));
        lock(&RINGS).push(Arc::clone(&ring));
        Producer { ring, last_us: now_us }
    }

    /// Writes one record at `now_us`.
    fn write(&mut self, op: TraceOp, code: u32, unit: Option<Unit>, value: u64, now_us: u64) {
        let mut dt = now_us.saturating_sub(self.last_us);
        if dt > u64::from(u32::MAX) {
            if !self.ring.push([tag_word(0, TraceOp::Time, 0, 0), 0, 0, now_us]) {
                dropped_on_stop();
                return;
            }
            dt = 0;
        }
        self.last_us = self.last_us.max(now_us);
        let (kind, a, b) = unit.map_or((0, 0, 0), Unit::parts);
        if !self.ring.push([tag_word(dt, op, code, kind), a, b, value]) {
            dropped_on_stop();
        }
    }
}

/// A record a writer gave up on: the stream was turned off while its ring was full, so the record is not written (the
/// stream is off, as the module notes say).
fn dropped_on_stop() {
    tracing::debug!("the trace stream was turned off while a ring was full: a record was not written");
}

/// The first word of a record: the delta in the low 32 bits, the tag in the high 32.
fn tag_word(dt: u64, op: TraceOp, code: u32, unit_kind: u8) -> u64 {
    let tag = (code & names::MAX_CODE) | (u32::from(op.code() & 0x0F) << 24) | (u32::from(unit_kind & 0x0F) << 28);
    (dt & 0xFFFF_FFFF) | (u64::from(tag) << 32)
}

thread_local! {
    /// The calling thread's writing side, made on its first record.
    static PRODUCER: RefCell<Option<Producer>> = const { RefCell::new(None) };
    /// Set on the thread that drains: its own trace calls are no-ops, so it never waits on itself.
    static DRAINER: Cell<bool> = const { Cell::new(false) };
}

/// Whether the trace stream is on.
pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Writes one record on the calling thread (nothing while the stream is off, or on the drain's thread).
pub(crate) fn emit(op: TraceOp, code: u32, unit: Option<Unit>, value: u64) {
    if !enabled() || DRAINER.try_with(Cell::get).unwrap_or(true) {
        return;
    }
    let now = clock::mono_us();
    // A thread at teardown has no producer: its record is not written, as on the drain's thread.
    PRODUCER
        .try_with(|producer| {
            let Ok(mut producer) = producer.try_borrow_mut() else { return };
            producer.get_or_insert_with(|| Producer::new(now)).write(op, code, unit, value, now);
        })
        .unwrap_or_default();
}

/// One trace record on the calling thread: `name` with `value`, tagged with the thread's current unit. A no-op while
/// the stream is off. When the thread's ring is full, waits for the drain (see the module notes).
pub fn trace(name: &'static str, value: u64) {
    if enabled() {
        emit(TraceOp::Event, names::code(name), current_unit(), value);
    }
}

/// One trace record on the calling thread: `name` with `value`, tagged with `unit` rather than the thread's current unit
/// (an event about a unit the thread is not working in: a folder offered, or a listing dropped, by the scan's look-ahead).
/// A no-op while the stream is off. When the thread's ring is full, waits for the drain (see the module notes).
pub fn trace_unit(name: &'static str, unit: Unit, value: u64) {
    if enabled() {
        emit(TraceOp::Event, names::code(name), Some(unit), value);
    }
}

/// Whether the trace stream is on: one relaxed load, for an emitter to skip the work of a record (an id to compute)
/// while it is off.
pub fn trace_enabled() -> bool {
    enabled()
}

/// Turns the trace stream on or off. Off releases every writer waiting on a full ring.
pub fn set_trace_enabled(on: bool) {
    ENABLED.store(on, Ordering::SeqCst);
    if !on {
        let rings: Vec<Arc<Ring>> = lock(&RINGS).clone();
        for ring in rings {
            let _gate = lock(&ring.gate);
            ring.space.notify_all();
        }
    }
}

/// Times a writer has waited on a full ring since the process started.
pub fn trace_waits() -> u64 {
    lock(&DEMAND).waits
}

/// Every interned name with its code: the names the trace records' codes refer to. The table only grows, so a drain
/// that writes it after its chunks has every code its chunks used.
pub fn trace_names() -> Vec<(u32, &'static str)> {
    names::all()
}

/// Blocks the drain thread until a writer asks for a drain (a ring is half full or a writer waits), or `timeout` passes,
/// whichever comes first. The request is consumed here: the drain that follows takes what the writers have written.
pub fn wait_traces(timeout: Duration) {
    let deadline = Instant::now() + timeout;
    let mut demand = lock(&DEMAND);
    while !demand.wanted {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else { break };
        demand = WANTED_SIGNAL.wait_timeout(demand, left).unwrap_or_else(PoisonError::into_inner).0;
    }
    demand.wanted = false;
}

/// Asks the drain to run now, and counts a writer that begins to wait for it (`waits`).
fn ask_drain(waits: bool) {
    {
        let mut demand = lock(&DEMAND);
        demand.wanted = true;
        demand.waits += u64::from(waits);
    }
    WANTED_SIGNAL.notify_all();
}

/// One thread's drained records: a run of [`TRACE_RECORD_BYTES`]-byte records in the order the thread wrote them.
#[derive(Debug, Clone, Copy)]
pub struct TraceChunk<'a> {
    /// The writing thread's pulse serial ([`Pulse::serial`](crate::Pulse::serial)).
    pub thread: u64,
    /// The writing thread's OS id.
    pub tid: u64,
    /// The absolute time (µs since the [`mono_ms`](crate::mono_ms) anchor) the first record's delta counts from.
    pub base_us: u64,
    /// The records.
    pub records: &'a [u8],
}

impl TraceChunk<'_> {
    /// The chunk's records, decoded.
    pub fn decode(&self) -> TraceRecords<'_> {
        decode_trace(self.records, self.base_us)
    }
}

/// Drains every thread's ring into `sink`, one chunk per ring that has records. Called by the subscriber's drain
/// thread; the calling thread becomes the drain's thread for good (its own trace calls are no-ops from then on). Rings
/// of threads that ended are dropped once drained.
pub fn drain_traces(sink: &mut dyn FnMut(&TraceChunk<'_>)) {
    // A thread at teardown cannot become the drainer; it then drains like any other.
    DRAINER.try_with(|drainer| drainer.set(true)).unwrap_or_default();
    let mut buf = lock(&DRAIN);
    let rings: Vec<Arc<Ring>> = {
        let mut rings = lock(&RINGS);
        // A ring only the registry holds belongs to a thread that ended.
        rings.retain(|ring| Arc::strong_count(ring) > 1 || !ring.is_empty());
        rings.clone()
    };
    for ring in rings {
        ring.drain(&mut buf, sink);
    }
}

/// One decoded trace record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraceRecord {
    /// The record's absolute time, µs since the [`mono_ms`](crate::mono_ms) anchor.
    pub mono_us: u64,
    /// What the record says.
    pub op: TraceOp,
    /// The name code ([`trace_names`]; 0 for the link records).
    pub name: u32,
    /// The unit the record is tagged with.
    pub unit: Option<Unit>,
    /// The op's value.
    pub value: u64,
}

/// The records of a run of trace bytes (see [`decode_trace`]).
#[derive(Debug, Clone)]
pub struct TraceRecords<'a> {
    bytes: &'a [u8],
    at_us: u64,
}

/// Decodes a run of records written after the time `base_us` (a [`TraceChunk`]'s records and base). Time records are
/// applied, not yielded; a record of an op this version does not know is skipped (its delta still counts); a trailing
/// partial record is ignored.
pub fn decode_trace(bytes: &[u8], base_us: u64) -> TraceRecords<'_> {
    TraceRecords { bytes, at_us: base_us }
}

impl Iterator for TraceRecords<'_> {
    type Item = TraceRecord;

    fn next(&mut self) -> Option<TraceRecord> {
        loop {
            let (raw, rest) = self.bytes.split_first_chunk::<TRACE_RECORD_BYTES>()?;
            self.bytes = rest;
            let mut record = [0u64; WORDS];
            for (index, word) in record.iter_mut().enumerate() {
                let start = index.saturating_mul(8);
                *word = raw
                    .get(start..start.saturating_add(8))
                    .and_then(|b| <[u8; 8]>::try_from(b).ok())
                    .map_or(0, u64::from_le_bytes);
            }
            self.at_us = advance(self.at_us, &record);
            let [first, unit, unit2, value] = record;
            let tag = u32::try_from(first >> 32).unwrap_or(0);
            let Some(op) = u8::try_from((tag >> 24) & 0x0F).ok().and_then(TraceOp::of_code) else { continue };
            if op == TraceOp::Time {
                continue;
            }
            let kind = u8::try_from(tag >> 28).unwrap_or(0);
            return Some(TraceRecord {
                mono_us: self.at_us,
                op,
                name: tag & names::MAX_CODE,
                unit: Unit::from_parts(kind, unit, unit2),
                value,
            });
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Serialises the tests that switch the process-wide stream on.
    static STREAM: Mutex<()> = Mutex::new(());

    /// The stream switched on for one test: serialised with the other stream tests, and switched off again when the
    /// guard drops (also when the test fails), so a writer in another test never waits on a stream nobody drains.
    pub(crate) struct Stream {
        _serial: MutexGuard<'static, ()>,
    }

    impl Stream {
        pub(crate) fn on() -> Stream {
            let serial = lock(&STREAM);
            set_trace_enabled(true);
            Stream { _serial: serial }
        }

        /// The stream stays off for the test (still serialised with the others).
        pub(crate) fn off() -> Stream {
            let serial = lock(&STREAM);
            set_trace_enabled(false);
            Stream { _serial: serial }
        }
    }

    impl Drop for Stream {
        fn drop(&mut self) {
            set_trace_enabled(false);
        }
    }

    #[test]
    fn a_record_round_trips_through_its_bytes() {
        let mut buf = Vec::new();
        let records = [
            [tag_word(5, TraceOp::Event, 7, 1), 42, 0, 9],
            [tag_word(0, TraceOp::Time, 0, 0), 0, 0, 1_000_000_000_000],
            [tag_word(3, TraceOp::UnitEnd, 8, 2), 4, 5, 77],
        ];
        for record in records {
            for word in record {
                buf.extend_from_slice(&word.to_le_bytes());
            }
        }
        let decoded: Vec<TraceRecord> = decode_trace(&buf, 100).collect();
        assert_eq!(decoded.len(), 2, "the time record is applied, not yielded");
        assert_eq!(
            decoded[0],
            TraceRecord { mono_us: 105, op: TraceOp::Event, name: 7, unit: Some(Unit::File(42)), value: 9 }
        );
        assert_eq!(decoded[1].mono_us, 1_000_000_000_003);
        assert_eq!(decoded[1].unit, Some(Unit::Identity { volume: 4, file_ref: 5 }));
        assert_eq!(decoded[1].op, TraceOp::UnitEnd);
    }

    #[test]
    fn a_full_ring_makes_the_writer_wait_and_loses_nothing() {
        let stream = Stream::on();
        let total = u64::try_from(RING_RECORDS * 3).unwrap();
        let waits_before = trace_waits();
        let writer = std::thread::spawn(move || {
            for i in 0..total {
                trace("trace.test.full", i);
            }
            crate::pulse::current().map(|p| p.serial())
        });
        // A slow drain: it waits until the writer has filled its ring before taking anything.
        let drained = std::thread::spawn(move || {
            let mut values: Vec<u64> = Vec::new();
            let mut serial = None;
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            while values.len() < usize::try_from(total).unwrap() && std::time::Instant::now() < deadline {
                wait_traces(Duration::from_millis(50));
                std::thread::sleep(Duration::from_millis(20));
                drain_traces(&mut |chunk| {
                    for record in chunk.decode() {
                        if record.op == TraceOp::Event && names::name(record.name) == Some("trace.test.full") {
                            serial = Some(chunk.thread);
                            values.push(record.value);
                        }
                    }
                });
            }
            (values, serial)
        });
        let writer_serial = writer.join().unwrap();
        let (values, serial) = drained.join().unwrap();
        drop(stream);
        assert_eq!(serial, writer_serial);
        assert_eq!(values, (0..total).collect::<Vec<u64>>(), "every record, in order");
        assert!(trace_waits() > waits_before, "the writer waited on its full ring");
    }

    #[test]
    fn nothing_is_written_while_the_stream_is_off() {
        let _stream = Stream::off();
        let written = std::thread::spawn(|| {
            trace("trace.test.off", 1);
            PRODUCER.with(|p| p.borrow().is_some())
        })
        .join()
        .unwrap();
        assert!(!written, "no ring is made while the stream is off");
    }
}
