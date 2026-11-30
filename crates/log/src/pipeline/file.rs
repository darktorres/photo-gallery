//! The run file: `<home>/logs/<start>-<pid>.log` and its liveness sidecar `<start>-<pid>.live`, plus the writer that appends
//! each record to it, the fallback file under the platform's temp folder, and the retention sweep.
//!
//! The run file is created with the first write (at attach), and only when the home directory already exists: a missing
//! home is never fabricated. Writes take a short mutex that orders the lines and guards the `torn` flag (a write that
//! failed part-way leaves a partial line, so the next write starts with a newline). A writer that can't take the mutex
//! within 50 ms appends to a fixed ring of 4096 records instead, and the next writer that gets the mutex drains it. The
//! watchdog reads the start of the write in progress, so a write that runs past five seconds can be reported to the
//! fallback file, which lives on the temp folder (usually another volume). Write failures are queued for whoever reports
//! them. Nothing here emits a `tracing` event: a failure is queued, and the watchdog and the install module report it.

use std::collections::VecDeque;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use pg_platform::append::{self, AppendFile};
use pg_platform::dirs;
use pg_platform::live::{self, LiveFile, Liveness};
use pg_platform::readers;
use serde_json::json;

use super::record::{Kind, Level, Record};

/// The folder under the temp folder that holds the fallback files.
pub(crate) const FALLBACK_DIR: &str = "pg-gallery-fallback";

/// The overflow ring's capacity, in records.
const RING_CAP: usize = 4096;

/// How long a writer waits for the mutex before it appends to the ring instead.
const CONTENTION: Duration = Duration::from_millis(50);

/// How many write failures are kept for the reporter; later ones are counted only.
const FAILURE_CAP: usize = 64;

/// The run files kept whatever their age: the newest this many are never deleted.
pub(crate) const KEEP_NEWEST: usize = 20;

/// A dead run file older than this is deleted by the retention sweep.
pub(crate) const RETENTION_MS: u64 = 90 * 24 * 3_600 * 1_000;

/// A fallback file older than this is deleted by the sweep at install.
pub(crate) const FALLBACK_RETENTION_MS: u64 = 7 * 24 * 3_600 * 1_000;

/// Milliseconds in a day.
const DAY_MS: u64 = 86_400_000;

/// The sidecar's extension, after the run file's.
const SIDECAR_EXT: &str = "live";

/// The run file once it exists: its path, the process's start, the held append handle and the liveness lock.
pub(crate) struct Run {
    /// The run file's path.
    pub(crate) path: PathBuf,
    /// The process's start (ms since 1970), as the file name and the session record carry it.
    pub(crate) start_ms: u64,
    /// The append handle every writer writes through (the panic path writes through its `&File` without the mutex).
    pub(crate) file: AppendFile,
    /// The sidecar's lock: held for the process's life, so the file reads as live to other processes.
    _live: LiveFile,
}

/// The state the writer mutex guards: whether the last write left a partial line.
pub(crate) struct Writer {
    /// True after a write failed: the next write starts with a newline, so its record is not joined to the partial line.
    torn: bool,
}

/// The overflow ring: records that a contended writer could not write, oldest first, and how many were dropped.
struct Ring {
    /// The queued lines (each a whole record with its newline).
    lines: VecDeque<Vec<u8>>,
    /// Records dropped because the ring was full (the oldest go first).
    dropped: u64,
}

/// The run file, once it exists. Set once, at attach.
static RUN: OnceLock<Run> = OnceLock::new();

/// The writer mutex: orders the lines and guards `torn`.
static WRITER: Mutex<Writer> = Mutex::new(Writer { torn: false });

/// The overflow ring. Its lock is held only to push or take lines, never for a write.
static RING: Mutex<Ring> = Mutex::new(Ring { lines: VecDeque::new(), dropped: 0 });

/// The mono time (ms) the write in progress started, or 0 when no write is running. The watchdog reads it.
static WRITE_STARTED: AtomicU64 = AtomicU64::new(0);

/// The write failures not yet taken by the reporter (bounded by [`FAILURE_CAP`]).
static FAILURES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Every write failure so far, including the ones past the cap.
static FAILURE_COUNT: AtomicU64 = AtomicU64::new(0);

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
    let parts: Vec<&str> = name.split('-').collect();
    let [date, time, milli, rest] = parts.as_slice() else { return None };
    let pid: u32 = rest.strip_suffix(".log")?.parse().ok()?;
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

/// Creates the run file (and its sidecar, held) under `home/logs`, if the home directory exists. A run file that exists
/// already is returned as it is. A missing home is an error: nothing creates a home here.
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
    let _ = RUN.set(Run { path, start_ms, file, _live: live });
    RUN.get().ok_or_else(|| io::Error::other("the run file was not set"))
}

/// Writes one whole record line to the run file, in order with the other writers. A writer that can't take the mutex
/// within [`CONTENTION`] queues the line on the ring instead. Nothing is written before the run file exists.
pub(crate) fn write_line(line: &[u8]) {
    let Some(run) = RUN.get() else { return };
    write_line_to(run, line);
}

/// [`write_line`] on the run file `run`: a writer that gets the mutex drains the ring first, then writes its line;
/// one that can't get it within [`CONTENTION`] queues its line on the ring.
fn write_line_to(run: &Run, line: &[u8]) {
    match acquire(CONTENTION) {
        Some(mut writer) => {
            drain(run, &mut writer);
            write_once(run, &mut writer, line);
        }
        None => push_ring(line),
    }
}

/// Takes the writer mutex, polling `try_lock` until `timeout` runs out (std has no timed lock).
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

/// Writes the ring's lines, then a note of how many were dropped, under the writer mutex the caller holds.
fn drain(run: &Run, writer: &mut Writer) {
    let (lines, dropped) = {
        let mut ring = lock(&RING);
        let lines: Vec<Vec<u8>> = ring.lines.drain(..).collect();
        (lines, std::mem::take(&mut ring.dropped))
    };
    for line in &lines {
        write_once(run, writer, line);
    }
    if dropped > 0 {
        let mut note = Record::new(Kind::Event, Level::Warn, "pg_log::writer", "log records dropped under contention");
        note.fields.insert("dropped".to_string(), json!(dropped));
        write_once(run, writer, &note.to_line());
    }
}

/// Queues a line the contended writer could not write. Drops the oldest when the ring is full, and counts it.
fn push_ring(line: &[u8]) {
    let mut ring = lock(&RING);
    if ring.lines.len() >= RING_CAP {
        ring.lines.pop_front();
        ring.dropped = ring.dropped.saturating_add(1);
    }
    ring.lines.push_back(line.to_vec());
}

/// One `write_all` of a line under the writer mutex. A failure marks the writer torn and is queued for the reporter.
fn write_once(run: &Run, writer: &mut Writer, line: &[u8]) {
    let mut bytes = Vec::with_capacity(line.len() + 1);
    if writer.torn {
        bytes.push(b'\n');
    }
    bytes.extend_from_slice(line);
    WRITE_STARTED.store(pg_span::mono_ms().max(1), Ordering::SeqCst);
    let result = run.file.write_line(&bytes);
    WRITE_STARTED.store(0, Ordering::SeqCst);
    match result {
        Ok(()) => writer.torn = false,
        Err(error) => {
            writer.torn = true;
            post_failure(format!("writing the run file failed: {error}"));
        }
    }
}

/// Writes a panic's line to the run file: under the writer mutex when it can be had within 200 ms, else without it (the
/// writer may be the thing that panicked, so a panic never waits for it for long). Nothing is written before the run file
/// exists; the caller then uses the fallback.
pub(crate) fn write_panic_line(line: &[u8]) {
    let Some(run) = RUN.get() else { return };
    match acquire(Duration::from_millis(200)) {
        Some(mut writer) => write_once(run, &mut writer, line),
        None => write_unlocked(line),
    }
}

/// Writes a line through the run file's handle without the writer mutex: the panic path's write, which must not wait for
/// a writer that may be the thing that panicked. The line may interleave with a locked writer's line, so the caller
/// accepts that. A failure is queued like any other.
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
    FAILURE_COUNT.fetch_add(1, Ordering::SeqCst);
    let mut failures = lock(&FAILURES);
    if failures.len() < FAILURE_CAP {
        failures.push(text);
    }
}

/// The write failures queued since the last call, in the order they happened. The reporter (the driver's stderr, the
/// window's notice) calls this; the queue is then empty.
pub fn take_write_failures() -> Vec<String> {
    std::mem::take(&mut *lock(&FAILURES))
}

/// Every write failure so far, including those past the queue's cap.
pub(crate) fn failure_count() -> u64 {
    FAILURE_COUNT.load(Ordering::SeqCst)
}

/// The fallback file of this process: `<temp>/pg-gallery-fallback/<start>-<pid>.log`.
pub(crate) fn fallback_path() -> PathBuf {
    dirs::temp_folder().join(FALLBACK_DIR).join(run_file_name(process_start_ms(), std::process::id()))
}

/// Appends a line to the fallback file (creating its folder). Used when the run file can't take the record: before
/// attach, after the buffer's deadline, and for the watchdog's own reports (a blocked write, a failed write).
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
            let _ = fs::remove_file(sidecar.as_path());
            removed += 1;
        }
    }
    Ok(removed)
}

/// The bytes that mark a clean end of a run, as the record writes them.
const SESSION_END_NEEDLE: &[u8] = br#""kind":"session_end""#;

/// The chunk size of the backward scan for a session end.
const SCAN_CHUNK: u64 = 256 * 1024;

/// How far back the scan for a session end reads. A file with no end within it is treated as ended (never claimed).
const SCAN_BUDGET: u64 = 1 << 30;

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
        assert!(!name.contains(':'), "no colons in a Windows name");
    }

    #[test]
    fn the_retention_sweep_keeps_the_newest_live_and_recent_files() {
        let dir = pg_testkit::run_folder("scratch_log", "sweep").expect("a scratch folder");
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
    fn a_session_end_is_found_by_the_backward_scan() {
        let dir = pg_testkit::run_folder("scratch_log", "session-end").expect("a scratch folder");
        let with = dir.join("with.log");
        let without = dir.join("without.log");
        fs::write(&with, "{\"kind\":\"event\"}\n{\"kind\":\"session_end\",\"msg\":\"end\"}\n").expect("a file");
        fs::write(&without, "{\"kind\":\"event\"}\n{\"kind\":\"end\"}\n").expect("a file");
        assert!(has_session_end(&with).expect("a scan"));
        assert!(!has_session_end(&without).expect("a scan"));
    }

    /// The tests that use the process-wide writer mutex and overflow ring take this, one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    /// An empty ring with no drops counted: the tests that fill it start from here, so their counts are their own.
    fn clear_ring() {
        let mut ring = lock(&RING);
        ring.lines.clear();
        ring.dropped = 0;
    }

    /// A run file of its own in a scratch folder, with its sidecar held as a live run's is.
    fn scratch_run(name: &str) -> Run {
        let dir = pg_testkit::run_folder("scratch_log", name).unwrap();
        let path = dir.join("run.log");
        let live = LiveFile::hold(&path.with_extension(SIDECAR_EXT)).unwrap();
        let file = append::open(&path).unwrap();
        Run { path, start_ms: 0, file, _live: live }
    }

    #[test]
    fn a_contended_writer_queues_its_line_and_the_next_writer_drains_it_first() {
        let _serial = lock(&SERIAL);
        clear_ring();
        let run = scratch_run("contention");
        let held = lock(&WRITER);
        write_line_to(&run, b"queued\n");
        assert_eq!(lock(&RING).lines.len(), 1, "the writer that could not take the mutex queued its line");
        drop(held);
        write_line_to(&run, b"direct\n");
        assert_eq!(lock(&RING).lines.len(), 0, "the next writer drained the ring");
        let text = std::fs::read_to_string(&run.path).unwrap();
        assert_eq!(text, "queued\ndirect\n", "the queued line is written before the next writer's line");
    }

    #[test]
    fn a_full_ring_drops_its_oldest_record_and_the_drain_says_how_many() {
        let _serial = lock(&SERIAL);
        clear_ring();
        let run = scratch_run("ring-drop");
        for i in 0..=RING_CAP {
            push_ring(format!("line {i}\n").as_bytes());
        }
        assert_eq!(lock(&RING).lines.len(), RING_CAP, "the ring is capped");
        assert_eq!(lock(&RING).dropped, 1, "the oldest record was dropped and counted");
        write_line_to(&run, b"after\n");
        let text = std::fs::read_to_string(&run.path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.first(), Some(&"line 1"), "the oldest queued line is gone, the rest keep their order");
        assert!(lines.get(RING_CAP).is_some_and(|line| line.contains("\"dropped\":1")), "the drain notes the drop");
        assert_eq!(lines.last(), Some(&"after"), "the writer's own line comes last");
        assert_eq!(lines.len(), RING_CAP + 2);
    }
}
