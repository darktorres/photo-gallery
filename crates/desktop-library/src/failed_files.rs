//! What an inbox entry of a ledger lists when it is expanded (InboxPanel.qml, under the entry): a pass's failed files,
//! newest first, each with its folder and name, its error, when it first failed and its id for Reveal; or the folders
//! the scans couldn't take, grouped by the library folder that holds them, each with why. Read off the window's thread,
//! through the window's reader (`pg_app::Session::failed_files`): the list says it is loading until the read is
//! delivered, and shows the read's error when it fails. The listing has only the entries; the counts of the one shown
//! come with its read.

use crate::bridges::failed_files_bridge::qobject;

use core::pin::Pin;
use std::cell::RefCell;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use pg_app::{Failed, FailedItems};
use pg_client::revision::Ticket;
use pg_model::location::Location;

use crate::bridges::failed_files_state::Shown;
use pg_desktop_core::app;
use pg_desktop_core::ledgers;
use pg_desktop_core::rows::qt_int;

/// The most rows an entry lists.
const SHOWN: usize = 200;

const ROLE_PATH: i32 = 256;
const ROLE_ERROR: i32 = 257;
const ROLE_FILE_ID: i32 = 258;
const ROLE_FIRST_SEEN: i32 = 259;
const ROLE_NEW: i32 = 260;
const ROLE_RETRIED: i32 = 261;
const ROLE_ROOT: i32 = 262;
const ROLE_REASON: i32 = 263;
const ROLE_IS_FOLDER: i32 = 264;
const ROLE_NAME: i32 = 265;
const ROLE_FOLDER: i32 = 266;

/// Splits a shown path into its last part (the name) and the folder it is in ("" when there is none): the name is what
/// follows the last separator, Windows or other.
fn split_name(shown: &str) -> (&str, &str) {
    match shown.rsplit_once(['\\', '/']) {
        Some((folder, name)) => (name, folder),
        None => (shown, ""),
    }
}

thread_local! {
    /// The folders the list shows, row for row (none while it shows files): what a folder's Reveal opens the parent of
    /// (`Shell::reveal_folder`), which reaches the list only through this. Only the GUI thread touches it.
    static FOLDERS: RefCell<Vec<Location>> = const { RefCell::new(Vec::new()) };
}

/// The folder the list shows at `row`, if it shows folders.
pub fn shown_folder(row: usize) -> Option<Location> {
    FOLDERS.with(|folders| folders.borrow().get(row).cloned())
}

/// The rows of a delivered read.
fn rows_of(items: FailedItems) -> Vec<Shown> {
    match items {
        FailedItems::Files(files) => files.into_iter().map(Shown::File).collect(),
        FailedItems::Folders(folders) => folders.into_iter().map(Shown::Folder).collect(),
    }
}

thread_local! {
    /// Whether the list is being read (the Qt thread's): the screenshot's settle check waits for it (`loading`).
    static LOADING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the expanded ledger's list is still being read.
pub fn loading() -> bool {
    LOADING.get()
}

impl qobject::FailedFiles {
    /// The value of the row's `role` (the roles below: the path, the error, the file id, and so on).
    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(row) = usize::try_from(index.row()).ok().and_then(|row| self.rows.get(row)) else {
            return QVariant::default();
        };
        let places = pg_desktop_core::app::places();
        match (row, role) {
            (Shown::File(file), ROLE_PATH) => QVariant::from(&QString::from(&places.show(&file.location))),
            (Shown::Folder(folder), ROLE_PATH) => QVariant::from(&QString::from(&places.show(&folder.location))),
            (Shown::File(file), ROLE_ERROR) => QVariant::from(&QString::from(&file.error)),
            (Shown::Folder(folder), ROLE_ERROR) => QVariant::from(&QString::from(&folder.error)),
            // A real, which QML holds exactly for a file id (a whole number below 2^53; `rows::file_id_of` takes it back); a
            // folder has none (-1).
            (Shown::File(file), ROLE_FILE_ID) => QVariant::from(&pg_model::num::signed(file.file_id.get())),
            (Shown::Folder(_), ROLE_FILE_ID) => QVariant::from(&-1.0_f64),
            (Shown::File(file), ROLE_FIRST_SEEN) => QVariant::from(&pg_model::num::signed(file.first_seen)),
            (Shown::Folder(folder), ROLE_FIRST_SEEN) => QVariant::from(&pg_model::num::signed(folder.first_seen)),
            (Shown::File(file), ROLE_NEW) => QVariant::from(&file.new),
            (Shown::Folder(folder), ROLE_NEW) => QVariant::from(&folder.new),
            // The pass tries it again by itself; else it waits for a change, or Retry. A folder is walked again by the
            // next scan of it.
            (Shown::File(file), ROLE_RETRIED) => QVariant::from(&file.retry),
            (Shown::Folder(_), ROLE_RETRIED) => QVariant::from(&true),
            // The library folder a folder is listed under (the list's sections); none for a file.
            (Shown::File(_), ROLE_ROOT | ROLE_REASON) => QVariant::from(&QString::default()),
            (Shown::Folder(folder), ROLE_ROOT) => QVariant::from(&QString::from(&places.show(&folder.root_location))),
            (Shown::Folder(folder), ROLE_REASON) => {
                let reason = pg_wording::Message::FailedFolderReason { reason: folder.failure.key().to_string() };
                QVariant::from(&QString::from(&pg_wording::render(&reason)))
            }
            // A file's name and its folder (the folder's shown path, without the name); a scan's folder is named by its own
            // path, and has no folder of its own.
            (Shown::File(file), ROLE_NAME) => {
                QVariant::from(&QString::from(split_name(&places.show(&file.location)).0))
            }
            (Shown::File(file), ROLE_FOLDER) => {
                QVariant::from(&QString::from(split_name(&places.show(&file.location)).1))
            }
            (Shown::Folder(folder), ROLE_NAME) => QVariant::from(&QString::from(&places.show(&folder.location))),
            (Shown::Folder(_), ROLE_FOLDER) => QVariant::from(&QString::default()),
            (row, ROLE_IS_FOLDER) => QVariant::from(&matches!(row, Shown::Folder(_))),
            _ => QVariant::default(),
        }
    }

    /// The names of the roles `data` answers, for QML.
    pub fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (ROLE_PATH, "path"),
            (ROLE_ERROR, "error"),
            (ROLE_FILE_ID, "fileId"),
            (ROLE_FIRST_SEEN, "firstSeen"),
            (ROLE_NEW, "isNew"),
            (ROLE_RETRIED, "retried"),
            (ROLE_ROOT, "root"),
            (ROLE_REASON, "reason"),
            (ROLE_IS_FOLDER, "isFolder"),
            (ROLE_NAME, "name"),
            (ROLE_FOLDER, "folder"),
        ] {
            roles.insert(role, QByteArray::from(name));
        }
        roles
    }

    /// How many rows the list shows.
    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        qt_int(self.rows.len())
    }

    /// Ask for the list of the ledger `code` ([`ledgers::kind_code`]; -1 shows none). Another ledger's rows go at once; the same
    /// ledger's (asked again because its newest failure changed) stay until the new read is delivered.
    pub fn show(mut self: Pin<&mut Self>, code: i32) {
        let kind = ledgers::kind_of(code);
        let ticket = self.as_mut().rust_mut().revisions.issue();
        if kind != self.kind {
            self.as_mut().rust_mut().kind = kind;
            self.as_mut().put(Vec::new(), 0);
        }
        self.as_mut().put_error(QString::default());
        let Some(kind) = kind else {
            self.put_loading(false);
            return;
        };
        self.as_mut().put_loading(true);
        let list = self.qt_thread();
        let seen_to = crate::notices::seen_at_open(kind);
        app::session().failed_files(kind, SHOWN, seen_to, move |read| {
            pg_desktop_core::pump::deliver(&list, move |list| list.delivered(ticket, read));
        });
    }

    /// A read `show` asked for, on the Qt thread: shown, unless a later `show` asked for another since.
    fn delivered(mut self: Pin<&mut Self>, ticket: Ticket, read: pg_app::Result<Failed>) {
        if !self.revisions.is_latest(ticket) {
            return;
        }
        self.as_mut().put_loading(false);
        match read {
            Ok(Failed { kind, items, counts }) => {
                if Some(kind) != self.kind {
                    return;
                }
                self.put(rows_of(items), counts.total);
            }
            Err(e) => {
                tracing::warn!("the ledger's list couldn't be read: {e:#}");
                // The error alone: the rows of an earlier read are not shown beneath it, as if they were current.
                // InboxPanel words it (`ui-inbox-unreadable`).
                self.as_mut().put(Vec::new(), 0);
                self.put_error(QString::from(&pg_model::notice::error_text(&e)));
            }
        }
    }

    fn put_loading(mut self: Pin<&mut Self>, loading: bool) {
        LOADING.set(loading);
        if self.loading != loading {
            self.as_mut().rust_mut().loading = loading;
            self.loading_changed();
        }
    }

    fn put_error(mut self: Pin<&mut Self>, error: QString) {
        if self.error != error {
            self.as_mut().rust_mut().error = error;
            self.error_changed();
        }
    }

    /// The drives' names follow the mount table: from the first rows on, a change re-renders every row's paths
    /// (`drives_changed`, on the Qt thread). Made once; a second call is a no-op.
    fn follow_drives(mut self: Pin<&mut Self>) {
        if self.as_mut().rust_mut().drives.is_some() {
            return;
        }
        let model = self.qt_thread();
        let gate = pg_desktop_core::mount_events::Gate::new();
        let run = gate.clone();
        let registration = pg_desktop_core::app::mount_events().register(gate, move || {
            let run = run.clone();
            pg_desktop_core::pump::deliver(&model, move |list| {
                run.taken();
                list.drives_changed();
            });
        });
        self.as_mut().rust_mut().drives = Some(registration);
    }

    /// The mount table changed: every row's paths are read again, which name the drives as they are now.
    fn drives_changed(self: Pin<&mut Self>) {
        let root = QModelIndex::default();
        let Ok(count) = i32::try_from(self.rows.len()) else { return };
        if count == 0 {
            return;
        }
        let first = self.index(0, 0, &root);
        let last = self.index(count - 1, 0, &root);
        self.data_changed(&first, &last);
    }

    /// Show `rows`, of the `total` the ledger holds.
    fn put(mut self: Pin<&mut Self>, rows: Vec<Shown>, total: u64) {
        self.as_mut().follow_drives();
        let folders = rows
            .iter()
            .filter_map(|row| match row {
                Shown::Folder(folder) => Some(folder.location.clone()),
                Shown::File(_) => None,
            })
            .collect();
        FOLDERS.with(|shown| *shown.borrow_mut() = folders);
        self.as_mut().begin_reset_model();
        self.as_mut().rust_mut().rows = rows;
        self.as_mut().end_reset_model();
        let total = qt_int(total);
        if self.total != total {
            self.as_mut().rust_mut().total = total;
            self.total_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::split_name;

    #[test]
    fn a_files_name_and_its_folder_are_two_parts() {
        assert_eq!(split_name("D:\\Photos\\2024\\IMG_1.jpg"), ("IMG_1.jpg", "D:\\Photos\\2024"));
        assert_eq!(split_name("/home/me/IMG_1.jpg"), ("IMG_1.jpg", "/home/me"));
        assert_eq!(split_name("IMG_1.jpg"), ("IMG_1.jpg", ""));
    }
}
