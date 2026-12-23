//! The catalog: SQLite in WAL mode, the source of truth for files, analyses, pairs and ratings.
//!
//! File identity is (volume serial, NTFS file ID), so moves and renames need no re-analysis. An analysis
//! row records what it was computed from: the size, mtime, catalog rotation and kind, and the pipeline version.
//! When any differ, the file is pending again (`files.pending`, kept by triggers). That is all the resumability
//! there is: every batch is one transaction, and the work list is an index.
//!
//! The thumbnails' work is tracked the same way: whatever a thumbnail depends on changing gives the file the next
//! number of a change sequence (`files.seq`, from `meta.seq`), so the thumbnail pass looks only at files changed
//! since it last looked (the thumbs pass's merge, `pg_thumbs`, over [`Catalog::thumb_candidates`]).
//!
//! A module the docs call a leaf (below `core`) is one whose types `Catalog`'s methods take or return. The compiler
//! graph puts an inherent method in its type's module, so a type named in those signatures has to sit below `core` too.

#![forbid(unsafe_code)]

// The SQL macros are declared first: `macro_rules!` is textually scoped, so every module declared after
// this one can use them.
#[macro_use]
mod sql;

/// The rows a pass decodes and writes per commit (one transaction per batch): the import's, the borders', and the hashes'
/// (`pg_import`, `pg_borders`), which the benches use too.
pub const PASS_BATCH: usize = 500;

pub mod browse;
pub mod dups;
#[cfg(any(test, feature = "fixture"))]
pub mod fixture;
pub mod inbox;
pub mod ledger;
pub mod pair;
pub mod queue;

mod batch;
mod borders;
mod cache;
mod classify;
mod convert;
mod core;
mod counts;
mod current;
mod cursors;
mod deferred;
mod deferred_ddl;
mod drives;
pub use drives::DriveSource;
mod held_setting;
mod interrupt;
mod keyset;
mod lease;
mod lifecycle;
mod listing;
mod lookup;
mod open;
mod progress;
pub use progress::FreeSpace;
mod rebuild;
mod role;
mod root_sets;
mod roots;
mod scan_lease;
mod seen;
mod seen_count;
mod step;
mod subtree;
mod transaction;
mod tree;
mod tx;
mod types;
mod upgrade;
mod work;
mod writers;

mod error;
pub use error::{Error, Result, skip_while_upgrading};
mod removal;
pub use removal::{Discarded, Driven, Marker};
mod schema;

pub use self::core::{BoundedCache, Catalog, Reader};
pub use batch::WriteBatch;
pub use cursors::{Cursor, PAGE_ROWS, Page, PlaceholderMark};
pub use open::Prepare;
pub use role::Role;
pub use roots::{FolderRowReader, VolumeRecord};
pub use scan_lease::ScanLease;
pub use seen::{Probe, Relist};
pub use step::Step;
pub use transaction::{GiveUpGuard, Patience, PatienceGuard, give_up_writes_at, wait_for_writers};
pub use tx::Tx;
pub use types::{
    CatalogCounts, CropGap, CropSource, Folder, FolderRows, Listed, PairingMarks, PairingWork, PlaceholderWork, Prior,
    Rebuilt, Recorded, SCAN_LEASE_SECS, ScannedFile, SeenRow, Skip, SkipReason, Versions, VolumeSet, WorkItem,
    WriteTarget,
};
pub use upgrade::{Need, Progress};
pub use work::{CandidateRead, ThumbCandidate, WalkCandidate};
// The writers are reached through `Tx`'s accessors, which other crates call (the scan, the import, the borders and the
// thumbnails), and which name them in their signatures, so a caller can only name them if they are re-exported. Two of
// their argument types are re-exported because callers outside the crate build them (the import's hashes and pairs passes).
pub use writers::{
    AnalysisWriter, BordersWriter, LedgerWriter, OwedHashes, PairsBatch, PairsWriter, PairsWritten, PlaceholderWriter,
    ScanWriter,
};

#[cfg(test)]
mod missing_writes;
#[cfg(test)]
mod test_support;
