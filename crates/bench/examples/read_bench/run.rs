//! The threaded run of a read bench over its files.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

/// Runs `one` on each file, on `threads` threads in the files' order. Each thread keeps its own `S` (from `Default`),
/// which `one` updates for the files it reads. Gives the number of files that failed (each is named on stderr), the
/// threads' states, and the seconds the run took.
pub(crate) fn run<S, F>(files: &[PathBuf], threads: usize, one: F) -> (usize, Vec<S>, f64)
where
    S: Default + Send,
    F: Fn(&Path, &mut S) -> io::Result<()> + Sync,
{
    let next = AtomicUsize::new(0);
    let started = Instant::now();
    let (failed, states) = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut state = S::default();
                    let mut failed = 0;
                    while let Some(path) = files.get(next.fetch_add(1, Relaxed)) {
                        if let Err(e) = one(path, &mut state) {
                            failed += 1;
                            eprintln!("{}: {e}", path.display());
                        }
                    }
                    (failed, state)
                })
            })
            .collect();
        let mut failed = 0;
        let mut states = Vec::with_capacity(workers.len());
        for worker in workers {
            let (count, state) = worker.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            failed += count;
            states.push(state);
        }
        (failed, states)
    });
    (failed, states, started.elapsed().as_secs_f64())
}
