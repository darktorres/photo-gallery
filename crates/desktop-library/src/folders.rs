//! The folder tree (merged across drives, read by `pg_app`'s session) as a flat list model: each visible node is a row
//! with its depth; expanding a node inserts its visible descendants below it. Row 0 is "All"; row 1 is "Drive roots"
//! when files lie directly in a drive root (`pg_client::tree`). The `kind` role tells the rows apart, and QML gives
//! the first two their words.
//!
//! The tree is read off the GUI thread (the app's catalog reader): `reload` asks, `apply` shows it. Until the first one,
//! only "All" is there and nothing is current; a first read that fails shows the failure (`failed`), never an empty tree.
//! The tree itself is kept on the GUI thread (`TREE`, beside the controller), so
//! the rows, the reveal of the listed folder and the spelling of a row's folder are read here and never passed as text:
//! QML names a row by its number, and the folders go by value.

use crate::bridges::folders_bridge::qobject;

use core::pin::Pin;
use std::cell::RefCell;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QStringList, QVariant};
use pg_client::revision::Ticket;
use pg_client::tree::{ListingKind, RowKind, Tree, Visible};
use pg_model::rules::Merged;
use pg_model::tree::FolderTree;

use pg_desktop_core::mount_events::Gate;
use pg_desktop_core::rows::{qt_int, qt_int_exact, to_row};
use pg_desktop_shared::controller;
use pg_platform::mounts::MountTable;

const ROLE_NAME: i32 = 256;
const ROLE_DEPTH: i32 = 257;
const ROLE_EXPANDABLE: i32 = 258;
const ROLE_EXPANDED: i32 = 259;
const ROLE_TOTAL: i32 = 260;
const ROLE_DRIVES: i32 = 261;
const ROLE_MERGED: i32 = 262;
const ROLE_KIND: i32 = 263;

/// The `kind` role: which of the rows it is (FolderTree.qml names the first two by their `ui.ftl` words). The shell's
/// `folderKind` uses the same numbers for the listed folder's label.
/// The `kind` of "All" (and of a row the tree doesn't have).
pub const KIND_ALL: i32 = 0;
/// The `kind` of "Drive roots".
pub const KIND_DRIVE_ROOTS: i32 = 1;
/// The `kind` of a folder's row, whose label is the folder's name.
pub const KIND_FOLDER: i32 = 2;

thread_local! {
    /// The folder tree as shown: which folders are open, and the rows that follow (GUI thread only, beside the
    /// controller). Each borrow is one read or one change; none calls back into another.
    /// Siblings show in the user's name order (Windows' collation), where there is one; elsewhere in the tree's own.
    static TREE: RefCell<Tree> = RefCell::new(match pg_platform::collate::name_key() {
        Some(order) => Tree::with_order(pg_platform::native::PATH_RULES, order),
        None => Tree::new(pg_platform::native::PATH_RULES),
    });
}

/// The tree as shown, read.
fn with<T>(read: impl FnOnce(&Tree) -> T) -> T {
    TREE.with(|tree| read(&tree.borrow()))
}

/// The tree as shown, changed.
fn with_mut<T>(change: impl FnOnce(&mut Tree) -> T) -> T {
    TREE.with(|tree| change(&mut tree.borrow_mut()))
}

/// What a row shows, read off the tree as shown (the shell's click on a row: `shell::row_event`). The kinds are the tree's
/// (`pg_client::tree::RowKind`); a row the tree doesn't have is "All".
pub fn row_kind(row: i32) -> RowKind {
    with(|tree| row_kind_of(tree, row))
}

/// [`row_kind`] of a given tree.
pub fn row_kind_of(tree: &Tree, row: i32) -> RowKind {
    pg_desktop_core::rows::row_of(row).map_or(RowKind::All, |row| tree.row_kind(row))
}

/// The kind of the listed folder's label, as the tree names it (the top bar, the save dialog): the empty folder is
/// `KIND_DRIVE_ROOTS` or `KIND_ALL` by the tree's rule (`Tree::shown_as`), any other folder `KIND_FOLDER` (its name is
/// the label). Read off the tree as shown.
pub fn listing_kind(folder: &Merged, recursive: bool) -> i32 {
    with(|tree| listing_kind_of(tree, folder, recursive))
}

/// [`listing_kind`] of a given tree.
pub fn listing_kind_of(tree: &Tree, folder: &Merged, recursive: bool) -> i32 {
    match tree.listing_kind(folder, recursive) {
        ListingKind::All => KIND_ALL,
        ListingKind::DriveRoots => KIND_DRIVE_ROOTS,
        ListingKind::Folder => KIND_FOLDER,
    }
}

/// The listed folder as the tree spells it, when the tree shows it under another spelling (the start's spelled-folder
/// step: the folder is kept as the tree has it). `None` when the folder isn't shown or is spelled the same.
pub fn spelling_of(folder: &Merged, recursive: bool) -> Option<Merged> {
    with(|tree| {
        tree.row_of(folder, recursive)?;
        let n = tree.find(folder)?;
        let spelled = tree.folders().merged(n);
        (spelled != *folder).then_some(spelled)
    })
}

impl qobject::FolderModel {
    /// The value of the row's `role` (the roles above: its name, depth, expansion, total, drives, merged and kind).
    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        with(|tree| {
            let Some(v) = pg_desktop_core::rows::row_of(index.row()).and_then(|row| tree.row(row)) else {
                return QVariant::default();
            };
            let (kind, total) = match v {
                Visible::All => (KIND_ALL, tree.folders().total()),
                Visible::DriveRoots => (KIND_DRIVE_ROOTS, tree.folders().root_files()),
                Visible::Folder(_) => (KIND_FOLDER, 0),
            };
            if role == ROLE_KIND {
                return QVariant::from(&kind);
            }
            let Visible::Folder(n) = v else {
                // The words of "All folders" and "Drive roots" are the QML's (`ui.ftl`), by the row's kind.
                return match role {
                    ROLE_NAME | ROLE_DRIVES => QVariant::from(&QString::default()),
                    ROLE_DEPTH => QVariant::from(&0i32),
                    ROLE_EXPANDABLE | ROLE_EXPANDED | ROLE_MERGED => QVariant::from(&false),
                    ROLE_TOTAL => QVariant::from(&total),
                    _ => QVariant::default(),
                };
            };
            let folders = tree.folders();
            let Some(node) = folders.node(n) else { return QVariant::default() };
            match role {
                ROLE_NAME => QVariant::from(&QString::from(folders.name(n).display().as_ref())),
                ROLE_DEPTH => QVariant::from(&qt_int(node.depth)),
                ROLE_EXPANDABLE => QVariant::from(&folders.has_children(n)),
                ROLE_EXPANDED => QVariant::from(&tree.is_expanded(n)),
                ROLE_TOTAL => QVariant::from(&node.total),
                ROLE_DRIVES => {
                    let table = pg_desktop_core::app::get().mount_watch().snapshot().table;
                    QVariant::from(&QString::from(&drives(&table, folders.volumes(n))))
                }
                ROLE_MERGED => QVariant::from(&folders.multi_volume(n)),
                _ => QVariant::default(),
            }
        })
    }

    /// The names of the roles `data` answers, for QML.
    pub fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (ROLE_NAME, "name"),
            (ROLE_DEPTH, "depth"),
            (ROLE_EXPANDABLE, "expandable"),
            (ROLE_EXPANDED, "expanded"),
            (ROLE_TOTAL, "total"),
            (ROLE_DRIVES, "drives"),
            (ROLE_MERGED, "merged"),
            (ROLE_KIND, "kind"),
        ] {
            roles.insert(role, QByteArray::from(name));
        }
        roles
    }

    /// How many rows the tree shows (the visible folders, with "All" and "Drive roots" when they are there).
    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        qt_int(with(|tree| tree.rows().len()))
    }

    /// Reads the tree off the GUI thread (the app's catalog reader); it is applied when it arrives (`apply`).
    pub fn reload(mut self: Pin<&mut Self>) {
        if self.as_mut().rust_mut().drives.is_none() {
            // The drive names follow the mount table: a change queues the rows' re-render on the Qt thread, which clears the
            // gate before it reads the rows (`drives_changed`).
            let model = self.qt_thread();
            let gate = Gate::new();
            let run = gate.clone();
            let registration = pg_desktop_core::app::mount_events().register(gate, move || {
                let run = run.clone();
                pg_desktop_core::pump::deliver(&model, move |m| {
                    run.taken();
                    m.drives_changed();
                });
            });
            self.as_mut().rust_mut().drives = Some(registration);
        }
        let ticket = self.as_mut().rust_mut().revisions.issue();
        let model = self.qt_thread();
        let started = pg_span::mono_ms();
        pg_desktop_core::app::session().tree(move |tree| {
            // None when the read failed (the inbox says why): `apply` keeps the tree it had.
            let tree = pg_desktop_core::app::observe(pg_model::notice::Op::Tree, tree, |e| {
                pg_model::notice::Notice::TreeFailed { error: pg_model::notice::error_text(e) }
            });
            pg_desktop_core::pump::deliver(&model, move |model| model.apply(ticket, tree, started));
        });
    }

    /// The tree read is applied. A read that failed after a tree was shown keeps that tree: a scan's reload must not move
    /// the listed folder out of the tree (the start's gate and the saved session follow it). At the start, when no tree
    /// was shown yet, a failed read is an empty tree, as it was. `started` is when the read was asked for (`pg_span::mono_ms`).
    fn apply(mut self: Pin<&mut Self>, ticket: Ticket, tree: Option<FolderTree>, started: u64) {
        tracing::debug!(
            folders = tree.as_ref().map_or(0, FolderTree::len),
            failed = tree.is_none(),
            latest = self.revisions.is_latest(ticket),
            elapsed_ms = pg_span::mono_ms().saturating_sub(started),
            "ui.tree.read"
        );
        if !self.revisions.is_latest(ticket) {
            return;
        }
        let failed = tree.is_none();
        let tree = match tree {
            Some(tree) => tree,
            None if self.shown => return,
            // The first read failed: no tree is installed (an empty one would read as shown, with "All" highlighted), so the
            // window shows the failure. The start is told it failed (`loaded(true)`).
            None => {
                self.as_mut().set_failed(true);
                self.loaded(true);
                return;
            }
        };
        self.as_mut().begin_reset_model();
        with_mut(|shown| shown.replace(tree));
        self.as_mut().end_reset_model();
        self.as_mut().set_failed(false);
        pg_trace::pg_stage_tree_shown();
        self.loaded(failed);
    }

    /// The mount table changed: the drive names of every row are read again (the registration's run, on the Qt thread).
    fn drives_changed(self: Pin<&mut Self>) {
        let root = QModelIndex::default();
        let count = self.row_count(&root);
        if count == 0 {
            return;
        }
        let first = self.index(0, 0, &root);
        let last = self.index(count - 1, 0, &root);
        self.data_changed(&first, &last);
    }

    /// Expands or collapses the folder at `row`, inserting or removing its visible descendants below it as rows.
    pub fn toggle(mut self: Pin<&mut Self>, row: i32) {
        let Ok(at) = usize::try_from(row) else { return };
        // The rows it inserts or removes are the ones the tree says, from before the change.
        let Some(plan) = with(|tree| tree.plan_toggle(at)) else { return };
        let root = QModelIndex::default();
        let (Some(first), Some(end)) = (qt_int_exact(plan.rows.start), qt_int_exact(plan.rows.end)) else { return };
        let last = end - 1;
        if plan.expand {
            self.as_mut().begin_insert_rows(&root, first, last);
            with_mut(|tree| tree.toggle(at));
            self.as_mut().end_insert_rows();
        } else {
            self.as_mut().begin_remove_rows(&root, first, last);
            with_mut(|tree| tree.toggle(at));
            self.as_mut().end_remove_rows();
        }
        let index = self.index(row, 0, &root);
        self.data_changed(&index, &index);
    }

    /// The tree arrived: the folders above the listed one are opened on the first arrival, and the tree is placed on the
    /// listed folder (`treePlaced`). The tree is scrolled to it on the first arrival only: after a scan it is left as the
    /// user left it.
    pub fn tree_loaded(mut self: Pin<&mut Self>) {
        let first = !self.shown;
        self.as_mut().rust_mut().shown = true;
        let row = self.as_mut().reveal_listing(first);
        let current = self.current_row_of(row);
        let reveal = first && row >= 0;
        self.as_mut().tree_placed(current, reveal);
    }

    /// The listed folder is shown in the tree after a Reveal (or the failed files' folder): its folders above it open, and
    /// the tree is placed on it and scrolled to it. Where the listed folder isn't in the tree, the top row is current.
    pub fn reveal_tree(mut self: Pin<&mut Self>) {
        let row = self.as_mut().reveal_listing(true);
        self.as_mut().tree_placed(row.max(0), row >= 0);
    }

    /// The row of the listed folder in the tree, revealing it first when `first` (its folders above it open, a reset of the
    /// rows); -1 when the tree has no row for it.
    pub fn reveal_listing(mut self: Pin<&mut Self>, first: bool) -> i32 {
        let listing = controller::listing();
        let (folder, recursive) = (listing.folder, listing.recursive);
        let shown = with(|tree| tree.row_of(&folder, recursive));
        let row = match shown {
            Some(row) => Some(row),
            // Opening the folders above it changes the rows: a reset, as the model's rows are read again.
            None if first && with(|tree| tree.find(&folder)).is_some() => {
                self.as_mut().begin_reset_model();
                let row = with_mut(|tree| tree.reveal(&folder, recursive));
                self.as_mut().end_reset_model();
                row
            }
            None => None,
        };
        if let Some(row) = row {
            return to_row(Some(row));
        }
        // The listed folder has no row: under a folder the user collapsed, or not in the tree at all. Nothing is revealed.
        tracing::trace!(
            folder = %pg_platform::native::PATH_RULES.display_merged(&folder),
            known = with(|tree| tree.find(&folder)).is_some(),
            recursive,
            first,
            "ui.tree.skip"
        );
        -1
    }

    /// Whether the listed folder is in the tree at all, under a collapsed folder or not (`revealListing` gives -1 for both).
    pub fn listed_known(&self) -> bool {
        let folder = controller::listing().folder;
        with(|tree| tree.find(&folder)).is_some()
    }

    /// The tree's current row for the listed folder, given its `revealListing` row: that row when it has one; else -1
    /// under a folder the user collapsed, and the first row when the tree doesn't have the folder at all.
    pub fn current_row_of(&self, row: i32) -> i32 {
        if row >= 0 {
            row
        } else if self.listed_known() {
            -1
        } else {
            0
        }
    }

    /// The rows the folder at `row` sits in, outermost first: its parent, that one's parent, down to a top-level folder
    /// (none for a top-level row). The tree pins them above its top row while that row is scrolled past.
    pub fn pinned_rows(&self, row: i32) -> QList<i32> {
        with(|tree| {
            let pinned = row_of_index(row).map(|r| tree.pinned_rows(r)).unwrap_or_default();
            pinned.into_iter().map(|r| to_row(Some(r))).collect()
        })
    }

    /// The names of [`pinned_rows`](Self::pinned_rows), in the same order.
    pub fn pinned_names(&self, row: i32) -> QStringList {
        with(|tree| {
            let pinned = row_of_index(row).map(|r| tree.pinned_rows(r)).unwrap_or_default();
            pinned
                .into_iter()
                .filter_map(|r| match tree.row(r) {
                    Some(Visible::Folder(n)) => Some(QString::from(tree.folders().name(n).display().as_ref())),
                    _ => None,
                })
                .collect()
        })
    }

    /// The row the folder at `row` sits in: its parent row, -1 for a top-level row ("All" and "Drive roots" too).
    pub fn parent_row(&self, row: i32) -> i32 {
        with(|tree| to_row(row_of_index(row).and_then(|r| tree.parent_row(r))))
    }

    /// Whether `ancestor` is a row `row` sits in (its folder is inside the ancestor's): FolderTree's Left and the keys' hold.
    pub fn is_ancestor_row(&self, ancestor: i32, row: i32) -> bool {
        with(|tree| match (row_of_index(ancestor), row_of_index(row)) {
            (Some(a), Some(r)) => tree.is_ancestor_row(a, r),
            _ => false,
        })
    }

    /// The row the listed folder is highlighted on: its own row, or the nearest folder above it that shows, when it is
    /// under a collapsed one (`Tree::listed_row`). -1 for none.
    pub fn listed_row(&self) -> i32 {
        let listing = controller::listing();
        with(|tree| to_row(tree.listed_row(&listing.folder, listing.recursive)))
    }

    /// Whether toggling the row would open its folder (it is shown closed, with folders in it).
    pub fn toggle_opens(&self, row: i32) -> bool {
        with(|tree| row_of_index(row).and_then(|r| tree.plan_toggle(r)).is_some_and(|plan| plan.expand))
    }

    /// Whether toggling the row would close its folder (it is shown open).
    pub fn toggle_closes(&self, row: i32) -> bool {
        with(|tree| row_of_index(row).and_then(|r| tree.plan_toggle(r)).is_some_and(|plan| !plan.expand))
    }

    /// The key of a row, as text (`Tree::key_of_row`): it finds the row again through `rowOfKey` after the rows change.
    /// Empty for no row.
    pub fn key_of_row(&self, row: i32) -> QString {
        with(|tree| {
            let key = row_of_index(row).and_then(|r| tree.key_of_row(r));
            QString::from(key.map(|key| hex(&key)).unwrap_or_default().as_str())
        })
    }

    /// The row a key (`keyOfRow`) is shown on, -1 when it is not shown (or the text is no key).
    pub fn row_of_key(&self, key: &QString) -> i32 {
        let Some(bytes) = unhex(&key.to_string()) else { return -1 };
        with(|tree| to_row(tree.row_of_key(&bytes)))
    }
}

/// The row a model row number is, as the tree counts them (`None` for a negative number).
fn row_of_index(row: i32) -> Option<usize> {
    pg_desktop_core::rows::row_of(row)
}

/// A row's key as text, for QML to hold (`keyOfRow`): the key's bytes in hex, so any folder's name survives.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut text, b| {
        // Writing to a String cannot fail.
        let _ = write!(text, "{b:02x}");
        text
    })
}

/// The bytes of a key's text (see [`hex`]); `None` for text that is not hex.
fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}

/// The drives of a folder's row: the names of its volumes in the table, joined. The table gives each name (a drive letter
/// while the drive is mounted, the record's label or serial when it isn't, with the duplicate-label disambiguator).
pub fn drives(table: &MountTable, volumes: impl IntoIterator<Item = u64>) -> String {
    let names: Vec<String> = volumes.into_iter().map(|volume| table.volume_name(volume)).collect();
    pg_wording::volume_names(names.iter().map(String::as_str))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use pg_platform::mounts::MountTable;

    use super::{drives, hex, unhex};

    #[test]
    fn a_key_is_its_hex_text_and_the_text_is_a_key_again() {
        assert_eq!(hex(b"f"), "66");
        assert_eq!(unhex("66"), Some(b"f".to_vec()));
        // Any bytes, a folder's key among them, survive; text that is not hex, or of an odd length, is no key.
        let key = [0xffu8, 0x00, b'A', 0x80];
        assert_eq!(unhex(&hex(&key)), Some(key.to_vec()));
        assert_eq!(unhex(""), Some(Vec::new()));
        assert_eq!(unhex("6"), None);
        assert_eq!(unhex("zz"), None);
        assert_eq!(unhex("é6"), None);
    }

    #[test]
    fn a_rows_drives_are_its_volumes_names_in_order() {
        let names: BTreeMap<u64, String> =
            [(7, "Photos 0007".to_string()), (9, "Backup".to_string())].into_iter().collect();
        let table = MountTable::empty(pg_platform::native::PATH_RULES).with_overlay(&BTreeSet::new(), &names);
        assert_eq!(drives(&table, [7, 9]), "Photos 0007 Backup");
        assert_eq!(drives(&table, [9, 7]), "Backup Photos 0007", "the order is the volumes' order");
        assert_eq!(drives(&table, std::iter::empty()), "", "a row on no volume has no drives");
    }

    #[test]
    fn a_volume_with_no_name_is_its_serial() {
        let table = MountTable::empty(pg_platform::native::PATH_RULES);
        assert_eq!(drives(&table, [5]), "[0000000000000005]");
    }
}
