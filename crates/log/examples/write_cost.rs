//! The exit benchmark of the logging pipeline (the logging plan, Stage B2, in git history up to 4edbffab): what one record costs on the calling
//! thread, through the whole record path (the filter, the record, the synchronous write of its line to the run file).
//!
//! Run it with `cargo run -p pg-log --release --example write_cost`. With `--with-transaction` it is the plan's second
//! variant: the same records are timed while a catalog write transaction is open on a scratch catalog, which is the case
//! where a writer holds the database. It writes to a scratch folder under the platform's temp folder, and reports the mean
//! and the 99th percentile of the timed records against the plan's limits (50 µs mean, 1 ms 99th percentile).

#![expect(clippy::print_stdout, reason = "a benchmark reports its numbers on stdout")]

use std::time::Instant;

use pg_catalog::{Catalog, Versions};
use pg_log::pipeline::{Attach, attach, install, shutdown};
use pg_model::rules::PathRules;

/// Records written before the timed run, so the file and the caches are warm.
const WARM_UP: u64 = 2_000;
/// Records timed.
const SAMPLES: u64 = 50_000;
/// The plan's limits, in nanoseconds: the mean, and the 99th percentile.
const MEAN_LIMIT_NS: u64 = 50_000;
const P99_LIMIT_NS: u64 = 1_000_000;

fn main() {
    let with_transaction = std::env::args().skip(1).any(|arg| arg == "--with-transaction");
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

    // The variant's catalog is prepared here, and its transaction is opened before the warm-up and held through the timed
    // records, so every timed record is made while the transaction is open.
    let mut scratch = None;
    if with_transaction {
        match Catalog::prepare(&home.join("catalog.sqlite"), Versions::current(), PathRules::Windows) {
            Ok(catalog) => scratch = Some(catalog),
            Err(error) => {
                println!("write_cost: can't prepare the scratch catalog: {error}");
                return;
            }
        }
    }
    let open = match scratch.as_mut() {
        Some(catalog) => match catalog.tx() {
            Ok(tx) => Some(tx),
            Err(error) => {
                println!("write_cost: can't open a write transaction: {error}");
                return;
            }
        },
        None => None,
    };

    for n in 0..WARM_UP {
        tracing::info!(target: "pg_write_cost", n, "warm-up record");
    }
    let mut times: Vec<u64> = Vec::with_capacity(usize::try_from(SAMPLES).unwrap_or(usize::MAX));
    for n in 0..SAMPLES {
        let start = Instant::now();
        tracing::info!(target: "pg_write_cost", n, "timed record");
        times.push(u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX));
    }
    // Nothing was written through the transaction, so its drop rolls it back.
    drop(open);
    shutdown();

    times.sort_unstable();
    let mean = times.iter().sum::<u64>() / SAMPLES.max(1);
    let p99_index = usize::try_from(SAMPLES * 99 / 100).unwrap_or(0);
    let p99 = times.get(p99_index).copied().unwrap_or(0);
    let variant = if with_transaction { "with an open write transaction" } else { "without a transaction" };
    println!("write_cost: {SAMPLES} records {variant} to {}", home.display());
    println!("  mean {mean} ns (limit {MEAN_LIMIT_NS} ns): {}", verdict(mean <= MEAN_LIMIT_NS));
    println!("  p99  {p99} ns (limit {P99_LIMIT_NS} ns): {}", verdict(p99 <= P99_LIMIT_NS));
}

/// PASS or FAIL for a limit.
fn verdict(within: bool) -> &'static str {
    if within { "PASS" } else { "FAIL" }
}
