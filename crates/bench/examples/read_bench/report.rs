//! The result line of a read bench run.

use pg_model::bytes::ByteUnits;

use super::counted::Reads;

/// The result line of a run: the strategy, the threads, the label (`PG_LABEL`), the rate, the bytes and calls in
/// `reads`, and `counts`, the bench's own tallies in words.
pub(crate) fn report(strategy: &str, threads: usize, files: usize, secs: f64, reads: &Reads, counts: &str) {
    let mb = |b: u64| pg_model::num::size(b) / f64::MIB;
    let n = f64::from(u32::try_from(files).unwrap_or(u32::MAX));
    println!(
        "{strategy:6} t{threads:<2} {:24} {:6.0} files/s {secs:6.2} s  read {:6.0} MB ({:4.0} MB/s) in {:7} calls; {counts}",
        std::env::var(pg_testkit::inputs::LABEL).unwrap_or_default(),
        n / secs,
        mb(reads.bytes),
        mb(reads.bytes) / secs,
        reads.calls,
    );
}
