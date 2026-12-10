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
use pg_span::{Class, Counts};

use crate::error::{Error, ScanError, lost, out_of_space, removed};
#[cfg(feature = "bench")]
use crate::holds::Unknown;
use crate::holds::{Holds, OnDisk};
use crate::listing::{Listing, open_folder};
use crate::pace::{BATCH, Pacing, RENEW_EVERY, Start, WALK_CACHE_KIB};
use crate::place::RootAt;
use crate::pool::AHEAD_ENTRIES;
use crate::refusal;
use crate::stats::ScanStats;
use crate::walk::{FRAMES_RAM, INLINE_ENTRIES, WORKERS, walk_leased};

/// The checks a folder must pass before its walk ([`check_folder`]: its file system and its drive, read from the disk), a
/// step of the pass that runs the scan (its tally scope: the lane's `pass.scan`).
const CHECK: Class = Class::step("scan.check");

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
    // The checks read the drive (the file system's name, the drive's kind): a step of the pass that calls the scan.
    let checked = {
        let _check = pg_span::tally_timer(CHECK);
        check_folder(catalog.rules(), &full)
    };
    if let Err(reason) = checked {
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

/// [`scan_with`] writing a batch once it holds `batch_size` entries, in place of the walk's own `BATCH`: a probe's knob.
#[cfg(feature = "bench")]
pub fn scan_with_batch<L: Listing>(
    catalog: &mut Catalog,
    root: &Location,
    full: &RulePath,
    ctl: &Control,
    lister: &mut L,
    batch_size: usize,
) -> Result<ScanStats, ScanError> {
    walk_paced(catalog, root, full, ctl, lister, &mut Unknown, pacing_of(batch_size, RENEW_EVERY))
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
/// one). The workers, the frames and the look-ahead are the walk's own.
pub(crate) fn pacing_of(batch_size: usize, renew_every: Duration) -> Pacing {
    Pacing {
        batch: batch_size,
        renew_every,
        workers: WORKERS,
        frames_ram: FRAMES_RAM,
        inline_entries: INLINE_ENTRIES,
        ahead_entries: AHEAD_ENTRIES,
    }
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
    // The walk of one root: its setup, its walk and its post-walk work (pairing, missing marks), and its teardown are its
    // children. The transaction time they cause is rolled up into it at each child's close (`catalog.tx.*`, `rollup`). The
    // pass is the caller's (`pass.scan`, one per lane round); this span is one root's walk in it, named by its scan.
    let rules = catalog.rules();
    let pass = pg_span::pg_span!(
        tracing::Level::INFO,
        "scan.root",
        tally_scope = true,
        folder = %rules.display(full),
        scan_id = tracing::field::Empty,
        changed = tracing::field::Empty,
        missing = tracing::field::Empty,
        folders = tracing::field::Empty,
        errors = tracing::field::Empty
    );
    let _pass = pass.enter();
    // The setup: the root opened and its volume read, the lease taken (its temporary sets cleared, each a named statement),
    // and the walk's identity set emptied.
    let setup = pg_span::pg_span!(tracing::Level::INFO, "scan.setup", folder = %rules.display(full)).entered();
    // The walk's page cache, held to its end and given back then ([`WALK_CACHE_KIB`]).
    let mut walk_cache = catalog.cache_at_least(WALK_CACHE_KIB).map_err(ScanError::from)?;
    let catalog: &mut Catalog = &mut walk_cache;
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
    let scan_id = lease.id();
    pass.record("scan_id", scan_id.get());
    // The indexes a crashed walk set aside are made first, once its lease has expired (the app may have started again
    // within it, when `prepare` left them to that walk). Then a first import (a catalog with no files) sets the indexes
    // its batches would keep in order aside for the walk, and makes them again when it ends (`pg_catalog`'s `deferred`).
    // A walk that can't do either writes nothing.
    lease.build_orphaned().map_err(ScanError::from)?;
    let set_aside = lease.set_aside_indexes().map_err(ScanError::from)?;
    drop(setup);
    // The lease is given back when it is dropped, however the walk ends (a complete walk gave it back already, in its
    // last transaction).
    let mut partial = Pairing::default();
    let walked = walk_leased(
        &mut lease,
        Start {
            path: full,
            at: RootAt::new(root.clone(), full),
            dir: root_dir,
            device: root_device,
            volume: root_volume,
        },
        ctl,
        lister,
        holds,
        pacing,
        &mut partial,
    )
    .map_err(|error| classify(error, Box::new(std::mem::take(&mut partial))));
    // The indexes set aside are made again however the walk ended (complete, stopped or failed), so a preemption never
    // leaves them owed: the Import pass after it reads them. A build that fails fails a walk that didn't, and is said
    // after one that did; `Catalog::prepare` makes what is left at the next start.
    let walked = if set_aside.is_empty() {
        walked
    } else {
        match (walked, lease.build_set_aside(scan_id)) {
            (walked, Ok(_)) => walked,
            (Ok(mut stats), Err(e)) => Err(classify(Error::Catalog(e), Box::new(std::mem::take(&mut stats.pairing)))),
            (Err(walk_error), Err(e)) => {
                tracing::warn!(error = %e, "the indexes the walk set aside were not made again; the next start makes them");
                Err(walk_error)
            }
        }
    };
    // The teardown: a complete walk's scan stamped finished, and the lease given back (with the walk's seen set), each a
    // named statement.
    let teardown = pg_span::pg_span!(tracing::Level::INFO, "scan.teardown", scan_id = scan_id.get()).entered();
    // A complete walk's scan is finished, with the walks of its folder cut short before it.
    let walked = match walked {
        Ok(mut stats) if stats.complete => match lease.finish_scan(scan_id) {
            Ok(()) => Ok(stats),
            Err(e) => Err(classify(Error::from(e), Box::new(std::mem::take(&mut stats.pairing)))),
        },
        other => other,
    };
    drop(lease);
    drop(teardown);
    if let Ok(stats) = &walked {
        pass.items(stats.files);
        pass.record("changed", stats.changed);
        pass.record("missing", stats.missing);
        pass.record("folders", stats.folders);
        pass.record("errors", stats.errors);
    }
    walked
}

/// The [`ScanError`] a walk that failed with `error` ends as, carrying what its pairing's committed batches did
/// (`pairing`), said at info with its class: its folder removed from the library, its lease lost, a disk full, or another
/// failure.
fn classify(error: Error, pairing: Box<Pairing>) -> ScanError {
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
}
