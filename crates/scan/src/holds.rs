//! Whether a place still holds a directory: the answer the walk gives [`pg_catalog::ScanWriter::enter`] when a folder's row is
//! new and the directory was at another place (a move found by the walk). The disk is asked: a place holds the directory
//! while the file at its path has the directory's file ID. A place that is gone, or whose file is another, does not hold it.
//! Any failure to ask (its volume mounted nowhere, a folder that can't be read) is "holds": the walk can't tell, so the
//! place keeps its directory, and the other walk that holds it settles it.

use std::io;
use std::path::{Path, PathBuf};

use pg_model::ids::FileIdentity;
use pg_model::location::Location;
use pg_model::rules::PathRules;
use pg_platform::dir::file_ids;
use pg_platform::mounts::MountTable;
use pg_platform::names::disk_path;

/// The disk's answer to whether a place holds a directory (see the module docs).
pub(crate) trait Holds {
    /// Whether `place` still holds the directory `identity`.
    fn holds(&mut self, place: &Location, identity: FileIdentity) -> bool;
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
}

/// A walk with no disk to ask (a synthetic listing, the bench's): every place holds its directory, as the walk can't tell
/// otherwise.
#[cfg(any(test, feature = "bench"))]
pub(crate) struct Unknown;

#[cfg(any(test, feature = "bench"))]
impl Holds for Unknown {
    fn holds(&mut self, _place: &Location, _identity: FileIdentity) -> bool {
        true
    }
}

/// Whether the file at `path` is the directory `identity`: its file ID, as its folder lists it. A path that is gone (the
/// file, or the folder it is in) does not hold it; any other failure to read it can't tell, so it holds.
pub(crate) fn holds_at(path: &Path, identity: FileIdentity) -> bool {
    match file_ids(&[PathBuf::from(path)]) {
        Ok(ids) => ids.first() == Some(&identity.file_index),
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
        std::fs::create_dir(&before).unwrap();
        let identity = FileIdentity { volume: 0, file_index: file_ids(std::slice::from_ref(&before)).unwrap()[0] };
        assert!(holds_at(&before, identity));
        std::fs::rename(&before, &after).unwrap();
        assert!(!holds_at(&before, identity), "the place it left no longer holds it");
        assert!(holds_at(&after, identity), "its new place holds it");
    }

    /// A place whose folder is gone does not hold the directory: it has nothing to hold it with.
    #[test]
    fn a_place_under_a_gone_folder_does_not_hold_it() {
        let dir = pg_testkit::run_folder("scratch_scan", "holds_gone").unwrap();
        let folder = dir.join("gone");
        std::fs::create_dir(&folder).unwrap();
        let identity = FileIdentity { volume: 0, file_index: file_ids(std::slice::from_ref(&folder)).unwrap()[0] };
        std::fs::remove_dir(&folder).unwrap();
        assert!(!holds_at(&folder.join("inside"), identity));
    }
}
