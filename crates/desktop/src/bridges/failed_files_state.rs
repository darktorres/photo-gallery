//! The state of the `FailedFiles` QObject: the bridge's backing struct (what the expanded ledger entry lists).

use cxx_qt_lib::QString;
use pg_model::ledger::{FailedFile, FailedFolder};
use pg_model::notice::LedgerKind;

/// One row of the list: a pass's failed file, or a folder the scans couldn't take.
pub(crate) enum Shown {
    File(FailedFile),
    Folder(FailedFolder),
}

#[derive(Default)]
pub struct FailedFilesRust {
    pub(crate) total: i32,
    pub(crate) loading: bool,
    pub(crate) error: QString,
    /// The ledger shown (`show`), `None` for none.
    pub(crate) kind: Option<LedgerKind>,
    /// The rows shown, newest first (a pass's files) or by library folder (the scans' folders).
    pub(crate) rows: Vec<Shown>,
    /// The reads of `show`: the last one asked for is the one that applies, and a delivery for an earlier one is dropped.
    pub(crate) revisions: pg_client::revision::Revisions,
}
