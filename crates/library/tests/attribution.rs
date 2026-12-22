//! The zero-unattributed rule on the layer's own counter. The layer flags a span `unattributed` when a thread leaves it without
//! having entered it (`Live.unattributed` in `pg_log::pipeline::layer`, which other crates cannot reach). The flag is written
//! where the span closes, on its `end` record, and on the watchdog's snapshot for a span still open. This test runs the real
//! scan and import passes, through their entry points, under the installed pipeline attached to a scratch home, and reads the
//! flag from the run file: no span those passes close, and no span a snapshot lists, is flagged.
//!
//! It lived in pg-log's tests until pg-testkit came to depend on pg-log (the tests' capture runs the real file layer), which
//! made these crates unreachable as pg-log's dev-dependencies. One scenario per test binary, since the pipeline's install and
//! attach are process-wide.

use pg_catalog::Catalog;
use pg_jobs::control::Control;
use pg_jobs::pipeline::Options;
use pg_log::pipeline::{Attach, attach, install, path, read};
use pg_platform::priority::Priority;
use serde_json::Value;

#[test]
fn no_span_of_the_real_scan_and_import_is_flagged_unattributed() {
    install("attribution test", Attach::Now);
    let home = pg_testkit::run_folder("pg_library_tests", "attribution-home").unwrap();
    attach(&home).unwrap();
    let run = path().expect("the run file exists once attached");

    let dir = pg_testkit::run_folder("pg_library_tests", "attribution").unwrap();
    let images = dir.join("images");
    std::fs::create_dir_all(images.join("sub")).unwrap();
    let rgb = pg_testkit::textured_rgb(8, 8);
    let png = pg_codec::fixtures::encode(8, 8, &rgb, pg_codec::fixtures::Encoding::Png).unwrap();
    std::fs::write(images.join("a.png"), &png).unwrap();
    std::fs::write(images.join("b.png"), &png).unwrap();
    std::fs::write(images.join("sub").join("c.png"), &png).unwrap();

    let ctl = Control::new();
    let mut c =
        Catalog::prepare(&dir.join("catalog.sqlite"), pg_library::versions(), pg_platform::native::PATH_RULES).unwrap();
    let (mounts, root) = pg_platform::testing::located(&images).unwrap();
    assert!(c.add_root(&root).unwrap());
    assert!(pg_scan::scan(&mut c, &root, &mounts, &ctl).unwrap().complete, "the scan completes");
    let opts = Options::new(Priority::Normal);
    let roots: Vec<pg_model::ids::RootId> = c.roots().unwrap().iter().map(|root| root.id).collect();
    let stats = pg_import::import(&mut c, &mounts, &opts, &roots, &ctl).unwrap();
    assert_eq!(stats.files, 3, "every picture was stored, so the passes did real work");
    // The records are written by the writer thread: flush them before the file is read.
    assert!(pg_log::pipeline::flush(std::time::Duration::from_secs(10)), "the queued records reached the run file");

    let bytes = std::fs::read(&run).unwrap();
    let records = read::parse_lines(&bytes);
    let ends: Vec<&Value> = records.iter().filter(|record| record["kind"] == "end").collect();
    // The walk's own span is `scan.root` (the lane's `pass.scan` wraps it in the app); the import's is `import.run`.
    for pass in ["scan.root", "import.run"] {
        assert!(ends.iter().any(|record| record["msg"] == pass), "the run closed {pass}, so the rule is read on it");
    }
    let flagged: Vec<&Value> = ends.iter().copied().filter(|record| record["fields"]["unattributed"] == true).collect();
    assert!(flagged.is_empty(), "spans closed by a thread that never entered them: {flagged:?}");

    // A snapshot is written on the watchdog's cadence, so there may be none here; each one that is written lists its spans.
    for snapshot in records.iter().filter(|record| record["kind"] == "snapshot") {
        let spans = snapshot["fields"]["spans"].as_array().cloned().unwrap_or_default();
        for span in spans {
            assert!(span["unattributed"] != Value::Bool(true), "a snapshot lists a flagged span: {span}");
        }
    }
}
