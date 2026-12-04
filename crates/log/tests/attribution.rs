//! The zero-unattributed rule on the layer's own counter. The layer flags a span `unattributed` when a thread leaves it without
//! having entered it (`Live.unattributed` in `pipeline::layer`, which other crates cannot reach). The flag is written where the
//! span closes, on its `end` record, and on the watchdog's snapshot for a span still open. This test runs the real scan and
//! import passes, through the library's entry points, under the installed pipeline attached to a scratch home, and reads the
//! flag from the run file: no span those passes close, and no span a snapshot lists, is flagged.
//!
//! One scenario per test binary, since the pipeline's install and attach are process-wide.

use pg_catalog::{Catalog, VolumeSet};
use pg_jobs::control::Control;
use pg_jobs::pipeline::Options;
use pg_log::pipeline::{Attach, attach, install, path, read};
use pg_platform::priority::Priority;
use serde_json::Value;

#[test]
fn no_span_of_the_real_scan_and_import_is_flagged_unattributed() {
    install("attribution test", Attach::Now);
    let home = pg_testkit::run_folder("pg_log_tests", "attribution-home").unwrap();
    attach(&home).unwrap();
    let run = path().expect("the run file exists once attached");

    let dir = pg_testkit::run_folder("pg_log_tests", "attribution").unwrap();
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
    c.add_root(&root).unwrap();
    pg_scan::scan(&mut c, &root, &mounts, &ctl).unwrap();
    let opts = Options::new(Priority::Normal);
    let stats = pg_import::import(&mut c, &mounts, &opts, &VolumeSet::All, &ctl).unwrap();
    assert_eq!(stats.files, 3, "every picture was stored, so the passes did real work");

    let bytes = std::fs::read(&run).unwrap();
    let records = read::parse_lines(&bytes);
    let ends: Vec<&Value> = records.iter().filter(|record| record["kind"] == "end").collect();
    for pass in ["pass.scan", "pass.import"] {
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
