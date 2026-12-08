//! What a scan counts ([`ScanStats`]), the folders under a root that it did not walk into ([`RefusedMount`]), and the rows
//! the walks in flight hold in their `seen` sets ([`seen_rows`], kept by [`SeenCount`]).

use std::sync::atomic::{AtomicU64, Ordering};

use pg_catalog::pair::Pairing;
use pg_model::ids::ScanId;
use pg_model::notice::FileFailure;
use pg_model::refusal::RefusedReason;
use pg_model::rules::Path as RulePath;

/// What a scan of a root did. The counts are for the report; `pairing`'s replaced rows and dropped temp files are for the
/// caller to act on after the scan's commit (the thumbnails and the temp files of the replaced files).
#[derive(Debug, Default)]
pub struct ScanStats {
    /// The folders walked.
    pub folders: u64,
    /// The files seen in the walk.
    pub files: u64,
    /// Files new, moved, renamed, rewritten or back from missing.
    pub changed: u64,
    /// Files marked missing.
    pub missing: u64,
    /// Folders that couldn't be read (each is in the catalog's folder ledger).
    pub errors: u64,
    /// False when stopped early; nothing is marked missing then.
    pub complete: bool,
    /// The first folders that couldn't be read (`FAILURES_KEPT`).
    pub failures: Vec<FileFailure>,
    /// Paths of the same file (a hard link, or a row of another root) that were skipped, not recorded.
    pub duplicates: u64,
    /// Reparse points indexed without following them: a file's row is kept, a folder's subtree is kept.
    pub skipped_reparse: u64,
    /// Folders not descended into because they were already on the path (a bind-mount cycle).
    pub loops: u64,
    /// Folders under the root on another device whose file system is refused (a network or pseudo file system mounted under
    /// a local root). Their files are not seen, so their rows are left as they are. Each is in the folder ledger.
    pub refused_mounts: u64,
    /// The first of those folders, with the reason (`FAILURES_KEPT`).
    pub refused_mount_list: Vec<RefusedMount>,
    /// What the pairing did: its counts, and the replaced rows and dropped temp files the caller acts on.
    pub pairing: Pairing,
    /// The walk's `scans` row, which its writes are stamped with and its records name (`scan_id`); `None` only in a
    /// `ScanStats` made by hand.
    pub scan: Option<ScanId>,
}

/// A folder under a scanned root that the scan didn't walk into, because its file system is refused: the folder, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedMount {
    /// The folder under the scanned root that is not walked into.
    pub mount: RulePath,
    /// Why its file system is refused.
    pub reason: RefusedReason,
}

/// The rows the walks in flight hold in their `seen` sets, summed over the walks ([`SeenCount`] keeps it).
pub(crate) static SEEN_ROWS: AtomicU64 = AtomicU64::new(0);

/// The rows the walks in flight hold in their `seen` sets, summed over the walks: the gauge `scan.seen_rows` reads it. An
/// atomic load, so a reader takes no lock and emits nothing.
pub fn seen_rows() -> u64 {
    SEEN_ROWS.load(Ordering::Relaxed)
}

/// One walk's share of [`SEEN_ROWS`]: each file the walk adds to its `seen` set is counted here, and the share leaves the
/// total when the walk ends, however it ends (a return, an error, a panic).
pub(crate) struct SeenCount {
    total: &'static AtomicU64,
    held: u64,
}

impl SeenCount {
    /// A walk's share of `total`, with nothing held yet.
    pub(crate) fn new(total: &'static AtomicU64) -> SeenCount {
        SeenCount { total, held: 0 }
    }

    /// One more row in the walk's `seen` set.
    pub(crate) fn added(&mut self) {
        self.held = self.held.saturating_add(1);
        self.total.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for SeenCount {
    fn drop(&mut self) {
        self.total.fetch_sub(self.held, Ordering::Relaxed);
    }
}
