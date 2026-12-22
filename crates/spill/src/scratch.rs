//! The scratch root, `<catalog>.scratch/`, which holds the folders the spills work in. A folder is claimed for one owner (a
//! named user of scratch disk) with a size and a priority. The claim is checked against the free space of the root before
//! any folder is made, and it holds until its folder is dropped. Each claimed folder holds a liveness sidecar locked for as
//! long as the claim lives; opening the root sweeps the folders whose claims have ended.
//!
//! The ledger counts disk bytes, and it is this process's: there is no memory budget here. A priority only decides how
//! much free room a claim leaves for the claims above it: interactive claims may use all of it, pass claims leave
//! [`PASS_HEADROOM`], and maintenance claims leave [`MAINTENANCE_HEADROOM`].

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use pg_model::bytes::ByteUnits;
use pg_platform::diag;
use pg_platform::file::beside;
use pg_platform::live::{LiveFile, Liveness, liveness};
use pg_platform::volume;

use crate::claim::{Claim, Ledger, lock};
use crate::dir::SpillDir;
use crate::error::{Error, Result};

/// The named users of scratch disk (see `crate::owner`): the scratch root's folders and claims name them.
use crate::owner::Owner;

/// The suffix of the scratch root, beside the catalog.
const SCRATCH_SUFFIX: &str = ".scratch";

/// The liveness sidecar of a claimed folder: locked for as long as its claim lives.
const SIDECAR: &str = ".live";

/// The free room a pass claim leaves for interactive claims.
pub const PASS_HEADROOM: u64 = 64 * u64::MIB;

/// The free room a maintenance claim leaves, for the pass and interactive claims above it. It is more than [`PASS_HEADROOM`].
pub const MAINTENANCE_HEADROOM: u64 = 256 * u64::MIB;

/// The folder names of claims, numbered within the process by this counter (with the process id, across processes).
static CLAIM_SEQ: AtomicU64 = AtomicU64::new(0);

/// How much a claim may crowd the disk. Interactive work comes first, then passes, then maintenance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    /// Work the user is waiting on: it may use all the free room.
    Interactive,
    /// A pass: it leaves [`PASS_HEADROOM`] free for interactive claims.
    Pass,
    /// Maintenance: it leaves [`MAINTENANCE_HEADROOM`] free for the claims above it.
    Maintenance,
}

impl Priority {
    /// The free room this priority leaves for the claims above it.
    fn headroom(self) -> u64 {
        match self {
            Priority::Interactive => 0,
            Priority::Pass => PASS_HEADROOM,
            Priority::Maintenance => MAINTENANCE_HEADROOM,
        }
    }
}

/// The scratch root of one catalog (see the module's docs).
#[derive(Debug)]
pub struct ScratchRoot {
    root: PathBuf,
    ledger: Arc<Mutex<Ledger>>,
}

impl ScratchRoot {
    /// The scratch root of `catalog` (`<catalog>.scratch`), made when it is missing. Opening sweeps the folders whose claims
    /// have ended; a folder whose claim is live is kept.
    pub fn open(catalog: &Path) -> Result<ScratchRoot> {
        let root = beside(catalog, SCRATCH_SUFFIX);
        fs::create_dir_all(&root)?;
        sweep(&root);
        Ok(ScratchRoot { root, ledger: Arc::new(Mutex::new(Ledger::new())) })
    }

    /// The root folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Claims `bytes` of disk for `owner` at `priority`, and makes the folder of the claim, returned as its [`SpillDir`]. The
    /// claim is refused before any folder is made when the free space, less the bytes already claimed, can't hold `bytes`
    /// and the headroom of `priority` ([`Error::OutOfSpace`]). It holds until the folder is dropped.
    pub fn claim(&self, owner: Owner, bytes: u64, priority: Priority) -> Result<SpillDir> {
        let mut ledger = lock(&self.ledger);
        check_space(&self.root, &ledger, owner, bytes, priority)?;
        let folder = make_folder(&self.root, owner)?;
        let live = match LiveFile::hold(&folder.join(SIDECAR)) {
            Ok(live) => live,
            Err(error) => {
                remove_quietly(&folder);
                return Err(error.into());
            }
        };
        let held = ledger.entry(owner).or_insert(0);
        *held = held.saturating_add(bytes);
        let claim = Claim { ledger: Arc::clone(&self.ledger), owner, bytes };
        Ok(SpillDir::claimed(folder, live, claim))
    }
}

/// Refuses a claim the free space can't hold, with the headroom of its priority. A volume whose free space the platform
/// can't read goes ahead unchecked (see `pg_platform::volume`).
fn check_space(root: &Path, ledger: &Ledger, owner: Owner, bytes: u64, priority: Priority) -> Result<()> {
    let Some(space) = volume::space(root) else {
        return Ok(());
    };
    let reserved = ledger.values().fold(0u64, |sum, held| sum.saturating_add(*held));
    let free = space.free.saturating_sub(reserved);
    let needed = bytes.saturating_add(priority.headroom());
    if needed > free {
        return Err(Error::OutOfSpace { owner, needed, free });
    }
    Ok(())
}

/// A new folder for a claim of `owner`: `<root>/<owner>/<pid>-<n>`.
fn make_folder(root: &Path, owner: Owner) -> Result<PathBuf> {
    let dir = root.join(owner.folder());
    fs::create_dir_all(&dir)?;
    loop {
        let n = CLAIM_SEQ.fetch_add(1, Ordering::Relaxed);
        let folder = dir.join(format!("{}-{n}", std::process::id()));
        // `create_dir` on purpose: AlreadyExists is the signal to take the next number.
        #[expect(clippy::create_dir, reason = "AlreadyExists picks the next number; create_dir_all accepts it")]
        let made = fs::create_dir(&folder);
        match made {
            Ok(()) => return Ok(folder),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// Removes the folders of claims that have ended, in every owner's folder: a folder whose sidecar is missing (its claim never
/// took its hold) or unlocked. A folder that can't be judged is kept, and counted.
fn sweep(root: &Path) {
    for owner in Owner::ALL {
        let dir = root.join(owner.folder());
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                diag::failure("scratch_sweep_unreadable", &format!("{}: {error}", dir.display()));
                continue;
            }
        };
        for entry in entries {
            let folder = match entry {
                Ok(entry) => entry.path(),
                Err(error) => {
                    diag::failure("scratch_sweep_unreadable", &format!("{}: {error}", dir.display()));
                    continue;
                }
            };
            if folder.is_dir() && has_ended(&folder) {
                remove_quietly(&folder);
            }
        }
    }
}

/// Whether the claim of `folder` has ended: its sidecar is missing, or no open handle holds its lock.
fn has_ended(folder: &Path) -> bool {
    let sidecar = folder.join(SIDECAR);
    match sidecar.try_exists() {
        Ok(present) => !present || liveness(&sidecar) == Liveness::Dead,
        Err(error) => {
            diag::failure("scratch_sidecar_unknown", &format!("{}: {error}", sidecar.display()));
            false
        }
    }
}

/// Whether `path` is a catalog's scratch root that still holds a live claim: a folder named `<catalog>.scratch` with a claim
/// folder (`<root>/<owner>/<claim>`, as the sweep reads them) whose liveness sidecar is locked (the sweep's `has_ended` judges the same). A root
/// whose claims have all ended holds nothing in use, so it is an ordinary folder to remove; the test kit's run-folder
/// cleanup tells the two apart with this.
pub fn is_live_root(path: &Path) -> bool {
    let named = path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.ends_with(SCRATCH_SUFFIX));
    if !named || !path.is_dir() {
        return false;
    }
    Owner::ALL.iter().any(|owner| {
        let Ok(entries) = fs::read_dir(path.join(owner.folder())) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let folder = entry.path();
            folder.is_dir() && liveness(&folder.join(SIDECAR)) == Liveness::Live
        })
    })
}

/// Removes a folder and everything in it. A folder that can't be removed (another process holds a file in it) is counted.
fn remove_quietly(folder: &Path) {
    if let Err(error) = fs::remove_dir_all(folder)
        && error.kind() != io::ErrorKind::NotFound
    {
        diag::failure("scratch_not_removed", &format!("{}: {error}", folder.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A catalog path in a fresh test folder: the catalog itself need not exist, only its scratch root beside it.
    fn catalog(name: &str) -> PathBuf {
        pg_platform::testing::run_folder("spill", name).unwrap().join("catalog.sqlite")
    }

    // A claim the disk can't hold is refused before any folder is made.
    #[test]
    fn the_ledger_refuses_an_oversize_claim_before_any_work() {
        let root = ScratchRoot::open(&catalog("scratch-oversize")).unwrap();
        let refused = root.claim(Owner::Reorder, u64::MAX / 2, Priority::Interactive).unwrap_err();
        assert!(matches!(refused, Error::OutOfSpace { owner: Owner::Reorder, .. }), "{refused}");
        assert_eq!(
            fs::read_dir(root.root().join(Owner::Reorder.folder())).map_or(0, |d| d.count()),
            0,
            "no folder made"
        );
    }

    // A claim is a folder in its owner's place, and dropping the claim removes the folder.
    #[test]
    fn a_claim_is_a_folder_that_goes_when_it_is_dropped() {
        let root = ScratchRoot::open(&catalog("scratch-drop")).unwrap();
        let claim = root.claim(Owner::Sqlite, 1024, Priority::Pass).unwrap();
        let path = claim.path().to_path_buf();
        assert!(path.starts_with(root.root().join("sqlite")), "{}", path.display());
        assert!(path.is_dir());
        drop(claim);
        assert!(!path.exists());
    }

    // Reopening the root keeps the folder of a live claim, and sweeps a folder left by a claim that has ended.
    #[test]
    fn a_reopened_root_never_sweeps_a_live_claim_and_sweeps_an_ended_one() {
        let catalog = catalog("scratch-sweep");
        let root = ScratchRoot::open(&catalog).unwrap();
        let live = root.claim(Owner::Picker, 0, Priority::Interactive).unwrap();
        let ended = root.root().join(Owner::Picker.folder()).join("left-behind");
        fs::create_dir_all(&ended).unwrap();
        let _reopened = ScratchRoot::open(&catalog).unwrap();
        assert!(live.path().is_dir(), "a live claim is kept");
        assert!(!ended.exists(), "a folder whose claim ended is swept");
    }
}
