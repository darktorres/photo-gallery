//! Scanner: walks a folder tree and records every media file's identity, size and mtime in the catalog (which
//! files are media: `media::Ext::of_name`).
//!
//! The listing is the platform's (`pg_platform::dir::Lister`): each entry's identity comes with its size and times,
//! without opening the files (on Windows the NTFS file ID, whose record number the import sorts by; on Linux the inode
//! on the volume's UUID). The identity is what keeps a moved or renamed file's analysis. Which folders are taken is
//! `refusal`'s, from the platform's facts.
//!
//! Names and folders are exact: a listed name is a [`Name`](pg_model::name::Name) (its units as the system gave them), a
//! folder is a [`RulePath`](pg_model::rules::Path) that the walk extends by its names, and a folder is opened by its
//! units. Nothing is decoded lossily.
//!
//! Identity and pairing: a file is recorded by its volume and file ID; a file the catalog has no row for is
//! paired at the end of the scan (`pg_catalog::ScanLease::pair_after_scan`), which is what makes a renumbered volume or a file moved
//! while the app was closed keep its ratings.
//!
//! The catalog's write lock is never held across the file system or a wait (the write-lock section of the module docs, W2). A folder is
//! listed outside any transaction, into the batch being built, with the catalog's rows for its files as they were
//! before its listing (`Catalog::folder_rows`, `Catalog::prior_states`); a full batch is written in one short write
//! transaction, which changes only the rows still as they were read (a write-back from the listing to the write is
//! kept). A pause or a stop writes the batch built
//! first, then waits with nothing held. Two walks of overlapping folders never interleave: a walk holds the scan lease
//! of its folder (`Catalog::begin_scan`), renewed with each batch and through a pause, and a walk refused one is
//! [`ScanError::Busy`].
//!
//! ## The scan and the write lock
//!
//! A walk never holds the catalog's write lock across the file system or a wait (`pg_scan`):
//!
//! - Each folder is listed outside any transaction, into the batch being built, with the catalog's `(size, mtime)` of its
//!   files as they were before the listing: the folder's rows are read just before it (`Catalog::folder_rows`), and a
//!   file whose row is elsewhere is looked up by identity after it, a row changed since the listing began counting as
//!   none (`Catalog::prior_states`: a write-back through a hard link's other name). A batch is written at a folder
//!   boundary once it holds `BATCH`
//!   (10 000) entries, in one short write transaction (folder rows, the files seen, the new files, the folder ledger's
//!   rows), and committed at once. A folder larger than a batch is held whole.
//! - The batch changes a file's row only where it still has the size and mtime that were read and no write of the app's
//!   into it is in progress (`not_being_written!`): a write-back committed between the listing and the batch is kept, and
//!   the file is only marked seen; the next walk lists its new state. Stamps such as `files.seq` are not compared, since
//!   imports, Retry and rotations bump them.
//! - A pause or a stop first writes the batch built, then waits with no transaction open. `mark_missing` still runs only at
//!   the end of a complete walk. Pairing (`pair_after_scan`) and `mark_missing` run in batches of at most 1000 rows, each in
//!   its own transaction.
//! - **Two walks of overlapping folders never interleave** (one is inside the other): a walk holds a **scan lease**
//!   (`scan_leases`, `Catalog::begin_scan`, which refuses when an unexpired lease covers an overlapping folder). The walk
//!   renews it with each batch and every 20 s while it is held up; one with no heartbeat for `SCAN_LEASE_SECS` (60 s) is a
//!   crashed process's, and expires. It is given back in `mark_missing`'s last transaction, or when the `ScanLease` is
//!   dropped (a stop, an error, a panic). A refused walk is `ScanError::Busy`: the job puts it back on its queue and tries
//!   again after 5 s (`BUSY_RETRY`); a scan that finds another process scanning fails, or is retried (`BUSY_RETRY`).
//! - Workers list folders ahead of the walk (`worker`), each with a read-only connection of its own that reads a folder's
//!   rows and nothing else: they hold no lock, and their listings are consumed by the walk in walk order. A worker's
//!   listing offers its folder's nearest subfolders, so the workers list ahead of the walk down the tree (`pool`).
//! - **Every write transaction of a walk holds the lease first**: the batches', the pairing's and the missing marks'.
//!   Removing the library folder takes the leases of the walks under it, in the transaction that marks its files missing
//!   (`Catalog::remove_root`), in any process; the walk's next write then writes nothing, and the walk ends as
//!   `ScanError::Removed`. So nothing of a removed folder is written again, by the walk's last batch or by a rebind of
//!   its pairing.
//!
//! So the walk's write lock is held for one batch write's milliseconds, and a paused scan holds nothing.

#![forbid(unsafe_code)]

mod error;
#[cfg(any(test, feature = "bench"))]
pub mod fake;
mod folders;
mod frames;
mod holds;
mod job;
mod listing;
mod order;
mod pace;
mod place;
mod pool;
mod refusal;
mod run;
mod skip;
mod stats;
#[cfg(feature = "bench")]
pub mod synthetic;
mod walk;

#[cfg(test)]
mod tests;

pub use error::{Error, ScanError, Space};
pub use listing::Listing;
pub use stats::{RefusedMount, ScanStats, seen_rows};

pub use pace::WALK_CACHE;
pub use run::{check_folder, scan};
#[cfg(feature = "bench")]
pub use run::{scan_with, scan_with_batch};
