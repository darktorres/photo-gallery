//! The child process a cross-process test runs: the test binary spawns itself as a holder, which takes a hold on a file (a
//! catalog's, a cache's, a `.live` marker), makes its `ready` file, and keeps the hold until its `release` file appears.
//! The holds are the operating system's, not one process's. Every crate's cross-process tests use this one set of names
//! (`inputs::HOLDER_*`), and each names its holder test `holder`: the child runs that test with `--exact holder`, and the
//! test does nothing unless [`Holder::from_env`] finds the handshake.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use crate::inputs;

/// How long a holder keeps its hold waiting for its release file: a test that never releases it fails there, not in a hang.
const RELEASE_WAIT: Duration = Duration::from_secs(60);

/// Spawns this test binary as a holder of `path`, in `mode` (what the holder test makes of it: a hold's kind, or a
/// catalog's id for a cache). The child makes `ready` once it has its hold and keeps the hold until `release` exists.
pub fn spawn(path: &Path, mode: &str, ready: &Path, release: &Path) -> io::Result<Child> {
    Command::new(std::env::current_exe()?)
        .args(["--exact", "holder"])
        .stdout(Stdio::null())
        .env(inputs::HOLDER_PATH, path)
        .env(inputs::HOLDER_MODE, mode)
        .env(inputs::HOLDER_READY, ready)
        .env(inputs::HOLDER_RELEASE, release)
        .spawn()
}

/// The handshake a holder was spawned with, as the child reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    /// The file the hold is taken on.
    pub path: PathBuf,
    /// The mode the parent asked for.
    pub mode: String,
    /// The file the holder makes once it has its hold.
    ready: PathBuf,
    /// The file whose appearance lets the holder go.
    release: PathBuf,
}

impl Holder {
    /// The handshake in this process's environment, or `None` when it was not spawned as a holder.
    pub fn from_env() -> Option<Holder> {
        Some(Holder {
            path: PathBuf::from(pg_platform::env::process(inputs::HOLDER_PATH)?),
            mode: pg_platform::env::process(inputs::HOLDER_MODE)?.into_string().ok()?,
            ready: PathBuf::from(pg_platform::env::process(inputs::HOLDER_READY)?),
            release: PathBuf::from(pg_platform::env::process(inputs::HOLDER_RELEASE)?),
        })
    }

    /// Makes the `ready` file (the hold is taken, and `_hold` is it), then keeps `_hold` until the `release` file exists.
    pub fn hold_until_released<T>(&self, _hold: T) -> io::Result<()> {
        std::fs::write(&self.ready, b"")?;
        crate::wait_for_path(&self.release, RELEASE_WAIT);
        Ok(())
    }
}
