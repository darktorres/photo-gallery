//! Times the import's read of JPEGs (`jpeg_import_bytes`, up to the end of the header) against a fixed prefix and the
//! whole file, over a folder's JPEGs with a number of threads:
//! `cargo run --release -p pg-bench --example jpeg_read_bench -- <folder> <strategy> [threads] [every]`.
//!
//! Strategies: `whole` (the file), `prefix` (the import's read before `jpeg_import_bytes`: the first `PREFIX_KB`, 256 by
//! default, and the whole file when the header is not complete in them), `gather` (`jpeg_import_bytes`; the whole file
//! when it gives none). Environment: `FLAGS` (`random` or `seq`: the file's read hint, Windows' open flags), `LIST` (a
//! file of paths, in its order, instead of the folder's JPEGs by name), `PG_LABEL`. Empty the system's file cache before
//! each run for a cold read. The shared parts of the read benches are in `read_bench`.

mod read_bench;

use std::io::{self, Read};
use std::path::Path;

use pg_container::JpegHeader;
use pg_model::bytes::ByteUnits;
use pg_model::format::Format;
use pg_model::media::Ext;
use pg_platform::file::ReadHint;
use read_bench::counted::{Reads, open, whole};
use read_bench::report::report;
use read_bench::run::run;

/// What one thread's files came to: the reads, the files read on to their end, and the bytes those reads gave.
#[derive(Default)]
struct Counts {
    reads: Reads,
    whole_files: u64,
    whole_bytes: u64,
}

impl Counts {
    /// Adds `other` to these counts.
    fn merge(&mut self, other: &Counts) {
        self.reads.merge(&other.reads);
        self.whole_files += other.whole_files;
        self.whole_bytes += other.whole_bytes;
    }
}

/// The format a file's name says it is, by its last extension (`Ext`: JPEG's three names, in any case).
fn format_of(path: &Path) -> Option<Format> {
    path.file_name().and_then(|name| name.to_str()).and_then(Ext::of_name).and_then(Ext::format)
}

/// One file by `strategy`; `prefix` reads the first `prefix_kb` KiB of it.
fn one(strategy: &str, hint: Option<ReadHint>, prefix_kb: u64, path: &Path, counts: &mut Counts) -> io::Result<()> {
    let mut file = open(path, hint, &mut counts.reads)?;
    let mut bytes = Vec::new();
    match strategy {
        "whole" => {
            counts.whole_bytes += whole(&mut file, &mut bytes)?;
        }
        "prefix" => {
            let prefix = prefix_kb * u64::KIB;
            let read = (&mut file).take(prefix).read_to_end(&mut bytes)?;
            // The file goes on past the prefix: read on when the header is not complete in it.
            let cut = u64::try_from(read).unwrap_or(0) == prefix;
            if cut && !matches!(pg_container::jpeg_header_end(&bytes), JpegHeader::Ends(_)) {
                counts.whole_files += 1;
                counts.whole_bytes += u64::try_from(file.read_to_end(&mut bytes)?).unwrap_or(0);
            }
        }
        "gather" => {
            if pg_container::jpeg_import_bytes(&mut file)?.is_none() {
                counts.whole_files += 1;
                counts.whole_bytes += whole(&mut file, &mut bytes)?;
            }
        }
        other => return Err(io::Error::other(format!("no strategy {other}"))),
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let (Some(root), Some(strategy)) = (args.get(1), args.get(2)) else {
        return Err(io::Error::other("usage: jpeg_read_bench <folder> <strategy> [threads] [every]").into());
    };
    let threads: usize = pg_testkit::inputs::argument("threads", args.get(3).map(String::as_str))?.unwrap_or(8);
    let every: usize = pg_testkit::inputs::argument("every", args.get(4).map(String::as_str))?.unwrap_or(1).max(1);
    let prefix_kb: u64 = pg_testkit::inputs::number(pg_testkit::inputs::PREFIX_KB)?.unwrap_or(256);
    let hint = read_bench::counted::hint_from_flags()?;
    let jpeg = |path: &Path| format_of(path) == Some(Format::Jpeg);
    let files = read_bench::walk::files(Path::new(root), &jpeg, every)?;
    let (failed, states, secs) = run(&files, threads, |path, counts| one(strategy, hint, prefix_kb, path, counts));
    let mut total = Counts::default();
    for counts in &states {
        total.merge(counts);
    }
    let counts = format!("read whole {} files, {} bytes, failed {failed}", total.whole_files, total.whole_bytes);
    report(strategy, threads, files.len(), secs, &total.reads, &counts);
    Ok(())
}
