//! The walk's pacing: the batch size, the lease's renewal, the warnings and their limits, the walk's start (`Start`) and
//! its pacing as a whole (`Pacing`). The walk's own constants (`INLINE_ENTRIES`, `WORKERS`, `FRAMES_RAM`) are in `walk`.

use std::time::Duration;

use pg_model::bytes::ByteUnits;
use pg_model::rules::Path as RulePath;

/// Entries per batch: a batch is written once it holds this many, at a folder's end (a folder is never split, so a
/// folder larger than this is one batch of its own).
pub(crate) const BATCH: usize = 10_000;

/// The page cache a walk holds on its catalog connection, at least, in bytes (`Catalog::cache_at_least`), given back when the
/// walk ends. A batch inserts into the pages of `files`, `links`, `folders` and their indexes across the catalog, which the
/// lane's 8 MiB kept reading again and spilling (K in `docs/reference/FIRST_IMPORT.md`); the set aside indexes' builds sort in
/// it too. A fixed size chosen for speed: the cache holds at most this many pages, whatever the library's size.
pub const WALK_CACHE: u64 = 64 * u64::MIB;

/// How often a walk renews its lease while it is held up (a pause, a slow listing): well inside
/// `pg_catalog::SCAN_LEASE_SECS`, so a live walk's lease never expires.
pub(crate) const RENEW_EVERY: Duration = Duration::from_secs(20);

/// The unreadable folders and the refused mounts a scan warns, each, before it only counts them (its summary record
/// names the count).
pub(crate) const WARNED_FOLDERS: u64 = 20;

/// A batch's wait for the catalog's write lock from this long is warned, the first [`LOCK_WAITS_WARNED`] per scan.
pub(crate) const LOCK_WAIT_WARN: Duration = Duration::from_secs(1);

/// The lock-wait warnings a scan gives before it only counts them.
pub(crate) const LOCK_WAITS_WARNED: u64 = 5;

/// The walk's wait for a worker's listing that lasts this long is recorded at debug. A worker's wait for work is not an
/// event: it is the worker's `scan.worker_idle` tally, and its idle mark names why it waits.
pub(crate) const LONG_WAIT: Duration = Duration::from_secs(5);

/// A batch whose write (its lock wait, its records and its commit) took this long is recorded at info, not debug.
pub(crate) const SLOW_BATCH: Duration = Duration::from_secs(1);

/// A duration in whole milliseconds, for the records.
pub(crate) fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Where a walk starts: the root folder's full path and its location ([`crate::place::RootAt`]), its open handle, its device and its
/// volume.
pub(crate) struct Start<'a, D> {
    pub(crate) path: &'a RulePath,
    pub(crate) at: crate::place::RootAt,
    pub(crate) dir: D,
    pub(crate) device: Option<u64>,
    pub(crate) volume: u64,
}

/// The walk's pacing: its batch size, how often its lease is renewed, how many workers list ahead of it, how many pending
/// frames are held in RAM before they spill (`FRAMES_RAM`), the most rows and entries a folder is kept inline
/// (`INLINE_ENTRIES`), and the bound on the workers' listings held ahead of the walk (`AHEAD_ENTRIES`); production uses
/// those three constants, and the tests use small ones.
#[derive(Clone, Copy)]
pub(crate) struct Pacing {
    pub(crate) batch: usize,
    pub(crate) renew_every: Duration,
    pub(crate) workers: usize,
    pub(crate) frames_ram: usize,
    pub(crate) inline_entries: usize,
    pub(crate) ahead_entries: usize,
}
