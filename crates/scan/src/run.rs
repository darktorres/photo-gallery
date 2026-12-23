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
use pg_span::{Class, Counts, set_field};

use crate::error::{Error, ScanError, lost, out_of_space, removed};
#[cfg(feature = "bench")]
use crate::holds::Unknown;
use crate::holds::{Holds, OnDisk};
use crate::listing::{Listing, open_folder};
use crate::pace::{BATCH, Pacing, RENEW_EVERY, Start, WALK_CACHE};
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
    // The walk's page cache, held to its end and given back then ([`WALK_CACHE`]).
    let mut walk_cache = catalog.cache_at_least(WALK_CACHE).map_err(ScanError::from)?;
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
    set_field(&pass, "scan_id", scan_id.get());
    // A first import (a catalog with no files, or a library folder's first walk continued after a stop or a crash) sets
    // the indexes its batches would keep in order aside for the walk, and makes them again when it ends (`pg_catalog`'s
    // `deferred`); a continued one first takes over those its cut-short walk left owed, so they stay set aside. Then the
    // indexes another walk left owed, its lease gone (a crash, once its lease has expired, or a stop before its builds),
    // are made: the walk's own stop ends that build too. A walk that can't do either writes nothing.
    let stop = || ctl.stop_requested();
    let set_aside = lease.set_aside_indexes().map_err(ScanError::from)?;
    let orphaned = lease.build_orphaned(&stop).map_err(ScanError::from)?;
    if !orphaned.is_empty() {
        tracing::info!(indexes = ?orphaned, "scan: made the indexes that an ended walk left owed");
    }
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
    // The indexes set aside are made again however the walk ended (complete or failed), unless it was stopped (the app
    // closing, a preemption: R6). A stop stops the builds, the running one too, and leaves them owed: the walk that
    // continues the import takes them over and keeps them aside, and when none will (a complete walk, another folder's
    // walk next), the next walk to begin or `Catalog::prepare` at the next start makes them. A build of 100M rows outlasts
    // the app's close, which would cut it off and lose it all the same. A build that fails fails a walk that didn't, and
    // is said after one that did; `Catalog::prepare` makes what is left at the next start.
    let walked = if set_aside.is_empty() {
        walked
    } else {
        match (walked, lease.build_set_aside(scan_id, &stop)) {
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
        set_field(&pass, "changed", stats.changed);
        set_field(&pass, "missing", stats.missing);
        set_field(&pass, "folders", stats.folders);
        set_field(&pass, "errors", stats.errors);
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

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use pg_catalog::fixture::{open_raw, state};
    use pg_catalog::{Role, Versions};
    use pg_platform::native::PATH_RULES;

    use super::*;
    use crate::fake::{self, TreeEntry, TreeListing};

    /// The volume of the fake tree's root and files.
    const VOLUME: u64 = 1;

    fn entry(name: &str, folder: bool, file_id: u64) -> TreeEntry {
        let size = u64::from(!folder);
        TreeEntry {
            name: units_of(name.as_bytes()),
            folder,
            reparse: false,
            file_id,
            size,
            mtime: 1,
            device: None,
            created: None,
        }
    }

    fn file(name: &str, file_id: u64) -> TreeEntry {
        entry(name, false, file_id)
    }

    fn folder(name: &str, file_id: u64) -> TreeEntry {
        entry(name, true, file_id)
    }

    fn fake_root() -> RulePath {
        PATH_RULES.parse(&fake::path_of(PATH_RULES, "")).unwrap()
    }

    fn root_at() -> Location {
        Location::new(VOLUME, fake_root().parts)
    }

    /// A new catalog file in a run folder of its own, prepared, with the fake root a library folder.
    fn on_disk(name: &str) -> PathBuf {
        let dir = pg_testkit::run_folder("scratch_scan", name).unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, Versions::current(), PATH_RULES).unwrap();
        assert!(c.add_root(&root_at()).unwrap());
        path
    }

    fn open(path: &Path) -> Catalog {
        Catalog::open(path, PATH_RULES, Role::Keeper).unwrap()
    }

    /// [`walk_paced`] of the fake root over `lister`, the tree answering for the disk.
    fn walk_fake(c: &mut Catalog, ctl: &Control, lister: &mut TreeListing, pacing: Pacing) -> ScanStats {
        let root = fake_root();
        let mut holds = lister.holds();
        walk_paced(c, &root_at(), &root, ctl, lister, &mut holds, pacing).unwrap()
    }

    /// The catalog's rows of the fake volume's files and links, by identity and place, with their change numbers counted
    /// from `since` (two catalogs number from where each stood when the walk began).
    fn rows(path: &Path, since: i64) -> Vec<String> {
        let raw = open_raw(path, PATH_RULES).unwrap();
        let mut out: Vec<String> = raw
            .prepare(
                "SELECT f.file_ref, f.kind, f.size, f.mtime, f.missing, f.pending, f.unpaired, f.seq - ?1,
                        f.changed - ?1, f.content_gen
                 FROM files f JOIN volumes v ON v.id = f.volume WHERE v.serial = ?2 ORDER BY f.file_ref",
            )
            .unwrap()
            .query_map((since, VOLUME.cast_signed()), |r| {
                let values: Vec<i64> = (0..10).map(|i| r.get(i)).collect::<Result<_, _>>()?;
                Ok(format!("file {values:?}"))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let links: Vec<String> = raw
            .prepare(
                "SELECT f.file_ref, d.path, l.name, l.size, l.mtime, l.missing, l.changed - ?1
                 FROM links l JOIN files f ON f.id = l.file_id JOIN volumes v ON v.id = f.volume
                 JOIN folders d ON d.id = l.folder_id
                 WHERE v.serial = ?2 ORDER BY f.file_ref, d.path, l.name",
            )
            .unwrap()
            .query_map((since, VOLUME.cast_signed()), |r| {
                let (file_ref, path, name): (i64, Vec<u8>, Vec<u8>) = (r.get(0)?, r.get(1)?, r.get(2)?);
                let values: Vec<i64> = (3..7).map(|i| r.get(i)).collect::<Result<_, _>>()?;
                Ok(format!("link {file_ref} {path:?} {name:?} {values:?}"))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        out.extend(links);
        out
    }

    fn seq(path: &Path) -> i64 {
        let raw = open_raw(path, PATH_RULES).unwrap();
        raw.query_row("SELECT value FROM meta WHERE key = 'seq'", [], |r| r.get(0)).unwrap()
    }

    /// A first import's relist reads no row per entry (R2), and writes the rows a walk that probes each entry writes. The
    /// tree's streamed folder (`big`, over the lowered inline bound) holds a hard link's two names on either side of a
    /// batch commit (the relist writes its batch every 1,024 entries), and another name of a file the walk recorded in an
    /// earlier folder, which the app rewrites as `big` is listed (a write-back mid-walk). The reference walk begins on a
    /// catalog that holds one file of another volume (no link, so the folder still settles): not empty, so it probes.
    #[test]
    fn a_first_import_skips_the_relists_probes_and_writes_the_rows_a_probing_walk_writes() {
        let mut big: Vec<TreeEntry> = vec![file("h1.jpg", 9)];
        big.extend((0..1_100).map(|i| file(&format!("b{i:04}.jpg"), 100 + i)));
        big.push(file("h2.jpg", 9));
        big.push(file("q.jpg", 7));
        let tree = vec![("", vec![folder("big", 20), folder("a", 21)]), ("a", vec![file("p.jpg", 7)]), ("big", big)];
        let pacing = Pacing {
            batch: 1,
            renew_every: RENEW_EVERY,
            workers: 0,
            frames_ram: FRAMES_RAM,
            inline_entries: 100,
            ahead_entries: AHEAD_ENTRIES,
        };
        let walked = |name: &str, probes: bool| {
            let path = on_disk(name);
            if probes {
                open_raw(&path, PATH_RULES)
                    .unwrap()
                    .execute_batch(
                        "INSERT INTO volumes(serial) VALUES (424242);
                         INSERT INTO files(volume, file_ref, kind, size, mtime, pending, seq, changed, content_gen)
                         VALUES ((SELECT id FROM volumes WHERE serial = 424242), 1, 1, 1, 1, 1, 0, 0, 1);",
                    )
                    .unwrap();
            }
            let since = seq(&path);
            let hook_path = path.clone();
            let mut lister = TreeListing::under(PATH_RULES, VOLUME, &tree).on_listing("big", move || {
                let other = open(&hook_path);
                let p = state::file_id(&other, "p.jpg").unwrap();
                state::change_mtime(&other, p, 999).unwrap();
            });
            let mut c = open(&path);
            let stats = walk_fake(&mut c, &Control::new(), &mut lister, pacing);
            assert!(stats.complete);
            drop(c);
            ((stats.files, stats.changed), rows(&path, since))
        };
        let (skipped, skipped_rows) = walked("first-import-no-probes", false);
        let (probed, probed_rows) = walked("first-import-probes", true);
        assert_eq!(skipped, probed);
        assert_eq!(skipped_rows, probed_rows);
        assert!(skipped_rows.iter().any(|r| r.starts_with("link 7 ") && r.contains("999")), "the write-back is kept");
        assert_eq!(skipped_rows.iter().filter(|r| r.starts_with("link 9 ")).count(), 2, "both names of the hard link");
    }

    /// A first import stopped as the app closes leaves the indexes it set aside owed (R6: its builds stop with it), the
    /// next start leaves them to the walk that continues the import (its folder's scan is asked for), and that walk keeps
    /// them aside while it walks and makes them at its end.
    #[test]
    fn a_stopped_first_import_leaves_its_indexes_to_the_walk_that_continues_it() {
        let path = on_disk("first-import-stopped-continued");
        open(&path).request_scan(&root_at()).unwrap();
        let tree = vec![
            ("", vec![folder("a", 20), folder("b", 21), folder("c", 22)]),
            ("a", vec![file("a.jpg", 1)]),
            ("b", vec![file("b.jpg", 2)]),
            ("c", vec![file("c.jpg", 3)]),
        ];
        let mut c = open(&path);
        let ctl = Arc::new(Control::new());
        let stopping = ctl.clone();
        let mut lister = TreeListing::under(PATH_RULES, VOLUME, &tree).on_listing("b", move || stopping.request_stop());
        let stopped = walk_fake(&mut c, &ctl, &mut lister, pacing_of(BATCH, RENEW_EVERY));
        assert!(!stopped.complete);
        assert!(c.walks_ready().is_err(), "owed: the stop stopped the builds");
        assert_eq!(c.indexes_built(), 0);
        drop(c);

        let prepared = Catalog::prepare(&path, Versions::current(), PATH_RULES).unwrap();
        assert!(prepared.walks_ready().is_err(), "the start leaves them to the walk that continues the import");
        drop(prepared);

        let gated = Arc::new(std::sync::Mutex::new(None));
        let (gated_in, path_in) = (gated.clone(), path.clone());
        let mut lister = TreeListing::under(PATH_RULES, VOLUME, &tree)
            .on_listing("b", move || *gated_in.lock().unwrap() = Some(open(&path_in).walks_ready().is_err()));
        let mut c = open(&path);
        let complete = walk_fake(&mut c, &Control::new(), &mut lister, pacing_of(BATCH, RENEW_EVERY));
        assert!(complete.complete);
        assert_eq!(*gated.lock().unwrap(), Some(true), "still set aside while the import continued");
        assert!(c.walks_ready().is_ok(), "made at the import's end");
        assert!(c.indexes_built() > 0);
        let raw = open_raw(&path, PATH_RULES).unwrap();
        let owed: i64 = raw.query_row("SELECT count(*) FROM deferred_ddl", [], |r| r.get(0)).unwrap();
        assert_eq!(owed, 0);
    }
}
