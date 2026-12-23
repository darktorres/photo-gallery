//! The watchdog thread (`pg-watchdog`): one tick a second. Each tick credits the threads' movement, gathers the readings
//! (every pulse with its waits and open steps, every OS thread's CPU, wait reason and context switches, every live span
//! with its live counters and tallies, the process, the gauges, the write-lock holder, the log's own queue figures),
//! hands them to the pure classifier in [`watch`], writes what it returns, and passes the threads it asks to sample to
//! the sampler's thread ([`stacks`]). It also checks the free space on the log's volume, reports a write that has run past
//! five seconds or a write that failed (to the fallback file, since the run file is the thing that is stuck or failing),
//! and applies the attach deadline. The background pass (the retention sweeps and the restart story: the runs that died
//! with spans open) is not on the tick: the attach starts it on its own thread (see [`start_background`]), so a command
//! that exits within a second still gets it done.
//!
//! Each tick times itself, and the next tick hands that time to the classifier (a starve's evidence, and the snapshot's
//! `tick_ms`). Every record made here goes to the writer's queue with a bound ([`submit`]): a queue that stays full
//! sends it to the fallback file, so the watchdog keeps ticking while the writer is stuck. When the fallback file
//! refuses its lines, the tick offers that error to the run file without waiting, once per failure.
//!
//! The clock and the free-space reader are traits, so the tests drive a tick with synthetic readings. The thread never
//! panics by design (its ticks use no indexing and no unwrap), and it never emits through `tracing`: its records are made
//! directly and handed to the install module.
//!
//! The write-lock holders are read from `pg_span::write_lock_holders`, where the catalog sets them: the registry is in the
//! emitting crate, so the catalog does not depend on this subscriber.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pg_model::bytes::ByteUnits;
use pg_platform::live::{self, Liveness};
use pg_platform::process;
use pg_platform::volume::{self, Space};
use pg_span::{Pulse, StepKind};
use serde_json::{Value, json};

use super::file::{self, Swept};
use super::filter;
// `{self}`: the module alone. Without it the function `lifecycle::install`, re-exported beside it, is imported too, and
// `lifecycle` uses this module: a cycle.
use super::install::{self};
use super::layer::{self, Row};
use super::read;
use super::record::{Kind, Level, Record, unit_text};
use super::stacks;
use super::watch::{
    self, Config, Emit, EmitLevel, LogInput, Now, OsThreadInput, ProcessInput, Readings, SpanInput, State, StepInput,
    TallyInput, ThreadInput,
};

/// The bound on a record's wait for room in the writer's queue (then it goes to the fallback file).
const EMIT_WAIT: Duration = Duration::from_millis(500);

/// A tree walk's bound: the most ancestors one frame's chain is followed through.
const MAX_WALK: usize = 256;

/// A write that has run this long (ms) is reported to the fallback file.
const BLOCKED_MS: u64 = 5_000;

/// The free-space check's interval (ms).
const SPACE_CHECK_MS: u64 = 30_000;

/// A floor-only period that lasts this long (ms) is reported once more, as a permanent condition.
const PERMANENT_MS: u64 = 3_600_000;

/// The read budget of a dead run's last snapshot (the restart story's chunked backward scan).
const RESTART_READ_BUDGET: u64 = u64::GIB;

/// The holders as one text (`db: holder; ...`), or `None` when no database's write lock is held. The holders are
/// `pg_span`'s: the catalog sets them around its write transactions, as `held by pulse N since X ms, thread T, span S,
/// step P`; the hold's age at `now` (ms, monotonic) is added after its start.
fn write_lock_text(now: u64) -> Option<String> {
    let holders = pg_span::write_lock_holders();
    if holders.is_empty() {
        None
    } else {
        Some(
            holders
                .iter()
                .map(|(db, holder)| format!("{db}: {}", with_age(holder, now)))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }
}

/// A holder text with the hold's age: `since X ms` becomes `since X ms (age A ms)`. A text without a start is kept as it
/// is.
fn with_age(holder: &str, now: u64) -> String {
    const SINCE: &str = "since ";
    let Some(at) = holder.find(SINCE) else { return holder.to_string() };
    let start = at + SINCE.len();
    let rest = holder.get(start..).unwrap_or("");
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let Ok(since) = digits.parse::<u64>() else { return holder.to_string() };
    let tail = rest.get(digits.len()..).unwrap_or("");
    let Some(after) = tail.strip_prefix(" ms") else { return holder.to_string() };
    let head = holder.get(..start).unwrap_or("");
    format!("{head}{since} ms (age {} ms){after}", now.saturating_sub(since))
}

/// The clock the watchdog reads and waits on. The real one is [`SystemClock`]; the tests pass their own.
pub trait WatchdogClock: Send + Sync {
    /// Milliseconds since the process's anchor, monotonic.
    fn mono_ms(&self) -> u64;
    /// Milliseconds since 1970, UTC (for the records' ages and the retention sweep).
    fn wall_ms(&self) -> u64;
    /// Waits for `dur` before the next tick.
    fn wait(&self, dur: Duration);
}

/// The process's real clock: the monotonic anchor of `pg_span`, the wall clock of `pg_platform`, and a thread sleep.
pub struct SystemClock;

impl WatchdogClock for SystemClock {
    fn mono_ms(&self) -> u64 {
        pg_span::mono_ms()
    }

    fn wall_ms(&self) -> u64 {
        pg_platform::clock::unix_now_ms()
    }

    fn wait(&self, dur: Duration) {
        std::thread::sleep(dur);
    }
}

/// The free space of the volume a folder is on. The real one is [`VolumeSpace`]; the tests pass their own.
pub trait FreeSpace: Send + Sync {
    /// The volume's size and free space, or `None` when they can't be read (the guard then does nothing).
    fn space(&self, dir: &Path) -> Option<Space>;
}

/// The real free-space reader: `pg_platform::volume::space`.
pub struct VolumeSpace;

impl FreeSpace for VolumeSpace {
    fn space(&self, dir: &Path) -> Option<Space> {
        volume::space(dir)
    }
}

/// The free-space threshold of a volume of `total` bytes: `max(10 GiB, 2%)`.
pub(crate) fn threshold(total: u64) -> u64 {
    (10 * u64::GIB).max(total / 50)
}

/// What the free-space guard does on a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GuardStep {
    /// Nothing to report.
    Nothing,
    /// The volume fell under the threshold: the detail drops to the floor.
    Floor { free: u64, threshold: u64 },
    /// The volume recovered above 1.5 times the threshold: the detail returns.
    Restore { free: u64, threshold: u64 },
    /// The floor has been in force for an hour: say once that the detail stays off.
    Permanent { threshold: u64 },
}

/// The free-space guard's memory: since when the floor has been in force, and whether the permanent note is written.
#[derive(Debug, Default)]
pub(crate) struct FreeGuard {
    /// When the floor started (ms, monotonic), while it is in force.
    floored_since: Option<u64>,
    /// The permanent note has been written for this floor period.
    permanent_reported: bool,
}

impl FreeGuard {
    /// One check at `now` with `free` of `total` bytes free on the volume. Hysteresis: the floor starts below the
    /// threshold and ends only above 1.5 times it.
    pub(crate) fn step(&mut self, now: u64, free: u64, total: u64) -> GuardStep {
        let threshold = threshold(total);
        match self.floored_since {
            None if free < threshold => {
                self.floored_since = Some(now);
                GuardStep::Floor { free, threshold }
            }
            None => GuardStep::Nothing,
            Some(_) if free > threshold.saturating_mul(3) / 2 => {
                self.floored_since = None;
                self.permanent_reported = false;
                GuardStep::Restore { free, threshold }
            }
            Some(since) if !self.permanent_reported && now.saturating_sub(since) >= PERMANENT_MS => {
                self.permanent_reported = true;
                GuardStep::Permanent { threshold }
            }
            Some(_) => GuardStep::Nothing,
        }
    }
}

/// The watchdog's memory between ticks.
pub(crate) struct Watchdog {
    /// The classifier's state.
    state: State,
    /// The classifier's thresholds.
    cfg: Config,
    /// The free-space guard.
    guard: FreeGuard,
    /// When the free space was last read (ms, monotonic).
    last_space_check: Option<u64>,
    /// The start of the blocked write last reported, so one blocked write is reported once.
    blocked_reported: Option<u64>,
    /// The write failures already reported.
    failures_seen: u64,
    /// The process's CPU at the last tick (ms of CPU, at a monotonic time): for the busy hint.
    prev_cpu: Option<(u64, f64)>,
    /// The frames already reported as open for over an hour.
    stale_reported: BTreeSet<u64>,
    /// How long the previous tick's own work took (ms).
    last_cost_ms: u64,
}

impl Watchdog {
    /// A watchdog with no history: its first tick only reads the counters.
    pub(crate) fn new(cfg: Config) -> Watchdog {
        Watchdog {
            state: State::new(),
            cfg,
            guard: FreeGuard::default(),
            last_space_check: None,
            blocked_reported: None,
            failures_seen: 0,
            prev_cpu: None,
            stale_reported: BTreeSet::new(),
            last_cost_ms: 0,
        }
    }

    /// One tick: reads the clock, credits the movement, judges the spans and threads, writes the records, hands the
    /// samplings asked for to the sampler, and runs the checks that are not per-tick work.
    pub(crate) fn tick<C, F>(&mut self, clock: &C, space: &F)
    where
        C: WatchdogClock + ?Sized,
        F: FreeSpace + ?Sized,
    {
        let started = Instant::now();
        let mono = clock.mono_ms();
        let wall = clock.wall_ms();
        install::expire(mono);
        layer::credit_all(mono);
        let stats = process::stats();
        let busy = self.busy_hint(mono, stats.cpu_ms);
        let rows = layer::view(mono, self.cfg.lingering_ms);
        // A resident span (a lane's service, waiting for its next round) is not a lane at work.
        let lane_entered = rows.iter().any(|row| row.entered && !row.resident && row.lane.is_some());
        let os = os_threads(lane_entered || busy);
        let pulses = pg_span::snapshot();
        let threads = thread_inputs(&pulses, &os);
        // The pulses are released here, outside every lock this tick takes (see `credit_all`).
        drop(pulses);
        let spans = assemble(&rows, &threads);
        let process = ProcessInput {
            cpu_ms: stats.cpu_ms,
            io_bytes: stats.io.read_bytes.saturating_add(stats.io.write_bytes),
            io_other_bytes: stats.io.other_bytes,
            page_faults: stats.page_faults,
            working_set: stats.working_set,
            private_bytes: stats.private_bytes,
        };
        let gauges = pg_span::read_gauges();
        let holder = write_lock_text(mono);
        let os_inputs: Vec<OsThreadInput> =
            os.values().map(|thread| OsThreadInput { tid: thread.tid, cpu_ms: thread.cpu_ms }).collect();
        let readings = Readings {
            now: Now { mono_ms: mono, wall_ms: wall },
            process,
            threads: &threads,
            os_threads: &os_inputs,
            spans: &spans,
            gauges: &gauges,
            write_lock: holder.as_deref(),
            tick_cost_ms: self.last_cost_ms,
            log: LogInput {
                queue_waits: file::queue_waits(),
                queued: pg_model::num::count_u64(file::queued()),
                trace_waits: pg_span::trace_waits(),
            },
            os_name: &process::thread_name,
        };
        let emits = watch::step(&mut self.state, &self.cfg, &readings);
        for emit in emits {
            write_emit(emit);
        }
        for request in self.state.take_samples() {
            stacks::request(request);
        }
        self.stale_frames();
        if let Some(dir) = file::run_path().and_then(|path| path.parent().map(Path::to_path_buf)) {
            self.free_space(mono, &dir, space);
        }
        self.blocked_write(mono);
        self.failures();
        file::FALLBACK.offer_unsaid(|refusal| install::offer(fallback_refused(refusal)));
        self.last_cost_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    }

    /// Whether the process used about half a core since the last tick (the snapshot cadence's busy hint). Updates the
    /// reading it compares with.
    fn busy_hint(&mut self, mono: u64, cpu_ms: f64) -> bool {
        let busy = match self.prev_cpu {
            Some((at, before)) if mono > at => {
                let cores = (cpu_ms - before).max(0.0) / pg_model::num::size(mono - at);
                cores >= self.cfg.busy_fraction
            }
            _ => false,
        };
        self.prev_cpu = Some((mono, cpu_ms));
        busy
    }

    /// Reports each entered frame that has been open for over an hour, once.
    fn stale_frames(&mut self) {
        for (sid, name) in layer::stale_frames() {
            if self.stale_reported.insert(sid) {
                let mut record = Record::new(
                    Kind::Event,
                    Level::Warn,
                    "pg_log::watchdog",
                    "a span has been entered for over an hour",
                );
                record.sid = Some(sid);
                record.span = vec![name.to_string()];
                submit(record);
            }
        }
    }

    /// Checks the free space of `dir`'s volume (the log's folder) at most every 30 seconds, and moves the filter between the
    /// session's directives and the floor. The note is written only when the state changes.
    fn free_space<F: FreeSpace + ?Sized>(&mut self, mono: u64, dir: &Path, space: &F) {
        if self.last_space_check.is_some_and(|last| mono.saturating_sub(last) < SPACE_CHECK_MS) {
            return;
        }
        self.last_space_check = Some(mono);
        let Some(Space { total, free }) = space.space(dir) else { return };
        let (level, msg, fields) = match self.guard.step(mono, free, total) {
            GuardStep::Nothing => return,
            GuardStep::Floor { free, threshold } => {
                if filter::floor_only().is_err() {
                    return;
                }
                (
                    Level::Warn,
                    "the log's volume is low on space: the detail is off (the floor stays)",
                    Some((free, threshold)),
                )
            }
            GuardStep::Restore { free, threshold } => {
                if filter::restore().is_err() {
                    return;
                }
                (Level::Info, "the log's volume has space again: the detail is back", Some((free, threshold)))
            }
            GuardStep::Permanent { threshold } => (
                Level::Warn,
                "the log's volume stays under the free-space threshold: the detail stays off",
                Some((0, threshold)),
            ),
        };
        let mut record = Record::new(Kind::Event, level, "pg_log::watchdog", msg);
        if let Some((free, threshold)) = fields {
            record.set("free_bytes", json!(free));
            record.set("threshold_bytes", json!(threshold));
        }
        submit(record);
    }

    /// Reports a write that has run past five seconds, once per write, to the fallback file: the run file is the thing that
    /// is blocked, so the report can't go there.
    fn blocked_write(&mut self, mono: u64) {
        let started = file::write_started_ms();
        if started == 0 || self.blocked_reported == Some(started) {
            return;
        }
        let age = mono.saturating_sub(started);
        if age < BLOCKED_MS {
            return;
        }
        self.blocked_reported = Some(started);
        let secs = age / 1_000;
        let record = Record::new(Kind::Event, Level::Warn, "pg_log::writer", &format!("log write blocked {secs} s"));
        file::write_fallback(record.into_line());
    }

    /// Reports the write failures that happened since the last report, to the fallback file (the failure may be the run
    /// file's, so the report goes elsewhere). The queue of failures stays for the reporter that takes it.
    fn failures(&mut self) {
        let total = file::failure_count();
        if total > self.failures_seen {
            self.failures_seen = total;
            let mut record = Record::new(Kind::Event, Level::Warn, "pg_log::writer", "log writes have failed");
            record.set("count", json!(total));
            file::write_fallback(record.into_line());
        }
    }
}

/// One OS thread's figures at a tick.
#[derive(Debug, Clone, Copy, PartialEq)]
struct OsThread {
    /// The OS thread id.
    tid: u64,
    /// Its cumulative CPU time (user and kernel), in milliseconds.
    cpu_ms: f64,
    /// Its cumulative context switches, where the OS gave them.
    context_switches: Option<u64>,
    /// What it waits on, when the OS says it is waiting.
    wait: Option<&'static str>,
}

/// Every OS thread of the process, by id: `process::thread_stats` (one system call on Windows), each tick. Where it
/// gives nothing (a platform without it, or a failed read), `process::threads` instead (CPU only), read only with
/// `detail` set (a busy process or an entered lane), since it costs a call per thread.
fn os_threads(detail: bool) -> BTreeMap<u64, OsThread> {
    let stats = process::thread_stats();
    if !stats.is_empty() {
        return stats
            .into_iter()
            .map(|stat| {
                let cpu_ns = stat.user_ns.saturating_add(stat.kernel_ns);
                let thread = OsThread {
                    tid: stat.tid,
                    cpu_ms: pg_model::num::size(cpu_ns) / 1_000_000.0,
                    context_switches: Some(stat.context_switches),
                    wait: if stat.state == "waiting" { stat.wait_reason } else { None },
                };
                (stat.tid, thread)
            })
            .collect();
    }
    if !detail {
        return BTreeMap::new();
    }
    process::threads()
        .into_iter()
        .map(|info| (info.id, OsThread { tid: info.id, cpu_ms: info.cpu_ms, context_switches: None, wait: None }))
        .collect()
}

/// The threads' readings for the classifier: every pulse, with its name, waits and their reasons, counters, frames and
/// open steps, and the OS's figures of its thread.
fn thread_inputs(pulses: &[Arc<Pulse>], os: &BTreeMap<u64, OsThread>) -> Vec<ThreadInput> {
    pulses
        .iter()
        .map(|pulse| {
            let tid = pulse.tid();
            let thread = os.get(&tid);
            let steps = pulse
                .open_steps()
                .into_iter()
                .map(|step| StepInput {
                    name: step.name,
                    exclusive: step.kind == StepKind::Exclusive,
                    since_ms: step.since_ms,
                    items: step.items,
                    unit: step.unit.map(|unit| unit_text(&unit)),
                })
                .collect();
            ThreadInput {
                serial: pulse.serial(),
                tid,
                name: pulse.name(),
                idle: pulse.is_idle(),
                paused: pulse.is_paused(),
                parked: pulse.is_parked(),
                // A plain wait's reason is `unspecified`, which says nothing.
                wait_reason: pulse.wait_reason().filter(|reason| *reason != "unspecified"),
                os_wait: thread.and_then(|t| t.wait),
                in_sql: pulse.is_in_sql(),
                in_sql_since: pulse.in_sql_since(),
                note: pulse.note(),
                loop_progress: pulse.loop_progress(),
                sql_ticks: pulse.sql_ticks(),
                cpu_ms: thread.map(|t| t.cpu_ms),
                context_switches: thread.and_then(|t| t.context_switches),
                frames: pulse.with_frames(|frames| frames.clone()),
                steps,
            }
        })
        .collect()
}

/// The classifier's spans: each live span from the table, with the threads inside its subtree (every thread's frames and
/// their ancestors), whether all of them are idle, its live counters and its own tallies.
fn assemble(rows: &[Row], threads: &[ThreadInput]) -> Vec<SpanInput> {
    let parents: BTreeMap<u64, Option<u64>> = rows.iter().map(|row| (row.sid, row.parent)).collect();
    let mut members: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for thread in threads {
        for frame in &thread.frames {
            let mut cursor = Some(*frame);
            let mut steps = 0usize;
            while let Some(sid) = cursor {
                if steps >= MAX_WALK {
                    break;
                }
                steps += 1;
                let list = members.entry(sid).or_default();
                // A thread already counted here counted its ancestors too, on the walk that added it.
                if list.contains(&thread.serial) {
                    break;
                }
                list.push(thread.serial);
                cursor = parents.get(&sid).copied().flatten();
            }
        }
    }
    let by_serial: BTreeMap<u64, &ThreadInput> = threads.iter().map(|thread| (thread.serial, thread)).collect();
    rows.iter()
        .map(|row| {
            let serials = members.get(&row.sid).cloned().unwrap_or_default();
            let idle_all =
                !serials.is_empty() && serials.iter().all(|serial| by_serial.get(serial).is_some_and(|t| t.idle));
            SpanInput {
                sid: row.sid,
                parent_sid: row.parent,
                name: row.name.clone(),
                lane: row.lane.clone(),
                pass: row.pass.clone(),
                resident: row.resident,
                first_entered_ms: row.first_entered_ms,
                last_moved_ms: row.last_moved_ms,
                threads: serials,
                entered: row.entered,
                total: row.total,
                items: row.items,
                bytes: row.bytes,
                failed: row.failed,
                tallies: row
                    .tallies
                    .iter()
                    .map(|tally| TallyInput {
                        name: tally.name.to_string(),
                        kind: tally.kind,
                        count: tally.count,
                        items: tally.items,
                        total_ms: tally.total_ms,
                    })
                    .collect(),
                unattributed: row.unattributed,
                lingering: row.lingering,
                attached_threads_idle_all: idle_all,
            }
        })
        .collect()
}

/// Writes one classifier record: a snapshot, or an event at the classifier's level.
fn write_emit(emit: Emit) {
    let level = match emit.level {
        EmitLevel::Info => Level::Info,
        EmitLevel::Warn => Level::Warn,
        EmitLevel::Debug => Level::Debug,
    };
    let kind = if emit.msg == "snapshot" { Kind::Snapshot } else { Kind::Event };
    let mut record = Record::new(kind, level, emit.target, &emit.msg);
    record.fields = emit.fields;
    submit(record);
}

/// Hands a record of the watchdog or the background pass to the install, waiting for the writer for at most
/// [`EMIT_WAIT`].
fn submit(record: Record) {
    install::submit_within(record, EMIT_WAIT);
}

/// The run file's record of a fallback file that loses its lines: the error the failure started with, and how many.
fn fallback_refused(refusal: &file::Refusal) -> Record {
    let mut record =
        Record::new(Kind::Event, Level::Warn, "pg_log::watchdog", "a record did not reach the fallback file");
    record.set("error", json!(refusal.error));
    record.set("lost", json!(refusal.lost));
    record
}

/// Reports a retention sweep: what [`sweep_records`] says of it.
fn report_sweep(what: &str, swept: std::io::Result<Swept>) {
    for record in sweep_records(what, swept) {
        submit(record);
    }
}

/// The records of a retention sweep: a debug record of what it removed (when it removed any), a warning with the first
/// error when some sidecars stayed, or one warning with the failure of the sweep itself.
fn sweep_records(what: &str, swept: std::io::Result<Swept>) -> Vec<Record> {
    let record = |level, msg: String| Record::new(Kind::Event, level, "pg_log::watchdog", &msg);
    let swept = match swept {
        Ok(swept) => swept,
        Err(error) => {
            let mut failed = record(Level::Warn, format!("the retention sweep of {what} failed"));
            failed.set("error", json!(error.to_string()));
            return vec![failed];
        }
    };
    let mut records = Vec::new();
    if swept.removed > 0 {
        let mut removed = record(Level::Debug, format!("the retention sweep removed {what}"));
        removed.set("count", json!(swept.removed));
        records.push(removed);
    }
    if swept.left > 0 {
        let mut left = record(Level::Warn, format!("the retention sweep of {what} left sidecars it could not remove"));
        left.set("count", json!(swept.left));
        left.set("error", json!(swept.error));
        records.push(left);
    }
    records
}

/// The restart story: for every run (the current one excluded) whose sidecar is dead and which has no session end, the last
/// snapshot is read, and each run whose death this process claims is returned with the spans its snapshot had open (the
/// caller writes one warning for each). The claim is the sidecar's lock, so two instances never both mark a run; a run
/// that already has its mark is skipped, so a later pass says nothing again. Each dead run is therefore marked once, by the
/// first start after it died.
fn restart_pass(logs: &Path, current: &Path) -> Vec<(String, Value)> {
    let Ok(names) = file::run_files_newest_first(logs) else { return Vec::new() };
    let mut claimed = Vec::new();
    for name in names.iter() {
        let path = logs.join(name);
        if path.as_path() == current {
            continue;
        }
        if live::liveness(&path.with_extension("live")) != Liveness::Dead {
            continue;
        }
        if file::has_session_end(&path).unwrap_or(true) {
            continue;
        }
        let snapshot: Option<Value> = read::last_snapshot(&path, RESTART_READ_BUDGET).ok().flatten();
        let spans = snapshot
            .as_ref()
            .and_then(|record| record.get("fields"))
            .and_then(|fields| fields.get("spans"))
            .cloned()
            .unwrap_or(Value::Null);
        if matches!(install::session_end_died(&path), Ok(true)) {
            claimed.push((name.clone(), spans));
        }
    }
    claimed
}

/// The background pass's thread, once started. Only [`wait_background`] takes it, to join it or to let it go.
static RESTART: std::sync::Mutex<Option<JoinHandle<()>>> = std::sync::Mutex::new(None);

/// Starts the background pass on its own thread (`pg-restart`), once per process. The attach calls it as soon as the run
/// file exists, so the pass does not wait for a watchdog tick (a command that exits within a second never got one).
///
/// The attach does not join the thread. Its handle is kept, and [`install::shutdown`] waits for
/// the pass for a bounded time (see [`wait_background`]), so a process that ends through `shutdown` lets the pass finish.
/// A process that exits without `shutdown`, or whose pass is still running at the bound, cuts it short: the next start
/// marks that dead run, since each dead run is marked by the first start after it died.
pub(crate) fn start_background() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let Some(current) = file::run_path() else { return };
        let Some(logs) = current.parent().map(Path::to_path_buf) else { return };
        // A thread that can't be started leaves this process without the pass; the next start does it.
        if let Ok(handle) = spawn_background(logs, current, true) {
            *file::lock(&RESTART) = Some(handle);
        }
    });
}

/// Waits for the background pass to finish, for at most `bound`: its thread's `is_finished` is polled every 10 ms. A pass
/// that has finished is joined (a panic in it is reported as a warning: the pass never panics by design). A pass still
/// running at the bound is left: its handle is dropped, which detaches the thread, and the next start marks the runs it
/// did not reach.
///
/// The handle is taken out of its lock before the wait, and the lock is released at the end of that statement, so no lock
/// is held across the wait.
pub(crate) fn wait_background(bound: Duration) {
    let Some(handle) = file::lock(&RESTART).take() else { return };
    let deadline = std::time::Instant::now() + bound;
    while !handle.is_finished() {
        if std::time::Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // The pass never panics by design: if it did, the run says so.
    if handle.join().is_err() {
        submit(Record::new(Kind::Event, Level::Warn, "pg_log::watchdog", "the background pass panicked"));
    }
}

/// Spawns the background pass's thread over the run files in `logs`: the retention sweep of the run files and of their
/// trace and stacks files (the newest five runs keep theirs), then (when
/// `sweep_temp`) the sweep of the temp folder's fallback files, then the restart story, which writes one warning per run it
/// marks through the install. `current` is this process's own run file, which the restart story never claims. The tests pass
/// `sweep_temp` as false, since the temp folder is the machine's and a test leaves it alone.
pub(crate) fn spawn_background(logs: PathBuf, current: PathBuf, sweep_temp: bool) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name("pg-restart".to_string()).spawn(move || {
        let wall = pg_platform::clock::unix_now_ms();
        report_sweep("run files", file::sweep_runs(&logs, wall));
        report_sweep("side files", file::sweep_side_files(&logs, &current));
        if sweep_temp {
            report_sweep("fallback files", Ok(file::sweep_fallback(wall)));
        }
        for (name, spans) in restart_pass(&logs, &current) {
            let mut record =
                Record::new(Kind::Event, Level::Warn, "pg_log::watchdog", "previous run ended with these spans open");
            record.set("file", json!(name));
            record.set("spans", spans);
            submit(record);
        }
    })
}

/// Starts the watchdog thread (`pg-watchdog`), once per process: it runs until the process ends.
pub(crate) fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(spawn_watchdog);
}

/// The watchdog's loop: the process's clock for its snapshots. It runs until the process ends, as `start` says, and has no
/// shutdown to leave by, so its return type says it never returns.
fn watchdog_loop() -> ! {
    let clock = SystemClock;
    let space = VolumeSpace;
    let mut watchdog = Watchdog::new(Config::default());
    loop {
        clock.wait(Duration::from_millis(watch::Config::default().tick_ms));
        watchdog.tick(&clock, &space);
    }
}

/// Spawns the watchdog thread. `start` calls it once per process.
fn spawn_watchdog() {
    let spawned = std::thread::Builder::new().name("pg-watchdog".to_string()).spawn(|| {
        watchdog_loop();
    });
    // A thread that can't be started leaves the log without its snapshots: the run says so.
    if let Err(error) = spawned {
        let mut record =
            Record::new(Kind::Event, Level::Warn, "pg_log::watchdog", "the watchdog thread could not start");
        record.set("error", json!(error.to_string()));
        submit(record);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB_100: u64 = 100 * u64::GIB;

    #[test]
    fn the_threshold_is_ten_gibibytes_or_two_percent_whichever_is_larger() {
        assert_eq!(threshold(GIB_100), 10 * u64::GIB, "2 GiB is under the 10 GiB floor of the threshold");
        assert_eq!(threshold(1_000 * u64::GIB), 20 * u64::GIB, "2% of 1,000 GiB is more than 10 GiB");
    }

    #[test]
    fn the_free_space_guard_has_hysteresis() {
        let mut guard = FreeGuard::default();
        let total = GIB_100;
        assert_eq!(guard.step(0, 50 * u64::GIB, total), GuardStep::Nothing);
        assert!(
            matches!(guard.step(1, 5 * u64::GIB, total), GuardStep::Floor { .. }),
            "under the threshold: the floor"
        );
        assert_eq!(
            guard.step(2, 12 * u64::GIB, total),
            GuardStep::Nothing,
            "above the threshold but under 1.5x: still floored"
        );
        assert!(
            matches!(guard.step(3, 16 * u64::GIB, total), GuardStep::Restore { .. }),
            "above 1.5x the threshold: restored"
        );
    }

    #[test]
    fn a_floor_that_lasts_an_hour_is_reported_once_as_permanent() {
        let mut guard = FreeGuard::default();
        let total = GIB_100;
        assert!(matches!(guard.step(0, u64::GIB, total), GuardStep::Floor { .. }));
        assert_eq!(guard.step(PERMANENT_MS - 1, u64::GIB, total), GuardStep::Nothing);
        assert!(matches!(guard.step(PERMANENT_MS, u64::GIB, total), GuardStep::Permanent { .. }));
        assert_eq!(guard.step(PERMANENT_MS + 1, u64::GIB, total), GuardStep::Nothing, "once only");
    }

    #[test]
    fn a_write_lock_holder_is_listed_until_it_is_released() {
        pg_span::set_write_lock_holder("scratch-db-a", Some("pass.scan (lane-2)".to_string()));
        assert!(write_lock_text(0).is_some_and(|text| text.contains("scratch-db-a: pass.scan (lane-2)")));
        pg_span::set_write_lock_holder("scratch-db-a", None);
        assert!(!write_lock_text(0).is_some_and(|text| text.contains("scratch-db-a")));
    }

    #[test]
    fn a_holder_text_gets_the_age_of_its_hold() {
        let text = "held by pulse 4 since 1000 ms, thread lane-1-scan, span pass.scan, step scan.write";
        assert_eq!(
            with_age(text, 6_500),
            "held by pulse 4 since 1000 ms (age 5500 ms), thread lane-1-scan, span pass.scan, step scan.write"
        );
        assert_eq!(with_age("pass.scan (lane-2)", 6_500), "pass.scan (lane-2)", "a text without a start is kept");
    }

    /// A table row with no counters or tallies.
    fn row(sid: u64, parent: Option<u64>, name: &str, lane: Option<&str>) -> Row {
        Row {
            sid,
            parent,
            name: name.into(),
            lane: lane.map(str::to_string),
            pass: None,
            resident: false,
            first_entered_ms: 0,
            last_moved_ms: 0,
            entered: true,
            total: None,
            items: 0,
            bytes: 0,
            failed: 0,
            tallies: Vec::new(),
            unattributed: false,
            lingering: false,
        }
    }

    #[test]
    fn a_span_gets_the_threads_of_its_subtree_and_its_idle_verdict() {
        let rows = vec![row(1, None, "pass.scan", Some("lane-1")), row(2, Some(1), "scan.walk", None)];
        let threads = vec![
            ThreadInput { serial: 10, frames: vec![1, 2], idle: false, ..Default::default() },
            ThreadInput { serial: 11, frames: vec![1], idle: true, ..Default::default() },
        ];
        let spans = assemble(&rows, &threads);
        assert_eq!(spans[0].threads, vec![10, 11], "the parent's subtree has both threads");
        assert_eq!(spans[1].threads, vec![10], "the child has only the thread inside it");
        assert!(!spans[0].attached_threads_idle_all, "one thread is busy");
        assert!(!spans[1].attached_threads_idle_all);
    }

    /// A sweep says what it removed and which sidecars it had to leave, apart; one that did neither says nothing.
    #[test]
    fn a_sweep_reports_the_files_it_removed_and_the_sidecars_it_left() {
        assert!(sweep_records("run files", Ok(Swept::default())).is_empty());
        let swept = Swept { removed: 3, left: 1, error: Some("a.live: denied".to_string()) };
        let records = sweep_records("run files", Ok(swept));
        let said: Vec<(Level, &Value)> = records.iter().map(|record| (record.level, &record.fields["count"])).collect();
        assert_eq!(said, vec![(Level::Debug, &json!(3)), (Level::Warn, &json!(1))]);
        assert_eq!(records[1].fields["error"], json!("a.live: denied"));
        let failed = sweep_records("run files", Err(std::io::Error::other("no folder")));
        assert_eq!(failed.len(), 1);
        assert_eq!((failed[0].level, &failed[0].fields["error"]), (Level::Warn, &json!("no folder")));
    }

    #[test]
    fn the_restart_pass_marks_only_a_dead_run_without_a_session_end() {
        let dir = pg_platform::testing::run_folder("scratch_log", "restart").expect("a scratch folder");
        let logs = file::logs_dir(&dir);
        std::fs::create_dir_all(&logs).expect("the logs folder");
        let dead = logs.join("20200101-000000-000-1.log");
        std::fs::write(&dead, "{\"kind\":\"snapshot\",\"fields\":{\"spans\":[{\"name\":\"pass.scan\"}]}}\n")
            .expect("a run");
        std::fs::write(logs.join("20200101-000000-000-1.live"), "").expect("a free sidecar");
        let ended = logs.join("20200102-000000-000-2.log");
        std::fs::write(&ended, "{\"kind\":\"session_end\"}\n").expect("a clean run");
        std::fs::write(logs.join("20200102-000000-000-2.live"), "").expect("a free sidecar");
        let current = logs.join("20200103-000000-000-3.log");
        std::fs::write(&current, "{}\n").expect("the current run");
        let held = live::LiveFile::hold(&current.with_extension("live")).expect("the current run is live");
        let claimed = restart_pass(&logs, &current);
        assert_eq!(claimed.len(), 1, "only the dead run is claimed: {claimed:?}");
        let text = std::fs::read_to_string(&dead).expect("the dead run");
        assert!(text.contains("\"kind\":\"session_end\""), "the dead run is marked died");
        let untouched = std::fs::read_to_string(&ended).expect("the clean run");
        assert_eq!(untouched, "{\"kind\":\"session_end\"}\n", "a run with a session end is not touched");
        drop(held);
    }

    #[test]
    fn the_restart_pass_claims_every_dead_run_without_a_session_end_and_says_each_once() {
        let dir = pg_platform::testing::run_folder("scratch_log", "restart-twenty").expect("a scratch folder");
        let logs = file::logs_dir(&dir);
        std::fs::create_dir_all(&logs).expect("the logs folder");
        // Days 1 to 22 of January 2020 are dead runs; the run of day 23 is the current one, and it is live.
        for day in 1..=22u32 {
            let name = format!("202001{day:02}-000000-000-{day}.log");
            std::fs::write(logs.join(&name), "{\"kind\":\"event\"}\n").expect("a run");
            std::fs::write(logs.join(name.replace(".log", ".live")), "").expect("a free sidecar");
        }
        let current = logs.join("20200123-000000-000-23.log");
        std::fs::write(&current, "{\"kind\":\"event\"}\n").expect("the current run");
        let held = live::LiveFile::hold(&current.with_extension("live")).expect("the current run is live");
        // Day 10 is a run another process still holds: live, so it is never claimed.
        let other = live::LiveFile::hold(&logs.join("20200110-000000-000-10.live")).expect("a live run");
        let first = restart_pass(&logs, &current);
        let claimed: Vec<&str> = first.iter().map(|(name, _)| name.as_str()).collect();
        // Every dead run is claimed: days 1 to 22 but the live one on day 10 (21 runs). The current run is never claimed.
        assert_eq!(claimed.len(), 21, "{claimed:?}");
        assert!(!claimed.iter().any(|name| name.ends_with("-10.log")), "a live run is not claimed");
        assert!(claimed.iter().any(|name| name.ends_with("-1.log")), "the oldest dead run is claimed");
        assert!(claimed.iter().any(|name| name.ends_with("-22.log")), "the newest dead run is claimed");
        assert!(!claimed.iter().any(|name| name.ends_with("-23.log")), "the current run is not claimed");
        let second = restart_pass(&logs, &current);
        assert!(second.is_empty(), "a run already marked is not said again");
        drop(other);
        drop(held);
    }

    #[test]
    fn the_background_pass_marks_a_dead_run_on_its_own_thread_without_a_watchdog_tick() {
        let dir = pg_platform::testing::run_folder("scratch_log", "restart-at-attach").expect("a scratch folder");
        let logs = file::logs_dir(&dir);
        std::fs::create_dir_all(&logs).expect("the logs folder");
        let dead = logs.join("20200101-000000-000-1.log");
        std::fs::write(&dead, "{\"kind\":\"snapshot\",\"fields\":{\"spans\":[{\"name\":\"pass.scan\"}]}}\n")
            .expect("a run");
        std::fs::write(logs.join("20200101-000000-000-1.live"), "").expect("a free sidecar");
        let current = logs.join("20200103-000000-000-3.log");
        std::fs::write(&current, "{}\n").expect("the current run");
        let held = live::LiveFile::hold(&current.with_extension("live")).expect("the current run is live");
        // No watchdog tick runs here: the pass is started the way the attach starts it, and only the poll below waits.
        let pass = spawn_background(logs, current.clone(), false).expect("the thread starts");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let marked = loop {
            if file::has_session_end(&dead).unwrap_or(false) {
                break true;
            }
            if std::time::Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(marked, "the background pass marks the dead run within 10 s, with no watchdog tick");
        pass.join().expect("the pass ends without a panic");
        let text = std::fs::read_to_string(&dead).expect("the dead run");
        assert!(text.contains("\"died\":true"), "the mark says the run died: {text}");
        let untouched = std::fs::read_to_string(&current).expect("the current run");
        assert_eq!(untouched, "{}\n", "the current run is never claimed");
        drop(held);
    }

    /// A volume whose free space the test sets: the injected reader.
    struct Volume {
        total: u64,
        free: std::sync::atomic::AtomicU64,
    }

    impl FreeSpace for Volume {
        fn space(&self, _dir: &Path) -> Option<Space> {
            Some(Space { total: self.total, free: self.free.load(std::sync::atomic::Ordering::SeqCst) })
        }
    }

    /// The tests that drive the guard's floor and restore share the process's filter control and its directives in force
    /// (`filter::floor_only` and `filter::restore`), so they run one at a time.
    static FREE_SPACE_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn the_free_space_guard_reads_at_most_every_thirty_seconds_and_follows_the_volume() {
        use std::sync::atomic::Ordering::SeqCst;
        let one_at_a_time = FREE_SPACE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let volume = Volume { total: GIB_100, free: std::sync::atomic::AtomicU64::new(50 * u64::GIB) };
        let mut dog = Watchdog::new(Config::default());
        let dir = Path::new("scratch-logs");
        dog.free_space(0, dir, &volume);
        assert!(dog.guard.floored_since.is_none(), "plenty of space: no floor");
        volume.free.store(u64::GIB, SeqCst);
        dog.free_space(10_000, dir, &volume);
        assert!(dog.guard.floored_since.is_none(), "the volume is not read again within 30 s");
        dog.free_space(30_000, dir, &volume);
        assert!(dog.guard.floored_since.is_some(), "under the 10 GiB threshold: the floor");
        volume.free.store(12 * u64::GIB, SeqCst);
        dog.free_space(60_000, dir, &volume);
        assert!(dog.guard.floored_since.is_some(), "above the threshold but under 1.5 times it: still the floor");
        volume.free.store(16 * u64::GIB, SeqCst);
        dog.free_space(90_000, dir, &volume);
        assert!(dog.guard.floored_since.is_none(), "above 1.5 times the threshold: the detail is back");
        // Releasing the test's turn at the shared filter state is the point of the guard's end.
        drop(one_at_a_time);
    }

    /// The file layer as the process's default subscriber, as the install sets it. A thread's last span releases its parent
    /// through the default subscriber when the thread ends: a scoped default (`with_default`) is already gone by then, and the
    /// parent would stay open, so the workers here use the global one.
    fn global_file_layer() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use tracing_subscriber::layer::SubscriberExt;
            // The global default is set once per process: a test that ran first set it, and its stack stays in force.
            let set = tracing::subscriber::set_global_default(tracing_subscriber::registry().with(layer::FileLayer));
            if let Err(error) = set {
                tracing::debug!(%error, "the global default subscriber was already set");
            }
        });
    }

    /// A worker thread under the file layer: it creates a parent span and a child of it, holds the child with `adopt` (so it
    /// stays entered until the thread ends), and waits for `done`. With `idle`, the worker also marks itself as waiting.
    /// Returns the worker's serial, the sender that ends its wait, and its handle.
    fn spawned_worker(idle: bool) -> (u64, std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
        global_file_layer();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            let parent = tracing::info_span!("test.group.parent");
            let child = tracing::info_span!(parent: &parent, "test.group.child");
            pg_span::adopt(&child);
            let wait = idle.then(pg_span::idle);
            let serial = pg_span::current().map_or(0, |pulse| pulse.serial());
            ready_tx.send(serial).expect("the test waits for the worker's serial");
            done_rx.recv().expect("the test ends the worker");
            // The idle mark ends with the worker's wait: releasing it is its effect.
            drop(wait);
        });
        let serial = ready_rx.recv().unwrap_or(0);
        (serial, done_tx, handle)
    }

    /// The classifier's view of the live span named `name`: its threads, found through its number and the threads' frames.
    fn classifier_view(name: &str) -> Option<SpanInput> {
        let rows = layer::view(pg_span::mono_ms(), 0);
        let threads = thread_inputs(&pg_span::snapshot(), &BTreeMap::new());
        let spans = assemble(&rows, &threads);
        // The newest span of that name: an older one may still be listed while its own last reference is held.
        let sid = rows.iter().filter(|row| row.name == name).map(|row| row.sid).max()?;
        spans.into_iter().find(|span| span.sid == sid)
    }

    /// A worker spawned inside a span is in the span's subtree by its number, and its idle wait is seen by the classifier:
    /// a span whose only thread waits is all idle, and one with a busy thread is not.
    #[test]
    fn a_spawned_worker_is_grouped_under_its_span_and_its_idle_wait_is_seen() {
        for (idle, all_idle) in [(false, false), (true, true)] {
            let (serial, done, worker) = spawned_worker(idle);
            let span = classifier_view("test.group.parent").expect("the parent is live while the worker is inside it");
            assert!(span.threads.contains(&serial), "the worker is in its span's subtree: {:?}", span.threads);
            assert_eq!(span.attached_threads_idle_all, all_idle, "idle wait {idle}");
            done.send(()).expect("the worker waits for its end");
            worker.join().expect("the worker ends normally");
        }
    }

    /// The free-space floor takes the session's directives off the file layer, and the way back restores them: the guard
    /// drives the installed control (here over a reload handle of its own), so the filter itself is what changes.
    #[test]
    fn the_free_space_floor_takes_the_session_directives_off_and_restores_them() {
        use std::sync::atomic::Ordering::SeqCst;
        let one_at_a_time = FREE_SPACE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        use tracing_subscriber::layer::SubscriberExt;
        use tracing_subscriber::{EnvFilter, Registry, reload};
        let (layer, handle) =
            reload::Layer::<EnvFilter, Registry>::new(filter::build("pg_scan=debug").expect("valid directives"));
        let stack = Registry::default().with(layer);
        filter::set_in_force("pg_scan=debug");
        filter::install_control(handle.clone());
        let directives = || handle.with_current(|env| env.to_string()).unwrap_or_default();
        let volume = Volume { total: GIB_100, free: std::sync::atomic::AtomicU64::new(50 * u64::GIB) };
        let mut dog = Watchdog::new(Config::default());
        let dir = Path::new("scratch-logs");
        dog.free_space(0, dir, &volume);
        assert!(directives().contains("pg_scan"), "plenty of space: the session's directives are in force");
        volume.free.store(u64::GIB, SeqCst);
        dog.free_space(30_000, dir, &volume);
        assert!(!directives().contains("pg_scan"), "under the threshold: the floor replaces the directives");
        volume.free.store(12 * u64::GIB, SeqCst);
        dog.free_space(60_000, dir, &volume);
        assert!(!directives().contains("pg_scan"), "above the threshold but under 1.5 times it: still the floor");
        volume.free.store(16 * u64::GIB, SeqCst);
        dog.free_space(90_000, dir, &volume);
        assert!(directives().contains("pg_scan"), "above 1.5 times the threshold: the directives come back");
        // The stack (the handle's subscriber) and the test's turn at the shared state are released last.
        drop(stack);
        drop(one_at_a_time);
    }
}
