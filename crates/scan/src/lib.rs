//! Scanner: walks a folder tree and records every media file's identity, size and mtime in the catalog (which
//! files are media: `media::Ext::of_name`).
//!
//! The listing is the platform's (`pg_platform::dir::Lister`): each entry's identity comes with its size and times,
//! without opening the files (on Windows the NTFS file ID, whose record number the import sorts by; on Linux the inode
//! on the volume's UUID). The identity is what keeps a moved or renamed file's analysis. Which folders are taken is
//! `refusal`'s, from the platform's facts.
//!
//! Names and folders are exact: a listed name is a [`Name`] (its units as the system gave them), a folder is a
//! [`RulePath`] that the walk extends by its names, and a folder is opened by its units. Nothing is decoded lossily.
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
//!   rows and nothing else: they hold no lock, and their listings are consumed by the walk in walk order.
//! - **Every write transaction of a walk holds the lease first**: the batches', the pairing's and the missing marks'.
//!   Removing the library folder takes the leases of the walks under it, in the transaction that marks its files missing
//!   (`Catalog::remove_root`), in any process; the walk's next write then writes nothing, and the walk ends as
//!   `ScanError::Removed`. So nothing of a removed folder is written again, by the walk's last batch or by a rebind of
//!   its pairing.
//!
//! So the walk's write lock is held for one batch write's milliseconds, and a paused scan holds nothing.

#![forbid(unsafe_code)]

use std::io;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use pg_catalog::Catalog;
use pg_catalog::pair::Pairing;
use pg_jobs::control::Control;
use pg_model::media::Ext;
use pg_model::name::Name;
use pg_model::notice::FileFailure;
use pg_model::refusal::RefusedReason;
use pg_model::rules::{Path as RulePath, PathRules};
use pg_platform::dir::{Entry, Lister};
use pg_platform::names::units_of;
use pg_platform::native::{PATH_RULES, Unit};
use pg_span::Counts;

use walk::{FRAMES_RAM, INLINE_ENTRIES, WORKERS, walk_leased};

#[cfg(any(test, feature = "bench"))]
pub mod fake;
mod frames;
mod order;
mod refusal;
#[cfg(feature = "bench")]
pub mod synthetic;
mod walk;

/// The folder listing a scan reads with: the platform's [`Lister`], or a fake in the tests and the benches
/// (`fake::TreeListing`). A listing runs on the walk's thread, and on the worker threads that list folders ahead of
/// it, each with a lister of its own ([`Listing::fresh`]).
pub trait Listing: Send {
    /// An open folder, as [`Listing::open`] gives it.
    type Dir;
    /// Opens the folder at `path` for listing.
    fn open(&mut self, path: &[Unit]) -> io::Result<Self::Dir>;
    /// The device the folder is on, as its entries number theirs (`Entry::device`): none where every folder is on one
    /// volume (Windows).
    fn device(&self, dir: &Self::Dir) -> Option<u64>;
    /// The volume the folder is on: the root's. A folder below it has its volume from its entry (`volume_of_device`).
    fn volume(&mut self, dir: &Self::Dir) -> io::Result<u64>;
    /// Passes each entry of the open folder to `each`, in the order the system lists them, until the listing ends or
    /// `each` breaks it: the result is then `Break`, and no entry after the one it broke on is given.
    fn each(&mut self, dir: &Self::Dir, each: impl FnMut(Entry<'_>) -> ControlFlow<()>) -> io::Result<ControlFlow<()>>;
    /// The identity of device `device`, from `probe`, a path on it. Kept, so that a second device with the same identity
    /// is told apart. The walk calls it on its own thread, in the order it lists the folders: the identities are the
    /// same as a walk with no workers gives.
    fn volume_of_device(&mut self, device: u64, probe: &[Unit]) -> u64;
    /// Whether the folder at `path`, on a device other than the root's, may be walked into: the reason it may not, if not.
    fn check_mount(&mut self, path: &[Unit]) -> Result<(), RefusedReason>;
    /// How many devices were given their device number as their identity (no UUID, or the UUID of another device).
    fn fallback_volumes(&self) -> u64;
    /// A lister of its own for a worker thread. A worker only lists, so it starts with no device identities.
    fn fresh(&self) -> Self;
}

impl Listing for Lister {
    type Dir = pg_platform::dir::Dir;

    fn open(&mut self, path: &[Unit]) -> io::Result<Self::Dir> {
        Lister::open(self, path)
    }

    fn device(&self, dir: &Self::Dir) -> Option<u64> {
        Lister::device(self, dir)
    }

    fn volume(&mut self, dir: &Self::Dir) -> io::Result<u64> {
        Lister::folder_volume(self, dir)
    }

    fn each(&mut self, dir: &Self::Dir, each: impl FnMut(Entry<'_>) -> ControlFlow<()>) -> io::Result<ControlFlow<()>> {
        Lister::each(self, dir, each)
    }

    fn volume_of_device(&mut self, device: u64, probe: &[Unit]) -> u64 {
        Lister::map_device(self, device, probe)
    }

    fn check_mount(&mut self, path: &[Unit]) -> Result<(), RefusedReason> {
        refusal::check_mount(path)
    }

    fn fallback_volumes(&self) -> u64 {
        Lister::fallback_volumes(self)
    }

    fn fresh(&self) -> Lister {
        Lister::new()
    }
}

/// A folder name the walk does not descend into.
struct NameRule {
    /// The name, or its start when `prefix` is set (`.Trash-` matches `.Trash-1000`).
    name: &'static str,
    prefix: bool,
    /// Whether ASCII case is ignored in the comparison (NTFS names are case-insensitive; Posix names are exact).
    ignore_case: bool,
}

impl NameRule {
    fn matches(&self, name: &[u8]) -> bool {
        let want = self.name.as_bytes();
        let head = if self.prefix { name.get(..want.len()) } else { (name.len() == want.len()).then_some(name) };
        head.is_some_and(|head| if self.ignore_case { head.eq_ignore_ascii_case(want) } else { head == want })
    }
}

/// Skipped under every rule set, without case: the NTFS system folders, which a drive Windows has used carries. Mounted on
/// Linux, their deleted files would be walked as the library's.
const SKIP_ANY: &[NameRule] = &[
    NameRule { name: "$RECYCLE.BIN", prefix: false, ignore_case: true },
    NameRule { name: "System Volume Information", prefix: false, ignore_case: true },
];

/// Skipped on Windows, without case (NTFS names).
const SKIP_WINDOWS: &[NameRule] = &[NameRule { name: "_quarantine", prefix: false, ignore_case: true }];

/// Skipped on Posix, exactly: the trash, cache, thumbnail and system folders of the usual file managers and NAS systems
/// (`Pics` and `pics` are different folders there).
const SKIP_POSIX: &[NameRule] = &[
    NameRule { name: "lost+found", prefix: false, ignore_case: false },
    NameRule { name: ".Trash", prefix: false, ignore_case: false },
    NameRule { name: ".Trash-", prefix: true, ignore_case: false },
    NameRule { name: ".Trashes", prefix: false, ignore_case: false },
    NameRule { name: ".cache", prefix: false, ignore_case: false },
    NameRule { name: ".thumbnails", prefix: false, ignore_case: false },
    NameRule { name: "@eaDir", prefix: false, ignore_case: false },
    NameRule { name: "_quarantine", prefix: false, ignore_case: false },
];

/// Whether the walk does not descend into a folder named `name` under `rules`.
fn skipped_name(rules: PathRules, name: &[u8]) -> bool {
    let own = match rules {
        PathRules::Windows => SKIP_WINDOWS,
        PathRules::Posix => SKIP_POSIX,
    };
    SKIP_ANY.iter().chain(own).any(|skip| skip.matches(name))
}

/// Entries per batch: a batch is written once it holds this many, at a folder's end (a folder is never split, so a
/// folder larger than this is one batch of its own).
const BATCH: usize = 10_000;

/// How often a walk renews its lease while it is held up (a pause, a slow listing): well inside
/// `pg_catalog::SCAN_LEASE_SECS`, so a live walk's lease never expires.
const RENEW_EVERY: Duration = Duration::from_secs(20);

/// The unreadable folders and the refused mounts a scan warns, each, before it only counts them (its summary record
/// names the count).
const WARNED_FOLDERS: u64 = 20;

/// A batch's wait for the catalog's write lock from this long is warned, the first [`LOCK_WAITS_WARNED`] per scan.
const LOCK_WAIT_WARN: Duration = Duration::from_secs(1);

/// The lock-wait warnings a scan gives before it only counts them.
const LOCK_WAITS_WARNED: u64 = 5;

/// A wait for a worker's listing, or a worker's wait for work, that lasts this long is recorded at debug.
const LONG_WAIT: Duration = Duration::from_secs(5);

/// A duration in whole milliseconds, for the records.
fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// A folder or a media file in a listing. Files the library doesn't hold aren't listed.
struct DirEntry {
    name: Name,
    /// `None` for a folder.
    ext: Option<Ext>,
    file_id: u64,
    size: u64,
    mtime: i64,
    /// A reparse point (a junction, a symlink, or a cloud placeholder's reparse data): never followed.
    reparse: bool,
    /// The device the entry is on as its listing numbers it (`Entry::device`); `None` on the folder's own volume.
    device: Option<u64>,
    created: Option<i64>,
}

/// Whether an entry is on a device other than its folder's: both devices are known, and they differ. Where the platform
/// has one volume per folder (no devices), none is.
fn other_device(e: &DirEntry, folder: Option<u64>) -> bool {
    matches!((e.device, folder), (Some(device), Some(own)) if device != own)
}

/// The folder at `path`, opened for listing: by its units, as the system takes them.
fn open_folder<L: Listing>(lister: &mut L, rules: PathRules, path: &RulePath) -> io::Result<L::Dir> {
    lister.open(&units_of(&rules.join(path)))
}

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
    /// Devices whose identity is their device number, not a file system's UUID: their identities can change at a restart.
    pub volume_fallbacks: u64,
    /// What the pairing did: its counts, and the replaced rows and dropped temp files the caller acts on.
    pub pairing: Pairing,
}

/// A folder under a scanned root that the scan didn't walk into, because its file system is refused: the folder, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedMount {
    /// The folder under the scanned root that is not walked into.
    pub mount: RulePath,
    /// Why its file system is refused.
    pub reason: RefusedReason,
}

/// What a scan's own steps couldn't do: the catalog failed (`Catalog`, with the words of the step it was on, when a step
/// added some), a walk's state didn't hold what the walk needed (`Invalid`), or a file couldn't be read (`Io`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The catalog failed (its own error, `pg_catalog::Error`).
    #[error(transparent)]
    Catalog(#[from] pg_catalog::Error),
    /// The walk's state didn't hold what the walk needed (a folder neither listed nor being listed, a catalog that gave
    /// another number of rows than the files it was asked about).
    #[error("{0}")]
    Invalid(String),
    /// A step of the scan that failed, with the words of the step and the error under them.
    #[error("{what}")]
    Step {
        /// The step, in words.
        what: String,
        /// The error under the step.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync + 'static>,
    },
    /// A file or a folder the scan read couldn't be read (the file system's error).
    #[error(transparent)]
    Io(#[from] io::Error),
    /// The frames' spill (`pg_spill`): a claim of the scratch disk that doesn't fit, a write that ran out of room, or a
    /// record that doesn't decode.
    #[error(transparent)]
    Spill(#[from] pg_spill::Error),
}

/// The scan's internal result: its errors are [`Error`]; the public [`ScanError`] wraps them.
pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// The step `what` failed on `source` (a catalog step's error, or a file system's).
    fn step<E>(what: impl Into<String>, source: E) -> Error
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        Error::Step { what: what.into(), source: Box::new(source) }
    }

    /// The walk's state held something the walk did not expect, as `message`.
    fn invalid(message: impl Into<String>) -> Error {
        Error::Invalid(message.into())
    }
}

/// Why a scan didn't run, or didn't finish: the folder is refused (before any walk; the refusal is in the folder
/// ledger), a walk of an overlapping folder holds its lease (nothing was written: try again once it ends), the folder
/// was removed from the library while it was walked (nothing more was written: there is nothing to try again), the
/// walk's lease expired while it was held up (nothing more was written: walk it again), or the scan failed (its batches
/// before the error are in).
///
/// A walk that ended after its pairing began carries what the pairing's committed batches did (`pairing`): their
/// replaced rows' thumbnails and their dropped temp files are the caller's to act on, as after a walk that completed
/// (section 5). Before the pairing, it is empty.
#[derive(Debug)]
pub enum ScanError {
    /// The folder is refused: its file system, or where it is, keeps the scan out (the reason says which).
    Refused(RefusedReason),
    /// Another walk of `root` (a folder that overlaps the one asked for) is running; `holder` says whose
    /// (`pg_catalog::Error::ScanBusy`). The root is kept as its path, so it is shown and compared as the catalog holds it.
    Busy {
        /// The folder the other walk holds, as the catalog holds its path.
        root: RulePath,
        /// Who holds the other walk, as the catalog records it.
        holder: String,
    },
    /// The library folder that holds `root` was removed while the walk ran, in this process or another
    /// (`pg_catalog::Error::RootRemoved`): the removal took the walk's lease, and the walk's next write found it gone
    /// and wrote nothing. Its batches before the removal are in, and are marked missing with the folder's other files.
    Removed {
        /// The folder that was removed, as the catalog holds its path.
        root: String,
        /// What the pairing's committed batches did.
        pairing: Box<Pairing>,
    },
    /// The walk's lease expired while it was held up (`pg_catalog::Error::LeaseLost`): another walk may have begun, so it
    /// wrote nothing more. The folder is still in the library; walking it again starts from its root.
    LeaseLost {
        /// The folder whose walk lost its lease, as the catalog displays it.
        root: String,
        /// What the pairing's committed batches did.
        pairing: Box<Pairing>,
    },
    /// The scan failed for another reason (see [`Error`]).
    Failed {
        /// Why.
        error: Error,
        /// What the pairing's committed batches did.
        pairing: Box<Pairing>,
    },
    /// A disk was full (3.1, "Out of space"): the state is the one a crash would leave. The walk's batches before the failed
    /// one are in, the open batch was rolled back, and the frames' spill was dropped. A walk that is run again starts from
    /// its root.
    OutOfSpace {
        /// Which disk was full.
        space: Space,
        /// What the pairing's committed batches did.
        pairing: Box<Pairing>,
    },
}

/// Which disk was full, for [`ScanError::OutOfSpace`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    /// The scratch disk: the walk's pending folders, spilled past their RAM limit (`<catalog>.scratch`).
    Scratch,
    /// The catalog's disk: a batch's write, or the pairing's (SQLite's full disk).
    Catalog,
}

impl ScanError {
    /// What the pairing's committed batches did before the scan ended with this error (empty when it never began).
    pub fn pairing(&self) -> Option<&Pairing> {
        match self {
            ScanError::Removed { pairing, .. }
            | ScanError::LeaseLost { pairing, .. }
            | ScanError::Failed { pairing, .. }
            | ScanError::OutOfSpace { pairing, .. } => Some(pairing.as_ref()),
            ScanError::Refused(_) | ScanError::Busy { .. } => None,
        }
    }
}

impl From<Error> for ScanError {
    fn from(error: Error) -> ScanError {
        ScanError::Failed { error, pairing: Box::default() }
    }
}

impl From<pg_catalog::Error> for ScanError {
    fn from(e: pg_catalog::Error) -> ScanError {
        ScanError::from(Error::Catalog(e))
    }
}

/// A log's or the command line's text: a refusal by its code (its words are the client's), a failure with its causes.
impl std::fmt::Display for ScanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScanError::Refused(reason) => write!(f, "refused: {reason}"),
            ScanError::Busy { root, holder } => {
                write!(f, "a scan of {} is running ({holder})", PATH_RULES.display(root))
            }
            ScanError::Removed { root, .. } => write!(f, "{root} was removed from the library while it was scanned"),
            ScanError::LeaseLost { root, .. } => {
                write!(f, "the lease of the scan of {root} was lost (it expired while the walk was held up)")
            }
            ScanError::Failed { error, .. } => write!(f, "{error:#}"),
            ScanError::OutOfSpace { space, .. } => match space {
                Space::Scratch => write!(f, "out of disk space on the scratch disk (the scan's pending folders)"),
                Space::Catalog => write!(f, "out of disk space on the catalog's disk"),
            },
        }
    }
}

impl std::error::Error for ScanError {}

/// Whether the folder `root` may be scanned for its identities: the reason it may not, if not. The
/// scan makes this check first, and so does adding a folder to the library.
pub fn check_folder(rules: PathRules, root: &RulePath) -> Result<(), RefusedReason> {
    refusal::check_root(&units_of(&rules.join(root)), &pg_platform::names::disk_path(rules, root))
}

/// The volume `root` (a library folder) is on, as the walk stores its files' volume (`Listing::volume` of the folder,
/// the same identity the walk gives its files). A lane that walks `root` owns this volume. An error when the folder
/// can't be opened.
pub fn root_volume(rules: PathRules, root: &RulePath) -> io::Result<u64> {
    let mut lister = pg_platform::dir::Lister::new();
    let dir = open_folder(&mut lister, rules, root)?;
    Listing::volume(&mut lister, &dir)
}

/// Record the media files under `root` (a folder of the catalog's rules); files it no longer holds are marked missing.
/// A folder that [`check_folder`] refuses is [`ScanError::Refused`], before any walk: no scans row is written, nothing is
/// marked missing, and the refusal goes in the folder ledger (`Catalog::folder_refused`), which the next complete walk
/// of the folder, or of one above it, sweeps. A walk of an overlapping folder running is [`ScanError::Busy`].
pub fn scan(catalog: &mut Catalog, root: &RulePath, ctl: &Control) -> Result<ScanStats, ScanError> {
    if let Err(reason) = check_folder(catalog.rules(), root) {
        let recorded = catalog
            .folder_refused(root, &reason.to_string())
            .map_err(|e| Error::step(format!("recording that {} is refused", catalog.rules().display(root)), e))?;
        if recorded {
            ctl.ledger_changed();
        }
        tracing::info!(
            class = "refused",
            folder = %catalog.rules().display(root),
            reason = %reason,
            "scan refused: the folder's file system keeps the scan out"
        );
        return Err(ScanError::Refused(reason));
    }
    walk(catalog, root, ctl, &mut Lister::new())
}

/// [`scan`]'s walk over any listing, without the refusal check (which reads the folder itself): for the benches, which
/// walk a synthetic tree ([`synthetic::generate`]).
#[cfg(feature = "bench")]
pub fn scan_with<L: Listing>(
    catalog: &mut Catalog,
    root: &RulePath,
    ctl: &Control,
    lister: &mut L,
) -> Result<ScanStats, ScanError> {
    walk(catalog, root, ctl, lister)
}

/// Where a walk starts: the root folder's path, its open handle, its device and its volume.
struct Start<'a, D> {
    path: &'a RulePath,
    dir: D,
    device: Option<u64>,
    volume: u64,
}

/// The walk's pacing: its batch size, how often its lease is renewed, how many workers list ahead of it, how many pending
/// frames are held in RAM before they spill (`FRAMES_RAM`), and the most rows and entries a folder is kept inline
/// (`INLINE_ENTRIES`); production uses those two constants, and the tests use small ones.
#[derive(Clone, Copy)]
struct Pacing {
    batch: usize,
    renew_every: Duration,
    workers: usize,
    frames_ram: usize,
    inline_entries: usize,
}

/// The walk, over any listing: [`scan`] after its check. The root is opened and the lease taken; then the walk itself.
fn walk<L: Listing>(
    catalog: &mut Catalog,
    root: &RulePath,
    ctl: &Control,
    lister: &mut L,
) -> Result<ScanStats, ScanError> {
    walk_in_batches(catalog, root, ctl, lister, BATCH, RENEW_EVERY)
}

/// [`walk`], writing a batch once it holds `batch_size` entries ([`BATCH`]; the tests use small ones, to cross it), and
/// renewing the lease once `renew_every` has passed since the last renewal ([`RENEW_EVERY`]; the tests use a shorter one).
fn walk_in_batches<L: Listing>(
    catalog: &mut Catalog,
    root: &RulePath,
    ctl: &Control,
    lister: &mut L,
    batch_size: usize,
    renew_every: Duration,
) -> Result<ScanStats, ScanError> {
    let pacing = Pacing {
        batch: batch_size,
        renew_every,
        workers: WORKERS,
        frames_ram: FRAMES_RAM,
        inline_entries: INLINE_ENTRIES,
    };
    walk_paced(catalog, root, ctl, lister, pacing)
}

/// [`walk_in_batches`] with its pacing given whole: `pacing.workers` workers list folders ahead of the walk, each on a
/// read-only connection of its own. A catalog in memory has no file another connection can open, so its walk has none.
fn walk_paced<L: Listing>(
    catalog: &mut Catalog,
    root: &RulePath,
    ctl: &Control,
    lister: &mut L,
    pacing: Pacing,
) -> Result<ScanStats, ScanError> {
    // The scan's span: its setup, its walk and its post-walk work (pairing, missing marks) are its children. The
    // transaction time they cause is rolled up into it at each child's close (`catalog.tx.*`, `rollup`).
    let rules = catalog.rules();
    let pass = pg_span::pg_span!(
        tracing::Level::INFO,
        "pass.scan",
        pass = "scan",
        tally_scope = true,
        folder = %rules.display(root),
        changed = tracing::field::Empty,
        missing = tracing::field::Empty,
        folders = tracing::field::Empty,
        errors = tracing::field::Empty
    );
    let _pass = pass.enter();
    let setup = pg_span::pg_span!(tracing::Level::DEBUG, "scan.setup", folder = %rules.display(root)).entered();
    let root_dir =
        open_folder(lister, rules, root).map_err(|e| Error::step(format!("can't open {}", rules.display(root)), e))?;
    let root_device = lister.device(&root_dir);
    let root_volume =
        lister.volume(&root_dir).map_err(|e| Error::step(format!("the volume of {}", rules.display(root)), e))?;
    let mut lease = catalog.begin_scan(root).map_err(|e| match e {
        pg_catalog::Error::ScanBusy { root, holder } => {
            // Busy is the job's ordinary wait (it retries), so it is debug; the holder says whose walk it waits for.
            tracing::debug!(folder = %rules.display(&root), holder = %holder, "scan busy: another walk holds an overlapping folder");
            ScanError::Busy { root, holder }
        }
        e => ScanError::from(e),
    })?;
    drop(setup);
    // The lease is given back when it is dropped, however the walk ends (a complete walk gave it back already, in its
    // last transaction).
    let mut partial = Pairing::default();
    let walked = walk_leased(
        &mut lease,
        Start { path: root, dir: root_dir, device: root_device, volume: root_volume },
        ctl,
        lister,
        pacing,
        &mut partial,
    )
    .map_err(|error| {
        let pairing = Box::new(std::mem::take(&mut partial));
        if let Some(root) = removed(&error) {
            tracing::info!(class = "removed", root = %root, "scan ends: its folder was removed from the library while it was walked");
            ScanError::Removed { root, pairing }
        } else if let Some(root) = lost(&error) {
            tracing::info!(class = "lease_lost", root = %root, "scan ends: its lease expired while it was held up");
            ScanError::LeaseLost { root, pairing }
        } else if let Some(space) = out_of_space(&error) {
            tracing::info!(class = "out_of_space", ?space, error = %error, "scan ends: a disk is full");
            ScanError::OutOfSpace { space, pairing }
        } else {
            tracing::info!(class = "failed", error = %error, "scan failed");
            ScanError::Failed { error, pairing }
        }
    });
    // The walk's identity set is the walk's: it is emptied however the walk ended (a failure to empty it is left to the
    // next walk's start, which empties it too).
    let _ = lease.end_identities();
    if let Ok(stats) = &walked {
        pass.items(stats.files);
        pass.record("changed", stats.changed);
        pass.record("missing", stats.missing);
        pass.record("folders", stats.folders);
        pass.record("errors", stats.errors);
    }
    walked
}

/// Which disk was full, if that is what ended the walk with `e` (3.1, "Out of space"): the scratch disk, for the frames' spill
/// (a claim it has no room for, or a write that ran out), or the catalog's, for SQLite's full disk (`SQLITE_FULL`) in a
/// batch or the pairing. Anywhere in the chain of causes.
fn out_of_space(e: &Error) -> Option<Space> {
    if let Error::Spill(spill) = e {
        return match spill {
            pg_spill::Error::OutOfSpace { .. } | pg_spill::Error::DiskFull(_) => Some(Space::Scratch),
            _ => None,
        };
    }
    catalog_cause(e, |cause| cause.disk_full().then_some(())).map(|()| Space::Catalog)
}

/// The folder whose removal from the library ended the walk with `e` (`pg_catalog::Error::RootRemoved`, anywhere in its
/// chain), if that is what ended it.
fn removed(e: &Error) -> Option<String> {
    catalog_cause(e, |cause| match cause {
        pg_catalog::Error::RootRemoved { root } => Some(pg_platform::native::PATH_RULES.display(root)),
        _ => None,
    })
}

/// The folder whose walk lost its lease (`pg_catalog::Error::LeaseLost`, anywhere in `e`'s chain), if that is what ended it.
fn lost(e: &Error) -> Option<String> {
    catalog_cause(e, |cause| match cause {
        pg_catalog::Error::LeaseLost { root } => Some(root.clone()),
        _ => None,
    })
}

/// The first catalog error in `e`'s chain that `pick` answers for, with its answer.
fn catalog_cause<T>(e: &Error, pick: impl Fn(&pg_catalog::Error) -> Option<T>) -> Option<T> {
    // The catalog's error is wrapped transparently, so its source chain starts below it: it is matched here, and the
    // causes under the others are walked.
    if let Error::Catalog(catalog) = e
        && let Some(found) = pick(catalog)
    {
        return Some(found);
    }
    let mut cause = std::error::Error::source(e);
    while let Some(next) = cause {
        if let Some(found) = next.downcast_ref::<pg_catalog::Error>().and_then(&pick) {
            return Some(found);
        }
        cause = next.source();
    }
    None
}

/// The rows the walks in flight hold in their `seen` sets, summed over the walks ([`SeenCount`] keeps it).
static SEEN_ROWS: AtomicU64 = AtomicU64::new(0);

/// The rows the walks in flight hold in their `seen` sets, summed over the walks: the gauge `scan.seen_rows` reads it. An
/// atomic load, so a reader takes no lock and emits nothing.
pub fn seen_rows() -> u64 {
    SEEN_ROWS.load(Ordering::Relaxed)
}

/// One walk's share of [`SEEN_ROWS`]: each file the walk adds to its `seen` set is counted here, and the share leaves the
/// total when the walk ends, however it ends (a return, an error, a panic).
struct SeenCount {
    total: &'static AtomicU64,
    held: u64,
}

impl SeenCount {
    /// A walk's share of `total`, with nothing held yet.
    fn new(total: &'static AtomicU64) -> SeenCount {
        SeenCount { total, held: 0 }
    }

    /// One more row in the walk's `seen` set.
    fn added(&mut self) {
        self.held = self.held.saturating_add(1);
        self.total.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for SeenCount {
    fn drop(&mut self) {
        self.total.fetch_sub(self.held, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_catalog::Role;
    use pg_model::ledger::FolderFailure;
    use pg_platform::names::name_from_native;
    use std::ops::ControlFlow;
    use std::path::Path;
    use std::sync::Arc;

    use crate::fake::{self, TreeEntry, TreeListing};

    #[test]
    fn a_listed_name_is_kept_exactly() {
        // An unpaired surrogate (NTFS) or a byte no UTF-8 sequence holds (Unix): the units come back as they were
        // listed, where a lossy decode would have given U+FFFD.
        #[cfg(windows)]
        let units: Vec<Unit> = vec![0x61, 0xD800, 0x62];
        #[cfg(unix)]
        let units: Vec<Unit> = vec![0x61, 0xFF, 0x62];
        let name = name_from_native(&units);
        assert_eq!(units_of(name.as_bytes()), units);
        assert!(Ext::of_name_bytes(name.as_bytes()).is_none());
    }

    /// A file entry, on the folder's volume.
    fn file(name: &str, file_id: u64, size: u64) -> TreeEntry {
        TreeEntry {
            name: units_of(name.as_bytes()),
            folder: false,
            reparse: false,
            file_id,
            size,
            mtime: 1,
            device: None,
        }
    }

    /// A folder entry.
    fn folder(name: &str, file_id: u64) -> TreeEntry {
        TreeEntry {
            name: units_of(name.as_bytes()),
            folder: true,
            reparse: false,
            file_id,
            size: 0,
            mtime: 1,
            device: None,
        }
    }

    /// The fake tree of `tree` on `root_volume`, its folders spelled under the rules the tests catalog uses.
    fn fake_listing<S: AsRef<str>>(root_volume: u64, tree: &[(S, Vec<TreeEntry>)]) -> TreeListing {
        TreeListing::under(PATH_RULES, root_volume, tree)
    }

    /// The root path of the fake tree, under the rules the tests catalog uses.
    fn fake_root() -> RulePath {
        fake_root_under(pg_platform::native::PATH_RULES)
    }

    /// The root path of the fake tree under `rules`.
    fn fake_root_under(rules: PathRules) -> RulePath {
        rules.parse(&fake::path_of(rules, "")).unwrap()
    }

    /// One scan of the fake tree into a catalog, under the catalog's rules.
    fn scan_fake<S: AsRef<str>>(catalog: &mut Catalog, tree: &[(S, Vec<TreeEntry>)], root_volume: u64) -> ScanStats {
        let rules = catalog.rules();
        let root = fake_root_under(rules);
        catalog.add_root(&root).unwrap();
        let mut lister = TreeListing::under(rules, root_volume, tree);
        walk(catalog, &root, &Control::new(), &mut lister).unwrap()
    }

    fn catalog() -> Catalog {
        Catalog::prepare(Path::new(":memory:"), pg_catalog::Versions::current(), pg_platform::native::PATH_RULES)
            .unwrap()
    }

    #[test]
    fn an_entry_with_no_file_id_makes_its_folder_unreadable() {
        // The folder's other entries are not recorded either: the listing fails as a whole.
        let mut lister = fake_listing(1, &[("", vec![file("a.jpg", 7, 1), file("b.jpg", 0, 1)])]);
        let root = units_of(crate::fake::path_of(pg_platform::native::PATH_RULES, "").as_bytes());
        assert!(crate::walk::gather(&mut lister, &root, INLINE_ENTRIES, &mut || ControlFlow::Continue(())).is_err());
    }

    #[test]
    fn the_dot_entries_may_have_no_file_id() {
        let mut lister = fake_listing(1, &[("", vec![file(".", 0, 1), file("..", 0, 1), file("a.jpg", 7, 1)])]);
        let root = units_of(crate::fake::path_of(pg_platform::native::PATH_RULES, "").as_bytes());
        assert!(matches!(
            crate::walk::gather(&mut lister, &root, INLINE_ENTRIES, &mut || ControlFlow::Continue(())),
            Ok(crate::walk::Gathered::Entries(entries)) if entries.len() == 1
        ));
    }

    #[test]
    fn dot_folders_are_not_listed_and_media_is_recognised_in_any_case() {
        assert!(name_from_native(&units_of(b".")).is_dot());
        assert!(name_from_native(&units_of(b"..")).is_dot());
        assert!(!name_from_native(&units_of(b"...")).is_dot());
        assert!(Ext::of_name_bytes(b"a.mozjpeg.JPG").is_some());
    }

    #[test]
    fn a_reparse_file_keeps_its_row_and_gets_no_content() {
        // a.jpg is recorded; then it is a cloud placeholder (a reparse point) of another size. Its row stays, is seen
        // by the second scan, and keeps the size it had (nothing is read from the placeholder). b.jpg is new and a
        // placeholder: it gets no row at all.
        let mut c = catalog();
        scan_fake(&mut c, &[("", vec![file("a.jpg", 7, 1)])], 1);
        let placeholder = TreeEntry { reparse: true, ..file("a.jpg", 7, 99) };
        let stats =
            scan_fake(&mut c, &[("", vec![placeholder, TreeEntry { reparse: true, ..file("b.jpg", 8, 5) }])], 1);
        assert_eq!(stats.skipped_reparse, 2);
        assert_eq!(stats.missing, 0);
        let status = c.status().unwrap();
        assert_eq!((status.files, status.missing), (1, 0));
        // A reparse file is not a failure: the folder ledger has no row for it.
        assert!(c.failed_folders(10).unwrap().is_empty());
    }

    #[test]
    fn a_reparse_folder_is_not_descended_and_its_rows_are_kept() {
        let mut c = catalog();
        scan_fake(&mut c, &[("", vec![folder("sub", 20)]), ("sub", vec![file("a.jpg", 9, 1)])], 1);
        let link = TreeEntry { reparse: true, ..folder("sub", 20) };
        let stats = scan_fake(&mut c, &[("", vec![link]), ("sub", vec![])], 1);
        assert_eq!(stats.skipped_reparse, 1);
        // The subtree was not listed, so its file is not missing.
        assert_eq!(stats.missing, 0);
        assert_eq!(c.status().unwrap().missing, 0);
        // Nor is the reparse folder a failure: it is skipped, not recorded as unreadable or refused.
        assert!(c.failed_folders(10).unwrap().is_empty());
    }

    #[test]
    fn a_renumbered_volume_rebinds_every_row_and_loses_none() {
        // The same tree on volume 1, then on volume 2 (a device renumbered at a restart): every file is found again under its
        // new identity, none is ambiguous, and none is missing.
        let mut c = catalog();
        let tree = [("", vec![file("a.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("b.jpg", 8, 2)])];
        scan_fake(&mut c, &tree, 1);
        let stats = scan_fake(&mut c, &tree, 2);
        assert_eq!(
            (stats.pairing.rebound, stats.pairing.ambiguous, stats.pairing.unpaired_with_data, stats.missing),
            (2, 0, 0, 0)
        );
        assert_eq!(c.status().unwrap().files, 2);
    }

    #[test]
    fn a_complete_scan_with_a_reparse_folder_still_pairs_the_rest_of_the_root() {
        // c.jpg (file 5) in the root, a.jpg in sub, on volume 1. Then the root is on volume 2, sub is a link, and c.jpg
        // is d.jpg (moved while the app was closed): tier 2 pairs it, though the walk skipped sub, and sub's file is
        // kept as it was (neither missing nor a candidate).
        let mut c = catalog();
        let before = [("", vec![file("c.jpg", 5, 3), folder("sub", 20)]), ("sub", vec![file("a.jpg", 9, 1)])];
        scan_fake(&mut c, &before, 1);
        let link = TreeEntry { reparse: true, ..folder("sub", 20) };
        let stats = scan_fake(&mut c, &[("", vec![file("d.jpg", 5, 3), link]), ("sub", vec![])], 2);
        assert!(stats.complete);
        assert_eq!((stats.skipped_reparse, stats.pairing.rebound, stats.pairing.ambiguous), (1, 1, 0));
        assert_eq!(stats.missing, 0);
        assert_eq!(c.status().unwrap().missing, 0);
        assert!(c.failed_folders(10).unwrap().is_empty(), "a reparse folder is not a failure");
    }

    #[test]
    fn an_unreadable_folder_is_skipped_and_the_rest_of_the_root_is_paired() {
        // As above, with sub unreadable (the fake has no listing for it): the same pairing, and one error.
        let mut c = catalog();
        let before = [("", vec![file("c.jpg", 5, 3), folder("sub", 20)]), ("sub", vec![file("a.jpg", 9, 1)])];
        scan_fake(&mut c, &before, 1);
        let stats = scan_fake(&mut c, &[("", vec![file("d.jpg", 5, 3), folder("sub", 20)])], 2);
        assert!(stats.complete);
        assert_eq!((stats.errors, stats.pairing.rebound), (1, 1));
        assert_eq!(c.status().unwrap().missing, 0);
    }

    /// The keys the scan stores are the ones the grid looks folders up by: a folder ending in Σ
    /// after a letter (`ΟΔΥΣΣΕΥΣ`, whose final sigma lowercases differently from a whole-word fold) lists its files,
    /// alone and with its subfolders, under both rules.
    fn scanned_folders_list_their_files_in_the_grid(rules: PathRules) {
        use pg_model::query::{Query, Sort};

        let mut c = Catalog::prepare(Path::new(":memory:"), pg_catalog::Versions::current(), rules).unwrap();
        let tree = [
            ("", vec![folder("ΑΣ", 20), folder("ΟΔΥΣΣΕΥΣ", 21)]),
            ("ΑΣ", vec![file("a.jpg", 1, 1)]),
            ("ΟΔΥΣΣΕΥΣ", vec![file("b.jpg", 2, 1), folder("child", 22)]),
            ("ΟΔΥΣΣΕΥΣ/child", vec![file("c.jpg", 3, 1)]),
        ];
        let stats = scan_fake(&mut c, &tree, 1);
        assert_eq!((stats.files, stats.errors), (3, 0));
        let names = |rel: &str, recursive: bool| -> Vec<String> {
            let folder = rules.merge(&rules.parse(&fake::path_of(rules, rel)).unwrap());
            let entries = c.list_grid(&folder, recursive, &Query::default(), Sort::default()).unwrap();
            entries
                .iter()
                .filter_map(|e| c.details(e.id).unwrap()?.path.parts.last().map(|n| n.display().into_owned()))
                .collect()
        };
        assert_eq!(names("ΑΣ", false), ["a.jpg"]);
        assert_eq!(names("ΟΔΥΣΣΕΥΣ", false), ["b.jpg"]);
        assert_eq!(names("ΟΔΥΣΣΕΥΣ", true), ["b.jpg", "c.jpg"]);
        assert_eq!(names("ΟΔΥΣΣΕΥΣ/child", false), ["c.jpg"]);
        assert_eq!(names("", true), ["a.jpg", "b.jpg", "c.jpg"]);
    }

    #[test]
    fn scanned_folders_list_their_files_in_the_grid_windows() {
        scanned_folders_list_their_files_in_the_grid(PathRules::Windows);
    }

    #[test]
    fn scanned_folders_list_their_files_in_the_grid_posix() {
        scanned_folders_list_their_files_in_the_grid(PathRules::Posix);
    }

    #[test]
    fn the_ntfs_system_folders_are_skipped_on_every_rule_set_without_case() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            assert!(skipped_name(rules, b"$RECYCLE.BIN"), "{rules:?}");
            assert!(skipped_name(rules, b"$recycle.bin"), "{rules:?}");
            assert!(skipped_name(rules, b"system volume information"), "{rules:?}");
            assert!(!skipped_name(rules, b"System Volume Information2"), "{rules:?}");
        }
    }

    #[test]
    fn each_rule_set_skips_its_own_folders_and_the_posix_ones_exactly() {
        assert!(skipped_name(PathRules::Windows, b"_QUARANTINE"));
        assert!(!skipped_name(PathRules::Windows, b".cache"));
        assert!(!skipped_name(PathRules::Windows, b".Trash-1000"));
        assert!(skipped_name(PathRules::Posix, b".cache"));
        assert!(!skipped_name(PathRules::Posix, b".CACHE"), "Posix names are exact");
        assert!(skipped_name(PathRules::Posix, b".Trash-1000"), "the trash is a prefix");
        assert!(!skipped_name(PathRules::Posix, b".Trashy"));
        assert!(skipped_name(PathRules::Posix, b"lost+found"));
        assert!(!skipped_name(PathRules::Posix, b"Pics"));
        assert!(!skipped_name(PathRules::Posix, b"pics"));
    }

    #[test]
    fn a_folder_already_on_the_path_is_skipped_and_counted() {
        // "loop" (volume 1, file 20) holds an entry with the same identity: a bind-mount cycle.
        let mut c = catalog();
        let stats = scan_fake(&mut c, &[("", vec![folder("loop", 20)]), ("loop", vec![folder("again", 20)])], 1);
        assert_eq!(stats.loops, 1);
        assert_eq!(stats.folders, 2);
    }

    #[test]
    fn a_mount_refused_by_its_file_system_is_not_walked_and_its_rows_stay() {
        // "mnt" is on another device (volume 2) under the root. It is walked on the first scan; the second refuses it, and
        // then its file is neither walked nor marked missing (its folder was not seen, as an unreadable one is not).
        let mut c = catalog();
        c.add_root(&fake_root()).unwrap();
        let mnt = TreeEntry { device: Some(2), ..folder("mnt", 30) };
        let tree = [("", vec![file("a.jpg", 7, 1), mnt]), ("mnt", vec![file("m.jpg", 8, 1)])];
        let first = walk(&mut c, &fake_root(), &Control::new(), &mut fake_listing(1, &tree)).unwrap();
        assert_eq!((first.refused_mounts, c.status().unwrap().files), (0, 2));
        let mut refusing = fake_listing(1, &tree).refusing("mnt");
        let second = walk(&mut c, &fake_root(), &Control::new(), &mut refusing).unwrap();
        assert_eq!(second.refused_mounts, 1);
        assert!(
            second.refused_mount_list.first().is_some_and(|f| f
                .mount
                .parts
                .last()
                .is_some_and(|n| n == &Name::from("mnt"))
                && f.reason == RefusedReason::Nfs),
            "the mount, with its reason: {:?}",
            second.refused_mount_list
        );
        assert_eq!((second.missing, c.status().unwrap().files), (0, 2));
    }

    #[test]
    fn a_second_path_to_a_file_is_skipped_and_counted_and_the_row_does_not_flip() {
        // A hard link: the same identity under the root and under sub. The first path (the walk's order) keeps it.
        let mut c = catalog();
        let tree = [("", vec![file("a.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("b.jpg", 7, 1)])];
        let first = scan_fake(&mut c, &tree, 1);
        assert_eq!(first.duplicates, 1);
        let second = scan_fake(&mut c, &tree, 1);
        assert_eq!(second.duplicates, 1);
        assert_eq!(second.changed, 0, "the same path wins on every scan");
        assert_eq!(c.status().unwrap().files, 1);
    }

    #[test]
    fn an_entry_with_no_file_id_in_the_walk_keeps_its_siblings_unchanged() {
        let mut c = catalog();
        scan_fake(&mut c, &[("", vec![file("a.jpg", 7, 1)])], 1);
        let mut lister = fake_listing(1, &[("", vec![file("a.jpg", 7, 9), file("b.jpg", 0, 1)])]);
        let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
        assert_eq!(stats.errors, 1, "the folder is unreadable");
        assert_eq!(stats.missing, 0);
    }

    // The walk's transactions (the write-lock section of the module docs, W2): nothing holds the catalog's write lock across a listing or a
    // pause, overlapping walks are refused while one runs, and a batch changes only the rows still as it read them.

    use std::sync::mpsc;

    use pg_catalog::Listed;
    use pg_catalog::fixture::{WriteHolds, state};
    use pg_model::turns::Turns;

    /// A catalog on disk (a second connection can reach it), prepared with a library folder at the fake root.
    fn on_disk(prefix: &str) -> std::path::PathBuf {
        let dir = pg_testkit::run_folder("scratch_scan", prefix).unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, pg_catalog::Versions::current(), pg_platform::native::PATH_RULES).unwrap();
        assert!(c.add_root(&fake_root()).unwrap());
        path
    }

    fn open(path: &Path) -> Catalog {
        Catalog::open(path, pg_platform::native::PATH_RULES, Role::Keeper).unwrap()
    }

    /// Whether another connection can take the write lock within `wait` (a write of its own: a library folder added
    /// beside the fake root).
    fn another_can_write(path: &Path, wait: Duration) -> bool {
        let other = open(path);
        other.set_busy_timeout(wait).unwrap();
        let rules = pg_platform::native::PATH_RULES;
        let elsewhere = match rules {
            PathRules::Windows => r"D:\elsewhere",
            PathRules::Posix => "/elsewhere",
        };
        other.add_root(&rules.parse(elsewhere).unwrap()).is_ok()
    }

    /// A root with folders `a`, `b` and `c`, one file each. The walk pops them `c`, `b`, `a`.
    fn three_folders() -> Vec<(&'static str, Vec<TreeEntry>)> {
        vec![
            ("", vec![folder("a", 20), folder("b", 21), folder("c", 22)]),
            ("a", vec![file("a.jpg", 1, 1)]),
            ("b", vec![file("b.jpg", 2, 1)]),
            ("c", vec![file("c.jpg", 3, 1)]),
        ]
    }

    #[test]
    fn a_paused_walk_holds_no_write_lock() {
        let path = on_disk("scan-paused");
        let ctl = Arc::new(Control::new());
        let (listed, at_b) = mpsc::channel();
        let pausing = ctl.clone();
        let lister = fake_listing(1, &three_folders()).on_listing("b", move || {
            pausing.set_paused(true);
            let _ = listed.send(());
        });
        let (walk_ctl, walk_path) = (ctl.clone(), path.clone());
        let walking = std::thread::spawn(move || {
            let mut lister = lister;
            walk(&mut open(&walk_path), &fake_root(), &walk_ctl, &mut lister).map_err(|e| e.to_string())
        });
        at_b.recv_timeout(Duration::from_secs(30)).unwrap();
        // The walk writes what it built and waits at its next checkpoint: holding nothing, whatever the pause lasts.
        assert!(another_can_write(&path, Duration::from_secs(2)), "a paused walk held the write lock");
        ctl.set_paused(false);
        let stats = walking.join().unwrap().unwrap();
        assert!(stats.complete);
        assert_eq!((stats.files, open(&path).status().unwrap().files), (3, 3));
    }

    #[test]
    fn a_slow_listing_holds_no_write_lock() {
        let path = on_disk("scan-slow");
        let (listing, at_b) = mpsc::channel();
        let lister = fake_listing(1, &three_folders()).on_listing("b", move || {
            let _ = listing.send(());
            std::thread::sleep(Duration::from_millis(1500));
        });
        let walk_path = path.clone();
        let walking = std::thread::spawn(move || {
            let mut lister = lister;
            walk(&mut open(&walk_path), &fake_root(), &Control::new(), &mut lister).map_err(|e| e.to_string())
        });
        at_b.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(another_can_write(&path, Duration::from_millis(500)), "a walk held the write lock while it listed");
        assert!(walking.join().unwrap().unwrap().complete);
    }

    #[test]
    fn a_stop_mid_walk_keeps_what_it_listed_and_marks_nothing_missing() {
        let mut c = catalog();
        scan_fake(&mut c, &three_folders(), 1);
        // Then every file is bigger and c.jpg is gone; the walk is stopped as it lists b, so a is never listed.
        let mut tree = three_folders();
        for (_, entries) in &mut tree {
            for e in entries.iter_mut().filter(|e| !e.folder) {
                e.size = 5;
            }
        }
        tree[3].1.clear();
        let ctl = Arc::new(Control::new());
        let stopping = ctl.clone();
        let mut lister = fake_listing(1, &tree).on_listing("b", move || stopping.request_stop());
        let stopped = walk(&mut c, &fake_root(), &ctl, &mut lister).unwrap();
        assert!(!stopped.complete);
        assert_eq!((stopped.changed, stopped.missing), (1, 0), "b.jpg's change is in; nothing is marked missing");
        assert_eq!(c.status().unwrap().missing, 0, "c.jpg is not missing after a stopped walk");
        // The lease went with the stopped walk: the next one runs, and finds a.jpg changed and c.jpg gone.
        let complete = scan_fake(&mut c, &tree, 1);
        assert!(complete.complete);
        assert_eq!((complete.changed, complete.missing), (1, 1));
    }

    #[test]
    fn a_walk_that_panics_gives_its_lease_back() {
        let mut c = catalog();
        c.add_root(&fake_root()).unwrap();
        let mut lister = fake_listing(1, &three_folders()).on_listing("b", || panic!("the listing panicked"));
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            walk(&mut c, &fake_root(), &Control::new(), &mut lister).map(|_| ())
        }));
        assert!(panicked.is_err());
        assert!(scan_fake(&mut c, &three_folders(), 1).complete, "the next walk is not refused");
    }

    #[test]
    fn an_overlapping_walk_is_refused_while_one_runs_and_runs_after_it() {
        let path = on_disk("scan-overlap");
        scan_fake(&mut open(&path), &three_folders(), 1);
        let ctl = Arc::new(Control::new());
        let (listed, at_b) = mpsc::channel();
        let pausing = ctl.clone();
        let lister = fake_listing(1, &three_folders()).on_listing("b", move || {
            pausing.set_paused(true);
            let _ = listed.send(());
        });
        let (walk_ctl, walk_path) = (ctl.clone(), path.clone());
        let walking = std::thread::spawn(move || {
            let mut lister = lister;
            walk(&mut open(&walk_path), &fake_root(), &walk_ctl, &mut lister).map_err(|e| e.to_string())
        });
        at_b.recv_timeout(Duration::from_secs(30)).unwrap();
        // A walk of a folder inside the one walked is refused, with nothing written.
        let sub = fake_root().child(&Name::from("a"));
        let mut other = open(&path);
        let refused = walk(&mut other, &sub, &Control::new(), &mut fake_listing(1, &three_folders()));
        assert!(matches!(refused, Err(ScanError::Busy { .. })), "{refused:?}");
        ctl.set_paused(false);
        assert!(walking.join().unwrap().unwrap().complete);
        // Once it ended, the refused walk runs, and no file that is there is marked missing.
        let after = walk(&mut other, &sub, &Control::new(), &mut fake_listing(1, &three_folders())).unwrap();
        assert!(after.complete);
        assert_eq!((after.missing, other.status().unwrap().missing), (0, 0));
    }

    #[test]
    fn a_write_back_between_the_listing_and_the_batch_is_kept_and_a_real_change_is_not_blocked() {
        let path = on_disk("scan-write-back");
        let tree = [("", vec![file("f.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("g.jpg", 8, 1)])];
        let mut c = open(&path);
        scan_fake(&mut c, &tree, 1);
        state::stub_analysis_of_all(&c).unwrap();
        let f = state::file_id(&c, "f.jpg").unwrap();
        assert_eq!(c.status().unwrap().pending, 0);
        let row = |c: &Catalog, size: u64, mtime: i64| c.is_current(f, &Listed { size, mtime, turns: Turns::NONE });

        // The root (and f.jpg in it) is listed, then the app rewrites f.jpg's metadata as sub is listed: the batch,
        // written after, leaves the row the write-back made, and nothing is due.
        let hook_path = path.clone();
        let mut lister = fake_listing(1, &tree).on_listing("sub", move || {
            state::change_mtime(&open(&hook_path), f, 999).unwrap();
        });
        let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
        assert_eq!((stats.changed, stats.missing), (0, 0));
        assert!(row(&c, 1, 999).unwrap(), "the write-back's row was undone by an older listing");
        assert_eq!(c.status().unwrap().pending, 0);

        // A real change on disk is written though the row's change number moved meanwhile (here, the file asked to be
        // imported again): the guard compares the row's size and time, not its stamps.
        let mut changed = tree.clone();
        changed[0].1[0].size = 5;
        let hook_path = path.clone();
        let mut lister = fake_listing(1, &changed).on_listing("sub", move || {
            open(&hook_path).mark_pending(&[f]).unwrap();
        });
        let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
        assert_eq!(stats.changed, 1);
        assert!(row(&c, 5, 1).unwrap(), "a real change was blocked by a change number");
    }

    // A write-back that commits once a folder's entries are given, before the walk goes on (the hook after the root's
    // listing): the batch keeps the row the write-back made. The folder's rows were read before its listing, so the
    // row no longer equals them, and the file is only marked seen.
    #[test]
    fn a_write_back_while_its_own_folder_is_listed_is_kept() {
        let path = on_disk("scan-write-back-own-folder");
        let tree = [("", vec![file("f.jpg", 7, 1)])];
        let mut c = open(&path);
        scan_fake(&mut c, &tree, 1);
        let f = state::file_id(&c, "f.jpg").unwrap();
        let hook_path = path.clone();
        let mut lister = fake_listing(1, &tree).after_listing("", move || {
            state::change_mtime(&open(&hook_path), f, 999).unwrap();
        });
        let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
        assert_eq!((stats.changed, stats.missing), (0, 0));
        let rewritten = Listed { size: 1, mtime: 999, turns: Turns::NONE };
        assert!(c.is_current(f, &rewritten).unwrap(), "the write-back's row was undone by an older listing");
    }

    // A file with two names (hard links) in two folders, listed first by the name its row doesn't have, and rewritten
    // by the app through the row's name once that folder is listed, before the walk looks the file up by its identity:
    // the batch keeps the row the write-back made. The row changed after the walk began listing the folder (its change
    // number is past the folder's mark), so the file is only marked seen.
    #[test]
    fn a_write_back_through_another_name_of_a_file_is_kept() {
        let path = on_disk("scan-write-back-hard-link");
        let first = [("", vec![folder("a", 20), folder("b", 21)]), ("a", vec![file("p.jpg", 7, 1)]), ("b", vec![])];
        let mut c = open(&path);
        scan_fake(&mut c, &first, 1);
        let f = state::file_id(&c, "p.jpg").unwrap();
        // b now holds a second name of the file, and the walk lists it first (it takes the root's last folder first).
        let linked = [
            ("", vec![folder("a", 20), folder("b", 21)]),
            ("a", vec![file("p.jpg", 7, 1)]),
            ("b", vec![file("q.jpg", 7, 1)]),
        ];
        let hook_path = path.clone();
        let mut lister = fake_listing(1, &linked).after_listing("b", move || {
            state::change_mtime(&open(&hook_path), f, 999).unwrap();
        });
        let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
        assert_eq!((stats.changed, stats.duplicates), (0, 1));
        let rewritten = Listed { size: 1, mtime: 999, turns: Turns::NONE };
        assert!(c.is_current(f, &rewritten).unwrap(), "the write-back's row was undone by an older listing");
    }

    // The folder removed from the library while it is walked, by another process (which can't stop this walk): the
    // walk ends at its next write, writing nothing, and the folder's files are gone from the catalog.
    #[test]
    fn a_folder_removed_while_it_is_walked_is_not_written_again() {
        let path = on_disk("scan-removed");
        let mut c = open(&path);
        scan_fake(&mut c, &three_folders(), 1);
        // Every file is changed on disk, so the walk has its files to write.
        let mut changed = three_folders();
        for (_, entries) in &mut changed {
            for e in entries.iter_mut().filter(|e| !e.folder) {
                e.size = 5;
            }
        }
        let root = c.root_id(&fake_root()).unwrap().unwrap();
        let hook_path = path.clone();
        let mut lister = fake_listing(1, &changed).after_listing("b", move || {
            assert_eq!(open(&hook_path).remove_root(root).unwrap(), Some(3));
        });
        let walked = walk(&mut c, &fake_root(), &Control::new(), &mut lister);
        assert!(matches!(walked, Err(ScanError::Removed { .. })), "{walked:?}");
        let status = c.status().unwrap();
        assert_eq!((status.files, status.missing), (0, 0), "the removed folder's files were written again");
    }

    // A new import version between a folder's listing and the batch that writes its files: the bump makes the analysed
    // files pending (their analyses are older than the version), and the batch, which finds them unchanged, keeps
    // neither analysed.
    #[test]
    fn a_version_bump_between_the_listing_and_the_batch_is_not_undone() {
        let path = on_disk("scan-version-bump");
        let tree = [("", vec![file("f.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("g.jpg", 8, 1)])];
        let mut c = open(&path);
        scan_fake(&mut c, &tree, 1);
        state::stub_analysis_of_all(&c).unwrap();
        assert_eq!(c.status().unwrap().pending, 0);

        // The bump is made while sub is listed, so both batches are written after it.
        let hook_path = path.clone();
        let mut lister = fake_listing(1, &tree).on_listing("sub", move || {
            // One newer than this build's: the import's version is bumped while the walk lists.
            let bumped = pg_catalog::Versions {
                import: pg_model::versions::IMPORT_VERSION + 1,
                ..pg_catalog::Versions::current()
            };
            drop(Catalog::prepare(&hook_path, bumped, pg_platform::native::PATH_RULES).unwrap());
        });
        let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
        assert_eq!((stats.changed, stats.missing), (0, 0));
        // The bump's steps are due, and the walk does not run them: the app's Upgrade job (or the driver's run) does, after the
        // walk. Until then `pending` (which counts the 1s only) under-reports the stale files.
        assert!(!c.upgrade_steps_due().unwrap().is_empty(), "the bump left a step due");
        assert_eq!(c.run_upgrades(&|| false).unwrap(), pg_catalog::Progress::Done);
        // Pass A set both files to 2 (stale, not yet listed), and Pass B turned them into 1s: the import's queue. Both are
        // counted now, and the walk kept neither analysed.
        let pending = c.status().unwrap().pending;
        assert_eq!(pending, 2, "the bump made both files pending, and the walk kept neither analysed");
        // The stale analyses are kept, not deleted: they stay what the grid shows until the import redoes them, and the
        // import's queue holds exactly the two files.
        assert_eq!(c.status().unwrap().analyzed, 2, "both analyses are still stored, stale");
        let mut listed = c.import_cursor(&pg_catalog::VolumeSet::All).unwrap();
        let mut due = 0;
        while let Some(page) = listed.take(pg_catalog::PAGE_ROWS).unwrap() {
            due += page.items.len();
        }
        assert_eq!(due, 2, "both files are due for the import");
    }

    // A Retry (the user's, or a pass's) between a folder's listing and the batch that writes its files. It moves the
    // files' change numbers (`files.seq`), which the walk does not compare (only size and mtime are), so the batch
    // keeps what it read: nothing changed on disk, nothing is due, and the Retry's own work is not undone.
    #[test]
    fn a_retry_between_the_listing_and_the_batch_is_not_undone() {
        use pg_catalog::ledger::Failure;
        use pg_model::notice::FilePass;

        let path = on_disk("scan-retry");
        let tree = [("", vec![file("f.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![file("g.jpg", 8, 1)])];
        let mut c = open(&path);
        scan_fake(&mut c, &tree, 1);
        state::stub_analysis_of_all(&c).unwrap();
        let f = state::file_id(&c, "f.jpg").unwrap();
        // f.jpg is 1 byte (`file`'s third argument), mtime 1.
        let listed = Listed { size: 1, mtime: 1, turns: Turns::NONE };
        // f.jpg's thumbnail failed; the user retries it while sub is listed.
        let failure =
            Failure { file_id: f, mtime: 1, size: 1, turns: Turns::NONE, error: "does not decode".into(), retry: true };
        c.record_failures(FilePass::Thumbs, &[failure], 1).unwrap();
        assert!(c.any_failures(FilePass::Thumbs).unwrap());
        let hook_path = path.clone();
        let mut lister = fake_listing(1, &tree).on_listing("sub", move || {
            open(&hook_path).retry_failures(FilePass::Thumbs).unwrap();
        });
        let stats = walk(&mut c, &fake_root(), &Control::new(), &mut lister).unwrap();
        assert_eq!((stats.changed, stats.missing), (0, 0), "a change number is not a change on disk");
        assert!(c.is_current(f, &listed).unwrap(), "the batch kept f.jpg as it was listed");
        assert_eq!(c.status().unwrap().pending, 0, "the Retry made nothing due");
        assert!(!c.any_failures(FilePass::Thumbs).unwrap(), "the Retry's ledger rows stay gone");
    }

    #[test]
    fn a_folder_of_25_000_entries_is_written_whole_across_the_batch_size() {
        let mut c = catalog();
        let big: Vec<TreeEntry> = (0..25_000u64).map(|i| file(&format!("{i:05}.jpg"), 100 + i, 1)).collect();
        let tree = vec![
            ("", vec![folder("big", 20), folder("small", 21)]),
            ("big", big),
            ("small", (0..10u64).map(|i| file(&format!("s{i}.jpg"), 50_000 + i, 1)).collect()),
        ];
        let first = scan_fake(&mut c, &tree, 1);
        assert_eq!((first.files, first.changed, c.status().unwrap().files), (25_010, 25_010, 25_010));
        let again = scan_fake(&mut c, &tree, 1);
        assert_eq!((again.files, again.changed, again.missing), (25_010, 0, 0));
    }

    // The pairing runs after the last batch, over the catalog, so a row and the file it pairs with in different batches
    // still pair: a volume renumbered, and one file moved to another folder and name while closed (tier 2), its old
    // row and the file written in different batches. Batches of two entries here.
    #[test]
    fn a_pairing_across_the_batch_boundary_still_finds_its_rows() {
        let mut c = catalog();
        c.add_root(&fake_root()).unwrap();
        let folders = |moved_into: &str| -> Vec<(String, Vec<TreeEntry>)> {
            let mut tree = vec![(String::new(), (0..5u64).map(|f| folder(&format!("f{f}"), 100 + f)).collect())];
            for f in 0..5u64 {
                let mut files: Vec<TreeEntry> =
                    (0..2u64).map(|i| file(&format!("{i}.jpg"), 10 + f * 2 + i, 1)).collect();
                if format!("f{f}") == moved_into {
                    files.push(file("moved.jpg", 99, 3));
                }
                tree.push((format!("f{f}"), files));
            }
            tree
        };
        let mut first = fake_listing(1, &folders("f0"));
        let before = walk_in_batches(&mut c, &fake_root(), &Control::new(), &mut first, 2, RENEW_EVERY).unwrap();
        assert_eq!((before.files, c.status().unwrap().files), (11, 11));
        let mut tree = folders("f4");
        tree[5].1.last_mut().unwrap().name = units_of(b"renamed.jpg");
        let mut second = fake_listing(2, &tree);
        let stats = walk_in_batches(&mut c, &fake_root(), &Control::new(), &mut second, 2, RENEW_EVERY).unwrap();
        assert_eq!((stats.pairing.rebound, stats.pairing.ambiguous, stats.missing), (11, 0, 0));
        assert_eq!((c.status().unwrap().files, c.status().unwrap().missing), (11, 0));
    }

    // Across roots: a present row of another root keeps its identity (the file here is a second path to it,
    // skipped), and a missing one does not (its file moved here while the app was closed: the row moves with it, and
    // no second row is made).
    #[test]
    fn a_missing_row_in_another_root_does_not_claim_the_identity() {
        let mut c = catalog();
        let a = fake_root().child(&Name::from("a"));
        let b = fake_root().child(&Name::from("b"));
        c.add_root(&a).unwrap();
        c.add_root(&b).unwrap();
        let both = [("a", vec![file("p.jpg", 7, 1)]), ("b", vec![file("p.jpg", 7, 1)])];
        walk(&mut c, &a, &Control::new(), &mut fake_listing(1, &both)).unwrap();
        let linked = walk(&mut c, &b, &Control::new(), &mut fake_listing(1, &both)).unwrap();
        assert_eq!((linked.duplicates, c.status().unwrap().files), (1, 1), "a present row of a is a's");

        let moved = [("a", vec![]), ("b", vec![file("p.jpg", 7, 1)])];
        let gone = walk(&mut c, &a, &Control::new(), &mut fake_listing(1, &moved)).unwrap();
        assert_eq!((gone.missing, c.status().unwrap().missing), (1, 1));
        let found = walk(&mut c, &b, &Control::new(), &mut fake_listing(1, &moved)).unwrap();
        assert_eq!((found.duplicates, found.changed), (0, 1));
        let status = c.status().unwrap();
        assert_eq!((status.files, status.missing), (1, 0), "the row moved to b; no second row");
    }

    // A listing that outlasts the lease keeps it: each record renews it once `renew_every` has passed. A minute passes
    // before the folder's first record; when its listing is done the lease is fresh, so another walk of the root is
    // refused rather than let in on the old lease.
    #[test]
    fn a_listing_that_outlasts_the_lease_keeps_it() {
        let path = on_disk("scan-long-listing");
        let tree = [("", vec![file("a.jpg", 1, 1), file("b.jpg", 2, 1), file("c.jpg", 3, 1)])];
        let (aging, checking) = (path.clone(), path.clone());
        let mut lister = fake_listing(1, &tree)
            .on_listing("", move || state::age_leases(&open(&aging), pg_catalog::SCAN_LEASE_SECS + 1).unwrap())
            .after_listing("", move || {
                let mut other = open(&checking);
                assert!(other.begin_scan(&fake_root()).is_err(), "the lease was renewed while the folder listed");
            });
        let mut c = open(&path);
        let stats = walk_in_batches(&mut c, &fake_root(), &Control::new(), &mut lister, BATCH, Duration::ZERO).unwrap();
        assert_eq!((stats.files, stats.complete), (3, true));
    }

    // A walk whose lease another walk took (it expired while this one was listing, and the other walk ran to its end)
    // ends with an error at its next renewal, and gives nothing back: the lease is not its own. Nothing of it is left
    // behind, and the next walk runs.
    #[test]
    fn a_walk_whose_lease_was_taken_ends_with_an_error() {
        let path = on_disk("scan-lease-taken");
        let tree = [("", vec![file("a.jpg", 1, 1), file("b.jpg", 2, 1)])];
        let (aging, taking) = (path.clone(), path.clone());
        let mut lister = fake_listing(1, &tree).on_listing("", move || {
            state::age_leases(&open(&aging), pg_catalog::SCAN_LEASE_SECS + 1).unwrap();
            let other = [("", vec![file("z.jpg", 9, 1)])];
            let mut c = open(&taking);
            let done = walk(&mut c, &fake_root(), &Control::new(), &mut fake_listing(1, &other));
            assert!(done.is_ok(), "the other walk takes the expired lease and completes");
        });
        let mut c = open(&path);
        let failed = walk_in_batches(&mut c, &fake_root(), &Control::new(), &mut lister, BATCH, Duration::ZERO);
        // Its own kind (section 5): the job walks the folder again after the busy retry, as it does for a busy lease.
        assert!(matches!(failed, Err(ScanError::LeaseLost { .. })), "{failed:?}");
        let next = walk(&mut open(&path), &fake_root(), &Control::new(), &mut fake_listing(1, &tree)).unwrap();
        assert!(next.complete, "the next walk is not refused");
    }

    /// A batch of `BATCH` new files is the longest hold; the bound is several times what it takes, so a listing or a
    /// pause inside a hold (seconds, or for ever) fails the test, and a slow machine doesn't.
    const HOLD_BOUND: Duration = Duration::from_secs(3);

    // Every write transaction of a walk of 200 000 files, the pairing and the missing marks included, holds the write
    // lock for at most this long (wall clock, in a debug build, whose SQLite is optimized: `profile.dev.package."*"`).
    #[test]
    fn no_write_transaction_of_a_200_000_file_walk_holds_the_lock_long() {
        let mut c = catalog();
        let mut tree: Vec<(String, Vec<TreeEntry>)> = Vec::with_capacity(2001);
        let folders = 2000u64;
        tree.push((String::new(), (0..folders).map(|f| folder(&format!("f{f:04}"), 1_000_000 + f)).collect()));
        for f in 0..folders {
            let files = (0..100u64).map(|i| file(&format!("{i:03}.jpg"), 1 + f * 100 + i, 1)).collect();
            tree.push((format!("f{f:04}"), files));
        }
        let holds = WriteHolds::watch();
        let stats = scan_fake(&mut c, &tree, 1);
        let held = holds.take();
        assert_eq!((stats.files, stats.complete), (200_000, true));
        assert!(held.len() >= 200_000 / BATCH, "the batches were written in {} transactions", held.len());
        let longest = held.iter().max().copied().unwrap_or_default();
        assert!(longest <= HOLD_BOUND, "a write transaction held the lock for {longest:?}");
    }

    #[test]
    fn an_unreadable_folder_is_in_the_folder_ledger_until_a_walk_reads_it() {
        let path = on_disk("scan-ledger");
        let mut c = open(&path);
        // sub has no listing: unreadable.
        let unreadable = [("", vec![file("a.jpg", 7, 1), folder("sub", 20)])];
        scan_fake(&mut c, &unreadable, 1);
        let failed = c.failed_folders(10).unwrap();
        let [one] = &failed[..] else { panic!("one failed folder: {}", failed.len()) };
        assert_eq!((one.path.parts.last(), one.failure), (Some(&Name::from("sub")), FolderFailure::Unreadable));
        // Readable again: the next complete walk sweeps it.
        scan_fake(&mut c, &[("", vec![file("a.jpg", 7, 1), folder("sub", 20)]), ("sub", vec![])], 1);
        assert!(c.failed_folders(10).unwrap().is_empty());
    }

    /// The walk's pacing with `workers` workers, and batches of 4 entries so the tree crosses them.
    fn paced(workers: usize) -> Pacing {
        Pacing { batch: 4, renew_every: RENEW_EVERY, workers, frames_ram: FRAMES_RAM, inline_entries: INLINE_ENTRIES }
    }

    /// A tree with what the walk has to judge: subfolders on the root's device, a reparse folder, a refused mount on
    /// another device, a loop back to an ancestor, a file seen twice, and a folder with more files than a batch.
    fn judged_tree() -> Vec<(&'static str, Vec<TreeEntry>)> {
        let mut deep: Vec<TreeEntry> = (0..9).map(|i| file(&format!("d{i}.jpg"), 100 + i, 1)).collect();
        deep.push(folder("further", 60));
        vec![
            (
                "",
                vec![
                    folder("a", 20),
                    folder("b", 21),
                    TreeEntry { reparse: true, ..folder("rp", 22) },
                    TreeEntry { device: Some(2), ..folder("mnt", 30) },
                    file("top.jpg", 3, 1),
                ],
            ),
            ("a", vec![file("a.jpg", 1, 1), folder("back", 20), folder("deep", 23)]),
            ("a/deep", deep),
            ("a/deep/further", vec![file("f.jpg", 200, 1)]),
            ("b", vec![file("b.jpg", 2, 1), file("twin.jpg", 1, 1)]),
        ]
    }

    /// The walk's stats and the catalog's file count and missing count after one walk of `tree` in a new catalog.
    fn walk_of_tree(prefix: &str, tree: &[(&str, Vec<TreeEntry>)], workers: usize) -> (ScanStats, u64, u64) {
        let path = on_disk(prefix);
        let mut c = open(&path);
        let mut lister = fake_listing(1, tree).refusing("mnt");
        let stats = walk_paced(&mut c, &fake_root(), &Control::new(), &mut lister, paced(workers)).unwrap();
        let status = c.status().unwrap();
        (stats, status.files, status.missing)
    }

    #[test]
    fn the_walk_record_names_what_no_step_covers() {
        // The capture collects the span's close with its fields; the step tallies are the span's own totals, which the
        // subscriber writes at close and the capture does not read.
        let ((_, files, _), records) = pg_testkit::capture(|| walk_of_tree("walk-steps", &judged_tree(), 0));
        assert!(files > 0, "the walk saw files");
        let walk = records
            .iter()
            .find(|r| r.kind == pg_testkit::Kind::Close && r.name == "scan.walk")
            .expect("the walk's span closed");
        // The span is made in the walk's module, so its target is that module's path.
        assert_eq!(walk.target, "pg_scan::walk", "{walk:?}");
        let unaccounted = walk.field("unaccounted_ms").and_then(|ms| ms.parse::<f64>().ok());
        assert!(unaccounted.is_some_and(|ms| ms >= 0.0), "{walk:?}");
    }

    #[test]
    fn workers_list_what_the_walk_alone_would() {
        let alone = walk_of_tree("judged-alone", &judged_tree(), 0);
        let with = walk_of_tree("judged-workers", &judged_tree(), 4);
        let (a, af, am) = &alone;
        let (w, wf, wm) = &with;
        assert!(a.complete && w.complete, "both walks complete");
        assert_eq!(
            (a.folders, a.files, a.changed, a.duplicates, a.loops, a.skipped_reparse, a.refused_mounts),
            (w.folders, w.files, w.changed, w.duplicates, w.loops, w.skipped_reparse, w.refused_mounts),
            "the same judgments"
        );
        assert_eq!((af, am), (wf, wm), "the same rows");
        assert_eq!(a.loops, 1, "the loop back to a is counted once");
        assert_eq!(a.refused_mounts, 1, "the refused mount is counted once");
        assert_eq!(a.duplicates, 1, "the twin is a second path to file 1");
    }

    #[test]
    fn a_panic_in_a_listing_is_raised_by_the_walk_with_its_payload() {
        let path = on_disk("listing-panics");
        let mut c = open(&path);
        let mut lister = fake_listing(1, &judged_tree()).on_listing("a", || panic!("a listing's own panic"));
        let ctl = Control::new();
        let raised = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            walk_paced(&mut c, &fake_root(), &ctl, &mut lister, paced(4))
        }));
        let payload = raised.expect_err("the walk raises the listing's panic");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"a listing's own panic"));
    }

    #[test]
    fn a_stop_with_workers_listing_marks_nothing_missing() {
        let mut tree = three_folders();
        let path = on_disk("stop-with-workers");
        let mut c = open(&path);
        let mut first = fake_listing(1, &tree);
        assert!(walk_paced(&mut c, &fake_root(), &Control::new(), &mut first, paced(4)).unwrap().complete);
        // c.jpg is gone; the walk is stopped as it lists b, with the workers listing ahead of it.
        tree[3].1.clear();
        let ctl = Arc::new(Control::new());
        let stopping = ctl.clone();
        let mut lister = fake_listing(1, &tree).on_listing("b", move || stopping.request_stop());
        let stopped = walk_paced(&mut c, &fake_root(), &ctl, &mut lister, paced(4)).unwrap();
        assert!(!stopped.complete);
        assert_eq!(stopped.missing, 0, "a stopped walk marks nothing missing");
        assert_eq!(c.status().unwrap().missing, 0, "c.jpg is not missing after a stopped walk");
    }

    #[test]
    fn eight_workers_judge_an_unreadable_tree_as_the_walk_alone_does() {
        let mut tree = judged_tree();
        // A folder the lister cannot open: the walk finds it, and the workers' listing of it fails too.
        tree[0].1.push(folder("gone", 40));
        let alone = walk_of_tree("unreadable-alone", &tree, 0);
        let eight = walk_of_tree("unreadable-eight", &tree, 8);
        let (a, af, am) = &alone;
        let (w, wf, wm) = &eight;
        assert!(a.complete && w.complete, "both walks complete");
        assert_eq!(
            (a.folders, a.files, a.changed, a.duplicates, a.loops, a.skipped_reparse, a.refused_mounts, a.errors),
            (w.folders, w.files, w.changed, w.duplicates, w.loops, w.skipped_reparse, w.refused_mounts, w.errors),
            "the same judgments"
        );
        assert_eq!((af, am), (wf, wm), "the same rows");
    }

    #[test]
    fn a_pause_with_workers_listing_holds_no_lock_and_resumes_with_the_same_judgments() {
        let path = on_disk("pause-workers");
        let ctl = Arc::new(Control::new());
        let (listed, at_b) = mpsc::channel();
        let pausing = ctl.clone();
        let mut lister = fake_listing(1, &judged_tree()).refusing("mnt").on_listing("b", move || {
            pausing.set_paused(true);
            let _ = listed.send(());
        });
        let (walk_ctl, walk_path) = (ctl.clone(), path.clone());
        let walking = std::thread::spawn(move || {
            walk_paced(&mut open(&walk_path), &fake_root(), &walk_ctl, &mut lister, paced(4)).map_err(|e| e.to_string())
        });
        at_b.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(another_can_write(&path, Duration::from_secs(2)), "a paused walk held the write lock");
        ctl.set_paused(false);
        let stats = walking.join().unwrap().unwrap();
        let (alone, _, _) = walk_of_tree("pause-alone", &judged_tree(), 0);
        assert!(stats.complete);
        assert_eq!(
            (stats.folders, stats.files, stats.changed, stats.duplicates, stats.loops, stats.refused_mounts),
            (alone.folders, alone.files, alone.changed, alone.duplicates, alone.loops, alone.refused_mounts),
            "the same judgments as the walk with no workers"
        );
    }

    #[test]
    fn a_stop_during_a_pause_with_workers_parked_returns_at_once() {
        let path = on_disk("stop-paused-workers");
        let ctl = Arc::new(Control::new());
        let (listed, at_b) = mpsc::channel();
        let pausing = ctl.clone();
        let mut lister = fake_listing(1, &judged_tree()).on_listing("b", move || {
            pausing.set_paused(true);
            let _ = listed.send(());
        });
        let (walk_ctl, walk_path) = (ctl.clone(), path.clone());
        let (done, returned) = mpsc::channel();
        std::thread::spawn(move || {
            let result = walk_paced(&mut open(&walk_path), &fake_root(), &walk_ctl, &mut lister, paced(4));
            let _ = done.send(result.map(|s| s.complete).map_err(|e| e.to_string()));
        });
        at_b.recv_timeout(Duration::from_secs(30)).unwrap();
        ctl.request_stop();
        let complete = returned.recv_timeout(Duration::from_secs(10)).expect("the stopped walk returns");
        assert_eq!(complete, Ok(false), "a stopped walk is not complete");
    }

    #[test]
    fn a_full_bound_of_held_listings_still_lets_the_walk_take_its_next_folder() {
        // One folder whose listing alone reaches the bound (AHEAD entries held), then a folder the walk takes itself.
        let wide: Vec<TreeEntry> = (0..50_001u64).map(|i| file(&format!("w{i}.jpg"), 1000 + i, 1)).collect();
        let tree: Vec<(&str, Vec<TreeEntry>)> =
            vec![("", vec![folder("wide", 20), folder("b", 21)]), ("wide", wide), ("b", vec![file("b.jpg", 2, 1)])];
        let (stats, files, _) = walk_of_tree("bound-held", &tree, 4);
        assert!(stats.complete);
        assert_eq!((stats.files, files), (50_002, 50_002), "every file of the wide folder and of b");
    }

    /// The walk's per-entry loop bumps the calling thread's pulse (Stall diagnosis, item 1): the walk runs on this thread
    /// here, and each entry it takes is one bump, so the pulse moves by at least the files it took (a file is an entry).
    #[test]
    fn the_walk_bumps_the_calling_threads_pulse_once_per_entry() {
        let before = pg_span::current().map_or(0, |p| p.loop_progress());
        let (stats, _, _) = walk_of_tree("walk-pulse", &judged_tree(), 0);
        let after = pg_span::current().map_or(0, |p| p.loop_progress());
        assert!(stats.complete && stats.files > 0, "{stats:?}");
        assert!(after >= before + stats.files, "the pulse moved from {before} to {after} for {} files", stats.files);
    }

    /// A walk's share of the seen count leaves the total when it is dropped, having added what it held.
    #[test]
    fn a_walks_seen_share_leaves_the_total_when_it_ends() {
        static TOTAL: AtomicU64 = AtomicU64::new(0);
        {
            let mut share = SeenCount::new(&TOTAL);
            share.added();
            share.added();
            assert_eq!(TOTAL.load(Ordering::Relaxed), 2);
        }
        assert_eq!(TOTAL.load(Ordering::Relaxed), 0, "the share is taken back when the walk ends");
    }

    /// The walk of `tree` with `pacing`, in a catalog of its own on disk: its stats, and the catalog's file and missing
    /// counts.
    fn walk_with<S: AsRef<str>>(prefix: &str, tree: &[(S, Vec<TreeEntry>)], pacing: Pacing) -> (ScanStats, u64, u64) {
        let path = on_disk(prefix);
        let mut c = open(&path);
        let mut lister = fake_listing(1, tree);
        let stats = walk_paced(&mut c, &fake_root(), &Control::new(), &mut lister, pacing).unwrap();
        let status = c.status().unwrap();
        (stats, status.files, status.missing)
    }

    /// Pacing that streams any folder of more than two entries, and spills frames past `frames_ram`.
    fn streamed(workers: usize, frames_ram: usize) -> Pacing {
        Pacing { inline_entries: 2, frames_ram, ..paced(workers) }
    }

    /// A tree whose root (five entries) and `s` (three) are streamed under [`streamed`], `s/u` (two) is inline, and `t`
    /// (three) is streamed: ten media files in four folders.
    fn streamed_tree() -> Vec<(&'static str, Vec<TreeEntry>)> {
        vec![
            ("", vec![file("a.jpg", 1, 1), file("b.jpg", 2, 1), file("c.jpg", 3, 1), folder("s", 10), folder("t", 11)]),
            ("s", vec![file("d.jpg", 4, 1), file("e.jpg", 5, 1), folder("u", 12)]),
            ("s/u", vec![file("f.jpg", 6, 1), file("g.jpg", 7, 1)]),
            ("t", vec![file("h.jpg", 8, 1), file("i.jpg", 9, 1), file("j.jpg", 13, 1)]),
        ]
    }

    /// A streamed walk records what the inline walk records: the same files, folders and changes, and the same missing marks.
    #[test]
    fn a_streamed_walk_records_what_the_inline_walk_records() {
        let inline = walk_with("streamed_inline", &streamed_tree(), paced(1));
        let relisted = walk_with("streamed_relist", &streamed_tree(), streamed(1, FRAMES_RAM));
        assert!(inline.0.complete && relisted.0.complete);
        assert_eq!((inline.1, inline.2), (relisted.1, relisted.2), "the same rows and missing marks");
        assert_eq!(
            (inline.0.files, inline.0.changed, inline.0.folders),
            (relisted.0.files, relisted.0.changed, relisted.0.folders),
            "the same counts"
        );
        assert_eq!((relisted.0.files, relisted.0.folders), (10, 4));
    }

    /// A rescan of streamed folders with nothing changed writes no row: no change, no missing mark.
    #[test]
    fn a_no_change_rescan_of_streamed_folders_changes_no_row() {
        let path = on_disk("streamed_rescan");
        let mut c = open(&path);
        let pacing = streamed(1, FRAMES_RAM);
        let first =
            walk_paced(&mut c, &fake_root(), &Control::new(), &mut fake_listing(1, &streamed_tree()), pacing).unwrap();
        let second =
            walk_paced(&mut c, &fake_root(), &Control::new(), &mut fake_listing(1, &streamed_tree()), pacing).unwrap();
        assert_eq!(first.files, 10);
        assert_eq!((second.files, second.changed, second.missing), (10, 0, 0));
    }

    /// A validating listing that fails leaves its folder unreadable: nothing of it is recorded, and nothing below it is walked.
    #[test]
    fn a_validating_listing_that_fails_leaves_its_folder_unreadable() {
        let mut lister = fake_listing(1, &streamed_tree()).failing_listing("s", 1);
        let path = on_disk("streamed_validate_fails");
        let mut c = open(&path);
        let stats = walk_paced(&mut c, &fake_root(), &Control::new(), &mut lister, streamed(0, FRAMES_RAM)).unwrap();
        assert!(stats.complete, "a failed folder does not stop the walk");
        assert_eq!((stats.errors, stats.files, stats.folders), (1, 6, 2));
    }

    /// A relist that fails keeps the rows it recorded before it (none here: it fails on opening the listing), records the
    /// folder as unreadable, and walks nothing below it. The folder is counted as walked, as the relist began.
    #[test]
    fn a_relist_that_fails_walks_nothing_below_its_folder() {
        let mut lister = fake_listing(1, &streamed_tree()).failing_listing("s", 2);
        let path = on_disk("streamed_relist_fails");
        let mut c = open(&path);
        let stats = walk_paced(&mut c, &fake_root(), &Control::new(), &mut lister, streamed(0, FRAMES_RAM)).unwrap();
        assert!(stats.complete);
        assert_eq!((stats.errors, stats.files, stats.folders), (1, 6, 3));
    }

    /// Frames past their RAM limit spill and come back in walk order: the same walk, with the limit at two and at the
    /// production limit, records the same counts.
    #[test]
    fn frames_past_their_ram_limit_spill_and_the_walk_is_the_same_whatever_the_limit() {
        let mut tree: Vec<(String, Vec<TreeEntry>)> =
            vec![(String::new(), (0..8).map(|i| folder(&format!("f{i}"), 40 + i)).collect())];
        for i in 0..8u64 {
            tree.push((format!("f{i}"), vec![file(&format!("p{i}.jpg"), 100 + i, 1)]));
        }
        let spilled = walk_with("spill_small", &tree, streamed(1, 2));
        let whole = walk_with("spill_large", &tree, streamed(1, FRAMES_RAM));
        assert!(spilled.0.complete && whole.0.complete);
        assert_eq!((spilled.0.files, spilled.0.folders), (8, 9));
        assert_eq!(
            (spilled.0.files, spilled.0.changed, spilled.0.folders, spilled.1, spilled.2),
            (whole.0.files, whole.0.changed, whole.0.folders, whole.1, whole.2)
        );
    }

    /// A stop requested while a streamed folder is relisted ends the walk at its next checkpoint, and marks nothing missing.
    #[test]
    fn a_stop_during_a_relist_marks_nothing_missing() {
        let ctl = Arc::new(Control::new());
        let stop = Arc::clone(&ctl);
        let listings = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&listings);
        // The root's first listing validates it, its second is the relist: the stop is asked during the relist.
        let mut lister = fake_listing(1, &streamed_tree()).on_listing("", move || {
            if counted.fetch_add(1, Ordering::SeqCst) == 1 {
                stop.request_stop();
            }
        });
        let path = on_disk("streamed_stop_relist");
        let mut c = open(&path);
        let stats = walk_paced(&mut c, &fake_root(), &ctl, &mut lister, streamed(0, FRAMES_RAM)).unwrap();
        assert!(!stats.complete);
        assert_eq!((stats.missing, stats.files), (0, 3), "the root's three files are recorded, and nothing else");
        // Walked again from the root, the stopped walk ends as the uninterrupted one does: the same rows, nothing missing.
        let resumed = walk_paced(
            &mut c,
            &fake_root(),
            &Control::new(),
            &mut fake_listing(1, &streamed_tree()),
            streamed(0, FRAMES_RAM),
        )
        .unwrap();
        let status = c.status().unwrap();
        assert!(resumed.complete);
        assert_eq!((resumed.files, status.files, status.missing), (10, 10, 0));
    }

    /// Out of space is typed (3.1, "Out of space"): a full scratch disk is `Space::Scratch`, and other errors are not out of space.
    #[test]
    fn a_full_scratch_disk_is_typed_as_out_of_space_for_the_scratch() {
        let full = Error::Spill(pg_spill::Error::OutOfSpace {
            owner: pg_spill::scratch::Owner::ScanFrames,
            needed: 1,
            free: 0,
        });
        assert_eq!(out_of_space(&full), Some(Space::Scratch));
        assert_eq!(out_of_space(&Error::Spill(pg_spill::Error::StaleMark)), None);
        assert_eq!(out_of_space(&Error::invalid("a walk frame in the spill is corrupt")), None);
    }

    /// The first scan of a folder of 100,000 files: streamed, and recorded whole. Ignored: a large-N row of the matrix,
    /// run by hand.
    #[test]
    #[ignore = "the matrix's large-N row: a folder of 100,000 files, run by hand"]
    fn a_folder_of_100_000_files_is_streamed_and_recorded_whole() {
        let tree = vec![(
            String::new(),
            (0..100_000u64).map(|i| file(&format!("i{i}.jpg"), 1_000 + i, 1)).collect::<Vec<_>>(),
        )];
        let (stats, files, _) = walk_with("streamed_large", &tree, paced(0));
        assert_eq!((stats.files, files), (100_000, 100_000));
    }

    /// A stop inside a listing of 3,000 entries: the checkpoint every 1,024 entries ends the relist, which keeps the part it
    /// recorded, and marks nothing missing. Ignored: run by hand.
    #[test]
    #[ignore = "a stop inside a relist of 3,000 entries (the checkpoint every 1,024), run by hand"]
    fn a_stop_inside_a_relisted_listing_keeps_part_of_the_folder_and_marks_nothing_missing() {
        let tree =
            vec![(String::new(), (0..3_000u64).map(|i| file(&format!("i{i}.jpg"), 1_000 + i, 1)).collect::<Vec<_>>())];
        let ctl = Arc::new(Control::new());
        let stop = Arc::clone(&ctl);
        let listings = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&listings);
        let mut lister = fake_listing(1, &tree).on_listing("", move || {
            if counted.fetch_add(1, Ordering::SeqCst) == 1 {
                stop.request_stop();
            }
        });
        let path = on_disk("stop_inside_relist");
        let mut c = open(&path);
        let stats = walk_paced(&mut c, &fake_root(), &ctl, &mut lister, streamed(0, FRAMES_RAM)).unwrap();
        assert!(!stats.complete);
        assert_eq!(stats.missing, 0);
        assert!(stats.files > 0 && stats.files < 3_000, "part of the folder is recorded: {}", stats.files);
    }
}
