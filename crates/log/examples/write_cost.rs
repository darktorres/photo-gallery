//! The exit benchmark of the logging pipeline (docs/plans/LOGGING_PLAN.md, Stage B2): what one record costs on the calling
//! thread, through the whole record path (the filter, the record, the synchronous write of its line to the run file).
//!
//! Run it with `cargo run -p pg-log --release --example write_cost`. It writes to a scratch folder under the platform's temp
//! folder, and reports the mean and the 99th percentile of the timed records against the plan's limits (50 µs mean, 1 ms
//! 99th percentile). It does not open a catalog write transaction: the plan's second variant (with one open) is measured
//! with the catalog bench, which owns the transaction.

#![expect(clippy::print_stdout, reason = "a benchmark reports its numbers on stdout")]

use std::time::Instant;

use pg_log::pipeline::{Attach, attach, install, shutdown};

/// Records written before the timed run, so the file and the caches are warm.
const WARM_UP: u64 = 2_000;
/// Records timed.
const SAMPLES: u64 = 50_000;
/// The plan's limits, in nanoseconds: the mean, and the 99th percentile.
const MEAN_LIMIT_NS: u64 = 50_000;
const P99_LIMIT_NS: u64 = 1_000_000;

fn main() {
    let home = pg_platform::dirs::temp_folder().join(format!("pg-write-cost-{}", std::process::id()));
    if let Err(error) = std::fs::create_dir_all(&home) {
        println!("write_cost: can't make the scratch folder {}: {error}", home.display());
        return;
    }
    install("write_cost", Attach::Now);
    if let Err(error) = attach(&home) {
        println!("write_cost: can't attach the run file under {}: {error}", home.display());
        return;
    }

    for n in 0..WARM_UP {
        tracing::info!(target: "pg_write_cost", n, "warm-up record");
    }
    let mut times: Vec<u64> = Vec::with_capacity(usize::try_from(SAMPLES).unwrap_or(usize::MAX));
    for n in 0..SAMPLES {
        let start = Instant::now();
        tracing::info!(target: "pg_write_cost", n, "timed record");
        times.push(u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX));
    }
    shutdown();

    times.sort_unstable();
    let mean = times.iter().sum::<u64>() / SAMPLES.max(1);
    let p99_index = usize::try_from(SAMPLES * 99 / 100).unwrap_or(0);
    let p99 = times.get(p99_index).copied().unwrap_or(0);
    println!("write_cost: {SAMPLES} records to {}", home.display());
    println!("  mean {mean} ns (limit {MEAN_LIMIT_NS} ns): {}", verdict(mean <= MEAN_LIMIT_NS));
    println!("  p99  {p99} ns (limit {P99_LIMIT_NS} ns): {}", verdict(p99 <= P99_LIMIT_NS));
}

/// PASS or FAIL for a limit.
fn verdict(within: bool) -> &'static str {
    if within { "PASS" } else { "FAIL" }
}
