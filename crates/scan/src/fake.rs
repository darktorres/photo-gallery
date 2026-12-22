//! The folder tree of the tests and the benches: a [`Listing`] with no file system under it. The tests spell its
//! folders relative to a fake root (`path_of`) and build it with [`TreeListing::under`]; the benches' synthetic tree
//! (`crate::synthetic::generate`) builds it from the folders' units directly. It exists only for tests and with the
//! `bench` feature.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use pg_model::refusal::RefusedReason;
use pg_model::rules::PathRules;
use pg_platform::dir::Entry;
use pg_platform::names::units_of;
use pg_platform::native::Unit;

use crate::listing::Listing;

/// One entry of a fake folder.
#[derive(Clone)]
pub struct TreeEntry {
    /// The name as the system lists it.
    pub name: Vec<Unit>,
    /// Whether the entry is a folder.
    pub folder: bool,
    /// Whether the entry is a reparse point (a junction, a symlink, or a cloud placeholder).
    pub reparse: bool,
    /// The file ID, the identity the catalog keeps the entry's rows by (0 is none).
    pub file_id: u64,
    /// The size in bytes.
    pub size: u64,
    /// The modification time, in the catalog's units.
    pub mtime: i64,
    /// The device the entry is on, when it is not the folder's own (`Entry::device`).
    pub device: Option<u64>,
}

/// What a hook runs: a test's closure, behind a lock, so that a listing and its forks (`fresh`) can run it from any
/// thread.
type Hook = Arc<Mutex<dyn FnMut() + Send>>;

/// A folder tree to list. The folders are keyed by their units as the walk opens them, and each one that can be opened
/// has its entries. A folder's mount may be refused. A folder's hooks run when it is listed: the `before` ones before
/// its entries are given, the `after` ones once they all are. The fake's devices are its identities: every folder is
/// on `root_volume`'s device, and an entry's device is its own. A fork lists the same tree with the same hooks.
#[derive(Clone)]
pub struct TreeListing {
    /// How the folders' paths are spelled (and so compared) by the builder methods.
    rules: PathRules,
    root_volume: u64,
    folders: Arc<BTreeMap<Vec<Unit>, Vec<TreeEntry>>>,
    /// Folders whose mount is refused by the file system.
    refused: Arc<BTreeSet<Vec<Unit>>>,
    /// Run when the folder is listed, before its entries are given.
    before: Arc<BTreeMap<Vec<Unit>, Vec<Hook>>>,
    /// Run when the folder has been listed, after its entries are given.
    after: Arc<BTreeMap<Vec<Unit>, Vec<Hook>>>,
    /// How many times each folder has been listed (shared by the forks).
    listings: Arc<Mutex<BTreeMap<Vec<Unit>, usize>>>,
    /// The listing of each folder that fails, by its number (1 is its first listing).
    failing: Arc<BTreeMap<Vec<Unit>, usize>>,
    /// The listing of each folder that fails after giving all its entries, by its number.
    failing_after: Arc<BTreeMap<Vec<Unit>, usize>>,
    /// The folders whose every listing fails once it has given this many entries.
    failing_at: Arc<BTreeMap<Vec<Unit>, usize>>,
    /// How long each open takes (a disk's seek): none by default.
    open_delay: Duration,
    /// The entries given by every listing so far (shared by the forks).
    given: Arc<Mutex<u64>>,
}

impl TreeListing {
    /// The tree of `folders` (each folder's entries, by its units as the walk opens it), its root on `root_volume`,
    /// with no mount refused and no hook.
    pub fn new(rules: PathRules, root_volume: u64, folders: BTreeMap<Vec<Unit>, Vec<TreeEntry>>) -> TreeListing {
        TreeListing {
            rules,
            root_volume,
            folders: Arc::new(folders),
            refused: Arc::default(),
            before: Arc::default(),
            after: Arc::default(),
            listings: Arc::default(),
            failing: Arc::default(),
            failing_after: Arc::default(),
            failing_at: Arc::default(),
            open_delay: Duration::ZERO,
            given: Arc::default(),
        }
    }

    /// The same tree, with every listing of the folder at `rel` failing once it has given `entries` entries (an I/O
    /// error part-way through a directory's read).
    pub fn failing_after_entries(mut self, rel: &str, entries: usize) -> TreeListing {
        let folder = at(self.rules, rel);
        Arc::make_mut(&mut self.failing_at).extend([(folder, entries)]);
        self
    }

    /// The same tree, each open of a folder taking `delay` (as a disk's seek does), on whichever thread lists it.
    pub fn slow_opens(mut self, delay: Duration) -> TreeListing {
        self.open_delay = delay;
        self
    }

    /// The entries every listing of the tree has given so far, the forks' included.
    pub fn entries_given(&self) -> u64 {
        *self.given.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The same tree, with the `nth` listing of the folder at `rel` failing after it gave all its entries (an error at
    /// the end of a directory's read): the walk has decided them all, and pushed its subfolders, when it fails.
    pub fn failing_after(mut self, rel: &str, nth: usize) -> TreeListing {
        let folder = at(self.rules, rel);
        Arc::make_mut(&mut self.failing_after).extend([(folder, nth)]);
        self
    }

    /// The same tree, with the `nth` listing of the folder at `rel` failing (1 is its first listing, 2 its second: a
    /// walk's relist of a folder it has validated).
    pub fn failing_listing(mut self, rel: &str, nth: usize) -> TreeListing {
        let folder = at(self.rules, rel);
        Arc::make_mut(&mut self.failing).extend([(folder, nth)]);
        self
    }

    /// The tree of `tree`: each folder with its entries, by its path relative to the fake root (see [`path_of`]).
    /// A folder named twice keeps its first entries.
    pub fn under<S: AsRef<str>>(rules: PathRules, root_volume: u64, tree: &[(S, Vec<TreeEntry>)]) -> TreeListing {
        // Reversed, so the collect (which keeps the last value of a key) keeps each folder's first entries.
        let folders: BTreeMap<Vec<Unit>, Vec<TreeEntry>> =
            tree.iter().rev().map(|(rel, entries)| (at(rules, rel.as_ref()), entries.clone())).collect();
        TreeListing::new(rules, root_volume, folders)
    }

    /// The same tree, with the mount of the folder at `rel` refused by its file system.
    pub fn refusing(mut self, rel: &str) -> TreeListing {
        let folder = at(self.rules, rel);
        Arc::make_mut(&mut self.refused).extend([folder]);
        self
    }

    /// The same tree, running `hook` each time the folder at `rel` is listed, before its entries are given.
    pub fn on_listing(mut self, rel: &str, hook: impl FnMut() + Send + 'static) -> TreeListing {
        let folder = at(self.rules, rel);
        let hook: Hook = Arc::new(Mutex::new(hook));
        Arc::make_mut(&mut self.before).entry(folder).or_default().push(hook);
        self
    }

    /// The same tree, running `hook` once the folder at `rel` has been listed (all its entries given): not after a
    /// listing that broke off (a stop, or a first listing that stopped past the inline bound, `walk::gather`).
    pub fn after_listing(mut self, rel: &str, hook: impl FnMut() + Send + 'static) -> TreeListing {
        let folder = at(self.rules, rel);
        let hook: Hook = Arc::new(Mutex::new(hook));
        Arc::make_mut(&mut self.after).entry(folder).or_default().push(hook);
        self
    }

    /// The tree's answers to whether a place holds a directory or a file ([`TreeHolds`]): the disk the walk asks.
    #[cfg(test)]
    pub(crate) fn holds(&self) -> TreeHolds {
        TreeHolds { rules: self.rules, folders: Arc::clone(&self.folders) }
    }
}

/// Whether a place of the fake tree holds a directory or a file, as the disk would answer it (`crate::holds::Holds`): the
/// entry at the place's name in its folder has the identity's file ID. A place outside the fake root, in a folder the tree
/// lacks, or whose entry is gone or another, does not hold it.
#[cfg(test)]
pub(crate) struct TreeHolds {
    rules: PathRules,
    folders: Arc<BTreeMap<Vec<Unit>, Vec<TreeEntry>>>,
}

#[cfg(test)]
impl TreeHolds {
    /// Whether the entry at `place` is a folder (`folder`) or a file with the file ID of `identity`.
    fn held(&self, place: &pg_model::location::Location, identity: pg_model::ids::FileIdentity, folder: bool) -> bool {
        // The fake root is the folder `x` at the anchor (`path_of`): a place's parts are `x` and its parts under it.
        let Some((parent, name)) = place.split_last() else { return false };
        let Some((root, rel)) = parent.parts().split_first() else { return false };
        if root.as_bytes() != b"x" {
            return false;
        }
        let rel: Vec<String> = rel.iter().map(|n| String::from_utf8_lossy(n.as_bytes()).into_owned()).collect();
        let Some(entries) = self.folders.get(&at(self.rules, &rel.join("/"))) else { return false };
        let name = units_of(name.as_bytes());
        entries.iter().any(|e| e.name == name && e.folder == folder && e.file_id == identity.file_index)
    }
}

#[cfg(test)]
impl crate::holds::Holds for TreeHolds {
    fn holds(&mut self, place: &pg_model::location::Location, identity: pg_model::ids::FileIdentity) -> bool {
        self.held(place, identity, true)
    }

    fn holds_file(&mut self, place: &pg_model::location::Location, identity: pg_model::ids::FileIdentity) -> bool {
        self.held(place, identity, false)
    }
}

impl Listing for TreeListing {
    type Dir = Vec<Unit>;

    fn open(&mut self, path: &[Unit]) -> io::Result<Self::Dir> {
        if !self.open_delay.is_zero() {
            std::thread::sleep(self.open_delay);
        }
        self.folders.get_key_value(path).map(|(folder, _)| folder.clone()).ok_or_else(unopenable)
    }

    fn device(&self, _dir: &Self::Dir) -> Option<u64> {
        Some(self.root_volume)
    }

    fn volume(&mut self, _dir: &Self::Dir) -> io::Result<Option<u64>> {
        Ok(Some(self.root_volume))
    }

    /// The fake's devices are its identities: a device is the volume it is.
    fn volume_of_device(&mut self, device: u64, _probe: &[Unit]) -> Option<u64> {
        Some(device)
    }

    fn check_mount(&mut self, path: &[Unit]) -> Result<(), RefusedReason> {
        if self.refused.contains(path) {
            return Err(RefusedReason::Nfs);
        }
        Ok(())
    }

    fn fresh(&self) -> TreeListing {
        self.clone()
    }

    fn each(
        &mut self,
        dir: &Self::Dir,
        mut each: impl FnMut(Entry<'_>) -> ControlFlow<()>,
    ) -> io::Result<ControlFlow<()>> {
        let entries = self.folders.get(dir).ok_or_else(|| io::Error::other("no such fake folder"))?;
        // The listings of this folder so far, across the forks (a worker's listing counts as one): the fault of
        // `failing_listing` is the nth.
        let nth = {
            let mut listings = self.listings.lock().unwrap_or_else(PoisonError::into_inner);
            let count = listings.entry(dir.clone()).or_insert(0);
            *count += 1;
            *count
        };
        if self.failing.get(dir) == Some(&nth) {
            return Err(io::Error::other("the fake listing fails here"));
        }
        run(self.before.get(dir));
        let fails_at = self.failing_at.get(dir).copied();
        for (i, e) in entries.iter().enumerate() {
            if fails_at == Some(i) {
                return Err(io::Error::other("the fake listing fails part-way"));
            }
            *self.given.lock().unwrap_or_else(PoisonError::into_inner) += 1;
            let flow = each(Entry {
                name: &e.name,
                folder: e.folder,
                reparse: e.reparse,
                file_id: e.file_id,
                size: e.size,
                mtime: e.mtime,
                device: e.device,
                created: None,
                attributes: 0,
                reparse_tag: None,
            });
            if flow.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        if self.failing_after.get(dir) == Some(&nth) {
            return Err(io::Error::other("the fake listing fails at its end"));
        }
        run(self.after.get(dir));
        Ok(ControlFlow::Continue(()))
    }
}

/// The error a fake listing gives for a folder it cannot open: one kind and text for every fake of the walk.
fn unopenable() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "the folder can't be opened")
}

/// Runs each of `hooks`, in order, if there are any.
fn run(hooks: Option<&Vec<Hook>>) {
    for hook in hooks.into_iter().flatten() {
        let mut call = hook.lock().unwrap_or_else(PoisonError::into_inner);
        (*call)();
    }
}

/// The units of the folder at `rel` under the fake root, as the walk opens it.
fn at(rules: PathRules, rel: &str) -> Vec<Unit> {
    units_of(path_of(rules, rel).as_bytes())
}

/// The text of the folder at `rel` in the fake tree under `rules`: `rel` is its path under the fake root (`""` is the
/// root, its parts separated by `/`), spelled as the walk opens it.
pub fn path_of(rules: PathRules, rel: &str) -> String {
    match (rel.is_empty(), rules) {
        (true, PathRules::Windows) => r"D:\x".to_string(),
        (true, PathRules::Posix) => "/x".to_string(),
        (false, PathRules::Windows) => format!(r"D:\x\{}", rel.replace('/', r"\")),
        (false, PathRules::Posix) => format!("/x/{rel}"),
    }
}
