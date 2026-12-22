//! The run file: `<home>/logs/<start>-<pid>.log` and its liveness sidecar `<start>-<pid>.live`, plus the writer thread that
//! appends the records to it, the fallback file under the platform's temp folder, and the retention sweeps (the run files,
//! and the trace and stacks files beside them).
//!
//! The run file is created with the first write (at attach), and only when the home directory already exists: a missing
//! home is never fabricated. The records go to the file through one writer thread (`pg-log-writer`), fed by a bounded queue
//! ([`Pipe`]): an emitter hands its record over and returns; the writer serialises each record once and writes them in large
//! buffered writes. A full queue makes the emitter wait for room (a condition variable, never a sleep loop); nothing is
//! dropped, and the waits are counted ([`queue_waits`]) for the snapshot. The writer takes a short mutex around each write,
//! which also guards the `torn` flag (a write that failed part-way leaves a partial line, so the next write starts with a
//! newline). The panic path writes synchronously: it takes that mutex for at most 200 ms (else writes without it), first
//! writes what the queue still holds, then its own line, so a panic that ends the process still reaches the file.
//!
//! The watchdog reads the start of the write in progress, so a write that runs past five seconds can be reported to the
//! fallback file, which lives on the temp folder (usually another volume). Write failures are queued for whoever reports
//! them. Nothing here emits a `tracing` event: a failure is queued, and the watchdog and the install module report it.

use std::collections::VecDeque;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use pg_model::bytes::ByteUnits;
use pg_platform::append::{self, AppendFile};
use pg_platform::dirs;
use pg_platform::live::{self, LiveFile, Liveness};
use pg_platform::readers;

use super::record::Record;

/// The folder under the temp folder that holds the fallback files.
pub(crate) const FALLBACK_DIR: &str = "pg-gallery-fallback";

/// The writer queue's capacity, in records. A full queue makes the emitter wait; the memory is bounded by it (and by a
/// record's own cap, `record::LINE_CAP`), never by the run's length.
const QUEUE_CAP: usize = 4096;

/// The writer gathers this many bytes of lines before it writes them in one call (a batch ends earlier when the queue is
/// empty).
const BATCH_BYTES: usize = usize::MIB;

/// How many write failures are kept for the reporter; later ones are counted only.
const FAILURE_CAP: usize = 64;

/// The run files kept whatever their age: the newest this many are never deleted.
pub(crate) const KEEP_NEWEST: usize = 20;

/// The runs whose trace and stacks files are kept: the newest this many (those files are large, so fewer are kept than
/// run files).
pub(crate) const KEEP_SIDE_FILES: usize = 5;

/// A dead run file older than this is deleted by the retention sweep.
pub(crate) const RETENTION_MS: u64 = 90 * 24 * 3_600 * 1_000;

/// A fallback file older than this is deleted by the sweep at install.
pub(crate) const FALLBACK_RETENTION_MS: u64 = 7 * 24 * 3_600 * 1_000;

/// Milliseconds in a day.
const DAY_MS: u64 = 86_400_000;

/// The sidecar's extension, after the run file's.
const SIDECAR_EXT: &str = "live";

/// The trace stream's extension, beside the run file (`<run>.trace`).
pub(crate) const TRACE_EXT: &str = "trace";

/// The stack samples' extension, beside the run file (`<run>.stacks`).
pub(crate) const STACKS_EXT: &str = "stacks";

/// The run file once it exists: its path, the process's start, the held append handle and the liveness lock.
pub(crate) struct Run {
    /// The run file's path.
    pub(crate) path: PathBuf,
    /// The process's start (ms since 1970), as the file name and the session record carry it.
    pub(crate) start_ms: u64,
    /// The append handle the writer writes through (the panic path writes through its `&File` without the mutex).
    pub(crate) file: AppendFile,
    /// The sidecar's lock: held for the process's life, so the file reads as live to other processes.
    _live: LiveFile,
}

/// The state the writer mutex guards: whether the last write left a partial line.
pub(crate) struct Writer {
    /// True after a write failed: the next write starts with a newline, so its record is not joined to the partial line.
    torn: bool,
}

/// A bounded queue between the emitters and one consumer: a push into a full queue waits for room (and is counted), a pop
/// waits for an item, and a flush waits until everything pushed before it has been taken and marked done. Nothing is
/// dropped. Generic over the item so the tests drive it with plain values.
pub(crate) struct Pipe<T> {
    /// The items and the counts the waits compare.
    state: Mutex<PipeState<T>>,
    /// Signalled when the consumer frees room.
    space: Condvar,
    /// Signalled when an item is pushed.
    work: Condvar,
    /// Signalled when the consumer marks items done.
    done: Condvar,
    /// The most items the queue holds.
    cap: usize,
}

/// The queue's items and its counts. Every push and take holds the lock, so the counts are the pushers' and the
/// consumer's own, summed under it.
struct PipeState<T> {
    /// The items not yet taken, oldest first.
    items: VecDeque<T>,
    /// Items pushed so far.
    pushed: u64,
    /// Items the consumer has taken and finished.
    finished: u64,
    /// Pushes that had to wait for room.
    waits: u64,
}

impl<T> Pipe<T> {
    /// An empty queue of at most `cap` items.
    pub(crate) const fn new(cap: usize) -> Pipe<T> {
        Pipe {
            state: Mutex::new(PipeState { items: VecDeque::new(), pushed: 0, finished: 0, waits: 0 }),
            space: Condvar::new(),
            work: Condvar::new(),
            done: Condvar::new(),
            cap,
        }
    }

    /// Pushes `item`, waiting for room while the queue is full. A wait is counted once per push.
    pub(crate) fn push(&self, item: T) {
        let mut state = lock(&self.state);
        if state.items.len() >= self.cap {
            state.waits = state.waits.saturating_add(1);
            while state.items.len() >= self.cap {
                state = self.space.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
        }
        state.items.push_back(item);
        state.pushed = state.pushed.saturating_add(1);
        drop(state);
        self.work.notify_one();
    }

    /// Pushes `item` unless the queue stays full for `timeout`: then the item comes back, for the caller to put elsewhere.
    pub(crate) fn push_within(&self, item: T, timeout: Duration) -> Result<(), T> {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.state);
        if state.items.len() >= self.cap {
            state.waits = state.waits.saturating_add(1);
            while state.items.len() >= self.cap {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(item);
                }
                state = self.space.wait_timeout(state, left).map_or_else(|e| e.into_inner().0, |(guard, _)| guard);
            }
        }
        state.items.push_back(item);
        state.pushed = state.pushed.saturating_add(1);
        drop(state);
        self.work.notify_one();
        Ok(())
    }

    /// Takes every queued item, waiting while there is none. The caller marks them done with [`Pipe::finish`].
    pub(crate) fn take_all(&self) -> Vec<T> {
        let mut state = lock(&self.state);
        while state.items.is_empty() {
            state = self.work.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        let taken: Vec<T> = state.items.drain(..).collect();
        drop(state);
        self.space.notify_all();
        taken
    }

    /// Takes every queued item without waiting (the panic path), if the queue's lock is free now.
    fn try_take_all(&self) -> Vec<T> {
        let mut state = match self.state.try_lock() {
            Ok(state) => state,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return Vec::new(),
        };
        let taken: Vec<T> = state.items.drain(..).collect();
        state.finished = state.finished.saturating_add(pg_model::num::count_u64(taken.len()));
        drop(state);
        self.space.notify_all();
        self.done.notify_all();
        taken
    }

    /// Marks `n` taken items done, waking the flushes that wait for them.
    pub(crate) fn finish(&self, n: usize) {
        let mut state = lock(&self.state);
        state.finished = state.finished.saturating_add(pg_model::num::count_u64(n));
        drop(state);
        self.done.notify_all();
    }

    /// Waits until every item pushed before this call is done, for at most `timeout`. Returns whether it got there.
    pub(crate) fn flush(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.state);
        let target = state.pushed;
        while state.finished < target {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            state = self.done.wait_timeout(state, left).map_or_else(|e| e.into_inner().0, |(guard, _)| guard);
        }
        true
    }

    /// Pushes that had to wait for room, so far.
    pub(crate) fn waits(&self) -> u64 {
        lock(&self.state).waits
    }

    /// Items queued now (not yet taken).
    pub(crate) fn len(&self) -> usize {
        lock(&self.state).items.len()
    }
}

/// The run file, once it exists. Set once, at attach.
static RUN: OnceLock<Run> = OnceLock::new();

/// The writer mutex: held around each write, so the panic path's write does not interleave with the writer's, and guards
/// `torn`.
static WRITER: Mutex<Writer> = Mutex::new(Writer { torn: false });

/// The records on their way to the run file.
static QUEUE: Pipe<Record> = Pipe::new(QUEUE_CAP);

/// Whether the writer thread is running. Until it is (or when it could not be started), a record is written on the
/// emitting thread.
static WRITER_RUNNING: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Set on the writer thread: a record it would queue (none, by design) is written at once, so it never waits on itself.
    static ON_WRITER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The mono time (ms) the write in progress started, or 0 when no write is running. The watchdog reads it.
static WRITE_STARTED: AtomicU64 = AtomicU64::new(0);

/// The write failures: the texts not yet taken by the reporter (bounded by [`FAILURE_CAP`]), and how many there have been.
#[derive(Debug)]
struct Failures {
    texts: Vec<String>,
    count: u64,
}

static FAILURES: Mutex<Failures> = Mutex::new(Failures { texts: Vec::new(), count: 0 });

/// The process's start (ms since 1970), read once: the name of its run file and its fallback file.
static PROCESS_START: OnceLock<u64> = OnceLock::new();

/// Locks `m`, reading through a poisoned lock: a writer that panicked leaves the data as it was.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The process's start in milliseconds since 1970: the wall clock less the process's age, read once.
pub(crate) fn process_start_ms() -> u64 {
    *PROCESS_START.get_or_init(|| {
        let age = pg_model::num::f64_to_u64(pg_platform::clock::process_age_ms().max(0.0));
        pg_platform::clock::unix_now_ms().saturating_sub(age)
    })
}

/// A time as the file names carry it: `YYYYMMDD-HHMMSS-mmm` in UTC.
pub(crate) fn stamp(ms: u64) -> String {
    let days = i64::try_from(ms / DAY_MS).unwrap_or(i64::MAX);
    let (y, m, d) = pg_model::date::civil(days);
    let in_day = ms % DAY_MS;
    let (h, mi, s, milli) = (in_day / 3_600_000, in_day / 60_000 % 60, in_day / 1_000 % 60, in_day % 1_000);
    format!("{y:04}{m:02}{d:02}-{h:02}{mi:02}{s:02}-{milli:03}")
}

/// The time a stamp names, or `None` for text that is not one. The inverse of [`stamp`] (the tests check the round trip;
/// the runtime reads a run's time from its name with [`parse_run_name`]).
#[cfg(test)]
pub(crate) fn parse_stamp(text: &str) -> Option<u64> {
    let parts: Vec<&str> = text.split('-').collect();
    let [date, time, milli] = parts.as_slice() else { return None };
    stamp_parts(date, time, milli)
}

/// The time of the three stamp parts, `YYYYMMDD`, `HHMMSS` and `mmm`.
fn stamp_parts(date: &str, time: &str, milli: &str) -> Option<u64> {
    let field = |text: &str, from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let secs = pg_model::date::wall_clock_seconds(
        field(date, 0, 4)?,
        field(date, 4, 6)?,
        field(date, 6, 8)?,
        field(time, 0, 2)?,
        field(time, 2, 4)?,
        field(time, 4, 6)?,
    )?;
    let secs = u64::try_from(secs).ok()?;
    let milli: u64 = milli.parse().ok()?;
    Some(secs.saturating_mul(1_000).saturating_add(milli))
}

/// The run file's name for a process that started at `start_ms` with `pid`: `<start>-<pid>.log`.
pub(crate) fn run_file_name(start_ms: u64, pid: u32) -> String {
    format!("{}-{pid}.log", stamp(start_ms))
}

/// The start and the pid of a run file's name, or `None` for a name that is not one (the sidecar, a stray file).
pub(crate) fn parse_run_name(name: &str) -> Option<(u64, u32)> {
    let stem = name.strip_suffix(".log")?;
    parse_run_stem(stem)
}

/// The start and the pid of a run's stem (`<start>-<pid>`, the name without its extension).
fn parse_run_stem(stem: &str) -> Option<(u64, u32)> {
    let parts: Vec<&str> = stem.split('-').collect();
    let [date, time, milli, pid] = parts.as_slice() else { return None };
    let pid: u32 = pid.parse().ok()?;
    Some((stamp_parts(date, time, milli)?, pid))
}

/// The folder the run files live in: `<home>/logs`.
pub(crate) fn logs_dir(home: &Path) -> PathBuf {
    home.join("logs")
}

/// The run file, once it exists.
pub(crate) fn run() -> Option<&'static Run> {
    RUN.get()
}

/// The run file's path, once it exists.
pub(crate) fn run_path() -> Option<PathBuf> {
    RUN.get().map(|run| run.path.clone())
}

/// A file beside the run file: `<run>.<ext>` (the trace stream, the stack samples), once the run file exists.
pub(crate) fn side_path(ext: &str) -> Option<PathBuf> {
    RUN.get().map(|run| run.path.with_extension(ext))
}

/// Creates the run file (and its sidecar, held) under `home/logs`, if the home directory exists, and starts the writer
/// thread. A run file that exists already is returned as it is. A missing home is an error: nothing creates a home here.
pub(crate) fn create(home: &Path, start_ms: u64, pid: u32) -> io::Result<&'static Run> {
    if let Some(run) = RUN.get() {
        return Ok(run);
    }
    if !home.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "the data folder does not exist"));
    }
    let logs = logs_dir(home);
    fs::create_dir_all(&logs)?;
    let path = logs.join(run_file_name(start_ms, pid));
    let live = LiveFile::hold(&path.with_extension(SIDECAR_EXT))?;
    let file = append::open(&path)?;
    // Another caller may have created the run file since the check above: then its run stays, and this one is dropped.
    if RUN.set(Run { path, start_ms, file, _live: live }).is_err() {
        tracing::debug!("the run file was created by another caller; this one is not used");
    }
    let run = RUN.get().ok_or_else(|| io::Error::other("the run file was not set"))?;
    start_writer(run);
    Ok(run)
}

/// Starts the writer thread over `run`, once. A thread that can't be started leaves the records written on the emitting
/// threads, as they were before the writer existed.
fn start_writer(run: &'static Run) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("pg-log-writer".to_string()).spawn(move || {
            ON_WRITER.try_with(|flag| flag.set(true)).unwrap_or_default();
            writer_loop(run, &QUEUE);
        });
        if spawned.is_ok() {
            WRITER_RUNNING.store(true, Ordering::SeqCst);
        }
    });
}

/// The writer thread's loop: takes what is queued, serialises each record once into a buffer, and writes the buffer in
/// calls of up to [`BATCH_BYTES`], then marks the records done.
/// The writer thread serves the queue until the process ends: `take_all` waits for the next record, and nothing tells it to
/// stop (a shutdown waits on `finish`, not on the thread). Its return type says so: it never returns.
fn writer_loop(run: &Run, pipe: &Pipe<Record>) -> ! {
    let mut buf: Vec<u8> = Vec::with_capacity(BATCH_BYTES);
    loop {
        let records = pipe.take_all();
        let n = records.len();
        for record in records {
            buf.extend_from_slice(&record.into_line());
            if buf.len() >= BATCH_BYTES {
                write_buffer(run, &mut buf);
            }
        }
        write_buffer(run, &mut buf);
        pipe.finish(n);
    }
}

/// Writes the buffer's lines in one call under the writer mutex, and empties it (keeping its allocation).
fn write_buffer(run: &Run, buf: &mut Vec<u8>) {
    if buf.is_empty() {
        return;
    }
    let mut writer = lock(&WRITER);
    write_once(run, &mut writer, buf);
    drop(writer);
    buf.clear();
}

/// Hands a record to the writer thread, waiting while its queue is full. Before the writer thread runs (or on the writer
/// thread itself) the record is written at once. Nothing is written before the run file exists.
pub(crate) fn write_record(record: Record) {
    let Some(run) = RUN.get() else { return };
    let on_writer = ON_WRITER.try_with(std::cell::Cell::get).unwrap_or(true);
    if WRITER_RUNNING.load(Ordering::SeqCst) && !on_writer {
        QUEUE.push(record);
    } else {
        let line = record.into_line();
        let mut writer = lock(&WRITER);
        write_once(run, &mut writer, &line);
    }
}

/// [`write_record`] for a writer that must not wait for long (the watchdog): when the queue stays full for `timeout`, the
/// record comes back, for the caller to write to the fallback file. Nothing is dropped either way.
pub(crate) fn write_record_within(record: Record, timeout: Duration) -> Result<(), Box<Record>> {
    if RUN.get().is_none() {
        return Ok(());
    }
    if WRITER_RUNNING.load(Ordering::SeqCst) && !ON_WRITER.try_with(std::cell::Cell::get).unwrap_or(true) {
        // Boxed: a record is large, and the error path is the rare one.
        QUEUE.push_within(record, timeout).map_err(Box::new)
    } else {
        write_record(record);
        Ok(())
    }
}

/// Waits until every record queued before this call is in the file, for at most `timeout`. Returns whether it got there
/// (true at once when no writer thread runs: the writes were synchronous).
pub(crate) fn flush(timeout: Duration) -> bool {
    !WRITER_RUNNING.load(Ordering::SeqCst) || QUEUE.flush(timeout)
}

/// How many times an emitter waited for room in the writer's queue, so far (the snapshot reports it).
pub(crate) fn queue_waits() -> u64 {
    QUEUE.waits()
}

/// Records queued for the writer now.
pub(crate) fn queued() -> usize {
    QUEUE.len()
}

/// One `write_all` of `bytes` (whole lines) under the writer mutex. A failure marks the writer torn and is queued for the
/// reporter.
fn write_once(run: &Run, writer: &mut Writer, bytes: &[u8]) {
    let started = pg_span::mono_ms().max(1);
    WRITE_STARTED.store(started, Ordering::SeqCst);
    let result = if writer.torn {
        let mut joined = Vec::with_capacity(bytes.len() + 1);
        joined.push(b'\n');
        joined.extend_from_slice(bytes);
        run.file.write_line(&joined)
    } else {
        run.file.write_line(bytes)
    };
    WRITE_STARTED.store(0, Ordering::SeqCst);
    match result {
        Ok(()) => writer.torn = false,
        Err(error) => {
            writer.torn = true;
            post_failure(format!("writing the run file failed: {error}"));
        }
    }
}

/// Takes the writer mutex, polling `try_lock` until `timeout` runs out (std has no timed lock). The panic path's only.
fn acquire(timeout: Duration) -> Option<MutexGuard<'static, Writer>> {
    let deadline = Instant::now() + timeout;
    loop {
        match WRITER.try_lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => {}
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Writes a panic's line to the run file, synchronously: under the writer mutex when it can be had within 200 ms (else
/// without it: the writer may be the thing that panicked, so a panic never waits for it for long). The records still in the
/// writer's queue are written first, so the file keeps their order and has them even if the process ends with the panic.
/// Nothing is written before the run file exists; the caller then uses the fallback.
pub(crate) fn write_panic_line(line: &[u8]) {
    let Some(run) = RUN.get() else { return };
    let pending: Vec<u8> = QUEUE.try_take_all().into_iter().flat_map(Record::into_line).collect();
    match acquire(Duration::from_millis(200)) {
        Some(mut writer) => {
            if !pending.is_empty() {
                write_once(run, &mut writer, &pending);
            }
            write_once(run, &mut writer, line);
        }
        None => {
            if !pending.is_empty() {
                write_unlocked(&pending);
            }
            write_unlocked(line);
        }
    }
}

/// Writes lines through the run file's handle without the writer mutex: the panic path's write, which must not wait for a
/// writer that may be the thing that panicked. The lines may interleave with a locked writer's, so the caller accepts that.
/// A failure is queued like any other.
fn write_unlocked(line: &[u8]) {
    let Some(run) = RUN.get() else { return };
    let mut file: &std::fs::File = run.file.file();
    if let Err(error) = file.write_all(line) {
        post_failure(format!("writing the run file failed: {error}"));
    }
}

/// The write in progress's start (the mono time in ms), or 0 when no write is running.
pub(crate) fn write_started_ms() -> u64 {
    WRITE_STARTED.load(Ordering::SeqCst)
}

/// Queues a write failure for the reporter. The queue is bounded; later failures are only counted.
pub(crate) fn post_failure(text: String) {
    let mut failures = lock(&FAILURES);
    failures.count = failures.count.saturating_add(1);
    if failures.texts.len() < FAILURE_CAP {
        failures.texts.push(text);
    }
}

/// The write failures queued since the last call, in the order they happened. The reporter (the driver's stderr, the
/// window's notice) calls this; the queue is then empty.
pub fn take_write_failures() -> Vec<String> {
    std::mem::take(&mut lock(&FAILURES).texts)
}

/// Every write failure so far, including those past the queue's cap.
pub(crate) fn failure_count() -> u64 {
    lock(&FAILURES).count
}

/// The fallback file of this process: `<temp>/pg-gallery-fallback/<start>-<pid>.log`.
pub(crate) fn fallback_path() -> PathBuf {
    dirs::temp_folder().join(FALLBACK_DIR).join(run_file_name(process_start_ms(), std::process::id()))
}

/// Appends a line to the fallback file (creating its folder). Used when the run file can't take the record: before
/// attach, after the buffer's deadline, and for the watchdog's own reports (a blocked write, a failed write, a record the
/// full queue did not take in time).
pub(crate) fn write_fallback(line: &[u8]) -> io::Result<()> {
    let path = fallback_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    append::open(&path)?.write_line(line)
}

/// Deletes the fallback files older than [`FALLBACK_RETENTION_MS`], by their modification time (these files are not
/// held open, so the metadata is trusted). Returns how many were removed.
pub(crate) fn sweep_fallback(now_ms: u64) -> usize {
    let dir = dirs::temp_folder().join(FALLBACK_DIR);
    let Ok(entries) = fs::read_dir(&dir) else { return 0 };
    let mut removed = 0;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(modified) = meta.modified() else { continue };
        let Ok(since) = modified.duration_since(UNIX_EPOCH) else { continue };
        let mtime = u64::try_from(since.as_millis()).unwrap_or(u64::MAX);
        if now_ms.saturating_sub(mtime) >= FALLBACK_RETENTION_MS && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// The run files in `logs`, newest first, by name (the stamp leads the name, so name order is time order).
pub(crate) fn run_files_newest_first(logs: &Path) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(logs)?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| parse_run_name(name).is_some())
        .collect();
    names.sort_unstable_by(|a, b| b.cmp(a));
    Ok(names)
}

/// The retention sweep: deletes the dead run files older than [`RETENTION_MS`], never the newest [`KEEP_NEWEST`] and
/// never a file whose sidecar is locked or can't be read. Returns how many were deleted.
pub(crate) fn sweep_runs(logs: &Path, now_ms: u64) -> io::Result<usize> {
    let names = run_files_newest_first(logs)?;
    let mut removed = 0;
    for name in names.iter().skip(KEEP_NEWEST) {
        let Some((start, _pid)) = parse_run_name(name) else { continue };
        if now_ms.saturating_sub(start) < RETENTION_MS {
            continue;
        }
        let log = logs.join(name);
        let sidecar = log.with_extension(SIDECAR_EXT);
        if live::liveness(&sidecar) != Liveness::Dead {
            continue;
        }
        if fs::remove_file(log.as_path()).is_ok() {
            // A sidecar that is already gone is no failure; any other failure is reported with the write failures.
            if let Err(error) = fs::remove_file(sidecar.as_path())
                && error.kind() != io::ErrorKind::NotFound
            {
                post_failure(format!("removing {} failed: {error}", sidecar.display()));
            }
            removed += 1;
        }
    }
    Ok(removed)
}

/// The side-file sweep: keeps the trace and stacks files of the newest [`KEEP_SIDE_FILES`] runs that have one, and deletes
/// the older ones, never `current`'s and never one of a run whose sidecar is locked or can't be read (a live run may be
/// writing it). The run files themselves are left to [`sweep_runs`]. Returns how many files were deleted.
pub(crate) fn sweep_side_files(logs: &Path, current: &Path) -> io::Result<usize> {
    let mut stems: Vec<String> = Vec::new();
    for entry in fs::read_dir(logs)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let stem = name
            .strip_suffix(&format!(".{TRACE_EXT}"))
            .or_else(|| name.strip_suffix(&format!(".{STACKS_EXT}")))
            .filter(|stem| parse_run_stem(stem).is_some());
        if let Some(stem) = stem
            && !stems.iter().any(|seen| seen == stem)
        {
            stems.push(stem.to_string());
        }
    }
    stems.sort_unstable_by(|a, b| b.cmp(a));
    let current_stem = current.file_stem().map(|stem| stem.to_string_lossy().into_owned());
    let mut removed = 0;
    for stem in stems.iter().skip(KEEP_SIDE_FILES) {
        if current_stem.as_deref() == Some(stem.as_str()) {
            continue;
        }
        if live::liveness(&logs.join(format!("{stem}.{SIDECAR_EXT}"))) != Liveness::Dead {
            continue;
        }
        for ext in [TRACE_EXT, STACKS_EXT] {
            if fs::remove_file(logs.join(format!("{stem}.{ext}"))).is_ok() {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

/// The bytes that mark a clean end of a run, as the record writes them.
const SESSION_END_NEEDLE: &[u8] = br#""kind":"session_end""#;

/// The chunk size of the backward scan for a session end.
const SCAN_CHUNK: u64 = 256 * u64::KIB;

/// How far back the scan for a session end reads. A file with no end within it is treated as ended (never claimed).
const SCAN_BUDGET: u64 = u64::GIB;

/// Whether the run file has a `session_end` record, by a chunked scan backward from its end, reading at most
/// [`SCAN_BUDGET`] bytes. A file the scan could not finish in its budget counts as having one.
pub(crate) fn has_session_end(path: &Path) -> io::Result<bool> {
    let len = fs::metadata(path)?.len();
    let floor = len.saturating_sub(SCAN_BUDGET);
    let needle = u64::try_from(SESSION_END_NEEDLE.len()).unwrap_or(u64::MAX);
    let mut end = len;
    while end > floor {
        let start = end.saturating_sub(SCAN_CHUNK).max(floor);
        let (bytes, _) = readers::read_range(path, start, end - start)?;
        if bytes.windows(SESSION_END_NEEDLE.len()).any(|window| window == SESSION_END_NEEDLE) {
            return Ok(true);
        }
        if start == floor {
            break;
        }
        // The next chunk reaches back over the bytes that could hold the needle across the boundary.
        end = start.saturating_add(needle.saturating_sub(1));
    }
    Ok(floor > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;

    use super::super::record::{Kind, Level};

    #[test]
    fn a_stamp_is_utc_to_the_millisecond_and_parses_back() {
        // 1_700_000_000 s is 2023-11-14 22:13:20 UTC.
        assert_eq!(stamp(1_700_000_000_123), "20231114-221320-123");
        for ms in [0, 1_700_000_000_123, 1_800_000_000_999] {
            assert_eq!(parse_stamp(&stamp(ms)), Some(ms));
        }
        assert_eq!(parse_stamp("not-a-stamp-at-all"), None);
    }

    #[test]
    fn a_run_file_name_is_the_stamp_and_the_pid() {
        let name = run_file_name(1_700_000_000_123, 4242);
        assert_eq!(name, "20231114-221320-123-4242.log");
        assert_eq!(parse_run_name(&name), Some((1_700_000_000_123, 4242)));
        assert_eq!(parse_run_name("20231114-221320-123-4242.live"), None, "the sidecar is not a run file");
        assert_eq!(parse_run_name("20231114-221320-123-4242.trace"), None, "nor is the trace stream");
        assert!(!name.contains(':'), "no colons in a Windows name");
    }

    #[test]
    fn the_retention_sweep_keeps_the_newest_live_and_recent_files() {
        let dir = pg_platform::testing::run_folder("scratch_log", "sweep").expect("a scratch folder");
        let logs = logs_dir(&dir);
        fs::create_dir_all(&logs).expect("the logs folder");
        // Twenty-one dead runs in January 2020 (day 1 is the oldest), each with a free sidecar.
        for day in 1..=21u32 {
            let name = format!("202001{day:02}-000000-000-{day}.log");
            fs::write(logs.join(&name), "{}\n").expect("a run file");
            fs::write(logs.join(name.replace(".log", ".live")), "").expect("a free sidecar");
        }
        // One older run whose sidecar is held: it is Live, so it stays however old it is.
        fs::write(logs.join("20191231-000000-000-7.log"), "{}\n").expect("a live run file");
        let held = LiveFile::hold(&logs.join("20191231-000000-000-7.live")).expect("held");
        let now = parse_stamp("20261130-120000-000").expect("a stamp");
        let removed = sweep_runs(&logs, now).expect("the sweep");
        assert_eq!(removed, 1, "only the oldest dead run outside the newest twenty goes");
        assert!(!logs.join("20200101-000000-000-1.log").exists());
        assert!(logs.join("20200102-000000-000-2.log").exists(), "the newest twenty are kept");
        assert!(logs.join("20191231-000000-000-7.log").exists(), "a live run is never deleted");
        drop(held);
    }

    #[test]
    fn the_side_file_sweep_keeps_the_newest_five_runs_and_never_a_live_one() {
        let dir = pg_platform::testing::run_folder("scratch_log", "side-sweep").expect("a scratch folder");
        let logs = logs_dir(&dir);
        fs::create_dir_all(&logs).expect("the logs folder");
        // Eight dead runs with a trace and a stacks file each (day 1 the oldest), and their free sidecars.
        for day in 1..=8u32 {
            let stem = format!("202001{day:02}-000000-000-{day}");
            for ext in [TRACE_EXT, STACKS_EXT, "log"] {
                fs::write(logs.join(format!("{stem}.{ext}")), "x").expect("a side file");
            }
            fs::write(logs.join(format!("{stem}.live")), "").expect("a free sidecar");
        }
        // Day 2 is still held by its process: its files stay.
        let held = LiveFile::hold(&logs.join("20200102-000000-000-2.live")).expect("held");
        let current = logs.join("20200109-000000-000-9.log");
        let removed = sweep_side_files(&logs, &current).expect("the sweep");
        assert_eq!(removed, 4, "days 1 and 3 lose both side files; day 2 is live");
        assert!(!logs.join("20200101-000000-000-1.trace").exists());
        assert!(!logs.join("20200103-000000-000-3.stacks").exists());
        assert!(logs.join("20200102-000000-000-2.trace").exists(), "a live run keeps its trace");
        assert!(logs.join("20200104-000000-000-4.trace").exists(), "the newest five are kept");
        assert!(logs.join("20200101-000000-000-1.log").exists(), "the run files are the other sweep's");
        drop(held);
    }

    #[test]
    fn a_session_end_is_found_by_the_backward_scan() {
        let dir = pg_platform::testing::run_folder("scratch_log", "session-end").expect("a scratch folder");
        let with = dir.join("with.log");
        let without = dir.join("without.log");
        fs::write(&with, "{\"kind\":\"event\"}\n{\"kind\":\"session_end\",\"msg\":\"end\"}\n").expect("a file");
        fs::write(&without, "{\"kind\":\"event\"}\n{\"kind\":\"end\"}\n").expect("a file");
        assert!(has_session_end(&with).expect("a scan"));
        assert!(!has_session_end(&without).expect("a scan"));
    }

    /// A full queue makes the next push wait (counted) until the consumer takes, and nothing is dropped.
    #[test]
    fn a_full_queue_makes_the_emitter_wait_and_drops_nothing() {
        let pipe: Arc<Pipe<u32>> = Arc::new(Pipe::new(2));
        pipe.push(1);
        pipe.push(2);
        let pusher = {
            let pipe = Arc::clone(&pipe);
            std::thread::spawn(move || pipe.push(3))
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while pipe.waits() == 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(pipe.waits(), 1, "the third push waits for room");
        assert_eq!(pipe.len(), 2, "and is not queued past the cap");
        let first = pipe.take_all();
        assert_eq!(first, vec![1, 2]);
        pipe.finish(first.len());
        pusher.join().expect("the waiting push completes once there is room");
        let second = pipe.take_all();
        assert_eq!(second, vec![3], "the waiting item arrives after the others, none dropped");
        pipe.finish(second.len());
        assert!(pipe.flush(Duration::from_secs(1)), "everything pushed is done");
    }

    #[test]
    fn a_push_within_a_bound_gives_its_item_back_when_the_queue_stays_full() {
        let pipe: Pipe<u32> = Pipe::new(1);
        pipe.push(1);
        assert_eq!(pipe.push_within(2, Duration::from_millis(20)), Err(2), "the item comes back for the fallback");
        assert_eq!(pipe.waits(), 1);
        assert_eq!(pipe.take_all(), vec![1], "the queued item is still there, and it is taken here");
        assert_eq!(pipe.push_within(3, Duration::from_millis(20)), Ok(()));
    }

    #[test]
    fn a_flush_waits_for_the_consumer_and_gives_up_at_its_bound() {
        let pipe: Pipe<u32> = Pipe::new(4);
        pipe.push(1);
        assert!(!pipe.flush(Duration::from_millis(10)), "nothing has been taken yet");
        let taken = pipe.take_all();
        pipe.finish(taken.len());
        assert!(pipe.flush(Duration::from_millis(10)));
    }

    /// A run file of its own in a scratch folder, with its sidecar held as a live run's is.
    fn scratch_run(name: &str) -> Run {
        let dir = pg_platform::testing::run_folder("scratch_log", name).unwrap();
        let path = dir.join("run.log");
        let live = LiveFile::hold(&path.with_extension(SIDECAR_EXT)).unwrap();
        let file = append::open(&path).unwrap();
        Run { path, start_ms: 0, file, _live: live }
    }

    /// The writer's loop, fed records on a queue of its own: each record becomes one line, in order, and the flush sees them
    /// done.
    #[test]
    fn the_writer_loop_writes_each_record_as_one_line_in_order() {
        let run: &'static Run = Box::leak(Box::new(scratch_run("writer-loop")));
        let pipe: &'static Pipe<Record> = Box::leak(Box::new(Pipe::new(8)));
        let writer = std::thread::spawn(move || {
            writer_loop(run, pipe);
        });
        // The writer serves the queue for the rest of the test process: dropping its handle detaches it.
        drop(writer);
        for i in 0..20 {
            pipe.push(Record::new(Kind::Event, Level::Info, "pg_test", &format!("n{i}")));
        }
        assert!(pipe.flush(Duration::from_secs(10)), "the writer finishes what was queued");
        let text = std::fs::read_to_string(&run.path).unwrap();
        let msgs: Vec<String> = text
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["msg"].as_str().unwrap().to_string())
            .collect();
        let expected: Vec<String> = (0..20).map(|i| format!("n{i}")).collect();
        assert_eq!(msgs, expected);
    }
}
