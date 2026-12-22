//! The Hashes pass on real files: an import stores no hashes and owes them (`hashes_owed`), and makes no pairs; the pass
//! then makes the hashes, and the pairing finds the pairs.

#[path = "common/scanned_parts.rs"]
mod common;

use std::path::PathBuf;

use common::{Result, opts, scanned};
use pg_catalog::Catalog;
use pg_catalog::fixture::state;
use pg_jobs::control::Control;
use pg_model::notice::FilePass;

/// A run folder with `images/a.png` and `images/b.png` (the same textured picture) and `images/c.png` (another one),
/// scanned into a catalog beside them, not imported: the catalog, the run's control, and the folder.
fn pictures(prefix: &str) -> Result<(Catalog, Control, PathBuf)> {
    let png = pg_codec::fixtures::Encoding::Png;
    let same = pg_codec::fixtures::encode(96, 80, &pg_testkit::textured_rgb(96, 80), png)?;
    let other = pg_codec::fixtures::encode(96, 80, &pg_testkit::other_rgb(96, 80), png)?;
    scanned(prefix, |images| {
        std::fs::write(images.join("a.png"), &same)?;
        std::fs::write(images.join("b.png"), &same)?;
        Ok(std::fs::write(images.join("c.png"), &other)?)
    })
}

/// An import makes no hashes: every picture owes its hashes after it, no pairs follow, and the Hashes pass then makes them
/// and the pairing finds the pairs (the same picture twice).
#[test]
fn the_hashes_pass_makes_the_owed_hashes_and_the_pairs_follow() {
    let (mut c, ctl, _dir) = pictures("owed").unwrap();
    let roots = common::roots(&c);
    let imported = pg_import::import(&mut c, &common::mounts(), &opts(), &roots, &ctl).unwrap();
    assert!(imported.complete, "the import completes");
    assert_eq!(c.owed_hashes().unwrap(), 3, "every picture owes its hashes after the import");
    assert!(state::stored_hashes(&c).unwrap().iter().all(|(_, file, pixel)| file.is_none() && pixel.is_none()));
    assert!(state::pairs(&c).unwrap().is_empty(), "no hashes, no pairs");

    let stats = pg_import::hashes::hash(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl).unwrap();
    assert_eq!(stats.stored, 3);
    assert_eq!(stats.failed, 0);
    assert_eq!(c.owed_hashes().unwrap(), 0, "the pass cleared what it owed");
    let paired = pg_import::pairs::pair(&mut c, &opts(), &ctl).unwrap();
    assert!(paired.complete, "the pairing completes");
    assert!(!state::pairs(&c).unwrap().is_empty(), "the same picture twice is a pair");
}

/// A file the hashes can't be read from stays owed, and is said (`unreadable`), not recorded in the failures; a file that
/// is read but isn't a picture becomes an import failure at once, and its owed row goes with it.
#[test]
fn an_unreadable_file_stays_owed_and_an_undecodable_one_fails_at_once() {
    let (mut c, ctl, dir) = pictures("failures").unwrap();
    let roots = common::roots(&c);
    // The import's counts are not checked here beyond its completion: the assertions below check what it left owed.
    let imported = pg_import::import_while(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl).unwrap();
    assert!(imported.complete, "the import completes before the files are changed");
    // a.png is gone from the disk (the catalog does not know yet): it can't be read, so it stays owed.
    std::fs::remove_file(dir.join("images").join("a.png")).unwrap();
    // b.png is read, but it is no picture: its hashes fail, and it is an import failure at once.
    std::fs::write(dir.join("images").join("b.png"), b"not a picture").unwrap();
    let stats = pg_import::hashes::hash(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl).unwrap();
    // `failed` counts the unreadable file too (`Stats`: `unreadable` is the part of `failed` that couldn't be read).
    assert_eq!((stats.stored, stats.unreadable, stats.failed), (1, 1, 2));
    assert_eq!(c.owed_hashes().unwrap(), 1, "only the unreadable file is owed");
    let failures = c.failed_files(FilePass::Import, 10).unwrap();
    assert_eq!(failures.len(), 1, "the undecodable file is an import failure; the unreadable one is in no ledger");
}
