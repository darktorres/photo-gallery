//! The paths the library's panel lists (`LibraryPanel`): its folders, and the removals kept or going, one row each. The model
//! is given the whole list (`setPaths`) and brings its rows in step with it: a path that stays keeps its row, so the row's
//! delegate, its focus and its place stay, and only the rows that change are moved, inserted or removed (the changes
//! `list_diff` makes for the other list models).

use crate::bridges::path_rows_bridge::qobject;

use core::pin::Pin;
use std::collections::BTreeMap;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QStringList, QVariant};
use pg_desktop_core::list_diff::{self, Op};
use pg_desktop_core::rows::qt_int;

/// The role of a row's path (QML reads it as `path`): the model's one role.
const ROLE_PATH: i32 = 256;

/// Each path with its occurrence number: the k-th equal path of a list is the key (path, k), so equal paths are told apart in
/// their order, and every key is unique within its list (list_diff needs that).
fn occurrences(paths: &[String]) -> Vec<(&str, usize)> {
    let mut counted: BTreeMap<&str, usize> = BTreeMap::new();
    paths
        .iter()
        .map(|path| {
            let count = counted.entry(path.as_str()).or_insert(0);
            let key = (path.as_str(), *count);
            *count += 1;
            key
        })
        .collect()
}

/// The changes that bring `old` to `new`, in the order they are made. The list_diff ops work on numbers, so each key gets a
/// number: its place among the sorted keys of both lists (a key has one number, whichever list it is in).
pub fn changes(old: &[String], new: &[String]) -> Vec<Op> {
    let old_keys = occurrences(old);
    let new_keys = occurrences(new);
    let mut sorted: Vec<(&str, usize)> = old_keys.iter().chain(&new_keys).copied().collect();
    sorted.sort_unstable();
    sorted.dedup();
    let number = |key: &(&str, usize)| sorted.binary_search(key).unwrap_or_else(|at| at);
    let old_numbers: Vec<usize> = old_keys.iter().map(number).collect();
    let new_numbers: Vec<usize> = new_keys.iter().map(number).collect();
    list_diff::diff(&old_numbers, &new_numbers)
}

impl qobject::PathRows {
    /// The value of the row's `role`: the row's path, for the path role.
    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(path) = usize::try_from(index.row()).ok().and_then(|at| self.rows.get(at)) else {
            return QVariant::default();
        };
        match role {
            ROLE_PATH => QVariant::from(&QString::from(path)),
            _ => QVariant::default(),
        }
    }

    /// The names of the roles `data` answers, for QML.
    pub fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        roles.insert(ROLE_PATH, QByteArray::from("path"));
        roles
    }

    /// How many rows the model holds.
    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        qt_int(self.rows.len())
    }

    /// Brings the rows in step with `paths`: each change is told to the view before and after it is made.
    pub fn set_paths(mut self: Pin<&mut Self>, paths: &QStringList) {
        let new: Vec<String> = QList::<QString>::from(paths).iter().map(String::from).collect();
        let root = QModelIndex::default();
        for op in changes(&self.rows, &new) {
            match op {
                Op::Remove { at, count } => {
                    self.as_mut().begin_remove_rows(&root, qt_int(at), qt_int(at + count - 1));
                    list_diff::apply(&mut self.as_mut().rust_mut().rows, op, &new);
                    self.as_mut().end_remove_rows();
                }
                Op::Insert { at, count } => {
                    self.as_mut().begin_insert_rows(&root, qt_int(at), qt_int(at + count - 1));
                    list_diff::apply(&mut self.as_mut().rust_mut().rows, op, &new);
                    self.as_mut().end_insert_rows();
                }
                Op::Move { from, to } => {
                    // A row moves up only (`to < from`), which Qt always takes.
                    let moved = self.as_mut().begin_move_rows(&root, qt_int(from), qt_int(from), &root, qt_int(to));
                    debug_assert!(moved, "Qt takes a row that moves up");
                    list_diff::apply(&mut self.as_mut().rust_mut().rows, op, &new);
                    self.as_mut().end_move_rows();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|path| path.to_string()).collect()
    }

    /// The rows after the changes are applied to `old`, as `set_paths` applies them.
    fn replay(old: &[String], new: &[String]) -> Vec<String> {
        let mut rows = old.to_vec();
        for op in changes(old, new) {
            list_diff::apply(&mut rows, op, new);
        }
        rows
    }

    #[test]
    fn the_rows_end_as_the_list_given_whatever_the_change() {
        let cases: [(&[&str], &[&str]); 6] = [
            (&[], &["a", "b"]),
            (&["a", "b"], &[]),
            (&["a", "b", "c"], &["c", "a"]),
            (&["a", "b"], &["b", "x", "a"]),
            (&["a", "a", "b"], &["b", "a"]),
            (&["a", "b", "c"], &["c", "b", "a"]),
        ];
        for (old, new) in cases {
            assert_eq!(replay(&paths(old), &paths(new)), paths(new), "from {old:?} to {new:?}");
        }
    }

    #[test]
    fn a_new_path_is_inserted_where_it_goes_and_a_gone_one_is_removed() {
        assert!(matches!(
            changes(&paths(&["a", "b"]), &paths(&["a", "x", "b"])).as_slice(),
            [Op::Insert { at: 1, count: 1 }]
        ));
        assert!(matches!(
            changes(&paths(&["a", "b", "c"]), &paths(&["a", "c"])).as_slice(),
            [Op::Remove { at: 1, count: 1 }]
        ));
    }

    #[test]
    fn a_path_that_only_changes_its_place_is_moved_not_made_again() {
        let ops = changes(&paths(&["a", "b", "c"]), &paths(&["c", "a", "b"]));
        assert!(!ops.is_empty());
        assert!(ops.iter().all(|op| matches!(op, Op::Move { .. })), "{} changes, all moves", ops.len());
    }

    #[test]
    fn no_change_names_no_row() {
        assert!(changes(&paths(&["a", "b"]), &paths(&["a", "b"])).is_empty());
    }
}
