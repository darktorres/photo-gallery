//! The shape every pass over the originals shares: files read in the given (on-disk) order with a few
//! reads in flight, processed on a CPU pool, results handed to one writer on the calling thread.
//!
//! Reads go to the disk in list order from `readers` threads at once. ≥ 8 reads in flight let
//! the drive reorder them and reach sequential speed even in path order, and sparse reads only speed up with
//! queue depth.
//!
//! What bounds the files in flight (read, waiting, or being processed) is their count (`Options::slots`), never their
//! bytes: the app is for heavy users, and a pass holds whatever its files in flight take (no memory cap, by decision).
//! Every file is read into a buffer from a pool of at most that many buffers, and handed back once processed. Readers
//! wait while every slot is taken, so they stay a bounded number of files ahead of the workers, and the buffers are
//! reused from file to file: a pass makes about `slots` of them, whatever its length.
//!
//! The readers are started up to their most (`Readers::max`, no more than the pass has items), and a gate lets a number
//! of them claim items (`crate::gate`): all of them for a fixed count, and for a tuned one (`Readers::Auto`) the
//! target a sampler thread sets each window from the pass's meters, through the lane's tuner (`crate::tuner`). The files
//! are opened and read through `Options::source` (`crate::source`), the system's files by default.
//!
//! The feed is read on a thread of its own (`pipeline-feed`), a page ahead of the readers: it fetches the next page while
//! fewer than a page's worth of items wait to be claimed, so the queue holds at most two pages, and a reader claims an
//! item under a lock held for a pop. A page that takes long (the hashes' owed set, built and sorted before its first item,
//! D-2 of `docs/plans/IMPORT_TRACING_PLAN.md`) is the feed thread's own step (`feed.page`), and the readers wait for it
//! marked idle (`pipeline.claim_wait`, reason `feed`), never on a lock held across a page.
//!
//! What a pass records (the plan's §3.4): `pipeline.start` (its configuration), a `pipeline.window` and a
//! `pipeline.window.state` record every [`WINDOW_EVERY`] for every pass, tuned or not (the clocks' deltas over the window,
//! the queues, the oldest read, work and flush with their files, the gate and the tuner's decisions), and at its end
//! `pipeline.report` with `pipeline.report.io` and `pipeline.report.feed` (a `tracing` event holds at most 32 fields, so a
//! record of more is split). Each stage of each item is a step on its thread (`pipeline.read`, `pipeline.work`,
//! `pipeline.flush`, ...), each file's read and work a unit (`pg_span::Unit`) when its feed names one ([`Feed::unit`]), and
//! the pass's span gets live counters (items, bytes, failed) and a flow balance (`pipeline.given` = `pipeline.ran` +
//! `pipeline.stopped`).

use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::num::NonZeroUsize;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

// crossbeam-channel rather than std::sync::mpsc: the readers and workers share one receiver each (`raw_rx.clone()`), and
// std's `Receiver` cannot be cloned. Every one-to-one handoff elsewhere in the workspace uses std::sync::mpsc.
use crossbeam_channel::{Receiver, SendError, Sender, TrySendError, bounded, unbounded};
use pg_model::bytes::ByteUnits;
use pg_model::containers::OptionExt as _;
use pg_model::meter::{Counter, Gauge, Peak, Share};
use pg_model::num::count_u64;
use pg_platform::native::NativePath;
use pg_platform::priority::{self, Priority};
use pg_span::Counts as _;
use pg_spill::SpillDir;
use pg_spill::reorder::ReorderSpill;

use crate::control::Control;
use crate::failure::{ChangedWhileRead, Class, Failed};
use crate::gate::{PARK, ReaderGate};
use crate::panics;
use crate::source::{Access, FileSource, Metered, OsFiles, ReadSeek};
use crate::tuner::{Decision, Reason, Sample, Tuner};

/// How often every pass writes its `pipeline.window` records, tuned or not.
pub const WINDOW_EVERY: Duration = Duration::from_secs(30);

/// A file whose read (on a reader) or work (on a worker) takes this long is an outlier: its unit is reported
/// (`pipeline.read.slow`, `pipeline.work.slow`) with its steps.
const OUTLIER_MS: u32 = 2_000;

/// The bytes a whole read asks of the file at a time: the reader ticks between them, so a large file's read shows
/// movement, and its reads are counted.
const READ_CHUNK: u64 = 4 * u64::MIB;

// The steps of a pass's threads (`pg_span::Class`). Exclusive steps partition a thread's time; nested ones are inside one.
/// The feed thread: one page of the feed (items: the items it yielded).
const FEED_PAGE: pg_span::Class = pg_span::Class::step("feed.page");
/// The feed thread: waiting while the queue holds a page's worth of items (idle).
const FEED_WAIT: pg_span::Class = pg_span::Class::step("pipeline.feed_wait");
/// The rows the feed's pages examined, for a feed that says ([`Feed::examined`]).
const FEED_EXAMINED: pg_span::Class = pg_span::Class::flow("feed.examined");
/// A reader: waiting for the feed to give an item (idle, reason `feed`).
const CLAIM_WAIT: pg_span::Class = pg_span::Class::step("pipeline.claim_wait");
/// A reader: one file's read, from its claim to its hand-over (the pool's waits in it are idle). A unit class.
const READ_STEP: pg_span::Class = pg_span::Class::step("pipeline.read").outlier_ms(OUTLIER_MS);
/// A reader: the open of a file, in its read.
const OPEN_STEP: pg_span::Class = pg_span::Class::nested("pipeline.open");
/// A reader: the bytes read from a file, in its read (items: bytes).
const DISK_STEP: pg_span::Class = pg_span::Class::nested("pipeline.disk");
/// A reader: a gather (items: the bytes it gave), with its I/O and its parse.
const GATHER_STEP: pg_span::Class = pg_span::Class::nested("pipeline.gather");
const GATHER_DISK: pg_span::Class = pg_span::Class::nested("pipeline.gather_disk");
const GATHER_PARSE: pg_span::Class = pg_span::Class::nested("pipeline.gather_parse");
/// A gather that gave nothing, so the file was read whole after it.
const GATHER_FALLBACK: pg_span::Class = pg_span::Class::flow("pipeline.gather_fallback");
/// A reader: making room in a buffer for a file.
const ALLOC_STEP: pg_span::Class = pg_span::Class::nested("pipeline.alloc");
/// A reader: waiting for its item's turn in the pool, or for a free slot (idle).
const ORDER_WAIT: pg_span::Class = pg_span::Class::nested("pipeline.pool_order_wait");
const CAPACITY_WAIT: pg_span::Class = pg_span::Class::nested("pipeline.pool_capacity_wait");
/// A worker: setting up its state (and again after a panic).
const INIT_STEP: pg_span::Class = pg_span::Class::step("pipeline.init");
/// A worker: one file's processing. A unit class.
const WORK_STEP: pg_span::Class = pg_span::Class::step("pipeline.work").outlier_ms(OUTLIER_MS);
/// A worker: one streamed item's processing, which reads its own file (a video): its I/O is in it. A unit class.
const STREAMED_STEP: pg_span::Class = pg_span::Class::step("pipeline.streamed").outlier_ms(OUTLIER_MS);
/// The sink: one result's delivery (for a batched pass, its count and keeping, with the hand-over in it).
const SINK_STEP: pg_span::Class = pg_span::Class::step("pipeline.sink");
/// The sink of a batched pass: waiting for the writer to take a batch (idle).
const HANDOVER_WAIT: pg_span::Class = pg_span::Class::nested("pipeline.handover_wait");
/// The writer: one batch's flush (items: the batch's results).
const FLUSH_STEP: pg_span::Class = pg_span::Class::step("pipeline.flush");
/// The calling thread of a batched pass: the last hand-over and the writer's end.
const DRAIN_STEP: pg_span::Class = pg_span::Class::step("pipeline.drain");
/// The flows of a pass: every item the feed gave is sunk, ran or stopped (checked at the span's close).
const GIVEN: pg_span::Class = pg_span::Class::flow("pipeline.given");
const RAN: pg_span::Class = pg_span::Class::flow("pipeline.ran");
const STOPPED: pg_span::Class = pg_span::Class::flow("pipeline.stopped");
const GIVEN_PARTS: &[&str] = &[RAN.name, STOPPED.name];

/// How many threads read a pass's files.
#[derive(Clone)]
pub enum Readers {
    /// This many, from start to end: the crop's jobs, the tests, and a developer's pinned run.
    Fixed(NonZeroUsize),
    /// As many as the lane's tuner finds best on its drive, up to `Tuning::max`.
    Auto(Tuning),
}

impl Readers {
    /// The most readers the pass starts: what its slots are sized by.
    pub fn max(&self) -> NonZeroUsize {
        match self {
            Readers::Fixed(n) => *n,
            Readers::Auto(tuning) => tuning.max,
        }
    }
}

/// What a tuned pass needs: its bound, its lane's tuner (one per drive and pass kind, kept across passes), and who is
/// told when the target changes.
#[derive(Clone)]
pub struct Tuning {
    /// The most readers.
    pub max: NonZeroUsize,
    /// The lane's tuner for this pass kind.
    pub tuner: Arc<Mutex<Tuner>>,
    /// Told each change of the target, with the decision (the lane's progress, and the dev-mode log).
    pub on_change: Option<Arc<dyn Fn(Decision) + Send + Sync>>,
}

/// How a pipeline runs: how many threads read and how many process, and how much is in flight at once. Every count is
/// typed so that no caller can build a pool with none of them: zero can't be written, and the slots have a maximum.
#[derive(Clone)]
pub struct Options {
    /// The threads that read the files: a fixed count, or a tuned one.
    pub readers: Readers,
    /// The threads that process the files.
    pub workers: NonZeroUsize,
    /// The files in flight at most: being read, read and waiting for a worker, or being processed. A file a worker
    /// opens itself (a video) counts only while it waits. [`Options::slots`] by default.
    pub slots: Slots,
    /// The order the results reach the sink in, for a feed run by [`run_feed`] or [`batched_feed`]. The slice forms
    /// [`run`] and [`batched`] ignore it and always deliver as the results complete.
    pub order: Order,
    /// Thread priority of the readers and workers (a `Priority`). Below normal keeps the app's own threads
    /// (the UI, thumbnails on screen) ahead of a background pass.
    pub priority: Priority,
    /// Where the files are opened and read: the system's files ([`OsFiles`]), or a test's source.
    pub source: Arc<dyn FileSource>,
}

/// The reads in flight of a pipeline (`Options::new`), and the default the other pools are sized by.
pub const READERS: NonZeroUsize = NonZeroUsize::MIN.saturating_add(7);

/// The most files a pass holds in flight ([`Slots`]). The pool makes room for that many buffers up front
/// (`Vec::with_capacity`), so a larger count would be a large allocation for nothing: the default for 8 readers and
/// 128 workers is 264.
pub const MAX_SLOTS: usize = 1 << 16;

/// The most workers the default options take, whatever the CPU count: their default slots (`READERS + 2 × workers`)
/// then stay below [`MAX_SLOTS`].
const MAX_DEFAULT_WORKERS: NonZeroUsize = NonZeroUsize::MIN.saturating_add(4095);

/// The logical CPU count the platform cannot say, as the pools are sized by it then.
const CPUS_IF_UNKNOWN: NonZeroUsize = NonZeroUsize::MIN.saturating_add(3);

/// The logical CPUs the pools are sized by: `available_parallelism`, or [`CPUS_IF_UNKNOWN`] if it cannot say.
fn logical_cpus() -> NonZeroUsize {
    std::thread::available_parallelism().unwrap_or(CPUS_IF_UNKNOWN)
}

/// The logical CPUs the pools are sized by (see `logical_cpus`).
pub fn cpus() -> usize {
    logical_cpus().get()
}

/// The workers of the default options: a worker per logical CPU, at most 4096.
pub fn default_workers() -> NonZeroUsize {
    logical_cpus().min(MAX_DEFAULT_WORKERS)
}

/// Why reader and worker counts make no [`Options`] ([`Options::sized`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeRefused {
    /// The files in flight they make (`readers + 2 × workers`) are more than [`MAX_SLOTS`].
    TooManySlots,
}

impl std::fmt::Display for SizeRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SizeRefused::TooManySlots => write!(f, "more than {MAX_SLOTS} files in flight"),
        }
    }
}

impl std::error::Error for SizeRefused {}

/// A count of files in flight: at least one, and at most [`MAX_SLOTS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Slots(NonZeroUsize);

impl Slots {
    /// `n` slots, or `None` for zero or more than [`MAX_SLOTS`].
    pub fn new(n: usize) -> Option<Slots> {
        if n > MAX_SLOTS {
            return None;
        }
        NonZeroUsize::new(n).map(Slots)
    }

    /// The count.
    pub fn get(self) -> usize {
        self.0.get()
    }
}

impl Options {
    /// [`READERS`] reads in flight, a worker per logical CPU (at most 4096), and their [`Options::slots`].
    #[expect(clippy::expect_used, reason = "8 readers and at most 4096 workers make 8200 slots, under MAX_SLOTS")]
    pub fn new(priority: Priority) -> Options {
        Options::sized(Readers::Fixed(READERS), default_workers(), priority).expect("the default counts fit")
    }

    /// `readers` and `workers`, with the [`Options::slots`] that follow from them (from the readers' most, for a tuned
    /// count), reading the system's files, or why they are refused: more slots than [`MAX_SLOTS`]. Nothing is clamped.
    pub fn sized(readers: Readers, workers: NonZeroUsize, priority: Priority) -> Result<Options, SizeRefused> {
        let most = readers.max();
        Ok(Options {
            readers,
            workers,
            slots: Options::slots(most, workers).ok_or(SizeRefused::TooManySlots)?,
            order: Order::Completion,
            priority,
            source: Arc::new(OsFiles),
        })
    }

    /// The default count of files in flight: one per read, and two per worker (the one it processes and the next,
    /// so that it doesn't wait for the disk). As fast as no bound by count (24 MP JPEGs on the HDD,
    /// 8 readers and 12 workers: 273 MB/s with 32 slots, or 56, or unbounded; 271 with 20). `None` past [`MAX_SLOTS`].
    pub fn slots(readers: NonZeroUsize, workers: NonZeroUsize) -> Option<Slots> {
        Slots::new(workers.get().checked_mul(2)?.checked_add(readers.get())?)
    }
}

/// How an item is read, as `read` says.
#[derive(Clone, Copy, Debug)]
pub enum Read {
    /// Whole, from the path `read` wrote into the reader's buffer ([`NativePath::set`]): `process` gets its bytes.
    File,
    /// Not by the pipeline: `process` gets no bytes and opens the file itself (a video, which is streamed, not
    /// loaded). `bytes` is what it counts as read (the file's size, or 0 for a part of it).
    Streamed {
        /// The bytes the file counts as read in the pass's progress.
        bytes: u64,
    },
    /// What `gather` makes of the file, read by it (it seeks where it needs to, and returns the bytes `process` gets: a
    /// JPEG's header, a PNG's chunks without its image data). `hint` is how many bytes it is expected to need: the room
    /// its buffer is given before `gather` runs. A file no longer than `hint` is read whole, and so is one `gather` gives
    /// nothing for (`None`, or a panic). An error of `gather` is the file's read error.
    Gather {
        /// How many bytes `gather` is expected to need.
        hint: usize,
        /// Reads the bytes `process` gets from the file, seeking where it needs to: through the source's reader
        /// ([`ReadSeek`]), so any source serves a gather as it serves a whole read.
        gather: fn(&mut dyn ReadSeek) -> std::io::Result<Option<Vec<u8>>>,
    },
}

/// What a worker sends back to the sink: an item with its result and the bytes it counts as read; an item a stopped pass
/// did not run, unrun; or the error of a setup that failed (or panicked), after which the worker stops.
enum Outcome<I, R> {
    Ran { index: usize, item: I, result: Result<R, Failed>, read: usize },
    Stopped { index: usize, item: I },
    SetupFailed(Failed),
}

/// A message of one of the pass's queues, with its place in the queue's gauge. The place is taken before the send, so
/// the receiver never gives back one that is not yet counted, and it goes with the message: it is given back when the
/// message is received, refused by a queue nobody reads, or dropped with the queue. The gauge so counts the messages
/// that wait in a send too, and can pass the queue's size by the number of its senders.
struct Queued<'a, T> {
    message: T,
    /// Held for its drop, which gives the place back.
    _place: Share<'a>,
}

impl<'a, T> Queued<'a, T> {
    /// `message`, with a place in the queue `gauge` counts.
    fn new(gauge: &'a Gauge, message: T) -> Queued<'a, T> {
        Queued { message, _place: gauge.share(1) }
    }

    /// The message, out of the queue: its place is given back.
    fn leave(self) -> T {
        self.message
    }
}

/// Where a pass's threads spend their time: nanoseconds per stage, summed over the threads of the stage, and what the
/// readers read. Every meter is a relaxed atomic: a statistic, which no other memory is ordered by. The sampler of a
/// tuned pass reads their differences each window; the pipeline report reads their totals.
///
/// The clocks are kept apart so that each is one thing: a reader's `read` is its whole time per file, of which `open` and
/// `disk` are at the source, `parse` is a gather's own work on the bytes, `alloc` is the buffer's growth, and the pool's
/// waits are the pool's (`Pool::order_wait`, `Pool::capacity_wait`); a worker's `work` is a file it was handed the bytes
/// of, and `streamed` an item it read itself (a video's probe or hash, disk I/O included); the sink's `sink` leaves out
/// its wait for the writer (`handover_wait`).
#[derive(Default)]
struct Timing {
    /// Readers: reading a file, including its turn in the pool.
    read: Clock,
    /// Readers: handing a read file on, which waits while the workers are behind.
    read_send: Clock,
    /// Readers: the time they were let through by the gate, summed: over the wall time, the active readers on average.
    active: Clock,
    /// Readers: the time at the source, around the opens and the reads only (no wait for the pool, no gather's parse).
    disk: Clock,
    /// Readers: of `disk`, the opens.
    open: Clock,
    /// Readers: a gather's work on the bytes it read (its time less its reads and seeks).
    parse: Clock,
    /// Readers: making room in a buffer.
    alloc: Clock,
    /// Readers: waiting for the feed to give an item.
    claim_wait: Clock,
    /// Readers: parked at the gate, and the times they parked (the gate's own meters, copied in as the readers end).
    gate_wait: Clock,
    gate_parks: Counter,
    /// Readers: the files read at the source (not a streamed one), and their bytes.
    reads: Counter,
    bytes: Counter,
    /// Readers: the streamed items (read by the worker itself), and the bytes they count as read.
    streamed_items: Counter,
    streamed_bytes: Counter,
    /// Readers: the gathers that gave nothing, so the file was read whole after them.
    gather_fallbacks: Counter,
    /// Readers: the reads that failed, by where: the open, the read, or a whole read whose length changed.
    open_failed: Counter,
    read_failed: Counter,
    changed: Counter,
    /// Workers: waiting for a read file.
    work_wait: Clock,
    /// Workers: waiting for a CPU permit, when the run's lanes share the cores.
    permit_wait: Clock,
    /// Workers: processing a file read by the readers.
    work: Clock,
    /// Workers: processing a streamed item, which reads its own file.
    streamed: Clock,
    /// Workers: setting up their state.
    init: Clock,
    /// Workers: handing a result on, which waits while the sink is behind.
    work_send: Clock,
    /// The sink: waiting for a result.
    sink_wait: Clock,
    /// The sink: its own work per result (for [`batched`], counting and keeping), its wait for the writer left out.
    sink: Clock,
    /// The sink of [`batched`]: waiting for the writer to take a batch.
    handover_wait: Clock,
    /// The writer of [`batched`]: waiting for a batch.
    write_wait: Clock,
    /// The writer of [`batched`]: flushing a batch.
    write: Clock,
    /// The writer of [`batched`]: the batches flushed, and the `mono_ms` the one in flush began at (0: none).
    flushes: Counter,
    flush_since: AtomicU64,
    /// The feed thread: the pages read, the rows they examined (a feed that says), the items they gave, and its waits
    /// while the queue was full.
    pages: Counter,
    examined: Counter,
    yielded: Counter,
    feed_wait: Clock,
    /// The sink: the items it was given, by outcome: ran (and of those, failed, by class), or stopped.
    processed: Counter,
    failed: Counter,
    failed_panic: Counter,
    failed_read: Counter,
    failed_data: Counter,
    failed_other: Counter,
    stopped: Counter,
    /// The queues now: read files waiting for a worker and results waiting for the sink, each with those in a send
    /// ([`Queued`]), and results kept by a batched pass's sink for the writer.
    raw_queued: Gauge,
    res_queued: Gauge,
    kept: Gauge,
    /// The sink of an [`Order::Index`] pass: the most places its ring of held rows had ([`Ordered`]).
    ring_peak: Peak,
    /// The CPU permits free and in all, as the last grant saw them (none when the run does not share its CPU). Each
    /// worker stores the whole reading, so the last one stands.
    permits_free: AtomicU64,
    permits: AtomicU64,
    /// What the tuner did over the pass, for a tuned one.
    tuned: Mutex<Option<Tuned>>,
}

/// A tuned pass's readers over its run, for the pipeline report.
#[derive(Clone, Copy, Debug)]
struct Tuned {
    /// The target at the end, and the lowest and highest it had.
    chosen: usize,
    min: usize,
    max: usize,
    /// The last decision's reason.
    reason: Reason,
    /// The changes of target and the probes in this pass.
    changes: u64,
    probes: u64,
}

/// The time a stage took, summed over its threads.
#[derive(Default)]
struct Clock(Counter);

impl Clock {
    /// Adds the time since `since`.
    fn add(&self, since: Instant) {
        self.add_time(since.elapsed());
    }

    /// Adds `time`.
    fn add_time(&self, time: Duration) {
        self.0.add(u64::try_from(time.as_nanos()).unwrap_or(u64::MAX));
    }

    /// The time added so far, in milliseconds.
    fn ms(&self) -> f64 {
        ms(self.nanos())
    }

    fn nanos(&self) -> u64 {
        self.0.get()
    }

    /// The time added so far, in seconds.
    fn secs(&self) -> f64 {
        Duration::from_nanos(self.nanos()).as_secs_f64()
    }
}

/// Adds a reader's time through the gate to [`Timing::active`] when dropped: a guard, so each `break` of the reader's
/// loop counts its time too.
struct Active<'a> {
    clock: &'a Clock,
    since: Instant,
}

impl<'a> Active<'a> {
    fn new(clock: &'a Clock) -> Active<'a> {
        Active { clock, since: Instant::now() }
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.clock.add(self.since);
    }
}

/// When each reader's read in flight began, in nanoseconds since the pass's start plus one (0: none), so the sampler sees
/// the age of the oldest read before it completes: a stall is then not one window's late surprise. With it, the unit of the
/// item (its file id, [`unit_number`]; 0 for an item of no unit), so the window names the file.
struct Flight {
    epoch: Instant,
    starts: Vec<AtomicU64>,
    units: Vec<AtomicU64>,
}

impl Flight {
    fn new(readers: usize) -> Flight {
        Flight {
            epoch: Instant::now(),
            starts: (0..readers).map(|_| AtomicU64::new(0)).collect(),
            units: (0..readers).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    fn since_epoch(&self, at: Instant) -> u64 {
        u64::try_from(at.saturating_duration_since(self.epoch).as_nanos()).unwrap_or(u64::MAX)
    }

    /// Reader `id` began a read of the item of unit `unit` now.
    fn begin(&self, id: usize, unit: u64) {
        if let Some(slot) = self.units.get(id) {
            slot.store(unit, Ordering::Relaxed);
        }
        if let Some(start) = self.starts.get(id) {
            start.store(self.since_epoch(Instant::now()).saturating_add(1), Ordering::Relaxed);
        }
    }

    /// Reader `id` has no read in flight.
    fn end(&self, id: usize) {
        if let Some(start) = self.starts.get(id) {
            start.store(0, Ordering::Relaxed);
        }
    }

    /// The age of the oldest read in flight at `now` (0: none), and its item's unit (0: none or no unit).
    fn oldest(&self, now: Instant) -> (u64, u64) {
        let now = self.since_epoch(now).saturating_add(1);
        self.starts
            .iter()
            .zip(&self.units)
            .map(|(start, unit)| (start.load(Ordering::Relaxed), unit))
            .filter(|&(start, _)| start > 0)
            .map(|(start, unit)| (now.saturating_sub(start), unit.load(Ordering::Relaxed)))
            .max_by_key(|&(age, _)| age)
            .unwrap_or((0, 0))
    }
}

/// The number a unit is named by in a window's record: a file's or a folder's id, a batch's number, a worker listing's
/// key hash, or an identity's file reference.
fn unit_number(unit: &pg_span::Unit) -> u64 {
    match unit {
        pg_span::Unit::File(n)
        | pg_span::Unit::Folder(n)
        | pg_span::Unit::Batch(n)
        | pg_span::Unit::Listing(n)
        | pg_span::Unit::Other(n) => *n,
        pg_span::Unit::Identity { file_ref, .. } => *file_ref,
    }
}

impl Timing {
    /// Logs the pass's stage times as one `pipeline.report` event, in the span the pass runs in: each stage's busy and
    /// waiting shares of the pass's wall time, and the time the user paused it. The readers' shares are of their time
    /// through the gate (their time-weighted active count), and a tuned pass adds what its tuner chose. A pass with a
    /// writer also reports the writer's stage. `verdict` is the stage the pass was busiest in ([`busiest_stage`]). `items`
    /// is the items processed (sunk as run); `failed` and `stopped` are the others' counts.
    ///
    /// Two records follow it (a `tracing` event holds at most 32 fields): `pipeline.report.io`, the totals of the clocks
    /// and what was read, and `pipeline.report.feed`, the feed's pages and the waits for it, the failures by class, and
    /// the most places the ring of an [`Order::Index`] pass had (0 for another).
    fn report(&self, wall: Duration, paused: Duration, opts: &Options, writer: bool, ok: bool) {
        self.report_shares(wall, paused, opts, writer, ok);
        tracing::info!(
            reads = self.reads.get(),
            bytes = self.bytes.get(),
            streamed = self.streamed_items.get(),
            streamed_bytes = self.streamed_bytes.get(),
            read_ms = self.read.ms(),
            open_ms = self.open.ms(),
            disk_ms = self.disk.ms(),
            parse_ms = self.parse.ms(),
            alloc_ms = self.alloc.ms(),
            gather_fallbacks = self.gather_fallbacks.get(),
            work_ms = self.work.ms(),
            streamed_ms = self.streamed.ms(),
            init_ms = self.init.ms(),
            permit_wait_ms = self.permit_wait.ms(),
            sink_ms = self.sink.ms(),
            handover_wait_ms = self.handover_wait.ms(),
            write_ms = self.write.ms(),
            write_wait_ms = self.write_wait.ms(),
            flushes = self.flushes.get(),
            "pipeline.report.io"
        );
        tracing::info!(
            pages = self.pages.get(),
            examined = self.examined.get(),
            yielded = self.yielded.get(),
            feed_wait_ms = self.feed_wait.ms(),
            claim_wait_ms = self.claim_wait.ms(),
            gate_wait_ms = self.gate_wait.ms(),
            gate_parks = self.gate_parks.get(),
            processed = self.processed.get(),
            failed = self.failed.get(),
            failed_panic = self.failed_panic.get(),
            failed_read = self.failed_read.get(),
            failed_data = self.failed_data.get(),
            failed_other = self.failed_other.get(),
            open_failed = self.open_failed.get(),
            read_failed = self.read_failed.get(),
            changed_while_read = self.changed.get(),
            stopped = self.stopped.get(),
            ring_peak = self.ring_peak.get(),
            "pipeline.report.feed"
        );
    }

    /// The `pipeline.report` record itself: the stages' shares (see [`Timing::report`]).
    fn report_shares(&self, wall: Duration, paused: Duration, opts: &Options, writer: bool, ok: bool) {
        let items = self.processed.get();
        let secs = wall.as_secs_f64().max(1e-9);
        let count = |n: usize| f64::from(u32::try_from(n).unwrap_or(u32::MAX));
        let pct = |c: &Clock, threads: usize| 100.0 * c.secs() / (count(threads.max(1)) * secs);
        let active = self.active.secs().max(1e-9);
        let of_active = |c: &Clock| 100.0 * c.secs() / active;
        let reads = self.reads.get();
        let disk_ms = if reads == 0 { 0.0 } else { self.disk.secs() * 1e3 / pg_model::num::size(reads) };
        let workers = opts.workers.get();
        let readers_busy = of_active(&self.read);
        let workers_busy = pct(&self.work, workers);
        let sink_busy = pct(&self.sink, 1);
        let writer_busy = writer.then(|| pct(&self.write, 1));
        let writer_wait = writer.then(|| pct(&self.write_wait, 1));
        let tuned = *self.tuned.lock().unwrap_or_else(PoisonError::into_inner);
        let verdict = busiest_stage(readers_busy, workers_busy, sink_busy, writer_busy);
        tracing::info!(
            wall_ms = wall.as_secs_f64() * 1e3,
            items = items,
            failed = self.failed.get(),
            stopped = self.stopped.get(),
            readers = opts.readers.max().get(),
            readers_avg = self.active.secs() / secs,
            workers = workers,
            readers_busy_pct = readers_busy,
            readers_handing_pct = of_active(&self.read_send),
            disk_ms_avg = disk_ms,
            workers_permit_wait_pct = pct(&self.permit_wait, workers),
            workers_busy_pct = workers_busy,
            workers_wait_reads_pct = pct(&self.work_wait, workers),
            workers_handing_pct = pct(&self.work_send, workers),
            sink_busy_pct = sink_busy,
            sink_wait_pct = pct(&self.sink_wait, 1),
            paused_ms = paused.as_secs_f64() * 1e3,
            writer_busy_pct = writer_busy,
            writer_wait_pct = writer_wait,
            readers_chosen = tuned.map(|t| t.chosen),
            readers_min = tuned.map(|t| t.min),
            readers_max = tuned.map(|t| t.max),
            tuner_reason = tuned.map(|t| t.reason.name()),
            tuner_changes = tuned.map(|t| t.changes),
            tuner_probes = tuned.map(|t| t.probes),
            verdict,
            ok,
            "pipeline.report"
        );
    }

    /// The meters' totals now, for a window's differences.
    fn snapshot(&self, pool: &Pool, ctl: &Control, gate: &ReaderGate) -> Totals {
        Totals {
            at: Instant::now(),
            paused: ctl.paused_total(),
            reads: self.reads.get(),
            bytes: self.bytes.get(),
            streamed_items: self.streamed_items.get(),
            disk: self.disk.nanos(),
            open: self.open.nanos(),
            parse: self.parse.nanos(),
            alloc: self.alloc.nanos(),
            read: self.read.nanos(),
            claim_wait: self.claim_wait.nanos(),
            gate_wait: gate.waited_ns(),
            active: self.active.nanos(),
            work_wait: self.work_wait.nanos(),
            permit_wait: self.permit_wait.nanos(),
            work: self.work.nanos(),
            streamed: self.streamed.nanos(),
            sink: self.sink.nanos(),
            handover_wait: self.handover_wait.nanos(),
            write: self.write.nanos(),
            order_wait: pool.order_wait.nanos(),
            capacity_wait: pool.capacity_wait.nanos(),
            processed: self.processed.get(),
            failed: self.failed.get(),
            stopped: self.stopped.get(),
            pages: self.pages.get(),
            examined: self.examined.get(),
            yielded: self.yielded.get(),
        }
    }
}

/// The stage a pass was busiest in, as its report names it: the readers (their share of their active time), the workers
/// (the average worker's share), the sink, or the writer. A tie goes to the earlier stage in that order.
fn busiest_stage(readers: f64, workers: f64, sink: f64, writer: Option<f64>) -> &'static str {
    let stages = [("readers", readers), ("workers", workers), ("sink", sink)];
    let (name, _) = stages
        .into_iter()
        .chain(writer.map(|share| ("writer", share)))
        .fold(("none", f64::NEG_INFINITY), |best, stage| if stage.1 > best.1 { stage } else { best });
    name
}

/// The meters' totals at one moment: a window is the difference of two.
#[derive(Clone, Copy)]
struct Totals {
    at: Instant,
    paused: Duration,
    reads: u64,
    bytes: u64,
    streamed_items: u64,
    disk: u64,
    open: u64,
    parse: u64,
    alloc: u64,
    read: u64,
    claim_wait: u64,
    gate_wait: u64,
    active: u64,
    work_wait: u64,
    permit_wait: u64,
    work: u64,
    streamed: u64,
    sink: u64,
    handover_wait: u64,
    write: u64,
    order_wait: u64,
    capacity_wait: u64,
    processed: u64,
    failed: u64,
    stopped: u64,
    pages: u64,
    examined: u64,
    yielded: u64,
}

impl Totals {
    /// The window from `self` to `later`, as the tuner takes it. A worker's busy time is its work on the files read for it
    /// and on the streamed ones together: both hold the cores the tuner judges a decode-bound pass by.
    fn window(&self, later: &Totals, oldest_read_ns: u64, workers: usize) -> Sample {
        let elapsed = later.at.saturating_duration_since(self.at);
        let reads = later.reads.saturating_sub(self.reads);
        let work = later.work.saturating_sub(self.work).saturating_add(later.streamed.saturating_sub(self.streamed));
        Sample {
            elapsed,
            paused: later.paused.saturating_sub(self.paused),
            reads,
            disk_ns: later.disk.saturating_sub(self.disk),
            bytes: later.bytes.saturating_sub(self.bytes),
            oldest_read_ns,
            work_wait_ns: later.work_wait.saturating_sub(self.work_wait),
            permit_wait_ns: later.permit_wait.saturating_sub(self.permit_wait),
            work_busy_ns: work,
            pool_order_wait_ns: later.order_wait.saturating_sub(self.order_wait),
            pool_capacity_wait_ns: later.capacity_wait.saturating_sub(self.capacity_wait),
            active_readers: self.active_readers(later),
            workers,
            files: reads,
        }
    }

    /// The readers let through by the gate over the window from `self` to `later`, on average.
    fn active_readers(&self, later: &Totals) -> f64 {
        let elapsed = later.at.saturating_duration_since(self.at);
        let active = later.active.saturating_sub(self.active);
        if elapsed.is_zero() { 0.0 } else { pg_model::num::size(active) / (elapsed.as_secs_f64() * 1e9) }
    }

    /// The `pipeline.window` record of the window from `self` to `later`: what flowed and where the threads' time went in
    /// it, as differences (milliseconds of thread time, summed over a stage's threads).
    fn log_window(&self, later: &Totals) {
        let d = |a: u64, b: u64| b.saturating_sub(a);
        let dms = |a: u64, b: u64| ms(b.saturating_sub(a));
        tracing::info!(
            dt_ms = later.at.saturating_duration_since(self.at).as_secs_f64() * 1e3,
            paused_ms = later.paused.saturating_sub(self.paused).as_secs_f64() * 1e3,
            items = d(self.processed, later.processed),
            failed = d(self.failed, later.failed),
            stopped = d(self.stopped, later.stopped),
            reads = d(self.reads, later.reads),
            bytes = d(self.bytes, later.bytes),
            streamed = d(self.streamed_items, later.streamed_items),
            pages = d(self.pages, later.pages),
            examined = d(self.examined, later.examined),
            yielded = d(self.yielded, later.yielded),
            readers_avg = self.active_readers(later),
            read_ms = dms(self.read, later.read),
            open_ms = dms(self.open, later.open),
            disk_ms = dms(self.disk, later.disk),
            parse_ms = dms(self.parse, later.parse),
            alloc_ms = dms(self.alloc, later.alloc),
            pool_order_wait_ms = dms(self.order_wait, later.order_wait),
            pool_capacity_wait_ms = dms(self.capacity_wait, later.capacity_wait),
            claim_wait_ms = dms(self.claim_wait, later.claim_wait),
            gate_wait_ms = dms(self.gate_wait, later.gate_wait),
            work_ms = dms(self.work, later.work),
            streamed_ms = dms(self.streamed, later.streamed),
            work_wait_ms = dms(self.work_wait, later.work_wait),
            permit_wait_ms = dms(self.permit_wait, later.permit_wait),
            sink_ms = dms(self.sink, later.sink),
            handover_wait_ms = dms(self.handover_wait, later.handover_wait),
            write_ms = dms(self.write, later.write),
            "pipeline.window"
        );
    }
}

/// The end of a pass, which its sampler waits on: set by [`Ender::halt`], so no window outlasts the pass.
#[derive(Default)]
struct Ending {
    done: Mutex<bool>,
    changed: Condvar,
}

impl Ending {
    fn end(&self) {
        *self.done.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_all();
    }

    /// Waits `window`, or until the pass ends. Whether it ended.
    fn wait(&self, window: Duration) -> bool {
        let done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        let _idle = pg_span::idle_for("window");
        let (done, _) =
            self.changed.wait_timeout_while(done, window, |done| !*done).unwrap_or_else(PoisonError::into_inner);
        *done
    }
}

/// What the sampler of a pass reads: its meters, its pool, its reads and works in flight, its gate, its end, its control,
/// and its counts of workers and readers started.
struct Watched<'a> {
    timing: &'a Timing,
    pool: &'a Pool,
    flight: &'a Flight,
    processing: &'a Flight,
    gate: &'a ReaderGate,
    ending: &'a Ending,
    ctl: &'a Control,
    workers: usize,
    started: usize,
}

/// The tuner's decisions over one record's window: how many, how many held the count (a hold, a decode-bound or a noisy
/// window), and the last.
#[derive(Default)]
struct Decisions {
    made: u64,
    holds: u64,
    last: Option<Decision>,
}

impl Decisions {
    fn add(&mut self, decision: Decision) {
        self.made += 1;
        if matches!(decision.reason, Reason::Hold | Reason::DecodeBound | Reason::Noisy) {
            self.holds += 1;
        }
        self.last = Some(decision);
    }
}

/// The sampler of a pass, tuned or not: every [`WINDOW_EVERY`] it writes the pass's window records (`pipeline.window`,
/// `pipeline.window.state`). For a tuned pass it also takes the meters' differences each tuner window, asks the lane's
/// tuner, and moves the gate to its target (never past the readers the pass started), and the window records carry the
/// tuner's decisions. It ends with the pass.
fn sample(watched: &Watched<'_>, tuning: Option<&Tuning>) {
    let Watched { timing, pool, gate, ending, ctl, .. } = *watched;
    let (step, changes_before, probes_before) = match tuning {
        Some(tuning) => {
            let tuner = tuning.tuner.lock().unwrap_or_else(PoisonError::into_inner);
            (tuner.config().window.min(WINDOW_EVERY), tuner.changes(), tuner.probes())
        }
        None => (WINDOW_EVERY, 0, 0),
    };
    let mut last = timing.snapshot(pool, ctl, gate);
    let mut recorded = last;
    let mut decisions = Decisions::default();
    loop {
        if ending.wait(step) {
            return;
        }
        let now = timing.snapshot(pool, ctl, gate);
        if let Some(tuning) = tuning {
            let (oldest_read, _) = watched.flight.oldest(now.at);
            let s = last.window(&now, oldest_read, watched.workers);
            let (decision, changes, probes) = {
                let mut tuner = tuning.tuner.lock().unwrap_or_else(PoisonError::into_inner);
                let decision = tuner.update(&s);
                (decision, tuner.changes(), tuner.probes())
            };
            decisions.add(decision);
            let (changes, probes) = (changes.saturating_sub(changes_before), probes.saturating_sub(probes_before));
            tuned(watched, tuning, decision, changes, probes);
        }
        if now.at.saturating_duration_since(recorded.at) >= WINDOW_EVERY {
            recorded.log_window(&now);
            log_state(watched, &now, &decisions);
            recorded = now;
            decisions = Decisions::default();
        }
        last = now;
    }
}

/// Moves the gate to the tuner's `decision` (no further than the readers started), tells whoever listens of a change, and
/// keeps what the tuner did for the pass's report.
fn tuned(watched: &Watched<'_>, tuning: &Tuning, decision: Decision, changes: u64, probes: u64) {
    let gate = watched.gate;
    let target = decision.target.get().min(watched.started);
    if target != gate.target() {
        gate.set_target(target);
        if let Some(told) = &tuning.on_change {
            told(decision);
        }
    }
    let mut tuned = watched.timing.tuned.lock().unwrap_or_else(PoisonError::into_inner);
    let first = Tuned { chosen: target, min: target, max: target, reason: decision.reason, changes, probes };
    let seen = tuned.get_or_insert(first);
    seen.chosen = target;
    seen.min = seen.min.min(target);
    seen.max = seen.max.max(target);
    seen.reason = decision.reason;
    seen.changes = changes;
    seen.probes = probes;
}

/// The `pipeline.window.state` record, beside each `pipeline.window`: the pass's state at the window's end (its queues, the
/// slots lent, the results kept for the writer, the CPU permits free), the oldest read, work and flush in progress with
/// their files (0: none), the gate's target, and the tuner's decisions over the window (none for a pass it does not tune).
fn log_state(watched: &Watched<'_>, now: &Totals, decisions: &Decisions) {
    let timing = watched.timing;
    let (oldest_read, read_unit) = watched.flight.oldest(now.at);
    let (oldest_work, work_unit) = watched.processing.oldest(now.at);
    let flush_since = timing.flush_since.load(Ordering::Relaxed);
    let oldest_flush_ms = if flush_since == 0 { 0 } else { pg_span::mono_ms().saturating_sub(flush_since) };
    tracing::info!(
        raw_queue = timing.raw_queued.get(),
        res_queue = timing.res_queued.get(),
        slots_lent = count_u64(watched.pool.lent()),
        slots = count_u64(watched.pool.slots),
        kept = timing.kept.get(),
        permits_free = timing.permits_free.load(Ordering::Relaxed),
        permits = timing.permits.load(Ordering::Relaxed),
        oldest_read_ms = ms(oldest_read),
        oldest_read_file = read_unit,
        oldest_work_ms = ms(oldest_work),
        oldest_work_file = work_unit,
        oldest_flush_ms,
        flushes = timing.flushes.get(),
        gate_target = watched.gate.target(),
        readers = watched.started,
        workers = watched.workers,
        decisions = decisions.made,
        holds = decisions.holds,
        decision_target = decisions.last.map(|d| d.target.get()),
        decision_reason = decisions.last.map(|d| d.reason.name()),
        "pipeline.window.state"
    );
}

/// The order a feed's results reach its sink in (`Options::order`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// As they complete: each result goes to the sink when it is ready.
    Completion,
    /// By index, which is the feed's order. The results of the next `window_rows` indices, from the head the sink is owed,
    /// are held in RAM in a ring; a result past the window goes to a [`ReorderSpill`] on disk. A worker never waits for
    /// the buffer, and the head is always in the ring, so the sink always progresses.
    Index {
        /// The results held in RAM, as a row count.
        window_rows: NonZeroUsize,
    },
}

/// The error of a feed's page that could not be read.
pub type FeedError = Failed;

/// Items read in pages, as the pipeline's slots free up: the work list of a pass (a keyset cursor over the catalog, or a
/// slice, [`SliceFeed`]).
///
/// [`Feed::next_page`] returns the next page of at most `want` items, or `None` once the feed has no more. An empty page
/// is not the end: the pipeline asks again (and checks for a stop before it does). A feed's position is its own state, and
/// it moves only when a page is returned. The pipeline asks for a page only when it has room for one, and never after a
/// stop, so a stop leaves the feed at the end of the last page it returned: the items of that page not yet run are sunk
/// as [`Settled::Stopped`], and the caller keeps its own resume point from the results it was given (in [`Order::Index`],
/// the last index sunk as run, plus one). An error ends the feed, and it is reported ([`Ended::FeedFailed`]) after the
/// items in flight are sunk.
pub trait Feed: Send {
    /// One item: what a reader reads and a worker processes, and what the sink gets back with its result.
    type Item: Send;

    /// The next page, at most `want` items (`want` is at least 1), `None` at the end, or the failure of reading it.
    fn next_page(&mut self, want: usize) -> Result<Option<Vec<Self::Item>>, FeedError>;

    /// How many items the feed has left, if it knows. The readers started are no more than this.
    fn size_hint(&self) -> Option<usize> {
        None
    }

    /// The rows the feed has examined so far to give its items (a cursor's index rows, of which some are not yielded),
    /// if it says: the feed thread records each page's share (`feed.examined`), and the report the total.
    fn examined(&self) -> Option<u64> {
        None
    }

    /// The unit an item is timed and traced as in the pipeline's stages (`pg_span::Unit::File` for a file of the
    /// catalog): its read and its work are then units of their own, reported when slow, and the windows name it as the
    /// oldest read or work. `None` (the default) for items that are no unit.
    fn unit(_item: &Self::Item) -> Option<pg_span::Unit>
    where
        Self: Sized,
    {
        None
    }

    /// The serial of the volume an item's file is on, if the feed knows it (a catalog file's `folder_volume`): the
    /// source opens the file with it ([`FileSource::open`]), so what the volume allows is learnt once. `None` (the
    /// default) when the feed doesn't say.
    fn volume(_item: &Self::Item) -> Option<u64>
    where
        Self: Sized,
    {
        None
    }
}

/// A slice as a feed: its items in order, a page at a time. The slice forms [`run`] and [`batched`] run over it.
pub struct SliceFeed<'a, T> {
    items: &'a [T],
    next: usize,
}

impl<'a, T> SliceFeed<'a, T> {
    /// The slice's items, from its first.
    pub fn new(items: &'a [T]) -> SliceFeed<'a, T> {
        SliceFeed { items, next: 0 }
    }
}

impl<'a, T: Sync> Feed for SliceFeed<'a, T> {
    type Item = &'a T;

    fn next_page(&mut self, want: usize) -> Result<Option<Vec<&'a T>>, FeedError> {
        let items: &'a [T] = self.items;
        let Some(rest) = items.get(self.next..) else {
            return Ok(None);
        };
        if rest.is_empty() {
            return Ok(None);
        }
        let page: Vec<&'a T> = rest.iter().take(want.clamp(1, rest.len())).collect();
        self.next += page.len();
        Ok(Some(page))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.items.len().saturating_sub(self.next))
    }
}

/// What a feed-taking pass runs over and under: its feed, its options and its control ([`Pass`] is the slice's).
pub struct FeedPass<'a, F> {
    /// The items, read in pages.
    pub feed: F,
    /// The pass's readers, workers, buffers, priority and order.
    pub opts: &'a Options,
    /// The pass's pause, stop and progress.
    pub ctl: &'a Control,
}

/// What became of an item: its result, or `Stopped` for an item the pass fetched and did not run.
#[derive(Debug)]
pub enum Settled<X> {
    /// The item ran, with this result (a failure of its read or its process is an `Err` in it).
    Ran(X),
    /// The pass stopped before the item ran. It is sunk so that the feed's position is known, and it has no result.
    Stopped,
}

/// An item with what became of it, as the sink gets it: the item travels with its result on every path.
#[derive(Debug)]
pub struct Sunk<I, X> {
    /// The item's index in the feed: the first item the feed gave is 0.
    pub index: usize,
    /// The item.
    pub item: I,
    /// What became of it.
    pub settled: Settled<X>,
    /// The bytes the item counts as read (0 for a stopped item).
    pub read: usize,
}

/// How the rows of an [`Order::Index`] pass that spill are written and read back: the item and what became of it, as bytes
/// (the row the [`ReorderSpill`] keeps under the item's index). A failure inside a row is written with [`encode_failed`].
pub trait SpillCodec<I, X> {
    /// Writes the item and what became of it into `out`.
    fn encode(&self, item: &I, settled: &Settled<X>, out: &mut Vec<u8>);

    /// Reads back the row `encode` wrote for the item at `index`: `None` if the bytes are not one.
    fn decode(&self, index: usize, bytes: &[u8]) -> Option<(I, Settled<X>)>;
}

/// The disk an [`Order::Index`] pass spills to: the folder its reorder buffer keeps its segments in (made by the caller,
/// and removed when the pass returns), and the codec its rows are written with.
pub struct Spilling<'a, I, X> {
    /// The folder.
    pub dir: SpillDir,
    /// The codec of the rows.
    pub codec: &'a dyn SpillCodec<I, X>,
}

/// How a feed-taking pass ended ([`run_feed`], [`batched_feed`]).
#[derive(Debug)]
pub enum Ended {
    /// The feed ran out, and every item it gave ran.
    Exhausted,
    /// A stop request ended the pass. The items fetched and not run were sunk as [`Settled::Stopped`].
    Stopped,
    /// The sink returned false. No sink call follows it.
    SinkStopped,
    /// The feed failed, after the items in flight were sunk.
    FeedFailed(Failed),
}

impl Ended {
    /// The end as [`run`] reports it: a feed's failure is the pass's error, and no other end is.
    pub fn into_result(self) -> Result<(), Failed> {
        match self {
            Ended::FeedFailed(failed) => Err(failed),
            Ended::Exhausted | Ended::Stopped | Ended::SinkStopped => Ok(()),
        }
    }
}

/// A failure's text, read back from a spilled row: its source when [`decode_failed`] makes one.
#[derive(Debug)]
struct Spilled(String);

impl std::fmt::Display for Spilled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Spilled {}

/// Writes a failure into `out`, for a [`SpillCodec`]: its class as a byte, then its text. [`decode_failed`] reads it back.
pub fn encode_failed(failed: &Failed, out: &mut Vec<u8>) {
    out.push(match failed.class() {
        Class::Panic => 0,
        Class::Read => 1,
        Class::Data => 2,
        Class::Other => 3,
    });
    out.extend_from_slice(failed.text().as_bytes());
}

/// The failure [`encode_failed`] wrote: the same class and text (its source is the text, not the error it was made of).
pub fn decode_failed(bytes: &[u8]) -> Option<Failed> {
    let (class, text) = bytes.split_first()?;
    let text = String::from_utf8(text.to_vec()).ok()?;
    Some(match *class {
        0 => Failed::panic(text),
        1 => Failed::new(Class::Read, Spilled(text)),
        2 => Failed::new(Class::Data, Spilled(text)),
        3 => Failed::new(Class::Other, Spilled(text)),
        _ => return None,
    })
}

/// What a per-file pass runs over and under: its items, its options and its control. [`run`] and [`batched`] take one.
pub struct Pass<'a, T> {
    /// What the pass runs over: item `i` is read, processed and sunk by its index.
    pub items: &'a [T],
    /// The pass's readers, workers, buffers and priority.
    pub opts: &'a Options,
    /// The pass's pause, stop and progress.
    pub ctl: &'a Control,
}

/// Read each item's file, run `process(state, i, bytes)` (with per-worker state from `init`), and call
/// `sink(i, result, bytes read)` in completion order. `sink` returning false ends the pass at once. A stop request on
/// `ctl` ends the reading, and the pass ends once the results of the items in flight are sunk: the items not yet started
/// are not run, and not reported either (a feed's pass reports them as stopped: [`run_feed`]). Reading waits while `ctl`
/// is paused. A thin wrapper over [`run_feed`] with a [`SliceFeed`].
///
/// `read(item, wide)` says how the item is read ([`Read`]); for a file, it writes the path into `wide`, the reader's
/// buffer, reused from file to file, so no path is made per file.
///
/// A panic in `read` or `process` is that item's failure ([`Class::Panic`], through [`panics::guard`]), and the pass goes
/// on: a worker whose `process` panicked makes its state again with `init`. A panic in `init`, or an error from it,
/// fails the pass, as does a pass that ends with items sent to the workers and no result for them. An error of `init`,
/// `process` or `sink` converts into a [`Failed`] where it is returned.
pub fn run<T, S, R, I, P>(
    pass: Pass<'_, T>,
    read: impl Fn(&T, &mut NativePath) -> Read + Sync,
    init: impl Fn() -> Result<S, I> + Sync,
    process: impl Fn(&mut S, usize, &[u8]) -> Result<R, P> + Sync,
    mut sink: impl FnMut(usize, Result<R, Failed>, usize) -> Result<bool, Failed>,
) -> Result<(), Failed>
where
    T: Sync,
    R: Send,
    I: Into<Failed>,
    P: Into<Failed>,
{
    let Pass { items, opts, ctl } = pass;
    // The slice forms always deliver as the results complete (`Options::order` is for feeds). A stopped item has no result
    // here, so it is not reported, as it never was.
    let completion = Options { order: Order::Completion, ..opts.clone() };
    let ended = run_feed(
        FeedPass { feed: SliceFeed::new(items), opts: &completion, ctl },
        move |item: &&T, wide: &mut NativePath| read(*item, wide),
        init,
        move |state: &mut S, i: usize, _item: &&T, bytes: &[u8]| process(state, i, bytes),
        None,
        move |sunk: Sunk<&T, Result<R, Failed>>| match sunk.settled {
            Settled::Ran(result) => sink(sunk.index, result, sunk.read),
            Settled::Stopped => Ok(true),
        },
    )?;
    ended.into_result()
}

/// [`run`] over a feed ([`Feed`]), with the results delivered in the feed's order if `opts.order` says [`Order::Index`]
/// (then `spill` must be given: its folder and codec). Each item goes to `sink` with its result, as a [`Sunk`], on every
/// path: a failed open, a failed process, and an item a stop left unrun (as [`Settled::Stopped`], so that the caller's
/// position in the feed can be kept).
///
/// `read(item, wide)` says how the item is read ([`Read`]); for a file, it writes the path into `wide`, the reader's
/// buffer, reused from file to file. A panic in `read` or `process` is that item's failure ([`Class::Panic`]), and the pass
/// goes on. A panic in `init`, or an error from it, fails the pass.
///
/// `sink` returning false ends the pass: no sink call follows it. A stop request ends the reading.
///
/// Shutdown, in order: (1) the readers stop claiming items from the feed when the pass is stopped, the feed has ended or
/// failed, or the sink has said stop; (2) the readers finish the reads they have begun, and the workers the items they
/// hold, each item sunk with its result or as stopped; (3) the sink gets the results as they complete, or in index order
/// through the window; (4) the items the feed gave and no reader claimed are sunk as stopped, in index order; (5) an Index
/// pass flushes its held and spilled rows in index order, and checks that none is missing; (6) the spill folder is removed
/// as the pass returns, and a feed's failure is returned as [`Ended::FeedFailed`], after everything above.
pub fn run_feed<F, S, R, C, P, K>(
    pass: FeedPass<'_, F>,
    read: impl Fn(&F::Item, &mut NativePath) -> Read + Sync,
    init: impl Fn() -> Result<S, C> + Sync,
    process: impl Fn(&mut S, usize, &F::Item, &[u8]) -> Result<R, P> + Sync,
    spill: Option<Spilling<'_, F::Item, Result<R, Failed>>>,
    sink: K,
) -> Result<Ended, Failed>
where
    F: Feed,
    R: Send,
    C: Into<Failed>,
    P: Into<Failed>,
    K: FnMut(Sunk<F::Item, Result<R, Failed>>) -> Result<bool, Failed>,
{
    let (opts, ctl) = (pass.opts, pass.ctl);
    let timing = Timing::default();
    let started = Instant::now();
    let paused_before = ctl.paused_total();
    let result = run_timed(pass, read, init, process, spill, sink, &timing, None);
    timing.report(started.elapsed(), ctl.paused_total().saturating_sub(paused_before), opts, false, result.is_ok());
    result
}

/// What a pass starts with, as its `pipeline.start` record says it (with what `run_timed` decides: the readers it starts
/// and the gate's first target).
struct Start {
    /// The items the feed says it has (0: it doesn't say).
    items: Option<usize>,
    /// The readers started, and the gate's first target.
    started: usize,
    gate_target: usize,
    /// The capacities of the read files' queue and the results' queue, and the feed's page (the items asked of a page,
    /// and the queue's low-water mark).
    raw_cap: usize,
    res_cap: usize,
    page: usize,
    /// The batch of a batched pass (`None`: no writer).
    batch: Option<Batch>,
}

/// The `pipeline.start` record: what a pass starts with (its items, its readers, workers and buffers, whether the readers
/// are tuned and from what prior, its batch, its order, its priority and its queues). Its end is the `pipeline.report`
/// record.
fn start_record(start: &Start, opts: &Options) {
    let prior = match &opts.readers {
        Readers::Fixed(_) => None,
        Readers::Auto(tuning) => Some(tuning.tuner.lock().unwrap_or_else(PoisonError::into_inner).reason().name()),
    };
    let window_rows = match opts.order {
        Order::Completion => None,
        Order::Index { window_rows } => Some(window_rows.get()),
    };
    tracing::info!(
        items = start.items.map(count_u64),
        readers = opts.readers.max().get(),
        started = start.started,
        gate_target = start.gate_target,
        tuned = matches!(opts.readers, Readers::Auto(_)),
        prior,
        workers = opts.workers.get(),
        slots = opts.slots.get(),
        writer = start.batch.is_some(),
        batch = start.batch.map(|b| b.size),
        batch_every_ms = start.batch.and_then(|b| b.every).map(|every| every.as_secs_f64() * 1e3),
        page = start.page,
        raw_cap = start.raw_cap,
        res_cap = start.res_cap,
        order = if window_rows.is_some() { "index" } else { "completion" },
        window_rows,
        priority = ?opts.priority,
        read_chunk = READ_CHUNK,
        outlier_ms = OUTLIER_MS,
        window_every_s = WINDOW_EVERY.as_secs(),
        "pipeline.start"
    );
}

/// Milliseconds of `ns` nanoseconds, for the per-window records.
fn ms(ns: u64) -> f64 {
    Duration::from_nanos(ns).as_secs_f64() * 1e3
}

/// Spawns a scoped thread named `name`, which adopts `span` before its work: the thread's records and movement belong to
/// the pass that spawned it. Spawned from a lane's thread (`lane-K-…`), its name carries the lane (`lane-K-pipeline-rd0`),
/// so two lanes' pipelines are told apart in the records (the OS keeps the first 15 bytes of a Linux thread's name; the
/// records keep the whole). A thread the OS refuses to start is the same failure a `Scope::spawn` is, so it resumes the
/// unwinding with the OS error.
fn spawn_named<'scope, T: Send + 'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    name: String,
    span: &'scope tracing::Span,
    work: impl FnOnce() -> T + Send + 'scope,
) -> std::thread::ScopedJoinHandle<'scope, T> {
    let spawned = std::thread::Builder::new().name(lane_named(name)).spawn_scoped(scope, move || {
        pg_span::adopt(span);
        let out = work();
        // Released here, not at the thread's end: the join returns before the thread's locals are torn down.
        pg_span::release_adopted();
        out
    });
    spawned.unwrap_or_else(|error| std::panic::resume_unwind(Box::new(error)))
}

/// Joins a thread the pass spawned. A panic in it is the pass's failure, as an error, not a panic in the caller: the
/// error's text names the thread and the panic's message.
fn join_thread<T>(handle: std::thread::ScopedJoinHandle<'_, T>) -> Result<T, Failed> {
    let name = handle.thread().name().unwrap_or("pipeline thread").to_string();
    handle.join().map_err(|payload| Failed::panic(format!("{name} panicked: {}", panics::message(&*payload))))
}

/// Keeps the first failure among the pass's threads: each thread is joined whatever the others did.
fn keep_first(first: &mut Option<Failed>, result: Result<(), Failed>) {
    if let Err(error) = result {
        first.keep_first(error);
    }
}

/// A worker's setup failed. The sink takes the failure from the channel (`gauge` is its queue's), which ends the pass
/// with it. When the sink has ended already, nothing takes it from the channel: the worker's thread returns it, and the
/// pass's join reports it.
fn setup_failed<'a, I, R>(
    results: &Sender<Queued<'a, Outcome<I, R>>>,
    gauge: &'a Gauge,
    error: Failed,
) -> Result<(), Failed> {
    if let Err(SendError(refused)) = results.send(Queued::new(gauge, Outcome::SetupFailed(error)))
        && let Outcome::SetupFailed(error) = refused.leave()
    {
        return Err(error);
    }
    Ok(())
}

/// `name` for a thread the calling thread spawns: with the calling thread's lane in front (`lane-K-name`) when it is a
/// lane's thread (its name starts `lane-K-`), else as it is (a test, a probe, the app's own jobs).
pub fn lane_named(name: String) -> String {
    let current = std::thread::current();
    let lane =
        current.name().and_then(|n| n.strip_prefix("lane-")).and_then(|rest| rest.split_once('-')).map(|(k, _)| k);
    match lane {
        Some(k) if !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()) => format!("lane-{k}-{name}"),
        _ => name,
    }
}

/// What a [`Dispenser`] gives back when its pass has no readers: the items no reader claimed (with their indices), whether
/// the feed ended, its failure, and the count of items it gave.
type Closed<I> = (VecDeque<(usize, I)>, bool, Option<Failed>, usize);

/// The items the feed thread has given that no reader has claimed, and how the feed ended.
struct Given<I> {
    /// The items given and not claimed, in index order.
    queue: VecDeque<(usize, I)>,
    /// The index the next item given will have.
    next: usize,
    /// The feed has no more pages.
    fed_all: bool,
    /// The feed failed.
    error: Option<Failed>,
    /// The feed thread has ended: the feed ran out or failed, the pass stopped, or the thread panicked (no more items
    /// come, whatever the reason).
    ended: bool,
}

/// The queue between a pass's feed thread ([`feed_pages`]) and its readers. One lock, held for a push or a pop only: the
/// feed thread reads its pages outside it, so no reader ever waits on a lock held across a page (D-2: the hashes' owed set
/// is built and sorted in its first pages). A reader with nothing to claim waits on the condition, marked idle (reason
/// `feed`), until the feed gives items or ends; the feed thread waits on it while the queue holds `want` items.
struct Dispenser<I> {
    given: Mutex<Given<I>>,
    changed: Condvar,
    /// The size asked of each page, and the queue's low-water mark: the feed thread reads the next page while fewer items
    /// than this wait, so the queue holds less than two pages.
    want: usize,
}

impl<I> Dispenser<I> {
    fn new(want: usize) -> Dispenser<I> {
        let given = Given { queue: VecDeque::new(), next: 0, fed_all: false, error: None, ended: false };
        Dispenser { given: Mutex::new(given), changed: Condvar::new(), want: want.max(1) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Given<I>> {
        self.given.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next item to run, with its index: the first queued, waiting for the feed thread to give one. `None` once
    /// `halted` says so, or the feed has ended (run out, failed, or its thread gone) with nothing queued. A wait is timed
    /// (the `claim_wait` clock and a `pipeline.claim_wait` step) only once the reader actually waits.
    fn claim(&self, halted: &dyn Fn() -> bool, timing: &Timing) -> Option<(usize, I)> {
        let mut given = self.lock();
        let mut waited: Option<(Instant, pg_span::Timer<'static>)> = None;
        let claimed = loop {
            if halted() {
                break None;
            }
            if let Some(item) = given.queue.pop_front() {
                // Below the low-water mark now: the feed thread, if it waits for room, reads the next page.
                if given.queue.len() + 1 == self.want {
                    self.changed.notify_all();
                }
                break Some(item);
            }
            if given.fed_all || given.error.is_some() || given.ended {
                break None;
            }
            if waited.is_none() {
                waited = Some((Instant::now(), pg_span::tally_timer(CLAIM_WAIT)));
            }
            let _idle = pg_span::idle_for("feed");
            // A halt wakes the condition (`Ender::halt`); the timeout is the backstop the gate's park also has.
            given = self.changed.wait_timeout(given, PARK).unwrap_or_else(PoisonError::into_inner).0;
        };
        drop(given);
        if let Some((since, step)) = waited {
            timing.claim_wait.add(since);
            drop(step);
        }
        claimed
    }

    /// An item claimed and not run (its reader stopped before it had its turn): back to the front of the queue.
    fn unclaim(&self, index: usize, item: I) {
        self.lock().queue.push_front((index, item));
    }

    /// The queue, whether the feed ended, its failure, and the count of items it gave, once the pass has no readers and its
    /// feed thread has ended.
    fn close(&self) -> Closed<I> {
        let mut given = self.lock();
        (std::mem::take(&mut given.queue), given.fed_all, given.error.take(), given.next)
    }
}

/// Wakes whoever waits on a pass's queue (its readers and its feed thread), for a halt: [`Ender`] holds the dispenser as
/// this, as its items' type is not the ender's.
trait Wake {
    fn wake(&self);
}

impl<I> Wake for Dispenser<I> {
    fn wake(&self) {
        let _given = self.lock();
        self.changed.notify_all();
    }
}

/// Marks the feed thread's end on its dispenser when dropped, however the thread ends (a panic in the feed included), so
/// no reader waits for items that will not come.
struct FeedEnded<'a, I>(&'a Dispenser<I>);

impl<I> Drop for FeedEnded<'_, I> {
    fn drop(&mut self) {
        let mut given = self.0.lock();
        given.ended = true;
        self.0.changed.notify_all();
    }
}

/// The feed thread of a pass: reads `feed` a page at a time into `dispenser`'s queue, a page ahead of the readers (the
/// next page while fewer than `want` items wait), until the feed runs out or fails, or `halted` says stop (looked at
/// before each page, so a stop never waits for more than one). Each page is a `feed.page` step (items: the items it gave)
/// and the thread's note; the rows it examined, for a feed that says, are its `feed.examined` flow.
fn feed_pages<F: Feed>(mut feed: F, dispenser: &Dispenser<F::Item>, halted: &dyn Fn() -> bool, timing: &Timing) {
    let _ended = FeedEnded(dispenser);
    let mut examined = feed.examined().unwrap_or(0);
    let mut page_no = 0u64;
    loop {
        {
            let mut given = dispenser.lock();
            let mut waited: Option<(Instant, pg_span::Timer<'static>)> = None;
            while !halted() && given.queue.len() >= dispenser.want {
                if waited.is_none() {
                    waited = Some((Instant::now(), pg_span::tally_timer(FEED_WAIT)));
                }
                let _idle = pg_span::idle_for("feed queue full");
                given = dispenser.changed.wait_timeout(given, PARK).unwrap_or_else(PoisonError::into_inner).0;
            }
            drop(given);
            if let Some((since, step)) = waited {
                timing.feed_wait.add(since);
                drop(step);
            }
        }
        if halted() {
            return;
        }
        page_no += 1;
        let page = {
            let mut step = pg_span::tally_timer(FEED_PAGE);
            let page = feed.next_page(dispenser.want);
            if let Ok(Some(items)) = &page {
                step.items(count_u64(items.len()));
            }
            page
        };
        timing.pages.add(1);
        let yielded = page.as_ref().ok().and_then(Option::as_ref).map_or(0, Vec::len);
        timing.yielded.add(count_u64(yielded));
        if let Some(now) = feed.examined() {
            let page_examined = now.saturating_sub(examined);
            examined = now;
            timing.examined.add(page_examined);
            pg_span::tally_here(FEED_EXAMINED, None, page_examined);
            pg_span::note(&format!("feed page {page_no}: {page_examined} examined, {yielded} yielded"));
        } else {
            pg_span::note(&format!("feed page {page_no}: {yielded} yielded"));
        }
        let mut guard = dispenser.lock();
        let given = &mut *guard;
        let done = match page {
            Ok(Some(items)) => {
                for item in items {
                    given.queue.push_back((given.next, item));
                    given.next += 1;
                }
                false
            }
            Ok(None) => {
                given.fed_all = true;
                true
            }
            Err(error) => {
                given.error = Some(error);
                true
            }
        };
        dispenser.changed.notify_all();
        drop(guard);
        if done {
            return;
        }
    }
}

/// The rows of an Index pass's reorder state: the head the sink is owed, the window of rows held in RAM (`held[k]` is the
/// index `head + k`, and the window is `window` rows), and the rows past the window on disk. `peak` is raised to the
/// ring's length each time a row comes in: its places, filled or not, are the RAM the window bounds.
struct Ordered<'a, I, X> {
    window: usize,
    head: usize,
    held: VecDeque<Option<Sunk<I, X>>>,
    peak: &'a Peak,
    spilled: ReorderSpill,
    codec: &'a dyn SpillCodec<I, X>,
}

impl<I, X> Ordered<'_, I, X> {
    /// Takes a settled item: into the window if its index is in it, else to disk.
    fn place(&mut self, sunk: Sunk<I, X>) -> Result<(), Failed> {
        let index = sunk.index;
        let Some(offset) = index.checked_sub(self.head) else {
            return Err(Failed::other(format!("item {index} settled after the sink had passed it")));
        };
        if offset >= self.window {
            let row = encode_row(self.codec, &sunk);
            return self.spilled.put(to_u64(index), &row).map_err(spill_failed);
        }
        self.hold(offset, sunk)
    }

    /// Holds a settled item `offset` places past the head, which is inside the window: the ring grows to that place.
    fn hold(&mut self, offset: usize, sunk: Sunk<I, X>) -> Result<(), Failed> {
        let index = sunk.index;
        while self.held.len() <= offset {
            self.held.push_back(None);
        }
        self.peak.raise(count_u64(self.held.len()));
        let Some(slot) = self.held.get_mut(offset) else {
            return Err(Failed::other(format!("no room in the window for item {index}")));
        };
        if slot.is_some() {
            return Err(Failed::other(format!("item {index} settled twice")));
        }
        *slot = Some(sunk);
        Ok(())
    }

    /// The head's result, if it is held: the head moves on past it, and the window's new last index comes in from disk.
    fn advance(&mut self) -> Result<Option<Sunk<I, X>>, Failed> {
        if !matches!(self.held.front(), Some(Some(_))) {
            return Ok(None);
        }
        let Some(Some(sunk)) = self.held.pop_front() else {
            return Ok(None);
        };
        self.head = self.head.saturating_add(1);
        self.admit()?;
        Ok(Some(sunk))
    }

    /// The window's last index comes in as the head moves on: a row spilled while its index was past the window is read
    /// back into it.
    fn admit(&mut self) -> Result<(), Failed> {
        if self.spilled.is_empty() {
            return Ok(());
        }
        let offset = self.window.saturating_sub(1);
        let index = self.head.saturating_add(offset);
        let Some(row) = self.spilled.take(to_u64(index)).map_err(spill_failed)? else {
            return Ok(());
        };
        let sunk = decode_row(self.codec, index, &row)?;
        self.hold(offset, sunk)
    }
}

/// The index as a spill's key.
fn to_u64(index: usize) -> u64 {
    u64::try_from(index).unwrap_or(u64::MAX)
}

/// A spill's failure, as the pass's: a disk the spill can't use is the pass's failure.
fn spill_failed(error: pg_spill::Error) -> Failed {
    Failed::new(Class::Other, error)
}

/// A settled item as a spilled row: the bytes it counts as read, then the codec's bytes for the item and what became of it.
fn encode_row<I, X>(codec: &dyn SpillCodec<I, X>, sunk: &Sunk<I, X>) -> Vec<u8> {
    let mut row = Vec::new();
    row.extend_from_slice(&to_u64(sunk.read).to_le_bytes());
    codec.encode(&sunk.item, &sunk.settled, &mut row);
    row
}

/// The settled item a row was made from ([`encode_row`]), or a failure if the row does not decode.
fn decode_row<I, X>(codec: &dyn SpillCodec<I, X>, index: usize, row: &[u8]) -> Result<Sunk<I, X>, Failed> {
    let corrupt = || Failed::other(format!("the spilled row of item {index} does not decode"));
    let (word, rest) = row.split_at_checked(8).ok_or_else(corrupt)?;
    let Ok(word) = <[u8; 8]>::try_from(word) else {
        return Err(corrupt());
    };
    let read = usize::try_from(u64::from_le_bytes(word)).unwrap_or(usize::MAX);
    let Some((item, settled)) = codec.decode(index, rest) else {
        return Err(corrupt());
    };
    Ok(Sunk { index, item, settled, read })
}

/// The sink of a feed-taking pass, with the reorder state of an Index pass in front of it.
struct Deliver<'a, I, X, K> {
    sink: K,
    order: Option<Ordered<'a, I, X>>,
}

impl<'a, I, X, K> Deliver<'a, I, X, K>
where
    K: FnMut(Sunk<I, X>) -> Result<bool, Failed>,
{
    /// The sink for `order`; an Index order needs the spill it writes to. The ring's length is kept in `peak`.
    fn new(sink: K, order: Order, spill: Option<Spilling<'a, I, X>>, peak: &'a Peak) -> Result<Self, Failed> {
        let order = match order {
            Order::Completion => None,
            Order::Index { window_rows } => {
                let Some(Spilling { dir, codec }) = spill else {
                    return Err(Failed::other("an Index order needs the folder and codec it spills to".to_string()));
                };
                let spilled = ReorderSpill::new(dir).map_err(spill_failed)?;
                Some(Ordered { window: window_rows.get(), head: 0, held: VecDeque::new(), peak, spilled, codec })
            }
        };
        Ok(Deliver { sink, order })
    }

    /// Settles an item: at once in Completion order, else into the reorder state, which sinks what is in index order.
    /// `Ok(false)` once the sink has said stop.
    fn deliver(&mut self, sunk: Sunk<I, X>) -> Result<bool, Failed> {
        let Some(ordered) = self.order.as_mut() else {
            return (self.sink)(sunk);
        };
        ordered.place(sunk)?;
        self.release()
    }

    /// Sinks the results the head can now move past, in index order. `Ok(false)` once the sink has said stop.
    fn release(&mut self) -> Result<bool, Failed> {
        let Some(ordered) = self.order.as_mut() else {
            return Ok(true);
        };
        while let Some(sunk) = ordered.advance()? {
            if !(self.sink)(sunk)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Sinks what is still held, once every item given has settled: the head must have reached `granted`, or an item is
    /// missing its result, which is the pass's failure.
    fn finish(&mut self, granted: usize) -> Result<bool, Failed> {
        if !self.release()? {
            return Ok(false);
        }
        if let Some(ordered) = self.order.as_ref()
            && ordered.head < granted
        {
            return Err(Failed::other(format!("item {} has no result", ordered.head)));
        }
        Ok(true)
    }
}

/// [`run_feed`], keeping each stage's time in `timing`. `batch` is a batched pass's batch, for its start record.
#[expect(clippy::too_many_arguments, reason = "run_feed's parts, with the meters and the batch the callers add")]
fn run_timed<F, S, R, C, P, K>(
    pass: FeedPass<'_, F>,
    read: impl Fn(&F::Item, &mut NativePath) -> Read + Sync,
    init: impl Fn() -> Result<S, C> + Sync,
    process: impl Fn(&mut S, usize, &F::Item, &[u8]) -> Result<R, P> + Sync,
    spill: Option<Spilling<'_, F::Item, Result<R, Failed>>>,
    sink: K,
    timing: &Timing,
    batch: Option<Batch>,
) -> Result<Ended, Failed>
where
    F: Feed,
    R: Send,
    C: Into<Failed>,
    P: Into<Failed>,
    K: FnMut(Sunk<F::Item, Result<R, Failed>>) -> Result<bool, Failed>,
{
    let FeedPass { feed, opts, ctl } = pass;
    // The span the pass runs in: every thread it spawns is adopted into it, so its records and movement are the pass's.
    let span = tracing::Span::current();
    let hint = feed.size_hint();
    let dispenser: Dispenser<F::Item> = Dispenser::new(opts.slots.get());
    let dispenser = &dispenser;
    let mut deliver = Deliver::new(sink, opts.order, spill, &timing.ring_peak)?;
    // The items the readers handed to the workers, to check that each came back with a result. It is read once the
    // results' channel has closed, which every reader's end comes before, so the read sees every add. The stop and
    // ran-out flags are SeqCst: each is set by one thread and read by others.
    let sent = Counter::new();
    let stop = AtomicBool::new(false);
    // Set when the feed ran out, failed, or the readers stopped: the readers parked at the gate need not wait.
    let ran_out = AtomicBool::new(false);
    let pool = Pool::new(opts.slots);
    // A place per slot (an array, made once): a read file waits for the workers, never for the channel.
    let (raw_tx, raw_rx) = bounded::<Queued<'_, (usize, F::Item, Result<Lease, Failed>, usize)>>(pool.slots);
    let (res_tx, res_rx) = bounded::<Queued<'_, Outcome<F::Item, R>>>(opts.workers.get().saturating_mul(4));
    // The readers are started up to their most, and no more than the items the feed says it has: a pass of three files
    // starts three. The gate lets the target through: all of them for a fixed count, the tuner's for a tuned one.
    let started = opts.readers.max().get().min(hint.unwrap_or(usize::MAX));
    let first = match &opts.readers {
        Readers::Fixed(n) => n.get(),
        Readers::Auto(tuning) => tuning.tuner.lock().unwrap_or_else(PoisonError::into_inner).target().get(),
    };
    let gate = ReaderGate::new(first.min(started.max(1)));
    let flight = Flight::new(started);
    // The workers' in-hand items, by worker: the processing counterpart of `flight`, for the per-window records.
    let processing = Flight::new(opts.workers.get());
    let ending = Ending::default();
    let source = opts.source.as_ref();
    start_record(
        &Start {
            items: hint,
            started,
            gate_target: gate.target(),
            raw_cap: pool.slots,
            res_cap: opts.workers.get().saturating_mul(4),
            page: dispenser.want,
            batch,
        },
        opts,
    );
    let live = pg_span::live(&span);

    let ended = std::thread::scope(|s| {
        // However the pass ends (done, stopped, an error from `sink`), readers waiting on the pool, for the feed, at the
        // gate or paused at a checkpoint stop waiting, the feed thread reads no more pages, and the sampler ends.
        let ender = Ender { stop: &stop, pool: &pool, ctl, gate: &gate, ending: &ending, feed: dispenser };
        let _stop = StopOnDrop(ender);
        let span = &span;
        // Every thread the pass spawns is joined before the pass returns (below): a panic in one is the pass's failure. The
        // sampler, for every pass: its window records, and for a tuned one, the tuner's windows.
        let sampler = {
            let workers = opts.workers.get();
            let watched = Watched {
                timing,
                pool: &pool,
                flight: &flight,
                processing: &processing,
                gate: &gate,
                ending: &ending,
                ctl,
                workers,
                started,
            };
            let tuning = match &opts.readers {
                Readers::Auto(tuning) => Some(tuning),
                Readers::Fixed(_) => None,
            };
            spawn_named(s, "pipeline-sample".to_string(), span, move || sample(&watched, tuning))
        };
        // The feed thread: the feed's pages, a page ahead of the readers, outside every lock the readers take.
        let mut feeding = Some({
            let (stop, timing) = (&stop, timing);
            spawn_named(s, "pipeline-feed".to_string(), span, move || {
                priority::set_current_thread(opts.priority);
                let halted = || stop.load(Ordering::SeqCst) || ctl.stop_requested();
                feed_pages(feed, dispenser, &halted, timing);
            })
        });
        let mut readers = Vec::with_capacity(started);
        for id in 0..started {
            let raw_tx = raw_tx.clone();
            let (dispenser, sent, stop, ran_out, read, pool, timing) =
                (dispenser, &sent, &stop, &ran_out, &read, &pool, timing);
            let (gate, flight) = (&gate, &flight);
            readers.push(spawn_named(s, format!("pipeline-rd{id}"), span, move || {
                let _role = pg_span::pg_span!(tracing::Level::DEBUG, "pipeline.reader", reader = id).entered();
                priority::set_current_thread(opts.priority);
                let mut wide = NativePath::default();
                // The gate comes before the checkpoint and the claim: a reader never parks holding a claimed index, which
                // the pool's in-order grants would wait for; and one released after a pause claims no item it may not.
                let halted = || stop.load(Ordering::SeqCst) || ctl.stop_requested();
                let done = || halted() || ran_out.load(Ordering::SeqCst);
                while gate.enter(id, done) && ctl.checkpoint_until(stop) {
                    let _active = Active::new(&timing.active);
                    pg_span::tick();
                    let Some((i, item)) = dispenser.claim(&halted, timing) else {
                        // The feed has no more items (or the pass stops): the readers parked at the gate need not wait.
                        ran_out.store(true, Ordering::SeqCst);
                        gate.close();
                        break;
                    };
                    let unit = F::unit(&item);
                    let unit_id = unit.as_ref().map_or(0, unit_number);
                    let started = Instant::now();
                    flight.begin(id, unit_id);
                    // The read is a step of its own on the reader (a unit, for an item of one), ended before the
                    // hand-over: a read that waits for the workers is not a slow read.
                    let (mode, size) = (Cell::new("file"), Cell::new(0u64));
                    let label = || format!("{} read of {} bytes", mode.get(), size.get());
                    let (outcome, failed_at) = {
                        let plain = unit.is_none();
                        let _unit = unit.map(|unit| pg_span::unit_here(READ_STEP, unit, &label));
                        let _plain = plain.then(|| pg_span::tally_timer(READ_STEP));
                        let volume = F::volume(&item);
                        let reader = Reader { pool, source, timing, i, volume, failed_at: Cell::new("pipeline_read") };
                        let outcome = match panics::catch(AssertUnwindSafe(|| read(&item, &mut wide))) {
                            Ok(Read::File) => reader.whole(&wide).map(|bytes| (bytes.map_err(read_error), 0)),
                            Ok(Read::Gather { hint, gather }) => {
                                mode.set("gather");
                                reader.gather(&wide, hint, gather).map(|bytes| (bytes.map_err(read_error), 0))
                            }
                            Ok(Read::Streamed { bytes }) => {
                                mode.set("streamed");
                                pool.pass(i);
                                timing.streamed_items.add(1);
                                timing.streamed_bytes.add(bytes);
                                Some((Ok(Lease::empty()), usize::try_from(bytes).unwrap_or(usize::MAX)))
                            }
                            Err(payload) => {
                                // The item's turn in the pool is passed all the same, or the items after it would wait
                                // for it forever; the path it left half-written is not used again.
                                pool.pass(i);
                                wide = NativePath::default();
                                Some((Err(Failed::panic(panics::message(&*payload).to_string())), 0))
                            }
                        };
                        if let Some((Ok(lease), streamed)) = &outcome {
                            let bytes = count_u64(lease.bytes.len().saturating_add(*streamed));
                            size.set(bytes);
                            pg_span::trace("pipeline.read", bytes);
                        }
                        (outcome, reader.failed_at.get())
                    };
                    flight.end(id);
                    let Some((bytes, streamed)) = outcome else {
                        // Stopped at its turn in the pool: the item is not run, and goes back to the feed's queue to be sunk.
                        dispenser.unclaim(i, item);
                        break;
                    };
                    if let Err(failed) = &bytes {
                        read_failed(timing, failed, failed_at, unit_id);
                    }
                    timing.read.add(started);
                    let handing = Instant::now();
                    let sending = {
                        let _idle = pg_span::idle_for("raw queue full");
                        raw_tx.send(Queued::new(&timing.raw_queued, (i, item, bytes, streamed)))
                    };
                    if let Err(SendError(refused)) = sending {
                        // The workers have ended, so the item is not run: back to the queue, as above.
                        let (i, item, _, _) = refused.leave();
                        dispenser.unclaim(i, item);
                        break;
                    }
                    timing.read_send.add(handing);
                    sent.add(1);
                }
            }));
        }
        drop(raw_tx);

        let mut workers = Vec::with_capacity(opts.workers.get());
        for id in 0..opts.workers.get() {
            let (raw_rx, res_tx) = (raw_rx.clone(), res_tx.clone());
            let (init, process, timing, stop, processing) = (&init, &process, timing, &stop, &processing);
            workers.push(spawn_named(s, format!("pipeline-wk{id}"), span, move || -> Result<(), Failed> {
                let _role = pg_span::pg_span!(tracing::Level::DEBUG, "pipeline.worker", worker = id).entered();
                priority::set_current_thread(opts.priority);
                // The setup is a step of its own. A worker whose setup failed (or panicked) hands its error on, and stops.
                let setup = || {
                    let _step = pg_span::tally_timer(INIT_STEP);
                    let setting_up = Instant::now();
                    let made = panics::guard(AssertUnwindSafe(init));
                    timing.init.add(setting_up);
                    made
                };
                let mut state = match setup() {
                    Ok(st) => st,
                    Err(error) => return setup_failed(&res_tx, &timing.res_queued, error),
                };
                loop {
                    let waiting = Instant::now();
                    let received = {
                        let _idle = pg_span::idle_for("raw queue empty");
                        raw_rx.recv()
                    };
                    let Ok(queued) = received else { break };
                    let (i, item, read, streamed) = queued.leave();
                    pg_span::tick();
                    timing.work_wait.add(waiting);
                    // A stopped pass runs nothing it has not started: the item goes back unrun (with its buffer, to the pool),
                    // and is sunk as stopped.
                    if stop.load(Ordering::SeqCst) {
                        drop(read);
                        let stopped = Outcome::Stopped { index: i, item };
                        if res_tx.send(Queued::new(&timing.res_queued, stopped)).is_err() {
                            break;
                        }
                        continue;
                    }
                    let (out, len, rebuild) = match read {
                        Ok(lease) => {
                            let len = lease.bytes.len().saturating_add(streamed);
                            // An item the readers did not read (a video) reads its own file here: its own step and clock.
                            let streamed_item = lease.pool.is_none();
                            // A CPU permit for the processing, when the run's lanes share the cores (not for the reading).
                            // Its wait is the workers' own meter: another lane holding the cores is a decode-bound pass.
                            let asking = Instant::now();
                            let permit = ctl.cpu_permit();
                            timing.permit_wait.add(asking);
                            if let Some(permit) = &permit {
                                timing.permits_free.store(count_u64(permit.free()), Ordering::Relaxed);
                                timing.permits.store(count_u64(permit.permits()), Ordering::Relaxed);
                            }
                            let unit = F::unit(&item);
                            processing.begin(id, unit.as_ref().map_or(0, unit_number));
                            let working = Instant::now();
                            let out = {
                                let class = if streamed_item { STREAMED_STEP } else { WORK_STEP };
                                let label = || format!("{len} bytes");
                                let plain = unit.is_none();
                                let _unit = unit.map(|unit| pg_span::unit_here(class, unit, &label));
                                let _plain = plain.then(|| pg_span::tally_timer(class));
                                let out =
                                    panics::guard(AssertUnwindSafe(|| process(&mut state, i, &item, &lease.bytes)));
                                // In the unit: the trace record is tagged with the file.
                                let us = u64::try_from(working.elapsed().as_micros()).unwrap_or(u64::MAX);
                                pg_span::trace("pipeline.work_us", us);
                                out
                            };
                            let worked = working.elapsed();
                            processing.end(id);
                            let clock = if streamed_item { &timing.streamed } else { &timing.work };
                            clock.add_time(worked);
                            drop(permit);
                            // The buffer goes back to the pool before the result is sent.
                            drop(lease);
                            // A panic may have left the state half-changed: it is made again.
                            let rebuild = out.as_ref().is_err_and(|failed| failed.is_panic());
                            (out, len, rebuild)
                        }
                        Err(e) => (Err(e), 0, false),
                    };
                    let handing = Instant::now();
                    let sending = {
                        let _idle = pg_span::idle_for("result queue full");
                        let ran = Outcome::Ran { index: i, item, result: out, read: len };
                        res_tx.send(Queued::new(&timing.res_queued, ran))
                    };
                    if sending.is_err() {
                        break;
                    }
                    timing.work_send.add(handing);
                    if rebuild {
                        match setup() {
                            Ok(st) => state = st,
                            Err(error) => return setup_failed(&res_tx, &timing.res_queued, error),
                        }
                    }
                }
                Ok(())
            }));
        }
        drop((raw_rx, res_tx));

        // The sink's phase: the results in, until the workers have ended, then the feed's end and the pass's close. It is a
        // closure, so that every way out of it (a return) comes to the joins below. Its receiver is its own: when it ends,
        // the receiver drops, which ends the workers' waits.
        let outcome = (|| -> Result<Ended, Failed> {
            let results = res_rx;
            let mut received = 0usize;
            let mut stopped = false;
            let mut halted = false;
            loop {
                let waiting = Instant::now();
                let message = {
                    let _idle = pg_span::idle_for("results");
                    results.recv()
                };
                let Ok(queued) = message else { break };
                let outcome = queued.leave();
                pg_span::tick();
                timing.sink_wait.add(waiting);
                let sunk = match outcome {
                    Outcome::Ran { index, item, result, read } => {
                        received += 1;
                        count_ran(timing, &live, &result, read);
                        Sunk { index, item, settled: Settled::Ran(result), read }
                    }
                    Outcome::Stopped { index, item } => {
                        received += 1;
                        stopped = true;
                        timing.stopped.add(1);
                        Sunk { index, item, settled: Settled::Stopped, read: 0 }
                    }
                    Outcome::SetupFailed(error) => return Err(error.context("worker setup")),
                };
                let go_on = deliver_timed(&mut deliver, sunk, timing)?;
                if !go_on {
                    return Ok(Ended::SinkStopped);
                }
                // A stop ends the reading, and the results still due are sunk: the items in flight finish, their results
                // included. The loop goes on until the workers have ended.
                if !halted && ctl.stop_requested() {
                    halted = true;
                    ender.halt();
                }
            }
            // Every worker has ended, and every reader before them: each item sent has its result (run or stopped).
            let sent = sent.get();
            let received_count = count_u64(received);
            if received_count < sent {
                return Err(Failed::other(format!(
                    "the workers ended with {} of the {sent} items read and no result for them",
                    sent - received_count
                )));
            }
            // Every reader has ended, so the feed thread is told to stop or has ended itself: it reads no page after the one
            // it is in. Once it has ended, nothing more is given.
            if let Some(feed) = feeding.take() {
                let finished = {
                    let _idle = pg_span::idle_for("feed thread");
                    join_thread(feed)
                };
                finished?;
            }
            // The items the feed gave that no reader claimed (a stop left them) are sunk as stopped, in index order.
            let (queued, fed_all, error, granted) = dispenser.close();
            for (index, item) in queued {
                stopped = true;
                timing.stopped.add(1);
                if !deliver_timed(&mut deliver, Sunk { index, item, settled: Settled::Stopped, read: 0 }, timing)? {
                    return Ok(Ended::SinkStopped);
                }
            }
            if !deliver.finish(granted)? {
                return Ok(Ended::SinkStopped);
            }
            // Every item the feed gave was sunk, ran or stopped: the flows of the pass's span, checked at its close.
            pg_span::tally_here(GIVEN, None, count_u64(granted));
            pg_span::tally_here(RAN, None, timing.processed.get());
            pg_span::tally_here(STOPPED, None, timing.stopped.get());
            pg_span::balance(span, GIVEN.name, GIVEN_PARTS);
            match error {
                Some(error) => Ok(Ended::FeedFailed(error)),
                None if fed_all && !stopped => Ok(Ended::Exhausted),
                None => Ok(Ended::Stopped),
            }
        })();
        // The pass's threads end now: the stop reaches the sampler, the feed, and the readers waiting at the gate or the
        // pool, and the workers end on their channels. Every one is joined. The first failure of a thread (a panic, or a
        // worker's setup failure that came after the sink ended) is the pass's, unless the pass failed first.
        drop(_stop);
        let mut failure = None;
        if let Some(feed) = feeding.take() {
            keep_first(&mut failure, join_thread(feed));
        }
        keep_first(&mut failure, join_thread(sampler));
        for reader in readers {
            keep_first(&mut failure, join_thread(reader));
        }
        for worker in workers {
            keep_first(&mut failure, join_thread(worker).and_then(|result| result));
        }
        match (outcome, failure) {
            (Ok(ended), None) => Ok(ended),
            (Ok(_), Some(error)) => Err(error),
            (Err(error), None) => Err(error),
            (Err(error), Some(thread)) => {
                tracing::warn!(error = %thread, "pipeline.thread_failed_after_error");
                Err(error)
            }
        }
    });
    // The gate's meters, for the report.
    timing.gate_wait.add_time(Duration::from_nanos(gate.waited_ns()));
    timing.gate_parks.add(gate.parks());
    ended
}

/// Counts a result the sink was given: processed, and failed (by its class) if it failed, on the meters and on the pass's
/// span's live counters (items, bytes, failed).
fn count_ran<R>(timing: &Timing, live: &pg_span::Live, result: &Result<R, Failed>, read: usize) {
    timing.processed.add(1);
    live.items(1);
    live.bytes(count_u64(read));
    if let Err(failed) = result {
        timing.failed.add(1);
        live.failed(1);
        let by_class = match failed.class() {
            Class::Panic => &timing.failed_panic,
            Class::Read => &timing.failed_read,
            Class::Data => &timing.failed_data,
            Class::Other => &timing.failed_other,
        };
        by_class.add(1);
    }
}

/// Delivers `sunk` as a `pipeline.sink` step, its time on the `sink` clock less its wait for a writer (`handover_wait`,
/// which a batched pass's sink adds while it waits).
fn deliver_timed<I, X, K>(deliver: &mut Deliver<'_, I, X, K>, sunk: Sunk<I, X>, timing: &Timing) -> Result<bool, Failed>
where
    K: FnMut(Sunk<I, X>) -> Result<bool, Failed>,
{
    let _step = pg_span::tally_timer(SINK_STEP);
    let waited_before = timing.handover_wait.nanos();
    let working = Instant::now();
    let go_on = deliver.deliver(sunk);
    let waited = timing.handover_wait.nanos().saturating_sub(waited_before);
    timing.sink.add_time(working.elapsed().saturating_sub(Duration::from_nanos(waited)));
    go_on
}

/// A read that failed: counted by where it failed (`failed_at`, the reader's: `pipeline_open` or `pipeline_read`; a whole
/// read whose length changed is `changed_while_read`), and said under that class with its file (`unit`, 0 for an item of
/// no unit) by `pg_platform::diag::failure` (the first of a class warns, the rest trace). A panic in `read` is not a read
/// failure: it is counted as the item's failure by the sink.
fn read_failed(timing: &Timing, failed: &Failed, failed_at: &'static str, unit: u64) {
    if failed.is_panic() {
        return;
    }
    let class = if failed.is_changed() { "changed_while_read" } else { failed_at };
    let counter = match class {
        "changed_while_read" => &timing.changed,
        "pipeline_open" => &timing.open_failed,
        _ => &timing.read_failed,
    };
    counter.add(1);
    pg_platform::diag::failure(class, &format!("file {unit}: {failed}"));
}

/// How a batched pass writes what it made: `size` results at a time, and with `every`, also once that long has passed
/// since the last write (so what a slow pass finds is not held back for long).
#[derive(Clone, Copy, Debug)]
pub struct Batch {
    /// The most items a batch holds.
    pub size: usize,
    /// The longest a batch waits before it is written, if the pass sets a wait.
    pub every: Option<Duration>,
}

/// A batched pass's per-item error (section 10, D2): the file's own failure, with its class ([`Failed`]: the pipeline's
/// read or panic, or one the pass made of the file, `Data` or `Read`), or the pass's own error (`E`), which the pass's
/// flush returns to halt the pass. Nothing per file is of class `Other` (D4).
#[derive(Debug)]
pub enum ItemError<E> {
    /// The file's failure: recorded or tried again by its class.
    File(Failed),
    /// The pass's error, met on this item: the flush halts the pass with it.
    Pass(E),
}

/// Why a batched pass ended before its items did (section 10, D1): the pipeline's own failure (a panic in the writer, a
/// lost item, a worker's setup that panicked), or the pass's own error (its flush's, or its worker setup's).
#[derive(Debug)]
pub enum Halt<E> {
    /// The pipeline failed.
    Pipeline(Failed),
    /// The pass's own error.
    Pass(E),
}

impl<E> Halt<E> {
    /// The pass's error, a pipeline failure made one by `From`.
    pub fn into_pass(self) -> E
    where
        E: From<Failed>,
    {
        match self {
            Halt::Pipeline(failed) => E::from(failed),
            Halt::Pass(e) => e,
        }
    }
}

impl<E: std::fmt::Display> std::fmt::Display for Halt<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Halt::Pipeline(failed) => write!(f, "{failed}"),
            Halt::Pass(e) => write!(f, "{e}"),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Halt<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Halt::Pipeline(failed) => failed.source(),
            Halt::Pass(e) => e.source(),
        }
    }
}

/// One item's result, as a batched pass's flush gets it: the item itself (no index to look up, D2), and what it came to.
pub type Done<'a, T, R, E> = (&'a T, Result<R, ItemError<E>>);

/// [`run`] for a pass that writes its results in batches, the skeleton the per-file passes share. Each result is counted
/// on `ctl` (its bytes, and whether it failed) and kept, with its item. A batch that is due ([`Batch`]) goes to a writer
/// thread, which makes it with `flush` on the writer's state `writer`, while the counting goes on: the counter never waits
/// for a write. The writer takes a batch only when it is waiting for one; while it is busy the kept results keep growing
/// (commits coalesce), and the counting waits only when twice the batch size is kept. So at most three batches' worth
/// of results are held: the writer's, the one kept, and the one at its limit.
///
/// A stop request on `ctl` ends the pass as [`run`] does: the results of the items in flight are counted and kept, and
/// then written.
///
/// The errors are typed (section 10, D1–D3): `process` gives each item's result with an [`ItemError`], `init` and
/// `flush` the pass's own error `E`. `flush` returns false to stop the pass: the writer then discards what is queued,
/// and the pass ends after the results counted are written. An error of `flush` ([`Halt::Pass`]) or a panic in it
/// ([`Halt::Pipeline`]) ends the pass, which loses what is queued and kept; so does an error of `init` (the first one,
/// [`Halt::Pass`]) or of the pipeline. The writer's state comes back in any case, with the pass's result: a caller that
/// has more to write (a ledger) writes it from the state.
pub fn batched<'a, T, S, R, W, E>(
    pass: Pass<'a, T>,
    read: impl Fn(&T, &mut NativePath) -> Read + Sync,
    init: impl Fn() -> Result<S, E> + Sync,
    process: impl Fn(&mut S, &T, &[u8]) -> Result<R, ItemError<E>> + Sync,
    batch: Batch,
    writer: W,
    mut flush: impl FnMut(&mut W, &mut Vec<Done<'a, T, R, E>>) -> Result<bool, E> + Send,
) -> (W, Result<(), Halt<E>>)
where
    T: Sync,
    R: Send,
    W: Send,
    E: Send,
{
    let Pass { items, opts, ctl } = pass;
    // The slice forms always deliver as the results complete (`Options::order` is for feeds).
    let completion = Options { order: Order::Completion, ..opts.clone() };
    // A stopped item is left out of the flush, as a stopped slice pass never counted the items it did not run.
    let flush = move |writer: &mut W, kept: &mut Kept<&'a T, R, E>| -> Result<bool, E> {
        let mut done: Vec<Done<'a, T, R, E>> = kept
            .drain(..)
            .filter_map(|(item, settled)| match settled {
                Settled::Ran(result) => Some((item, result)),
                Settled::Stopped => None,
            })
            .collect();
        flush(writer, &mut done)
    };
    let (writer, result) = batched_feed(
        FeedPass { feed: SliceFeed::new(items), opts: &completion, ctl },
        move |item: &&T, wide: &mut NativePath| read(*item, wide),
        init,
        move |state: &mut S, item: &&T, bytes: &[u8]| process(state, *item, bytes),
        batch,
        None,
        Sink { writer, flush },
    );
    let result = match result {
        Ok(Ended::FeedFailed(failed)) => Err(Halt::Pipeline(failed)),
        Ok(_) => Ok(()),
        Err(halt) => Err(halt),
    };
    (writer, result)
}

/// What the flush of a [`batched_feed`] gets for a batch: each settled item with its result.
pub type Kept<I, R, E> = Vec<(I, Settled<Result<R, ItemError<E>>>)>;

/// An item's result as the pipeline holds it: the item's own result, or the pipeline's failure of the item (its read, a panic).
pub type ItemResult<R, E> = Result<Result<R, ItemError<E>>, Failed>;

/// Where a [`batched_feed`] writes what it made: the writer, and the flush that writes each batch to it.
pub struct Sink<W, Fl> {
    /// The writer, which the flush gets with each batch.
    pub writer: W,
    /// Writes one batch; returning false asks the pass to stop after it.
    pub flush: Fl,
}

impl<W, Fl> Sink<W, Fl> {
    /// The sink of `writer` and `flush`. A function, not a struct literal: its bound lets a flush closure's parameters and
    /// return type be inferred from the batch it is given.
    pub fn new<I, R, E>(writer: W, flush: Fl) -> Self
    where
        Fl: FnMut(&mut W, &mut Kept<I, R, E>) -> Result<bool, E> + Send,
    {
        Sink { writer, flush }
    }
}

/// [`run_feed`] for a pass that writes its results in batches, with the errors typed as [`batched`]'s. The flush gets each
/// settled item, a stopped one included (as [`Settled::Stopped`]), so a batch holds the feed's items in the order they
/// settled, and a caller with a cursor sees its position. With an [`Order::Index`] the results settle in index order (see
/// [`run_feed`]). A feed's failure is `Ok(Ended::FeedFailed)`, after the batch of the items in flight is written. A flush that
/// asks for a stop (it returns false) ends the pass there: the results after that batch are not written, so a feed that had
/// run out ends as `Ended::Stopped` rather than `Ended::Exhausted` (its items were run, but not all stored).
pub fn batched_feed<F, S, R, W, E, Fl>(
    pass: FeedPass<'_, F>,
    read: impl Fn(&F::Item, &mut NativePath) -> Read + Sync,
    init: impl Fn() -> Result<S, E> + Sync,
    process: impl Fn(&mut S, &F::Item, &[u8]) -> Result<R, ItemError<E>> + Sync,
    batch: Batch,
    spill: Option<Spilling<'_, F::Item, ItemResult<R, E>>>,
    sink: Sink<W, Fl>,
) -> (W, Result<Ended, Halt<E>>)
where
    F: Feed,
    R: Send,
    W: Send,
    E: Send,
    Fl: FnMut(&mut W, &mut Kept<F::Item, R, E>) -> Result<bool, E> + Send,
{
    let Sink { writer, flush } = sink;
    let FeedPass { feed, opts, ctl } = pass;
    let size = batch.size.max(1);
    // The first error of a worker's setup, typed: the pipeline sees a failure, and the pass returns this.
    let setup_error: Mutex<Option<E>> = Mutex::new(None);
    let setup_error = &setup_error;
    let init = move || {
        init().map_err(|e| {
            setup_error.lock().unwrap_or_else(PoisonError::into_inner).keep_first(e);
            Failed::other("the pass's worker couldn't be set up".to_string())
        })
    };
    // Each item's own result, as the pipeline's: `Ok` around it, so the pipeline's own failure of the item is the file's.
    let process = |state: &mut S, _i: usize, item: &F::Item, bytes: &[u8]| -> Result<Result<R, ItemError<E>>, Failed> {
        Ok(process(state, item, bytes))
    };
    // A rendezvous: the sink hands a batch over only to a writer that is waiting for one. The vectors the writer is done
    // with come back on the other channel, to be kept again.
    let (to_writer, from_sink) = bounded::<Kept<F::Item, R, E>>(0);
    let (recycled_tx, recycled_rx) = unbounded::<Kept<F::Item, R, E>>();
    // Set when the writer failed or stopped: the pass ends, and nothing more is handed over.
    let failed = AtomicBool::new(false);
    let failed = &failed;
    let timing = Timing::default();
    let timing = &timing;
    let started = Instant::now();
    let paused_before = ctl.paused_total();

    let span = tracing::Span::current();
    let out = std::thread::scope(|s| {
        let span = &span;
        let writing = spawn_named(s, "pipeline-write".to_string(), span, move || {
            let writing_span = pg_span::pg_span!(tracing::Level::INFO, "pipeline.write");
            let _write = writing_span.enter();
            let mut written = 0usize;
            let mut writer = writer;
            let mut flush = flush;
            let mut outcome: Result<(), Halt<E>> = Ok(());
            let mut stopped = false;
            // The results of the batches received after the writer stopped: they are not written, so they stay owed.
            let mut discarded = 0usize;
            loop {
                let waiting = Instant::now();
                let received = {
                    let _idle = pg_span::idle_for("batch");
                    from_sink.recv()
                };
                let Ok(mut kept) = received else { break };
                pg_span::tick();
                timing.write_wait.add(waiting);
                if !stopped {
                    // The flush is a step of the writer's (items: the batch's results), named in its note, and the
                    // windows see its age while it runs.
                    let batch_no = timing.flushes.get() + 1;
                    pg_span::note(&format!("flush batch {batch_no}: {} results, {written} before it", kept.len()));
                    let mut step = pg_span::tally_timer(FLUSH_STEP);
                    step.items(count_u64(kept.len()));
                    timing.flush_since.store(pg_span::mono_ms().max(1), Ordering::Relaxed);
                    let flushing = Instant::now();
                    let flushed = panics::catch(AssertUnwindSafe(|| flush(&mut writer, &mut kept)));
                    timing.flush_since.store(0, Ordering::Relaxed);
                    timing.flushes.add(1);
                    drop(step);
                    match flushed {
                        Ok(Ok(true)) => {}
                        Ok(Ok(false)) => stopped = true,
                        Ok(Err(e)) => {
                            outcome = Err(Halt::Pass(e));
                            stopped = true;
                        }
                        Err(payload) => {
                            outcome = Err(Halt::Pipeline(Failed::panic(panics::message(&*payload).to_string())));
                            stopped = true;
                        }
                    }
                    timing.write.add(flushing);
                    if stopped {
                        failed.store(true, Ordering::SeqCst);
                    }
                } else {
                    discarded += kept.len();
                }
                written += kept.len();
                writing_span.items(count_u64(written));
                kept.clear();
                // Nothing waits for the vector once the sink has ended: the send then gives it back, and it is dropped.
                drop(recycled_tx.send(kept));
            }
            (writer, outcome, discarded)
        });

        let mut kept: Kept<F::Item, R, E> = Vec::with_capacity(size);
        let kept_now = timing.kept.share(0);
        let mut since = Instant::now();
        let ran = run_timed(
            FeedPass { feed, opts, ctl },
            read,
            init,
            process,
            spill,
            |sunk: Sunk<F::Item, ItemResult<R, E>>| -> Result<bool, Failed> {
                let Sunk { item, settled, read: len, .. } = sunk;
                // The pipeline's own failure of the item (its read, a panic) is the file's.
                let settled = match settled {
                    Settled::Ran(Ok(result)) => Settled::Ran(result),
                    Settled::Ran(Err(error)) => Settled::Ran(Err(ItemError::File(error))),
                    Settled::Stopped => Settled::Stopped,
                };
                if let Settled::Ran(result) = &settled {
                    ctl.add(len, result.is_err());
                }
                kept.push((item, settled));
                kept_now.set(count_u64(kept.len()));
                if failed.load(Ordering::SeqCst) {
                    return Ok(false);
                }
                let every = batch.every.is_some_and(|every| since.elapsed() >= every);
                if kept.len() >= size || every {
                    let wait = kept.len() >= 2 * size;
                    let handed = hand_over(&to_writer, &recycled_rx, &mut kept, size, wait, timing);
                    kept_now.set(count_u64(kept.len()));
                    if !handed {
                        failed.store(true, Ordering::SeqCst);
                        return Ok(false);
                    }
                    since = Instant::now();
                }
                Ok(!failed.load(Ordering::SeqCst))
            },
            timing,
            Some(batch),
        );
        // The results counted and not yet handed over are the last batch: written, unless the pass failed. The last
        // hand-over and the writer's end are the calling thread's `pipeline.drain` step.
        let drain = pg_span::tally_timer(DRAIN_STEP);
        // The writer ended before the last batch (the hand-over says so): its join below reports how it ended, and a panic
        // is resumed there.
        if ran.is_ok()
            && !failed.load(Ordering::SeqCst)
            && !kept.is_empty()
            && !hand_over(&to_writer, &recycled_rx, &mut kept, size, true, timing)
        {
            tracing::warn!("pipeline.last_batch_lost");
        }
        drop(to_writer);
        let joined = {
            let _idle = pg_span::idle_for("writer");
            writing.join()
        };
        drop(drain);
        let (writer, outcome, discarded) = match joined {
            Ok(done) => done,
            Err(panic) => std::panic::resume_unwind(panic),
        };
        // A stop the writer made on a batch leaves unwritten the results after it (the batches it discarded, and the last
        // kept ones it did not hand over). The feed may have run out before the stop was seen: such a pass is stopped, not
        // exhausted, so the files those results are for are still owed.
        let unwritten = discarded > 0 || (failed.load(Ordering::SeqCst) && !kept.is_empty());
        // A worker's setup that failed with the pass's error is that error; the writer's own comes next.
        let setup = setup_error.lock().unwrap_or_else(PoisonError::into_inner).take();
        let result = match (ran, outcome, setup) {
            (Ok(Ended::Exhausted), Ok(()), _) if unwritten => Ok(Ended::Stopped),
            (Ok(ended), Ok(()), _) => Ok(ended),
            (Err(_), _, Some(e)) => Err(Halt::Pass(e)),
            (Ok(_), Err(halt), _) | (Err(_), Err(halt @ Halt::Pass(_)), None) => Err(halt),
            (Err(e), Ok(()), None) => Err(Halt::Pipeline(e)),
            (Err(e), Err(Halt::Pipeline(w)), None) => {
                Err(Halt::Pipeline(e.context(&format!("and the writer ended with: {w}"))))
            }
        };
        (writer, result)
    });
    timing.report(started.elapsed(), ctl.paused_total().saturating_sub(paused_before), opts, true, out.1.is_ok());
    out
}

/// Hands the kept results to the writer, and keeps the vector the writer returns (or a new one) in their place. A
/// batch the writer is not waiting for is kept, to grow, unless `wait` (then the sink waits for the writer: the
/// `handover_wait` clock and a `pipeline.handover_wait` step, idle). Whether the writer is still there to take it.
fn hand_over<X>(
    to_writer: &Sender<Vec<X>>,
    recycled: &Receiver<Vec<X>>,
    kept: &mut Vec<X>,
    size: usize,
    wait: bool,
    timing: &Timing,
) -> bool {
    /// What became of the batch.
    enum Handed {
        /// The writer has it.
        Taken,
        /// The writer is busy: the batch is kept, to grow.
        Busy,
        /// The writer has ended.
        Gone,
    }
    let batch = std::mem::take(kept);
    let handed = if wait {
        let sent = {
            let _step = pg_span::tally_timer(HANDOVER_WAIT);
            let _idle = pg_span::idle_for("writer busy");
            let waiting = Instant::now();
            let sent = to_writer.send(batch);
            timing.handover_wait.add(waiting);
            sent
        };
        match sent {
            Ok(()) => Handed::Taken,
            Err(_) => Handed::Gone,
        }
    } else {
        match to_writer.try_send(batch) {
            Ok(()) => Handed::Taken,
            Err(TrySendError::Full(batch)) => {
                *kept = batch;
                Handed::Busy
            }
            Err(TrySendError::Disconnected(_)) => Handed::Gone,
        }
    };
    match handed {
        Handed::Taken => {
            *kept = recycled.try_recv().unwrap_or_else(|_| Vec::with_capacity(size));
            true
        }
        Handed::Busy => true,
        Handed::Gone => false,
    }
}

/// The error of an item that couldn't be read: a [`Class::Read`] whose text is `read`, then the I/O error.
fn read_error(e: std::io::Error) -> Failed {
    // A whole read whose length changed is its own failure, so a pass can tell it apart (`Failed::is_changed`).
    if e.get_ref().is_some_and(|inner| inner.is::<ChangedWhileRead>()) {
        if let Some(Ok(changed)) = e.into_inner().map(|inner| inner.downcast::<ChangedWhileRead>()) {
            return Failed::new(Class::Read, *changed);
        }
        return Failed::other("the file changed while it was read".to_string());
    }
    Failed::new(Class::Read, ReadFailure(e))
}

/// A failed read of an item, as the error of its failure: its text is `read`, and the I/O error is its source.
#[derive(Debug)]
struct ReadFailure(std::io::Error);

impl std::fmt::Display for ReadFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("read")
    }
}

impl std::error::Error for ReadFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// One item's read on a reader's thread: the pool its buffer comes from, the source its file is opened through, the
/// meters it adds to, the item's index (its turn in the pool), and where its read failed, if it did (`pipeline_open`, or
/// `pipeline_read` for a read or a gather: the failure class [`read_failed`] says it under).
struct Reader<'p> {
    pool: &'p Pool,
    source: &'p dyn FileSource,
    timing: &'p Timing,
    i: usize,
    /// The volume the feed says the item's file is on ([`Feed::volume`]).
    volume: Option<u64>,
    failed_at: Cell<&'static str>,
}

impl<'p> Reader<'p> {
    /// The file at `path`, opened for `access`: a `pipeline.open` step, its time on the `open` and `disk` clocks. An error
    /// passes the item's turn.
    fn open(&self, path: &NativePath, access: Access) -> std::io::Result<crate::source::Opened> {
        let step = pg_span::tally_timer(OPEN_STEP);
        let opening = Instant::now();
        let opened = self.source.open(path, access, self.volume);
        let took = opening.elapsed();
        drop(step);
        self.timing.open.add_time(took);
        self.timing.disk.add_time(took);
        if opened.is_err() {
            self.failed_at.set("pipeline_open");
            self.pool.pass(self.i);
        }
        opened
    }

    /// Makes room for `size` bytes in `lease`: a `pipeline.alloc` step, on the `alloc` clock.
    fn grow(&self, lease: &mut Lease<'_>, size: usize) -> std::io::Result<()> {
        let _step = pg_span::tally_timer(ALLOC_STEP);
        let growing = Instant::now();
        let grown = lease.grow_to(size);
        self.timing.alloc.add(growing);
        grown
    }

    /// `file`'s bytes from where it is to its end, into `lease`, in reads of [`READ_CHUNK`] with a tick between them: a
    /// `pipeline.disk` step (items: the bytes), on the `disk` clock, and counted as a read.
    fn read_rest(&self, file: &mut dyn ReadSeek, lease: &mut Lease<'_>) -> std::io::Result<()> {
        let mut step = pg_span::tally_timer(DISK_STEP);
        let reading = Instant::now();
        let before = lease.bytes.len();
        let read = loop {
            match (&mut *file).take(READ_CHUNK).read_to_end(&mut lease.bytes) {
                Ok(0) => break Ok(()),
                Ok(_) => pg_span::tick(),
                Err(e) => break Err(e),
            }
        };
        self.timing.disk.add(reading);
        let bytes = lease.bytes.len().saturating_sub(before);
        step.items(count_u64(bytes));
        drop(step);
        self.note(bytes);
        read
    }

    /// A read of `bytes` done: one more read for the meters.
    fn note(&self, bytes: usize) {
        pg_span::tick();
        self.timing.reads.add(1);
        self.timing.bytes.add(count_u64(bytes));
    }

    /// Read the file at `path` into a buffer from the pool, its size reserved in list order. `None` once the pass stops.
    /// Bytes not as many as the file's length when it was opened are an error ([`ChangedWhileRead`], section 7): the file
    /// changed while it was read, so nothing is made of them.
    fn whole(&self, path: &NativePath) -> Option<std::io::Result<Lease<'p>>> {
        let mut opened = match self.open(path, Access::Sequential) {
            Ok(opened) => opened,
            Err(e) => return Some(Err(e)),
        };
        let mut lease = self.pool.take(self.i, opened.size)?;
        if let Err(e) = self.grow(&mut lease, opened.size) {
            return Some(Err(e));
        }
        if let Err(e) = self.read_rest(opened.file.as_mut(), &mut lease) {
            return Some(Err(e));
        }
        if lease.bytes.len() != opened.size {
            let changed = ChangedWhileRead { opened: count_u64(opened.size), read: count_u64(lease.bytes.len()) };
            return Some(Err(std::io::Error::other(changed)));
        }
        Some(Ok(lease))
    }

    /// [`Read::Gather`] of the file at `path`: what `gather` makes of it, read from the reader's thread in its turn. Its
    /// buffer is taken in the item's turn, with room for the hint, before the read, so the reads in flight stay in list
    /// order. A file no longer than `hint` is read whole. Whatever `gather` doesn't give (`None`, or a panic) is the whole
    /// file, read from its start. The file is opened for reads here and there: the system reads no further ahead than
    /// each read asks (measured on an NVMe disk, its read-ahead after each end of a PNG cost a fifth of the rate). `None`
    /// once the pass stops.
    fn gather(
        &self,
        path: &NativePath,
        hint: usize,
        gather: fn(&mut dyn ReadSeek) -> std::io::Result<Option<Vec<u8>>>,
    ) -> Option<std::io::Result<Lease<'p>>> {
        let opened = match self.open(path, Access::Random) {
            Ok(opened) => opened,
            Err(e) => return Some(Err(e)),
        };
        let (mut file, size) = (opened.file, opened.size);
        if size <= hint {
            let mut lease = self.pool.take(self.i, size)?;
            if let Err(e) = self.grow(&mut lease, size) {
                return Some(Err(e));
            }
            return Some(self.read_rest(file.as_mut(), &mut lease).map(|()| lease));
        }
        let mut lease = self.pool.take(self.i, hint)?;
        // The gather reads through a meter: its reads and seeks are disk time (`pipeline.gather_disk`), the rest is its
        // parse of the container (`pipeline.gather_parse`), and the gather is a `pipeline.gather` step of both.
        let gathered = {
            let mut step = pg_span::tally_timer(GATHER_STEP);
            let mut metered = Metered::new(file.as_mut());
            let gathering = Instant::now();
            let gathered = panics::catch(AssertUnwindSafe(|| gather(&mut metered)));
            let took = gathering.elapsed();
            let io = metered.io.min(took);
            let parse = took.saturating_sub(io);
            pg_span::tally_here(GATHER_DISK, Some(io), metered.bytes);
            pg_span::tally_here(GATHER_PARSE, Some(parse), 0);
            self.timing.disk.add_time(io);
            self.timing.parse.add_time(parse);
            if let Ok(Ok(Some(bytes))) = &gathered {
                step.items(count_u64(bytes.len()));
            }
            gathered
        };
        match gathered {
            Ok(Ok(Some(bytes))) => {
                self.note(bytes.len());
                if let Err(e) = self.grow(&mut lease, bytes.len()) {
                    return Some(Err(e));
                }
                lease.bytes.extend_from_slice(&bytes);
                return Some(Ok(lease));
            }
            Ok(Err(e)) => return Some(Err(e)),
            Ok(Ok(None)) | Err(_) => {}
        }
        // Not gathered: the whole file, from its start (the gather may have moved the file's position).
        self.timing.gather_fallbacks.add(1);
        pg_span::tally_here(GATHER_FALLBACK, None, 1);
        if let Err(e) = file.seek(SeekFrom::Start(0)) {
            return Some(Err(e));
        }
        lease.bytes.clear();
        if let Err(e) = self.grow(&mut lease, size) {
            return Some(Err(e));
        }
        Some(self.read_rest(file.as_mut(), &mut lease).map(|()| lease))
    }
}

/// What ends a pass: its stop flag, its pool, its control, its reader gate, the end its sampler waits on, and the queue its
/// readers and its feed thread wait on.
#[derive(Clone, Copy)]
struct Ender<'a> {
    stop: &'a AtomicBool,
    pool: &'a Pool,
    ctl: &'a Control,
    gate: &'a ReaderGate,
    ending: &'a Ending,
    feed: &'a dyn Wake,
}

impl Ender<'_> {
    /// Stops the reading of a pass: the readers stop at their next checkpoint, a reader waiting for the pool, for the feed
    /// or parked at the gate stops waiting, and the readers paused at a checkpoint (which look at the stop under the pause
    /// lock, so the wake can't come between their check and their wait). The feed thread reads no page after the one it
    /// is in. The sampler ends. The workers then drop what they have not started.
    fn halt(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.pool.stop();
        self.gate.close();
        self.feed.wake();
        self.ending.end();
        self.ctl.wake();
    }
}

/// Ends the pass when the scope's closure returns (done, stopped, an error from `sink`, or a sink that said stop).
struct StopOnDrop<'a>(Ender<'a>);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.halt();
    }
}

/// File buffers within a count (`slots`), and no byte bound: a pass holds whatever its files in flight take. Grants are
/// in list order (item `i` after every item before it), so the disk is read in order and a large file is never passed
/// over by the smaller ones behind it.
struct Pool {
    slots: usize,
    state: Mutex<PoolState>,
    changed: Condvar,
    /// The readers' wait for their item's turn in the in-order grants.
    order_wait: Clock,
    /// The readers' wait, in their turn, for a slot: the workers are behind.
    capacity_wait: Clock,
}

struct PoolState {
    /// The next item to be granted.
    serving: usize,
    /// The buffers lent out.
    lent: usize,
    /// Never more than `slots` (lent and idle together), so made once with room for that many.
    idle: Vec<Vec<u8>>,
    stopped: bool,
}

/// A buffer lent out by the pool, given back when dropped.
struct Lease<'a> {
    pool: Option<&'a Pool>,
    bytes: Vec<u8>,
}

impl Lease<'_> {
    /// No buffer (a file not read whole).
    fn empty() -> Self {
        Lease { pool: None, bytes: Vec::new() }
    }

    /// Makes room for `size` bytes in the buffer (a gather's bytes, or the whole file). An allocation that fails is the
    /// item's error, not a panic.
    fn grow_to(&mut self, size: usize) -> std::io::Result<()> {
        let additional = size.saturating_sub(self.bytes.len());
        self.bytes.try_reserve_exact(additional).map_err(|e| std::io::Error::new(std::io::ErrorKind::OutOfMemory, e))
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if let Some(pool) = self.pool {
            pool.give(std::mem::take(&mut self.bytes));
        }
    }
}

impl Pool {
    /// A pool of `slots` buffers. The slots are at most [`MAX_SLOTS`], so the room made up front is bounded.
    fn new(slots: Slots) -> Pool {
        let slots = slots.get();
        let state = PoolState { serving: 0, lent: 0, idle: Vec::with_capacity(slots), stopped: false };
        Pool {
            slots,
            state: Mutex::new(state),
            changed: Condvar::new(),
            order_wait: Clock::default(),
            capacity_wait: Clock::default(),
        }
    }

    /// A buffer for item `i`, once the items before it have theirs and a slot is free. `None` once the pass stops. Its room
    /// for `size` bytes is the caller's to make ([`Lease::grow_to`]), which allocates fallibly and outside the pool's lock.
    ///
    /// The smallest idle buffer that is large enough is reused. If none is, the smallest idle one is handed out (the
    /// larger ones stay for the files that need them), and a new buffer is made only when none is idle. So there are
    /// never more buffers than slots, and a pass allocates once per slot, plus once per file larger than the buffer it
    /// is given.
    fn take(&self, i: usize, size: usize) -> Option<Lease<'_>> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if st.stopped {
                return None;
            }
            if st.serving == i && st.lent < self.slots {
                // Largest first, so the smallest is last.
                st.idle.sort_unstable_by_key(|b| std::cmp::Reverse(b.capacity()));
                let bytes = match st.idle.iter().rposition(|b| b.capacity() >= size) {
                    Some(k) => st.idle.remove(k),
                    None => {
                        let mut bytes = st.idle.pop().unwrap_or_default();
                        bytes.clear();
                        bytes
                    }
                };
                return Some(self.grant(&mut st, bytes));
            }
            // Its turn not come is the order's wait; its turn come, and no slot free, the capacity's.
            let (meter, class, reason) = if st.serving == i {
                (&self.capacity_wait, CAPACITY_WAIT, "pool slot")
            } else {
                (&self.order_wait, ORDER_WAIT, "pool turn")
            };
            let waiting = Instant::now();
            st = {
                let _idle = pg_span::idle_for(reason);
                self.changed.wait(st).unwrap_or_else(PoisonError::into_inner)
            };
            let waited = waiting.elapsed();
            meter.add_time(waited);
            pg_span::tally_here(class, Some(waited), 0);
        }
    }

    /// The buffers lent out now: the slots in use, for the windows.
    fn lent(&self) -> usize {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).lent
    }

    fn grant(&self, st: &mut PoolState, mut bytes: Vec<u8>) -> Lease<'_> {
        bytes.clear();
        st.serving += 1;
        st.lent += 1;
        self.changed.notify_all();
        Lease { pool: Some(self), bytes }
    }

    /// Item `i` takes no buffer (not read whole, or not readable): the next one is served once it is its turn.
    fn pass(&self, i: usize) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        while st.serving != i && !st.stopped {
            let waiting = Instant::now();
            st = {
                let _idle = pg_span::idle_for("pool turn");
                self.changed.wait(st).unwrap_or_else(PoisonError::into_inner)
            };
            let waited = waiting.elapsed();
            self.order_wait.add_time(waited);
            pg_span::tally_here(ORDER_WAIT, Some(waited), 0);
        }
        if st.serving == i {
            st.serving += 1;
            self.changed.notify_all();
        }
    }

    /// A buffer back from a worker, kept for the next file.
    fn give(&self, bytes: Vec<u8>) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.lent -= 1;
        st.idle.push(bytes);
        self.changed.notify_all();
    }

    fn stop(&self) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).stopped = true;
        self.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use pg_platform::native::{NativePath, Unit};
    use std::fs::File;

    use super::*;

    /// `s` as the system takes it: UTF-16 units on Windows, bytes elsewhere.
    #[cfg(windows)]
    fn units(s: &str) -> Vec<Unit> {
        s.encode_utf16().collect()
    }

    #[cfg(unix)]
    fn units(s: &str) -> Vec<Unit> {
        s.as_bytes().to_vec()
    }

    /// Options of `readers`, `workers` and `slots`, at normal priority.
    fn sized(readers: usize, workers: usize, slots: usize) -> Options {
        Options {
            readers: Readers::Fixed(NonZeroUsize::new(readers).unwrap()),
            workers: NonZeroUsize::new(workers).unwrap(),
            slots: Slots::new(slots).unwrap(),
            order: Order::Completion,
            priority: Priority::Normal,
            source: Arc::new(OsFiles),
        }
    }

    /// A pool of `slots` buffers.
    fn pool(slots: usize) -> Pool {
        Pool::new(Slots::new(slots).unwrap())
    }

    // A count of slots is at least one and at most the maximum; the defaults' arithmetic refuses what overflows.
    #[test]
    fn slots_out_of_range_are_refused() {
        assert_eq!(Slots::new(0), None);
        assert_eq!(Slots::new(MAX_SLOTS + 1), None);
        assert_eq!(Slots::new(MAX_SLOTS).map(Slots::get), Some(MAX_SLOTS));
        let n = |n: usize| NonZeroUsize::new(n).unwrap();
        assert_eq!(Options::slots(n(8), n(12)).map(Slots::get), Some(32));
        assert_eq!(Options::slots(n(8), n(MAX_SLOTS)), None, "past the maximum");
        assert_eq!(Options::slots(n(1), n(usize::MAX)), None, "2 × workers overflows");
        let refused = Options::sized(Readers::Fixed(n(8)), n(MAX_SLOTS), Priority::Normal).err();
        assert_eq!(refused, Some(SizeRefused::TooManySlots));
        let default = Options::new(Priority::Normal);
        assert_eq!(default.readers.max(), READERS);
        assert_eq!(Some(default.slots), Options::slots(default.readers.max(), default.workers));
    }

    /// What the pool holds: the leases lent, and no more buffers than slots.
    fn check(pool: &Pool, lent: &[&Lease]) {
        let st = pool.state.lock().unwrap();
        assert_eq!(st.lent, lent.len());
        assert!(st.idle.len() + st.lent <= pool.slots);
    }

    // Grants come in list order: an item waits for every item before it, whatever its size, and a large file is
    // granted as a small one is (no byte bound).
    #[test]
    fn pool_grants_in_list_order() {
        let pool = pool(4);
        let a = pool.take(0, 60).unwrap();
        std::thread::scope(|s| {
            let waiter = s.spawn(|| {
                pool.take(2, 50).map(|mut l| {
                    l.grow_to(50).unwrap();
                    l.bytes.capacity()
                })
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(!waiter.is_finished(), "item 2 waits for item 1's turn");
            pool.pass(1);
            assert!(waiter.join().unwrap().unwrap() >= 50);
        });
        let mut big = pool.take(3, 50 * usize::MIB).unwrap();
        big.grow_to(50 * usize::MIB).unwrap();
        assert!(big.bytes.capacity() >= 50 * usize::MIB, "a large file is granted beside the others");
        check(&pool, &[&a, &big]);
    }

    // Files of growing and shrinking sizes read one after another: one buffer, grown when a file needs more.
    #[test]
    fn a_pool_reuses_its_buffers_whatever_the_sizes() {
        let pool = pool(8);
        for (i, size) in [100, 300, 200, 1000, 50, 4000, 4000, 10].into_iter().enumerate() {
            let mut lease = pool.take(i, size).unwrap();
            lease.grow_to(size).unwrap();
            assert!(lease.bytes.capacity() >= size);
            check(&pool, &[&lease]);
            drop(lease);
            assert_eq!(pool.state.lock().unwrap().idle.len(), 1, "item {i}");
        }
        // Two in flight: two buffers. The larger is kept for a large file, the smaller grown for the next one.
        let a = pool.take(8, 5000).unwrap();
        let b = pool.take(9, 20).unwrap();
        check(&pool, &[&a, &b]);
        drop((a, b));
        let c = pool.take(10, 6000).unwrap();
        let d = pool.take(11, 5000).unwrap();
        check(&pool, &[&c, &d]);
        assert_eq!(pool.state.lock().unwrap().idle.len(), 0);
    }

    // However far ahead the readers are, there are never more buffers than slots: a reader waits for a slot.
    #[test]
    fn a_pool_lends_no_more_buffers_than_slots() {
        let pool = pool(3);
        let leases: Vec<Lease> = (0..3).map(|i| pool.take(i, 16 * usize::KIB).unwrap()).collect();
        check(&pool, &leases.iter().collect::<Vec<_>>());
        std::thread::scope(|s| {
            let waiter = s.spawn(|| {
                pool.take(3, 16 * usize::KIB).map(|mut l| {
                    l.grow_to(16 * usize::KIB).unwrap();
                    l.bytes.capacity()
                })
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(!waiter.is_finished(), "a fourth buffer while three are lent");
            drop(leases);
            assert!(waiter.join().unwrap().unwrap() >= 16 * usize::KIB);
        });
        check(&pool, &[]);
        assert_eq!(pool.state.lock().unwrap().idle.len(), 3);
    }

    #[test]
    fn a_stopped_pool_wakes_its_waiters() {
        let pool = pool(1);
        let held = pool.take(0, 10).unwrap();
        std::thread::scope(|s| {
            // One waits for its turn, one for a slot.
            let turn = s.spawn(|| pool.take(3, 10).is_none());
            let slot = s.spawn(|| pool.take(1, 10).is_none());
            std::thread::sleep(std::time::Duration::from_millis(50));
            pool.stop();
            assert!(turn.join().unwrap());
            assert!(slot.join().unwrap());
        });
        drop(held);
    }

    // A whole pass of small files with one slow worker, the readers far ahead of it: every file is read whole and
    // processed once, through slots and a channel far smaller than the pass.
    #[test]
    fn a_pass_reads_every_file_within_its_slots() {
        let dir = pg_testkit::run_folder("scratch_jobs", "pipeline").unwrap();
        let paths: Vec<String> = (0..200)
            .map(|i| {
                let path = dir.join(format!("{i}.bin"));
                std::fs::write(&path, vec![u8::try_from(i).unwrap(); 100 + i * 7]).unwrap();
                path.to_str().unwrap().to_string()
            })
            .collect();
        let opts = sized(4, 1, 6);
        let mut seen = vec![false; paths.len()];
        run(
            Pass { items: &paths, opts: &opts, ctl: &Control::new() },
            |p, wide| {
                wide.set(&[&units(p)]);
                Read::File
            },
            || Ok::<(), Failed>(()),
            |_, i, bytes| {
                std::thread::sleep(std::time::Duration::from_micros(200));
                assert_eq!(bytes.len(), 100 + i * 7);
                assert!(bytes.iter().all(|&b| usize::from(b) == i));
                Ok::<(), Failed>(())
            },
            |i, out, _| {
                out.unwrap();
                assert!(!std::mem::replace(&mut seen[i], true));
                Ok(true)
            },
        )
        .unwrap();
        assert!(seen.iter().all(|&s| s));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Runs `f` on a thread of its own, and fails if it takes longer than a pass of a few files ever should: a
    /// regression that hangs the pass fails the test instead of hanging it.
    fn within_timeout<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            tx.send(f()).expect("the caller waits for the result");
        });
        let out = rx.recv_timeout(std::time::Duration::from_secs(60)).expect("the pass hung (or panicked)");
        worker.join().unwrap();
        out
    }

    /// `count` small files in a new folder, with their indices.
    fn numbered_files(name: &str, count: usize) -> (std::path::PathBuf, Vec<(usize, String)>) {
        let dir = pg_testkit::run_folder("scratch_jobs", name).unwrap();
        let items = (0..count)
            .map(|i| {
                let path = dir.join(format!("{i}.bin"));
                std::fs::write(&path, vec![u8::try_from(i).unwrap(); 10 + i]).unwrap();
                (i, path.to_str().unwrap().to_string())
            })
            .collect();
        (dir, items)
    }

    /// Each item's result in a pass whose `read` or `process` panics on item 3, and how many times `init` ran.
    fn a_pass_panicking_on_item_3(in_read: bool) -> (Vec<Option<Result<usize, bool>>>, u64) {
        let (dir, items) = numbered_files(if in_read { "pipeline-read-panic" } else { "pipeline-panic" }, 8);
        let opts = sized(2, 2, 4);
        let inits = Counter::new();
        let mut results = vec![None; items.len()];
        run(
            Pass { items: &items, opts: &opts, ctl: &Control::new() },
            |(i, p), wide| {
                assert!(!(in_read && *i == 3), "item 3 can't be read");
                wide.set(&[&units(p)]);
                Read::File
            },
            || {
                inits.add(1);
                Ok::<(), Failed>(())
            },
            |_, i, bytes| {
                assert!(in_read || i != 3, "item 3 can't be processed");
                Ok::<usize, Failed>(bytes.len())
            },
            |i, out, _| {
                // `Err(true)`: the item's error is a panic.
                results[i] = Some(out.map_err(|e| e.is_panic()));
                Ok(true)
            },
        )
        .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        (results, inits.get())
    }

    // A stop asked while item 5 is processed ends the reading, and the pass sinks every item that ran: item 5's result
    // too, which lands after the quick items' (it sleeps first). Nothing that had not started runs.
    #[test]
    fn a_stop_sinks_the_items_in_flight_and_runs_no_more() {
        let (dir, items) = numbered_files("pipeline-stop", 40);
        let opts = sized(2, 4, 8);
        let ctl = Control::new();
        let ran = Mutex::new(Vec::new());
        let sunk = Mutex::new(Vec::new());
        run(
            Pass { items: &items, opts: &opts, ctl: &ctl },
            |(_, p), wide| {
                wide.set(&[&units(p)]);
                Read::File
            },
            || Ok::<(), Failed>(()),
            |_, i, _| {
                ran.lock().unwrap().push(i);
                if i == 5 {
                    ctl.request_stop();
                    std::thread::sleep(std::time::Duration::from_millis(150));
                }
                Ok::<usize, Failed>(i)
            },
            |i, out, _| {
                assert_eq!(out.unwrap(), i, "the item's own result");
                sunk.lock().unwrap().push(i);
                Ok(true)
            },
        )
        .unwrap();
        let mut ran = ran.into_inner().unwrap();
        let mut sunk = sunk.into_inner().unwrap();
        ran.sort_unstable();
        sunk.sort_unstable();
        assert_eq!(sunk, ran, "every item that ran has its result sunk");
        assert!(sunk.contains(&5), "the item the stop was asked in has its result");
        assert!(ran.len() < items.len(), "the items not started were not run");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // A sink that says stop ends the pass at once: it is not called again, and nothing is drained after it.
    #[test]
    fn a_sink_that_says_stop_is_not_called_again() {
        let (dir, items) = numbered_files("pipeline-sink-stop", 20);
        let opts = sized(2, 2, 4);
        let mut calls = 0;
        run(
            Pass { items: &items, opts: &opts, ctl: &Control::new() },
            |(_, p), wide| {
                wide.set(&[&units(p)]);
                Read::File
            },
            || Ok::<(), Failed>(()),
            |_, i, _| Ok::<_, Failed>(i),
            |_, _, _| {
                calls += 1;
                Ok(false)
            },
        )
        .unwrap();
        assert_eq!(calls, 1, "the sink is called once");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_panic_in_process_is_that_items_error_and_the_pass_goes_on() {
        let (results, inits) = within_timeout(|| a_pass_panicking_on_item_3(false));
        for (i, result) in results.iter().enumerate() {
            let expected = if i == 3 { Err(true) } else { Ok(10 + i) };
            assert_eq!(result.as_ref(), Some(&expected), "item {i}");
        }
        // Two workers, and the one that panicked made its state again.
        assert_eq!(inits, 3);
    }

    #[test]
    fn a_panic_in_read_is_that_items_error_and_the_pass_goes_on() {
        let (results, inits) = within_timeout(|| a_pass_panicking_on_item_3(true));
        for (i, result) in results.iter().enumerate() {
            let expected = if i == 3 { Err(true) } else { Ok(10 + i) };
            assert_eq!(result.as_ref(), Some(&expected), "item {i}");
        }
        assert_eq!(inits, 2);
    }

    #[test]
    fn a_failed_init_fails_the_pass() {
        let outcome = within_timeout(|| {
            let (dir, items) = numbered_files("pipeline-init", 4);
            let opts = sized(2, 2, 4);
            let outcome = run(
                Pass { items: &items, opts: &opts, ctl: &Control::new() },
                |(_, p), wide| {
                    wide.set(&[&units(p)]);
                    Read::File
                },
                || -> Result<(), Failed> { panic!("no state") },
                |_, _, _| Ok::<(), Failed>(()),
                |_, _, _| Ok(true),
            );
            std::fs::remove_dir_all(&dir).unwrap();
            outcome
        });
        let error = outcome.unwrap_err();
        assert_eq!(error.class(), Class::Panic, "a panic in the setup, by its kind and not its text: {error}");
        let error = format!("{error:#}");
        assert!(error.contains("worker setup") && error.contains("no state"), "{error}");
    }

    // `sink` fails while the job is paused: the readers paused at their checkpoint (two of them) stop waiting, and
    // the pass returns its error without a resume.
    #[test]
    fn a_sink_error_while_paused_returns_without_a_resume() {
        let outcome = within_timeout(|| {
            let (dir, items) = numbered_files("pipeline-paused", 40);
            let opts = sized(2, 1, 64);
            let ctl = Control::new();
            let outcome = run(
                Pass { items: &items, opts: &opts, ctl: &ctl },
                |(_, p), wide| {
                    wide.set(&[&units(p)]);
                    Read::File
                },
                || Ok::<(), Failed>(()),
                |_, _, _| Ok::<(), Failed>(()),
                |_, _, _| {
                    ctl.set_paused(true);
                    // Time for both readers to come back to their checkpoint and wait there.
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    Err(Failed::other("the sink fails".to_string()))
                },
            );
            std::fs::remove_dir_all(&dir).unwrap();
            (outcome.map_err(|e| e.to_string()), ctl.is_paused())
        });
        assert_eq!(outcome, (Err("the sink fails".to_string()), true));
    }

    // A file opens as std opens it: a long path (verbatim), a name outside ASCII, and a missing file's error.
    #[test]
    fn files_open_as_std_opens_them() {
        let root = pg_testkit::run_folder("scratch_jobs", "open").unwrap();
        let mut dir = root.clone();
        while dir.as_os_str().len() < 300 {
            dir.push("a-folder-name-of-forty-characters-long--");
        }
        std::fs::create_dir_all(&dir).unwrap();
        let mut wide = NativePath::default();
        for name in ["f.bin", "fotografía ñandú 写真.jpg"] {
            let path = dir.join(name);
            std::fs::write(&path, name.as_bytes()).unwrap();
            wide.set(&[&units(path.to_str().unwrap())]);
            let mut bytes = Vec::new();
            assert_eq!(pg_platform::file::open_read(&wide).unwrap().read_to_end(&mut bytes).unwrap(), name.len());
            assert_eq!(bytes, name.as_bytes());
        }
        wide.set(&[&units(dir.join("missing.jpg").to_str().unwrap())]);
        let ours = pg_platform::file::open_read(&wide).unwrap_err();
        let std = File::open(dir.join("missing.jpg")).unwrap_err();
        assert_eq!((ours.kind(), ours.raw_os_error()), (std.kind(), std.raw_os_error()));
        std::fs::remove_dir_all(&root).unwrap();
    }
    /// Four files of 5000, 6000, 7000 and 300 bytes, each read by [`Read::Gather`] with a hint of 1000: the length each
    /// gives `process`. The gather gives 10 bytes for the first, nothing for the second, and panics for the third; the
    /// fourth is no longer than the hint.
    fn a_gather_pass() -> Vec<usize> {
        let dir = pg_testkit::run_folder("scratch_jobs", "pipeline-gather").unwrap();
        let items: Vec<(usize, String)> = [5000usize, 6000, 7000, 300]
            .into_iter()
            .enumerate()
            .map(|(i, n)| {
                let path = dir.join(format!("{i}.bin"));
                std::fs::write(&path, vec![u8::try_from(i).unwrap(); n]).unwrap();
                (i, path.to_str().unwrap().to_string())
            })
            .collect();
        let opts = sized(2, 2, 4);
        let mut lengths = vec![0; items.len()];
        run(
            Pass { items: &items, opts: &opts, ctl: &Control::new() },
            |(_, p), wide| {
                wide.set(&[&units(p)]);
                Read::Gather {
                    hint: 1000,
                    gather: |file| match file.seek(SeekFrom::End(0)).unwrap() {
                        5000 => Ok(Some(vec![9; 10])),
                        6000 => Ok(None),
                        7000 => panic!("a gather that panics"),
                        _ => panic!("a file no longer than the hint is not gathered"),
                    },
                }
            },
            || Ok::<(), Failed>(()),
            |_, _, bytes| Ok::<usize, Failed>(bytes.len()),
            |i, out, _| {
                lengths[i] = out.unwrap();
                Ok(true)
            },
        )
        .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        lengths
    }

    #[test]
    fn a_gather_gives_its_bytes_and_a_file_it_gives_nothing_for_is_read_whole() {
        assert_eq!(within_timeout(a_gather_pass), [10, 6000, 7000, 300]);
    }

    /// The reads in flight of a [`Slow`] source: now, and the most at once.
    #[derive(Default)]
    struct InFlight {
        reads: Mutex<Reads>,
    }

    /// The reads in flight now, and the most at once: the readers that read a file each add and take off.
    #[derive(Default)]
    struct Reads {
        now: usize,
        most: usize,
    }

    impl InFlight {
        fn begin(&self) {
            let mut reads = self.reads.lock().unwrap_or_else(PoisonError::into_inner);
            reads.now += 1;
            reads.most = reads.most.max(reads.now);
        }

        fn end(&self) {
            self.reads.lock().unwrap_or_else(PoisonError::into_inner).now -= 1;
        }

        fn most(&self) -> usize {
            self.reads.lock().unwrap_or_else(PoisonError::into_inner).most
        }
    }

    /// A source of 64 KiB files whose first read of each sleeps `delay`, counting the reads in flight: a disk whose
    /// throughput grows with the readers.
    struct Slow {
        delay: Duration,
        flight: Arc<InFlight>,
    }

    struct SlowFile {
        data: std::io::Cursor<Vec<u8>>,
        delay: Duration,
        flight: Arc<InFlight>,
        slept: bool,
    }

    impl std::io::Read for SlowFile {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if !std::mem::replace(&mut self.slept, true) {
                self.flight.begin();
                std::thread::sleep(self.delay);
                self.flight.end();
            }
            self.data.read(buf)
        }
    }

    impl std::io::Seek for SlowFile {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            self.data.seek(pos)
        }
    }

    impl FileSource for Slow {
        fn open(
            &self,
            _path: &NativePath,
            _access: Access,
            _volume: Option<u64>,
        ) -> std::io::Result<crate::source::Opened> {
            let file = SlowFile {
                data: std::io::Cursor::new(vec![7; 64 * usize::KIB]),
                delay: self.delay,
                flight: self.flight.clone(),
                slept: false,
            };
            Ok(crate::source::Opened { file: Box::new(file), size: 64 * usize::KIB })
        }
    }

    /// Options of `readers` tuned from one reader up to `max`, with windows of 20 ms, over a [`Slow`] source of `delay`.
    fn tuned(max: usize, delay: Duration) -> (Options, Arc<InFlight>) {
        let flight = Arc::new(InFlight::default());
        let cfg = crate::tuner::TunerConfig::scaled(Duration::from_millis(20));
        let one = NonZeroUsize::MIN;
        let tuner =
            Arc::new(Mutex::new(Tuner::new(cfg, crate::tuner::Prior { start: one, expected: None, fallback: one })));
        let tuning = Tuning { max: NonZeroUsize::new(max).unwrap(), tuner, on_change: None };
        let mut opts = Options::sized(Readers::Auto(tuning), NonZeroUsize::new(2).unwrap(), Priority::Normal).unwrap();
        opts.source = Arc::new(Slow { delay, flight: flight.clone() });
        (opts, flight)
    }

    /// A pass of `items` over `opts` (its source a [`Slow`] one) whose process does nothing: the results it sank.
    fn pass_of(items: usize, opts: &Options, ctl: &Control) -> usize {
        let paths: Vec<usize> = (0..items).collect();
        let mut sunk = 0;
        run(
            Pass { items: &paths, opts, ctl },
            |_, wide| {
                wide.set(&[&units("x")]);
                Read::File
            },
            || Ok::<(), Failed>(()),
            |_, _, bytes| Ok::<usize, Failed>(bytes.len()),
            |_, out, _| {
                assert_eq!(out.unwrap(), 64 * usize::KIB, "a whole file of the source");
                sunk += 1;
                Ok(true)
            },
        )
        .unwrap();
        sunk
    }

    /// A source whose file holds `actual` bytes but was `listed` long when it was opened: it changed while it was read.
    struct Changing {
        listed: usize,
        actual: usize,
    }

    impl FileSource for Changing {
        fn open(
            &self,
            _path: &NativePath,
            _access: Access,
            _volume: Option<u64>,
        ) -> std::io::Result<crate::source::Opened> {
            let file = std::io::Cursor::new(vec![7; self.actual]);
            Ok(crate::source::Opened { file: Box::new(file), size: self.listed })
        }
    }

    /// One item read as `how` from a [`Changing`] source: its result, as the bytes processed or whether its failure is a
    /// changed read.
    fn read_changing(listed: usize, actual: usize, how: Read) -> Vec<Result<usize, bool>> {
        let mut opts = sized(1, 1, 4);
        opts.source = Arc::new(Changing { listed, actual });
        let mut outcomes = Vec::new();
        run(
            Pass { items: &[0usize], opts: &opts, ctl: &Control::new() },
            |_, wide| {
                wide.set(&[&units("x")]);
                how
            },
            || Ok::<(), Failed>(()),
            |_, _, bytes| Ok::<usize, Failed>(bytes.len()),
            |_, out, _| {
                outcomes.push(out.map_err(|e| e.is_changed()));
                Ok(true)
            },
        )
        .unwrap();
        outcomes
    }

    // A whole read whose bytes are not the file's length at its open (it shrank or grew while it was read) is a changed
    // read, a failure of its own (section 7); one whose length held is read. A gather's bytes are its own length on
    // purpose, and are not checked.
    #[test]
    fn a_whole_read_whose_length_changed_is_a_changed_read() {
        assert_eq!(read_changing(100, 60, Read::File), vec![Err(true)], "shrank");
        assert_eq!(read_changing(100, 140, Read::File), vec![Err(true)], "grew");
        assert_eq!(read_changing(100, 100, Read::File), vec![Ok(100)], "held");
        let gather = Read::Gather { hint: 10, gather: |_| Ok(Some(vec![1, 2, 3])) };
        assert_eq!(read_changing(100, 100, gather), vec![Ok(3)], "a gathered header");
    }

    // A fixed count lets every reader through: no more reads are in flight than the readers.
    #[test]
    fn a_fixed_count_reads_no_more_at_once_than_its_readers() {
        let flight = Arc::new(InFlight::default());
        let mut opts = sized(3, 2, 8);
        opts.source = Arc::new(Slow { delay: Duration::from_millis(2), flight: flight.clone() });
        assert_eq!(within_timeout(move || pass_of(60, &opts, &Control::new())), 60);
        assert!(flight.most() <= 3);
    }

    // A pass of fewer items than its readers starts no more readers than items, and the parked readers are released
    // when the items run out: the pass ends, the scope joins.
    #[test]
    fn readers_parked_at_the_gate_are_released_when_the_items_run_out() {
        let (opts, flight) = tuned(16, Duration::from_millis(1));
        assert_eq!(within_timeout(move || pass_of(5, &opts, &Control::new())), 5);
        assert_eq!(flight.most(), 1, "one reader let through, the others parked");
    }

    // A stop while readers are parked ends the pass.
    #[test]
    fn a_stop_with_readers_parked_ends_the_pass() {
        let (opts, _) = tuned(8, Duration::from_millis(5));
        let sunk = within_timeout(move || {
            let ctl = Control::new();
            let paths: Vec<usize> = (0..10_000).collect();
            let mut sunk = 0usize;
            run(
                Pass { items: &paths, opts: &opts, ctl: &ctl },
                |_, wide| {
                    wide.set(&[&units("x")]);
                    Read::File
                },
                || Ok::<(), Failed>(()),
                |_, _, _| Ok::<(), Failed>(()),
                |_, _, _| {
                    sunk += 1;
                    if sunk == 20 {
                        ctl.request_stop();
                    }
                    Ok(true)
                },
            )
            .unwrap();
            sunk
        });
        assert!(sunk < 10_000, "the stop ended the pass after {sunk}");
    }

    // A pause while readers are parked, then a resume, and the pass completes.
    #[test]
    fn a_pause_with_readers_parked_completes_after_the_resume() {
        let (opts, _) = tuned(8, Duration::from_millis(1));
        let sunk = within_timeout(move || {
            let ctl = Arc::new(Control::new());
            ctl.set_paused(true);
            let resume = ctl.clone();
            let resumer = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                resume.set_paused(false);
            });
            let sunk = pass_of(200, &opts, &ctl);
            resumer.join().unwrap();
            sunk
        });
        assert_eq!(sunk, 200);
    }

    // A lease grown past its first room is given back as one buffer, kept at its grown size for the next file.
    #[test]
    fn a_grown_lease_is_given_back_as_one_buffer() {
        let pool = pool(4);
        let mut lease = pool.take(0, 100).unwrap();
        lease.grow_to(5000).unwrap();
        assert!(lease.bytes.capacity() >= 5000);
        check(&pool, &[&lease]);
        drop(lease);
        check(&pool, &[]);
        let st = pool.state.lock().unwrap();
        assert_eq!(st.idle.len(), 1);
        assert!(st.idle.iter().all(|b| b.capacity() >= 5000));
    }

    /// `pool.take(i, size)` on a thread of its own: the capacity granted (`None` once the pool stops), sent to the
    /// receiver, with the thread's handle for the test to join once it has the answer. A test waits for the answer with a
    /// timeout, so a take that never comes back fails the test instead of hanging it.
    fn take_on_thread(
        pool: &Arc<Pool>,
        i: usize,
        size: usize,
    ) -> (std::sync::mpsc::Receiver<Option<usize>>, std::thread::JoinHandle<()>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let pool = Arc::clone(pool);
        let taker = std::thread::spawn(move || {
            tx.send(pool.take(i, size).map(|mut lease| {
                lease.grow_to(size).unwrap();
                lease.bytes.capacity()
            }))
            .expect("the test waits for the grant");
        });
        (rx, taker)
    }

    // A take that waits for a slot is granted when a buffer comes back, and a stop ends one that waits: it returns
    // `None`.
    #[test]
    fn a_take_waiting_for_a_slot_is_granted_when_one_is_back_or_ended_by_a_stop() {
        within_timeout(|| {
            let pool = Arc::new(pool(1));
            let a = pool.take(0, 60).unwrap();
            let (waiting, taker) = take_on_thread(&pool, 1, 50);
            assert!(
                matches!(
                    waiting.recv_timeout(std::time::Duration::from_millis(100)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ),
                "a second buffer while the one slot is lent"
            );
            drop(a);
            let granted =
                waiting.recv_timeout(std::time::Duration::from_secs(10)).expect("granted once a slot is back");
            assert!(granted.is_some_and(|capacity| capacity >= 50));
            taker.join().unwrap();
            let b = pool.take(2, 10).unwrap();
            let (waiting, taker) = take_on_thread(&pool, 3, 10);
            pool.stop();
            let ended = waiting.recv_timeout(std::time::Duration::from_secs(10)).expect("the stop ends the take");
            assert_eq!(ended, None);
            taker.join().unwrap();
            drop(b);
        });
    }
}

#[cfg(test)]
mod batched_tests {
    use pg_platform::priority::Priority;

    use super::*;

    fn options() -> Options {
        let mut opts = Options::new(Priority::Normal);
        opts.workers = NonZeroUsize::new(2).unwrap();
        opts
    }

    fn no_file(_: &usize, _: &mut NativePath) -> Read {
        Read::Streamed { bytes: 0 }
    }

    /// Each item's result: the item itself.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "the pass's callback must return a `Result`, and an item's result is its own value"
    )]
    fn itself(_: &mut (), i: &usize, _: &[u8]) -> Result<usize, ItemError<Failed>> {
        Ok(*i)
    }

    // A worker's setup that fails with the pass's error halts the pass with that error, typed (D3): not a failure of the
    // pipeline's own, and not a text to read it back from.
    #[test]
    fn a_failed_setup_is_the_passes_own_error() {
        #[derive(Debug, PartialEq)]
        struct NoMaker;
        let items: Vec<usize> = (0..10).collect();
        let ctl = Control::new();
        let (_, result) = batched(
            Pass { items: &items, opts: &options(), ctl: &ctl },
            no_file,
            || Err::<(), NoMaker>(NoMaker),
            |_, i, _| Ok::<usize, ItemError<NoMaker>>(*i),
            Batch { size: 100, every: None },
            (),
            |_, batch| {
                batch.clear();
                Ok(true)
            },
        );
        assert!(matches!(result, Err(Halt::Pass(NoMaker))), "{result:?}");
    }

    // A worker's setup that panics is the pipeline's own failure, a panic by its class (D1): never the pass's error, which
    // the setup didn't give.
    #[test]
    fn a_setup_that_panics_is_the_pipelines_failure() {
        let items: Vec<usize> = (0..10).collect();
        let ctl = Control::new();
        let (_, result) = batched(
            Pass { items: &items, opts: &options(), ctl: &ctl },
            no_file,
            || -> Result<(), Failed> { panic!("no state") },
            itself,
            Batch { size: 100, every: None },
            (),
            |_, batch| {
                batch.clear();
                Ok(true)
            },
        );
        assert!(matches!(&result, Err(Halt::Pipeline(failed)) if failed.is_panic()), "{result:?}");
    }

    // An item's pass error reaches the flush with its item, and the flush halts the pass with it (D2).
    #[test]
    fn an_items_pass_error_halts_the_pass_through_the_flush() {
        let items: Vec<usize> = (0..300).collect();
        let ctl = Control::new();
        let (_, result) = batched(
            Pass { items: &items, opts: &options(), ctl: &ctl },
            no_file,
            || Ok::<(), String>(()),
            |_, i, _| if *i == 7 { Err(ItemError::Pass(format!("item {i}"))) } else { Ok(*i) },
            Batch { size: 50, every: None },
            (),
            |_, batch| {
                for (item, result) in batch.drain(..) {
                    if let Err(ItemError::Pass(e)) = result {
                        assert_eq!(*item, 7, "the error comes with its item");
                        return Err(e);
                    }
                }
                Ok(true)
            },
        );
        assert!(matches!(&result, Err(Halt::Pass(e)) if e == "item 7"), "{result:?}");
    }

    // Every result reaches the writer, in batches, and the writer's state comes back with the pass's `Ok`.
    #[test]
    fn every_result_is_written_and_the_writer_comes_back() {
        let items: Vec<usize> = (0..1000).collect();
        let ctl = Control::new();
        let (written, result) = batched(
            Pass { items: &items, opts: &options(), ctl: &ctl },
            no_file,
            || Ok::<(), Failed>(()),
            |_, i, _| Ok::<_, ItemError<Failed>>(*i * 2),
            Batch { size: 100, every: None },
            Vec::new(),
            |written: &mut Vec<usize>, batch| {
                written.extend(batch.drain(..).filter_map(|(_, r)| r.ok()));
                Ok(true)
            },
        );
        result.unwrap();
        let mut got = written;
        got.sort_unstable();
        assert_eq!(got, (0..1000).map(|i| i * 2).collect::<Vec<_>>());
        assert_eq!(ctl.snapshot().done, 1000);
    }

    // The count goes on while a write waits: a count held behind the write would stop at one batch.
    #[test]
    fn the_count_goes_on_while_a_write_waits() {
        let items: Vec<usize> = (0..400).collect();
        let ctl = Control::new();
        let (_, result) = batched(
            Pass { items: &items, opts: &options(), ctl: &ctl },
            no_file,
            || Ok::<(), Failed>(()),
            itself,
            Batch { size: 100, every: None },
            (),
            |_, batch| {
                pg_testkit::wait_until(
                    Duration::from_secs(20),
                    || "the count to reach 150 behind the write",
                    || ctl.snapshot().done >= 150,
                );
                batch.clear();
                Ok(true)
            },
        );
        result.unwrap();
        assert_eq!(ctl.snapshot().done, 400);
    }

    // A write that asks to stop ends the pass: nothing is written after it, and the pass is `Ok`.
    #[test]
    fn a_stop_from_the_writer_writes_nothing_more() {
        let items: Vec<usize> = (0..1000).collect();
        let ctl = Control::new();
        let mut calls = 0;
        let (_, result) = batched(
            Pass { items: &items, opts: &options(), ctl: &ctl },
            no_file,
            || Ok::<(), Failed>(()),
            itself,
            Batch { size: 100, every: None },
            (),
            |_, batch| {
                batch.clear();
                calls += 1;
                Ok(false)
            },
        );
        result.unwrap();
        assert_eq!(calls, 1, "the writer is called once");
    }

    // A write that fails ends the pass with its error, and the writer's state still holds what was written before.
    #[test]
    fn an_error_from_the_writer_keeps_what_was_written_before() {
        let items: Vec<usize> = (0..1000).collect();
        let ctl = Control::new();
        let (written, result) = batched(
            Pass { items: &items, opts: &options(), ctl: &ctl },
            no_file,
            || Ok::<(), Failed>(()),
            itself,
            Batch { size: 100, every: None },
            Vec::new(),
            |written: &mut Vec<usize>, batch| {
                if written.len() >= 100 {
                    return Err(Failed::other("disk full".to_string()));
                }
                written.extend(batch.drain(..).map(|(i, _)| *i));
                Ok(true)
            },
        );
        assert!(result.is_err());
        assert!(written.len() >= 100);
    }

    // A panic in a write is the pass's error, not a crash, and the writer's state comes back.
    #[test]
    fn a_panic_in_the_writer_is_the_passes_error() {
        let items: Vec<usize> = (0..300).collect();
        let ctl = Control::new();
        let (_, result) = batched(
            Pass { items: &items, opts: &options(), ctl: &ctl },
            no_file,
            || Ok::<(), Failed>(()),
            itself,
            Batch { size: 100, every: None },
            (),
            |_, batch| -> Result<bool, Failed> {
                batch.clear();
                panic!("a write panics");
            },
        );
        let error = result.unwrap_err();
        assert!(matches!(&error, Halt::Pipeline(failed) if failed.is_panic()), "{error}");
    }

    // A batch is never held longer than twice the batch size, however slow the writes are.
    #[test]
    fn no_batch_grows_past_twice_the_size() {
        let items: Vec<usize> = (0..2000).collect();
        let ctl = Control::new();
        let (largest, result) = batched(
            Pass { items: &items, opts: &options(), ctl: &ctl },
            no_file,
            || Ok::<(), Failed>(()),
            itself,
            Batch { size: 50, every: None },
            0usize,
            |largest: &mut usize, batch| {
                *largest = (*largest).max(batch.len());
                std::thread::sleep(Duration::from_millis(2));
                batch.clear();
                Ok(true)
            },
        );
        result.unwrap();
        assert!(largest <= 100, "a batch of {largest} results");
        assert!(largest >= 50);
    }
}

#[cfg(test)]
mod feed_tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;

    use pg_model::containers::SetExt as _;

    use crate::source::Opened;

    use super::*;

    /// Options of `workers` workers, at the default readers and slots.
    fn options(workers: usize) -> Options {
        let mut opts = Options::new(Priority::Normal);
        opts.workers = NonZeroUsize::new(workers).unwrap();
        opts
    }

    /// Options of `workers` workers, delivering by index through a window of `window` rows.
    fn indexed(workers: usize, window: usize) -> Options {
        let mut opts = options(workers);
        opts.order = Order::Index { window_rows: NonZeroUsize::new(window).unwrap() };
        opts
    }

    /// A folder for a test's spill, under the test's scratch root. It does not exist yet: the spill makes it.
    fn spill_folder(name: &str) -> PathBuf {
        pg_testkit::run_folder("jobs", name).unwrap().join("spill")
    }

    /// The numbers `0..count` in pages of `page`, counting the items given in `given`.
    struct Numbers {
        next: usize,
        count: usize,
        page: usize,
        given: Arc<Counter>,
    }

    impl Feed for Numbers {
        type Item = usize;

        fn next_page(&mut self, want: usize) -> Result<Option<Vec<usize>>, FeedError> {
            if self.next >= self.count {
                return Ok(None);
            }
            let end = (self.next + self.page.min(want)).min(self.count);
            let page: Vec<usize> = (self.next..end).collect();
            self.next = end;
            self.given.add(count_u64(page.len()));
            Ok(Some(page))
        }

        fn size_hint(&self) -> Option<usize> {
            Some(self.count - self.next)
        }
    }

    /// A feed of empty pages, which asks for a stop at its 1000th fetch and ends at its millionth.
    struct Empty<'c> {
        fetches: Arc<AtomicUsize>,
        ctl: &'c Control,
    }

    impl Feed for Empty<'_> {
        type Item = usize;

        fn next_page(&mut self, _want: usize) -> Result<Option<Vec<usize>>, FeedError> {
            let fetch = self.fetches.fetch_add(1, Ordering::SeqCst) + 1;
            if fetch == 1000 {
                self.ctl.request_stop();
            }
            if fetch >= 1_000_000 {
                return Ok(None);
            }
            Ok(Some(Vec::new()))
        }
    }

    /// A feed of one item a page, which fails once it has given `after` items.
    struct Breaks {
        given: usize,
        after: usize,
    }

    impl Feed for Breaks {
        type Item = usize;

        fn next_page(&mut self, _want: usize) -> Result<Option<Vec<usize>>, FeedError> {
            if self.given >= self.after {
                return Err(Failed::other("the feed broke".to_string()));
            }
            let item = self.given;
            self.given += 1;
            Ok(Some(vec![item]))
        }
    }

    /// A source that refuses every file: every open fails.
    struct Refuse;

    impl FileSource for Refuse {
        fn open(&self, _path: &NativePath, _access: Access, _volume: Option<u64>) -> std::io::Result<Opened> {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "refused"))
        }
    }

    fn put_u64(out: &mut Vec<u8>, n: usize) {
        out.extend_from_slice(&u64::try_from(n).unwrap().to_le_bytes());
    }

    fn get_u64(bytes: &[u8]) -> Option<usize> {
        let word = <[u8; 8]>::try_from(bytes.get(..8)?).ok()?;
        usize::try_from(u64::from_le_bytes(word)).ok()
    }

    /// The codec of these tests' rows: the item, then what became of it (a tag, then a `u64` or a failure).
    struct NumCodec;

    impl SpillCodec<usize, Result<usize, Failed>> for NumCodec {
        fn encode(&self, item: &usize, settled: &Settled<Result<usize, Failed>>, out: &mut Vec<u8>) {
            put_u64(out, *item);
            match settled {
                Settled::Stopped => out.push(0),
                Settled::Ran(Ok(n)) => {
                    out.push(1);
                    put_u64(out, *n);
                }
                Settled::Ran(Err(failed)) => {
                    out.push(2);
                    encode_failed(failed, out);
                }
            }
        }

        fn decode(&self, _index: usize, bytes: &[u8]) -> Option<(usize, Settled<Result<usize, Failed>>)> {
            let item = get_u64(bytes)?;
            let tag = *bytes.get(8)?;
            let rest = bytes.get(9..)?;
            let settled = match tag {
                0 => Settled::Stopped,
                1 => Settled::Ran(Ok(get_u64(rest)?)),
                2 => Settled::Ran(Err(decode_failed(rest)?)),
                _ => return None,
            };
            Some((item, settled))
        }
    }

    #[test]
    fn a_spilled_row_decodes_to_what_was_encoded() {
        let codec = NumCodec;
        for settled in [Settled::Ran(Ok(7)), Settled::Stopped, Settled::Ran(Err(Failed::other("gone".to_string())))] {
            let mut row = Vec::new();
            codec.encode(&42, &settled, &mut row);
            let (item, back) = codec.decode(0, &row).unwrap();
            assert_eq!(item, 42);
            match (settled, back) {
                (Settled::Stopped, Settled::Stopped) => {}
                (Settled::Ran(Ok(a)), Settled::Ran(Ok(b))) => assert_eq!(a, b),
                (Settled::Ran(Err(a)), Settled::Ran(Err(b))) => {
                    assert_eq!((a.class(), a.text()), (b.class(), b.text()))
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_feed_is_read_in_pages_each_item_once_and_sunk_in_grant_order() {
        let count = 1000;
        let folder = spill_folder("paged");
        let dir = SpillDir::create(&folder).unwrap();
        let codec = NumCodec;
        let opts = indexed(4, 16);
        let ctl = Control::new();
        let given = Arc::new(Counter::new());
        let reads: Vec<Counter> = (0..count).map(|_| Counter::new()).collect();
        let mut next = 0usize;
        let ended = run_feed(
            FeedPass { feed: Numbers { next: 0, count, page: 7, given: given.clone() }, opts: &opts, ctl: &ctl },
            |item: &usize, _wide: &mut NativePath| {
                reads[*item].add(1);
                Read::Streamed { bytes: 0 }
            },
            || Ok::<(), Failed>(()),
            |_: &mut (), _: usize, item: &usize, _: &[u8]| Ok::<usize, Failed>(*item),
            Some(Spilling { dir, codec: &codec }),
            |sunk: Sunk<usize, Result<usize, Failed>>| {
                assert_eq!(sunk.index, next);
                assert!(matches!(sunk.settled, Settled::Ran(Ok(n)) if n == sunk.index));
                next += 1;
                Ok(true)
            },
        )
        .unwrap();
        assert!(matches!(ended, Ended::Exhausted));
        assert_eq!(next, count);
        assert_eq!(given.get(), count_u64(count));
        for (item, times) in reads.iter().enumerate() {
            assert_eq!(times.get(), 1, "item {item} is read once");
        }
        assert!(!folder.exists(), "the spill is removed when the pass returns");
    }

    /// The reorder state driven by hand, each index placed out of order: the ring never has more places than the
    /// window, a row past it waits on disk and comes in as the head moves on, and the rows come out in index order.
    #[test]
    fn the_ring_has_no_more_places_than_its_window() {
        const WINDOW: usize = 4;
        let ran = |index: usize| Sunk { index, item: index, settled: Settled::Ran(Ok(index * 10)), read: 1 };
        let folder = spill_folder("ring");
        let peak = Peak::new();
        let mut ordered = Ordered {
            window: WINDOW,
            head: 0,
            held: VecDeque::new(),
            peak: &peak,
            spilled: ReorderSpill::new(SpillDir::create(&folder).unwrap()).unwrap(),
            codec: &NumCodec,
        };
        // The window's last index, then the two past it, then two inside: the head, 0, is still owed.
        for (index, places, spilled) in [(3, 4, 0), (5, 4, 1), (4, 4, 2), (1, 4, 2), (2, 4, 2)] {
            ordered.place(ran(index)).unwrap();
            assert_eq!((ordered.held.len(), ordered.spilled.len()), (places, spilled), "after item {index}");
            assert_eq!(peak.get(), count_u64(WINDOW), "after item {index}");
            assert!(ordered.advance().unwrap().is_none(), "the head has not settled");
        }
        ordered.place(ran(0)).unwrap();
        // Each step of the head brings in the row spilled for the window's new last index, while there is one.
        for (index, places, spilled) in [(0, 4, 1), (1, 4, 0), (2, 3, 0), (3, 2, 0), (4, 1, 0), (5, 0, 0)] {
            let sunk = ordered.advance().unwrap().unwrap();
            assert_eq!((sunk.index, sunk.item, sunk.read), (index, index, 1));
            assert!(matches!(sunk.settled, Settled::Ran(Ok(n)) if n == index * 10), "{:?}", sunk.settled);
            assert_eq!((ordered.held.len(), ordered.spilled.len()), (places, spilled), "after the head {index}");
            assert_eq!(peak.get(), count_u64(WINDOW), "after the head {index}");
        }
        assert!(ordered.advance().unwrap().is_none(), "nothing is left");
    }

    /// A 500 ms head among 10^5 fast items: the ring holds at most the window, the workers keep running while the head is
    /// slow (their results wait on disk, not on the sink), the sink's indices strictly increase, and the spill is removed.
    /// Slow, so it is ignored by default: run it with `--ignored`.
    #[test]
    #[ignore = "a 500 ms head among 10^5 items is slow: run with --ignored"]
    fn a_slow_head_holds_a_window_and_the_workers_stay_busy() {
        const COUNT: usize = 100_000;
        const WINDOW: usize = 1000;
        let folder = spill_folder("slow_head");
        let dir = SpillDir::create(&folder).unwrap();
        let codec = NumCodec;
        let opts = indexed(4, WINDOW);
        let ctl = Control::new();
        let given = Arc::new(Counter::new());
        let fast_done = Counter::new();
        let mut fast_before_head = 0;
        let mut next = 0usize;
        let timing = Timing::default();
        let ended = run_timed(
            FeedPass { feed: Numbers { next: 0, count: COUNT, page: 1000, given }, opts: &opts, ctl: &ctl },
            |_: &usize, _: &mut NativePath| Read::Streamed { bytes: 0 },
            || Ok::<(), Failed>(()),
            |_: &mut (), _: usize, item: &usize, _: &[u8]| {
                if *item == 0 {
                    std::thread::sleep(Duration::from_millis(500));
                } else {
                    fast_done.add(1);
                }
                Ok::<usize, Failed>(*item)
            },
            Some(Spilling { dir, codec: &codec }),
            |sunk: Sunk<usize, Result<usize, Failed>>| {
                assert_eq!(sunk.index, next, "indices strictly increase");
                if sunk.index == 0 {
                    fast_before_head = fast_done.get();
                }
                next += 1;
                Ok(true)
            },
            &timing,
            None,
        )
        .unwrap();
        assert!(matches!(ended, Ended::Exhausted));
        assert_eq!(next, COUNT);
        let ring_peak = timing.ring_peak.get();
        assert!(ring_peak <= count_u64(WINDOW), "the ring had {ring_peak} places, past its window");
        assert!(fast_before_head > count_u64(WINDOW), "the workers waited on the slow head");
        assert!(!folder.exists(), "the spill is removed when the pass returns");
    }

    /// Every message gives its place in its queue back however the pass ends: a pass that ran out, and one whose
    /// workers' setup failed with items still queued for them.
    #[test]
    fn the_queues_are_empty_once_a_pass_has_ended() {
        for setup_fails in [false, true] {
            let (opts, ctl, timing) = (options(2), Control::new(), Timing::default());
            let given = Arc::new(Counter::new());
            let ended = run_timed(
                FeedPass { feed: Numbers { next: 0, count: 500, page: 10, given }, opts: &opts, ctl: &ctl },
                |_: &usize, _: &mut NativePath| Read::Streamed { bytes: 0 },
                || if setup_fails { Err(Failed::other("no state".to_string())) } else { Ok(()) },
                |_: &mut (), _: usize, item: &usize, _: &[u8]| Ok::<usize, Failed>(*item),
                None,
                |_: Sunk<usize, Result<usize, Failed>>| Ok(true),
                &timing,
                None,
            );
            assert_eq!(ended.is_err(), setup_fails, "{ended:?}");
            assert_eq!((timing.raw_queued.get(), timing.res_queued.get()), (0, 0), "setup fails: {setup_fails}");
        }
    }

    #[test]
    fn a_run_of_failed_opens_with_a_window_of_one_sinks_each_in_order() {
        let count = 300;
        let folder = spill_folder("failed_opens");
        let dir = SpillDir::create(&folder).unwrap();
        let codec = NumCodec;
        let mut opts = indexed(3, 1);
        opts.source = Arc::new(Refuse);
        let ctl = Control::new();
        let given = Arc::new(Counter::new());
        let mut next = 0usize;
        let ended = run_feed(
            FeedPass { feed: Numbers { next: 0, count, page: 5, given }, opts: &opts, ctl: &ctl },
            |_: &usize, _: &mut NativePath| Read::File,
            || Ok::<(), Failed>(()),
            |_: &mut (), _: usize, item: &usize, _: &[u8]| Ok::<usize, Failed>(*item),
            Some(Spilling { dir, codec: &codec }),
            |sunk: Sunk<usize, Result<usize, Failed>>| {
                assert_eq!(sunk.index, next);
                assert!(matches!(sunk.settled, Settled::Ran(Err(ref failed)) if failed.is_read()));
                next += 1;
                Ok(true)
            },
        )
        .unwrap();
        assert!(matches!(ended, Ended::Exhausted));
        assert_eq!(next, count, "every failed open is sunk, with its item");
        assert!(!folder.exists());
    }

    /// A feed whose first page is a few items, and whose second page is slow: while it is fetched, it watches the
    /// threads that read the first page (their ids, which the read records) until each is idle waiting for the feed, and
    /// says whether they all were, and on which thread the page was fetched.
    struct Stalls {
        pages: usize,
        readers: Arc<Mutex<BTreeSet<u64>>>,
        fetched_on: Arc<Mutex<Option<String>>>,
        readers_waited: Arc<AtomicBool>,
    }

    impl Feed for Stalls {
        type Item = usize;

        fn next_page(&mut self, want: usize) -> Result<Option<Vec<usize>>, FeedError> {
            self.pages += 1;
            if self.pages == 1 {
                return Ok(Some((0..want.min(8)).collect()));
            }
            *self
                .fetched_on
                .lock()
                .map_err(|_| FeedError::other("the feed's record lock is poisoned".to_string()))? =
                std::thread::current().name().map(str::to_string);
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                let readers = self
                    .readers
                    .lock()
                    .map_err(|_| FeedError::other("the feed's reader lock is poisoned".to_string()))?
                    .clone();
                let waiting = pg_span::snapshot()
                    .iter()
                    .filter(|pulse| readers.contains(&pulse.tid()))
                    .filter(|pulse| pulse.is_idle() && pulse.wait_reason() == Some("feed"))
                    .count();
                if !readers.is_empty() && waiting == readers.len() {
                    self.readers_waited.store(true, Ordering::SeqCst);
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(None)
        }
    }

    /// D-2 (IMPORT_TRACING_PLAN): a feed's page is fetched on the pass's feed thread, not under the readers' lock, so a
    /// slow page (the hashes' owed set built in its first pages, a cursor's long seek) leaves the readers idle, waiting
    /// for the feed with that reason, not blocked in a fetch of their own.
    #[test]
    fn a_slow_page_is_fetched_on_the_feed_thread_while_the_readers_wait_idle() {
        // A fixed count of readers: no gate parks one of them while the page is slow.
        let mut opts = options(2);
        opts.readers = Readers::Fixed(NonZeroUsize::new(2).unwrap());
        let ctl = Control::new();
        let readers = Arc::new(Mutex::new(BTreeSet::new()));
        let fetched_on = Arc::new(Mutex::new(None));
        let readers_waited = Arc::new(AtomicBool::new(false));
        let feed = Stalls {
            pages: 0,
            readers: readers.clone(),
            fetched_on: fetched_on.clone(),
            readers_waited: readers_waited.clone(),
        };
        let mut sunk = 0usize;
        let ended = run_feed(
            FeedPass { feed, opts: &opts, ctl: &ctl },
            |_: &usize, _: &mut NativePath| {
                if let Some(pulse) = pg_span::current() {
                    readers.lock().unwrap().put(pulse.tid());
                }
                Read::Streamed { bytes: 0 }
            },
            || Ok::<(), Failed>(()),
            |_: &mut (), _: usize, item: &usize, _: &[u8]| Ok::<usize, Failed>(*item),
            None,
            |_: Sunk<usize, Result<usize, Failed>>| {
                sunk += 1;
                Ok(true)
            },
        )
        .unwrap();
        assert!(matches!(ended, Ended::Exhausted));
        assert!(sunk > 0, "the first page was run");
        assert_eq!(
            fetched_on.lock().unwrap().as_deref(),
            Some("pipeline-feed"),
            "the page is fetched on the feed thread"
        );
        assert!(readers_waited.load(Ordering::SeqCst), "every reader waited idle for the feed during the slow page");
    }

    #[test]
    fn a_stop_during_a_run_of_empty_fetches_ends_within_one_fetch() {
        let fetches = Arc::new(AtomicUsize::new(0));
        let opts = options(2);
        let ctl = Control::new();
        let mut sinks = 0usize;
        let ended = run_feed(
            FeedPass { feed: Empty { fetches: fetches.clone(), ctl: &ctl }, opts: &opts, ctl: &ctl },
            |_: &usize, _: &mut NativePath| Read::Streamed { bytes: 0 },
            || Ok::<(), Failed>(()),
            |_: &mut (), _: usize, item: &usize, _: &[u8]| Ok::<usize, Failed>(*item),
            None,
            |_: Sunk<usize, Result<usize, Failed>>| {
                sinks += 1;
                Ok(true)
            },
        )
        .unwrap();
        assert!(matches!(ended, Ended::Stopped));
        assert!(fetches.load(Ordering::SeqCst) <= 1001, "no fetch after the stop: {}", fetches.load(Ordering::SeqCst));
        assert_eq!(sinks, 0);
    }

    #[test]
    fn no_sink_call_follows_a_false() {
        let opts = options(4);
        let ctl = Control::new();
        let given = Arc::new(Counter::new());
        let mut calls = 0usize;
        let ended = run_feed(
            FeedPass { feed: Numbers { next: 0, count: 500, page: 3, given }, opts: &opts, ctl: &ctl },
            |_: &usize, _: &mut NativePath| Read::Streamed { bytes: 0 },
            || Ok::<(), Failed>(()),
            |_: &mut (), _: usize, item: &usize, _: &[u8]| Ok::<usize, Failed>(*item),
            None,
            |_: Sunk<usize, Result<usize, Failed>>| {
                calls += 1;
                Ok(calls < 5)
            },
        )
        .unwrap();
        assert!(matches!(ended, Ended::SinkStopped));
        assert_eq!(calls, 5);
    }

    #[test]
    fn a_feed_failure_comes_after_the_in_flight_sinks() {
        let opts = options(3);
        let ctl = Control::new();
        let mut calls = 0usize;
        let ended = run_feed(
            FeedPass { feed: Breaks { given: 0, after: 10 }, opts: &opts, ctl: &ctl },
            |_: &usize, _: &mut NativePath| Read::Streamed { bytes: 0 },
            || Ok::<(), Failed>(()),
            |_: &mut (), _: usize, item: &usize, _: &[u8]| Ok::<usize, Failed>(*item),
            None,
            |sunk: Sunk<usize, Result<usize, Failed>>| {
                assert!(matches!(sunk.settled, Settled::Ran(Ok(_))));
                calls += 1;
                Ok(true)
            },
        )
        .unwrap();
        match ended {
            Ended::FeedFailed(failed) => assert_eq!(failed.text(), "the feed broke"),
            other => panic!("{other:?}"),
        }
        assert_eq!(calls, 10, "every item the feed gave was sunk before the pass returned");
    }

    #[test]
    fn a_stop_sinks_the_items_the_feed_gave_as_stopped() {
        let given = Arc::new(Counter::new());
        let opts = options(4);
        let ctl = Control::new();
        let mut seen = Vec::new();
        let mut stopped = 0usize;
        let ended = run_feed(
            FeedPass { feed: Numbers { next: 0, count: 1000, page: 10, given: given.clone() }, opts: &opts, ctl: &ctl },
            |_: &usize, _: &mut NativePath| Read::Streamed { bytes: 0 },
            || Ok::<(), Failed>(()),
            |_: &mut (), _: usize, item: &usize, _: &[u8]| {
                std::thread::sleep(Duration::from_millis(1));
                Ok::<usize, Failed>(*item)
            },
            None,
            |sunk: Sunk<usize, Result<usize, Failed>>| {
                if matches!(sunk.settled, Settled::Stopped) {
                    stopped += 1;
                }
                seen.push(sunk.index);
                if seen.len() == 3 {
                    ctl.request_stop();
                }
                Ok(true)
            },
        )
        .unwrap();
        assert!(matches!(ended, Ended::Stopped));
        seen.sort_unstable();
        assert_eq!(seen, (0..seen.len()).collect::<Vec<_>>(), "each index reached the sink once");
        assert_eq!(count_u64(seen.len()), given.get(), "every item the feed gave reached the sink");
        assert!(stopped > 0, "items in flight at the stop are sunk as stopped");
    }
}
