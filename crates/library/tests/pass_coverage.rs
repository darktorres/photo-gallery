//! The import crate's passes as their records tell them (IMPORT_TRACING_PLAN, §3.5 and §7.3): each pass's own span
//! (`import.run`, `hashes.run`, `pairing.run`) has its threads' active time covered by its exclusive steps, and its flows
//! balance (no `flow imbalance` record). Each runs on a few real files, through the real file layer
//! (`pg_testkit::capture_records`).

#[path = "common/scanned_parts.rs"]
mod common;

use std::path::PathBuf;

use common::{Result, opts, scanned};
use pg_catalog::Catalog;
use pg_jobs::control::Control;

/// The share of a pass's active thread time its exclusive steps must cover.
const MIN_COVERAGE: f64 = 0.9;

/// A run folder with two copies of one textured picture and another picture, scanned into a catalog beside them and not
/// imported: the catalog, the run's control, and the folder.
fn pictures(prefix: &str) -> Result<(Catalog, Control, PathBuf)> {
    let png = pg_codec::fixtures::Encoding::Png;
    let same = pg_codec::fixtures::encode(96, 80, &pg_testkit::textured_rgb(96, 80), png)?;
    let other = pg_codec::fixtures::encode(96, 80, &pg_testkit::other_rgb(96, 80), png)?;
    scanned(prefix, |images| {
        for i in 0..8 {
            std::fs::write(images.join(format!("same{i}.png")), &same)?;
            std::fs::write(images.join(format!("other{i}.png")), &other)?;
        }
        Ok(())
    })
}

/// Whether any of the calling test's own `records` says `text` (a record's name, a field's name or value).
fn mention(records: &[serde_json::Value], text: &str) -> bool {
    pg_testkit::own_records(records).iter().any(|r| r.to_string().contains(text))
}

#[test]
fn the_import_passes_steps_cover_their_time_and_their_flows_balance() {
    let (mut c, ctl, _dir) = pictures("pass-coverage").unwrap();
    let roots = common::roots(&c);
    let mounts = common::mounts();

    let (imported, records) =
        pg_testkit::capture_records(|| pg_import::import_while(&mut c, &mounts, &opts(), &roots, &|| true, &ctl));
    let imported = imported.unwrap();
    assert!(imported.complete && imported.files == 16, "{imported:?}");
    assert!(mention(&records, "import.run"), "the import's span is in the records");
    assert!(mention(&records, "import.sunk"), "the import's flows are recorded");
    assert!(mention(&records, "pipeline.read"), "the pipeline's steps are recorded");
    assert!(!mention(&records, "flow imbalance"), "the import's flows balance");
    pg_testkit::assert_coverage(&records, "import.run", MIN_COVERAGE);

    let (hashed, records) =
        pg_testkit::capture_records(|| pg_import::hashes::hash(&mut c, &mounts, &opts(), &roots, &|| true, &ctl));
    let hashed = hashed.unwrap();
    assert!(hashed.complete && hashed.stored == 16, "{hashed:?}");
    assert!(mention(&records, "pending.hashes"), "the owed count is said");
    assert!(mention(&records, "cursor.build"), "the owed set's build is a span of its own");
    assert!(mention(&records, "hashes.decode"), "the decode is a step");
    assert!(!mention(&records, "flow imbalance"), "the hashes' flows balance");
    pg_testkit::assert_coverage(&records, "hashes.run", MIN_COVERAGE);

    let (paired, records) = pg_testkit::capture_records(|| pg_import::pairs::pair(&mut c, &opts(), &ctl));
    let paired = paired.unwrap();
    assert!(paired.complete && paired.files > 0, "{paired:?}");
    assert!(mention(&records, "pairing.loaded"), "the load's sizes are said");
    assert!(mention(&records, "pairing.join"), "the join is a step");
    assert!(!mention(&records, "flow imbalance"), "the pairing's flows balance");
    pg_testkit::assert_coverage(&records, "pairing.run", MIN_COVERAGE);
}

/// An import told after its first batch that it is no longer wanted ends there, and its flows still balance: the items
/// the feed gave are the ones run plus the ones stopped.
#[test]
fn a_stopped_pass_still_balances_its_flows() {
    let (mut c, ctl, _dir) = pictures("pass-stopped").unwrap();
    let roots = common::roots(&c);
    let mounts = common::mounts();
    let wanted = std::sync::atomic::AtomicBool::new(true);
    // The import stores its first batch, then is told it is no longer wanted.
    let (imported, records) = pg_testkit::capture_records(|| {
        pg_import::import_while(
            &mut c,
            &mounts,
            &opts(),
            &roots,
            &|| wanted.swap(false, std::sync::atomic::Ordering::SeqCst),
            &ctl,
        )
    });
    // The stopped import's counts are not checked here beyond this: the flows below are what this test is about.
    let imported = imported.unwrap();
    assert!(imported.complete || imported.stopped > 0, "a pass that did not complete left files unrun: {imported:?}");
    assert!(!mention(&records, "flow imbalance"), "a pass ended early balances its flows");
}
