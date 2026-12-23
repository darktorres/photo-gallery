//! Times the import's read of PNGs (`png_import_bytes`, the file's two ends) against reading them whole, over a folder's
//! PNGs with a number of threads, and checks it against the whole file:
//! `cargo run --release -p pg-bench --example png_read_bench -- <folder> <strategy> [threads] [every]`.
//!
//! Strategies: `whole` (each file read whole), `gather` (`png_import_bytes`; the file read whole when it gives none),
//! `check` (`png_import_bytes` against `png_import_bytes_of` the whole file, for every file), and `order` (the files by
//! their NTFS file index, one per line: the import's order, for `LIST`).
//!
//! Environment: `FLAGS` (`random` or `seq`: the file's read hint, Windows' open flags), `LIST` (a file of paths to read,
//! in its order, instead of the folder's PNGs by name), `PG_LABEL` (a label for the result line). Empty the system's file
//! cache before each run for a cold read. The shared parts of the read benches are in `read_bench`.

#![expect(clippy::print_stdout, reason = "the order strategy prints the files in their order")]

mod read_bench;

use std::io;
use std::path::{Path, PathBuf};

use pg_model::format::Format;
use pg_model::media::Ext;
use pg_platform::file::ReadHint;
use read_bench::counted::{Reads, WholeReads, open, whole};
use read_bench::report::report;
use read_bench::run::run;

/// What one thread's files came to: all the reads, the files the gather gave, and the files read whole (by `gather`,
/// those it gave up on; by `whole` and `check`, every one).
#[derive(Default)]
struct Counts {
    reads: Reads,
    gathered: u64,
    whole: WholeReads,
}

impl Counts {
    /// Adds `other` to these counts.
    fn merge(&mut self, other: &Counts) {
        self.reads.merge(&other.reads);
        self.gathered += other.gathered;
        self.whole.merge(&other.whole);
    }
}

/// The format a file's name says it is, by its last extension (`Ext`: PNG's one name, in any case).
fn format_of(path: &Path) -> Option<Format> {
    path.file_name().and_then(|name| name.to_str()).and_then(Ext::of_name).and_then(Ext::format)
}

/// One file by `strategy`.
fn one(strategy: &str, hint: Option<ReadHint>, path: &Path, counts: &mut Counts) -> io::Result<()> {
    let mut file = open(path, hint, &mut counts.reads)?;
    match strategy {
        "whole" => counts.whole.add(whole(&mut file)?.len()),
        "gather" => {
            if pg_container::png_import_bytes(&mut file)?.is_some() {
                counts.gathered += 1;
            } else {
                counts.whole.add(whole(&mut file)?.len());
            }
        }
        "check" => {
            let gathered = pg_container::png_import_bytes(&mut file)?;
            let bytes = whole(&mut file)?;
            // A file the gather gives up on is read whole by the import, so only the whole file's own result may say so: the
            // gather's none is a difference when the whole file has bytes to gather.
            if gathered != pg_container::png_import_bytes_of(&bytes) {
                return Err(io::Error::other("DIFFER: the gather is not the whole file's"));
            }
            // Counted once the two agree, so the files read whole less those gathered are those the gather gave up on.
            counts.whole.add(bytes.len());
            counts.gathered += u64::from(gathered.is_some());
        }
        other => return Err(io::Error::other(format!("no strategy {other}"))),
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let (Some(root), Some(strategy)) = (args.get(1), args.get(2)) else {
        return Err(io::Error::other("usage: png_read_bench <folder> <strategy> [threads] [every]").into());
    };
    let threads: usize = pg_testkit::inputs::argument("threads", args.get(3).map(String::as_str))?.unwrap_or(8);
    let every: usize = pg_testkit::inputs::argument("every", args.get(4).map(String::as_str))?.unwrap_or(1).max(1);
    let hint = read_bench::counted::hint_from_flags()?;
    let png = |path: &Path| format_of(path) == Some(Format::Png);
    let files: Vec<PathBuf> = read_bench::walk::files(Path::new(root), &png, every)?;
    if strategy == "order" {
        let mut indexed: Vec<(u64, &PathBuf)> = pg_platform::dir::file_ids(&files)?.into_iter().zip(&files).collect();
        indexed.sort();
        for (_, p) in indexed {
            println!("{}", p.display());
        }
        return Ok(());
    }
    let (failed, states, secs) = run(&files, threads, |path, counts| one(strategy, hint, path, counts));
    let mut total = Counts::default();
    for counts in &states {
        total.merge(counts);
    }
    let (gathered, WholeReads { files: whole, bytes }) = (total.gathered, total.whole);
    let gave_up = if strategy == "check" {
        format!(" (gave up on {}: the files read whole less those gathered)", whole - gathered)
    } else {
        String::new()
    };
    let counts = format!("gathered {gathered}, read whole {whole} files, {bytes} bytes{gave_up}, failed {failed}");
    report(strategy, threads, files.len(), secs, &total.reads, &counts);
    Ok(())
}
