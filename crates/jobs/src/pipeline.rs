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

use std::collections::VecDeque;
use std::io::{Seek as _, SeekFrom};
use std::num::NonZeroUsize;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

// crossbeam-channel rather than std::sync::mpsc: the readers and workers share one receiver each (`raw_rx.clone()`), and
// std's `Receiver` cannot be cloned. Every one-to-one handoff elsewhere in the workspace uses std::sync::mpsc.
use crossbeam_channel::{Receiver, SendError, Sender, TrySendError, bounded, unbounded};
use pg_model::num::count_u64;
use pg_platform::native::NativePath;
use pg_platform::priority::{self, Priority};
use pg_span::Counts as _;
use pg_spill::SpillDir;
use pg_spill::reorder::ReorderSpill;

use crate::control::Control;
use crate::failure::{ChangedWhileRead, Class, Failed};
use crate::gate::ReaderGate;
use crate::panics;
use crate::source::{Access, FileSource, OsFiles, ReadSeek};
use crate::tuner::{Decision, Reason, Sample, Tuner};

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

/// Where a pass's threads spend their time: nanoseconds per stage, summed over the threads of the stage, and what the
/// readers read. Every meter is lock-free (`Relaxed`): a statistic, which no other memory is ordered by. The sampler of a
/// tuned pass reads their differences each window; the pipeline report reads their totals.
#[derive(Default)]
struct Timing {
    /// Readers: reading a file, including its turn in the pool.
    read: Clock,
    /// Readers: handing a read file on, which waits while the workers are behind.
    read_send: Clock,
    /// Readers: the time they were let through by the gate, summed: over the wall time, the active readers on average.
    active: Clock,
    /// Readers: the time at the disk, around the opens and the reads only (no wait for the pool).
    disk: Clock,
    /// Readers: the files read at the disk (not a streamed one), and their bytes.
    reads: Counter,
    bytes: Counter,
    /// Workers: waiting for a read file.
    work_wait: Clock,
    /// Workers: waiting for a CPU permit, when the run's lanes share the cores.
    permit_wait: Clock,
    /// Workers: processing a file.
    work: Clock,
    /// Workers: handing a result on, which waits while the sink is behind.
    work_send: Clock,
    /// The sink: waiting for a result.
    sink_wait: Clock,
    /// The sink: its own work per result (for [`batched`], counting and handing batches over).
    sink: Clock,
    /// The writer of [`batched`]: waiting for a batch.
    write_wait: Clock,
    /// The writer of [`batched`]: flushing a batch.
    write: Clock,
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

#[derive(Default)]
struct Clock(AtomicU64);

impl Clock {
    /// Adds the time since `since`.
    fn add(&self, since: Instant) {
        let nanos = u64::try_from(since.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.0.fetch_add(nanos, Ordering::Relaxed);
    }

    fn nanos(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }

    /// The time added so far, in seconds.
    fn secs(&self) -> f64 {
        Duration::from_nanos(self.nanos()).as_secs_f64()
    }
}

/// A count a meter adds to.
#[derive(Default)]
struct Counter(AtomicU64);

impl Counter {
    fn add(&self, n: u64) {
        self.0.fetch_add(n, Ordering::Relaxed);
    }

    fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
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
/// the age of the oldest read before it completes: a stall is then not one window's late surprise.
struct Flight {
    epoch: Instant,
    starts: Vec<AtomicU64>,
}

impl Flight {
    fn new(readers: usize) -> Flight {
        Flight { epoch: Instant::now(), starts: (0..readers).map(|_| AtomicU64::new(0)).collect() }
    }

    fn since_epoch(&self, at: Instant) -> u64 {
        u64::try_from(at.saturating_duration_since(self.epoch).as_nanos()).unwrap_or(u64::MAX)
    }

    /// Reader `id` began a read now.
    fn begin(&self, id: usize) {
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

    /// The age of the oldest read in flight at `now` (0: none).
    fn oldest(&self, now: Instant) -> u64 {
        let now = self.since_epoch(now).saturating_add(1);
        self.starts
            .iter()
            .map(|start| start.load(Ordering::Relaxed))
            .filter(|&start| start > 0)
            .map(|start| now.saturating_sub(start))
            .max()
            .unwrap_or(0)
    }
}

impl Timing {
    /// Logs the pass's stage times as one `pipeline.report` event, in the span the pass runs in: each stage's busy and
    /// waiting shares of the pass's wall time, and the time the user paused it. The readers' shares are of their time
    /// through the gate (their time-weighted active count), and a tuned pass adds what its tuner chose. A pass with a
    /// writer also reports the writer's stage. `verdict` is the stage the pass was busiest in ([`busiest_stage`]).
    fn report(&self, items: usize, wall: Duration, paused: Duration, opts: &Options, writer: bool, ok: bool) {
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
    fn snapshot(&self, pool: &Pool, ctl: &Control) -> Totals {
        Totals {
            at: Instant::now(),
            paused: ctl.paused_total(),
            reads: self.reads.get(),
            bytes: self.bytes.get(),
            disk: self.disk.nanos(),
            active: self.active.nanos(),
            work_wait: self.work_wait.nanos(),
            permit_wait: self.permit_wait.nanos(),
            work: self.work.nanos(),
            order_wait: pool.order_wait.nanos(),
            capacity_wait: pool.capacity_wait.nanos(),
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
    disk: u64,
    active: u64,
    work_wait: u64,
    permit_wait: u64,
    work: u64,
    order_wait: u64,
    capacity_wait: u64,
}

impl Totals {
    /// The window from `self` to `later`, as the tuner takes it.
    fn window(&self, later: &Totals, oldest_read_ns: u64, workers: usize) -> Sample {
        let elapsed = later.at.saturating_duration_since(self.at);
        let active = later.active.saturating_sub(self.active);
        let active_readers =
            if elapsed.is_zero() { 0.0 } else { pg_model::num::size(active) / (elapsed.as_secs_f64() * 1e9) };
        let reads = later.reads.saturating_sub(self.reads);
        Sample {
            elapsed,
            paused: later.paused.saturating_sub(self.paused),
            reads,
            disk_ns: later.disk.saturating_sub(self.disk),
            bytes: later.bytes.saturating_sub(self.bytes),
            oldest_read_ns,
            work_wait_ns: later.work_wait.saturating_sub(self.work_wait),
            permit_wait_ns: later.permit_wait.saturating_sub(self.permit_wait),
            work_busy_ns: later.work.saturating_sub(self.work),
            pool_order_wait_ns: later.order_wait.saturating_sub(self.order_wait),
            pool_capacity_wait_ns: later.capacity_wait.saturating_sub(self.capacity_wait),
            active_readers,
            workers,
            files: reads,
        }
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
        let _idle = pg_span::idle();
        let (done, _) =
            self.changed.wait_timeout_while(done, window, |done| !*done).unwrap_or_else(PoisonError::into_inner);
        *done
    }
}

/// The sampler of a tuned pass: every window it takes the meters' differences, asks the lane's tuner, and moves the
/// gate to its target (never past the readers the pass started). It ends with the pass.
#[expect(clippy::too_many_arguments, reason = "the pass's parts the sampler reads: each is its own")]
fn sample(
    tuning: &Tuning,
    timing: &Timing,
    pool: &Pool,
    flight: &Flight,
    processing: &Flight,
    gate: &ReaderGate,
    ending: &Ending,
    ctl: &Control,
    workers: usize,
    started: usize,
) {
    let (window, changes_before, probes_before) = {
        let tuner = tuning.tuner.lock().unwrap_or_else(PoisonError::into_inner);
        (tuner.config().window, tuner.changes(), tuner.probes())
    };
    let mut last = timing.snapshot(pool, ctl);
    loop {
        if ending.wait(window) {
            return;
        }
        let now = timing.snapshot(pool, ctl);
        let oldest_read = flight.oldest(now.at);
        // The per-window records of the two stages: the age of the oldest item each has in hand now (a read in flight, a
        // file a worker is processing), so a window that stalls shows which stage holds its oldest item.
        tracing::debug!(oldest_ms = ms(oldest_read), readers = gate.target(), reads = now.reads, "pipeline.read");
        tracing::debug!(oldest_ms = ms(processing.oldest(now.at)), workers, "pipeline.process");
        let s = last.window(&now, oldest_read, workers);
        let (decision, changes, probes) = {
            let mut tuner = tuning.tuner.lock().unwrap_or_else(PoisonError::into_inner);
            let decision = tuner.update(&s);
            (decision, tuner.changes(), tuner.probes())
        };
        let target = decision.target.get().min(started);
        if target != gate.target() {
            gate.set_target(target);
            if let Some(told) = &tuning.on_change {
                told(decision);
            }
        }
        let mut tuned = timing.tuned.lock().unwrap_or_else(PoisonError::into_inner);
        let seen = tuned.get_or_insert(Tuned {
            chosen: target,
            min: target,
            max: target,
            reason: decision.reason,
            changes: 0,
            probes: 0,
        });
        seen.chosen = target;
        seen.min = seen.min.min(target);
        seen.max = seen.max.max(target);
        seen.reason = decision.reason;
        seen.changes = changes.saturating_sub(changes_before);
        seen.probes = probes.saturating_sub(probes_before);
        drop(tuned);
        last = now;
    }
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

/// The most rows an Index pass held in RAM at once, for the test of the window.
#[cfg(test)]
static RING_PEAK: AtomicUsize = AtomicUsize::new(0);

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
    let items = pass.feed.size_hint().unwrap_or(0);
    let timing = Timing::default();
    let started = Instant::now();
    let paused_before = ctl.paused_total();
    start_record(items, opts, false);
    let result = run_timed(pass, read, init, process, spill, sink, &timing);
    timing.report(
        items,
        started.elapsed(),
        ctl.paused_total().saturating_sub(paused_before),
        opts,
        false,
        result.is_ok(),
    );
    result
}

/// The `pipeline.start` record: what a pass starts with (its items, its readers, workers and buffers, and whether the
/// readers are tuned). Its end is the `pipeline.report` record.
fn start_record(items: usize, opts: &Options, writer: bool) {
    tracing::info!(
        items = count_u64(items),
        readers = opts.readers.max().get(),
        workers = opts.workers.get(),
        slots = opts.slots.get(),
        tuned = matches!(opts.readers, Readers::Auto(_)),
        writer,
        "pipeline.start"
    );
}

/// Milliseconds of `ns` nanoseconds, for the per-window records.
fn ms(ns: u64) -> f64 {
    Duration::from_nanos(ns).as_secs_f64() * 1e3
}

/// Spawns a scoped thread named `name` (a Linux thread name holds 15 bytes), which adopts `span` before its work: the
/// thread's records and movement belong to the pass that spawned it. A thread the OS refuses to start is the same failure
/// a `Scope::spawn` is, so it resumes the unwinding with the OS error.
fn spawn_named<'scope, 'env, T: Send + 'scope>(
    scope: &'scope std::thread::Scope<'scope, 'env>,
    name: String,
    span: &'scope tracing::Span,
    work: impl FnOnce() -> T + Send + 'scope,
) -> std::thread::ScopedJoinHandle<'scope, T> {
    let spawned = std::thread::Builder::new().name(name).spawn_scoped(scope, move || {
        pg_span::adopt(span);
        work()
    });
    spawned.unwrap_or_else(|error| std::panic::resume_unwind(Box::new(error)))
}

/// What a [`Dispenser`] gives back when its pass has no readers: the items no reader claimed (with their indices), whether
/// the feed ended, its failure, and the count of items it gave.
type Closed<I> = (VecDeque<(usize, I)>, bool, Option<Failed>, usize);

/// The feed of a pass, with the items it has given that no reader has claimed. One lock: a reader claims under it, and asks
/// the feed for the next page under it when the queue is empty, so the feed is never asked by two readers at once.
struct Dispenser<F: Feed> {
    feed: F,
    /// The items given and not claimed, in index order.
    queue: VecDeque<(usize, F::Item)>,
    /// The index the next item given will have.
    next: usize,
    /// The size asked of each page.
    want: usize,
    /// The feed has no more pages.
    fed_all: bool,
    /// The feed failed.
    error: Option<Failed>,
}

impl<F: Feed> Dispenser<F> {
    /// The next item to run, with its index: the queued one, else the next from the feed's next page. `None` once `halted`
    /// says so (checked before each page, so a stop never waits for more than one), or the feed has ended or failed.
    fn claim(&mut self, halted: &dyn Fn() -> bool) -> Option<(usize, F::Item)> {
        loop {
            if halted() {
                return None;
            }
            if let Some(given) = self.queue.pop_front() {
                return Some(given);
            }
            if self.fed_all || self.error.is_some() {
                return None;
            }
            match self.feed.next_page(self.want) {
                Ok(Some(page)) => {
                    for item in page {
                        self.queue.push_back((self.next, item));
                        self.next += 1;
                    }
                }
                Ok(None) => self.fed_all = true,
                Err(error) => self.error = Some(error),
            }
        }
    }

    /// An item claimed and not run (its reader stopped before it had its turn): back to the front of the queue.
    fn unclaim(&mut self, index: usize, item: F::Item) {
        self.queue.push_front((index, item));
    }

    /// The queue, whether the feed ended, its failure, and the count of items it gave, once the pass has no readers.
    fn close(&mut self) -> Closed<F::Item> {
        (std::mem::take(&mut self.queue), self.fed_all, self.error.take(), self.next)
    }
}

/// [`Dispenser::claim`] under the dispenser's lock.
fn claim_item<F: Feed>(dispenser: &Mutex<Dispenser<F>>, halted: &dyn Fn() -> bool) -> Option<(usize, F::Item)> {
    dispenser.lock().unwrap_or_else(PoisonError::into_inner).claim(halted)
}

/// The rows of an Index pass's reorder state: the head the sink is owed, the window of rows held in RAM (`held[k]` is the
/// index `head + k`, and the window is `window` rows), and the rows past the window on disk.
struct Ordered<'a, I, X> {
    window: usize,
    head: usize,
    held: VecDeque<Option<Sunk<I, X>>>,
    held_rows: usize,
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
        while self.held.len() <= offset {
            self.held.push_back(None);
        }
        let Some(slot) = self.held.get_mut(offset) else {
            return Err(Failed::other(format!("no room in the window for item {index}")));
        };
        if slot.is_some() {
            return Err(Failed::other(format!("item {index} settled twice")));
        }
        *slot = Some(sunk);
        self.held_rows += 1;
        #[cfg(test)]
        RING_PEAK.fetch_max(self.held_rows, Ordering::SeqCst);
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
        self.held_rows = self.held_rows.saturating_sub(1);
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
        while self.held.len() <= offset {
            self.held.push_back(None);
        }
        let Some(slot) = self.held.get_mut(offset) else {
            return Err(Failed::other(format!("no room in the window for item {index}")));
        };
        if slot.is_some() {
            return Err(Failed::other(format!("item {index} settled twice")));
        }
        *slot = Some(sunk);
        self.held_rows += 1;
        #[cfg(test)]
        RING_PEAK.fetch_max(self.held_rows, Ordering::SeqCst);
        Ok(())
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
    /// The sink for `order`; an Index order needs the spill it writes to.
    fn new(sink: K, order: Order, spill: Option<Spilling<'a, I, X>>) -> Result<Self, Failed> {
        let order = match order {
            Order::Completion => None,
            Order::Index { window_rows } => {
                let Some(Spilling { dir, codec }) = spill else {
                    return Err(Failed::other("an Index order needs the folder and codec it spills to".to_string()));
                };
                let spilled = ReorderSpill::new(dir).map_err(spill_failed)?;
                Some(Ordered {
                    window: window_rows.get(),
                    head: 0,
                    held: VecDeque::new(),
                    held_rows: 0,
                    spilled,
                    codec,
                })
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

/// [`run_feed`], keeping each stage's time in `timing`.
fn run_timed<F, S, R, C, P, K>(
    pass: FeedPass<'_, F>,
    read: impl Fn(&F::Item, &mut NativePath) -> Read + Sync,
    init: impl Fn() -> Result<S, C> + Sync,
    process: impl Fn(&mut S, usize, &F::Item, &[u8]) -> Result<R, P> + Sync,
    spill: Option<Spilling<'_, F::Item, Result<R, Failed>>>,
    sink: K,
    timing: &Timing,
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
    let dispenser = Mutex::new(Dispenser {
        feed,
        queue: VecDeque::new(),
        next: 0,
        want: opts.slots.get(),
        fed_all: false,
        error: None,
    });
    let dispenser = &dispenser;
    let mut deliver = Deliver::new(sink, opts.order, spill)?;
    // The items the readers handed to the workers, to check that each came back with a result. The counters and the
    // stop flag here are SeqCst: each is set by one thread and read by another (or after the scope joins), so the
    // file uses one ordering for them; only the statistic (`Clock`) and the index claim are Relaxed.
    let sent = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    // Set when the feed ran out, failed, or the readers stopped: the readers parked at the gate need not wait.
    let ran_out = AtomicBool::new(false);
    let pool = Pool::new(opts.slots);
    // A place per slot (an array, made once): a read file waits for the workers, never for the channel.
    let (raw_tx, raw_rx) = bounded::<(usize, F::Item, Result<Lease, Failed>, usize)>(pool.slots);
    let (res_tx, res_rx) = bounded::<Outcome<F::Item, R>>(opts.workers.get().saturating_mul(4));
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

    std::thread::scope(|s| {
        // However the pass ends (done, stopped, an error from `sink`), readers waiting on the pool, at the gate or paused
        // at a checkpoint stop waiting, and the sampler ends.
        let ender = Ender { stop: &stop, pool: &pool, ctl, gate: &gate, ending: &ending };
        let _stop = StopOnDrop(ender);
        let span = &span;
        if let Readers::Auto(tuning) = &opts.readers {
            let (timing, pool, flight, processing) = (timing, &pool, &flight, &processing);
            let (gate, ending) = (&gate, &ending);
            let workers = opts.workers.get();
            spawn_named(s, "pipeline-tuner".to_string(), span, move || {
                sample(tuning, timing, pool, flight, processing, gate, ending, ctl, workers, started)
            });
        }
        for id in 0..started {
            let raw_tx = raw_tx.clone();
            let (dispenser, sent, stop, ran_out, read, pool, timing) =
                (dispenser, &sent, &stop, &ran_out, &read, &pool, timing);
            let (gate, flight) = (&gate, &flight);
            spawn_named(s, format!("pipeline-rd{id}"), span, move || {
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
                    let Some((i, item)) = claim_item(dispenser, &halted) else {
                        // The feed has no more items (or the pass stops): the readers parked at the gate need not wait.
                        ran_out.store(true, Ordering::SeqCst);
                        gate.close();
                        break;
                    };
                    let started = Instant::now();
                    flight.begin(id);
                    let reader = Reader { pool, source, timing, i };
                    let outcome = match panics::catch(AssertUnwindSafe(|| read(&item, &mut wide))) {
                        Ok(Read::File) => reader.whole(&wide).map(|bytes| (bytes.map_err(read_error), 0)),
                        Ok(Read::Gather { hint, gather }) => {
                            reader.gather(&wide, hint, gather).map(|bytes| (bytes.map_err(read_error), 0))
                        }
                        Ok(Read::Streamed { bytes }) => {
                            pool.pass(i);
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
                    flight.end(id);
                    let Some((bytes, streamed)) = outcome else {
                        // Stopped at its turn in the pool: the item is not run, and goes back to the feed's queue to be sunk.
                        dispenser.lock().unwrap_or_else(PoisonError::into_inner).unclaim(i, item);
                        break;
                    };
                    timing.read.add(started);
                    let handing = Instant::now();
                    let sending = {
                        let _idle = pg_span::idle();
                        raw_tx.send((i, item, bytes, streamed))
                    };
                    match sending {
                        Ok(()) => {}
                        Err(SendError((i, item, _, _))) => {
                            // The workers have ended, so the item is not run: back to the queue, as above.
                            dispenser.lock().unwrap_or_else(PoisonError::into_inner).unclaim(i, item);
                            break;
                        }
                    }
                    timing.read_send.add(handing);
                    sent.fetch_add(1, Ordering::SeqCst);
                }
            });
        }
        drop(raw_tx);

        for id in 0..opts.workers.get() {
            let (raw_rx, res_tx) = (raw_rx.clone(), res_tx.clone());
            let (init, process, timing, stop, processing) = (&init, &process, timing, &stop, &processing);
            spawn_named(s, format!("pipeline-wk{id}"), span, move || {
                let _role = pg_span::pg_span!(tracing::Level::DEBUG, "pipeline.worker", worker = id).entered();
                priority::set_current_thread(opts.priority);
                // A worker whose setup failed (or panicked) sends its error, and stops.
                let setup = || match panics::guard(AssertUnwindSafe(init)) {
                    Ok(st) => Some(st),
                    Err(e) => {
                        let _ = res_tx.send(Outcome::SetupFailed(e));
                        None
                    }
                };
                let Some(mut state) = setup() else { return };
                loop {
                    let waiting = Instant::now();
                    let received = {
                        let _idle = pg_span::idle();
                        raw_rx.recv()
                    };
                    let Ok((i, item, read, streamed)) = received else { break };
                    pg_span::tick();
                    timing.work_wait.add(waiting);
                    // A stopped pass runs nothing it has not started: the item goes back unrun (with its buffer, to the pool),
                    // and is sunk as stopped.
                    if stop.load(Ordering::SeqCst) {
                        drop(read);
                        if res_tx.send(Outcome::Stopped { index: i, item }).is_err() {
                            break;
                        }
                        continue;
                    }
                    let (out, len, rebuild) = match read {
                        Ok(lease) => {
                            let len = lease.bytes.len().saturating_add(streamed);
                            // A CPU permit for the processing, when the run's lanes share the cores (not for the reading).
                            // Its wait is the workers' own meter: another lane holding the cores is a decode-bound pass.
                            let asking = Instant::now();
                            let permit = ctl.cpu_permit();
                            timing.permit_wait.add(asking);
                            let working = Instant::now();
                            processing.begin(id);
                            let out = panics::guard(AssertUnwindSafe(|| process(&mut state, i, &item, &lease.bytes)));
                            processing.end(id);
                            timing.work.add(working);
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
                        let _idle = pg_span::idle();
                        res_tx.send(Outcome::Ran { index: i, item, result: out, read: len })
                    };
                    if sending.is_err() {
                        break;
                    }
                    timing.work_send.add(handing);
                    if rebuild {
                        match setup() {
                            Some(st) => state = st,
                            None => return,
                        }
                    }
                }
            });
        }
        drop((raw_rx, res_tx));

        // Leaving this closure drops `res_rx`, which unblocks and ends the workers, then the readers.
        // The receiver is this closure's: an early return drops it, which ends the workers' waits before the scope joins them.
        let results = res_rx;
        let mut received = 0usize;
        let mut stopped = false;
        let mut halted = false;
        loop {
            let waiting = Instant::now();
            let message = {
                let _idle = pg_span::idle();
                results.recv()
            };
            let Ok(outcome) = message else { break };
            pg_span::tick();
            timing.sink_wait.add(waiting);
            let sunk = match outcome {
                Outcome::Ran { index, item, result, read } => {
                    received += 1;
                    Sunk { index, item, settled: Settled::Ran(result), read }
                }
                Outcome::Stopped { index, item } => {
                    received += 1;
                    stopped = true;
                    Sunk { index, item, settled: Settled::Stopped, read: 0 }
                }
                Outcome::SetupFailed(error) => return Err(error.context("worker setup")),
            };
            let working = Instant::now();
            let go_on = deliver.deliver(sunk)?;
            timing.sink.add(working);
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
        let sent = sent.load(Ordering::SeqCst);
        if received < sent {
            return Err(Failed::other(format!(
                "the workers ended with {} of the {sent} items read and no result for them",
                sent - received
            )));
        }
        // The items the feed gave that no reader claimed (a stop left them) are sunk as stopped, in index order.
        let (queued, fed_all, error, granted) = {
            let mut feed = dispenser.lock().unwrap_or_else(PoisonError::into_inner);
            feed.close()
        };
        for (index, item) in queued {
            stopped = true;
            if !deliver.deliver(Sunk { index, item, settled: Settled::Stopped, read: 0 })? {
                return Ok(Ended::SinkStopped);
            }
        }
        if !deliver.finish(granted)? {
            return Ok(Ended::SinkStopped);
        }
        match error {
            Some(error) => Ok(Ended::FeedFailed(error)),
            None if fed_all && !stopped => Ok(Ended::Exhausted),
            None => Ok(Ended::Stopped),
        }
    })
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
    let items = feed.size_hint().unwrap_or(0);
    let size = batch.size.max(1);
    // The first error of a worker's setup, typed: the pipeline sees a failure, and the pass returns this.
    let setup_error: Mutex<Option<E>> = Mutex::new(None);
    let setup_error = &setup_error;
    let init = move || {
        init().map_err(|e| {
            setup_error.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(e);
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
    start_record(items, opts, true);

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
                    let _idle = pg_span::idle();
                    from_sink.recv()
                };
                let Ok(mut kept) = received else { break };
                pg_span::tick();
                timing.write_wait.add(waiting);
                if !stopped {
                    let flushing = Instant::now();
                    match panics::catch(AssertUnwindSafe(|| flush(&mut writer, &mut kept))) {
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
                // Nothing waits for the vector once the sink has ended.
                let _ = recycled_tx.send(kept);
            }
            (writer, outcome, discarded)
        });

        let mut kept: Kept<F::Item, R, E> = Vec::with_capacity(size);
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
                if failed.load(Ordering::SeqCst) {
                    return Ok(false);
                }
                let every = batch.every.is_some_and(|every| since.elapsed() >= every);
                if kept.len() >= size || every {
                    let wait = kept.len() >= 2 * size;
                    if !hand_over(&to_writer, &recycled_rx, &mut kept, size, wait) {
                        failed.store(true, Ordering::SeqCst);
                        return Ok(false);
                    }
                    since = Instant::now();
                }
                Ok(!failed.load(Ordering::SeqCst))
            },
            timing,
        );
        // The results counted and not yet handed over are the last batch: written, unless the pass failed.
        if ran.is_ok() && !failed.load(Ordering::SeqCst) && !kept.is_empty() {
            let _ = hand_over(&to_writer, &recycled_rx, &mut kept, size, true);
        }
        drop(to_writer);
        let joined = {
            let _idle = pg_span::idle();
            writing.join()
        };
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
    timing.report(
        items,
        started.elapsed(),
        ctl.paused_total().saturating_sub(paused_before),
        opts,
        true,
        out.1.is_ok(),
    );
    out
}

/// Hands the kept results to the writer, and keeps the vector the writer returns (or a new one) in their place. A
/// batch the writer is not waiting for is kept, to grow, unless `wait` (then the sink waits for the writer). Whether the
/// writer is still there to take it.
fn hand_over<X>(
    to_writer: &Sender<Vec<X>>,
    recycled: &Receiver<Vec<X>>,
    kept: &mut Vec<X>,
    size: usize,
    wait: bool,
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
            let _idle = pg_span::idle();
            to_writer.send(batch)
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
/// meters it adds to, and the item's index (its turn in the pool).
struct Reader<'p> {
    pool: &'p Pool,
    source: &'p dyn FileSource,
    timing: &'p Timing,
    i: usize,
}

impl<'p> Reader<'p> {
    /// The file at `path`, opened for `access`, with its open timed as disk time. An error passes the item's turn.
    fn open(&self, path: &NativePath, access: Access) -> std::io::Result<crate::source::Opened> {
        let opening = Instant::now();
        let opened = self.source.open(path, access);
        self.timing.disk.add(opening);
        if opened.is_err() {
            self.pool.pass(self.i);
        }
        opened
    }

    /// `file`'s bytes from where it is to its end, into `lease`: timed as disk time, and counted as a read.
    fn read_rest(&self, file: &mut dyn ReadSeek, lease: &mut Lease<'_>) -> std::io::Result<()> {
        let reading = Instant::now();
        let before = lease.bytes.len();
        let read = file.read_to_end(&mut lease.bytes);
        self.timing.disk.add(reading);
        self.note(lease.bytes.len().saturating_sub(before));
        read.map(drop)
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
        if let Err(e) = lease.grow_to(opened.size) {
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
            if let Err(e) = lease.grow_to(size) {
                return Some(Err(e));
            }
            return Some(self.read_rest(file.as_mut(), &mut lease).map(|()| lease));
        }
        let mut lease = self.pool.take(self.i, hint)?;
        let gathering = Instant::now();
        let gathered = panics::catch(AssertUnwindSafe(|| gather(file.as_mut())));
        self.timing.disk.add(gathering);
        match gathered {
            Ok(Ok(Some(bytes))) => {
                self.note(bytes.len());
                if let Err(e) = lease.grow_to(bytes.len()) {
                    return Some(Err(e));
                }
                lease.bytes.extend_from_slice(&bytes);
                return Some(Ok(lease));
            }
            Ok(Err(e)) => return Some(Err(e)),
            Ok(Ok(None)) | Err(_) => {}
        }
        // Not gathered: the whole file, from its start (the gather may have moved the file's position).
        if let Err(e) = file.seek(SeekFrom::Start(0)) {
            return Some(Err(e));
        }
        lease.bytes.clear();
        if let Err(e) = lease.grow_to(size) {
            return Some(Err(e));
        }
        Some(self.read_rest(file.as_mut(), &mut lease).map(|()| lease))
    }
}

/// What ends a pass: its stop flag, its pool, its control, its reader gate and the end its sampler waits on.
#[derive(Clone, Copy)]
struct Ender<'a> {
    stop: &'a AtomicBool,
    pool: &'a Pool,
    ctl: &'a Control,
    gate: &'a ReaderGate,
    ending: &'a Ending,
}

impl Ender<'_> {
    /// Stops the reading of a pass: the readers stop at their next checkpoint, a reader waiting for the pool or parked
    /// at the gate stops waiting, and the readers paused at a checkpoint (which look at the stop under the pause lock,
    /// so the wake can't come between their check and their wait). The sampler ends. The workers then drop what they
    /// have not started.
    fn halt(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.pool.stop();
        self.gate.close();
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
            let meter = if st.serving == i { &self.capacity_wait } else { &self.order_wait };
            let waiting = Instant::now();
            st = {
                let _idle = pg_span::idle();
                self.changed.wait(st).unwrap_or_else(PoisonError::into_inner)
            };
            meter.add(waiting);
        }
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
                let _idle = pg_span::idle();
                self.changed.wait(st).unwrap_or_else(PoisonError::into_inner)
            };
            self.order_wait.add(waiting);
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
    use std::io::Read as _;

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
        let mut big = pool.take(3, 50 << 20).unwrap();
        big.grow_to(50 << 20).unwrap();
        assert!(big.bytes.capacity() >= 50 << 20, "a large file is granted beside the others");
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
        let leases: Vec<Lease> = (0..3).map(|i| pool.take(i, 16 << 10).unwrap()).collect();
        check(&pool, &leases.iter().collect::<Vec<_>>());
        std::thread::scope(|s| {
            let waiter = s.spawn(|| {
                pool.take(3, 16 << 10).map(|mut l| {
                    l.grow_to(16 << 10).unwrap();
                    l.bytes.capacity()
                })
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(!waiter.is_finished(), "a fourth buffer while three are lent");
            drop(leases);
            assert!(waiter.join().unwrap().unwrap() >= 16 << 10);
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
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Runs `f` on a thread of its own, and fails if it takes longer than a pass of a few files ever should: a
    /// regression that hangs the pass fails the test instead of hanging it.
    fn within_timeout<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(std::time::Duration::from_secs(60)).expect("the pass hung (or panicked)")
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
    fn a_pass_panicking_on_item_3(in_read: bool) -> (Vec<Option<Result<usize, bool>>>, usize) {
        let (dir, items) = numbered_files(if in_read { "pipeline-read-panic" } else { "pipeline-panic" }, 8);
        let opts = sized(2, 2, 4);
        let inits = AtomicUsize::new(0);
        let mut results = vec![None; items.len()];
        run(
            Pass { items: &items, opts: &opts, ctl: &Control::new() },
            |(i, p), wide| {
                assert!(!(in_read && *i == 3), "item 3 can't be read");
                wide.set(&[&units(p)]);
                Read::File
            },
            || {
                inits.fetch_add(1, Ordering::SeqCst);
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
        let _ = std::fs::remove_dir_all(&dir);
        (results, inits.into_inner())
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
                out.unwrap();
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
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A sink that says stop ends the pass at once: it is not called again, and nothing is drained after it.
    #[test]
    fn a_sink_that_says_stop_is_not_called_again() {
        let (dir, items) = numbered_files("pipeline-sink-stop", 20);
        let opts = sized(2, 2, 4);
        let calls = AtomicUsize::new(0);
        run(
            Pass { items: &items, opts: &opts, ctl: &Control::new() },
            |(_, p), wide| {
                wide.set(&[&units(p)]);
                Read::File
            },
            || Ok::<(), Failed>(()),
            |_, i, _| Ok::<_, Failed>(i),
            |_, _, _| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(false)
            },
        )
        .unwrap();
        assert_eq!(calls.into_inner(), 1);
        let _ = std::fs::remove_dir_all(&dir);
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
            let _ = std::fs::remove_dir_all(&dir);
            outcome.map_err(|e| format!("{e:#}"))
        });
        let error = outcome.unwrap_err();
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
            let _ = std::fs::remove_dir_all(&dir);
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
            pg_platform::file::open_read(&wide).unwrap().read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, name.as_bytes());
        }
        wide.set(&[&units(dir.join("missing.jpg").to_str().unwrap())]);
        let ours = pg_platform::file::open_read(&wide).unwrap_err();
        let std = File::open(dir.join("missing.jpg")).unwrap_err();
        assert_eq!((ours.kind(), ours.raw_os_error()), (std.kind(), std.raw_os_error()));
        let _ = std::fs::remove_dir_all(&root);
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
        let _ = std::fs::remove_dir_all(&dir);
        lengths
    }

    #[test]
    fn a_gather_gives_its_bytes_and_a_file_it_gives_nothing_for_is_read_whole() {
        assert_eq!(within_timeout(a_gather_pass), [10, 6000, 7000, 300]);
    }

    /// The reads in flight of a [`Slow`] source: now, and the most at once.
    #[derive(Default)]
    struct InFlight {
        now: AtomicUsize,
        most: AtomicUsize,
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
                let now = self.flight.now.fetch_add(1, Ordering::SeqCst) + 1;
                self.flight.most.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(self.delay);
                self.flight.now.fetch_sub(1, Ordering::SeqCst);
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
        fn open(&self, _path: &NativePath, _access: Access) -> std::io::Result<crate::source::Opened> {
            let file = SlowFile {
                data: std::io::Cursor::new(vec![7; 64 << 10]),
                delay: self.delay,
                flight: self.flight.clone(),
                slept: false,
            };
            Ok(crate::source::Opened { file: Box::new(file), size: 64 << 10 })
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

    /// A pass of `items` over `opts` whose process does nothing: the results it sank.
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
                out.unwrap();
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
        fn open(&self, _path: &NativePath, _access: Access) -> std::io::Result<crate::source::Opened> {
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
        assert!(flight.most.load(Ordering::SeqCst) <= 3);
    }

    // A pass of fewer items than its readers starts no more readers than items, and the parked readers are released
    // when the items run out: the pass ends, the scope joins.
    #[test]
    fn readers_parked_at_the_gate_are_released_when_the_items_run_out() {
        let (opts, flight) = tuned(16, Duration::from_millis(1));
        assert_eq!(within_timeout(move || pass_of(5, &opts, &Control::new())), 5);
        assert_eq!(flight.most.load(Ordering::SeqCst), 1, "one reader let through, the others parked");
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
    /// receiver. A test waits for it with a timeout, so a take that never comes back fails the test instead of hanging it.
    fn take_on_thread(pool: &Arc<Pool>, i: usize, size: usize) -> std::sync::mpsc::Receiver<Option<usize>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let pool = Arc::clone(pool);
        std::thread::spawn(move || {
            let _ = tx.send(pool.take(i, size).map(|mut lease| {
                lease.grow_to(size).unwrap();
                lease.bytes.capacity()
            }));
        });
        rx
    }

    // A take that waits for a slot is granted when a buffer comes back, and a stop ends one that waits: it returns
    // `None`.
    #[test]
    fn a_take_waiting_for_a_slot_is_granted_when_one_is_back_or_ended_by_a_stop() {
        within_timeout(|| {
            let pool = Arc::new(pool(1));
            let a = pool.take(0, 60).unwrap();
            let waiting = take_on_thread(&pool, 1, 50);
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
            let b = pool.take(2, 10).unwrap();
            let waiting = take_on_thread(&pool, 3, 10);
            pool.stop();
            let ended = waiting.recv_timeout(std::time::Duration::from_secs(10)).expect("the stop ends the take");
            assert_eq!(ended, None);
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
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let (_, result) = batched(
            Pass { items: &items, opts: &options(), ctl: &ctl },
            no_file,
            || Ok::<(), Failed>(()),
            itself,
            Batch { size: 100, every: None },
            (),
            |_, batch| {
                batch.clear();
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(false)
            },
        );
        result.unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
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
    use std::path::PathBuf;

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
        given: Arc<AtomicUsize>,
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
            self.given.fetch_add(page.len(), Ordering::SeqCst);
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
        fn open(&self, _path: &NativePath, _access: Access) -> std::io::Result<Opened> {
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
        let given = Arc::new(AtomicUsize::new(0));
        let reads: Vec<AtomicUsize> = (0..count).map(|_| AtomicUsize::new(0)).collect();
        let mut next = 0usize;
        let ended = run_feed(
            FeedPass { feed: Numbers { next: 0, count, page: 7, given: given.clone() }, opts: &opts, ctl: &ctl },
            |item: &usize, _wide: &mut NativePath| {
                reads[*item].fetch_add(1, Ordering::SeqCst);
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
        assert_eq!(given.load(Ordering::SeqCst), count);
        assert!(reads.iter().all(|r| r.load(Ordering::SeqCst) == 1), "each item is read once");
        assert!(!folder.exists(), "the spill is removed when the pass returns");
    }

    /// A 500 ms head among 10^5 fast items: the ring holds at most the window, the workers keep running while the head is
    /// slow (their results wait on disk, not on the sink), the sink's indices strictly increase, and the spill is removed.
    /// Slow, so it is ignored by default: run it with `--ignored`.
    #[test]
    #[ignore = "a 500 ms head among 10^5 items is slow: run with --ignored"]
    fn a_slow_head_holds_a_window_and_the_workers_stay_busy() {
        const COUNT: usize = 100_000;
        const WINDOW: usize = 1000;
        RING_PEAK.store(0, Ordering::SeqCst);
        let folder = spill_folder("slow_head");
        let dir = SpillDir::create(&folder).unwrap();
        let codec = NumCodec;
        let opts = indexed(4, WINDOW);
        let ctl = Control::new();
        let given = Arc::new(AtomicUsize::new(0));
        let fast_done = AtomicUsize::new(0);
        let fast_before_head = AtomicUsize::new(0);
        let mut next = 0usize;
        let ended = run_feed(
            FeedPass {
                feed: Numbers { next: 0, count: COUNT, page: 1000, given: given.clone() },
                opts: &opts,
                ctl: &ctl,
            },
            |_: &usize, _: &mut NativePath| Read::Streamed { bytes: 0 },
            || Ok::<(), Failed>(()),
            |_: &mut (), _: usize, item: &usize, _: &[u8]| {
                if *item == 0 {
                    std::thread::sleep(Duration::from_millis(500));
                } else {
                    fast_done.fetch_add(1, Ordering::SeqCst);
                }
                Ok::<usize, Failed>(*item)
            },
            Some(Spilling { dir, codec: &codec }),
            |sunk: Sunk<usize, Result<usize, Failed>>| {
                assert_eq!(sunk.index, next, "indices strictly increase");
                if sunk.index == 0 {
                    fast_before_head.store(fast_done.load(Ordering::SeqCst), Ordering::SeqCst);
                }
                next += 1;
                Ok(true)
            },
        )
        .unwrap();
        assert!(matches!(ended, Ended::Exhausted));
        assert_eq!(next, COUNT);
        assert!(RING_PEAK.load(Ordering::SeqCst) <= WINDOW, "the ring held more than the window");
        assert!(fast_before_head.load(Ordering::SeqCst) > WINDOW, "the workers waited on the slow head");
        assert!(!folder.exists(), "the spill is removed when the pass returns");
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
        let given = Arc::new(AtomicUsize::new(0));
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
        let given = Arc::new(AtomicUsize::new(0));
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
        let given = Arc::new(AtomicUsize::new(0));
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
        let handed = given.load(Ordering::SeqCst);
        assert_eq!(seen, (0..handed).collect::<Vec<_>>(), "every item the feed gave reached the sink once");
        assert!(stopped > 0, "items in flight at the stop are sunk as stopped");
    }
}
