//! The borders pass on real files: a file that can't be read stays due for the next pass, so it is looked at again once
//! it can be read. Another program holds the file (pg_platform::testing::held): on Windows it is open without sharing, on Unix it
//! has no read permission, and the hold lets go before the next pass. A file that doesn't decode is recorded in the
//! failure ledger, and leaves it once its borders are found, in the transaction that stores the borders: a batch that
//! can't be written stores neither.

mod common;

use std::path::{Path, PathBuf};
use std::sync::PoisonError;

use common::{Result, opts, scanned};
use pg_catalog::Catalog;
use pg_catalog::fixture::state;
use pg_jobs::control::Control;
use pg_model::notice::FilePass;
use pg_platform::testing::held::{Access, hold};

use pg_testkit::ONE_PASS;

/// The bytes of a 96 × 80 gradient PNG: the pictures these tests scan.
fn gradient_png() -> pg_codec::Result<Vec<u8>> {
    pg_codec::fixtures::encode(96, 80, &pg_testkit::gradient_rgb(96, 80), pg_codec::fixtures::Encoding::Png)
}

/// A run folder with `images/a.png` (96x80, a gradient), scanned and imported into a catalog beside it: the image's path,
/// its bytes, and the catalog.
fn imported(prefix: &str) -> Result<(PathBuf, Vec<u8>, Catalog)> {
    let png = gradient_png()?;
    let (mut c, ctl, dir) = scanned(prefix, |images| Ok(std::fs::write(images.join("a.png"), &png)?))?;
    let roots = common::roots(&c);
    if !pg_import::import(&mut c, &common::mounts(), &opts(), &roots, &ctl)?.complete {
        return Err("the import was stopped".into());
    }
    Ok((dir.join("images").join("a.png"), png, c))
}

/// `a` rewritten in place with `bytes`, keeping its time: at the same size, the catalog has the file as it was.
fn rewrite(a: &Path, bytes: &[u8]) -> Result<()> {
    let mtime = std::fs::metadata(a)?.modified()?;
    std::fs::write(a, bytes)?;
    std::fs::File::options().write(true).open(a)?.set_modified(mtime)?;
    Ok(())
}

/// `a` damaged in place after the import, at the same size and time (as a disk error would leave it): the detector
/// can't decode it.
fn damage(a: &Path, len: usize) -> Result<()> {
    rewrite(a, &vec![0; len])
}

#[test]
fn an_unreadable_file_stays_due_for_the_next_pass() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = pg_testkit::run_folder("scratch_library", "borders").unwrap();
    let images = dir.join("images");
    std::fs::create_dir_all(&images).unwrap();
    // A channel wraps past 255.
    for name in ["a.png", "b.png"] {
        std::fs::write(images.join(name), gradient_png().unwrap()).unwrap();
    }
    let catalog_path = dir.join("catalog.sqlite");
    let mut c = Catalog::prepare(&catalog_path, pg_library::versions(), pg_platform::native::PATH_RULES).unwrap();
    let ctl = Control::new();
    let root = common::location(&images).unwrap();
    assert!(c.add_root(&root).unwrap(), "the images folder is added to a new catalog");
    assert!(pg_scan::scan(&mut c, &root, &common::mounts(), &ctl).unwrap().complete, "the scan completes");
    let opts = opts();
    let roots = common::roots(&c);
    let imported = pg_import::import(&mut c, &common::mounts(), &opts, &roots, &ctl).unwrap();
    assert!(imported.complete, "the import completes");
    assert_eq!((state::borders_due(&c, "a.png").unwrap(), state::borders_due(&c, "b.png").unwrap()), (1, 1));

    // a.png is held: the pass can't read it. Where the permissions don't stop this process (root), there is nothing to
    // test.
    let Some(lock) = hold(&images.join("a.png"), Access::Read).unwrap() else {
        pg_platform::testing::skip("the permissions don't stop this process from reading (root)");
        return;
    };
    let stats = pg_borders::find(&mut c, &common::mounts(), &opts, &roots, &ctl).unwrap();
    // Both looked at; the unreadable one stored nothing and is counted in `failed`, but records no failure of the file's.
    assert_eq!((stats.files, stats.failed, stats.unreadable, stats.stored), (2, 1, 1, 1));
    assert!(c.recorded_failures(FilePass::Borders).unwrap().is_empty());
    assert_eq!(state::borders_due(&c, "a.png").unwrap(), 1, "an unreadable file must stay due");
    assert_eq!(state::borders_due(&c, "b.png").unwrap(), 0, "the readable one is done");

    // Readable again. A file marked unreadable in a run is skipped by the list until the run ends (D11: a run is one app
    // start, and `Catalog::prepare` advances it), so the next pass that looks at it is the next run's: the catalog is
    // prepared again, as an app start does, before the pass.
    drop(lock);
    drop(c);
    let mut c = Catalog::prepare(&catalog_path, pg_library::versions(), pg_platform::native::PATH_RULES).unwrap();
    let stats = pg_borders::find(&mut c, &common::mounts(), &opts, &roots, &ctl).unwrap();
    assert_eq!((stats.files, stats.failed, stats.stored), (1, 0, 1));
    assert_eq!(state::borders_due(&c, "a.png").unwrap(), 0);

    drop(c);
    std::fs::remove_dir_all(Path::new(&images)).expect("the test's images are removed");
}

/// The borders pass in the run's log (section 3.6 of the import tracing plan): `borders.find` is covered by its steps (the
/// setup, the pipeline's, the finish), its flows balance (every file fed is found, none, undecodable, unreadable, changed
/// or stopped), and it says what it ran with (`borders.config`) and what it did (`borders.finished`).
#[test]
fn the_borders_pass_is_covered_by_its_steps_and_its_flows_balance() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (_a, _png, mut c) = imported("borders-coverage").unwrap();
    let roots = common::roots(&c);
    let (found, records) =
        pg_testkit::capture_records(|| pg_borders::find(&mut c, &common::mounts(), &opts(), &roots, &Control::new()));
    let stats = found.unwrap();
    assert_eq!((stats.files, stats.stored, stats.complete), (1, 1, true));
    pg_testkit::assert_coverage(&records, "borders.find", 0.8);
    let text: Vec<String> = records.iter().map(ToString::to_string).collect();
    assert!(!text.iter().any(|r| r.contains("flow imbalance")), "the pass's flows balance");
    assert!(text.iter().any(|r| r.contains("borders.flow.fed")), "the fed flow is tallied");
    assert!(text.iter().any(|r| r.contains("borders.config")), "the pass says what it runs with");
    assert!(text.iter().any(|r| r.contains("borders.finished")), "the pass says what it did");
}

/// A file that doesn't decode is stored as having none, so the pass doesn't look at it again until it changes, and the
/// ledger has it; once its borders are found (here, looked for again as an analysis made again asks) it leaves it.
#[test]
fn a_file_that_doesnt_decode_is_recorded_until_its_borders_are_found() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = pg_testkit::run_folder("scratch_library", "borders-ledger").unwrap();
    let images = dir.join("images");
    std::fs::create_dir_all(&images).unwrap();
    let a = images.join("a.png");
    std::fs::write(&a, gradient_png().unwrap()).unwrap();
    let good = std::fs::read(&a).unwrap();
    let catalog_path = dir.join("catalog.sqlite");
    let mut c = Catalog::prepare(&catalog_path, pg_library::versions(), pg_platform::native::PATH_RULES).unwrap();
    let ctl = Control::new();
    let root = common::location(&images).unwrap();
    assert!(c.add_root(&root).unwrap(), "the images folder is added to a new catalog");
    assert!(pg_scan::scan(&mut c, &root, &common::mounts(), &ctl).unwrap().complete, "the scan completes");
    let opts = opts();
    let roots = common::roots(&c);
    let imported = pg_import::import(&mut c, &common::mounts(), &opts, &roots, &ctl).unwrap();
    assert!(imported.complete, "the import completes");
    // Damaged in place after the import, at the same size and time: the catalog has the file as it was.
    damage(&a, good.len()).unwrap();
    let stats = pg_borders::find(&mut c, &common::mounts(), &opts, &roots, &ctl).unwrap();
    assert_eq!((stats.files, stats.failed, stats.unreadable, stats.stored), (1, 1, 0, 1));
    let [failed] = &c.failed_files(FilePass::Borders, 10).unwrap()[..] else { panic!("one failure") };
    assert_eq!((failed.file_id, failed.retry), (state::file_id(&c, "a.png").unwrap(), false));
    assert_eq!(state::borders_due(&c, "a.png").unwrap(), 0, "not looked at again");
    // Mended, and due again: found, and gone from the ledger.
    rewrite(&a, &good).unwrap();
    state::make_borders_due(&c, "a.png").unwrap();
    let stats = pg_borders::find(&mut c, &common::mounts(), &opts, &roots, &ctl).unwrap();
    assert_eq!((stats.files, stats.failed), (1, 0));
    assert!(c.recorded_failures(FilePass::Borders).unwrap().is_empty());
    drop(c);
    pg_testkit::remove_app_folder(&dir).unwrap();
}

/// A detector that panics on a file records the file, as one that doesn't decode does: it isn't looked at again until
/// it changes, and the pass goes on.
#[test]
fn a_detector_panic_records_the_file() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (_a, _good, mut c) = imported("borders-panic").unwrap();
    let roots = common::roots(&c);
    let id = state::file_id(&c, "a.png").unwrap();
    pg_borders::fault::panic_on(Some(id));
    let stats = pg_borders::find(&mut c, &common::mounts(), &opts(), &roots, &Control::new());
    pg_borders::fault::panic_on(None);
    let stats = stats.unwrap();
    assert_eq!((stats.files, stats.failed, stats.unreadable, stats.stored), (1, 1, 0, 1));
    let [failed] = &c.failed_files(FilePass::Borders, 10).unwrap()[..] else { panic!("one failure") };
    assert_eq!((failed.file_id, failed.retry), (id, false));
    assert!(failed.error.contains("a fault"), "{}", failed.error);
    assert_eq!(state::borders_due(&c, "a.png").unwrap(), 0, "not looked at again");
}

/// A file that fails again keeps its row as it was (its serial, so it is not news again): the failure path never
/// clears its own row.
#[test]
fn a_file_that_fails_again_keeps_its_row() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (a, good, mut c) = imported("borders-again").unwrap();
    let roots = common::roots(&c);
    damage(&a, good.len()).unwrap();
    assert_eq!(pg_borders::find(&mut c, &common::mounts(), &opts(), &roots, &Control::new()).unwrap().failed, 1);
    let entries = c.ledger_entries(false).unwrap();
    assert_eq!(entries.len(), 1, "the borders' entry");
    state::make_borders_due(&c, "a.png").unwrap();
    let stats = pg_borders::find(&mut c, &common::mounts(), &opts(), &roots, &Control::new()).unwrap();
    assert_eq!((stats.files, stats.failed), (1, 1));
    assert_eq!(c.recorded_failures(FilePass::Borders).unwrap().len(), 1);
    assert_eq!(c.ledger_entries(false).unwrap(), entries, "the row and its serial are as they were");
}

/// A batch that can't be written (here, its ledger write fails) stores nothing, neither the borders nor the ledger's
/// rows: its files stay due, and the pass fails.
#[test]
fn a_batch_that_cant_be_written_stores_nothing_and_leaves_its_files_due() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (a, good, mut c) = imported("borders-locked").unwrap();
    let roots = common::roots(&c);
    damage(&a, good.len()).unwrap();
    let failing = pg_catalog::fixture::LedgerWritesFail::on(&c).unwrap();
    let found = pg_borders::find(&mut c, &common::mounts(), &opts(), &roots, &Control::new());
    drop(failing);
    assert!(found.is_err(), "the batch couldn't be written");
    assert_eq!(state::borders_due(&c, "a.png").unwrap(), 1, "the file stays due");
    assert!(c.recorded_failures(FilePass::Borders).unwrap().is_empty(), "nor is its failure recorded");
}

/// The ledger's changes the pass makes are announced (`Control::ledger_changed`): a recorded failure, and a row that
/// goes when its borders are found.
#[test]
fn the_ledgers_changes_are_announced() {
    use std::sync::{Arc, Mutex};

    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (a, good, mut c) = imported("borders-announced").unwrap();
    let roots = common::roots(&c);
    let ctl = Control::new();
    let announced = Arc::new(Mutex::new(Vec::<()>::new()));
    let counted = announced.clone();
    ctl.on_ledger_change(move || {
        counted.lock().unwrap().push(());
    })
    .unwrap();
    damage(&a, good.len()).unwrap();
    assert_eq!(pg_borders::find(&mut c, &common::mounts(), &opts(), &roots, &ctl).unwrap().failed, 1);
    assert_eq!(announced.lock().unwrap().len(), 1);
    rewrite(&a, &good).unwrap();
    state::make_borders_due(&c, "a.png").unwrap();
    assert_eq!(pg_borders::find(&mut c, &common::mounts(), &opts(), &roots, &ctl).unwrap().stored, 1);
    assert_eq!(announced.lock().unwrap().len(), 2);
    assert!(c.recorded_failures(FilePass::Borders).unwrap().is_empty());
}

/// The pass's page probe (plan 4.2) clears the row of a file the ledger holds when its borders are found, and writes
/// nothing for a file it does not hold: a found file with no row announces no ledger change.
#[test]
fn a_found_file_the_ledger_does_not_hold_is_not_written() {
    use std::sync::{Arc, Mutex};

    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (a, good, mut c) = imported("borders-unheld").unwrap();
    let roots = common::roots(&c);
    let ctl = Control::new();
    let announced = Arc::new(Mutex::new(Vec::<()>::new()));
    let counted = announced.clone();
    ctl.on_ledger_change(move || {
        counted.lock().unwrap().push(());
    })
    .unwrap();
    // Due from the import and not in the ledger: found, and the ledger is not written.
    assert_eq!(pg_borders::find(&mut c, &common::mounts(), &opts(), &roots, &ctl).unwrap().stored, 1);
    assert_eq!(state::borders_due(&c, "a.png").unwrap(), 0);
    assert_eq!(announced.lock().unwrap().len(), 0, "no ledger change for a file it does not hold");
    // Held: it fails and is recorded, then it is mended and due again, found, and its row goes.
    damage(&a, good.len()).unwrap();
    state::make_borders_due(&c, "a.png").unwrap();
    assert_eq!(pg_borders::find(&mut c, &common::mounts(), &opts(), &roots, &ctl).unwrap().failed, 1);
    assert_eq!(announced.lock().unwrap().len(), 1);
    rewrite(&a, &good).unwrap();
    state::make_borders_due(&c, "a.png").unwrap();
    assert_eq!(pg_borders::find(&mut c, &common::mounts(), &opts(), &roots, &ctl).unwrap().stored, 1);
    assert_eq!(announced.lock().unwrap().len(), 2);
    assert!(c.recorded_failures(FilePass::Borders).unwrap().is_empty());
}
