//! The state of the `FailedFiles` QObject: the bridge's backing struct (what the expanded ledger entry lists).

use cxx_qt_lib::QString;
use pg_model::ledger::{FailedFile, FailedFolder};
use pg_model::notice::LedgerKind;

/// One row of the list: a pass's failed file, or a folder the scans couldn't take.
pub enum Shown {
    /// A file the pass failed on.
    File(FailedFile),
    /// A folder the scans couldn't take.
    Folder(FailedFolder),
}

/// The state of the `FailedFiles` QObject: the rows shown and the properties the list reports.
#[derive(Default)]
pub struct FailedFilesRust {
    /// How many rows the ledger shown holds (`total`), as its read counted them.
    pub total: i32,
    /// The list asked for is being read (`loading`).
    pub loading: bool,
    /// Why the list couldn't be read (`error`), empty when it was.
    pub error: QString,
    /// The ledger shown (`show`), `None` for none.
    pub kind: Option<LedgerKind>,
    /// The rows shown, newest first (a pass's files) or by library folder (the scans' folders).
    pub rows: Vec<Shown>,
    /// The reads of `show`: the last one asked for is the one that applies, and a delivery for an earlier one is dropped.
    pub revisions: pg_client::revision::Revisions,
    /// The drives' registration: a change of the mount table re-renders the rows' paths (their drive names). Made when the
    /// first rows are shown, and dropped with the object.
    pub drives: Option<pg_desktop_core::mount_events::Registration>,
}
