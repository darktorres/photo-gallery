//! The passes that a toggle or a zoom can end: each one ends after the batch in which its `still_wanted` turns false, and
//! what it did not reach stays owed (or pending, or due) for the next run. Each test has more files than one batch
//! (`N`), so a stop has work left to show.

#[path = "common/scanned_parts.rs"]
mod common;

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use common::{Result, opts, scanned};
use pg_catalog::Catalog;
use pg_jobs::control::Control;

/// More files than one batch of the import, the hashes and the borders can hold: a stop after the first batch leaves some.
/// A batch is `PASS_BATCH` files, and grows while the writer is not yet waiting for it, to twice that.
const N: usize = 2 * pg_catalog::PASS_BATCH + 1;

/// A run folder with `N` pictures of 64 × 64 (the border detector looks at those), scanned into a catalog beside them,
/// not imported: the catalog, the run's control, and the folder.
fn pictures(prefix: &str) -> Result<(Catalog, Control, PathBuf)> {
    // A pattern, not a flat colour: the picture is a real one for every pass.
    let pixels: Vec<u8> = (0..64 * 64 * 3)
        .map(|i| u8::try_from(i % 251))
        .collect::<std::result::Result<_, std::num::TryFromIntError>>()?;
    let png = pg_codec::fixtures::png_rgb(64, 64, &pixels)?;
    scanned(prefix, |images| {
        for i in 0..N {
            std::fs::write(images.join(format!("{i:04}.png")), &png)?;
        }
        Ok(())
    })
}

/// The files the import lists now, read a page at a time through the import cursor (the list the pass reads).
fn import_now(c: &Catalog) -> Result<Vec<pg_catalog::WorkItem>> {
    let roots = common::roots(c);
    let mut cursor = c.import_cursor(&roots)?;
    let mut items = Vec::new();
    while let Some(page) = cursor.take(pg_catalog::PAGE_ROWS)? {
        items.extend(page.items);
    }
    Ok(items)
}

/// The files whose borders are due now, read a page at a time through the borders cursor.
fn borders_due_now(c: &Catalog) -> Result<Vec<pg_catalog::WorkItem>> {
    let roots = common::roots(c);
    let mut cursor = c.borders_cursor(&roots)?;
    let mut items = Vec::new();
    while let Some(page) = cursor.take(pg_catalog::PAGE_ROWS)? {
        items.extend(page.items);
    }
    Ok(items)
}

#[test]
fn an_import_stops_after_its_batch_and_leaves_the_rest_pending() {
    let (mut c, ctl, _dir) = pictures("import").unwrap();
    let roots = common::roots(&c);
    let stats = pg_import::import_while(&mut c, &common::mounts(), &opts(), &roots, &|| false, &ctl).unwrap();
    assert!(stats.files > 0 && stats.files < N, "one batch was imported: {}", stats.files);
    let rest = import_now(&c).unwrap().len();
    assert_eq!(stats.files + rest, N, "the files not reached stay pending");
    assert!(
        pg_import::import_while(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl).unwrap().complete,
        "the next run is not stopped"
    );
    assert!(import_now(&c).unwrap().is_empty(), "the next run imports the rest");
}

#[test]
fn the_hashes_pass_stops_after_its_batch_and_keeps_the_rest_owed() {
    let (mut c, ctl, _dir) = pictures("hashes").unwrap();
    let roots = common::roots(&c);
    assert!(
        pg_import::import_while(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl).unwrap().complete,
        "the import is not stopped"
    );
    assert_eq!(c.owed_hashes().unwrap(), u64::try_from(N).unwrap(), "every picture owes its hashes");
    let stats = pg_import::hashes::hash(&mut c, &common::mounts(), &opts(), &roots, &|| false, &ctl).unwrap();
    assert!(!stats.complete, "a stopped pass is not complete");
    assert!(stats.stored > 0 && stats.stored < N, "one batch was hashed: {}", stats.stored);
    assert_eq!(c.owed_hashes().unwrap(), u64::try_from(N - stats.stored).unwrap(), "the files not reached stay owed");
    let done = pg_import::hashes::hash(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl).unwrap();
    assert!(done.complete);
    assert_eq!(c.owed_hashes().unwrap(), 0, "the next run hashes the rest");
}

#[test]
fn the_borders_pass_stops_after_its_batch_and_keeps_the_rest_due() {
    let (mut c, ctl, _dir) = pictures("borders").unwrap();
    let roots = common::roots(&c);
    assert!(
        pg_import::import_while(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl).unwrap().complete,
        "the import is not stopped"
    );
    assert_eq!(borders_due_now(&c).unwrap().len(), N, "every picture is due its borders");
    let stats = pg_borders::find_while(&mut c, &common::mounts(), &opts(), &roots, &|| false, &ctl).unwrap();
    assert!(!stats.complete, "a stopped pass is not complete");
    let rest = borders_due_now(&c).unwrap().len();
    assert!(rest > 0 && rest < N, "one batch was looked at; {rest} are still due");
    assert!(
        pg_borders::find_while(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl).unwrap().complete,
        "the next run is not stopped"
    );
    assert!(borders_due_now(&c).unwrap().is_empty(), "the next run looks at the rest");
}

/// The phase's `done` and `total` when the run's last batch has been stored, as `still_wanted` sees them.
fn seen(ctl: &Control, into: &Mutex<(u64, u64)>) -> bool {
    let now = ctl.snapshot();
    *into.lock().unwrap_or_else(PoisonError::into_inner) = (now.done, now.total);
    true
}

/// The results after the batch a stop came at are not stored, so the resumed pass does not carry them: it runs them again,
/// and they are counted once.
#[test]
fn a_resumed_pass_counts_the_results_it_did_not_store_once() {
    let (mut c, ctl, _dir) = pictures("carry").unwrap();
    let roots = common::roots(&c);
    let all = u64::try_from(N).unwrap();
    let last = Mutex::new((0, 0));
    let stopped = pg_import::import_while(&mut c, &common::mounts(), &opts(), &roots, &|| false, &ctl).unwrap();
    assert!(stopped.files < N);
    let rest = pg_import::import_while(&mut c, &common::mounts(), &opts(), &roots, &|| seen(&ctl, &last), &ctl);
    assert!(rest.unwrap().complete);
    assert_eq!(*last.lock().unwrap(), (all, all), "the import");
    let stopped = pg_borders::find_while(&mut c, &common::mounts(), &opts(), &roots, &|| false, &ctl).unwrap();
    assert!(!stopped.complete);
    let rest = pg_borders::find_while(&mut c, &common::mounts(), &opts(), &roots, &|| seen(&ctl, &last), &ctl);
    assert!(rest.unwrap().complete);
    assert_eq!(*last.lock().unwrap(), (all, all), "the borders");
}

/// A stop that comes while the borders pass is in its first batch's flush: the pass's last batch is written on the stop as
/// on the list's end (the flush runs on every end the writer has not stopped on), so each file the pass ran is stored and
/// each file it did not run is still due. Nothing is left stored-but-due or due-but-stored.
#[test]
fn a_stop_during_the_borders_pass_writes_the_files_it_ran() {
    let (mut c, ctl, _dir) = pictures("borders-stop-flush").unwrap();
    let roots = common::roots(&c);
    assert!(
        pg_import::import_while(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl).unwrap().complete,
        "the import is not stopped"
    );
    let stop_in_first_flush = || {
        ctl.request_stop();
        true
    };
    let stats = pg_borders::find_while(&mut c, &common::mounts(), &opts(), &roots, &stop_in_first_flush, &ctl).unwrap();
    let rest = borders_due_now(&c).unwrap().len();
    assert!(stats.stored >= pg_catalog::PASS_BATCH, "the first batch was written: {}", stats.stored);
    assert_eq!(stats.stored + rest, N, "each file the pass ran is stored, and each it did not run is still due");
}
