//! The walk's order keys (3.9 prepares them; the journal pass uses them): a byte key per folder and per file whose
//! lexicographic order is the order the LIFO walk visits them in.
//!
//! The walk takes a folder's entries in listing order, which is the collation's order, and it visits the subfolders
//! last to first, each with its whole subtree before the next. So a folder's files come in listing order, then its
//! subfolders in reverse listing order. The keys give that order:
//!
//! - a folder's key is its parent's key, then `0x01`, then its name's collation key inverted (every byte `b` becomes
//!   `0xFF - b`), so a later sibling's subtree sorts before an earlier one's;
//! - a file's key is its folder's key, then `0x00`, then its name's collation key, so a folder's files sort before its
//!   subfolders and in listing order.
//!
//! A collation key is the name's bytes as the rules compare them (upcased under the Windows rules, exact under the Posix
//! ones), each `0x00` written `0x00 0x01` and an end `0x00 0x00`: a prefix-free code, so a shorter name that begins a
//! longer one sorts before it and inverting the code reverses its order.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the keys and the sorted sink are the journal pass's (3.9); the walk does not use them yet"
    )
)]

use std::cmp::Ordering;

use pg_model::name::Name;
use pg_model::rules::{Path as RulePath, PathRules};
use pg_spill::SpillDir;
use pg_spill::extsort::{ExtSort, Sorted};

/// The tag of a file's key, after its folder's key: before the folders' tags, so a folder's files sort before its subfolders.
const FILE: u8 = 0x00;
/// The tag of a folder's key.
const FOLDER: u8 = 0x01;

/// The key of `folder` under `root` (the root's own key is empty).
pub(crate) fn folder_key(rules: PathRules, root: &RulePath, folder: &RulePath) -> Vec<u8> {
    let mut key = Vec::new();
    let below = folder.parts.get(root.parts.len()..).unwrap_or(&[]);
    for part in below {
        key.push(FOLDER);
        key.extend(escaped(&collation(rules, part)).into_iter().map(|byte| !byte));
    }
    key
}

/// The key of the file `name` in `folder` under `root`.
pub(crate) fn file_key(rules: PathRules, root: &RulePath, folder: &RulePath, name: &Name) -> Vec<u8> {
    let mut key = folder_key(rules, root, folder);
    key.push(FILE);
    key.extend(escaped(&collation(rules, name)));
    key
}

/// A name's collation: its bytes as the rules compare them.
fn collation(rules: PathRules, name: &Name) -> Vec<u8> {
    match rules {
        PathRules::Windows => {
            let mut out = Vec::new();
            name.push_upcase(&mut out);
            out
        }
        PathRules::Posix => name.as_bytes().to_vec(),
    }
}

/// The prefix-free code of `bytes`: each `0x00` as `0x00 0x01`, then the end `0x00 0x00`.
fn escaped(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 2);
    for &byte in bytes {
        if byte == 0 {
            out.extend_from_slice(&[0x00, 0x01]);
        } else {
            out.push(byte);
        }
    }
    out.extend_from_slice(&[0x00, 0x00]);
    out
}

/// A record of a [`SortedSink`]: its key's length as a `u32`, the key, then the payload.
fn record(key: &[u8], payload: &[u8]) -> pg_spill::Result<Vec<u8>> {
    let len = u32::try_from(key.len())
        .map_err(|_| pg_spill::Error::TooLarge { len: key.len(), max: pg_spill::MAX_RECORD })?;
    let mut out = Vec::with_capacity(4 + key.len() + payload.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(key);
    out.extend_from_slice(payload);
    Ok(out)
}

/// The key of a record made by [`record`].
fn key_of(record: &[u8]) -> &[u8] {
    let len = record.get(..4).and_then(|bytes| <[u8; 4]>::try_from(bytes).ok()).map_or(0, u32::from_le_bytes);
    let len = usize::try_from(len).unwrap_or(usize::MAX);
    record.get(4..).and_then(|rest| rest.get(..len)).unwrap_or(&[])
}

/// Orders two records by their keys.
fn by_key(a: &[u8], b: &[u8]) -> Ordering {
    key_of(a).cmp(key_of(b))
}

/// The combine a sorted sink's merge makes of records with equal keys (`merge_reduce`'s `reduce`).
type Combine = fn(&[u8], &[u8]) -> Option<Vec<u8>>;

/// Keeps every record (no two are merged).
fn keep_all(_: &[u8], _: &[u8]) -> Option<Vec<u8>> {
    None
}

/// The sorted records of a walk, by their keys, spilled to disk (3.9's `SortedSink`): a journal pass pushes each file and
/// folder it decides and replays them in walk order. Built now; the journal pass (3.9) is its user.
pub(crate) struct SortedSink {
    sort: ExtSort,
}

impl SortedSink {
    /// An empty sink, sorting in `dir` with a run buffer of `buffer_bytes`.
    pub(crate) fn new(dir: SpillDir, buffer_bytes: usize) -> SortedSink {
        SortedSink { sort: ExtSort::new(dir, buffer_bytes, by_key) }
    }

    /// Adds a record: its walk key, and the payload the replay reads back.
    pub(crate) fn push(&mut self, key: &[u8], payload: &[u8]) -> pg_spill::Result<()> {
        self.sort.push(&record(key, payload)?)
    }

    /// The records in walk-key order. Each is its key's record ([`record`]): [`key_of`] reads the key back.
    pub(crate) fn finish(self) -> pg_spill::Result<Sorted<Combine>> {
        let keep: Combine = keep_all;
        self.sort.merge_reduce(keep)
    }
}

/// The key of the record a [`SortedSink`] yields, read back from it.
#[cfg(test)]
pub(crate) fn sorted_key(record: &[u8]) -> &[u8] {
    key_of(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test folder: its files and its subfolders, by name, in the order the system lists them (ascending by collation).
    struct Tree {
        files: Vec<&'static str>,
        dirs: Vec<(&'static str, Tree)>,
    }

    /// The walk's visit order over `tree`, as `(key, label)` pairs: the folder when the walk takes it up, its files in
    /// listing order, then its subfolders last to first, each with its subtree.
    fn lifo(rules: PathRules, root: &RulePath, path: &RulePath, tree: &Tree, out: &mut Vec<(Vec<u8>, String)>) {
        out.push((folder_key(rules, root, path), format!("folder at depth {}", path.parts.len())));
        let mut files: Vec<&str> = tree.files.clone();
        files.sort_by_key(|name| collation(rules, &Name::from(*name)));
        for file in files {
            let name = Name::from(file);
            out.push((file_key(rules, root, path, &name), file.to_string()));
        }
        let mut dirs: Vec<&(&'static str, Tree)> = tree.dirs.iter().collect();
        dirs.sort_by_key(|(name, _)| collation(rules, &Name::from(*name)));
        for (name, sub) in dirs.into_iter().rev() {
            lifo(rules, root, &path.child(&Name::from(*name)), sub, out);
        }
    }

    /// A tree with names that differ in case and in length, so the collation (upcased under the Windows rules) and the
    /// prefix order both matter.
    fn sample() -> Tree {
        Tree {
            files: vec!["b.jpg", "A.jpg", "ab.jpg"],
            dirs: vec![
                (
                    "beta",
                    Tree { files: vec!["x.png"], dirs: vec![("Deep", Tree { files: vec!["d.jpg"], dirs: vec![] })] },
                ),
                ("Alpha", Tree { files: vec!["a.jpg"], dirs: vec![] }),
                ("alphabet", Tree { files: vec!["z.jpg"], dirs: vec![] }),
                ("gamma", Tree { files: vec![], dirs: vec![] }),
            ],
        }
    }

    fn root() -> RulePath {
        RulePath { anchor: Name::from("D:"), parts: vec![Name::from("lib")] }
    }

    /// Under each rule set, lexicographic order of the keys is the LIFO walk's order: the walk the tree gives sorts to
    /// the same sequence as the keys. Equal keys (two items at one place) are not allowed either.
    #[test]
    fn walk_keys_sort_in_lifo_walk_order_under_both_rule_sets() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let root = root();
            let mut visited = Vec::new();
            lifo(rules, &root, &root, &sample(), &mut visited);
            let mut sorted = visited.clone();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            assert_eq!(sorted, visited, "the keys' order is the walk's, under {rules:?}");
            for pair in visited.windows(2) {
                assert_ne!(pair.first().map(|p| &p.0), pair.get(1).map(|p| &p.0), "distinct keys");
            }
        }
    }

    /// A name that begins another sorts before it, and a folder's files sort before its subfolders, whatever the names.
    #[test]
    fn a_prefix_sorts_first_and_files_come_before_folders() {
        let root = root();
        let a = folder_key(PathRules::Posix, &root, &root.child(&Name::from("a")));
        let ab = folder_key(PathRules::Posix, &root, &root.child(&Name::from("ab")));
        // The later name (`ab`) is walked first: its key sorts first.
        assert!(ab < a);
        let file_in_a = file_key(PathRules::Posix, &root, &root.child(&Name::from("a")), &Name::from("zz"));
        let sub_of_a = folder_key(PathRules::Posix, &root, &root.child(&Name::from("a")).child(&Name::from("q")));
        assert!(file_in_a < sub_of_a, "a folder's files come before its subfolders");
    }

    /// A sorted sink replays the records in walk-key order, whatever order they were pushed in.
    #[test]
    fn a_sorted_sink_replays_the_walk_order() {
        let root = root();
        let mut visited = Vec::new();
        lifo(PathRules::Posix, &root, &root, &sample(), &mut visited);
        let path = pg_testkit::run_folder("scratch_scan", "scan-order").expect("a run folder").join("sorted");
        // An earlier run's folder under this name is removed first; none is the usual case.
        match std::fs::remove_dir_all(&path) {
            Ok(()) => {}
            Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "an earlier run's folder is removed"),
        }
        let dir = SpillDir::create(&path).expect("a spill folder");
        let mut sink = SortedSink::new(dir, 4096);
        for (key, label) in visited.iter().rev() {
            sink.push(key, label.as_bytes()).expect("pushes");
        }
        let replayed: Vec<Vec<u8>> = sink
            .finish()
            .expect("finishes")
            .map(|record| record.map(|r| sorted_key(&r).to_vec()).expect("reads"))
            .collect();
        let expected: Vec<Vec<u8>> = visited.iter().map(|(key, _)| key.clone()).collect();
        assert_eq!(replayed, expected);
    }
}
