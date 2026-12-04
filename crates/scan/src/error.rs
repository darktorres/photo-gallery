//! The scan's errors. [`Error`] is a step's own failure, inside the walk; [`ScanError`] is what the public scan returns,
//! with what its pairing did before it ended, and [`Space`] says which disk was full.
//!
//! The classification of an [`Error`] into the [`ScanError`] that ends a walk (`out_of_space`, `removed`, `lost`) is here
//! with the errors it classifies.

use std::io;

use pg_catalog::pair::Pairing;
use pg_model::location::Location;
use pg_model::refusal::RefusedReason;
use pg_platform::native::PATH_RULES;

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
    pub(crate) fn step<E>(what: impl Into<String>, source: E) -> Error
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        Error::Step { what: what.into(), source: Box::new(source) }
    }

    /// The walk's state held something the walk did not expect, as `message`.
    pub(crate) fn invalid(message: impl Into<String>) -> Error {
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
    /// (`pg_catalog::Error::ScanBusy`). The root is kept as its location, so it is shown and compared as the catalog holds
    /// it.
    Busy {
        /// The folder the other walk holds, as the catalog holds it.
        root: Location,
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
                write!(f, "a scan of {} is running ({holder})", PATH_RULES.display_location(root))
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

/// Which disk was full, if that is what ended the walk with `e` (3.1, "Out of space"): the scratch disk, for the frames' spill
/// (a claim it has no room for, or a write that ran out), or the catalog's, for SQLite's full disk (`SQLITE_FULL`) in a
/// batch or the pairing. Anywhere in the chain of causes.
pub(crate) fn out_of_space(e: &Error) -> Option<Space> {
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
pub(crate) fn removed(e: &Error) -> Option<String> {
    catalog_cause(e, |cause| match cause {
        pg_catalog::Error::RootRemoved { root } => Some(pg_platform::native::PATH_RULES.display_location(root)),
        _ => None,
    })
}

/// The folder whose walk lost its lease (`pg_catalog::Error::LeaseLost`, anywhere in `e`'s chain), if that is what ended it.
pub(crate) fn lost(e: &Error) -> Option<String> {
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
