//! The watchdog's classifier: one tick takes the readings the watchdog thread collected (the clock, the process counters,
//! every thread's movement and waits, every entered span with its subtree, the gauges, the write-lock holder) and returns
//! the records to write: a stall verdict, a straggler, an overshoot note, a snapshot.
//!
//! It is pure. No clock is read, no thread is started, no file or platform call is made: the caller passes everything in
//! as plain data, so the tests drive it with synthetic input. The rules are the plan's "Stall diagnosis, always on":
//! a span is stalled when nothing moved in its subtree for the stall threshold, and the verdict then says why (every
//! thread idle, no CPU and no I/O, blocked in I/O, busy, busy in SQL). It does not read the run file (that is `read`),
//! does not format the summary (that is `summary`), and writes nothing itself: the caller turns each [`Emit`] into a
//! record.

use std::collections::BTreeMap;

use pg_span::Totals;
use serde_json::{Map, Value, json};

/// The target of every record this module emits.
const TARGET: &str = "pg_log::watchdog";

/// Threads a span's warning or snapshot lists (the least recently moved first).
const LISTED_THREADS: usize = 8;

/// Threads the snapshot lists by CPU delta across the whole process.
const TOP_THREADS: usize = 8;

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
    /// CPU, in cores over a tick, at or above which the process is busy.
    pub busy_fraction: f64,
    /// Consecutive busy ticks before the process counts as busy (`busy` in the snapshot).
    pub busy_ticks: u32,
    /// CPU, in cores over a tick, below which the process's CPU is about zero.
    pub quiet_fraction: f64,
    /// I/O bytes in a tick at or below which the I/O is quiet.
    pub io_quiet_bytes: u64,
    /// Page faults in a tick at or below which the faults are flat.
    pub fault_quiet: u64,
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
            busy_fraction: 0.5,
            busy_ticks: 2,
            quiet_fraction: 0.05,
            io_quiet_bytes: 64 * 1024,
            fault_quiet: 16,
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
    /// Cumulative page faults of the process.
    pub page_faults: u64,
    /// The working set, in bytes, now.
    pub working_set: u64,
    /// The private bytes (committed, not shared), in bytes, now.
    pub private_bytes: u64,
}

/// One thread at one tick, as the layer reads its pulse and the OS.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadInput {
    /// The pulse's serial: unique per thread in the process (a thread id the OS reuses is still a different thread).
    pub serial: u64,
    /// The OS thread id (0 where the platform has none).
    pub tid: u64,
    /// The thread's name, if it has one (`lane-2-scan`).
    pub name: Option<String>,
    /// The thread is inside an idle wait (waiting for work or a message).
    pub idle: bool,
    /// The thread is inside a user pause (the checkpoint wait).
    pub paused: bool,
    /// The thread is parked by design (a wait under a hold, a removal on an offline volume). A parked thread is exempt
    /// from the straggler rule and from the stall verdict, and the snapshot reports how long it has been parked.
    pub parked: bool,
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
    /// The ids of the spans the thread is inside, innermost last.
    pub frames: Vec<u64>,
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
    /// Items the span has processed so far (its own counter).
    pub items: u64,
    /// The tallies the span owns, by name, with their totals now.
    pub tallies: Vec<(String, Totals)>,
    /// A thread that adopted a context the span never entered is credited here (the coverage tests assert none).
    pub unattributed: bool,
    /// The span is alive but has not been entered for the lingering threshold (a stored clone keeps it open).
    pub lingering: bool,
    /// Every thread attached to the span (adopted) is idle.
    pub attached_threads_idle_all: bool,
}

/// The classifier's memory between ticks. Create one with [`State::new`] and pass the same one to every [`step`].
#[derive(Debug, Default)]
pub struct State {
    /// The process's counters at the previous tick; `None` before the first tick and after an overshoot.
    prev: Option<Reading>,
    /// Consecutive ticks over the busy threshold.
    busy_ticks: u32,
    /// The instant of the last overshoot: quiet time is counted from here, not from before the suspend.
    reset_at: u64,
    /// Whether a lane span was entered at the previous tick (a lane that just ended keeps its snapshot cadence one tick).
    lane_entered: bool,
    /// When the last snapshot was written (ms, monotonic).
    last_snapshot: Option<u64>,
    /// Each thread's last counters, by serial.
    threads: BTreeMap<u64, ThreadMemo>,
    /// Each entered span's last snapshot counters, by sid (for the rates).
    spans: BTreeMap<u64, SpanMemo>,
    /// When each verdict was last written for a span or thread, by (id, verdict, is warning): the repeat limit.
    repeats: BTreeMap<(u64, Rule, bool), u64>,
}

impl State {
    /// A classifier with no history: its first tick only reads the counters.
    pub fn new() -> State {
        State::default()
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

/// The process's counters at a tick, kept for the next tick's deltas.
#[derive(Debug, Clone, Copy)]
struct Reading {
    mono_ms: u64,
    cpu_ms: f64,
    io_bytes: u64,
    page_faults: u64,
}

/// What the classifier keeps of a thread between ticks.
#[derive(Debug, Clone, Copy)]
struct ThreadMemo {
    cpu_ms: Option<f64>,
    progress: u64,
    sql: u64,
    moved_at: u64,
    active_since: u64,
    /// When the thread was first seen parked in its current parked spell (ms, monotonic); `None` when it is not parked.
    parked_since: Option<u64>,
}

/// What the classifier keeps of a span between snapshots (for the rates).
#[derive(Debug, Clone, Copy)]
struct SpanMemo {
    items: u64,
    at: u64,
    peak: f64,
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
    process: ProcessInput,
    /// The process's CPU over the tick, in cores.
    cores: f64,
    /// The process's I/O bytes over the tick.
    io: u64,
    /// The process's page faults over the tick.
    faults: u64,
    write_lock: Option<&'a str>,
    gauges: &'a [(&'static str, u64)],
    ticks: BTreeMap<u64, ThreadTick>,
    by_serial: BTreeMap<u64, &'a ThreadInput>,
    by_sid: BTreeMap<u64, &'a SpanInput>,
}

impl<'a> Tick<'a> {
    /// The thread's CPU over the tick, in milliseconds (0 when unknown).
    fn cpu_delta(&self, serial: u64) -> f64 {
        self.ticks.get(&serial).map_or(0.0, |k| k.cpu_delta)
    }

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

    /// The name of the innermost span the thread is inside, if the layer named it.
    fn innermost(&self, t: &ThreadInput) -> Option<String> {
        t.frames.last().and_then(|sid| self.by_sid.get(sid)).map(|s| s.name.clone())
    }

    /// One thread as the records show it.
    fn thread(&self, t: &ThreadInput) -> Value {
        let tick = self.ticks.get(&t.serial);
        json!({
            "tid": t.tid,
            "serial": t.serial,
            "name": t.name,
            "idle": t.idle,
            "paused": t.paused,
            "parked": t.parked,
            "in_sql": t.in_sql,
            "in_sql_age_ms": t.in_sql_since.map(|since| self.now.mono_ms.saturating_sub(since)),
            "note": t.note,
            "innermost": self.innermost(t),
            "loop_progress": t.loop_progress,
            "cpu_delta_ms": self.cpu_delta(t.serial),
            "moved_ago_ms": tick.map(|k| self.now.mono_ms.saturating_sub(k.moved_at)),
            "parked_for_ms": self.parked_for(t.serial),
        })
    }

    /// A stall verdict for a span: the span, its quiet time, the process's deltas and the least recently moved threads.
    fn stall(&self, rule: Rule, level: EmitLevel, span: &SpanInput, quiet: u64, subtree: &[&ThreadInput]) -> Emit {
        let threads: Vec<Value> =
            self.ranked(subtree).into_iter().take(LISTED_THREADS).map(|t| self.thread(t)).collect();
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
                "process": { "cpu_cores": self.cores, "io_bytes": self.io, "page_faults": self.faults },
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
                "thread": self.thread(t),
                "write_lock": self.write_lock,
            }),
        )
    }
}

/// One tick of the watchdog. `now` is the tick's clock; `process` the process's counters; `threads` every live thread's
/// pulse and waits; `spans` every live span of the layer's table (`entered` says whether a thread is inside it, and
/// `threads` lists those threads); `gauges` the gauges read now; `write_lock` the holder of the database's write lock
/// by name, if the layer resolved one. Returns the records to write, in order.
///
/// The first tick after a new [`State`] (and the tick after an overshoot) only reads the counters: the stall rules need
/// a delta, so nothing is judged on that tick. Spans and threads are judged as their subtrees, so the caller passes the
/// layer's propagated `last_moved_ms`, not a span's own movement.
#[expect(
    clippy::too_many_arguments,
    reason = "one tick's readings are passed as they are; a bundle would only be unpacked again at the one call site"
)]
pub fn step(
    state: &mut State,
    cfg: &Config,
    now: Now,
    process: ProcessInput,
    threads: &[ThreadInput],
    spans: &[SpanInput],
    gauges: &[(&'static str, u64)],
    write_lock: Option<&str>,
) -> Vec<Emit> {
    let mut out = Vec::new();
    // A repeat is limited for `repeat_ms` only, so entries older than that are dropped here (this also bounds the map).
    state.repeats.retain(|_, at| now.mono_ms.saturating_sub(*at) < cfg.repeat_ms);
    if let Some(prev) = state.prev
        && now.mono_ms.saturating_sub(prev.mono_ms) > cfg.overshoot_factor.saturating_mul(cfg.tick_ms)
    {
        let dt = now.mono_ms.saturating_sub(prev.mono_ms);
        out.push(emit(EmitLevel::Info, "watchdog.overshoot", json!({ "dt_ms": dt })));
        // A suspend (or a starved watchdog) makes every delta and every quiet time meaningless: start again here.
        state.prev = None;
        state.busy_ticks = 0;
        state.reset_at = now.mono_ms;
        state.threads.clear();
        return out;
    }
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
    state.prev = Some(Reading {
        mono_ms: now.mono_ms,
        cpu_ms: process.cpu_ms,
        io_bytes: process.io_bytes,
        page_faults: process.page_faults,
    });
    let cores = d_cpu / pg_model::num::size(dt_ms.max(1));
    if warm && cores >= cfg.busy_fraction {
        state.busy_ticks = state.busy_ticks.saturating_add(1);
    } else {
        state.busy_ticks = 0;
    }
    let busy = state.busy_ticks >= cfg.busy_ticks;
    let ticks = thread_ticks(state, threads, now.mono_ms, warm);
    let view = Tick {
        now,
        process,
        cores,
        io: d_io,
        faults: d_faults,
        write_lock,
        gauges,
        ticks,
        by_serial: threads.iter().map(|t| (t.serial, t)).collect(),
        by_sid: spans.iter().map(|s| (s.sid, s)).collect(),
    };
    let mut judged = Vec::new();
    if warm {
        judge_stalls(state, cfg, spans, &view, &mut judged, &mut out);
        judge_stragglers(state, cfg, threads, &view, &mut judged, &mut out);
    }
    let stuck = !judged.is_empty();
    let lane_now = spans.iter().any(|s| s.entered && s.lane.is_some());
    let lane_active = lane_now || state.lane_entered;
    state.lane_entered = lane_now;
    let entered_any = spans.iter().any(|s| s.entered);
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
        let verdict = verdict_of(&judged, lane_active || busy);
        out.push(snapshot(state, spans, &view, cadence, verdict));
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
            Some(m) if !moved && !t.idle && !t.paused && !t.parked => m.active_since,
            _ => now,
        };
        // A parked spell is timed from its first parked tick, and ends the tick the thread is not parked.
        let parked_since = if t.parked { Some(memo.and_then(|m| m.parked_since).unwrap_or(now)) } else { None };
        next.insert(
            t.serial,
            ThreadMemo {
                cpu_ms: t.cpu_ms,
                progress: t.loop_progress,
                sql: t.sql_ticks,
                moved_at,
                active_since,
                parked_since,
            },
        );
        ticks.insert(t.serial, ThreadTick { cpu_delta, sql_moved, moved_at, active_since, parked_since });
    }
    state.threads = next;
    ticks
}

/// Judges every entered span whose subtree has been quiet for the stall threshold, and emits the verdicts not repeated
/// within the repeat limit. A subtree with a paused or parked thread is exempt: a pause or a hold is not a deadlock.
fn judge_stalls(
    state: &mut State,
    cfg: &Config,
    spans: &[SpanInput],
    view: &Tick,
    judged: &mut Vec<Rule>,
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
        judged.push(rule);
        let level = level_of(rule, quiet, cfg);
        if due(&mut state.repeats, (span.sid, rule, level == EmitLevel::Warn), view.now.mono_ms) {
            out.push(view.stall(rule, level, span, quiet, &subtree));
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
        Rule::AllIdle | Rule::Stalled | Rule::Straggler => EmitLevel::Warn,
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
    judged: &mut Vec<Rule>,
    out: &mut Vec<Emit>,
) {
    for t in threads {
        if t.idle || t.paused || t.parked || t.frames.is_empty() {
            continue;
        }
        let Some(tick) = view.ticks.get(&t.serial) else { continue };
        let age = view.now.mono_ms.saturating_sub(tick.active_since);
        if age < cfg.straggler_ms {
            continue;
        }
        judged.push(Rule::Straggler);
        if due(&mut state.repeats, (t.serial, Rule::Straggler, true), view.now.mono_ms) {
            out.push(view.straggler(t, age));
        }
    }
}

/// Whether a verdict may be written now: not while the same one was written within the repeat limit (the caller has
/// already pruned the entries older than that). The key includes the level, so a promotion is written at once.
fn due(repeats: &mut BTreeMap<(u64, Rule, bool), u64>, key: (u64, Rule, bool), now: u64) -> bool {
    if repeats.contains_key(&key) {
        return false;
    }
    repeats.insert(key, now);
    true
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

/// The snapshot: the process, the busiest threads by CPU delta, the parked threads (their count, and the longest parked
/// first), every entered span (its rates from the previous snapshot, its least recently moved threads), the gauges and
/// the write-lock holder. Each list is bounded (the top threads, the parked threads and a span's threads are at most
/// eight each), so the record does not grow with the process. Rolls the span rates forward.
fn snapshot(
    state: &mut State,
    spans: &[SpanInput],
    view: &Tick,
    cadence: (u64, &'static str),
    verdict: &'static str,
) -> Emit {
    let now = view.now;
    let mut top: Vec<(&ThreadInput, f64)> = view.by_serial.values().map(|t| (*t, view.cpu_delta(t.serial))).collect();
    top.sort_by(|a, b| b.1.total_cmp(&a.1));
    top.truncate(TOP_THREADS);
    let top_threads: Vec<Value> = top.iter().map(|(t, _)| view.thread(t)).collect();

    // The parked threads: how many there are, and the longest parked first (listed up to a span's bound).
    let mut parked: Vec<&ThreadInput> = view.by_serial.values().copied().filter(|t| t.parked).collect();
    parked.sort_by(|a, b| view.parked_for(b.serial).cmp(&view.parked_for(a.serial)).then(a.serial.cmp(&b.serial)));
    let parked_count = parked.len();
    let parked_threads: Vec<Value> = parked.into_iter().take(LISTED_THREADS).map(|t| view.thread(t)).collect();

    let mut rows = Vec::new();
    let mut next = BTreeMap::new();
    for span in spans.iter().filter(|s| s.entered) {
        let subtree = view.members(span);
        let moved = span.last_moved_ms.max(state.reset_at);
        let quiet = now.mono_ms.saturating_sub(moved);
        let (rate, peak) = match state.spans.get(&span.sid).copied() {
            Some(p) if now.mono_ms > p.at => {
                let secs = pg_model::num::size(now.mono_ms - p.at) / 1_000.0;
                let rate = pg_model::num::size(span.items.saturating_sub(p.items)) / secs;
                (rate, (p.peak * 0.95).max(rate))
            }
            Some(p) => (0.0, p.peak),
            None => (0.0, 0.0),
        };
        next.insert(span.sid, SpanMemo { items: span.items, at: now.mono_ms, peak });
        let thread_rows: Vec<Value> =
            view.ranked(&subtree).into_iter().take(LISTED_THREADS).map(|t| view.thread(t)).collect();
        let tallies: Map<String, Value> = span
            .tallies
            .iter()
            .map(|(name, t)| {
                (
                    name.clone(),
                    json!({ "count": t.count, "items": t.items, "total_ms": t.total_ms, "max_ms": t.max_ms }),
                )
            })
            .collect();
        rows.push(json!({
            "sid": span.sid,
            "parent_sid": span.parent_sid,
            "name": span.name,
            "lane": span.lane,
            "pass": span.pass,
            "age_ms": now.mono_ms.saturating_sub(span.first_entered_ms),
            "quiet_ms": quiet,
            "thread_count": subtree.len(),
            "threads": thread_rows,
            "total": span.total,
            "items": span.items,
            "rate_per_s": rate,
            "rate_peak_per_s": peak,
            "tallies": tallies,
            "paused": subtree.iter().any(|t| t.paused),
            "parked": subtree.iter().any(|t| t.parked),
            "unattributed": span.unattributed,
            "lingering": span.lingering,
            "attached_threads_idle": span.attached_threads_idle_all,
        }));
    }
    state.spans = next;
    let gauges: Map<String, Value> = view.gauges.iter().map(|(name, v)| ((*name).to_string(), json!(v))).collect();
    emit(
        EmitLevel::Info,
        "snapshot",
        json!({
            "cadence": cadence.1,
            "interval_ms": cadence.0,
            "verdict": verdict,
            "wall_ms": now.wall_ms,
            "write_lock": view.write_lock,
            "process": {
                "cpu_ms": view.process.cpu_ms,
                "cpu_cores": view.cores,
                "io_delta": view.io,
                "page_faults_delta": view.faults,
                "working_set": view.process.working_set,
                "private_bytes": view.process.private_bytes,
            },
            "top_threads": top_threads,
            "parked": parked_count,
            "parked_threads": parked_threads,
            "spans": rows,
            "gauges": gauges,
        }),
    )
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

    /// Drives [`step`] over synthetic time: the clock moves by `dt`, the process counters by the given amounts.
    struct Driver {
        state: State,
        cfg: Config,
        t: u64,
        cpu_ms: f64,
        io: u64,
        faults: u64,
    }

    impl Driver {
        fn new() -> Driver {
            Driver { state: State::new(), cfg: Config::default(), t: 0, cpu_ms: 0.0, io: 0, faults: 0 }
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
                page_faults: self.faults,
                working_set: 4 << 30,
                private_bytes: 3 << 30,
            };
            step(&mut self.state, &self.cfg, now, process, threads, spans, &[("test.gauge", 7)], Some("holder"))
                .into_iter()
                .map(|e| (self.t, e))
                .collect()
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
        let _ = run_for(&mut d, 5, 0.0, 0, 0, |_| (vec![busy_thread(1, &[1], 0)], vec![span(1, &[1], 0)]));
        let jump = d.advance(30_000, 0.0, 0, 0, &[busy_thread(1, &[1], 0)], &[span(1, &[1], 0)]);
        let overshoot = first(&jump, "watchdog.overshoot", EmitLevel::Info).expect("a 30 s tick overshoots");
        assert_eq!(overshoot.fields["dt_ms"], json!(30_000));
        assert_eq!(jump.len(), 1, "the overshoot tick writes nothing else");
        let after = run_for(&mut d, 120, 0.0, 0, 0, |_| (vec![busy_thread(1, &[1], 0)], vec![span(1, &[1], 0)]));
        assert_eq!(of(&after, "stalled", EmitLevel::Warn), vec![155_000], "quiet counts from the restart at 35 s");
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
        assert_eq!(snap.fields["top_threads"][0]["serial"], json!(1));
    }

    #[test]
    fn a_thread_outside_any_span_still_appears_in_the_snapshot() {
        let mut d = Driver::new();
        // The first snapshot is `alive` (nothing entered); the process is busy from the second tick, so the next is `busy`.
        let out = run_for(&mut d, 40, 1.0, 0, 0, |_| (vec![busy_thread(9, &[], 0)], Vec::new()));
        let snap =
            out.iter().rev().find(|(_, e)| e.msg == "snapshot").map(|(_, e)| e).expect("a busy process snapshots");
        assert_eq!(snap.fields["top_threads"][0]["serial"], json!(9));
        assert_eq!(snap.fields["cadence"], json!("busy"));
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
            let parked = ThreadInput { parked: true, ..busy_thread(1, &[1], 0) };
            let lane = SpanInput { lane: Some("lane-1".into()), ..span(1, &[1], 0) };
            (vec![parked], vec![lane])
        });
        let snaps: Vec<&Emit> = out.iter().filter(|(_, e)| e.msg == "snapshot").map(|(_, e)| e).collect();
        assert!(snaps.len() >= 3, "a busy lane snapshots every 30 s: {}", snaps.len());
        assert!(snaps.iter().all(|e| e.fields["parked"] == json!(1)), "the parked count is in each snapshot");
        let ages: Vec<u64> =
            snaps.iter().filter_map(|e| e.fields["parked_threads"][0]["parked_for_ms"].as_u64()).collect();
        assert_eq!(ages.len(), snaps.len(), "each snapshot lists the parked thread");
        assert!(ages.windows(2).all(|w| w[0] < w[1]), "the parked time grows: {ages:?}");
        assert_eq!(snaps.last().map(|e| e.fields["parked_threads"][0]["serial"].clone()), Some(json!(1)));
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
        let last = out.iter().rev().find(|(_, e)| e.msg == "snapshot").map(|(_, e)| e);
        assert_eq!(last.map(|e| e.fields["parked"].clone()), Some(json!(0)), "no longer parked in the snapshot");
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
        assert_eq!(snap.fields["top_threads"].as_array().map(Vec::len), Some(TOP_THREADS));
        assert_eq!(snap.fields["parked"], json!(THREADS / 2));
        assert_eq!(snap.fields["parked_threads"].as_array().map(Vec::len), Some(LISTED_THREADS));
        assert_eq!(snap.fields["spans"][0]["thread_count"], json!(THREADS), "the count is the whole subtree");
        assert_eq!(snap.fields["spans"][0]["threads"].as_array().map(Vec::len), Some(LISTED_THREADS));
        let bytes = serde_json::to_vec(&snap.fields).map_or(0, |b| b.len());
        assert!(bytes < 64 * 1024, "a snapshot of 4096 threads is {bytes} bytes");
    }

    #[test]
    fn a_busy_process_with_no_span_entered_snapshots_on_the_busy_cadence() {
        let mut d = Driver::new();
        let out = run_for(&mut d, 100, 1.0, 0, 0, |_| (vec![busy_thread(9, &[], 0)], Vec::new()));
        let busy: Vec<u64> = out
            .iter()
            .filter(|(_, e)| e.msg == "snapshot" && e.fields["cadence"] == json!("busy"))
            .map(|(t, _)| *t)
            .collect();
        assert_eq!(busy, vec![31_000, 61_000, 91_000], "every 30 s while the process is busy");
    }

    #[test]
    fn default_config_is_the_plans() {
        let c = Config::default();
        assert_eq!((c.stall_ms, c.snapshot_busy_ms, c.snapshot_alive_ms), (120_000, 30_000, 600_000));
        assert_eq!((c.snapshot_stuck_ms, c.straggler_ms, c.repeat_ms), (300_000, 900_000, 300_000));
        assert_eq!(c.overshoot_factor, 2);
    }
}
