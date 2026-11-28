//! The `.live` hold across processes: a shared hold in one process keeps another's exclusive hold out, and a shared hold
//! waits for an exclusive one in another process. The other process is this test binary, run again as a holder (the
//! `holder` test below, which does nothing unless it is run that way), so the holds are the operating system's.

use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use pg_dbfile::Live;
use pg_testkit::holder::{Holder, spawn};

/// A folder for one test: a run folder of its own.
fn scratch(name: &str) -> std::io::Result<PathBuf> {
    pg_testkit::run_folder("scratch_dbfile", &format!("live-{name}")).map_err(std::io::Error::other)
}

/// This test binary, run as a holder of the database `db`: it takes the hold `mode` names (`shared` or `exclusive`),
/// makes `ready` once it has it, and keeps it until `release` exists.
fn spawn_holder(db: &Path, mode: &str, ready: &Path, release: &Path) -> std::io::Result<Child> {
    spawn(db, mode, ready, release)
}

/// Run only by `spawn_holder`: without the handshake in the environment it does nothing.
#[test]
fn holder() {
    let Some(holder) = Holder::from_env() else { return };
    let hold = if holder.mode == "shared" { Live::shared(&holder.path) } else { Live::exclusive(&holder.path) };
    let hold = hold.unwrap().expect("the holder gets its hold");
    holder.hold_until_released(hold).unwrap();
}

/// A shared hold in another process keeps the exclusive hold out, and shares with other shared holds.
#[test]
fn a_shared_hold_in_another_process_keeps_out_the_exclusive_one() {
    let dir = scratch("shared").unwrap();
    let db = dir.join("catalog.sqlite");
    let (ready, release) = (dir.join("ready"), dir.join("release"));
    let mut holder = spawn_holder(&db, "shared", &ready, &release).unwrap();
    pg_testkit::wait_for_path(&ready, Duration::from_secs(60));

    assert!(Live::exclusive(&db).unwrap().is_none(), "another process holds it shared");
    let mine = Live::shared(&db).unwrap();
    assert!(mine.is_some(), "shared holds are shared");
    drop(mine);

    std::fs::write(&release, b"").unwrap();
    assert!(holder.wait().unwrap().success(), "the holder ends");
    assert!(Live::exclusive(&db).unwrap().is_some(), "free once the other process lets go");
}

/// An exclusive hold in another process is waited for by a shared one, which gets it once that process lets go.
#[test]
fn a_shared_hold_waits_for_an_exclusive_one_in_another_process() {
    let dir = scratch("exclusive").unwrap();
    let db = dir.join("catalog.sqlite");
    let (ready, release) = (dir.join("ready"), dir.join("release"));
    let mut holder = spawn_holder(&db, "exclusive", &ready, &release).unwrap();
    pg_testkit::wait_for_path(&ready, Duration::from_secs(60));

    assert!(Live::exclusive(&db).unwrap().is_none(), "another process holds it exclusively");
    // The other process lets go a second after the wait starts.
    let releaser = std::thread::spawn({
        let release = release.clone();
        move || {
            std::thread::sleep(Duration::from_secs(1));
            std::fs::write(release, b"").unwrap();
        }
    });
    let start = Instant::now();
    let mine = Live::shared(&db).unwrap();
    assert!(mine.is_some(), "granted once the exclusive holder let go");
    assert!(start.elapsed() >= Duration::from_secs(1), "it waited for the exclusive hold");
    releaser.join().unwrap();
    assert!(holder.wait().unwrap().success(), "the holder ends");
}
