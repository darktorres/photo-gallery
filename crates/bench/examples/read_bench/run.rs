//! The threaded run of a read bench over its files.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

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
