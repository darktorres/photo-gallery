//! The exit benchmark of the logging pipeline (the logging plan, Stage B2, in git history up to 4edbffab): what one record
//! costs on the calling thread, through the whole record path (the filter, the record, its hand-off to the writer
//! thread's queue; the line itself is serialised and written on the writer's thread).
//!
//! Run it with `cargo run -p pg-log --release --example write_cost`. It writes to a scratch folder under the platform's
//! temp folder, and reports the mean and the 99th percentile of the timed records against the plan's limits (50 µs mean,
//! 1 ms 99th percentile), and how often a record waited for room in the queue. (The variant with an open catalog write
//! transaction, `--with-transaction`, is gone: pg-log can't depend on pg-catalog, even for an example, since pg-testkit
//! depends on pg-log and pg-catalog's tests on pg-testkit. A record no longer touches the run file on the calling thread,
//! so a writer holding the database does not change its cost.)

use std::io::{self, Write as _};
use std::time::Instant;

use pg_log::pipeline::{Attach, attach, install, shutdown};

/// Records written before the timed run, so the file and the caches are warm.
const WARM_UP: u64 = 2_000;
/// Records timed.
const SAMPLES: u64 = 50_000;
/// The plan's limits, in nanoseconds: the mean, and the 99th percentile.
const MEAN_LIMIT_NS: u64 = 50_000;
const P99_LIMIT_NS: u64 = 1_000_000;

fn main() -> io::Result<()> {
    let home = pg_platform::dirs::temp_folder().join(format!("pg-write-cost-{}", std::process::id()));
    if let Err(error) = std::fs::create_dir_all(&home) {
        return say(&format!("write_cost: can't make the scratch folder {}: {error}", home.display()));
    }
    install("write_cost", Attach::Now);
    if let Err(error) = attach(&home) {
        return say(&format!("write_cost: can't attach the run file under {}: {error}", home.display()));
    }

    for n in 0..WARM_UP {
        tracing::info!(target: "pg_write_cost", n, "warm-up record");
    }
    let waits_before = pg_log::pipeline::queue_waits();
    let mut times: Vec<u64> = Vec::with_capacity(usize::try_from(SAMPLES).unwrap_or(usize::MAX));
    for n in 0..SAMPLES {
        let start = Instant::now();
        tracing::info!(target: "pg_write_cost", n, "timed record");
        times.push(u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX));
    }
    let waits = pg_log::pipeline::queue_waits().saturating_sub(waits_before);
    shutdown();

    times.sort_unstable();
    let mean = times.iter().sum::<u64>() / SAMPLES.max(1);
    let p99_index = usize::try_from(SAMPLES * 99 / 100).unwrap_or(0);
    let p99 = times.get(p99_index).copied().unwrap_or(0);
    say(&format!("write_cost: {SAMPLES} records to {}", home.display()))?;
    say(&format!("  mean {mean} ns (limit {MEAN_LIMIT_NS} ns): {}", verdict(mean <= MEAN_LIMIT_NS)))?;
    say(&format!("  p99  {p99} ns (limit {P99_LIMIT_NS} ns): {}", verdict(p99 <= P99_LIMIT_NS)))?;
    say(&format!("  waits for room in the writer's queue: {waits}"))
}

/// Writes one line of the report to stdout. The benchmark's output is its report, so a failed write is the error `main` returns.
fn say(line: &str) -> io::Result<()> {
    writeln!(io::stdout().lock(), "{line}")
}

/// PASS or FAIL for a limit.
fn verdict(within: bool) -> &'static str {
    if within { "PASS" } else { "FAIL" }
}
