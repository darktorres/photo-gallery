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
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use pg_model::format::Format;
use pg_model::media::Ext;
use pg_platform::file::ReadHint;
use read_bench::counted::{open, whole};
use read_bench::report::report;
use read_bench::run::run;

static GATHERED: AtomicU64 = AtomicU64::new(0);
static WHOLE: AtomicU64 = AtomicU64::new(0);

/// The format a file's name says it is, by its last extension (`Ext`: PNG's one name, in any case).
fn format_of(path: &Path) -> Option<Format> {
    path.file_name().and_then(|name| name.to_str()).and_then(Ext::of_name).and_then(Ext::format)
}

/// One file by `strategy`.
fn one(strategy: &str, hint: Option<ReadHint>, path: &Path) -> io::Result<()> {
    let mut file = open(path, hint)?;
    match strategy {
        "whole" => {
            whole(&mut file)?;
        }
        "gather" => {
            if pg_container::png_import_bytes(&mut file)?.is_some() {
                GATHERED.fetch_add(1, Relaxed);
            } else {
                whole(&mut file)?;
                WHOLE.fetch_add(1, Relaxed);
            }
        }
        "check" => {
            let gathered = pg_container::png_import_bytes(&mut file)?;
            let of_whole = pg_container::png_import_bytes_of(&whole(&mut file)?);
            // A file the gather gives up on is read whole by the import, so only the whole file's own result may say so: the
            // gather's none is a difference when the whole file has bytes to gather.
            match gathered {
                None if of_whole.is_none() => {
                    WHOLE.fetch_add(1, Relaxed);
                }
                Some(bytes) if Some(&bytes) == of_whole.as_ref() => {
                    GATHERED.fetch_add(1, Relaxed);
                }
                None | Some(_) => return Err(io::Error::other("DIFFER: the gather is not the whole file's")),
            }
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
    let (failed, secs) = run(&files, threads, |path| one(strategy, hint, path));
    report(
        strategy,
        threads,
        files.len(),
        secs,
        &format!("gathered {}, read whole {}, failed {failed}", GATHERED.load(Relaxed), WHOLE.load(Relaxed)),
    );
    Ok(())
}
