//! The scan's entry points and the walk's orchestration: the checks a folder must pass, the root's volume, and the walk
//! over a listing, which opens the root, takes its lease, runs the walk (`walk::walk_leased`) and classifies how it ended
//! (`error::ScanError`).

use std::time::Duration;

use pg_catalog::Catalog;
use pg_catalog::pair::Pairing;
use pg_jobs::control::Control;
use pg_model::location::Location;
use pg_model::refusal::RefusedReason;
use pg_model::rules::{Path as RulePath, PathRules};
use pg_platform::dir::Lister;
use pg_platform::mounts::MountTable;
use pg_platform::names::units_of;
use pg_span::Counts;

use crate::error::{Error, ScanError, lost, out_of_space, removed};
#[cfg(feature = "bench")]
use crate::holds::Unknown;
use crate::holds::{Holds, OnDisk};
use crate::listing::{Listing, open_folder};
use crate::pace::{BATCH, Pacing, RENEW_EVERY, Start};
use crate::place::RootAt;
use crate::refusal;
use crate::stats::ScanStats;
use crate::walk::{FRAMES_RAM, INLINE_ENTRIES, WORKERS, walk_leased};

/// Whether the folder at the full path `root` may be scanned for its identities: the reason it may not, if not. The
/// scan makes this check first, and so does adding a folder to the library.
pub fn check_folder(rules: PathRules, root: &RulePath) -> Result<(), RefusedReason> {
    refusal::check_root(&units_of(&rules.join(root)), &pg_platform::names::disk_path(rules, root))
}

/// Record the media files under `root` (a library folder, by its location); files it no longer holds are marked missing.
/// The folder is walked at the full path `mounts` makes of its location. A folder whose volume is mounted nowhere is
/// [`ScanError::Refused`] ([`RefusedReason::VolumeOffline`]), with nothing recorded: the drive is away, and the walk waits
/// for it. A folder that [`check_folder`] refuses, or whose volume another disk has taken the place of
/// ([`RefusedReason::VolumeChanged`]), is [`ScanError::Refused`] before any walk: no scans row is written, nothing is
/// marked missing, and the refusal goes in the folder ledger (`Catalog::folder_refused`), which the next complete walk
/// of the folder, or of one above it, sweeps. A walk of an overlapping folder running is [`ScanError::Busy`].
pub fn scan(
    catalog: &mut Catalog,
    root: &Location,
    mounts: &MountTable,
    ctl: &Control,
) -> Result<ScanStats, ScanError> {
    let Some(full) = mounts.full(root) else {
        tracing::info!(
            class = "offline",
            folder = %catalog.rules().display_location(root),
            "scan waits: the folder's volume is mounted nowhere"
        );
        return Err(ScanError::Refused(RefusedReason::VolumeOffline));
    };
    if let Err(reason) = check_folder(catalog.rules(), &full) {
        return Err(refuse(catalog, root, ctl, reason)?);
    }
    let rules = catalog.rules();
    walk(catalog, root, &full, ctl, &mut Lister::new(), &mut OnDisk::new(mounts, rules))
}

/// The refusal of `root` for `reason`, recorded in the folder ledger: the [`ScanError::Refused`] to return, or the error
/// of recording it.
fn refuse(catalog: &Catalog, root: &Location, ctl: &Control, reason: RefusedReason) -> Result<ScanError, ScanError> {
    let shown = catalog.rules().display_location(root);
    let recorded = catalog
        .folder_refused(root, &reason.to_string())
        .map_err(|e| Error::step(format!("recording that {shown} is refused"), e))?;
    if recorded {
        ctl.ledger_changed();
    }
    tracing::info!(class = "refused", folder = %shown, reason = %reason, "scan refused: the folder's file system keeps the scan out");
    Ok(ScanError::Refused(reason))
}

/// [`scan`]'s walk over any listing, without the refusal check (which reads the folder itself): for the benches, which
/// walk a synthetic tree ([`crate::synthetic::generate`]) of `root` at the full path `full`.
#[cfg(feature = "bench")]
pub fn scan_with<L: Listing>(
    catalog: &mut Catalog,
    root: &Location,
    full: &RulePath,
    ctl: &Control,
    lister: &mut L,
) -> Result<ScanStats, ScanError> {
    walk(catalog, root, full, ctl, lister, &mut Unknown)
}

/// The walk of `root` at the full path `full`, over any listing: [`scan`] after its check. The root is opened and the
/// lease taken; then the walk itself.
pub(crate) fn walk<L: Listing>(
    catalog: &mut Catalog,
    root: &Location,
    full: &RulePath,
    ctl: &Control,
    lister: &mut L,
    holds: &mut dyn Holds,
) -> Result<ScanStats, ScanError> {
    walk_paced(catalog, root, full, ctl, lister, holds, pacing_of(BATCH, RENEW_EVERY))
}

/// The pacing of a walk that writes a batch once it holds `batch_size` entries (`BATCH`; the tests use small ones, to cross
/// it), and renews the lease once `renew_every` has passed since the last renewal (`RENEW_EVERY`; the tests use a shorter
/// one). The workers and the frames are the walk's own.
pub(crate) fn pacing_of(batch_size: usize, renew_every: Duration) -> Pacing {
    Pacing { batch: batch_size, renew_every, workers: WORKERS, frames_ram: FRAMES_RAM, inline_entries: INLINE_ENTRIES }
}

/// [`walk`] with its pacing given whole: `pacing.workers` workers list folders ahead of the walk, each on a
/// read-only connection of its own. A catalog in memory has no file another connection can open, so its walk has none.
/// The root opened at `full` must be on `root`'s volume: another disk mounted where it was is refused
/// ([`RefusedReason::VolumeChanged`]), as its files are not the folder's.
pub(crate) fn walk_paced<L: Listing>(
    catalog: &mut Catalog,
    root: &Location,
    full: &RulePath,
    ctl: &Control,
    lister: &mut L,
    holds: &mut dyn Holds,
    pacing: Pacing,
) -> Result<ScanStats, ScanError> {
    // The scan's span: its setup, its walk and its post-walk work (pairing, missing marks) are its children. The
    // transaction time they cause is rolled up into it at each child's close (`catalog.tx.*`, `rollup`).
    let rules = catalog.rules();
    let pass = pg_span::pg_span!(
        tracing::Level::INFO,
        "pass.scan",
        pass = "scan",
        tally_scope = true,
        folder = %rules.display(full),
        changed = tracing::field::Empty,
        missing = tracing::field::Empty,
        folders = tracing::field::Empty,
        errors = tracing::field::Empty
    );
    let _pass = pass.enter();
    let setup = pg_span::pg_span!(tracing::Level::DEBUG, "scan.setup", folder = %rules.display(full)).entered();
    let root_dir =
        open_folder(lister, rules, full).map_err(|e| Error::step(format!("can't open {}", rules.display(full)), e))?;
    let root_device = lister.device(&root_dir);
    let root_volume =
        lister.volume(&root_dir).map_err(|e| Error::step(format!("the volume of {}", rules.display(full)), e))?;
    // A volume with no stable identity (or one another device holds) is refused, as the library refuses it when added.
    let Some(root_volume) = root_volume else {
        drop(setup);
        return Err(refuse(catalog, root, ctl, RefusedReason::NoStableIdentity)?);
    };
    if root_volume != root.volume() {
        drop(setup);
        return Err(refuse(catalog, root, ctl, RefusedReason::VolumeChanged)?);
    }
    let mut lease = catalog.begin_scan(root).map_err(|e| match e {
        pg_catalog::Error::ScanBusy { root, holder } => {
            // Busy is the job's ordinary wait (it retries), so it is debug; the holder says whose walk it waits for.
            tracing::debug!(folder = %rules.display_location(&root), holder = %holder, "scan busy: another walk holds an overlapping folder");
            ScanError::Busy { root, holder }
        }
        e => ScanError::from(e),
    })?;
    drop(setup);
    // The lease is given back when it is dropped, however the walk ends (a complete walk gave it back already, in its
    // last transaction).
    let mut partial = Pairing::default();
    let walked = walk_leased(
        &mut lease,
        Start { path: full, at: RootAt::new(root.clone(), full), dir: root_dir, device: root_device, volume: root_volume },
        ctl,
        lister,
        holds,
        pacing,
        &mut partial,
    )
    .map_err(|error| {
        let pairing = Box::new(std::mem::take(&mut partial));
        if let Some(root) = removed(&error) {
            tracing::info!(class = "removed", root = %root, "scan ends: its folder was removed from the library while it was walked");
            ScanError::Removed { root, pairing }
        } else if let Some(root) = lost(&error) {
            tracing::info!(class = "lease_lost", root = %root, "scan ends: its lease expired while it was held up");
            ScanError::LeaseLost { root, pairing }
        } else if let Some(space) = out_of_space(&error) {
            tracing::info!(class = "out_of_space", ?space, error = %error, "scan ends: a disk is full");
            ScanError::OutOfSpace { space, pairing }
        } else {
            tracing::info!(class = "failed", error = %error, "scan failed");
            ScanError::Failed { error, pairing }
        }
    });
    // The walk's identity set is the walk's: it is emptied however the walk ended (a failure to empty it is left to the
    // next walk's start, which empties it too).
    let _ = lease.end_identities();
    if let Ok(stats) = &walked {
        pass.items(stats.files);
        pass.record("changed", stats.changed);
        pass.record("missing", stats.missing);
        pass.record("folders", stats.folders);
        pass.record("errors", stats.errors);
    }
    walked
}
