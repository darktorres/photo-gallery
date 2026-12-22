//! Two driver processes on one home. Each one, at its first tick after the log attaches, looks for dead runs: a run file with no
//! session end whose sidecar nothing holds. The sidecar's lock is the claim, so the dead run is marked (`session_end` with
//! `died`) once, and its warning is said once, by whichever process wins. The test runs the built `pg-driver` binary twice at
//! once, and reads the home's run files afterwards. It polls the dead run's file, and the processes' exits, with a bound; it
//! sleeps for no fixed time. The library is large enough that each process is still running at its first tick.

#![expect(clippy::unwrap_used, reason = "an integration test: a failed read or write is the test failing, and says so")]

use std::fs::File;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use pg_log::pipeline::read;

use pg_testkit::RunFolder;

/// How long each process may take: generous, so a loaded machine does not fail the test.
const WAIT: Duration = Duration::from_secs(180);

/// The dead run's file: a start in 2020 (so it is not the newest of the home's runs), with a process id of its own.
const DEAD: &str = "20200101-000000-000-987654.log";

/// The warning the restart pass writes for each dead run it claims.
const WARNING: &str = "previous run ended with these spans open";

/// The pictures the two instances import: enough work that each one outlives its first watchdog tick (one second after it
/// attaches), so the restart pass runs in both.
const PICTURES: usize = 12;
const PICTURE: (u32, u32) = (1600, 1200);

/// A child process, killed when the test ends, so a failed assertion does not leave it running.
struct Driver(Child);

impl Drop for Driver {
    fn drop(&mut self) {
        match self.0.try_wait() {
            // Still running: killed, and reaped so that none is left behind. A child that has ended needs nothing.
            Ok(None) => {
                if let Err(error) = self.0.kill() {
                    pg_platform::testing::say(&format!("could not kill a driver process: {error}"));
                }
                if let Err(error) = self.0.wait() {
                    pg_platform::testing::say(&format!("could not reap a driver process: {error}"));
                }
            }
            Ok(Some(_)) => {}
            Err(error) => pg_platform::testing::say(&format!("could not look at a driver process: {error}")),
        }
    }
}

/// Starts `pg-driver run` on `home` with `images` added, its stderr written to `stderr`.
fn start(home: &Path, images: &Path, stderr: &Path) -> Driver {
    let child = Command::new(env!("CARGO_BIN_EXE_pg-driver"))
        .arg("run")
        .arg("--home")
        .arg(home)
        .arg("--add")
        .arg(images)
        .args(["--timeout", "120"])
        .stdout(Stdio::null())
        .stderr(File::create(stderr).unwrap())
        .spawn()
        .unwrap();
    Driver(child)
}

/// Whether the process has exited, without waiting for it.
fn exited(driver: &mut Driver) -> bool {
    matches!(driver.0.try_wait(), Ok(Some(_)))
}

/// Waits, within [`WAIT`], for the process to exit, and returns its status.
fn finish(driver: &mut Driver) -> ExitStatus {
    pg_testkit::wait_until(WAIT, || "the driver process to exit", || exited(driver));
    driver.0.wait().unwrap()
}

/// Whether a run file holds a session end (the dead run's mark, once a claimant has appended it).
fn has_session_end(path: &Path) -> bool {
    std::fs::read(path)
        .is_ok_and(|bytes| read::parse_lines(&bytes).iter().any(|record| record["kind"] == "session_end"))
}

/// The run files of a home's `logs` folder, each with its records.
fn run_files(logs: &Path) -> Vec<(String, Vec<serde_json::Value>)> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(logs).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "log") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        files.push((name, read::parse_lines(&std::fs::read(&path).unwrap())));
    }
    files
}

#[test]
fn two_instances_on_one_home_mark_a_dead_run_once_and_say_it_once() {
    let dir = pg_testkit::run_folder_with("pg_driver_tests", "two-instances", &["home", "images"]).unwrap();
    let dir = RunFolder::new(dir);
    let (width, height) = PICTURE;
    for i in 0..PICTURES {
        // Each picture is the same texture turned by its index, so no two have the same content.
        let mut rgb = pg_testkit::textured_rgb(width, height);
        rgb.rotate_left(i * 3);
        std::fs::write(
            dir.join("images").join(format!("{i:02}.png")),
            pg_codec::fixtures::png_rgb(width, height, &rgb).unwrap(),
        )
        .unwrap();
    }
    let home = dir.join("home");

    // The home's catalog, made once by a run that ends cleanly (its run file gets a session end, so it is not dead).
    let status = Command::new(env!("CARGO_BIN_EXE_pg-driver"))
        .args(["status", "--create", "--home"])
        .arg(&home)
        .output()
        .unwrap();
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));

    // The dead run: no session end, and a sidecar that nothing holds (the process that wrote it is gone).
    let logs = home.join("logs");
    std::fs::write(
        logs.join(DEAD),
        "{\"kind\":\"session\",\"t\":1,\"fields\":{\"pid\":987654}}\n{\"kind\":\"begin\",\"sid\":1,\"t\":2,\"msg\":\"pass.import\"}\n",
    )
    .unwrap();
    std::fs::write(logs.join(DEAD.replace(".log", ".live")), "").unwrap();

    // Two instances at once. Each attaches its own run file, and each one's restart pass sees the dead run; the wait ends
    // when the dead run is marked, or when both have exited (the bound is the same either way).
    let dead = logs.join(DEAD);
    let mut first = start(&home, &dir.join("images"), &dir.join("first.err"));
    let mut second = start(&home, &dir.join("images"), &dir.join("second.err"));
    pg_testkit::wait_until(
        WAIT,
        || "the dead run to be marked, or both instances to exit",
        || has_session_end(&dead) || (exited(&mut first) && exited(&mut second)),
    );
    let first_status = finish(&mut first);
    let second_status = finish(&mut second);
    assert!(first_status.success(), "{}", std::fs::read_to_string(dir.join("first.err")).unwrap_or_default());
    assert!(second_status.success(), "{}", std::fs::read_to_string(dir.join("second.err")).unwrap_or_default());

    // The dead run was marked dead exactly once, and its session end is the only one it has.
    let records = read::parse_lines(&std::fs::read(&dead).unwrap());
    let session_ends = records.iter().filter(|r| r["kind"] == "session_end").count();
    let died = records.iter().filter(|r| r["kind"] == "session_end" && r["fields"]["died"] == true).count();
    assert_eq!(session_ends, 1, "the dead run has one session end: {records:?}");
    assert_eq!(died, 1, "the dead run was claimed once, by one instance: {records:?}");

    // The warning for the dead run is said once, across both instances' run files; no live run is marked dead.
    let files = run_files(&logs);
    let warnings: usize = files
        .iter()
        .map(|(_, records)| records.iter().filter(|r| r["msg"] == WARNING && r["fields"]["file"] == DEAD).count())
        .sum();
    assert_eq!(warnings, 1, "the dead run is reported once: {files:?}");
    let marked_live: Vec<&str> = files
        .iter()
        .filter(|(name, _)| name != DEAD)
        .filter(|(_, records)| records.iter().any(|r| r["kind"] == "session_end" && r["fields"]["died"] == true))
        .map(|(name, _)| name.as_str())
        .collect();
    assert!(marked_live.is_empty(), "a run that was not dead was marked died: {marked_live:?}");
}
