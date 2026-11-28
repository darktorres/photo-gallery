//! A cache another process has open is not started over. The other process is this test binary, run again as a holder that
//! opens the cache (the `holder` test below, which does nothing unless it is run that way), so the holds are the
//! operating system's, not one process's.

use std::path::Path;
use std::process::Child;
use std::sync::Arc;
use std::time::Duration;

use pg_jobs::events::Bus;
use pg_testkit::holder::{Holder, spawn};
use pg_thumbcache::ThumbCache;

/// This test binary, run as a holder that opens the cache file `path` for catalog `catalog_id` (the holder's mode), makes
/// `ready` once it has, and keeps it open until `release` exists.
fn spawn_holder(path: &Path, catalog_id: &str, ready: &Path, release: &Path) -> std::io::Result<Child> {
    spawn(path, catalog_id, ready, release)
}

/// Run only by `spawn_holder`: without the handshake in the environment it does nothing.
#[test]
fn holder() {
    let Some(holder) = Holder::from_env() else { return };
    let cache =
        ThumbCache::open(&holder.path, &holder.mode, None, pg_model::versions::THUMBS_VERSION, Arc::new(Bus::new(1)))
            .expect("the holder opens it");
    holder.hold_until_released(cache).unwrap();
}

#[test]
fn a_cache_of_another_catalog_is_not_started_over_while_another_process_has_it_open() {
    let dir = pg_testkit::run_folder("scratch_thumbcache", "other-process").unwrap();
    drop(
        ThumbCache::open(
            &dir.join("thumbs.sqlite"),
            "first",
            None,
            pg_model::versions::THUMBS_VERSION,
            Arc::new(Bus::new(1)),
        )
        .unwrap(),
    );
    let (ready, release) = (dir.join("ready"), dir.join("release"));
    let mut other = spawn_holder(&dir.join("thumbs.sqlite"), "first", &ready, &release).unwrap();
    pg_testkit::wait_for_path(&ready, Duration::from_secs(60));

    // Another catalog's cache: it would be started over, which needs the file to be nobody's.
    let err = ThumbCache::open(
        &dir.join("thumbs.sqlite"),
        "second",
        None,
        pg_model::versions::THUMBS_VERSION,
        Arc::new(Bus::new(1)),
    )
    .err()
    .expect("refused");
    assert!(format!("{err:#}").contains("another catalog"), "{err:#}");

    std::fs::write(&release, b"").unwrap();
    assert!(other.wait().unwrap().success(), "the holder ends");
    drop(
        ThumbCache::open(
            &dir.join("thumbs.sqlite"),
            "second",
            None,
            pg_model::versions::THUMBS_VERSION,
            Arc::new(Bus::new(1)),
        )
        .unwrap(),
    );
}
