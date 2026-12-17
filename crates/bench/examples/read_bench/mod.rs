//! The read benches' shared parts (`jpeg_read_bench`, `png_read_bench`): a file whose reads are counted, its open (with the
//! read hint `FLAGS` names), the folder walk, the threaded run over the files, and the result line. Each bench keeps its
//! own strategies.

#![expect(clippy::print_stdout, clippy::print_stderr, reason = "a benchmark prints its results")]

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use pg_model::bytes::ByteUnits;
use pg_platform::file::{ReadHint, open_read_hinted};
use pg_platform::native::{NativePath, set_os_str};

pub(crate) static READ_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static READ_CALLS: AtomicU64 = AtomicU64::new(0);

/// A file whose reads are counted.
pub(crate) struct Counted(File);

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        READ_BYTES.fetch_add(u64::try_from(n).unwrap_or(0), Relaxed);
        READ_CALLS.fetch_add(1, Relaxed);
        Ok(n)
    }
}

impl Seek for Counted {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.seek(pos)
    }
}

/// The read hint the environment's `FLAGS` names: `random` or `seq` (the file's open flags, Windows), or nothing for the
/// plain open. Any other word is an error, so a typo is not a plain open.
pub(crate) fn hint_from_flags() -> io::Result<Option<ReadHint>> {
    match std::env::var("FLAGS").unwrap_or_default().as_str() {
        "" => Ok(None),
        "random" => Ok(Some(ReadHint::Random)),
        "seq" => Ok(Some(ReadHint::Sequential)),
        other => Err(io::Error::other(format!("FLAGS: {other:?} is not random or seq"))),
    }
}

/// The file at `path`, opened with `hint` (`None`: the plain open), its reads counted.
pub(crate) fn open(path: &Path, hint: Option<ReadHint>) -> io::Result<Counted> {
    let mut native = NativePath::default();
    set_os_str(&mut native, path.as_os_str());
    Ok(Counted(open_read_hinted(&native, hint)?))
}

/// The whole file, read from its start.
pub(crate) fn whole(file: &mut Counted) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The files under `dir` that `wanted` takes, depth first.
fn collect(dir: &Path, wanted: &dyn Fn(&Path) -> bool, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, wanted, out)?;
        } else if wanted(&path) {
            out.push(path);
        }
    }
    Ok(())
}

/// The files to read, in order: the lines of the `LIST` file as they are, or else the folder's files that `wanted` takes,
/// by name. Every `every`th of them (`every` is at least 1).
pub(crate) fn files(root: &Path, wanted: &dyn Fn(&Path) -> bool, every: usize) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    if let Ok(list) = std::env::var("LIST") {
        files = std::fs::read_to_string(list)?.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect();
    } else {
        collect(root, wanted, &mut files)?;
        files.sort();
    }
    Ok(files.into_iter().step_by(every).collect())
}

/// Runs `one` on each file, on `threads` threads in the files' order, and gives the number of files that failed (each
/// is named on stderr) and the seconds the run took.
pub(crate) fn run<F>(files: &[PathBuf], threads: usize, one: F) -> (usize, f64)
where
    F: Fn(&Path) -> io::Result<()> + Sync,
{
    let next = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let started = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(path) = files.get(next.fetch_add(1, Relaxed)) {
                    if let Err(e) = one(path) {
                        failed.fetch_add(1, Relaxed);
                        eprintln!("{}: {e}", path.display());
                    }
                }
            });
        }
    });
    (failed.load(Relaxed), started.elapsed().as_secs_f64())
}

/// The result line of a run: the strategy, the threads, the label (`PG_LABEL`), the rate, the bytes and calls read, and
/// `counts`, the bench's own tallies in words.
pub(crate) fn report(strategy: &str, threads: usize, files: usize, secs: f64, counts: &str) {
    let mb = |b: u64| pg_model::num::size(b) / f64::MIB;
    let n = f64::from(u32::try_from(files).unwrap_or(u32::MAX));
    let read = READ_BYTES.load(Relaxed);
    println!(
        "{strategy:6} t{threads:<2} {:24} {:6.0} files/s {secs:6.2} s  read {:6.0} MB ({:4.0} MB/s) in {:7} calls; {counts}",
        std::env::var(pg_testkit::inputs::LABEL).unwrap_or_default(),
        n / secs,
        mb(read),
        mb(read) / secs,
        READ_CALLS.load(Relaxed),
    );
}
