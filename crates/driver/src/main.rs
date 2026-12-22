//! `pg-driver`: the developer's command line over `pg_driver::Headless`, for scripts and measurements. Not shipped. Every command takes
//! `--home`, the folder its catalog and preferences live in; nothing is read from the user's library. Each run writes its log to
//! `<home>/logs/` (the `log` subcommands read those files). Results are printed as JSON, one object per line, on stdout; progress
//! and errors go to stderr. `borders` is the exception: it takes no home, and answers piped images with plain lines (the eval's
//! protocol, `pg_driver::borders`).

#![forbid(unsafe_code)]

use std::fmt::Display;
use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use pg_driver::{Headless, Home, Setup};
use pg_library::mask::{PassKind, PassMask};
use pg_log::pipeline::{Attach, read, reports, summary, trace};
use pg_model::bytes::ByteUnits;
use pg_model::progress::{PreparePhase, PrepareUnit, PrepareWatch};
use pg_model::size::ThumbHeight;
use serde_json::{Value, json};

/// The build's description, as the run's session record carries it.
const ABOUT: &str = concat!("pg-driver ", env!("CARGO_PKG_VERSION"));

/// The most records a `log tail` prints by default.
const TAIL_RECORDS: usize = 200;

/// The walk's tallies a `log windows` of `scan.walk` shows when none is asked for: where the walk's thread spent the
/// window (waiting for a listing, listing itself, consuming, relisting a big folder, writing, the WAL ceiling's waits
/// inside the batches) and the workers' listing and idle time.
const WALK_TALLIES: &[&str] = &[
    "scan.wait_listing",
    "scan.list_here",
    "scan.consume",
    "scan.relist",
    "scan.write_batch",
    "scan.worker_list",
    "scan.worker_idle",
    "scan.listed_by_walk",
    "scan.ahead_dropped",
];

/// The gauges a `log windows` of `scan.walk` shows when none is asked for: the look-ahead's and the WAL's.
const WALK_GAUGES: &[&str] = &["scan.pool_held", "scan.pool_pending", "catalog.wal_bytes"];

/// The most bytes a `log tail` or `log open` reads from the end of a run file.
const TAIL_BYTES: u64 = 8 * u64::MIB;

#[derive(Parser)]
#[command(name = "pg-driver", about = "The developer's headless driver of the photo gallery's library. Not shipped.")]
struct Cli {
    /// The log's filter for this run, as `PG_LOG` takes it (`target=level`, comma-separated): the run's log file gets the
    /// detail. Session only; the desktop's `--log=1` (its panel) is a different option.
    #[arg(long, value_name = "DIRECTIVES", global = true)]
    log_filter: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Adds folders, starts the library, and runs its passes until it is quiet: once for each height (or once without one).
    Run {
        /// The home folder (the catalog, the preferences and the log live in it).
        #[arg(long)]
        home: PathBuf,
        /// Makes the home's catalog folder when it is missing. Without it a missing home is refused.
        #[arg(long)]
        create: bool,
        /// A folder to add to the library before the run.
        #[arg(long = "add", value_name = "PATH")]
        add: Vec<PathBuf>,
        /// A thumbnail height in pixels to make thumbnails at, once per height in order (16 to 2048).
        #[arg(long = "height", value_name = "PX")]
        heights: Vec<u32>,
        /// The passes to run, comma-separated: scans, import, thumbs, placeholders, hashes, pairing, borders. All by default.
        #[arg(long, value_delimiter = ',', value_name = "NAMES")]
        passes: Vec<String>,
        /// The reads in flight, pinned for the run (a sweep). A pinned run writes no learned profile.
        #[arg(long, value_name = "N")]
        pin_readers: Option<NonZeroUsize>,
        /// The decode threads, pinned for the run.
        #[arg(long, value_name = "N")]
        pin_workers: Option<NonZeroUsize>,
        /// Seconds to wait for the library to be quiet, for each run.
        #[arg(long, default_value_t = 600, value_name = "SECONDS")]
        timeout: u64,
    },
    /// The catalog's counts, folders and unfinished removals.
    Status {
        /// The home folder.
        #[arg(long)]
        home: PathBuf,
        /// Makes the home's catalog folder when it is missing. Without it a missing home is refused.
        #[arg(long)]
        create: bool,
    },
    /// Removes a library folder, and finishes its removal (or gives up its pending writes with `--discard-pending`).
    Remove {
        /// The home folder.
        #[arg(long)]
        home: PathBuf,
        /// Makes the home's catalog folder when it is missing. Without it a missing home is refused.
        #[arg(long)]
        create: bool,
        /// The library folder, as the catalog has it.
        path: String,
        /// Gives up the removal that waits for its unfinished writes, deleting their temporary files.
        #[arg(long)]
        discard_pending: bool,
        /// Seconds to wait for the removal to finish.
        #[arg(long, default_value_t = 600, value_name = "SECONDS")]
        timeout: u64,
    },
    /// Writes the queued changes (ratings and turns) into the files, until none is left.
    Write {
        /// The home folder.
        #[arg(long)]
        home: PathBuf,
        /// Makes the home's catalog folder when it is missing. Without it a missing home is refused.
        #[arg(long)]
        create: bool,
        /// Seconds to wait for the writes to finish.
        #[arg(long, default_value_t = 600, value_name = "SECONDS")]
        timeout: u64,
    },
    /// The run files of a home's `logs/` folder: a run's log, read back.
    Log {
        #[command(subcommand)]
        command: LogCommand,
    },
    /// The border detector over a pipe, for the eval: each image on stdin as its width and height (u32, little-endian)
    /// and its RGB pixels; for each, `left top right bottom` of what is left without its borders, a line on stdout.
    Borders,
    /// Samples the stacks of a running process's threads (another `pg-driver` or the gallery) and prints them folded (root
    /// first, one line per distinct stack with its count), each thread under a `# sample` header with the module table its
    /// frames use (`module+0xoffset` frames, to be symbolised offline). The threads are sampled in rounds, all over the
    /// same window, and listed again each round, so a thread that starts meanwhile is sampled too. Windows x64 only:
    /// Linux can't sample another process (`ptrace` is refused for a process that is not the sampler's child).
    Sample {
        /// The process id.
        #[arg(long)]
        pid: u32,
        /// One thread's id; every thread of the process by default.
        #[arg(long)]
        tid: Option<u64>,
        /// Rounds of samples: one sample of each thread per round.
        #[arg(long, default_value_t = pg_log::pipeline::stacks::SAMPLES, value_name = "N")]
        count: u32,
        /// Milliseconds between two rounds.
        #[arg(long, default_value_t = 50, value_name = "MS")]
        interval_ms: u64,
    },
}

/// The readers of a run file (`<home>/logs/<start>-<pid>.log`).
#[derive(Subcommand)]
enum LogCommand {
    /// The verdict on a run file: running (progressing, stalled, busy but quiet, or idle), live but silent, ended cleanly, or
    /// died; with its last snapshot and its open spans.
    Open {
        /// The run file.
        file: PathBuf,
    },
    /// The summary table of a run file: one row per span name, the largest total first.
    Summary {
        /// The run file.
        file: PathBuf,
    },
    /// The last records of a run file, one JSON object per line.
    Tail {
        /// The run file.
        file: PathBuf,
        /// The most records to print.
        #[arg(long, default_value_t = TAIL_RECORDS, value_name = "N")]
        records: usize,
    },
    /// The open steps of a run file's newest snapshot (the oldest first, with their threads, units and items), the time
    /// each span's threads spent in each step over its interval with the time no step covered, and the newest stack
    /// samplings.
    Steps {
        /// The run file.
        file: PathBuf,
        /// Only the steps open at least this long.
        #[arg(long, default_value_t = 0, value_name = "MS")]
        older_ms: u64,
    },
    /// The slow units of a run file (the `unit` records): a total per unit class, then the slowest units with their
    /// labels, times (the user's pauses left out, and named apart) and step breakdowns.
    Units {
        /// The run file.
        file: PathBuf,
        /// The most units to list.
        #[arg(long, default_value_t = 50, value_name = "N")]
        top: usize,
    },
    /// A span's course over a run file, one row per snapshot: its rate over the window, the process's CPU cores, private
    /// memory and I/O, the tallies and gauges asked for (a step's seconds or a flow's items in the window), and the
    /// reasons its threads waited for.
    Windows {
        /// The run file.
        file: PathBuf,
        /// The span followed.
        #[arg(long, default_value = "scan.walk", value_name = "NAME")]
        span: String,
        /// A tally of the span to show, repeated for more; for `scan.walk` with none given, the walk's main steps and
        /// flows.
        #[arg(long = "tally", value_name = "NAME")]
        tallies: Vec<String>,
        /// A gauge to show, repeated for more; for `scan.walk` with none given, the pool's and the WAL's.
        #[arg(long = "gauge", value_name = "NAME")]
        gauges: Vec<String>,
    },
    /// The trace stream of a run (`<run>.trace` beside the run file), one record per line: its time, thread, op, name,
    /// unit and value.
    Trace {
        /// The run file, or its `.trace` file.
        file: PathBuf,
        /// Only the records of this unit (`file:12`, `identity:3:77`, `folder:5`, `batch:2`, `listing:<id>`), and of the
        /// units linked to it (an identity and the file id it became; a walk's folder and its listing ahead of the walk,
        /// a scan worker's, with the look-ahead's events about it).
        #[arg(long, value_name = "KIND:ID")]
        unit: Option<String>,
        /// A summary instead of the records, read in one pass: the threads (and those with steps, a scan worker's
        /// listings among them); per op and name its records and, for steps and units, their total, longest and
        /// quantiles; per thread its steps' time; the scan's look-ahead (folders offered, listings dropped, and how the
        /// walk found each folder it needed, its waits split into first listings and listings made again after a drop);
        /// and the slowest units.
        #[arg(long)]
        summary: bool,
        /// With `--summary`, the slowest units to list.
        #[arg(long, default_value_t = 20, value_name = "N")]
        top: usize,
        /// The run's course instead of the records, in buckets of this many seconds on the app's clock, read in one
        /// pass: per bucket each step's and unit's count, total, mean and quantiles, each event's count (and its mean
        /// value where the value is a count), the mean entries over every worker listing (a streamed one counts its
        /// first piece), and how the walk found the folders it needed. Shows a latency that changes over the run.
        #[arg(long, value_name = "SECONDS", conflicts_with_all = ["summary", "unit"])]
        course: Option<u64>,
    },
}

/// Ends the run's log when `main` returns: the trace stream is drained, `session_end` is written to the run file (so a
/// clean exit is told from a dead run), and the writer thread's queue is flushed into the file (bounded), so every record
/// made before the exit is in it.
struct LogEnd;

impl Drop for LogEnd {
    fn drop(&mut self) {
        pg_log::pipeline::shutdown();
    }
}

fn main() -> ExitCode {
    let _log_end = LogEnd;
    let cli = Cli::parse();
    // The readers and the border detector never write a run file; the commands that open a home attach it when the home is known.
    let attach = match &cli.command {
        Command::Log { .. } | Command::Borders | Command::Sample { .. } => Attach::Never,
        _ => Attach::Later,
    };
    pg_log::pipeline::install_with_console(ABOUT, attach);
    let outcome = match cli.log_filter.as_deref() {
        Some(directives) => pg_log::pipeline::set_filter(directives).map_err(|error| anyhow!("--log-filter: {error}")),
        None => Ok(()),
    }
    .and_then(|()| run(cli.command));
    // The log's failures are lines on stderr. A stderr that refuses one is an error of the run, so the exit status shows it.
    let logged = pg_log::pipeline::take_write_failures()
        .iter()
        .try_for_each(|failure| stderr_line(format!("pg-driver: the log could not be written: {failure}")));
    match outcome.and_then(|()| logged.context("writing the log's failures to stderr")) {
        Ok(()) => ExitCode::SUCCESS,
        // The exit status is the failure whether or not the message reaches the console. A console that cannot take the
        // message at all gets its own status, so that the failure is not taken for an ordinary one.
        Err(error) => {
            if stderr_line(format!("pg-driver: {error:#}")).is_ok() {
                ExitCode::FAILURE
            } else {
                ExitCode::from(2)
            }
        }
    }
}

/// Writes `text` and a newline to stdout, as one line: a result.
fn stdout_line(text: impl Display) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{text}")
}

/// Writes `text` and a newline to stderr, as one line: progress and messages.
fn stderr_line(text: impl Display) -> io::Result<()> {
    let mut err = io::stderr().lock();
    writeln!(err, "{text}")
}

/// The setup of a home, with whether a missing home is made.
fn setup(home: PathBuf, create: bool) -> Setup {
    Setup { create, ..Setup::new(home) }
}

fn run(command: Command) -> Result<()> {
    match command {
        Command::Run { home, create, add, heights, passes, pin_readers, pin_workers, timeout } => {
            let mask = pass_mask(&passes)?;
            let timeout = Duration::from_secs(timeout);
            let mut setup = setup(home, create);
            setup.pin_readers = pin_readers;
            setup.pin_workers = pin_workers;
            let span = pg_span::pg_span!(tracing::Level::INFO, "cmd.driver.run");
            let _entered = span.enter();
            let headless = open_home(&setup)?;
            headless.start()?;
            for folder in &add {
                let added = headless.add_folder(folder)?;
                stderr_line(format!("added {} (new: {})", folder.display(), added.new))?;
            }
            let heights: Vec<Option<u32>> =
                if heights.is_empty() { vec![None] } else { heights.into_iter().map(Some).collect() };
            for height in heights {
                if let Some(px) = height {
                    let height = ThumbHeight::new(px)
                        .with_context(|| format!("{px} px is not a thumbnail height (16 to 2048)"))?;
                    headless.set_thumb_height(height);
                }
                let started = Instant::now();
                let elapsed = headless.run_timed(mask, timeout)?;
                print_json(&json!({
                    "command": "run",
                    "height": height,
                    "passes": pass_names(mask),
                    "seconds": elapsed.as_secs_f64(),
                    "wall_seconds": started.elapsed().as_secs_f64(),
                    "status": status_json(&headless.status()?),
                }))?;
            }
            Ok(())
        }
        Command::Status { home, create } => {
            let headless = open_home(&setup(home, create))?;
            print_json(&json!({ "command": "status", "status": status_json(&headless.status()?) }))
        }
        Command::Remove { home, create, path, discard_pending, timeout } => {
            let headless = open_home(&setup(home, create))?;
            let timeout = Duration::from_secs(timeout);
            if discard_pending {
                let discarded = headless.discard_removal(&path)?;
                print_json(&json!({ "command": "remove", "path": path, "discarded": discarded }))
            } else {
                let removed = headless.remove_folder(&path, timeout)?;
                print_json(&json!({ "command": "remove", "path": path, "removed": removed }))
            }
        }
        Command::Write { home, create, timeout } => {
            let mut setup = setup(home, create);
            setup.writer = true;
            let headless = open_home(&setup)?;
            let queued = headless.write_pending(Duration::from_secs(timeout))?;
            print_json(&json!({ "command": "write", "queued": queued, "status": status_json(&headless.status()?) }))
        }
        Command::Log { command } => log_command(command),
        Command::Borders => {
            // Stdout carries the protocol, so the count goes to the log, not to a line of stdout.
            let served = pg_driver::borders::serve(io::stdin().lock(), io::stdout().lock())?;
            tracing::info!(served, "the border detector served its requests");
            Ok(())
        }
        Command::Sample { pid, tid, count, interval_ms } => sample(pid, tid, count, Duration::from_millis(interval_ms)),
    }
}

/// `pg-driver sample`: attaches a sampler to process `pid`, takes `count` rounds of samples `interval` apart, each round
/// sampling its thread `tid` (or every thread it has then, so all are sampled over the same window), and prints each
/// thread's folded stacks under its `# sample` header. A thread's `samples=` is what it gave of the rounds it was in.
fn sample(pid: u32, tid: Option<u64>, count: u32, interval: Duration) -> Result<()> {
    use pg_log::pipeline::stacks;
    let mut sampler =
        pg_platform::sampler::Sampler::attach(pid).with_context(|| format!("attaching a sampler to process {pid}"))?;
    let one = tid.map(|tid| [tid]);
    let sampled = stacks::sample_rounds(&mut sampler, one.as_ref().map(|t| t.as_slice()), count, interval);
    for (thread, folded) in sampled {
        let mut header = format!(
            "t={} pid={pid} tid={thread} reason=pg-driver samples={}/{}",
            pg_platform::clock::unix_now_ms(),
            folded.taken,
            folded.taken + folded.failed
        );
        if let Some(error) = &folded.last_error {
            header.push_str(&format!(" error={error}"));
        }
        let mut text = Vec::new();
        stacks::write_section(&mut text, &header, &folded, sampler.modules())?;
        io::stdout().lock().write_all(&text)?;
    }
    Ok(())
}

/// Opens a command's home: the home step, then the log attaches to the home (its run file is made under `logs/`), then the
/// catalog step. A failed attach leaves the records waiting for the next one; the run goes on without the file.
fn open_home(setup: &Setup) -> Result<Headless> {
    let home = Home::check(setup)?;
    if let Err(error) = pg_log::pipeline::attach(home.path()) {
        tracing::warn!(error = %error, "the run's log file could not be made: its records wait for the next attach");
    }
    let steps = Steps::default();
    let headless = home.open_catalog(&steps)?;
    let refused = steps.refused.into_inner().unwrap_or_else(PoisonError::into_inner);
    if let Some(error) = refused {
        return Err(error).context("writing the catalog's preparation steps to stderr");
    }
    Ok(headless)
}

/// Says the steps of the catalog's preparation on stderr, as the window shows them: each step as it starts, and how far a
/// long one is every [`Steps::EVERY`]. It never stops the preparation: a line the console refuses is kept, and the open
/// reports it once the preparation is done.
#[derive(Default)]
struct Steps {
    /// The step in progress, as it was said, and when a line was last written.
    now: Mutex<Option<(String, Instant)>>,
    /// The first line the console refused.
    refused: Mutex<Option<io::Error>>,
}

impl Steps {
    /// How often a step in progress says how far it is.
    const EVERY: Duration = Duration::from_secs(5);

    /// Keeps the first refusal of a line. The preparation goes on either way.
    fn keep_refusal(&self, line: io::Result<()>) {
        if let Err(error) = line {
            let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
            if refused.is_none() {
                *refused = Some(error);
            }
        }
    }
}

impl PrepareWatch for Steps {
    fn phase(&self, phase: PreparePhase) {
        let step = pg_wording::prepare_step(phase);
        self.keep_refusal(stderr_line(&step));
        *self.now.lock().unwrap_or_else(PoisonError::into_inner) = Some((step, Instant::now()));
    }

    fn count(&self, done: u64, total: u64, unit: PrepareUnit) {
        let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((step, said)) = now.as_mut().filter(|(_, said)| said.elapsed() >= Self::EVERY) {
            self.keep_refusal(stderr_line(format!("{step}: {}", pg_wording::prepare_count(done, total, unit))));
            *said = Instant::now();
        }
    }
}

/// The readers of the run files: `open` (the verdict), `summary` (the table) and `tail` (the last records).
fn log_command(command: LogCommand) -> Result<()> {
    match command {
        LogCommand::Open { file } => {
            let live = match pg_platform::live::liveness(&file.with_extension("live")) {
                pg_platform::live::Liveness::Live => Some(true),
                pg_platform::live::Liveness::Dead => Some(false),
                pg_platform::live::Liveness::Unknown => None,
            };
            // The whole file, read as a stream: the open spans are counted from its first begin, and the newest snapshot
            // is found however old it is.
            let now = pg_platform::clock::unix_now_ms();
            let report =
                read::open_report_path(&file, live, now).with_context(|| format!("reading {}", file.display()))?;
            print_json(&json!({
                "command": "log open",
                "file": file.display().to_string(),
                "verdict": verdict_json(report.verdict),
                "last_record_age_ms": report.last_record_age_ms,
                "open_spans": report.open_spans,
                "session_end": report.session_end_present,
                "last_snapshot": report.last_snapshot,
            }))
        }
        LogCommand::Summary { file } => {
            let table = summary::summarize_path(&file).with_context(|| format!("reading {}", file.display()))?;
            for line in table.lines() {
                stdout_line(line)?;
            }
            Ok(())
        }
        LogCommand::Tail { file, records } => {
            let tail = read::tail_records(&file, records, TAIL_BYTES)
                .with_context(|| format!("reading {}", file.display()))?;
            for record in &tail {
                print_json(record)?;
            }
            Ok(())
        }
        LogCommand::Steps { file, older_ms } => {
            let text = reports::steps_report(&file, older_ms).with_context(|| format!("reading {}", file.display()))?;
            print_lines(&text)
        }
        LogCommand::Units { file, top } => {
            let text = reports::units_report(&file, top).with_context(|| format!("reading {}", file.display()))?;
            print_lines(&text)
        }
        LogCommand::Windows { file, span, mut tallies, mut gauges } => {
            if span == "scan.walk" && tallies.is_empty() {
                tallies = WALK_TALLIES.iter().map(|t| (*t).to_string()).collect();
            }
            if span == "scan.walk" && gauges.is_empty() {
                gauges = WALK_GAUGES.iter().map(|g| (*g).to_string()).collect();
            }
            let text = reports::windows_report(&file, &span, &tallies, &gauges)
                .with_context(|| format!("reading {}", file.display()))?;
            print_lines(&text)
        }
        LogCommand::Trace { file, unit, summary, top, course } => {
            let mut out = io::BufWriter::new(io::stdout().lock());
            if let Some(bucket_s) = course {
                trace::course_of_trace(&file, bucket_s, &mut out)
            } else if summary {
                trace::summarize_trace(&file, unit.as_deref(), top, &mut out)
            } else {
                trace::print_trace(&file, unit.as_deref(), &mut out).map(|_| ())
            }
            .with_context(|| format!("reading the trace of {}", file.display()))?;
            out.flush()?;
            Ok(())
        }
    }
}

/// Writes a report's lines to stdout.
fn print_lines(text: &str) -> Result<()> {
    for line in text.lines() {
        stdout_line(line)?;
    }
    Ok(())
}

/// A verdict as JSON: its name, and the running flags when the run is live.
fn verdict_json(verdict: read::OpenVerdict) -> Value {
    match verdict {
        read::OpenVerdict::Running { progressing, stalled, busy_quiet, idle } => {
            json!({ "name": "running", "progressing": progressing, "stalled": stalled, "busy_quiet": busy_quiet, "idle": idle })
        }
        read::OpenVerdict::LiveButSilent => json!({ "name": "live-but-silent" }),
        read::OpenVerdict::EndedCleanly => json!({ "name": "ended-cleanly" }),
        read::OpenVerdict::Died => json!({ "name": "died" }),
    }
}

/// The pass set named on the command line: all passes when none is named.
fn pass_mask(names: &[String]) -> Result<PassMask> {
    if names.is_empty() {
        return Ok(PassMask::ALL);
    }
    let mut kinds = Vec::with_capacity(names.len());
    for name in names {
        kinds.push(match name.trim() {
            "scans" => PassKind::Scans,
            "import" => PassKind::Import,
            "thumbs" => PassKind::Thumbs,
            "placeholders" => PassKind::Placeholders,
            "hashes" => PassKind::Hashes,
            "pairing" => PassKind::Pairing,
            "borders" => PassKind::Borders,
            other => bail!("{other} is not a pass: scans, import, thumbs, placeholders, hashes, pairing or borders"),
        });
    }
    Ok(PassMask::only(&kinds))
}

/// The names of the passes a mask runs, in round order.
fn pass_names(mask: PassMask) -> Vec<&'static str> {
    PassKind::ALL
        .iter()
        .filter(|kind| mask.contains(**kind))
        .map(|kind| match kind {
            PassKind::Scans => "scans",
            PassKind::Import => "import",
            PassKind::Thumbs => "thumbs",
            PassKind::Placeholders => "placeholders",
            PassKind::Hashes => "hashes",
            PassKind::Pairing => "pairing",
            PassKind::Borders => "borders",
        })
        .collect()
}

/// A catalog status as JSON.
fn status_json(status: &pg_driver::Status) -> Value {
    let counts = &status.counts;
    // While an Upgrade step is due, `pending` under-reports (the stale files are not counted yet): it is null then, and the
    // steps are named under `upgrade`. With none due, the output is as it was.
    let due = !status.upgrade.is_empty();
    let pending = if due { Value::Null } else { json!(counts.pending) };
    let mut value = json!({
        "files": counts.files,
        "missing": counts.missing,
        "analyzed": counts.analyzed,
        "failed": counts.failed,
        "pending": pending,
        "pdq_pairs": counts.pdq_pairs,
        "queued_writes": counts.queued_writes,
        "failed_writes": counts.failed_writes,
        "roots": status.roots,
        "removals": status.removals,
    });
    if due {
        let steps: Vec<&str> = status.upgrade.iter().map(|step| step.name()).collect();
        if let Some(object) = value.as_object_mut() {
            // The object was built above with no `upgrade` key, so the insert is the first: an old value would be a bug.
            assert!(object.insert("upgrade".to_owned(), json!({ "steps": steps })).is_none(), "the upgrade key is new");
        }
    }
    value
}

/// One JSON object, on one line of stdout.
fn print_json(value: &Value) -> Result<()> {
    stdout_line(serde_json::to_string(value).context("encoding the result")?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_catalog::{CatalogCounts, Step};

    /// A status of the given counts and due steps, for the output's shape.
    fn status(pending: u64, upgrade: Vec<Step>) -> pg_driver::Status {
        pg_driver::Status {
            counts: CatalogCounts {
                files: 3,
                missing: 0,
                analyzed: 1,
                failed: 0,
                pending,
                pdq_pairs: 0,
                queued_writes: 0,
                failed_writes: 0,
            },
            roots: vec!["D:\\Photos".to_owned()],
            removals: 0,
            folder_failures: 0,
            upgrade,
        }
    }

    #[test]
    fn a_status_with_no_step_due_prints_its_pending_count_and_no_upgrade() {
        let value = status_json(&status(2, Vec::new()));
        assert_eq!(value["pending"], json!(2));
        assert!(value.get("upgrade").is_none(), "{value}");
    }

    #[test]
    fn a_status_with_a_step_due_names_the_steps_and_leaves_pending_out() {
        let value = status_json(&status(0, vec![Step::Import, Step::Borders]));
        assert!(value["pending"].is_null(), "{value}");
        assert_eq!(value["upgrade"], json!({ "steps": ["import", "borders"] }), "{value}");
        assert_eq!(value["files"], json!(3), "the other counts are printed as before: {value}");
    }
}
