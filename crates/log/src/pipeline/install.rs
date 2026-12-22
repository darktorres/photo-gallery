//! The install: the one global subscriber, the buffer that holds records until the run file can be made, the attach that
//! makes it, the shutdown and the claim of a dead run's session end.
//!
//! The state is one `Mutex<Option<State>>` with three phases. `Buffering` holds records until [`attach`] (or, with
//! [`Attach::Later`], a 60-second deadline, or 10 000 records). `Attached` writes each record to the run file as it comes.
//! `Detached` (after the buffer's deadline or overflow, or [`Attach::Never`]) drops info and debug records and sends
//! warnings and errors to the fallback file. A record submitted while an attach makes the run file is buffered like the ones
//! before it (the state is free meanwhile); one submitted while the attach writes the buffer out waits for the state lock, so
//! the buffer is flushed before any later record is written. Once attached, a record goes straight to the writer's
//! queue without the state lock (the `ATTACHED` flag is set last, under the lock, so nothing overtakes the buffer). Nothing
//! inside `attach` or `shutdown` emits a `tracing` event: their records are made directly and written.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use pg_platform::append;
use pg_platform::live;
use pg_platform::readers;
use serde_json::json;
use tracing_subscriber::layer::{Identity, Layer, SubscriberExt};
use tracing_subscriber::{EnvFilter, Registry, reload};

use super::file::{self, lock};
use super::filter::{self, Floor, Union};
use super::layer::{self, FileLayer, exit_hook};
use super::panic;
use super::record::{Kind, Level, Record};

/// The most records held before the attach. Past this the buffer is dropped and the state is `Detached`.
const BUFFER_CAP: usize = 10_000;

/// How long a buffer waits for an attach under [`Attach::Later`], in milliseconds.
const LATE_DEADLINE_MS: u64 = 60_000;

/// The longest [`shutdown`] waits for the restart pass, in milliseconds. The pass is a sweep of the run files and a few
/// marks, so a healthy folder finishes well inside this: a command that exits right after its work then still lets the
/// pass mark the dead runs. The bound keeps a slow folder or a stuck disk from holding the process's exit; a pass still
/// running at the bound is left to the next start, as it was before the wait.
pub(super) const SHUTDOWN_WAIT_MS: u64 = 2_000;

/// The longest [`shutdown`] waits for the writer thread to write the records queued before the session's end. A healthy
/// disk writes them in milliseconds; the bound keeps a stuck disk from holding the process's exit (the watchdog has then
/// reported the blocked write to the fallback file).
const FLUSH_WAIT_MS: u64 = 5_000;

/// Set once the run file is attached and its buffer written: a record then goes to the writer's queue without the state
/// lock.
static ATTACHED: AtomicBool = AtomicBool::new(false);

/// When the run file can be made, as the caller knows it. The buffer holds the records until then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attach {
    /// The caller attaches at once (the home is known to exist, or is about to be made). The buffer has no deadline; the
    /// record count still bounds it.
    Now,
    /// The caller may attach late (a command that opens a home after other work). The buffer gives up after 60 seconds
    /// or 10 000 records, and the records after that go to the fallback file.
    Later,
    /// The caller never attaches here (a read-only tool, a build step). Nothing is buffered: the records go to the fallback
    /// file when they are warnings or errors, and are dropped otherwise.
    Never,
}

/// The state of the log's install: what the records are doing now.
struct State {
    /// The build, as the session record carries it.
    about: String,
    /// The current phase.
    phase: Phase,
}

/// The phase of the log.
enum Phase {
    /// Records wait for the attach. The deadline (ms, monotonic) is set only under [`Attach::Later`].
    Buffering { buf: Vec<Record>, deadline: Option<u64> },
    /// The run file exists: records are written to it.
    Attached,
    /// The run file will not be made by this process's buffer: warnings go to the fallback, the rest are counted.
    Detached { dropped: u64 },
}

/// Where a record goes once the state has decided.
enum Out {
    /// The run file, through the writer's queue. Boxed: a record is large beside a fallback line.
    Main(Box<Record>),
    /// The fallback file, for a record the run file won't take (its line, written at once).
    Fallback(Vec<u8>),
}

/// The install's state. `None` until [`install_with_stderr`] runs; records before it are dropped (nothing logs there).
static STATE: std::sync::Mutex<Option<State>> = std::sync::Mutex::new(None);

/// Held by an [`attach`] from its first look at the state to its end. Taken before [`STATE`], which is free while the run
/// file is made.
static ATTACHING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Installs the global subscriber once, under `Once`: the layer stack, the panic hook, the watchdog thread and the
/// `log` bridge. A second call does nothing.
static INSTALL: Once = Once::new();

/// The layer stack's type for a stderr layer `L`: the optional stderr layer on the registry, then the file layer on top.
type Stack<L> = tracing_subscriber::layer::Layered<Option<L>, Registry>;

/// The phase a log starts in, for its attach mode at `now` (ms, monotonic): `Now` buffers with no deadline, `Later` buffers
/// until `now` plus [`LATE_DEADLINE_MS`], and `Never` starts detached (nothing is buffered).
fn initial_phase(attach: Attach, now: u64) -> Phase {
    match attach {
        Attach::Now => Phase::Buffering { buf: Vec::new(), deadline: None },
        Attach::Later => Phase::Buffering { buf: Vec::new(), deadline: Some(now.saturating_add(LATE_DEADLINE_MS)) },
        Attach::Never => Phase::Detached { dropped: 0 },
    }
}

/// Installs the log with no stderr layer. See [`install_with_stderr`].
pub(super) fn install(about: &str, attach: Attach) {
    install_with_stderr::<Identity>(about, attach, None);
}

/// Installs the log: the global subscriber (the file layer behind the floor and `PG_LOG`, and `stderr` if given), the
/// `log` bridge, the panic hook, the pulse exit hook and the watchdog thread. Runs once; a second call does nothing.
///
/// `about` is the build's description, as the session record carries it. `attach` says when the run file can be made
/// (see [`Attach`]). `stderr` is the driver's optional stderr layer (events only; the driver builds it with its own filter).
pub(super) fn install_with_stderr<L>(about: &str, attach: Attach, stderr: Option<L>)
where
    L: Layer<Registry> + Send + Sync + 'static,
{
    let mut installed = false;
    INSTALL.call_once(|| installed = true);
    if !installed {
        return;
    }
    let phase = initial_phase(attach, pg_span::mono_ms());
    *lock(&STATE) = Some(State { about: about.to_string(), phase });

    let directives =
        pg_env::read(pg_env::Var::Log).map(|value| value.to_string_lossy().into_owned()).unwrap_or_default();
    // An invalid directive discards the whole string: the floor alone is in force, and the warning waits for the attach.
    let (env, parse_error) = match filter::build(&directives) {
        Ok(env) => (env, None),
        Err(error) => (EnvFilter::default(), Some(error)),
    };
    let in_force = if parse_error.is_some() { "" } else { directives.as_str() };
    filter::set_in_force(in_force);
    filter::apply_levels(env.max_level_hint());
    if let Some(error) = parse_error {
        let mut record =
            Record::new(Kind::Event, Level::Warn, "pg_log::filter", "PG_LOG is not valid: the floor is in force");
        record.fields.extend([("error".to_string(), json!(error)), ("directives".to_string(), json!(directives))]);
        submit(record);
    }

    // The layer's records are routed here (see `layer::set_submit`), before the subscriber takes its first one.
    layer::set_submit(submit);
    let (env_layer, handle) = reload::Layer::<EnvFilter, Stack<L>>::new(env);
    filter::install_control(handle);
    let union = Union::<Stack<L>> { floor: Floor, env: env_layer };
    let file = <FileLayer as Layer<Stack<L>>>::with_filter(FileLayer, union);
    let subscriber = tracing_subscriber::registry().with(stderr).with(file);
    // Another default already set (a test harness): this process keeps it, and the log stays unattached.
    if let Err(error) = tracing::subscriber::set_global_default(subscriber) {
        let mut record = Record::new(
            Kind::Event,
            Level::Warn,
            "pg_log::install",
            "a tracing subscriber was already set: the log gets no tracing events",
        );
        record.fields.extend([("error".to_string(), json!(error.to_string()))]);
        submit(record);
    }
    if let Err(error) = tracing_log::LogTracer::init() {
        let mut record = Record::new(
            Kind::Event,
            Level::Warn,
            "pg_log::install",
            "a log crate logger was already set: its records are not routed",
        );
        record.fields.extend([("error".to_string(), json!(error.to_string()))]);
        submit(record);
    }
    pg_span::set_exit_hook(exit_hook);
    panic::install_hook();
    // The thread CPU clock calibrates itself on its first call (about 10 ms on Windows): done here, once, rather than in
    // the first span's enter. A clock that does not read leaves the spans' CPU time out, so that is recorded.
    if pg_platform::process::current_thread_cpu_ns().is_none() {
        submit(Record::new(
            Kind::Event,
            Level::Debug,
            "pg_log::install",
            "the thread CPU clock is not read here: the spans' CPU time is left out",
        ));
    }
}

/// Attaches the log to `home`: creates the run file under `home/logs` (the home must exist), writes the session record as its
/// first line, then the buffered records (each with its own time), then a warning with the count of records dropped before
/// the attach, if any. Idempotent: an attached
/// log returns `Ok` at once. An error (no home, or the file can't be made) leaves the buffer as it was, so a later attach
/// can still flush it. The first successful attach also starts the background pass (the retention sweep and the restart
/// story) on its own thread, so the pass does not wait for the watchdog's tick.
///
/// The file is made with the state free: a data folder on a drive that is slow to answer holds up the attach, and no thread
/// that logs meanwhile. Two attaches at once go one after the other.
pub(super) fn attach(home: &Path) -> io::Result<()> {
    let attaching = lock(&ATTACHING);
    match lock(&STATE).as_ref() {
        None => return Err(io::Error::other("the log is not installed")),
        Some(state) if matches!(state.phase, Phase::Attached) => return Ok(()),
        Some(_) => {}
    }
    let start_ms = file::process_start_ms();
    let pid = std::process::id();
    let run = file::create(home, start_ms, pid)?;
    let mut guard = lock(&STATE);
    let Some(state) = guard.as_mut() else {
        return Err(io::Error::other("the log is not installed"));
    };
    let previous = std::mem::replace(&mut state.phase, Phase::Attached);
    let (buffered, dropped) = match previous {
        Phase::Buffering { buf, .. } => (buf, 0),
        Phase::Detached { dropped } => (Vec::new(), dropped),
        Phase::Attached => (Vec::new(), 0),
    };
    // The session record is the run file's first write; the buffered records follow it, each with its own time.
    file::write_record(session_record(&state.about, home, pid, run.start_ms));
    for record in buffered {
        file::write_record(record);
    }
    if dropped > 0 {
        let mut record = Record::new(Kind::Event, Level::Warn, "pg_log::session", "log records dropped before attach");
        record.fields.extend([("dropped".to_string(), json!(dropped))]);
        file::write_record(record);
    }
    ATTACHED.store(true, Ordering::SeqCst);
    drop(guard);
    drop(attaching);
    Ok(())
}

/// The session record: the build, the data folder, the process, its creation time, the start, the local UTC offset and
/// the record schema ([`super::record::SCHEMA`]).
fn session_record(about: &str, home: &Path, pid: u32, process_start_ms: u64) -> Record {
    let mut record = Record::new(Kind::Session, Level::Info, "pg_log::session", "session");
    record.fields.extend([
        ("schema".to_string(), json!(super::record::SCHEMA)),
        ("build".to_string(), json!(about)),
        ("data_folder".to_string(), json!(home.display().to_string())),
        ("pid".to_string(), json!(pid)),
        ("process_created_ms".to_string(), json!(process_start_ms)),
        ("start_ms".to_string(), json!(pg_platform::clock::unix_now_ms())),
        ("utc_offset_min".to_string(), json!(i64::from(pg_platform::clock::utc_offset_minutes()))),
    ]);
    record
}

/// Ends the run cleanly: writes the `session_end` record (the run then has an end, and records may still follow it), and
/// waits (for at most [`FLUSH_WAIT_MS`]) until the writer thread has written it and everything queued before it. An
/// unattached buffer is dropped, except its warnings and errors, which go to the fallback file. Call it once, at exit.
///
/// The public `shutdown` (pipeline/mod.rs) then waits for the restart pass, for at most `SHUTDOWN_WAIT_MS`. This function
/// releases the state's lock before it returns, which the wait needs: the pass submits its warnings through that lock.
pub(super) fn shutdown() {
    let attached = {
        let mut guard = lock(&STATE);
        let Some(state) = guard.as_mut() else { return };
        if matches!(state.phase, Phase::Attached) {
            file::write_record(Record::new(Kind::SessionEnd, Level::Info, "pg_log::session", "session end"));
            true
        } else {
            if matches!(state.phase, Phase::Buffering { .. }) {
                let outs = state.detach();
                write_outs(outs);
            }
            false
        }
    };
    if attached && !file::flush(Duration::from_millis(FLUSH_WAIT_MS)) {
        file::post_failure("the run file's last writes did not finish within the exit wait".to_string());
    }
}

/// Waits until the records submitted so far are in the run file, for at most `bound` (the writer thread writes them in
/// order). Returns whether they are. For a reader in the same process (a test, the restart pass's own checks).
pub(super) fn flush(bound: Duration) -> bool {
    file::flush(bound)
}

/// Records that a dead run ended without its session end, by appending `session_end` with `died` set. Only the caller that
/// wins the run's sidecar claim appends it, and only if the run has no session end yet; a live run is never claimed. Returns
/// `true` when this call appended the mark. A run whose last line is torn gets a newline first.
pub fn session_end_died(run_file: &Path) -> io::Result<bool> {
    let Some(claim) = live::claim_dead(&run_file.with_extension("live"))? else {
        return Ok(false);
    };
    if file::has_session_end(run_file)? {
        return Ok(false);
    }
    let mut line = Vec::new();
    if needs_newline(run_file)? {
        line.push(b'\n');
    }
    let mut record = Record::new(Kind::SessionEnd, Level::Info, "pg_log::session", "session end (died)");
    record.fields.extend([("died".to_string(), json!(true))]);
    line.extend_from_slice(&record.to_line());
    append::open(run_file)?.write_line(&line)?;
    // The claim is held until the mark is written: releasing it is the effect.
    drop(claim);
    Ok(true)
}

/// Whether a file's last byte is not a newline (a torn last line).
fn needs_newline(path: &Path) -> io::Result<bool> {
    let len = fs::metadata(path)?.len();
    if len == 0 {
        return Ok(false);
    }
    let (bytes, _) = readers::read_range(path, len - 1, 1)?;
    Ok(bytes.first() != Some(&b'\n'))
}

/// Routes a record: written to the run file when attached, buffered until the attach, or sent to the fallback or counted
/// when detached. Once attached the record goes to the writer's queue without the state lock; otherwise the writes happen
/// after the state lock is released.
pub(crate) fn submit(record: Record) {
    if ATTACHED.load(Ordering::SeqCst) {
        file::write_record(record);
        return;
    }
    let outs = {
        let mut guard = lock(&STATE);
        match guard.as_mut() {
            Some(state) => state.route(record, pg_span::mono_ms()),
            None => return,
        }
    };
    write_outs(outs);
}

/// Applies the buffer's deadline at `now` (the watchdog's tick calls it): an overdue buffer detaches.
pub(crate) fn expire(now: u64) {
    let outs = {
        let mut guard = lock(&STATE);
        match guard.as_mut() {
            Some(state) => state.expire(now),
            None => return,
        }
    };
    write_outs(outs);
}

/// Routes a record from a thread that must not wait long for the writer's queue (the watchdog): attached, the record is
/// queued unless the queue stays full for `bound`, and then it goes to the fallback file instead (it is not dropped, and the
/// watchdog keeps ticking, so it can report the blocked write). Otherwise as [`submit`].
pub(crate) fn submit_within(record: Record, bound: Duration) {
    if !ATTACHED.load(Ordering::SeqCst) {
        submit(record);
        return;
    }
    if let Err(record) = file::write_record_within(record, bound)
        && let Err(error) = file::write_fallback(&(*record).into_line())
    {
        file::post_failure(format!("fallback file: {error}"));
    }
}

/// Writes the records the state decided on. A fallback write that fails is reported through the write-failure queue.
fn write_outs(outs: Vec<Out>) {
    for out in outs {
        match out {
            Out::Main(record) => file::write_record(*record),
            Out::Fallback(line) => {
                if let Err(error) = file::write_fallback(&line) {
                    file::post_failure(format!("fallback file: {error}"));
                }
            }
        }
    }
}

impl State {
    /// Routes one record at `now`, and returns the lines to write.
    fn route(&mut self, record: Record, now: u64) -> Vec<Out> {
        let mut outs = self.expire(now);
        let full = matches!(&self.phase, Phase::Buffering { buf, .. } if buf.len() >= BUFFER_CAP);
        if full {
            outs.extend(self.detach());
        }
        match &mut self.phase {
            Phase::Attached => outs.push(Out::Main(Box::new(record))),
            Phase::Buffering { buf, .. } => buf.push(record),
            Phase::Detached { dropped } => {
                if record.level <= Level::Warn {
                    outs.push(Out::Fallback(record.to_line()));
                } else {
                    *dropped = dropped.saturating_add(1);
                }
            }
        }
        outs
    }

    /// Detaches an overdue buffer at `now`.
    fn expire(&mut self, now: u64) -> Vec<Out> {
        let overdue = matches!(&self.phase, Phase::Buffering { deadline: Some(due), .. } if now >= *due);
        if overdue { self.detach() } else { Vec::new() }
    }

    /// Moves a buffering log to `Detached`: its warnings and errors go to the fallback, and the count of all of them is
    /// the dropped count a late attach reports. Other phases are left as they are.
    fn detach(&mut self) -> Vec<Out> {
        match std::mem::replace(&mut self.phase, Phase::Detached { dropped: 0 }) {
            Phase::Buffering { buf, .. } => {
                let outs: Vec<Out> = buf
                    .iter()
                    .filter(|record| record.level <= Level::Warn)
                    .map(|record| Out::Fallback(record.to_line()))
                    .collect();
                self.phase = Phase::Detached { dropped: pg_model::num::count_u64(buf.len()) };
                outs
            }
            other => {
                self.phase = other;
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(phase: Phase) -> State {
        State { about: "test".to_string(), phase }
    }

    fn info(msg: &str) -> Record {
        Record::new(Kind::Event, Level::Info, "pg_scan", msg)
    }

    fn warn(msg: &str) -> Record {
        Record::new(Kind::Event, Level::Warn, "pg_scan", msg)
    }

    fn fallback_lines(outs: &[Out]) -> usize {
        outs.iter().filter(|out| matches!(out, Out::Fallback(_))).count()
    }

    #[test]
    fn a_buffering_log_holds_records_until_it_is_attached() {
        let mut s = state(Phase::Buffering { buf: Vec::new(), deadline: None });
        assert!(s.route(info("a"), 0).is_empty(), "nothing is written before the attach");
        assert!(s.route(warn("b"), 0).is_empty());
        match &s.phase {
            Phase::Buffering { buf, .. } => assert_eq!(buf.len(), 2),
            _ => panic!("the log still buffers"),
        }
    }

    #[test]
    fn an_attached_log_writes_each_record_to_the_run_file() {
        let mut s = state(Phase::Attached);
        let outs = s.route(info("a"), 0);
        assert!(matches!(outs.as_slice(), [Out::Main(record)] if record.msg == "a"));
    }

    #[test]
    fn a_late_buffer_past_its_deadline_detaches_and_warnings_go_to_the_fallback() {
        let mut s = state(Phase::Buffering { buf: vec![info("kept?"), warn("kept")], deadline: Some(100) });
        assert!(s.route(info("early"), 50).is_empty(), "before the deadline the record is buffered");
        let outs = s.route(info("late"), 150);
        assert_eq!(fallback_lines(&outs), 1, "the buffered warning goes to the fallback");
        match &s.phase {
            // Three buffered (the early record included) and the late one, which arrives detached and is counted.
            Phase::Detached { dropped } => assert_eq!(*dropped, 4, "every record not kept counts as dropped"),
            _ => panic!("the overdue buffer is detached"),
        }
    }

    #[test]
    fn a_detached_log_drops_info_and_sends_warnings_to_the_fallback() {
        let mut s = state(Phase::Detached { dropped: 0 });
        assert!(s.route(info("quiet"), 0).is_empty());
        assert_eq!(fallback_lines(&s.route(warn("loud"), 0)), 1);
        assert_eq!(fallback_lines(&s.route(Record::new(Kind::Event, Level::Error, "pg_scan", "e"), 0)), 1);
        match &s.phase {
            Phase::Detached { dropped } => assert_eq!(*dropped, 1),
            _ => panic!("still detached"),
        }
    }

    #[test]
    fn a_buffer_past_the_record_cap_detaches_and_the_new_record_is_counted() {
        let mut buf = Vec::new();
        for i in 0..BUFFER_CAP {
            buf.push(info(&format!("{i}")));
        }
        let mut s = state(Phase::Buffering { buf, deadline: None });
        let outs = s.route(info("one too many"), 0);
        assert!(outs.is_empty(), "no warning in the buffer, so nothing goes to the fallback");
        let expected = pg_model::num::count_u64(BUFFER_CAP) + 1;
        assert!(matches!(s.phase, Phase::Detached { dropped } if dropped == expected));
    }

    #[test]
    fn detaching_drops_the_unattached_buffer_but_keeps_its_warnings_for_the_fallback() {
        let mut s = state(Phase::Buffering { buf: vec![info("i"), warn("w"), info("i2")], deadline: None });
        let outs = s.detach();
        assert_eq!(fallback_lines(&outs), 1);
        assert!(matches!(s.phase, Phase::Detached { dropped: 3 }));
    }

    #[test]
    fn the_session_record_carries_the_build_the_folder_and_the_process() {
        let record = session_record("build 1", Path::new("D:/data"), 4242, 1_700_000_000_000);
        assert_eq!(record.kind, Kind::Session);
        assert_eq!(record.fields["schema"], json!(2), "the record schema is version 2");
        assert_eq!(record.fields["build"], json!("build 1"));
        assert_eq!(record.fields["pid"], json!(4242));
        assert!(record.fields.contains_key("utc_offset_min"));
    }

    #[test]
    fn each_attach_mode_starts_in_its_own_phase() {
        assert!(matches!(initial_phase(Attach::Now, 5), Phase::Buffering { deadline: None, .. }));
        assert!(matches!(initial_phase(Attach::Later, 5), Phase::Buffering { deadline: Some(60_005), .. }));
        assert!(matches!(initial_phase(Attach::Never, 5), Phase::Detached { dropped: 0 }));
    }

    #[test]
    fn a_never_attached_log_sends_warnings_to_the_fallback_and_counts_the_rest() {
        let mut s = state(initial_phase(Attach::Never, 0));
        assert!(s.route(info("quiet"), 0).is_empty(), "nothing is buffered");
        assert_eq!(fallback_lines(&s.route(warn("loud"), 0)), 1);
        assert!(matches!(s.phase, Phase::Detached { dropped: 1 }));
    }

    #[test]
    fn a_later_buffer_detaches_at_its_deadline_and_not_before() {
        let mut s = state(initial_phase(Attach::Later, 1_000));
        assert!(s.route(warn("kept as a warning"), 1_000).is_empty());
        assert!(s.expire(60_999).is_empty(), "one millisecond before the deadline the buffer holds");
        assert!(matches!(s.phase, Phase::Buffering { .. }));
        let outs = s.expire(61_000);
        assert_eq!(fallback_lines(&outs), 1, "the overdue buffer's warning goes to the fallback");
        assert!(matches!(s.phase, Phase::Detached { dropped: 1 }), "and the buffer's count is kept");
    }

    #[test]
    fn a_now_buffer_has_no_deadline_to_expire() {
        let mut s = state(initial_phase(Attach::Now, 0));
        assert!(s.route(info("held"), 0).is_empty());
        assert!(s.expire(u64::MAX).is_empty(), "only the record count bounds a buffer that is attached by the caller");
        assert!(matches!(s.phase, Phase::Buffering { deadline: None, .. }));
    }

    #[test]
    fn two_claimants_cannot_both_mark_a_dead_run_and_a_marked_run_is_not_marked_again() {
        let dir = pg_platform::testing::run_folder("scratch_log", "claims").expect("a scratch folder");
        let run = dir.join("20200101-000000-000-1.log");
        fs::write(&run, "{\"kind\":\"event\"}\n").expect("a run");
        let sidecar = run.with_extension("live");
        fs::write(&sidecar, "").expect("a free sidecar");
        let first = live::claim_dead(&sidecar).expect("the sidecar opens").expect("the first claimant holds the lock");
        assert!(!session_end_died(&run).expect("the second claimant asks"), "a held claim is not won again");
        drop(first);
        assert!(session_end_died(&run).expect("the claim is free now"), "the claimant appends the mark");
        assert!(!session_end_died(&run).expect("a marked run"), "a run with its mark is not marked twice");
        let text = fs::read_to_string(&run).expect("the run");
        assert_eq!(text.matches("\"kind\":\"session_end\"").count(), 1, "one session end, however many asked");
    }
}
