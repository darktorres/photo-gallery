//! The catalog's errors. Callers branch on a few cases: [`Error::Interrupted`], a statement stopped by the cancel flag
//! (`Catalog::cancel_when`) or by SQLite's own interrupt; [`Error::ScanBusy`], a walk refused because another walks an
//! overlapping folder (`Catalog::begin_scan`); [`Error::RootRemoved`] and [`Error::LeaseLost`], a walk whose lease is
//! gone (its folder removed from the library, or the lease expired); and [`Error::is_busy`], the catalog locked by
//! another connection past the busy timeout. Every other failure is one of the sources the catalog reads or writes
//! through (SQLite, a stored value, a file), or a [`Error::Step`]: the step that failed, with the error under it.

use pg_model::location::Location;
use pg_model::refusal::CatalogRefusal;

use crate::step::{Step, steps_text};

/// A library folder's location as the errors' own text shows it (a log's): its volume's serial and its place, under this
/// platform's path rules. The front ends show the location from the typed error, through their mount table.
fn root_text(root: &Location) -> String {
    pg_platform::native::PATH_RULES.display_location(root)
}

/// The refusal of a rebuild that needs the volumes' mount table and has none that was read: the catalog is left as it was.
pub(crate) fn volumes_unknown(path: &std::path::Path) -> Error {
    Error::Refused { path: path.display().to_string(), reason: Box::new(CatalogRefusal::VolumesUnknown) }
}

/// The text of a refusal of `prepare` for the catalog at `path`: the words are the catalog's own (the front ends word a
/// refusal from its typed value, `Error::refusal`, and this text is the command line's).
fn refusal_message(refusal: &CatalogRefusal, path: &str) -> String {
    match refusal {
        CatalogRefusal::NewerSchema { found, current, written_by } => {
            let by =
                written_by.as_deref().filter(|b| !b.is_empty()).map(|b| format!(" by build {b}")).unwrap_or_default();
            format!(
                "catalog {path}: schema version {found}, which this build doesn't know (it has {current}): made by \
                 another build{by}. Open it with that build, or restore a backup by hand (rename it over catalog.sqlite)"
            )
        }
        CatalogRefusal::OlderSchema { found, current } => {
            format!("catalog {path}: schema version {found}, not this build's {current}")
        }
        CatalogRefusal::NewerMark { mark, found, current, written_by } => {
            let by =
                written_by.as_deref().filter(|b| !b.is_empty()).map(|b| format!(" by build {b}")).unwrap_or_default();
            format!(
                "catalog {path}: its {mark} is {found}, a later build's (this build's is {current}): made by another \
                 build{by}. Open it with that build, or restore a backup by hand (rename it over catalog.sqlite)"
            )
        }
        CatalogRefusal::Drift { found, why } => format!(
            "catalog {path}: its schema (version {found}) differs from this build's ({why}), and a released catalog is \
             not rebuilt: restore a backup by hand (rename it over catalog.sqlite)"
        ),
        CatalogRefusal::PredatesKeyVersion => format!(
            "catalog {path}: its schema differs from this build's and it predates key_version: restore a .pre-v*.bak or \
             start fresh"
        ),
        CatalogRefusal::InUse => format!(
            "catalog {path}: another program or connection has it open, so it can't be changed until it is closed"
        ),
        CatalogRefusal::ReadOnly => format!(
            "catalog {path}: it needs a change, and it can't be written (it, or its folder, is read-only or permission is \
             denied): make it writable, or open a copy of it"
        ),
        CatalogRefusal::VolumesUnknown => format!(
            "catalog {path}: it keeps its paths in an older layout, which needs the drives' mount table, and no table was \
             read: restart once the drives can be read"
        ),
        CatalogRefusal::PathTooLong => format!(
            "catalog {path}: the path is too long for the files the catalog keeps beside it (Windows' limit is 259 \
             characters): use a shorter folder, such as one set by PG_HOME or PG_CATALOG_DIR"
        ),
        CatalogRefusal::PathRules { detail, wanted } => format!(
            "catalog {path}: {detail}, this build uses the {wanted} path rules: open it on the platform that made it, or \
             move it aside and scan again"
        ),
    }
}

/// What the catalog couldn't do: a conflict with another scan, a file's state, or a failure of a step under it.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A statement stopped before it finished: the reader gave up on it (its cancel flag was set).
    #[error("interrupted")]
    Interrupted,
    /// The preparation was stopped by the one that watches it (`PrepareWatch::stopped`), at a point the next start goes on
    /// from. The catalog is not open.
    #[error("the catalog's preparation was stopped; it goes on at the next start")]
    Cancelled,
    /// A pass needs an Upgrade step (`upgrade`, BOUNDED_MEMORY_PLAN 2.5, D32) that has not landed: its list is not read yet.
    /// `steps` are the ones still due. Nothing was read or written; the pass is skipped for this run (`skip_while_upgrading`),
    /// and the lane runs it again once the steps have landed.
    #[error("the catalog is being upgraded ({} still to run)", steps_text(.steps))]
    UpgradePending {
        /// The steps still due, in the order the Upgrade runs them.
        steps: Vec<Step>,
    },
    /// A read needs an index a first import's walk set aside (`deferred`), which is made again when the walk ends. Nothing
    /// was read; the pass is skipped for this run (`skip_while_upgrading`), and the lanes are woken once it is made.
    #[error("the catalog's indexes are being made ({} still to make)", .names.join(", "))]
    IndexesSetAside {
        /// The indexes the read needs that are set aside.
        names: Vec<String>,
    },
    /// A value read from a row that its column can't hold (a `FromSqlError`).
    #[error(transparent)]
    Value(#[from] rusqlite::types::FromSqlError),
    /// A walk of `root` was refused: a walk of a folder that overlaps it (one is inside the other) holds an unexpired
    /// lease (`Catalog::begin_scan`), `holder` says whose. Nothing was written. It can be tried again once that walk ends,
    /// or its lease expires (`SCAN_LEASE_SECS` without a heartbeat).
    #[error("a scan of {} is running ({holder})", root_text(.root))]
    ScanBusy {
        /// The folder the other walk holds.
        root: Location,
        /// Who holds the other walk.
        holder: String,
    },
    /// A walk of `root` lost its lease: it had no heartbeat for `SCAN_LEASE_SECS` (the walk was held up), so it expired,
    /// and another walk of an overlapping folder may have begun. The write that found it gone wrote nothing: the walk
    /// can no longer tell that it is alone.
    #[error("the lease of the scan of {root} was lost (it expired while the walk was held up)")]
    LeaseLost {
        /// The folder whose scan lost its lease.
        root: String,
    },
    /// The folder `root` was removed from the library while a walk of it ran: the removal took its lease
    /// (`Catalog::remove_root`), and the walk's write that found it gone wrote nothing, so nothing of the folder is
    /// written again after its removal.
    #[error("{} was removed from the library while it was scanned", root_text(.root))]
    RootRemoved {
        /// The library folder that was removed.
        root: Location,
    },
    /// A library folder overlapping `location` is being removed (its marker is there, `Catalog::begin_removal`): it can't
    /// be added until the removal is finished (or discarded), since its files are still going.
    #[error("{} is still being removed from the library: try again when it is gone", root_text(.location))]
    RemovalPending {
        /// The folder still being removed.
        location: Location,
    },
    /// A file the catalog holds no row for (`id`): nothing was done to it.
    #[error("file {id} isn't in the catalog")]
    NotInCatalog {
        /// The file's id.
        id: i64,
    },
    /// A file's queued-turns counter (`files.turns_queued`) would pass `u32::MAX` with these turns: nothing was queued, and
    /// the counter (which the grid reads as a `u32`) is left as it was. Unreachable in practice (4 billion quarter turns).
    #[error("file {id}'s queued turns are full: the catalog counts at most {} of them", u32::MAX)]
    TurnsFull {
        /// The file's id.
        id: i64,
    },
    /// A file a write of the app is changing (its temp is being written): its cut is not recorded yet.
    #[error("file {id} is being written: its cut is not recorded")]
    BeingWritten {
        /// The file's id.
        id: i64,
    },
    /// A file whose recorded cut is another build's: the catalog's borders are kept by a build that differs from this one.
    #[error("file {id}: its cut is not recorded, the catalog's borders are another build's")]
    OtherBuildsBorders {
        /// The file's id.
        id: i64,
    },
    /// The catalog at `path` is held by another process or program, so `what` (preparing it, changing it) cannot go on.
    #[error("catalog {path}: {what}")]
    Held {
        /// The catalog's path.
        path: String,
        /// What was being done, in words.
        what: &'static str,
    },
    /// The write-ahead log of the catalog at `path` could not be merged whole into the file: another connection's reads or
    /// checkpoint kept some of its frames from being moved. Its changes stay in the log, which a later checkpoint merges.
    /// (A merge that moved every frame and only could not empty the log is not this error.)
    #[error(
        "catalog {path}: part of its write-ahead log could not be merged into the file (another connection was reading \
         it or merging it): those changes stay in the log, and a later checkpoint merges them"
    )]
    WalNotMerged {
        /// The catalog's path.
        path: String,
    },
    /// A migration of the catalog at `path` needs `needed` MB free on its drive (its log, and a copy aside when it keeps
    /// one), and `free` MB are.
    #[error(
        "catalog {path}: bringing it to this build's version needs {needed} MB free on its drive, but only {free} MB are \
         free; free some space and start again"
    )]
    MigrationRoom {
        /// The catalog's path.
        path: String,
        /// The room the migration needs, in MB.
        needed: u64,
        /// The room free on the disk, in MB.
        free: u64,
    },
    /// The catalog at `path` is being rebuilt: its rebuild's manifest is there, and the file is not yet in its place. Try again
    /// when the rebuild is finished (the next start resumes it).
    #[error("catalog {path}: it is being rebuilt; try again when the rebuild is finished")]
    Rebuilding {
        /// The catalog's path.
        path: String,
    },
    /// A file of the rebuild's own name is in the way of `path` (a building file no rebuild made, or a file at the path that
    /// is not the rebuilt catalog). The rebuild can't take the name, and the file is left as it is.
    #[error("catalog {path}: a file the rebuild can't take is in the way (the rebuild's name is taken)")]
    RebuildBlocked {
        /// The path the rebuild can't take.
        path: String,
    },
    /// The old catalog kept beside `path` (at `kept`) changed while the rebuild was under way (`why` says how): the copy starts
    /// again from the file as it is now, and the next start resumes it.
    #[error("catalog {path}: the old catalog kept at {kept} changed ({why}), so its rebuild starts again from it")]
    KeptChanged {
        /// The catalog's path.
        path: String,
        /// The kept file's path.
        kept: String,
        /// What changed.
        why: String,
    },
    /// The volume of `path` has `free` MB where what is left of its rebuild needs `needed` MB (`rebuild::room_left`).
    #[error(
        "catalog {path}: its rebuild needs {needed} MB free on its drive, but only {free} MB are free; free some space and \
         start again (the rebuild resumes)"
    )]
    NoSpace {
        /// The catalog's path.
        path: String,
        /// The room the rebuild needs, in MB.
        needed: u64,
        /// The room free on the drive, in MB.
        free: u64,
    },
    /// The disk filled while the catalog at `path` was rebuilt: its manifest is kept, and the next start resumes the rebuild.
    /// Which disk isn't known when the temporary files are on another one, so then both are named.
    #[error(
        "catalog {path}: the disk filled during its rebuild{}; free some space and start again (the rebuild resumes)",
        .temp.as_deref().map(|t| format!(" (its own drive, or the one of the temporary files, {t})")).unwrap_or_default()
    )]
    OutOfSpace {
        /// The catalog's path.
        path: String,
        /// The folder of the temporary files, when it is on another drive than the catalog.
        temp: Option<String>,
    },
    /// A library folder whose removal was under way is a library folder again: the removal is not discarded.
    #[error("{} is a library folder again: its removal is not discarded", root_text(.location))]
    RootAgain {
        /// The library folder.
        location: Location,
    },
    /// A migration that drops tables is refused while foreign keys are on: it is refused, and the catalog is unchanged.
    #[error("foreign keys are on for a migration that drops tables: it is refused, and the catalog is unchanged")]
    ForeignKeysOn,
    /// A stored value that does not read as this build's; `what` says which (a folder's path, a queued temp path).
    #[error("{what}")]
    Stored {
        /// Which stored value, in words (a folder's path, a queued temp path).
        what: &'static str,
    },
    /// A catalog file that `prepare` refuses, and why (`reason`). Nothing was written to it. The front ends word it by
    /// `reason` (`Error::refusal`); this text is the CLI's.
    #[error("{}", refusal_message(.reason, .path))]
    Refused {
        /// The folder's path.
        path: String,
        /// Why the folder is refused.
        reason: Box<CatalogRefusal>,
    },
    #[error(transparent)]
    /// The file system failed (the I/O error is the text).
    Io(#[from] std::io::Error),
    /// A SQLite call or statement that failed (not an interrupt, which is [`Error::Interrupted`]). Its SQLite error is the
    /// source, so [`Error::is_busy`] can find the busy code under any step.
    #[error("{0}")]
    Sqlite(#[source] rusqlite::Error),
    /// A step of a larger one (opening, migrating, copying a file, a row's write) that failed: its words, and the error
    /// under them.
    #[error("{what}")]
    Step {
        /// The step, in words.
        what: String,
        /// The error under the step.
        #[source]
        source: Source,
    },
    /// A value the catalog can't use, with the words that say which (a stored path that can't be read, a failed folder's
    /// reason that isn't one of this build's).
    #[error("{0}")]
    Invalid(String),
}

/// The error under a [`Error::Step`]: any error of the catalog's dependencies, boxed.
pub(crate) type Source = Box<dyn std::error::Error + Send + Sync + 'static>;

/// The catalog's result. `E` defaults to [`Error`], so the functions are written `Result<T>`.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl From<rusqlite::Error> for Error {
    /// SQLite's interrupt is [`Error::Interrupted`]; any other statement error is [`Error::Sqlite`].
    fn from(e: rusqlite::Error) -> Error {
        if e.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
            Error::Interrupted
        } else {
            Error::Sqlite(e)
        }
    }
}

impl Error {
    /// The step `what` failed on `source`: an [`Error::Step`] (an interrupt under it stays the interrupt).
    pub(crate) fn step<E>(what: impl Into<String>, source: E) -> Error
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        Error::Step { what: what.into(), source: Box::new(source) }
    }

    /// An error of a dependency with no step of its own (an encoder's, a serializer's): the text is the error's, as it was
    /// before the step names were typed.
    pub(crate) fn bare<E>(source: E) -> Error
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        let what = source.to_string();
        Error::Step { what, source: Box::new(source) }
    }

    /// Whether this is SQLite's `SQLITE_BUSY` (another connection holds the lock, past this one's busy timeout),
    /// anywhere in its chain: a statement error is kept under whatever steps were added. It is worth trying again on
    /// the same connection. `SQLITE_LOCKED` (a conflict inside this connection) is not busy: trying it again can loop.
    pub fn is_busy(&self) -> bool {
        let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(self);
        while let Some(error) = cause {
            if error.downcast_ref::<rusqlite::Error>().and_then(rusqlite::Error::sqlite_error_code)
                == Some(rusqlite::ErrorCode::DatabaseBusy)
            {
                return true;
            }
            cause = error.source();
        }
        false
    }

    /// Whether a stop ended the work: [`Error::Cancelled`], or the interrupt of a statement, anywhere in its chain (a step
    /// that names itself keeps what it failed on under it).
    pub fn is_stop(&self) -> bool {
        let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(self);
        while let Some(error) = cause {
            let interrupted = error.downcast_ref::<rusqlite::Error>().and_then(rusqlite::Error::sqlite_error_code)
                == Some(rusqlite::ErrorCode::OperationInterrupted);
            if interrupted || matches!(error.downcast_ref::<Error>(), Some(Error::Cancelled | Error::Interrupted)) {
                return true;
            }
            cause = error.source();
        }
        false
    }

    /// The catalog file's path and why `prepare` refused it, when this is a refusal.
    pub fn refusal(&self) -> Option<(&str, &CatalogRefusal)> {
        match self {
            Error::Refused { path, reason } => Some((path, reason.as_ref())),
            _ => None,
        }
    }

    /// Whether this is a gated read waiting for an Upgrade step (`UpgradePending`, D32) or for an index a walk set aside
    /// (`IndexesSetAside`): the pass that asked is skipped for this run, not failed. Use [`skip_while_upgrading`], which is
    /// the one place that rule is applied.
    pub fn is_upgrade_pending(&self) -> bool {
        matches!(self, Error::UpgradePending { .. } | Error::IndexesSetAside { .. })
    }
}

/// A pass's gated read (D32) as the pass sees it: `Ok(None)` when the read waits for an Upgrade step or a set-aside index,
/// so the pass returns as if it had nothing to do (no failure notice, no checkpoint moved; the lane runs it again once the
/// step has landed or the index is made), and every other result unchanged. Every caller of a gated reader
/// (`import_cursor`, `hashes_cursor`, `borders_cursor`, `crop_source`, `pairing_work_split`, `placeholders_cursor`, the
/// thumbnails' walk) reads through this, so the skip is decided in one place.
pub fn skip_while_upgrading<T>(read: Result<T>) -> Result<Option<T>> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is_upgrade_pending() => Ok(None),
        Err(error) => Err(error),
    }
}

/// Checks that a statement changed the one row it names, which the caller has just read or written: `changed` is its count,
/// and any other count is an error (`what` names the row). Shared by the writers, the pairing's writes (`pair`), and the
/// modules that write a row of their own, so none of them depends on `writers` for it.
pub(crate) fn one_row(changed: usize, what: &str) -> Result<()> {
    if changed == 1 {
        return Ok(());
    }
    Err(Error::Invalid(format!("{what}: {changed} rows changed, one was expected")))
}

/// Checks that an insert-or-ignore changed at most one row: 1 when it inserted the row, 0 when the row was there already (a
/// normal outcome, as a later tier or a resumed pass meets a row again), and never more than one. `what` names the row.
pub(crate) fn at_most_one_row(changed: usize, what: &str) -> Result<()> {
    if changed <= 1 {
        return Ok(());
    }
    Err(Error::Invalid(format!("{what}: {changed} rows changed, at most one was expected")))
}

/// Checks that a fixture statement changed the `expected` rows it was written for. Any other count means the state is not the
/// one the fixture says it sets up, so the statement's error is that count. (Here, not in `fixture`, so the fixture's own
/// `plan` can use it without a cycle.)
pub(crate) fn changed_rows(changed: usize, expected: usize) -> rusqlite::Result<()> {
    if changed == expected { Ok(()) } else { Err(rusqlite::Error::StatementChangedRows(changed)) }
}

/// The rows a write changed when it names one row by its key (or makes it): exactly one. Any other count means the row the
/// step read is not there, so the write is refused instead of being skipped. (The upgrade steps, the schema and the rebuild
/// use it from here, so they do not depend on `upgrade`.)
pub(crate) fn expect_one(changed: usize) -> rusqlite::Result<()> {
    changed_rows(changed, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_is_found_under_any_context_and_locked_is_not_busy() {
        let failure = |raw: std::ffi::c_int| {
            rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(raw), Some("locked".into()))
        };
        let busy: Error = failure(rusqlite::ffi::SQLITE_BUSY).into();
        assert!(busy.is_busy());
        let wrapped =
            Error::step("the inbox", Error::step("posting", Error::from(failure(rusqlite::ffi::SQLITE_BUSY))));
        assert!(wrapped.is_busy(), "{wrapped}");
        assert!(!Error::from(failure(rusqlite::ffi::SQLITE_LOCKED)).is_busy());
        assert!(!Error::Interrupted.is_busy());
        let interrupt = || failure(rusqlite::ffi::SQLITE_INTERRUPT);
        assert!(Error::step("an index", interrupt()).is_stop() && Error::from(interrupt()).is_stop());
        assert!(Error::step("a migration", Error::Cancelled).is_stop() && !wrapped.is_stop());
    }

    /// A step's error reaches a notice with the error under it: `{:#}` on a thiserror type drops that cause, so the notice
    /// text is the chain (`pg_model::notice::error_text`).
    #[test]
    fn a_step_error_keeps_its_cause_in_a_notice() {
        let cause = Error::from(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            Some("locked".into()),
        ));
        let words = cause.to_string();
        let step = Error::step("the inbox", cause);
        let text = pg_model::notice::error_text(&step);
        assert!(text.starts_with("the inbox: "), "{text}");
        assert!(text.contains(&words), "the cause's words are in the notice: {text}");
    }
}
