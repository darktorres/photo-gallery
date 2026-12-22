//! The names a test or a probe reads from its environment: the variables a test binary's parent sets for a child process,
//! and the inputs an example or an ignored test takes from the person who runs it. They are not the app's variables
//! (those are registered in pg-env and documented in `.env.example`), and production code never
//! reads them. Each constant's value is the variable's name as it is spelled in the environment: the PowerShell probe
//! scripts (`tools/profiling/pairing/*.ps1`) and the Python tools set the probe variables by those names, so the
//! values keep the literal spelling. A name is written once here and used through its constant, so a typo is a compile
//! error, and `tools/test_ci_files.py` reads this file for the names the sources may use.

/// A cross-process test's handshake key (`holder`): the file the holder takes its hold on (a catalog, a cache, a marker).
pub const HOLDER_PATH: &str = "PG_HOLDER_PATH";
/// A cross-process test's handshake key (`holder`): the mode the holder takes the hold in (a hold's kind, or a cache's
/// catalog id).
pub const HOLDER_MODE: &str = "PG_HOLDER_MODE";
/// A cross-process test's handshake key (`holder`): the file the holder writes once it holds its hold.
pub const HOLDER_READY: &str = "PG_HOLDER_READY";
/// A cross-process test's handshake key (`holder`): the file whose appearance releases the holder.
pub const HOLDER_RELEASE: &str = "PG_HOLDER_RELEASE";

/// A probe input, not the app's (the examples' probe inputs): a command run between a scan probe's two walks, split on
/// spaces (one that empties the file cache, for a cold rescan).
pub const PROBE_BETWEEN: &str = "PG_PROBE_BETWEEN";
/// A probe input, not the app's (the examples' probe inputs): set, the scan probe walks the folder a second time.
pub const PROBE_AGAIN: &str = "PG_PROBE_AGAIN";
/// A probe input, not the app's (the examples' probe inputs): the owed pictures per write transaction.
pub const PROBE_WRITE: &str = "PG_PROBE_WRITE";
/// A probe input, not the app's (the examples' probe inputs): the join's worker threads.
pub const PROBE_WORKERS: &str = "PG_PROBE_WORKERS";
/// A probe input, not the app's (the examples' probe inputs): the join's head words per stage, as comma-separated counts.
pub const PROBE_WIDTHS: &str = "PG_PROBE_WIDTHS";
/// A probe input, not the app's (the examples' probe inputs): the pairing pass's slice size.
pub const PROBE_SLICE: &str = "PG_PROBE_SLICE";
/// A probe input, not the app's (the examples' probe inputs): the number of parts the load is split into.
pub const PROBE_LOAD_PARTS: &str = "PG_PROBE_LOAD_PARTS";
/// A probe input, not the app's (the examples' probe inputs): set, the pass pairs what the catalog owes.
pub const PROBE_KEEP_OWED: &str = "PG_PROBE_KEEP_OWED";
/// A probe input, not the app's (the examples' probe inputs): set, every write reads its pictures' analyses.
pub const PROBE_GUARD: &str = "PG_PROBE_GUARD";
/// A probe input, not the app's (the examples' probe inputs): the join's few-entries threshold.
pub const PROBE_FEW: &str = "PG_PROBE_FEW";
/// A probe input, not the app's (the examples' probe inputs): the pairing pass's page cache in KiB.
pub const PROBE_CACHE_KIB: &str = "PG_PROBE_CACHE_KIB";
/// A probe input, not the app's (the examples' probe inputs): the query buckets of a scan task.
pub const PROBE_BLOCK: &str = "PG_PROBE_BLOCK";
/// A probe input, not the app's (the examples' probe inputs): set to `1`, the statement-journal probe turns SQLite's memory
/// statistics on (the build has them off).
pub const PROBE_MEMSTAT: &str = "PG_PROBE_MEMSTAT";

/// A dump input of the join test (the join test's dump inputs): the number of threads the join runs on.
pub const JOIN_THREADS: &str = "PG_JOIN_THREADS";
/// A dump input of the join test (the join test's dump inputs): the file the pairs are written to.
pub const JOIN_OUT: &str = "PG_JOIN_OUT";
/// A dump input of the join test (the join test's dump inputs): the catalog dump the join reads its hashes from.
pub const JOIN_DUMP: &str = "PG_JOIN_DUMP";

/// A benchmark's output label: the name printed on the benchmark's result line.
pub const LABEL: &str = "PG_LABEL";
/// A benchmark's input: the JPEG read bench's `prefix` strategy reads this many KiB of each file (256 when unset).
pub const PREFIX_KB: &str = "PREFIX_KB";

/// An input a test reads: a folder on a second real volume, for the park test that needs two volumes. Without it that test is
/// skipped, and its output says so.
pub const OTHER_VOLUME: &str = "PG_TEST_OTHER_VOLUME";
/// An input a test or a rehearsal reads: a real catalog the ignored catalog tests open read-only.
pub const TEST_CATALOG: &str = "PG_TEST_CATALOG";
/// An input a test or a rehearsal reads: the real catalog a rehearsal copies and runs on; the original is never opened
/// for writing.
pub const REHEARSAL_CATALOG: &str = "PG_REHEARSAL_CATALOG";
/// An input a test or a rehearsal reads: the folder of real JPEGs the ignored comparison decodes with both decoders.
pub const JPEG_COMPARE_DIR: &str = "PG_JPEG_COMPARE_DIR";
/// The restart test's child process: the home it attaches to. Its presence makes the test the child's scenario, and its
/// absence makes the test the parent that runs the child (crates/log/tests/restart_at_attach.rs).
pub const RESTART_CHILD_HOME: &str = "PG_LOG_RESTART_SHUTDOWN_HOME";

/// An input's text is not a value it takes: the input's name and the text it was given, for the message (which names
/// both, so a typo is reported and not defaulted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputError {
    input: String,
    value: String,
}

impl std::fmt::Display for InputError {
    #[expect(clippy::use_debug, reason = "the value is shown quoted and escaped, so what was typed stays visible")]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {:?} is not a value this input takes", self.input, self.value)
    }
}

impl std::error::Error for InputError {}

/// The text of an input, from the environment variable `name` (read through `pg_env`, the one reader of the
/// environment): `None` when unset. A value that is not UTF-8 is bad text.
fn env_text(name: &str) -> Option<String> {
    pg_env::process(name).map(|value| value.to_string_lossy().into_owned())
}

/// The value of a numeric input named `what` given as `text`: `None` when it is absent or empty, the parsed value when
/// the text parses, and an [`InputError`] naming the input and the text when it doesn't. A command-line argument is read
/// this way (`argument`); an environment variable is read this way too (`number`).
pub fn argument<T: std::str::FromStr>(what: &str, text: Option<&str>) -> Result<Option<T>, InputError> {
    match text {
        None | Some("") => Ok(None),
        Some(text) => {
            text.parse().map(Some).map_err(|_| InputError { input: what.to_string(), value: text.to_string() })
        }
    }
}

/// [`argument`] for the environment variable `name` (a numeric probe input, such as a worker count).
pub fn number<T: std::str::FromStr>(name: &str) -> Result<Option<T>, InputError> {
    argument(name, env_text(name).as_deref())
}

/// A flag input, the environment variable `name`: `None` when it is unset or empty, its on or off value when the text is
/// one of `pg_env::parse`'s spellings, and an [`InputError`] for any other text.
pub fn flag(name: &str) -> Result<Option<bool>, InputError> {
    match env_text(name).as_deref() {
        None | Some("") => Ok(None),
        Some(text) => {
            pg_env::parse(text).map(Some).ok_or_else(|| InputError { input: name.to_string(), value: text.to_string() })
        }
    }
}
