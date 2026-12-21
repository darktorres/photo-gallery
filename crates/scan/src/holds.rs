//! Whether a place still holds a directory or a file: the answer the walk gives `ScanWriter::enter` (the catalog) when a
//! folder's row is new and the directory was at another place, and `ScanWriter::record_file` when a file is listed at a
//! name it has no link at and has a link elsewhere (a move found by the walk, or a hard link's other name). The disk is
//! asked: a place holds the directory or the file while the entry at its path has its file ID. A place that is gone, or
//! whose entry is another, does not hold it. Any failure to ask (its volume mounted nowhere, a folder that can't be read)
//! is "holds": the walk can't tell, so the place keeps its directory, or its file's link, and the walk that sees that
//! place settles it (a link a complete walk did not see goes in its sweep).

use std::io;
use std::path::{Path, PathBuf};

use pg_model::ids::FileIdentity;
use pg_model::location::Location;
use pg_model::rules::PathRules;
use pg_platform::dir::{file_id, file_ids};
use pg_platform::mounts::MountTable;
use pg_platform::names::disk_path;

/// The disk's answer to whether a place holds a directory or a file (see the module docs).
pub(crate) trait Holds {
    /// Whether `place` still holds the directory `identity`.
    fn holds(&mut self, place: &Location, identity: FileIdentity) -> bool;

    /// Whether `place` still holds the file `identity`.
    fn holds_file(&mut self, place: &Location, identity: FileIdentity) -> bool;
}

/// The disk, through the mount table: the place's full path, asked for its file ID.
pub(crate) struct OnDisk<'m> {
    mounts: &'m MountTable,
    rules: PathRules,
}

impl<'m> OnDisk<'m> {
    pub(crate) fn new(mounts: &'m MountTable, rules: PathRules) -> OnDisk<'m> {
        OnDisk { mounts, rules }
    }
}

impl Holds for OnDisk<'_> {
    fn holds(&mut self, place: &Location, identity: FileIdentity) -> bool {
        match self.mounts.full(place) {
            Some(full) => holds_at(&disk_path(self.rules, &full), identity),
            None => true,
        }
    }

    fn holds_file(&mut self, place: &Location, identity: FileIdentity) -> bool {
        match self.mounts.full(place) {
            Some(full) => file_held_at(&disk_path(self.rules, &full), identity),
            None => true,
        }
    }
}

/// A walk with no disk to ask (a synthetic listing, the bench's): every place holds its directory or file, as the walk
/// can't tell otherwise. The tests' walks ask their fake tree instead (`fake::TreeHolds`).
#[cfg(feature = "bench")]
pub(crate) struct Unknown;

#[cfg(feature = "bench")]
impl Holds for Unknown {
    fn holds(&mut self, _place: &Location, _identity: FileIdentity) -> bool {
        true
    }

    fn holds_file(&mut self, _place: &Location, _identity: FileIdentity) -> bool {
        true
    }
}

/// Whether the entry at `path` is the directory `identity`: its file ID, as its folder lists it. A path that is gone (the
/// entry, or the folder it is in) does not hold it; any other failure to read it can't tell, so it holds.
pub(crate) fn holds_at(path: &Path, identity: FileIdentity) -> bool {
    match file_ids(&[PathBuf::from(path)]) {
        Ok(ids) => ids.first() == Some(&identity.file_index),
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

/// Whether the entry at `path` is the file `identity`: its file ID, read from the entry alone (`file_id`: one open, no
/// listing of its folder, which may hold any number of files). A path that is gone (the entry, or the folder it is in)
/// does not hold it; any other failure to read it can't tell, so it holds.
pub(crate) fn file_held_at(path: &Path, identity: FileIdentity) -> bool {
    match file_id(path) {
        Ok(id) => id == identity.file_index,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory that is renamed keeps its file ID: the place it left does not hold it, the place it is at does.
    #[test]
    fn a_renamed_directory_is_held_at_its_new_place_only() {
        let dir = pg_testkit::run_folder("scratch_scan", "holds_rename").unwrap();
        let before = dir.join("before");
        let after = dir.join("after");
        std::fs::create_dir_all(&before).unwrap();
        let identity = FileIdentity { volume: 0, file_index: file_ids(std::slice::from_ref(&before)).unwrap()[0] };
        assert!(holds_at(&before, identity));
        std::fs::rename(&before, &after).unwrap();
        assert!(!holds_at(&before, identity), "the place it left no longer holds it");
        assert!(holds_at(&after, identity), "its new place holds it");
    }

    /// A file with two names (a hard link) is held at both; renamed, it is held at its new name only, and its folder's
    /// listing gives the identity `file_id` reads from the file alone.
    #[test]
    fn a_hard_linked_file_is_held_at_both_names_and_a_renamed_one_at_its_new_name() {
        let dir = pg_testkit::run_folder("scratch_scan", "holds_file").unwrap();
        let (a, b, c) = (dir.join("a.jpg"), dir.join("b.jpg"), dir.join("c.jpg"));
        std::fs::write(&a, b"x").unwrap();
        let identity = FileIdentity { volume: 0, file_index: file_ids(std::slice::from_ref(&a)).unwrap()[0] };
        assert_eq!(file_id(&a).unwrap(), identity.file_index, "the file's own identity is its listing's");
        if !pg_platform::testing::require(std::fs::hard_link(&a, &b).is_ok(), "hard links") {
            return;
        }
        assert!(file_held_at(&a, identity) && file_held_at(&b, identity), "both names hold it");
        std::fs::remove_file(&b).unwrap();
        std::fs::rename(&a, &c).unwrap();
        assert!(!file_held_at(&a, identity), "the name it left no longer holds it");
        assert!(file_held_at(&c, identity), "its new name holds it");
        assert!(!file_held_at(&dir.join("gone").join("c.jpg"), identity), "nor does a folder that is gone");
    }

    /// A place whose folder is gone does not hold the directory: it has nothing to hold it with.
    #[test]
    fn a_place_under_a_gone_folder_does_not_hold_it() {
        let dir = pg_testkit::run_folder("scratch_scan", "holds_gone").unwrap();
        let folder = dir.join("gone");
        std::fs::create_dir_all(&folder).unwrap();
        let identity = FileIdentity { volume: 0, file_index: file_ids(std::slice::from_ref(&folder)).unwrap()[0] };
        std::fs::remove_dir(&folder).unwrap();
        assert!(!holds_at(&folder.join("inside"), identity));
    }
}
