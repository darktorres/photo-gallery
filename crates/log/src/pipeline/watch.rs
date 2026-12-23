//! The watchdog's classifier: one tick takes the readings the watchdog thread collected (the clock, the process counters,
//! every thread's movement, waits and open steps, the OS's figures of every thread, every live span with its subtree, the
//! gauges, the write-lock holder) and returns the records to write: a stall verdict, a straggler, a main thread that
//! stopped, an overshoot note, a snapshot. It also names the threads whose stacks are worth sampling ([`State::take_samples`]).
//!
//! It is pure. No clock is read, no thread is started, no file or platform call is made: the caller passes everything in
//! as plain data (a thread's OS name through a function the caller gives), so the tests drive it with synthetic input. The
//! rules are the plan's "Stall diagnosis, always on": a span is stalled when nothing moved in its subtree for the stall
//! threshold, and the verdict then says why (every thread idle, no CPU and no I/O, blocked in I/O, busy, busy in SQL). It
//! does not read the run file (that is `read`), does not format the summary (that is `summary`), and writes nothing itself:
//! the caller turns each [`Emit`] into a record.
//!
//! Between snapshots it accounts each tick's time: a thread's tick CPU and wall go to its innermost open step (per span and
//! step name), and a thread entered in a span, active (not idle, paused or parked) and with no exclusive step open adds the
//! tick to the span's and the thread's `unaccounted_ms`. The snapshot (record schema 2) lists the threads once, gives the
//! spans their interval deltas and live counters, and leaves out the fields at their default (false, null, zero, empty).
//! Its memory is bounded by the live spans, their tally classes and the live threads, never by the run's length.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use pg_model::bytes::ByteUnits;
use pg_model::containers::{MapExt as _, VacantExt as _};
use serde_json::{Map, Value, json};

use super::record::set;

/// The target of every record this module emits.
const TARGET: &str = "pg_log::watchdog";

/// Threads a stall verdict lists (the least recently moved first).
const LISTED_THREADS: usize = 8;

/// Threads a snapshot lists (the busy ones first, then the parked, then the waiting).
const SNAPSHOT_THREADS: usize = 64;

/// Threads the snapshot lists by CPU across the whole process.
const TOP_THREADS: usize = 8;

/// Thread names the snapshot's CPU outside every span is grouped under (the rest go to `other`).
const UNSPANNED_NAMES: usize = 8;

/// Threads a tick asks to sample at most (each sample takes a second of the sampler's thread).
const SAMPLES_PER_TICK: usize = 4;

/// The watchdog's thresholds and intervals. Times are milliseconds. The rates are per tick (one `tick_ms`), so the
/// process's CPU is compared as cores over one tick. The defaults are the plan's values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    /// The interval between two calls of [`step`]: the process's counters are read per this interval.
    pub tick_ms: u64,
    /// How long a span's subtree may go without moving before it is a stall.
    pub stall_ms: u64,
    /// The snapshot interval while a lane span is entered or the process is busy.
    pub snapshot_busy_ms: u64,
    /// The snapshot interval while nothing is entered and the process is idle (`alive`).
    pub snapshot_alive_ms: u64,
    /// The snapshot interval while a stall or straggler is judged.
    pub snapshot_stuck_ms: u64,
    /// A busy-quiet verdict is a warning once the subtree has been quiet this long (info before).
    pub busy_quiet_warn_ms: u64,
    /// A busy-in-SQL verdict (only the SQLite steps moving) starts once the loop has been flat this long (info).
    pub busy_sql_info_ms: u64,
    /// A busy-in-SQL verdict is a warning once the loop has been flat this long.
    pub busy_sql_warn_ms: u64,
    /// A thread that is neither idle nor paused, and has not moved for this long, is a straggler (a warning).
    pub straggler_ms: u64,
    /// A span alive but not entered for this long is lingering (the layer marks it; the classifier only reports it).
    pub lingering_ms: u64,
    /// The least time between two repeats of the same verdict for one span or thread.
    pub repeat_ms: u64,
    /// A tick that takes more than this many ticks' time is an overshoot: the process was suspended or starved.
    pub overshoot_factor: u64,
    /// An overshoot at least this long with the process's CPU about zero is a suspend (the machine slept): the quiet
    /// times restart after it. A shorter one, or one with CPU, is a starve: nothing is reset.
    pub suspend_ms: u64,
    /// CPU, in cores over a tick, at or above which the process is busy.
    pub busy_fraction: f64,
    /// Consecutive busy ticks before the process counts as busy (`busy` in the snapshot): the busy cadence starts on the
    /// first busy tick.
    pub busy_ticks: u32,
    /// CPU, in cores over a tick, below which the process's CPU is about zero.
    pub quiet_fraction: f64,
    /// I/O bytes in a tick at or below which the I/O is quiet.
    pub io_quiet_bytes: u64,
    /// Page faults in a tick at or below which the faults are flat.
    pub fault_quiet: u64,
    /// The thread named `main` (the UI thread) that has ticked before and has not ticked for this long while the process
    /// is busy is reported.
    pub main_quiet_ms: u64,
    /// A thread whose innermost open step has been open this long is sampled (its stack, see [`SampleRequest`]).
    pub sample_step_ms: u64,
    /// The least time between two samplings of one thread.
    pub sample_every_ms: u64,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            tick_ms: 1_000,
            stall_ms: 120_000,
            snapshot_busy_ms: 30_000,
            snapshot_alive_ms: 600_000,
            snapshot_stuck_ms: 300_000,
            busy_quiet_warn_ms: 1_800_000,
            busy_sql_info_ms: 600_000,
            busy_sql_warn_ms: 3_600_000,
            straggler_ms: 900_000,
            lingering_ms: 600_000,
            repeat_ms: 300_000,
            overshoot_factor: 2,
            suspend_ms: 10_000,
            busy_fraction: 0.5,
            busy_ticks: 1,
            quiet_fraction: 0.05,
            io_quiet_bytes: 64 * u64::KIB,
            fault_quiet: 16,
            main_quiet_ms: 5_000,
            sample_step_ms: 60_000,
            sample_every_ms: 600_000,
        }
    }
}

/// The clock of one tick: the monotonic instant (ms since the process's anchor) and the wall clock (ms since 1970, UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    /// Milliseconds since the process's anchor instant, monotonic.
    pub mono_ms: u64,
    /// Milliseconds since 1970, UTC (for the snapshot's own time and the restart story's ages).
    pub wall_ms: u64,
}

/// The process's counters at one tick. The CPU, I/O and fault counts are cumulative; the working set and the private
/// bytes are current values.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ProcessInput {
    /// Cumulative CPU time of the process, in milliseconds.
    pub cpu_ms: f64,
    /// Cumulative I/O bytes (reads and writes) of the process.
    pub io_bytes: u64,
    /// Cumulative bytes of the I/O operations that are neither reads nor writes (directory listings, queries), where the
    /// platform counts them.
    pub io_other_bytes: u64,
    /// Cumulative page faults of the process.
    pub page_faults: u64,
    /// The working set, in bytes, now.
    pub working_set: u64,
    /// The private bytes (committed, not shared), in bytes, now.
    pub private_bytes: u64,
}

/// One open step of a thread, innermost last, as the thread's step stack holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct StepInput {
    /// The step's class name (`scan.list`).
    pub name: &'static str,
    /// The step partitions its thread's time (an exclusive step), rather than running inside another one.
    pub exclusive: bool,
    /// When the step started (ms, monotonic).
    pub since_ms: u64,
    /// Items the step has counted so far (live).
    pub items: u64,
    /// The unit the step is on, as the records write it (`file:12`), if any.
    pub unit: Option<String>,
}

/// One thread at one tick, as the layer reads its pulse and the OS.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadInput {
    /// The pulse's serial: unique per thread in the process (a thread id the OS reuses is still a different thread).
    pub serial: u64,
    /// The OS thread id (0 where the platform has none).
    pub tid: u64,
    /// The thread's name, if it has one (`lane-2-scan`), as its pulse captured it.
    pub name: Option<String>,
    /// The thread is inside an idle wait (waiting for work or a message).
    pub idle: bool,
    /// The thread is inside a user pause (the checkpoint wait).
    pub paused: bool,
    /// The thread is parked by design (a wait under a hold, a removal on an offline volume). A parked thread is exempt
    /// from the straggler rule and from the stall verdict, and the snapshot reports how long it has been parked.
    pub parked: bool,
    /// The reason its owner gave for the wait it is in (`pg_span::idle_for`), if any.
    pub wait_reason: Option<&'static str>,
    /// The OS's wait reason for the thread (`wr_queue`, `page_in`, `disk_sleep`), when the OS says it is waiting.
    pub os_wait: Option<&'static str>,
    /// The thread is inside a SQLite statement it started.
    pub in_sql: bool,
    /// When the current statement started (ms, monotonic), if the thread is in one.
    pub in_sql_since: Option<u64>,
    /// What the thread is doing, as its owner last said.
    pub note: Option<String>,
    /// The thread's loop counter (ticks, tally occurrences, statement starts), cumulative.
    pub loop_progress: u64,
    /// The thread's SQLite handler steps, cumulative.
    pub sql_ticks: u64,
    /// The thread's cumulative CPU time in milliseconds, if the OS gave it (a thread's CPU is not always known).
    pub cpu_ms: Option<f64>,
    /// The thread's cumulative context switches, if the OS gave them.
    pub context_switches: Option<u64>,
    /// The ids of the spans the thread is inside, innermost last.
    pub frames: Vec<u64>,
    /// The thread's open steps, innermost last.
    pub steps: Vec<StepInput>,
}

impl ThreadInput {
    /// Whether the thread is in a wait (idle, paused or parked): not active.
    fn waiting(&self) -> bool {
        self.idle || self.paused || self.parked
    }
}

/// One OS thread of the process at one tick (every thread, with a pulse or not), for the CPU across the process.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OsThreadInput {
    /// The OS thread id.
    pub tid: u64,
    /// Its cumulative CPU time, in milliseconds.
    pub cpu_ms: f64,
}

/// One tally of a span at one tick: the span's own (the rolled-up ones repeat the children's, so they are not read).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TallyInput {
    /// The tally's name.
    pub name: String,
    /// `step` (exclusive), `nested` or `flow`.
    pub kind: &'static str,
    /// Occurrences so far.
    pub count: u64,
    /// Items so far.
    pub items: u64,
    /// Timed milliseconds so far (thread time).
    pub total_ms: f64,
}

/// One live span at one tick, as the layer's span table holds it.
#[derive(Debug, Clone, Default)]
pub struct SpanInput {
    /// The span's number (the layer's, monotonic; registry ids are recycled).
    pub sid: u64,
    /// The parent span's number, if the span has a parent.
    pub parent_sid: Option<u64>,
    /// The span's name (`pass.scan`).
    pub name: String,
    /// The lane the span runs in, copied from the nearest ancestor that has one (`lane-2`), if any.
    pub lane: Option<String>,
    /// The pass the span belongs to, if it declares one (`scan`).
    pub pass: Option<String>,
    /// The span is resident (`pg_span::resident!`): the span of a thread that lives as long as its service. Its threads
    /// all waiting is its rest, so it is not given the all-idle verdict, and it is not a lane at work nor a sign that
    /// anything is running (the snapshot cadence).
    pub resident: bool,
    /// When the span was first entered (ms, monotonic): the snapshot's age.
    pub first_entered_ms: u64,
    /// The last movement credited to the span or any descendant (ms, monotonic), already propagated up the tree.
    pub last_moved_ms: u64,
    /// The serials of the threads currently inside the span (its subtree, as the layer computed it).
    pub threads: Vec<u64>,
    /// At least one thread is inside the span now.
    pub entered: bool,
    /// The total of what the span will process, where it is known in O(1).
    pub total: Option<u64>,
    /// Items the span has processed so far (the larger of its recorded and its live counter).
    pub items: u64,
    /// Bytes the span has processed so far.
    pub bytes: u64,
    /// Items the span has counted as failed so far.
    pub failed: u64,
    /// The tallies the span owns, with their totals now.
    pub tallies: Vec<TallyInput>,
    /// A thread that adopted a context the span never entered is credited here (the coverage tests assert none).
    pub unattributed: bool,
    /// The span is alive but has not been entered for the lingering threshold (a stored clone keeps it open).
    pub lingering: bool,
    /// Every thread attached to the span (adopted) is idle.
    pub attached_threads_idle_all: bool,
}

/// The log's own figures at one tick: how often an emitter waited for the writer's queue or a trace ring, cumulative.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LogInput {
    /// Emitters that waited for room in the record writer's queue, so far.
    pub queue_waits: u64,
    /// Records in the writer's queue now.
    pub queued: u64,
    /// Emitters that waited on a full trace ring, so far.
    pub trace_waits: u64,
}

/// Everything one tick reads. The caller fills it; [`step`] only reads it.
pub struct Readings<'a> {
    /// The tick's clock.
    pub now: Now,
    /// The process's counters.
    pub process: ProcessInput,
    /// Every live thread's pulse, waits and steps.
    pub threads: &'a [ThreadInput],
    /// Every OS thread of the process, for the CPU across the process.
    pub os_threads: &'a [OsThreadInput],
    /// Every live span of the layer's table.
    pub spans: &'a [SpanInput],
    /// The gauges read now.
    pub gauges: &'a [(&'static str, u64)],
    /// The holder of the database's write lock, by name, if the layer resolved one.
    pub write_lock: Option<&'a str>,
    /// How long the previous tick's own work took (ms): the watchdog's cost, and a starve's evidence.
    pub tick_cost_ms: u64,
    /// The log's own figures.
    pub log: LogInput,
    /// The OS's name of a thread with no pulse (one OS call; only asked for the few threads a snapshot names).
    pub os_name: &'a dyn Fn(u64) -> Option<String>,
}

/// A thread whose stack is worth sampling now: its innermost step has been open too long, or a busy-quiet verdict names
/// its span. The caller samples it off the watchdog's thread and writes a `stacks` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleRequest {
    /// The thread's pulse serial.
    pub serial: u64,
    /// The OS thread id.
    pub tid: u64,
    /// The thread's name, if it has one.
    pub name: Option<String>,
    /// Why it is sampled, in words.
    pub reason: String,
}

/// The classifier's memory between ticks. Create one with [`State::new`] and pass the same one to every [`step`].
#[derive(Debug, Default)]
pub struct State {
    /// The process's counters at the previous tick; `None` before the first tick.
    prev: Option<Reading>,
    /// The process's counters at the last snapshot: the snapshot's figures are over the time since then.
    at_snapshot: Option<Reading>,
    /// Consecutive ticks over the busy threshold.
    busy_ticks: u32,
    /// The instant of the last suspend: quiet time is counted from here, not from before it.
    reset_at: u64,
    /// Whether a lane span was entered at the previous tick (a lane that just ended keeps its snapshot cadence one tick).
    lane_entered: bool,
    /// When the last snapshot was written (ms, monotonic).
    last_snapshot: Option<u64>,
    /// The longest tick cost since the last snapshot (ms).
    tick_max_ms: u64,
    /// The log's figures at the last snapshot.
    log_at_snapshot: LogInput,
    /// Each thread's last counters and interval sums, by serial.
    threads: BTreeMap<u64, ThreadMemo>,
    /// Each OS thread's CPU at the last snapshot, by tid (for the CPU across the process over the interval).
    os_at_snapshot: BTreeMap<u64, f64>,
    /// Each live span's interval sums and its figures at the last snapshot, by sid.
    spans: BTreeMap<u64, SpanMemo>,
    /// When each verdict was last written for a span or thread, by (id, verdict, is warning): the repeat limit.
    repeats: BTreeMap<(u64, Rule, bool), u64>,
    /// When each thread was last sampled (ms, monotonic), by serial; entries older than the sampling interval go.
    sampled: BTreeMap<u64, u64>,
    /// The samplings asked for by the last tick, for the caller to take.
    samples: Vec<SampleRequest>,
}

impl State {
    /// A classifier with no history: its first tick only reads the counters.
    pub fn new() -> State {
        State::default()
    }

    /// The threads the last tick asked to sample (each at most once per [`Config::sample_every_ms`]). The list is then
    /// empty until the next tick asks again.
    pub fn take_samples(&mut self) -> Vec<SampleRequest> {
        std::mem::take(&mut self.samples)
    }
}

/// The level of a record the watchdog writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmitLevel {
    /// Info: a snapshot, an overshoot, a verdict that names progress or a stall not yet old enough to warn about.
    Info,
    /// Warn: a stall (no movement in the subtree, and the process is not making progress) or a straggler.
    Warn,
    /// Debug: reserved for the caller; the classifier emits no debug record.
    Debug,
}

/// One record the watchdog writes: its level, target, message and fields. The caller writes it as a record.
#[derive(Debug, Clone)]
pub struct Emit {
    /// The record's level.
    pub level: EmitLevel,
    /// The record's target (`pg_log::watchdog`).
    pub target: &'static str,
    /// The record's message (`stalled`, `busy-quiet`, `snapshot`, ...).
    pub msg: String,
    /// The record's fields.
    pub fields: Map<String, Value>,
}

/// The process's counters at a tick, kept for the next tick's deltas and the next snapshot's.
#[derive(Debug, Clone, Copy)]
struct Reading {
    mono_ms: u64,
    cpu_ms: f64,
    io_bytes: u64,
    io_other_bytes: u64,
    page_faults: u64,
}

impl Reading {
    /// The reading of a tick's counters.
    fn of(mono_ms: u64, process: &ProcessInput) -> Reading {
        Reading {
            mono_ms,
            cpu_ms: process.cpu_ms,
            io_bytes: process.io_bytes,
            io_other_bytes: process.io_other_bytes,
            page_faults: process.page_faults,
        }
    }
}

/// What the classifier keeps of a thread between ticks.
#[derive(Debug, Clone, Copy, Default)]
struct ThreadMemo {
    cpu_ms: Option<f64>,
    progress: u64,
    sql: u64,
    moved_at: u64,
    active_since: u64,
    /// When the thread was first seen parked in its current parked spell (ms, monotonic); `None` when it is not parked.
    parked_since: Option<u64>,
    /// Its CPU at the last snapshot (or when it was first seen since).
    cpu_at_snapshot: Option<f64>,
    /// Its context switches at the last snapshot.
    cs_at_snapshot: Option<u64>,
    /// Milliseconds since the last snapshot it was in a span, active, with no exclusive step open.
    unaccounted_ms: u64,
    /// The thread has moved at least once since it was first seen (the main-thread rule judges only a thread that ticks).
    ever_moved: bool,
}

/// The accounting of one step name of a span over an interval: the wall and CPU of the ticks its threads spent with it
/// as their innermost open step.
#[derive(Debug, Clone, Copy, Default)]
struct StepTime {
    wall_ms: u64,
    cpu_ms: f64,
}

/// What the classifier keeps of a span between snapshots: its figures at the last snapshot and its sums since then.
#[derive(Debug, Clone, Default)]
struct SpanMemo {
    /// Items at the last snapshot, and when it was.
    items: u64,
    at: u64,
    /// The peak rate, decaying by 5% a snapshot.
    peak: f64,
    /// Whether a snapshot has seen the span yet (the rates need one).
    seen: bool,
    /// Each tally's figures at the last snapshot, by name: count, items, total milliseconds.
    tallies: BTreeMap<String, (u64, u64, f64)>,
    /// Thread time since the last snapshot its threads were active in it (sampled at the ticks).
    active_ms: u64,
    /// Thread time since the last snapshot its threads were active in it with no exclusive step open.
    unaccounted_ms: u64,
    /// The steps its threads spent the ticks in since the last snapshot (the innermost open step's name).
    steps: BTreeMap<&'static str, StepTime>,
}

/// A verdict the classifier can reach for a span or a thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rule {
    /// Every thread in the subtree is idle, none paused: waiting, but the span never finished.
    AllIdle,
    /// Nothing moves, the CPU is about zero, the I/O and the faults are flat.
    Stalled,
    /// The I/O or the faults are moving: the work is in the disk, and progressing.
    BlockedIo,
    /// The CPU is busy but the loop has not moved (not SQLite's steps alone, which is `BusyInSql`).
    BusyQuiet,
    /// Only the SQLite steps move, while the loop has been flat for the busy-in-SQL threshold.
    BusyInSql,
    /// A thread that is not idle or paused has not moved for the straggler threshold.
    Straggler,
    /// The main (UI) thread stopped ticking while the process is busy.
    MainQuiet,
}

/// One thread's movement and CPU at this tick.
#[derive(Debug, Clone, Copy)]
struct ThreadTick {
    cpu_delta: f64,
    sql_moved: bool,
    moved_at: u64,
    active_since: u64,
    parked_since: Option<u64>,
}

/// What one tick reads, gathered for the emitters.
struct Tick<'a> {
    now: Now,
    /// The process's CPU over the tick, in cores.
    cores: f64,
    /// The process's I/O bytes over the tick.
    io: u64,
    /// The process's page faults over the tick.
    faults: u64,
    write_lock: Option<&'a str>,
    ticks: BTreeMap<u64, ThreadTick>,
    by_serial: BTreeMap<u64, &'a ThreadInput>,
    by_sid: BTreeMap<u64, &'a SpanInput>,
}

impl<'a> Tick<'a> {
    /// When the thread last moved (ms, monotonic); now when it is new.
    fn moved_at(&self, serial: u64) -> u64 {
        self.ticks.get(&serial).map_or(self.now.mono_ms, |k| k.moved_at)
    }

    /// How long the thread has been parked, in milliseconds; zero when it is not parked.
    fn parked_for(&self, serial: u64) -> u64 {
        self.ticks.get(&serial).and_then(|k| k.parked_since).map_or(0, |since| self.now.mono_ms.saturating_sub(since))
    }

    /// The threads of a span's subtree, as the layer listed them and this tick knows them.
    fn members(&self, span: &SpanInput) -> Vec<&'a ThreadInput> {
        span.threads.iter().filter_map(|serial| self.by_serial.get(serial).copied()).collect()
    }

    /// The threads ranked least recently moved first (ties by serial).
    fn ranked<'b>(&self, subtree: &[&'b ThreadInput]) -> Vec<&'b ThreadInput> {
        let mut ranked: Vec<&ThreadInput> = subtree.to_vec();
        ranked.sort_by_key(|t| (self.moved_at(t.serial), t.serial));
        ranked
    }

    /// One thread as the records show it, with the defaults left out. `interval` adds the thread's figures since the
    /// last snapshot (CPU, context switches, unaccounted time), as a snapshot lists them.
    fn thread(&self, t: &ThreadInput, interval: Option<&ThreadMemo>) -> Value {
        let now = self.now.mono_ms;
        let mut out = Map::new();
        put(&mut out, "serial", json!(t.serial));
        put(&mut out, "tid", json!(t.tid));
        put(&mut out, "name", json!(t.name));
        let wait = if t.parked {
            Some("parked")
        } else if t.paused {
            Some("paused")
        } else if t.idle {
            Some("idle")
        } else {
            None
        };
        put(&mut out, "wait", json!(wait));
        put(&mut out, "reason", json!(t.wait_reason));
        put(&mut out, "os_wait", json!(t.os_wait));
        put(&mut out, "parked_for_ms", json!(self.parked_for(t.serial)));
        put(&mut out, "in_sql_age_ms", json!(t.in_sql_since.map(|since| now.saturating_sub(since))));
        put(&mut out, "note", json!(t.note));
        put(&mut out, "moved_ago_ms", json!(now.saturating_sub(self.moved_at(t.serial))));
        put(&mut out, "frames", json!(t.frames));
        let steps: Vec<Value> = t
            .steps
            .iter()
            .map(|s| {
                let mut step = Map::new();
                put(&mut step, "name", json!(s.name));
                put(&mut step, "age_ms", json!(now.saturating_sub(s.since_ms)));
                put(&mut step, "items", json!(s.items));
                put(&mut step, "unit", json!(s.unit));
                if !s.exclusive {
                    put(&mut step, "nested", json!(true));
                }
                Value::Object(step)
            })
            .collect();
        put(&mut out, "steps", Value::Array(steps));
        if let Some(memo) = interval {
            let cpu = match (t.cpu_ms, memo.cpu_at_snapshot) {
                (Some(current), Some(before)) => (current - before).max(0.0),
                _ => 0.0,
            };
            put(&mut out, "cpu_ms", json!(round(cpu)));
            let cs = match (t.context_switches, memo.cs_at_snapshot) {
                (Some(current), Some(before)) => current.saturating_sub(before),
                _ => 0,
            };
            put(&mut out, "cs", json!(cs));
            put(&mut out, "unaccounted_ms", json!(memo.unaccounted_ms));
        }
        Value::Object(out)
    }

    /// A stall verdict for a span: the span, its quiet time, the process's deltas and the least recently moved threads.
    fn stall(&self, rule: Rule, level: EmitLevel, span: &SpanInput, quiet: u64, subtree: &[&ThreadInput]) -> Emit {
        let threads: Vec<Value> =
            self.ranked(subtree).into_iter().take(LISTED_THREADS).map(|t| self.thread(t, None)).collect();
        emit(
            level,
            message(rule),
            json!({
                "span": span.name,
                "sid": span.sid,
                "lane": span.lane,
                "pass": span.pass,
                "quiet_ms": quiet,
                "verdict": message(rule),
                "process": { "cpu_cores": round(self.cores), "io_bytes": self.io, "page_faults": self.faults },
                "threads": threads,
                "write_lock": self.write_lock,
            }),
        )
    }

    /// A straggler: one thread that is neither idle, paused nor parked and has not moved for the straggler threshold.
    fn straggler(&self, t: &ThreadInput, age: u64) -> Emit {
        emit(
            EmitLevel::Warn,
            message(Rule::Straggler),
            json!({
                "verdict": message(Rule::Straggler),
                "age_ms": age,
                "thread": self.thread(t, None),
                "write_lock": self.write_lock,
            }),
        )
    }
}

/// Inserts `value` under `key` unless it is a default: null, false, zero, an empty text, array or object.
fn put(map: &mut Map<String, Value>, key: &str, value: Value) {
    let default = match &value {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
    };
    if !default {
        set(map, key, value);
    }
}

/// A figure rounded to three decimals, as the snapshot writes ratios and milliseconds of CPU.
fn round(x: f64) -> f64 {
    if x.is_finite() { (x * 1000.0).round() / 1000.0 } else { 0.0 }
}

/// One tick of the watchdog. `readings` is everything the tick read (see [`Readings`]). Returns the records to write, in
/// order; the threads to sample are then in [`State::take_samples`].
///
/// The first tick after a new [`State`] only reads the counters: the stall rules need a delta, so nothing is judged on
/// that tick. Spans and threads are judged as their subtrees, so the caller passes the layer's propagated
/// `last_moved_ms`, not a span's own movement. A tick that comes more than [`Config::overshoot_factor`] ticks after the
/// last one writes `watchdog.overshoot`: a suspend (long, with no CPU) restarts the quiet times; a starve (shorter, or with
/// CPU) resets nothing, and its deltas are over the real interval.
pub fn step(state: &mut State, cfg: &Config, readings: &Readings<'_>) -> Vec<Emit> {
    let now = readings.now;
    let process = readings.process;
    let mut out = Vec::new();
    state.samples.clear();
    // A repeat is limited for `repeat_ms` only, so entries older than that are dropped here (this also bounds the map).
    state.repeats.retain(|_, at| now.mono_ms.saturating_sub(*at) < cfg.repeat_ms);
    state.sampled.retain(|_, at| now.mono_ms.saturating_sub(*at) < cfg.sample_every_ms);
    state.tick_max_ms = state.tick_max_ms.max(readings.tick_cost_ms);
    let warm = state.prev.is_some();
    let dt_ms = state.prev.map_or(0, |p| now.mono_ms.saturating_sub(p.mono_ms));
    let (d_cpu, d_io, d_faults) = match state.prev {
        Some(p) => (
            (process.cpu_ms - p.cpu_ms).max(0.0),
            process.io_bytes.saturating_sub(p.io_bytes),
            process.page_faults.saturating_sub(p.page_faults),
        ),
        None => (0.0, 0, 0),
    };
    let cores = d_cpu / pg_model::num::size(dt_ms.max(1));
    if warm && dt_ms > cfg.overshoot_factor.saturating_mul(cfg.tick_ms) {
        let suspend = dt_ms >= cfg.suspend_ms && cores < cfg.quiet_fraction;
        out.push(emit(
            EmitLevel::Info,
            "watchdog.overshoot",
            json!({
                "dt_ms": dt_ms,
                "cause": if suspend { "suspend" } else { "starve" },
                "last_tick_ms": readings.tick_cost_ms,
                "cpu_cores": round(cores),
            }),
        ));
        if suspend {
            // The machine slept: nothing could move, so the quiet and parked times skip the gap, and the spans' quiet time
            // counts from here. The counters stay: the deltas over the gap are real (and about zero).
            let gap = dt_ms.saturating_sub(cfg.tick_ms);
            for memo in state.threads.values_mut() {
                memo.moved_at = memo.moved_at.saturating_add(gap).min(now.mono_ms);
                memo.active_since = memo.active_since.saturating_add(gap).min(now.mono_ms);
                memo.parked_since = memo.parked_since.map(|since| since.saturating_add(gap).min(now.mono_ms));
            }
            state.reset_at = now.mono_ms;
            state.busy_ticks = 0;
            state.prev = Some(Reading::of(now.mono_ms, &process));
            return out;
        }
    }
    state.prev = Some(Reading::of(now.mono_ms, &process));
    if state.at_snapshot.is_none() {
        state.at_snapshot = state.prev;
    }
    if warm && cores >= cfg.busy_fraction {
        state.busy_ticks = state.busy_ticks.saturating_add(1);
    } else {
        state.busy_ticks = 0;
    }
    let busy = state.busy_ticks >= cfg.busy_ticks.max(1);
    let ticks = thread_ticks(state, readings.threads, now.mono_ms, warm);
    let view = Tick {
        now,
        cores,
        io: d_io,
        faults: d_faults,
        write_lock: readings.write_lock,
        ticks,
        by_serial: readings.threads.iter().map(|t| (t.serial, t)).collect(),
        by_sid: readings.spans.iter().map(|s| (s.sid, s)).collect(),
    };
    account(state, readings, &view, if warm { dt_ms } else { 0 });
    let mut judged = Vec::new();
    if warm {
        judge_stalls(state, cfg, readings.spans, &view, &mut judged, &mut out);
        judge_stragglers(state, cfg, readings.threads, &view, &mut judged, &mut out);
        judge_main(state, cfg, readings.threads, &view, &mut out);
        ask_samples(state, cfg, readings.threads, &view);
    }
    let stuck = judged.iter().any(|(rule, _)| *rule != Rule::MainQuiet);
    // A resident span is entered for its service's life: it says nothing about a lane at work or anything running.
    let working = || readings.spans.iter().filter(|s| s.entered && !s.resident);
    let lane_now = working().any(|s| s.lane.is_some());
    let lane_active = lane_now || state.lane_entered;
    state.lane_entered = lane_now;
    let entered_any = working().next().is_some();
    // The cadence: 30 s while a lane is entered or the process is busy, 5 min while stuck, 10 min when nothing is entered.
    let cadence = if lane_active || busy {
        Some((cfg.snapshot_busy_ms, "busy"))
    } else if stuck {
        Some((cfg.snapshot_stuck_ms, "stuck"))
    } else if !entered_any {
        Some((cfg.snapshot_alive_ms, "alive"))
    } else {
        None
    };
    if let Some(cadence) = cadence
        && state.last_snapshot.is_none_or(|last| now.mono_ms.saturating_sub(last) >= cadence.0)
    {
        let rules: Vec<Rule> = judged.iter().map(|(rule, _)| *rule).collect();
        let verdict = verdict_of(&rules, lane_active || busy);
        out.push(snapshot(state, readings, &view, cadence, verdict));
        state.last_snapshot = Some(now.mono_ms);
    }
    out
}

/// The threads' movement and CPU at this tick, and the memo each keeps for the next one. Threads that are gone are dropped.
fn thread_ticks(state: &mut State, threads: &[ThreadInput], now: u64, warm: bool) -> BTreeMap<u64, ThreadTick> {
    let mut ticks = BTreeMap::new();
    let mut next = BTreeMap::new();
    for t in threads {
        let memo = state.threads.get(&t.serial).copied();
        let cpu_delta = match (warm, memo.and_then(|m| m.cpu_ms), t.cpu_ms) {
            (true, Some(before), Some(current)) => (current - before).max(0.0),
            _ => 0.0,
        };
        let progress_moved = memo.is_some_and(|m| m.progress != t.loop_progress);
        let sql_moved = memo.is_some_and(|m| m.sql != t.sql_ticks);
        let moved = progress_moved || sql_moved;
        let moved_at = match memo {
            Some(m) if !moved => m.moved_at,
            _ => now,
        };
        // A thread counts as not moving only while it is neither idle, paused nor parked: those are waits, not stragglers.
        let active_since = match memo {
            Some(m) if !moved && !t.waiting() => m.active_since,
            _ => now,
        };
        // A parked spell is timed from its first parked tick, and ends the tick the thread is not parked.
        let parked_since = if t.parked { Some(memo.and_then(|m| m.parked_since).unwrap_or(now)) } else { None };
        let kept = ThreadMemo {
            cpu_ms: t.cpu_ms,
            progress: t.loop_progress,
            sql: t.sql_ticks,
            moved_at,
            active_since,
            parked_since,
            cpu_at_snapshot: memo.and_then(|m| m.cpu_at_snapshot).or(t.cpu_ms),
            cs_at_snapshot: memo.and_then(|m| m.cs_at_snapshot).or(t.context_switches),
            unaccounted_ms: memo.map_or(0, |m| m.unaccounted_ms),
            ever_moved: memo.is_some_and(|m| m.ever_moved) || progress_moved,
        };
        // A pulse's serial is its own, so each is new here.
        next.put_new(t.serial, kept);
        ticks.put_new(t.serial, ThreadTick { cpu_delta, sql_moved, moved_at, active_since, parked_since });
    }
    state.threads = next;
    ticks
}

/// Accounts the tick's `dt` ms: each thread's wall and CPU to its innermost open step (under its innermost span), and
/// each active thread's time to the spans it is entered in, as active time and, with no exclusive step open, as
/// unaccounted time (the thread's too). Drops the memos of the spans that are gone.
fn account(state: &mut State, readings: &Readings<'_>, view: &Tick<'_>, dt: u64) {
    state.spans.retain(|sid, _| view.by_sid.contains_key(sid));
    if dt == 0 {
        return;
    }
    for t in readings.threads {
        let cpu = view.ticks.get(&t.serial).map_or(0.0, |k| k.cpu_delta);
        if let (Some(step), Some(innermost)) = (t.steps.last(), t.frames.last())
            && view.by_sid.contains_key(innermost)
        {
            let time = state.spans.entry(*innermost).or_default().steps.entry(step.name).or_default();
            time.wall_ms = time.wall_ms.saturating_add(dt);
            time.cpu_ms += cpu;
        }
        if t.waiting() || t.frames.is_empty() {
            continue;
        }
        let covered = t.steps.iter().any(|s| s.exclusive);
        let mut seen: Vec<u64> = Vec::with_capacity(t.frames.len());
        for sid in &t.frames {
            if seen.contains(sid) || !view.by_sid.contains_key(sid) {
                continue;
            }
            seen.push(*sid);
            let memo = state.spans.entry(*sid).or_default();
            memo.active_ms = memo.active_ms.saturating_add(dt);
            if !covered {
                memo.unaccounted_ms = memo.unaccounted_ms.saturating_add(dt);
            }
        }
        if !covered && let Some(memo) = state.threads.get_mut(&t.serial) {
            memo.unaccounted_ms = memo.unaccounted_ms.saturating_add(dt);
        }
    }
}

/// Judges every entered span whose subtree has been quiet for the stall threshold, and emits the verdicts not repeated
/// within the repeat limit. A subtree with a paused or parked thread is exempt: a pause or a hold is not a deadlock.
fn judge_stalls(
    state: &mut State,
    cfg: &Config,
    spans: &[SpanInput],
    view: &Tick,
    judged: &mut Vec<(Rule, u64)>,
    out: &mut Vec<Emit>,
) {
    for span in spans.iter().filter(|s| s.entered) {
        let quiet = view.now.mono_ms.saturating_sub(span.last_moved_ms.max(state.reset_at));
        if quiet < cfg.stall_ms {
            continue;
        }
        let subtree = view.members(span);
        if subtree.is_empty() || subtree.iter().any(|t| t.paused || t.parked) {
            continue;
        }
        let rule = judge(&subtree, quiet, view, cfg);
        // A resident span whose threads all wait is its service at rest (the spans of its work are judged for themselves).
        if rule == Rule::AllIdle && span.resident {
            continue;
        }
        judged.push((rule, span.sid));
        let level = level_of(rule, quiet, cfg);
        if due(&mut state.repeats, (span.sid, rule, level == EmitLevel::Warn), view.now.mono_ms) {
            out.push(view.stall(rule, level, span, quiet, &subtree));
        }
        if rule == Rule::BusyQuiet {
            for t in subtree.iter().filter(|t| !t.waiting()) {
                request_sample(
                    state,
                    t,
                    view.now.mono_ms,
                    format!("busy-quiet in {} for {} s", span.name, quiet / 1000),
                );
            }
        }
    }
}

/// The verdict for a span's subtree that has been quiet for the stall threshold, from the process's deltas and the
/// subtree's threads (the order is the plan's: every thread idle; no CPU and no I/O; I/O or faults moving; SQLite only;
/// busy).
fn judge(subtree: &[&ThreadInput], quiet: u64, view: &Tick, cfg: &Config) -> Rule {
    if subtree.iter().all(|t| t.idle) {
        return Rule::AllIdle;
    }
    let io_moving = view.io > cfg.io_quiet_bytes;
    let faults_moving = view.faults > cfg.fault_quiet;
    if view.cores < cfg.quiet_fraction && !io_moving && !faults_moving {
        Rule::Stalled
    } else if io_moving || faults_moving {
        Rule::BlockedIo
    } else if quiet >= cfg.busy_sql_info_ms
        && subtree.iter().any(|t| view.ticks.get(&t.serial).is_some_and(|k| k.sql_moved))
    {
        Rule::BusyInSql
    } else {
        Rule::BusyQuiet
    }
}

/// The level of a stall verdict: the warnings are a stall, all idle, and busy work quiet for the warning thresholds.
fn level_of(rule: Rule, quiet: u64, cfg: &Config) -> EmitLevel {
    match rule {
        Rule::AllIdle | Rule::Stalled | Rule::Straggler | Rule::MainQuiet => EmitLevel::Warn,
        Rule::BlockedIo => EmitLevel::Info,
        Rule::BusyQuiet if quiet >= cfg.busy_quiet_warn_ms => EmitLevel::Warn,
        Rule::BusyInSql if quiet >= cfg.busy_sql_warn_ms => EmitLevel::Warn,
        Rule::BusyQuiet | Rule::BusyInSql => EmitLevel::Info,
    }
}

/// The message of a verdict, as the record carries it.
fn message(rule: Rule) -> &'static str {
    match rule {
        Rule::AllIdle => "stalled (all idle)",
        Rule::Stalled => "stalled",
        Rule::BlockedIo => "blocked in I/O, progressing",
        Rule::BusyQuiet => "busy-quiet",
        Rule::BusyInSql => "busy-in-sql",
        Rule::Straggler => "straggler",
        Rule::MainQuiet => "main thread not ticking",
    }
}

/// Judges each thread that is neither idle, paused nor parked, has been inside a span, and has not moved for the
/// straggler threshold. A thread with no span above it is not judged: there is no step to name. Idle, paused and
/// parked threads are waits.
fn judge_stragglers(
    state: &mut State,
    cfg: &Config,
    threads: &[ThreadInput],
    view: &Tick,
    judged: &mut Vec<(Rule, u64)>,
    out: &mut Vec<Emit>,
) {
    for t in threads {
        if t.waiting() || t.frames.is_empty() {
            continue;
        }
        let Some(tick) = view.ticks.get(&t.serial) else { continue };
        let age = view.now.mono_ms.saturating_sub(tick.active_since);
        if age < cfg.straggler_ms {
            continue;
        }
        judged.push((Rule::Straggler, t.serial));
        if due(&mut state.repeats, (t.serial, Rule::Straggler, true), view.now.mono_ms) {
            out.push(view.straggler(t, age));
        }
    }
}

/// The main-thread rule: the thread named `main` (the UI thread, which ticks on a timer) that has ticked before, is not in
/// a wait, and has not ticked for [`Config::main_quiet_ms`] while the process is busy is reported, at most every repeat
/// interval. A `main` that never ticks (a command line's) is not judged.
fn judge_main(state: &mut State, cfg: &Config, threads: &[ThreadInput], view: &Tick, out: &mut Vec<Emit>) {
    if view.cores < cfg.busy_fraction {
        return;
    }
    for t in threads.iter().filter(|t| t.name.as_deref() == Some("main") && !t.waiting()) {
        let Some(memo) = state.threads.get(&t.serial) else { continue };
        let quiet = view.now.mono_ms.saturating_sub(memo.moved_at);
        if !memo.ever_moved || quiet < cfg.main_quiet_ms {
            continue;
        }
        if due(&mut state.repeats, (t.serial, Rule::MainQuiet, true), view.now.mono_ms) {
            out.push(emit(
                EmitLevel::Warn,
                message(Rule::MainQuiet),
                json!({
                    "verdict": message(Rule::MainQuiet),
                    "quiet_ms": quiet,
                    "process": { "cpu_cores": round(view.cores) },
                    "thread": view.thread(t, None),
                }),
            ));
        }
    }
}

/// Asks to sample each thread whose innermost open step has been open for [`Config::sample_step_ms`].
fn ask_samples(state: &mut State, cfg: &Config, threads: &[ThreadInput], view: &Tick) {
    for t in threads {
        let Some(step) = t.steps.last() else { continue };
        let age = view.now.mono_ms.saturating_sub(step.since_ms);
        if age >= cfg.sample_step_ms && !t.waiting() {
            request_sample(state, t, view.now.mono_ms, format!("step {} open for {} s", step.name, age / 1000));
        }
    }
}

/// Adds a sampling of `t`, unless it was sampled within [`Config::sample_every_ms`], it has no OS id, or the tick has
/// asked for its most already.
fn request_sample(state: &mut State, t: &ThreadInput, now: u64, reason: String) {
    if t.tid == 0 || state.samples.len() >= SAMPLES_PER_TICK {
        return;
    }
    let Entry::Vacant(slot) = state.sampled.entry(t.serial) else { return };
    slot.fill(now);
    state.samples.push(SampleRequest { serial: t.serial, tid: t.tid, name: t.name.clone(), reason });
}

/// Whether a verdict may be written now: not while the same one was written within the repeat limit (the caller has
/// already pruned the entries older than that). The key includes the level, so a promotion is written at once.
fn due(repeats: &mut BTreeMap<(u64, Rule, bool), u64>, key: (u64, Rule, bool), now: u64) -> bool {
    match repeats.entry(key) {
        Entry::Occupied(_) => false,
        Entry::Vacant(slot) => {
            slot.fill(now);
            true
        }
    }
}

/// The verdict a snapshot carries: the worst stall judged this tick, else the state of the process.
fn verdict_of(judged: &[Rule], progressing: bool) -> &'static str {
    if judged.iter().any(|r| matches!(r, Rule::AllIdle | Rule::Stalled | Rule::Straggler)) {
        "stalled"
    } else if judged.contains(&Rule::BusyInSql) {
        "busy-in-sql"
    } else if judged.contains(&Rule::BusyQuiet) {
        "busy-quiet"
    } else if judged.contains(&Rule::BlockedIo) {
        "blocked-io"
    } else if progressing {
        "progressing"
    } else {
        "idle"
    }
}

/// The rank of a thread in a snapshot's list, lowest first: the active threads in a span or with CPU (the busiest first),
/// then the parked ones (the longest parked first), then the others in a span (the least recently moved first). A thread
/// in no span, with no CPU and not parked is not listed.
fn thread_rank(t: &ThreadInput, cpu: f64, view: &Tick) -> Option<(u8, i64, u64)> {
    let in_span = !t.frames.is_empty();
    let cpu_key = -pg_model::num::f64_to_i64(cpu * 1000.0);
    if !t.waiting() && (in_span || cpu > 0.0) {
        Some((0, cpu_key, t.serial))
    } else if t.parked {
        Some((1, -i64::try_from(view.parked_for(t.serial)).unwrap_or(i64::MAX), t.serial))
    } else if in_span {
        Some((2, i64::try_from(view.moved_at(t.serial)).unwrap_or(i64::MAX), t.serial))
    } else {
        None
    }
}

/// The snapshot (record schema 2): the process over the interval since the last snapshot (`dt_ms`), every thread worth
/// listing once (its waits, open steps, CPU and context switches over the interval), the busiest threads of the process
/// and the CPU outside every span by thread name, every entered span (its age, quiet time, live counters, rates, tally
/// deltas, active and unaccounted time and the steps its threads spent the ticks in), the gauges and the write-lock holder.
/// Each list is bounded, so the record does not grow with the process. Rolls the interval figures forward.
fn snapshot(
    state: &mut State,
    readings: &Readings<'_>,
    view: &Tick,
    cadence: (u64, &'static str),
    verdict: &'static str,
) -> Emit {
    let now = view.now;
    let process = readings.process;
    let base = state.at_snapshot.unwrap_or_else(|| Reading::of(now.mono_ms, &process));
    let dt_ms = now.mono_ms.saturating_sub(base.mono_ms);
    let d_cpu = (process.cpu_ms - base.cpu_ms).max(0.0);
    let mut fields = Map::new();
    put(&mut fields, "cadence", json!(cadence.1));
    put(&mut fields, "interval_ms", json!(cadence.0));
    put(&mut fields, "dt_ms", json!(dt_ms));
    put(&mut fields, "verdict", json!(verdict));
    put(&mut fields, "wall_ms", json!(now.wall_ms));
    put(&mut fields, "write_lock", json!(readings.write_lock));
    put(&mut fields, "tick_ms", json!(state.tick_max_ms));
    let mut proc = Map::new();
    put(&mut proc, "cpu_ms", json!(round(process.cpu_ms)));
    put(&mut proc, "cpu_cores", json!(round(d_cpu / pg_model::num::size(dt_ms.max(1)))));
    put(&mut proc, "io_delta", json!(process.io_bytes.saturating_sub(base.io_bytes)));
    put(&mut proc, "io_other_delta", json!(process.io_other_bytes.saturating_sub(base.io_other_bytes)));
    put(&mut proc, "page_faults_delta", json!(process.page_faults.saturating_sub(base.page_faults)));
    put(&mut proc, "working_set", json!(process.working_set));
    put(&mut proc, "private_bytes", json!(process.private_bytes));
    put(&mut fields, "process", Value::Object(proc));
    let mut log = Map::new();
    put(&mut log, "queue_waits", json!(readings.log.queue_waits.saturating_sub(state.log_at_snapshot.queue_waits)));
    put(&mut log, "queued", json!(readings.log.queued));
    put(&mut log, "trace_waits", json!(readings.log.trace_waits.saturating_sub(state.log_at_snapshot.trace_waits)));
    put(&mut fields, "log", Value::Object(log));

    // The threads, listed once.
    let interval_cpu = |t: &ThreadInput| -> f64 {
        let before = state.threads.get(&t.serial).and_then(|m| m.cpu_at_snapshot);
        match (t.cpu_ms, before) {
            (Some(current), Some(before)) => (current - before).max(0.0),
            _ => 0.0,
        }
    };
    let mut ranked: Vec<((u8, i64, u64), &ThreadInput)> =
        readings.threads.iter().filter_map(|t| thread_rank(t, interval_cpu(t), view).map(|rank| (rank, t))).collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    let listed = ranked.len();
    let threads: Vec<Value> =
        ranked.iter().take(SNAPSHOT_THREADS).map(|(_, t)| view.thread(t, state.threads.get(&t.serial))).collect();
    put(&mut fields, "threads", Value::Array(threads));
    if listed > SNAPSHOT_THREADS {
        put(&mut fields, "threads_more", json!(listed - SNAPSHOT_THREADS));
    }
    let parked = readings.threads.iter().filter(|t| t.parked).count();
    put(&mut fields, "parked", json!(parked));

    // The CPU across the process: the busiest threads, and the CPU of the threads in no span by name.
    let by_tid: BTreeMap<u64, &ThreadInput> = readings.threads.iter().map(|t| (t.tid, t)).collect();
    let mut busiest: Vec<(u64, f64)> = readings
        .os_threads
        .iter()
        .map(|os| (os.tid, (os.cpu_ms - state.os_at_snapshot.get(&os.tid).copied().unwrap_or(os.cpu_ms)).max(0.0)))
        .filter(|(_, cpu)| *cpu > 0.0)
        .collect();
    busiest.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let name_of = |tid: u64| -> String {
        by_tid
            .get(&tid)
            .and_then(|t| t.name.clone())
            .or_else(|| (readings.os_name)(tid))
            .unwrap_or_else(|| format!("tid {tid}"))
    };
    let top: Vec<Value> = busiest
        .iter()
        .take(TOP_THREADS)
        .map(|(tid, cpu)| {
            let mut entry = Map::new();
            put(&mut entry, "tid", json!(tid));
            put(&mut entry, "name", json!(name_of(*tid)));
            put(&mut entry, "cpu_ms", json!(round(*cpu)));
            let span = by_tid.get(tid).and_then(|t| t.frames.last()).and_then(|sid| view.by_sid.get(sid));
            put(&mut entry, "span", json!(span.map(|s| s.name.clone())));
            Value::Object(entry)
        })
        .collect();
    put(&mut fields, "top_threads", Value::Array(top));
    let mut unspanned: BTreeMap<String, f64> = BTreeMap::new();
    for (tid, cpu) in &busiest {
        if by_tid.get(tid).is_some_and(|t| !t.frames.is_empty()) {
            continue;
        }
        *unspanned.entry(name_of(*tid)).or_default() += cpu;
    }
    let mut groups: Vec<(String, f64)> = unspanned.into_iter().collect();
    groups.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut outside = Map::new();
    for (i, (name, cpu)) in groups.into_iter().enumerate() {
        if i < UNSPANNED_NAMES {
            put(&mut outside, &name, json!(round(cpu)));
        } else {
            let other = outside.get("other").and_then(Value::as_f64).unwrap_or(0.0);
            set(&mut outside, "other", json!(round(other + cpu)));
        }
    }
    put(&mut fields, "unspanned_cpu_ms", Value::Object(outside));

    // The entered spans.
    let mut rows = Vec::new();
    for span in readings.spans.iter().filter(|s| s.entered) {
        let subtree = view.members(span);
        let quiet = now.mono_ms.saturating_sub(span.last_moved_ms.max(state.reset_at));
        let memo = state.spans.entry(span.sid).or_default();
        let (rate, peak) = if memo.seen && now.mono_ms > memo.at {
            let secs = pg_model::num::size(now.mono_ms - memo.at) / 1_000.0;
            let rate = pg_model::num::size(span.items.saturating_sub(memo.items)) / secs;
            (rate, (memo.peak * 0.95).max(rate))
        } else {
            (0.0, memo.peak)
        };
        let mut row = Map::new();
        put(&mut row, "sid", json!(span.sid));
        put(&mut row, "parent_sid", json!(span.parent_sid));
        put(&mut row, "name", json!(span.name));
        put(&mut row, "lane", json!(span.lane));
        put(&mut row, "pass", json!(span.pass));
        put(&mut row, "resident", json!(span.resident));
        put(&mut row, "age_ms", json!(now.mono_ms.saturating_sub(span.first_entered_ms)));
        put(&mut row, "quiet_ms", json!(quiet));
        put(&mut row, "thread_count", json!(subtree.len()));
        put(&mut row, "total", json!(span.total));
        put(&mut row, "items", json!(span.items));
        put(&mut row, "bytes", json!(span.bytes));
        put(&mut row, "failed", json!(span.failed));
        put(&mut row, "rate_per_s", json!(round(rate)));
        put(&mut row, "rate_peak_per_s", json!(round(peak)));
        let mut tallies = Map::new();
        let mut next_tallies = BTreeMap::new();
        for tally in &span.tallies {
            let (count0, items0, ms0) = memo.tallies.get(&tally.name).copied().unwrap_or((0, 0, 0.0));
            let mut delta = Map::new();
            put(&mut delta, "count", json!(tally.count.saturating_sub(count0)));
            put(&mut delta, "items", json!(tally.items.saturating_sub(items0)));
            put(&mut delta, "total_ms", json!(round((tally.total_ms - ms0).max(0.0))));
            if !delta.is_empty() {
                put(&mut delta, "kind", json!(tally.kind));
                put(&mut tallies, &tally.name, Value::Object(delta));
            }
            next_tallies.put(tally.name.clone(), (tally.count, tally.items, tally.total_ms));
        }
        put(&mut row, "tallies", Value::Object(tallies));
        put(&mut row, "active_ms", json!(memo.active_ms));
        put(&mut row, "unaccounted_ms", json!(memo.unaccounted_ms));
        let mut steps = Map::new();
        for (name, time) in &memo.steps {
            put(&mut steps, name, json!({ "wall_ms": time.wall_ms, "cpu_ms": round(time.cpu_ms) }));
        }
        put(&mut row, "steps", Value::Object(steps));
        put(&mut row, "paused", json!(subtree.iter().any(|t| t.paused)));
        put(&mut row, "parked", json!(subtree.iter().any(|t| t.parked)));
        put(&mut row, "unattributed", json!(span.unattributed));
        put(&mut row, "lingering", json!(span.lingering));
        put(&mut row, "attached_threads_idle", json!(span.attached_threads_idle_all));
        rows.push(Value::Object(row));
        memo.items = span.items;
        memo.at = now.mono_ms;
        memo.peak = peak;
        memo.seen = true;
        memo.tallies = next_tallies;
        memo.active_ms = 0;
        memo.unaccounted_ms = 0;
        memo.steps.clear();
    }
    put(&mut fields, "spans", Value::Array(rows));
    let gauges: Map<String, Value> = readings.gauges.iter().map(|(name, v)| ((*name).to_string(), json!(v))).collect();
    put(&mut fields, "gauges", Value::Object(gauges));

    // The interval starts again here.
    state.at_snapshot = Some(Reading::of(now.mono_ms, &process));
    state.tick_max_ms = 0;
    state.log_at_snapshot = readings.log;
    state.os_at_snapshot = readings.os_threads.iter().map(|os| (os.tid, os.cpu_ms)).collect();
    for t in readings.threads {
        if let Some(memo) = state.threads.get_mut(&t.serial) {
            memo.cpu_at_snapshot = t.cpu_ms;
            memo.cs_at_snapshot = t.context_switches;
            memo.unaccounted_ms = 0;
        }
    }
    Emit { level: EmitLevel::Info, target: TARGET, msg: "snapshot".to_string(), fields }
}

/// A record with the module's target, its fields taken from a JSON object.
fn emit(level: EmitLevel, msg: &str, body: Value) -> Emit {
    let fields = match body {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    Emit { level, target: TARGET, msg: msg.to_string(), fields }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One tick of synthetic time.
    const TICK: u64 = 1_000;
    /// The wall clock's offset from the monotonic one in the tests.
    const WALL: u64 = 1_700_000_000_000;

    /// The OS names of the tests: none, so a thread with no pulse name shows as `tid N`.
    fn no_name(_tid: u64) -> Option<String> {
        None
    }

    /// Drives [`step`] over synthetic time: the clock moves by `dt`, the process counters by the given amounts.
    struct Driver {
        state: State,
        cfg: Config,
        t: u64,
        cpu_ms: f64,
        io: u64,
        faults: u64,
        os: Vec<OsThreadInput>,
        tick_cost_ms: u64,
    }

    impl Driver {
        fn new() -> Driver {
            Driver {
                state: State::new(),
                cfg: Config::default(),
                t: 0,
                cpu_ms: 0.0,
                io: 0,
                faults: 0,
                os: Vec::new(),
                tick_cost_ms: 0,
            }
        }

        /// The instant of the next tick: what a span's `last_moved_ms` is set to when it moved on that tick.
        fn next(&self) -> u64 {
            self.t + TICK
        }

        /// One tick of [`TICK`] ms with `cores` of CPU, `io` bytes and `faults` faults in it.
        fn tick(
            &mut self,
            cores: f64,
            io: u64,
            faults: u64,
            threads: &[ThreadInput],
            spans: &[SpanInput],
        ) -> Vec<(u64, Emit)> {
            self.advance(TICK, cores, io, faults, threads, spans)
        }

        /// One tick `dt` ms after the last one.
        fn advance(
            &mut self,
            dt: u64,
            cores: f64,
            io: u64,
            faults: u64,
            threads: &[ThreadInput],
            spans: &[SpanInput],
        ) -> Vec<(u64, Emit)> {
            self.t += dt;
            self.cpu_ms += cores * pg_model::num::size(dt);
            self.io += io;
            self.faults += faults;
            let now = Now { mono_ms: self.t, wall_ms: WALL + self.t };
            let process = ProcessInput {
                cpu_ms: self.cpu_ms,
                io_bytes: self.io,
                io_other_bytes: 0,
                page_faults: self.faults,
                working_set: 4 * u64::GIB,
                private_bytes: 3 * u64::GIB,
            };
            let readings = Readings {
                now,
                process,
                threads,
                os_threads: &self.os,
                spans,
                gauges: &[("test.gauge", 7)],
                write_lock: Some("holder"),
                tick_cost_ms: self.tick_cost_ms,
                log: LogInput::default(),
                os_name: &no_name,
            };
            step(&mut self.state, &self.cfg, &readings).into_iter().map(|e| (self.t, e)).collect()
        }
    }

    /// A thread inside the given spans, not idle, with the given loop counter.
    fn busy_thread(serial: u64, frames: &[u64], progress: u64) -> ThreadInput {
        ThreadInput {
            serial,
            tid: 100 + serial,
            name: Some(format!("lane-1-worker-{serial}")),
            frames: frames.to_vec(),
            loop_progress: progress,
            ..Default::default()
        }
    }

    /// An open step named `name`, exclusive, started at `since`.
    fn open_step(name: &'static str, since: u64) -> StepInput {
        StepInput { name, exclusive: true, since_ms: since, items: 0, unit: None }
    }

    /// A span entered by the given threads, last moved at `moved`.
    fn span(sid: u64, threads: &[u64], moved: u64) -> SpanInput {
        SpanInput {
            sid,
            name: format!("pass.{sid}"),
            threads: threads.to_vec(),
            entered: true,
            first_entered_ms: 0,
            last_moved_ms: moved,
            ..Default::default()
        }
    }

    /// The records of one message and level, with their times.
    fn of(out: &[(u64, Emit)], msg: &str, level: EmitLevel) -> Vec<u64> {
        out.iter().filter(|(_, e)| e.msg == msg && e.level == level).map(|(t, _)| *t).collect()
    }

    /// The first record of a message and level, if any.
    fn first(out: &[(u64, Emit)], msg: &str, level: EmitLevel) -> Option<Emit> {
        out.iter().find(|(_, e)| e.msg == msg && e.level == level).map(|(_, e)| e.clone())
    }

    /// The last snapshot written, if any.
    fn last_snapshot(out: &[(u64, Emit)]) -> Option<Emit> {
        out.iter().rev().find(|(_, e)| e.msg == "snapshot").map(|(_, e)| e.clone())
    }

    /// Runs `ticks` ticks of one second, with the same readings each tick, and gathers everything written.
    fn run_for(
        d: &mut Driver,
        ticks: u64,
        cores: f64,
        io: u64,
        faults: u64,
        mut inputs: impl FnMut(u64) -> (Vec<ThreadInput>, Vec<SpanInput>),
    ) -> Vec<(u64, Emit)> {
        let mut all = Vec::new();
        for _ in 0..ticks {
            let (threads, spans) = inputs(d.next());
            all.extend(d.tick(cores, io, faults, &threads, &spans));
        }
        all
    }

    #[test]
    fn a_moving_subtree_never_warns() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 300, 0.0, 0, 0, |at| {
            let parent = span(1, &[1], at);
            let child = SpanInput { parent_sid: Some(1), ..span(2, &[1], at) };
            (vec![busy_thread(1, &[1, 2], at / TICK)], vec![parent, child])
        });
        assert!(out.iter().all(|(_, e)| e.level != EmitLevel::Warn), "a moving subtree writes no warning");
        assert!(out.iter().all(|(_, e)| e.msg == "snapshot"), "only snapshots, while a lane is busy");
    }

    #[test]
    fn an_ancestor_with_nothing_moving_warns() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 200, 0.0, 0, 0, |_| {
            let parent = span(1, &[1], 0);
            let child = SpanInput { parent_sid: Some(1), ..span(2, &[1], 0) };
            (vec![busy_thread(1, &[1, 2], 0)], vec![parent, child])
        });
        let warn = out
            .iter()
            .find(|(_, e)| e.msg == "stalled" && e.level == EmitLevel::Warn && e.fields["sid"] == json!(1))
            .expect("the ancestor with nothing moving warns");
        assert_eq!(warn.0, 120_000, "after the stall threshold");
        assert_eq!(warn.1.fields["span"], json!("pass.1"));
    }

    #[test]
    fn one_paused_thread_exempts_its_span() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 300, 0.0, 0, 0, |_| {
            let paused = ThreadInput { paused: true, ..busy_thread(1, &[1], 0) };
            let idle = ThreadInput { idle: true, ..busy_thread(2, &[1], 0) };
            (vec![paused, idle], vec![span(1, &[1, 2], 0)])
        });
        assert!(
            out.iter().all(|(_, e)| e.level != EmitLevel::Warn && e.msg == "snapshot"),
            "a paused thread in the subtree exempts it from the stall rule"
        );
    }

    #[test]
    fn all_idle_and_none_paused_warns_stalled_all_idle() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 200, 0.0, 0, 0, |_| {
            let idle = ThreadInput { idle: true, ..busy_thread(1, &[1], 0) };
            (vec![idle], vec![span(1, &[1], 0)])
        });
        let warn = first(&out, "stalled (all idle)", EmitLevel::Warn).expect("an all-idle subtree warns");
        assert_eq!(warn.fields["quiet_ms"], json!(120_000));
    }

    /// A resident span whose thread waits for work (a service between its jobs) is at rest: no all-idle warning, however
    /// long it waits.
    #[test]
    fn a_resident_span_whose_threads_all_wait_is_not_stalled() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 1_000_000 / TICK, 0.0, 0, 0, |_| {
            let idle = ThreadInput { idle: true, ..busy_thread(1, &[1], 0) };
            (vec![idle], vec![SpanInput { resident: true, ..span(1, &[1], 0) }])
        });
        assert!(out.iter().all(|(_, e)| e.level != EmitLevel::Warn), "a resident span at rest is not a stall");
    }

    /// The work under a resident span is still judged: a round in a lane's service whose threads all wait warns, as the
    /// round's own span.
    #[test]
    fn the_work_under_a_resident_span_is_still_judged() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 200, 0.0, 0, 0, |_| {
            let idle = ThreadInput { idle: true, ..busy_thread(1, &[1, 2], 0) };
            let service = SpanInput { resident: true, ..span(1, &[1], 0) };
            let round = SpanInput { parent_sid: Some(1), ..span(2, &[1], 0) };
            (vec![idle], vec![service, round])
        });
        let warns: Vec<Emit> = out.into_iter().filter(|(_, e)| e.msg == "stalled (all idle)").map(|(_, e)| e).collect();
        assert_eq!(warns.len(), 1, "{warns:?}");
        assert_eq!(warns[0].fields["sid"], json!(2), "the round warns, its service does not");
    }

    /// A resident span is entered for its service's life: an app with only its services waiting snapshots on the idle
    /// cadence, not the busy one, even when the service is a lane's.
    #[test]
    fn resident_spans_alone_snapshot_on_the_idle_cadence() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 1_300_000 / TICK, 0.0, 0, 0, |_| {
            let idle = ThreadInput { idle: true, ..busy_thread(1, &[1], 0) };
            let service = SpanInput { resident: true, lane: Some("lane-1".into()), ..span(1, &[1], 0) };
            (vec![idle], vec![service])
        });
        let snaps: Vec<(u64, Emit)> = out.into_iter().filter(|(_, e)| e.msg == "snapshot").collect();
        let times: Vec<u64> = snaps.iter().map(|(t, _)| *t).collect();
        assert_eq!(times, vec![1_000, 601_000, 1_201_000]);
        assert!(snaps.iter().all(|(_, e)| e.fields["cadence"] == json!("alive")));
        assert_eq!(snaps[0].1.fields["spans"][0]["resident"], json!(true), "the snapshot marks the span resident");
    }

    #[test]
    fn a_stall_with_no_cpu_and_no_io_is_stalled() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 200, 0.0, 0, 0, |_| (vec![busy_thread(1, &[1], 0)], vec![span(1, &[1], 0)]));
        assert_eq!(of(&out, "stalled", EmitLevel::Warn), vec![120_000]);
    }

    #[test]
    fn io_moving_is_blocked_in_io_not_a_stall() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 200, 0.0, 10_000_000, 0, |_| (vec![busy_thread(1, &[1], 0)], vec![span(1, &[1], 0)]));
        assert!(!out.iter().any(|(_, e)| e.msg == "stalled" && e.level == EmitLevel::Warn));
        assert_eq!(of(&out, "blocked in I/O, progressing", EmitLevel::Info), vec![120_000]);
    }

    #[test]
    fn busy_work_with_a_flat_loop_is_busy_quiet_then_a_warning() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 1_800_000 / TICK + 2, 1.0, 0, 0, |_| {
            (vec![busy_thread(1, &[1], 0)], vec![span(1, &[1], 0)])
        });
        assert_eq!(of(&out, "busy-quiet", EmitLevel::Info).first(), Some(&120_000));
        assert_eq!(of(&out, "busy-quiet", EmitLevel::Warn), vec![1_800_000], "promoted after 30 min");
    }

    #[test]
    fn only_sql_steps_moving_is_busy_in_sql() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 3_600_000 / TICK, 1.0, 0, 0, |at| {
            let statement = ThreadInput { in_sql: true, sql_ticks: at / TICK, ..busy_thread(1, &[1], 0) };
            (vec![statement], vec![span(1, &[1], 0)])
        });
        assert_eq!(
            of(&out, "busy-quiet", EmitLevel::Info),
            vec![120_000, 420_000],
            "before the SQL threshold: busy-quiet, repeated every five minutes"
        );
        assert_eq!(
            of(&out, "busy-in-sql", EmitLevel::Info).first(),
            Some(&600_000),
            "info after 10 min flat, then repeated every five minutes"
        );
        assert_eq!(of(&out, "busy-in-sql", EmitLevel::Warn), vec![3_600_000], "warn after 60 min flat");
    }

    #[test]
    fn a_span_re_entered_each_second_never_stalls() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 300, 0.0, 0, 0, |at| (vec![busy_thread(1, &[1], 0)], vec![span(1, &[1], at - 500)]));
        assert!(out.iter().all(|(_, e)| e.level != EmitLevel::Warn), "movement every second keeps it quiet");
    }

    #[test]
    fn a_straggler_warns_while_its_siblings_move() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 1_000, 0.0, 0, 0, |at| {
            let mover = busy_thread(1, &[1], at / TICK);
            let stuck = busy_thread(2, &[1], 0);
            (vec![mover, stuck], vec![span(1, &[1, 2], at)])
        });
        let warns: Vec<&(u64, Emit)> = out.iter().filter(|(_, e)| e.msg == "straggler").collect();
        assert!(!warns.is_empty(), "one hung thread among moving ones warns");
        assert!(warns.iter().all(|(_, e)| e.fields["thread"]["serial"] == json!(2)));
        assert!(warns.iter().all(|(t, _)| *t >= 900_000), "not before the straggler threshold");
        assert!(!out.iter().any(|(_, e)| e.msg == "stalled" && e.level == EmitLevel::Warn));
    }

    #[test]
    fn a_suspend_writes_an_overshoot_and_restarts_the_quiet_time() {
        let mut d = Driver::new();
        let warm = run_for(&mut d, 5, 0.0, 0, 0, |_| (vec![busy_thread(1, &[1], 0)], vec![span(1, &[1], 0)]));
        assert!(of(&warm, "stalled", EmitLevel::Warn).is_empty(), "five seconds is under the stall threshold");
        let jump = d.advance(30_000, 0.0, 0, 0, &[busy_thread(1, &[1], 0)], &[span(1, &[1], 0)]);
        let overshoot = first(&jump, "watchdog.overshoot", EmitLevel::Info).expect("a 30 s tick overshoots");
        assert_eq!(overshoot.fields["dt_ms"], json!(30_000));
        assert_eq!(overshoot.fields["cause"], json!("suspend"), "30 s with no CPU is a suspend");
        assert_eq!(jump.len(), 1, "the overshoot tick writes nothing else");
        let after = run_for(&mut d, 120, 0.0, 0, 0, |_| (vec![busy_thread(1, &[1], 0)], vec![span(1, &[1], 0)]));
        assert_eq!(of(&after, "stalled", EmitLevel::Warn), vec![155_000], "quiet counts from the restart at 35 s");
    }

    /// A short starve (a late tick with the process busy) is reported with its cause and the last tick's own cost, and
    /// resets nothing: a thread's time since it last moved keeps counting from before the starve, and the CPU of the late
    /// tick is spread over its real interval.
    #[test]
    fn a_short_starve_is_reported_and_resets_nothing() {
        let mut d = Driver::new();
        let lane = |at: u64| SpanInput { lane: Some("lane-1".into()), ..span(1, &[1], at) };
        let warm = run_for(&mut d, 10, 1.0, 0, 0, |at| (vec![busy_thread(1, &[1], 3)], vec![lane(at)]));
        assert!(of(&warm, "stalled", EmitLevel::Warn).is_empty(), "a moving lane is not stalled");
        d.tick_cost_ms = 1_800;
        let late = d.advance(2_500, 1.0, 0, 0, &[busy_thread(1, &[1], 3)], &[lane(12_500)]);
        let overshoot = first(&late, "watchdog.overshoot", EmitLevel::Info).expect("a 2.5 s tick overshoots");
        assert_eq!(overshoot.fields["cause"], json!("starve"));
        assert_eq!(overshoot.fields["last_tick_ms"], json!(1_800), "the slow tick's own time is recorded");
        assert_eq!(overshoot.fields["cpu_cores"], json!(1.0), "the CPU is over the real 2.5 s");
        d.tick_cost_ms = 0;
        let out = run_for(&mut d, 30, 1.0, 0, 0, |at| (vec![busy_thread(1, &[1], 3)], vec![lane(at)]));
        let snap = last_snapshot(&out).expect("the busy lane snapshots");
        // The thread last moved at 1 s; the snapshot is at 31.5 s. A reset at the starve (12.5 s) would say 19 s.
        let moved = snap.fields["threads"][0]["moved_ago_ms"].as_u64().unwrap_or(0);
        assert_eq!(moved, 30_500, "the thread's quiet time was not reset by the starve");
        assert_eq!(snap.fields["tick_ms"], json!(1_800), "the slow tick is the interval's longest");
    }

    #[test]
    fn a_stall_is_written_at_most_every_five_minutes() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 1_320_000 / TICK, 0.0, 0, 0, |_| {
            let idle = ThreadInput { idle: true, ..busy_thread(1, &[1], 0) };
            (vec![idle], vec![span(1, &[1], 0)])
        });
        assert_eq!(
            of(&out, "stalled (all idle)", EmitLevel::Warn),
            vec![120_000, 420_000, 720_000, 1_020_000, 1_320_000]
        );
    }

    #[test]
    fn a_busy_lane_snapshots_every_thirty_seconds() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 200, 0.0, 0, 0, |at| {
            let lane = SpanInput { lane: Some("lane-1".into()), ..span(1, &[1], at) };
            (vec![busy_thread(1, &[1], at / TICK)], vec![lane])
        });
        let times: Vec<u64> = out.iter().filter(|(_, e)| e.msg == "snapshot").map(|(t, _)| *t).collect();
        assert_eq!(times.first(), Some(&1_000));
        assert!(times.windows(2).all(|w| w[1] - w[0] == 30_000), "{times:?}");
    }

    #[test]
    fn an_idle_process_with_nothing_entered_snapshots_every_ten_minutes() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 1_300_000 / TICK, 0.0, 0, 0, |_| (Vec::new(), Vec::new()));
        let snaps: Vec<(u64, Emit)> = out.into_iter().filter(|(_, e)| e.msg == "snapshot").collect();
        let times: Vec<u64> = snaps.iter().map(|(t, _)| *t).collect();
        assert_eq!(times, vec![1_000, 601_000, 1_201_000]);
        assert!(snaps.iter().all(|(_, e)| e.fields["cadence"] == json!("alive")));
    }

    #[test]
    fn a_stuck_span_snapshots_every_five_minutes() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 1_100_000 / TICK, 0.0, 0, 0, |_| {
            (vec![busy_thread(1, &[1], 0)], vec![SpanInput { lane: None, ..span(1, &[1], 0) }])
        });
        let snaps: Vec<(u64, Emit)> = out.into_iter().filter(|(_, e)| e.msg == "snapshot").collect();
        let times: Vec<u64> = snaps.iter().map(|(t, _)| *t).collect();
        assert_eq!(times, vec![120_000, 420_000, 720_000, 1_020_000]);
        assert!(snaps.iter().all(|(_, e)| e.fields["cadence"] == json!("stuck")));
    }

    #[test]
    fn the_snapshot_carries_the_process_threads_spans_and_gauges() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 3, 1.0, 0, 0, |at| {
            let mover = busy_thread(1, &[1], at / TICK);
            (vec![mover], vec![SpanInput { lane: Some("lane-1".into()), ..span(1, &[1], at) }])
        });
        let snap = first(&out, "snapshot", EmitLevel::Info).expect("a snapshot on the first tick");
        assert_eq!(snap.fields["gauges"]["test.gauge"], json!(7));
        assert_eq!(snap.fields["write_lock"], json!("holder"));
        assert_eq!(snap.fields["spans"][0]["name"], json!("pass.1"));
        assert_eq!(snap.fields["spans"][0]["thread_count"], json!(1));
        assert_eq!(snap.fields["threads"][0]["serial"], json!(1), "the thread is listed once, at the top");
        assert!(snap.fields["spans"][0].get("threads").is_none(), "a span has no thread list of its own");
    }

    /// Schema 2 leaves the defaults out: a thread that is not waiting has no `wait`, no `parked_for_ms`, no `note`; a span
    /// that is not paused or lingering says nothing about it.
    #[test]
    fn the_snapshot_leaves_out_false_null_and_zero() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 2, 0.0, 0, 0, |at| {
            (
                vec![busy_thread(1, &[1], at / TICK)],
                vec![SpanInput { lane: Some("lane-1".into()), ..span(1, &[1], at) }],
            )
        });
        let snap = first(&out, "snapshot", EmitLevel::Info).expect("a snapshot");
        let thread = &snap.fields["threads"][0];
        for key in ["wait", "parked_for_ms", "note", "in_sql_age_ms", "reason", "steps"] {
            assert!(thread.get(key).is_none(), "{key} is a default: {thread}");
        }
        let row = &snap.fields["spans"][0];
        for key in ["paused", "parked", "unattributed", "lingering", "total", "failed", "tallies"] {
            assert!(row.get(key).is_none(), "{key} is a default: {row}");
        }
        assert!(snap.fields.get("top_threads").is_none(), "no thread used CPU");
    }

    /// The snapshot's figures are over the real interval since the last one: `dt_ms`, the cores and a tally's delta.
    #[test]
    fn the_snapshot_gives_interval_deltas_over_the_real_dt() {
        let mut d = Driver::new();
        let tallies = |n: u64| {
            vec![TallyInput {
                name: "scan.list".into(),
                kind: "step",
                count: n,
                items: n * 10,
                total_ms: pg_model::num::size(n),
            }]
        };
        let lane =
            |at: u64, n: u64| SpanInput { lane: Some("lane-1".into()), tallies: tallies(n), ..span(1, &[1], at) };
        let out =
            run_for(&mut d, 31, 0.5, 0, 0, |at| (vec![busy_thread(1, &[1], at / TICK)], vec![lane(at, at / TICK)]));
        let snaps: Vec<Emit> = out.iter().filter(|(_, e)| e.msg == "snapshot").map(|(_, e)| e.clone()).collect();
        assert_eq!(snaps.len(), 2, "at 1 s and at 31 s");
        let second = &snaps[1];
        assert_eq!(second.fields["dt_ms"], json!(30_000));
        assert_eq!(second.fields["process"]["cpu_cores"], json!(0.5));
        let delta = &second.fields["spans"][0]["tallies"]["scan.list"];
        assert_eq!(delta["count"], json!(30), "30 occurrences since the last snapshot: {delta}");
        assert_eq!(delta["items"], json!(300));
        assert_eq!(delta["kind"], json!("step"));
    }

    /// F2: a thread active in a span with no exclusive step open adds its ticks to the span's and its own unaccounted time;
    /// with a step open, the tick's wall and CPU go to that step.
    #[test]
    fn unaccounted_time_and_the_steps_are_accounted_per_tick() {
        let mut d = Driver::new();
        let lane = |at: u64| SpanInput { lane: Some("lane-1".into()), ..span(1, &[1], at) };
        let out = run_for(&mut d, 31, 1.0, 0, 0, |at| {
            let mut t = busy_thread(1, &[1], at / TICK);
            t.cpu_ms = Some(pg_model::num::size(at) / 2.0);
            // An exclusive step for the first half of the interval, none after.
            if at <= 16_000 {
                t.steps = vec![open_step("scan.list", 1_000)];
            }
            (vec![t], vec![lane(at)])
        });
        let snap = last_snapshot(&out).expect("a snapshot at 31 s");
        let row = &snap.fields["spans"][0];
        assert_eq!(row["active_ms"], json!(30_000), "active the whole interval");
        assert_eq!(row["unaccounted_ms"], json!(15_000), "no exclusive step for the last 15 ticks");
        assert_eq!(row["steps"]["scan.list"]["wall_ms"], json!(15_000));
        assert_eq!(row["steps"]["scan.list"]["cpu_ms"], json!(7_500.0), "half a core for 15 s");
        assert_eq!(snap.fields["threads"][0]["unaccounted_ms"], json!(15_000));
        assert_eq!(snap.fields["threads"][0]["cpu_ms"], json!(15_000.0));
    }

    #[test]
    fn a_thread_outside_any_span_is_named_in_the_cpu_outside_every_span() {
        let mut d = Driver::new();
        d.os = vec![OsThreadInput { tid: 109, cpu_ms: 0.0 }, OsThreadInput { tid: 555, cpu_ms: 0.0 }];
        let mut out = Vec::new();
        for i in 1..=40u64 {
            d.os = vec![
                OsThreadInput { tid: 109, cpu_ms: pg_model::num::size(i * 500) },
                OsThreadInput { tid: 555, cpu_ms: pg_model::num::size(i * 100) },
            ];
            let thread = busy_thread(9, &[], 0);
            out.extend(d.tick(1.0, 0, 0, &[thread], &[]));
        }
        let snap = last_snapshot(&out).expect("a busy process snapshots");
        assert_eq!(snap.fields["cadence"], json!("busy"));
        assert_eq!(snap.fields["top_threads"][0]["tid"], json!(109), "the busiest first");
        assert_eq!(snap.fields["top_threads"][0]["name"], json!("lane-1-worker-9"), "its pulse's name");
        assert_eq!(snap.fields["top_threads"][1]["name"], json!("tid 555"), "a thread with no name says its id");
        assert_eq!(snap.fields["unspanned_cpu_ms"]["lane-1-worker-9"], json!(15_000.0));
        assert!(
            snap.fields["top_threads"].as_array().is_some_and(|t| t.iter().all(|t| t["cpu_ms"].as_f64() > Some(0.0)))
        );
    }

    #[test]
    fn a_parked_thread_that_has_not_moved_for_twenty_minutes_never_warns() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 1_200, 0.0, 0, 0, |_| {
            let parked = ThreadInput { parked: true, ..busy_thread(1, &[1], 0) };
            (vec![parked], vec![span(1, &[1], 0)])
        });
        assert!(out.iter().all(|(_, e)| e.level != EmitLevel::Warn), "a parked wait is exempt from every warning");
        assert!(first(&out, "straggler", EmitLevel::Warn).is_none(), "no straggler for a parked thread");
    }

    #[test]
    fn a_parked_thread_is_in_the_snapshot_with_its_parked_time_growing() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 100, 0.0, 0, 0, |_| {
            let parked = ThreadInput { parked: true, wait_reason: Some("hold"), ..busy_thread(1, &[1], 0) };
            let lane = SpanInput { lane: Some("lane-1".into()), ..span(1, &[1], 0) };
            (vec![parked], vec![lane])
        });
        let snaps: Vec<&Emit> = out.iter().filter(|(_, e)| e.msg == "snapshot").map(|(_, e)| e).collect();
        assert!(snaps.len() >= 3, "a busy lane snapshots every 30 s: {}", snaps.len());
        assert!(snaps.iter().all(|e| e.fields["parked"] == json!(1)), "the parked count is in each snapshot");
        let ages: Vec<u64> = snaps.iter().filter_map(|e| e.fields["threads"][0]["parked_for_ms"].as_u64()).collect();
        assert_eq!(ages.len(), snaps.len() - 1, "each snapshot after the first lists the parked time");
        assert!(ages.windows(2).all(|w| w[0] < w[1]), "the parked time grows: {ages:?}");
        let last = snaps.last().map(|e| e.fields["threads"][0].clone()).unwrap_or_default();
        assert_eq!((last["wait"].clone(), last["reason"].clone()), (json!("parked"), json!("hold")));
    }

    #[test]
    fn a_thread_that_stops_being_parked_is_no_longer_exempt() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 2_200, 0.0, 0, 0, |at| {
            let parked = at <= 1_200_000;
            let t = ThreadInput { parked, ..busy_thread(1, &[1], 0) };
            (vec![t], vec![span(1, &[1], 0)])
        });
        assert!(of(&out, "straggler", EmitLevel::Warn).iter().all(|t| *t >= 2_100_000), "no straggler while parked");
        assert_eq!(
            of(&out, "straggler", EmitLevel::Warn).first(),
            Some(&2_100_000),
            "judged from the tick it stopped being parked: 15 minutes of no movement after it"
        );
        assert_eq!(
            of(&out, "stalled", EmitLevel::Warn).first(),
            Some(&1_201_000),
            "the span's exemption ends with the parked thread"
        );
        let last = last_snapshot(&out);
        assert_eq!(last.map(|e| e.fields.get("parked").cloned()), Some(None), "no longer parked in the snapshot");
    }

    #[test]
    fn a_snapshot_of_four_thousand_threads_stays_bounded() {
        const THREADS: u64 = 4_096;
        let mut d = Driver::new();
        let threads: Vec<ThreadInput> = (1..=THREADS)
            .map(|serial| ThreadInput { parked: serial % 2 == 0, ..busy_thread(serial, &[1], 0) })
            .collect();
        let everyone: Vec<u64> = (1..=THREADS).collect();
        let spans = vec![
            SpanInput { lane: Some("lane-1".into()), ..span(1, &everyone, 0) },
            span(2, &everyone[..100], 0),
            span(3, &everyone[..10], 0),
            span(4, &everyone[..3], 0),
        ];
        let out = d.tick(0.0, 0, 0, &threads, &spans);
        let snap = first(&out, "snapshot", EmitLevel::Info).expect("a snapshot on the first tick");
        assert_eq!(snap.fields["parked"], json!(THREADS / 2));
        assert_eq!(snap.fields["threads"].as_array().map(Vec::len), Some(SNAPSHOT_THREADS));
        assert_eq!(snap.fields["threads_more"], json!(THREADS - 64));
        assert_eq!(snap.fields["spans"][0]["thread_count"], json!(THREADS), "the count is the whole subtree");
        let bytes = serde_json::to_vec(&snap.fields).map_or(0, |b| b.len());
        assert!(bytes < 64 * usize::KIB, "a snapshot of 4096 threads is {bytes} bytes");
    }

    #[test]
    fn a_busy_process_with_no_span_entered_snapshots_on_the_busy_cadence_from_its_first_busy_tick() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 100, 1.0, 0, 0, |_| (vec![busy_thread(9, &[], 0)], Vec::new()));
        let busy: Vec<u64> = out
            .iter()
            .filter(|(_, e)| e.msg == "snapshot" && e.fields["cadence"] == json!("busy"))
            .map(|(t, _)| *t)
            .collect();
        assert_eq!(busy, vec![31_000, 61_000, 91_000], "every 30 s while the process is busy");
        let mut idle_first = Driver::new();
        let mut out = run_for(&mut idle_first, 700, 0.0, 0, 0, |_| (Vec::new(), Vec::new()));
        out.extend(run_for(&mut idle_first, 1, 1.0, 0, 0, |_| (Vec::new(), Vec::new())));
        assert_eq!(
            out.last().map(|(t, e)| (*t, e.fields["cadence"].clone())),
            Some((701_000, json!("busy"))),
            "one busy tick after a long idle spell snapshots at once"
        );
    }

    /// F17: the thread named `main` that has ticked, then stops for over five seconds while the process is busy, is
    /// reported; a `main` that never ticks is not.
    #[test]
    fn the_main_thread_that_stops_ticking_while_the_process_is_busy_is_reported() {
        let main = |progress: u64| ThreadInput { name: Some("main".into()), ..busy_thread(1, &[], progress) };
        let mut d = Driver::new();
        let mut out = run_for(&mut d, 5, 1.0, 0, 0, |at| (vec![main(at / TICK)], Vec::new()));
        out.extend(run_for(&mut d, 8, 1.0, 0, 0, |_| (vec![main(5)], Vec::new())));
        let warns = of(&out, "main thread not ticking", EmitLevel::Warn);
        assert_eq!(warns, vec![10_000], "five seconds after its last tick, once");
        let mut never = Driver::new();
        let out = run_for(&mut never, 20, 1.0, 0, 0, |_| (vec![main(0)], Vec::new()));
        assert!(
            of(&out, "main thread not ticking", EmitLevel::Warn).is_empty(),
            "a main that never ticks is not judged"
        );
        let mut quiet = Driver::new();
        let mut out = run_for(&mut quiet, 5, 0.0, 0, 0, |at| (vec![main(at / TICK)], Vec::new()));
        out.extend(run_for(&mut quiet, 20, 0.0, 0, 0, |_| (vec![main(5)], Vec::new())));
        assert!(of(&out, "main thread not ticking", EmitLevel::Warn).is_empty(), "an idle process is not judged");
    }

    /// F15: a step open for a minute asks for one sampling of its thread, and not again within ten minutes; a busy-quiet
    /// verdict asks for the active threads of its span.
    #[test]
    fn a_long_open_step_and_a_busy_quiet_span_ask_for_samples_at_most_every_ten_minutes() {
        let mut d = Driver::new();
        let mut asked: Vec<(u64, SampleRequest)> = Vec::new();
        let mut emitted = Vec::new();
        for _ in 0..700 {
            let at = d.next();
            let mut t = busy_thread(1, &[1], at / TICK);
            t.steps = vec![open_step("scan.relist", 1_000)];
            let lane = SpanInput { lane: Some("lane-1".into()), ..span(1, &[1], at) };
            emitted.extend(d.tick(0.0, 0, 0, &[t], &[lane]));
            asked.extend(d.state.take_samples().into_iter().map(|s| (at, s)));
        }
        assert!(of(&emitted, "stalled", EmitLevel::Warn).is_empty(), "a moving lane is not stalled");
        let times: Vec<u64> = asked.iter().map(|(t, _)| *t).collect();
        assert_eq!(times, vec![61_000, 661_000], "at a minute open, then once per ten minutes");
        assert!(asked[0].1.reason.contains("scan.relist"), "{:?}", asked[0].1);
        assert_eq!(asked[0].1.tid, 101);

        let mut q = Driver::new();
        let out = run_for(&mut q, 121, 1.0, 0, 0, |_| (vec![busy_thread(1, &[1], 0)], vec![span(1, &[1], 0)]));
        assert_eq!(of(&out, "busy-quiet", EmitLevel::Info), vec![120_000]);
        let again = q.state.take_samples();
        assert!(again.is_empty(), "the thread sampled at the verdict a tick ago is not asked for again");
        let mut q2 = Driver::new();
        let warm = run_for(&mut q2, 119, 1.0, 0, 0, |_| (vec![busy_thread(1, &[1], 0)], vec![span(1, &[1], 0)]));
        assert!(of(&warm, "stalled", EmitLevel::Warn).is_empty(), "119 seconds is under the stall threshold");
        let verdict = q2.tick(1.0, 0, 0, &[busy_thread(1, &[1], 0)], &[span(1, &[1], 0)]);
        assert_eq!(
            of(&verdict, "busy-quiet", EmitLevel::Info),
            vec![120_000],
            "the verdict at 120 s, as in the run above"
        );
        let samples = q2.state.take_samples();
        assert_eq!(samples.len(), 1, "the busy-quiet verdict samples its active thread");
        assert!(samples[0].reason.starts_with("busy-quiet"), "{samples:?}");
    }

    #[test]
    fn default_config_is_the_plans() {
        let c = Config::default();
        assert_eq!((c.stall_ms, c.snapshot_busy_ms, c.snapshot_alive_ms), (120_000, 30_000, 600_000));
        assert_eq!((c.snapshot_stuck_ms, c.straggler_ms, c.repeat_ms), (300_000, 900_000, 300_000));
        assert_eq!((c.overshoot_factor, c.busy_ticks, c.main_quiet_ms), (2, 1, 5_000));
        assert_eq!((c.sample_step_ms, c.sample_every_ms), (60_000, 600_000));
    }
}
