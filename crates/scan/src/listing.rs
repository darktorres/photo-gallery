//! The folder listing a scan reads with: [`Listing`], the platform's [`Lister`] or a fake in the tests and the benches, and
//! the entries the walk keeps of a listing ([`DirEntry`]).

use std::io;
use std::ops::ControlFlow;

use pg_model::media::Ext;
use pg_model::name::Name;
use pg_model::refusal::RefusedReason;
use pg_model::rules::{Path as RulePath, PathRules};
use pg_platform::dir::{Entry, ListCounts, Lister};
use pg_platform::names::units_of;
use pg_platform::native::Unit;

use crate::error::Result;
use crate::refusal;

/// The folder listing a scan reads with: the platform's [`Lister`], or a fake in the tests and the benches
/// (`fake::TreeListing`). A listing runs on the walk's thread, and on the worker threads that list folders ahead of
/// it, each with a lister of its own ([`Listing::fresh`]).
pub trait Listing: Send {
    /// An open folder, as [`Listing::open`] gives it.
    type Dir;
    /// Opens the folder at `path` for listing.
    fn open(&mut self, path: &[Unit]) -> io::Result<Self::Dir>;
    /// The device the folder is on, as its entries number theirs (`Entry::device`): none where every folder is on one
    /// volume (Windows).
    fn device(&self, dir: &Self::Dir) -> Option<u64>;
    /// The volume the folder is on, by its stable identity: `None` when it has none, or another device holds it, and the
    /// folder is refused. A folder below the root has its volume from its entry (`volume_of_device`).
    fn volume(&mut self, dir: &Self::Dir) -> io::Result<Option<u64>>;
    /// Passes each entry of the open folder to `each`, in the order the system lists them, until the listing ends or
    /// `each` breaks it: the result is then `Break`, and no entry after the one it broke on is given.
    fn each(&mut self, dir: &Self::Dir, each: impl FnMut(Entry<'_>) -> ControlFlow<()>) -> io::Result<ControlFlow<()>>;
    /// The identity of device `device`, from `probe`, a path on it: `None` when the device has none, or another device
    /// holds it. Kept, so that a second device with the same identity is refused. The walk calls it on its own thread, in
    /// the order it lists the folders: the identities are the same as a walk with no workers gives.
    fn volume_of_device(&mut self, device: u64, probe: &[Unit]) -> Option<u64>;
    /// Whether the folder at `path`, on a device other than the root's, may be walked into: the reason it may not, if not.
    fn check_mount(&mut self, path: &[Unit]) -> Result<(), RefusedReason>;
    /// A lister of its own for a worker thread. A worker only lists, so it starts with no device identities.
    fn fresh(&self) -> Self;
    /// What this lister has done since it was made (its opens, its reads of folder records, the entries it gave and the
    /// entries that vanished as they were listed), for the walk's `dir.*` counts. Zero for a listing that keeps none (the
    /// fake tree's).
    fn counts(&self) -> ListCounts {
        ListCounts::default()
    }
}

impl Listing for Lister {
    type Dir = pg_platform::dir::Dir;

    fn open(&mut self, path: &[Unit]) -> io::Result<Self::Dir> {
        Lister::open(self, path)
    }

    fn device(&self, dir: &Self::Dir) -> Option<u64> {
        Lister::device(self, dir)
    }

    fn volume(&mut self, dir: &Self::Dir) -> io::Result<Option<u64>> {
        Lister::folder_volume(self, dir)
    }

    fn each(&mut self, dir: &Self::Dir, each: impl FnMut(Entry<'_>) -> ControlFlow<()>) -> io::Result<ControlFlow<()>> {
        Lister::each(self, dir, each)
    }

    fn volume_of_device(&mut self, device: u64, probe: &[Unit]) -> Option<u64> {
        Lister::map_device(self, device, probe)
    }

    fn check_mount(&mut self, path: &[Unit]) -> Result<(), RefusedReason> {
        refusal::check_mount(path)
    }

    fn fresh(&self) -> Lister {
        Lister::new()
    }

    fn counts(&self) -> ListCounts {
        Lister::counts(self)
    }
}

/// A folder or a media file in a listing. Files the library doesn't hold aren't listed.
pub(crate) struct DirEntry {
    pub(crate) name: Name,
    /// `None` for a folder.
    pub(crate) ext: Option<Ext>,
    pub(crate) file_id: u64,
    pub(crate) size: u64,
    pub(crate) mtime: i64,
    /// A reparse point (a junction, a symlink, or a cloud placeholder's reparse data): never followed.
    pub(crate) reparse: bool,
    /// The device the entry is on as its listing numbers it (`Entry::device`); `None` on the folder's own volume.
    pub(crate) device: Option<u64>,
    pub(crate) created: Option<i64>,
}

/// Whether an entry is on a device other than its folder's: both devices are known, and they differ. Where the platform
/// has one volume per folder (no devices), none is.
pub(crate) fn other_device(e: &DirEntry, folder: Option<u64>) -> bool {
    matches!((e.device, folder), (Some(device), Some(own)) if device != own)
}

/// The folder at `path`, opened for listing: by its units, as the system takes them.
pub(crate) fn open_folder<L: Listing>(lister: &mut L, rules: PathRules, path: &RulePath) -> io::Result<L::Dir> {
    lister.open(&units_of(&rules.join(path)))
}
