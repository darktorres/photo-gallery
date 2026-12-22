//! The job's lanes (`coordinator`): one lane per physical drive its library folders are on, and the cases that must not
//! merge them (a folder whose drive can't be told has no lane). The folders are put on fake drives (`Drives`), so the lanes' shape is checked on any machine.
//!
//! The fake drives all sit on this machine's one real volume, so the tests of two lanes count the lanes and do not wait for
//! the files to be processed: two lanes that read one volume at once would race each other, which is a test of the fake, not
//! of the lanes. The processing of separate volumes is what the real drives show (`docs/reference/IO.md`). The tests that do
//! wait for files have one lane on that volume.

use std::collections::BTreeSet;
use std::io;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use pg_catalog::{Catalog, Role};
use pg_jobs::NoticeSink;
use pg_jobs::control::Control;
use pg_jobs::events::Bus;
use pg_jobs_testkit::{Quiet, RecordingSink};
use pg_library::mask::{PassKind, PassMask};
use pg_library::runner::{Runner, RunnerConfig};
use pg_library::shared::{FeatureCell, HeightCell};
use pg_model::features::Features;
use pg_model::location::Location;
use pg_model::notice::{KeyBuf, Notice, Trigger};
use pg_model::progress::{PassPhase, Unlaned};
use pg_model::removal::Begun;
use pg_model::size::ThumbHeight;
use pg_platform::drive::{DiskId, Drive, DriveKey, Drives, Kind};
use pg_platform::mounts::{Mount, MountPoint, MountTable, Mounts};
use pg_platform::native::PATH_RULES;
use pg_thumbcache::ThumbCache;

/// The tests' result: any error of the crates they use.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// How long a test waits for the job to show what it should, and for its threads to end.
const WAIT: Duration = Duration::from_secs(30);

// Each library folder's drive, by the folder's name (its path's spelling differs between the library and the probe). A
/// folder with no entry is a drive that can't be told (an error that is not an unplugged drive), so its root is unknown.
struct Fake(Vec<(&'static str, DriveKey)>);

impl Drives for Fake {
    fn of(&self, path: &Path) -> io::Result<Drive> {
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let (_, key) = self
            .0
            .iter()
            .find(|(folder, _)| *folder == name)
            .ok_or_else(|| io::Error::other("no drive is known for this path"))?;
        Ok(Drive { key: key.clone(), kind: Kind::Rotational, label: format!("{key:?}"), identity: None })
    }
}

/// The drive of one physical disk, by a test identity (the number is the disk's identity in the fake).
fn disk(number: u64) -> DriveKey {
    DriveKey::Disks(BTreeSet::from([DiskId::Identity(number)]))
}

/// A run folder with two library folders `a` and `b` (empty: a root's place is all these tests need), its catalog with both
/// added as roots. The folders of the drives are the run folder's children.
fn two_folders(prefix: &str) -> Result<(PathBuf, PathBuf, Location, Location)> {
    let dir = pg_testkit::run_folder("scratch_library", prefix)?;
    std::fs::create_dir_all(dir.join("a"))?;
    std::fs::create_dir_all(dir.join("b"))?;
    let catalog_path = dir.join("catalog.sqlite");
    let c = Catalog::prepare(&catalog_path, pg_library::versions(), PATH_RULES)?;
    let (_, a) = pg_platform::testing::located(&dir.join("a"))?;
    let (_, b) = pg_platform::testing::located(&dir.join("b"))?;
    if !c.add_root(&a)? {
        return Err("a is already a root of a new catalog".into());
    }
    if !c.add_root(&b)? {
        return Err("b is already a root of a new catalog".into());
    }
    Ok((dir, catalog_path, a, b))
}

/// A runner over `catalog_path`, whose drives are asked of `drives`. The thumbnail cache's events are kept by the caller,
/// so the cache's sender lives as long as the runner does.
fn start(
    dir: &Path,
    catalog_path: &Path,
    drives: Fake,
    features: Features,
) -> Result<(Runner, Quiet<pg_thumbcache::Event>)> {
    let mounts = pg_platform::testing::system_mounts().0;
    start_with(dir, catalog_path, drives, features, mounts, RunnerConfig::default())
}

/// [`start`], over the volumes of `mounts`, with the settings of `config`.
fn start_with(
    dir: &Path,
    catalog_path: &Path,
    drives: impl Drives + Send + Sync + 'static,
    features: Features,
    mounts: Arc<Mounts>,
    config: RunnerConfig,
) -> Result<(Runner, Quiet<pg_thumbcache::Event>)> {
    start_sinking(dir, catalog_path, drives, features, mounts, config, RecordingSink::new())
}

/// [`start_with`], its notices going to `sink`.
fn start_sinking(
    dir: &Path,
    catalog_path: &Path,
    drives: impl Drives + Send + Sync + 'static,
    features: Features,
    mounts: Arc<Mounts>,
    config: RunnerConfig,
    sink: Arc<dyn NoticeSink>,
) -> Result<(Runner, Quiet<pg_thumbcache::Event>)> {
    let id = Catalog::open(catalog_path, PATH_RULES, Role::Keeper)?.catalog_id()?;
    let (events, quiet) = Quiet::bus();
    let cache = ThumbCache::open(&dir.join("thumbs.sqlite"), &id, None, pg_model::versions::THUMBS_VERSION, events)?;
    let heights = HeightCell::default();
    heights.set(ThumbHeight::new(64).ok_or("64 is not a thumbnail height")?);
    let runner = Runner::start_with_drives(
        catalog_path.to_path_buf(),
        Arc::new(cache),
        heights,
        FeatureCell::new(features),
        Arc::new(Bus::new(64)),
        sink,
        (Arc::new(drives), mounts),
        config,
    )?;
    Ok((runner, quiet))
}

/// A sink that holds the pass's writer at the first batch it stores, until the test lets it go. It waits where the
/// contract says a sink only queues, which is its purpose: the writer pokes after each committed batch, and with the writer
/// held there the pipeline fills and stops, so the pass is still in the middle of its list when the test pauses it.
struct HoldAtFirstBatch {
    /// Whether a batch has been stored.
    stored: Box<dyn Fn() -> bool + Send + Sync>,
    held: AtomicBool,
    released: AtomicBool,
}

impl NoticeSink for HoldAtFirstBatch {
    fn post(&self, _: Notice) {}

    fn replace(&self, _: KeyBuf, _: Vec<Notice>) {}

    fn resolve(&self, _: Trigger) {}

    fn poke(&self) {
        if !self.released.load(Ordering::SeqCst) && (self.stored)() {
            self.held.store(true, Ordering::SeqCst);
            pg_testkit::wait_until(WAIT, || "the test to let the writer go", || self.released.load(Ordering::SeqCst));
        }
    }
}

/// The settings of a run whose rounds run `passes` alone, with one reader and one decode thread, so a list takes a while.
fn one_at_a_time(passes: &[PassKind]) -> RunnerConfig {
    RunnerConfig {
        pin_readers: Some(NonZeroUsize::MIN),
        pin_workers: Some(NonZeroUsize::MIN),
        passes: PassMask::only(passes),
        ..RunnerConfig::default()
    }
}

/// Writes `count` pictures into the folder `name` of the run folder, and walks it, so they are in the catalog, pending.
fn pictures(dir: &Path, catalog_path: &Path, name: &str, count: usize) -> Result<()> {
    let pixels: Vec<u8> = (0..64u32 * 64 * 3).map(|i| i.wrapping_mul(2_654_435_761).to_be_bytes()[0]).collect();
    let png = pg_codec::fixtures::png_rgb(64, 64, &pixels)?;
    for number in 0..count {
        std::fs::write(dir.join(name).join(format!("{name}{number:04}.png")), &png)?;
    }
    let (mounts, folder) = pg_platform::testing::located(&dir.join(name))?;
    let mut catalog = Catalog::open(catalog_path, PATH_RULES, Role::Keeper)?;
    if !pg_scan::scan(&mut catalog, &folder, &mounts, &Control::new())?.complete {
        return Err("the scan was stopped".into());
    }
    Ok(())
}

/// The files the import still has to read under the library folder `root`, in this run: the total of a list opened now.
fn pending(catalog: &Catalog, root: &Location) -> Result<u64> {
    let id = catalog.root_id(root)?.ok_or("the folder is a root")?;
    Ok(catalog.import_cursor(&[id])?.total())
}

/// Drives whose answer for the folder `b` waits until `open` is set, as a drive that does not answer does.
struct Gate {
    drives: Fake,
    open: Arc<AtomicBool>,
}

impl Drives for Gate {
    fn of(&self, path: &Path) -> io::Result<Drive> {
        if path.file_name().is_some_and(|name| name == "b") {
            while !self.open.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.drives.of(path)
    }
}

/// A folder whose drive can't be told is not read, though its volume is one a lane reads (D-L7, D-L14): the lane lists its
/// own roots' files only, and the other folder's stay pending.
#[test]
fn a_volume_with_an_unknown_root_is_read_for_the_known_one_only() {
    let (dir, catalog_path, a, b) = two_folders("unknown-root-files").unwrap();
    pictures(&dir, &catalog_path, "a", 3).unwrap();
    pictures(&dir, &catalog_path, "b", 3).unwrap();
    let mounts = pg_platform::testing::system_mounts().0;
    let drives = Fake(vec![("a", disk(1))]);
    let (runner, _quiet) =
        start_with(&dir, &catalog_path, drives, Features::ALL, mounts, one_at_a_time(&[PassKind::Import])).unwrap();
    runner.wake();
    let catalog = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
    pg_testkit::wait_until(WAIT, || "a's files to be imported", || pending(&catalog, &a).is_ok_and(|left| left == 0));
    let rounds = runner.rounds();
    runner.wake();
    pg_testkit::wait_until(WAIT, || "one more round", || runner.rounds() > rounds);
    assert_eq!(pending(&catalog, &b).unwrap(), 3, "no file of b was read");
    assert_eq!(runner.lanes(), 1);
    assert!(runner.stop(WAIT));
}

/// A first plan with a root whose drive has not answered, on the volume of a lane that runs: the lane reads its own root's
/// files, and none of the other's. The answer, when it comes, names the lane's drive: the root joins that lane, and its files
/// are read there.
#[test]
fn a_root_whose_drive_answers_late_is_not_read_until_it_joins_the_lane() {
    let (dir, catalog_path, a, b) = two_folders("late-answer").unwrap();
    pictures(&dir, &catalog_path, "a", 3).unwrap();
    pictures(&dir, &catalog_path, "b", 3).unwrap();
    let mounts = pg_platform::testing::system_mounts().0;
    let open = Arc::new(AtomicBool::new(false));
    let drives = Gate { drives: Fake(vec![("a", disk(1)), ("b", disk(1))]), open: open.clone() };
    let (runner, _quiet) =
        start_with(&dir, &catalog_path, drives, Features::ALL, mounts, one_at_a_time(&[PassKind::Import])).unwrap();
    runner.wake();
    let catalog = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
    pg_testkit::wait_until(WAIT, || "a's files to be imported", || pending(&catalog, &a).is_ok_and(|left| left == 0));
    let number = runner.lane_progress()[0].number;
    let rows = runner.unlaned_roots();
    assert_eq!(rows.len(), 1, "b has the one row of a folder with no lane: {rows:?}");
    assert_eq!(rows[0].folder, b);
    assert!(matches!(rows[0].why, Unlaned::Asking { .. }), "{rows:?}");
    assert_eq!(pending(&catalog, &b).unwrap(), 3, "no file of b was read");
    open.store(true, Ordering::SeqCst);
    pg_testkit::wait_until(WAIT, || "b's files to be imported", || pending(&catalog, &b).is_ok_and(|left| left == 0));
    let lanes = runner.lane_progress();
    assert_eq!(
        lanes.iter().map(|lane| lane.number).collect::<Vec<_>>(),
        vec![number],
        "b joined the lane of its drive"
    );
    assert!(runner.unlaned_roots().is_empty(), "and its row went");
    assert!(runner.stop(WAIT));
}

/// The import's progress of a lane across a root added on another drive, and across a restart of its round (a walk asked for
/// in the middle of it): `done` never goes down, and the total stays `done` and what is pending (D1, D13).
#[test]
fn a_lanes_import_goes_on_from_its_count_when_a_root_is_added_and_when_its_round_restarts() {
    // More than the pipeline can count with its writer held: the writer's batch and the one kept behind it, each at most
    // twice `PASS_BATCH`.
    const COUNT: usize = 4 * pg_catalog::PASS_BATCH + 100;
    let files = u64::try_from(COUNT).unwrap();
    let (dir, catalog_path, a, b) = two_folders("import-carry").unwrap();
    let catalog = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
    let b_id = catalog.root_id(&b).unwrap().expect("b is a root");
    assert!(catalog.remove_root(b_id).unwrap().is_some(), "b's root was removed");
    pictures(&dir, &catalog_path, "a", COUNT).unwrap();
    // The second drive's folder is on a volume of its own, as on a real machine: a lane's progress is kept by volume. The volume
    // is made up, so its walk is refused; only its lane matters here.
    let system = pg_platform::testing::system_mounts().0.table();
    let real = system.mount_of(a.volume()).expect("the run folder's volume is mounted").clone();
    let at = pg_platform::names::normalize_path(&dir).unwrap();
    let made_up = Mount {
        volume: a.volume().wrapping_add(1),
        label: String::new(),
        guid_path: String::new(),
        points: vec![MountPoint::whole(at)],
    };
    let far = Location::new(made_up.volume, vec![pg_model::name::Name::from("b")]);
    let mounts = Mounts::fixed(MountTable::new(PATH_RULES, vec![real, made_up]));
    let drives = Fake(vec![("a", disk(1)), ("b", disk(2))]);
    let config = one_at_a_time(&[PassKind::Scans, PassKind::Import]);
    let (path, folder) = (catalog_path.clone(), a.clone());
    let sink = Arc::new(HoldAtFirstBatch {
        stored: Box::new(move || {
            let catalog = Catalog::open(&path, PATH_RULES, Role::Keeper).unwrap();
            pending(&catalog, &folder).unwrap() < files
        }),
        held: AtomicBool::new(false),
        released: AtomicBool::new(false),
    });
    let (runner, _quiet) =
        start_sinking(&dir, &catalog_path, drives, Features::ALL, mounts, config, sink.clone()).unwrap();
    runner.wake();
    let import = |number: usize| {
        let lane = runner.lane_progress().into_iter().find(|lane| lane.number == number)?;
        (lane.progress.phase == PassPhase::Import).then_some(lane.progress)
    };
    pg_testkit::wait_until(WAIT, || "a's lane", || runner.lanes() == 1);
    let number = runner.lane_progress()[0].number;
    pg_testkit::wait_until(WAIT, || "a batch to be stored", || sink.held.load(Ordering::SeqCst));
    // Paused in the middle of its list, so what comes next finds it there.
    assert!(runner.set_lane_paused(number, true));
    let before = import(number).expect("the import is in its list, its writer held");
    assert!(before.done > 0 && before.done < files, "the pause came in the middle of the list: {}", before.done);
    sink.released.store(true, Ordering::SeqCst);
    assert_eq!(before.total, files, "the total is every file pending when the list was opened");

    assert!(catalog.add_root(&far).unwrap());
    runner.scan(vec![far]);
    pg_testkit::wait_until(WAIT, || "the second drive's lane", || runner.lanes() == 2);
    let added = import(number).expect("the first lane is still in its import");
    assert!(added.done >= before.done, "the root added took nothing from the first lane");

    // A walk asked for stops the round: it ends, the folder is walked, and a new round goes on with the import.
    runner.scan(vec![a.clone()]);
    pg_testkit::wait_until(WAIT, || "the stopped round to end", || import(number).is_none());
    let left = pending(&catalog, &a).unwrap();
    assert!(left > 0, "it ended in the middle of the list");
    assert!(runner.set_lane_paused(number, false));
    let mut most = added.done;
    let mut resumed = None;
    pg_testkit::wait_until(
        WAIT,
        || "the import to end",
        || {
            if let Some(progress) = import(number) {
                assert!(progress.done >= most, "done went down: {} after {most}", progress.done);
                assert_eq!(progress.total, files, "the total is what was done and what is left");
                most = progress.done;
                if resumed.is_none() {
                    resumed = Some(progress.done);
                }
            }
            pending(&catalog, &a).is_ok_and(|left| left == 0)
        },
    );
    let resumed = resumed.expect("a reading of the import in the new round");
    assert!(resumed >= files - left, "the new round began at {resumed}, with {left} of {files} left");
    assert!(runner.stop(WAIT));
}

/// A file that can't be read is not listed again in this run (D11), by any of its rounds, and is in the next one (a run begins
/// when the app prepares the catalog).
#[test]
fn a_file_that_cannot_be_read_is_listed_in_the_next_run_and_not_in_this_one() {
    let (dir, catalog_path, a, _b) = two_folders("unreadable-next-run").unwrap();
    pictures(&dir, &catalog_path, "a", 2).unwrap();
    let (name, aside) = (dir.join("a").join("a0000.png"), dir.join("aside.png"));
    std::fs::rename(&name, &aside).unwrap();
    let drives = || Fake(vec![("a", disk(1)), ("b", disk(1))]);
    let run = || {
        let mounts = pg_platform::testing::system_mounts().0;
        start_with(&dir, &catalog_path, drives(), Features::ALL, mounts, one_at_a_time(&[PassKind::Import]))
    };
    let catalog = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
    let analysed = || pg_catalog::fixture::state::analysis_sizes(&catalog).map(|rows| rows.len());
    assert_eq!(pending(&catalog, &a).unwrap(), 2);
    let (runner, first_quiet) = run().unwrap();
    runner.wake();
    pg_testkit::wait_until(WAIT, || "the list to end", || pending(&catalog, &a).is_ok_and(|left| left == 0));
    assert_eq!(analysed().unwrap(), 1, "the other file was read, and this one was not");
    // The file can be read again, and this run's rounds still do not list it.
    std::fs::rename(&aside, &name).unwrap();
    let rounds = runner.rounds();
    runner.wake();
    pg_testkit::wait_until(WAIT, || "one more round", || runner.rounds() > rounds);
    assert_eq!(analysed().unwrap(), 1, "it waits for the next run");
    assert!(runner.stop(WAIT));
    drop(first_quiet);

    drop(Catalog::prepare(&catalog_path, pg_library::versions(), PATH_RULES).unwrap());
    assert_eq!(pending(&catalog, &a).unwrap(), 1, "the next run lists it");
    let (runner, _quiet) = run().unwrap();
    runner.wake();
    pg_testkit::wait_until(WAIT, || "the file to be read", || analysed().is_ok_and(|read| read == 2));
    assert_eq!(pending(&catalog, &a).unwrap(), 0);
    assert!(runner.stop(WAIT));
}

/// The folders on two drives make two lanes, one for each drive.
#[test]
fn two_drives_make_two_lanes() {
    let (dir, catalog_path, a, b) = two_folders("two-drives").unwrap();
    let drives = Fake(vec![("a", disk(1)), ("b", disk(2))]);
    let (runner, _quiet) = start(&dir, &catalog_path, drives, Features::ALL).unwrap();
    runner.scan(vec![a, b]);
    pg_testkit::wait_until(WAIT, || "two lanes", || runner.lanes() == 2);
    assert!(runner.stop(WAIT));
}

/// Two folders on one drive share one lane: they are one spindle's work, in order.
#[test]
fn folders_on_one_drive_share_a_lane() {
    let (dir, catalog_path, a, b) = two_folders("one-drive").unwrap();
    let drives = Fake(vec![("a", disk(1)), ("b", disk(1))]);
    let (runner, _quiet) = start(&dir, &catalog_path, drives, Features::ALL).unwrap();
    runner.scan(vec![a, b]);
    pg_testkit::wait_until(WAIT, || "one lane", || runner.lanes() == 1);
    // A lane that is made stays: it is not a second one for a later request.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(runner.lanes(), 1);
    assert!(runner.stop(WAIT));
}

/// A folder whose drive can't be told gets no lane and merges with none (D-L1): the other folder's lane runs alone.
#[test]
fn a_drive_that_cannot_be_told_gets_no_lane_and_merges_with_none() {
    let (dir, catalog_path, a, b) = two_folders("unknown").unwrap();
    // Only `a` is known: `b`'s drive is an error.
    let drives = Fake(vec![("a", disk(1))]);
    let (runner, _quiet) = start(&dir, &catalog_path, drives, Features::ALL).unwrap();
    runner.scan(vec![a, b]);
    pg_testkit::wait_until(WAIT, || "a's lane", || runner.lanes() == 1);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(runner.lanes(), 1, "b has no lane, and a's lane is not joined by it");
    assert!(runner.stop(WAIT));
}

/// A drive with no root left retires its lane: removing its folder from the library leaves the other lane.
#[test]
fn removing_a_drives_last_folder_retires_its_lane() {
    let (dir, catalog_path, a, b) = two_folders("retire").unwrap();
    let drives = Fake(vec![("a", disk(1)), ("b", disk(2))]);
    let (runner, _quiet) = start(&dir, &catalog_path, drives, Features::ALL).unwrap();
    runner.scan(vec![a, b.clone()]);
    pg_testkit::wait_until(WAIT, || "two lanes", || runner.lanes() == 2);
    let c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
    let id = c.roots().unwrap().into_iter().find(|root| root.location == b).expect("b's root is in the catalog").id;
    assert!(c.remove_root(id).unwrap().is_some(), "b's root was removed");
    runner.wake();
    pg_testkit::wait_until(WAIT, || "the lane of the removed folder to retire", || runner.lanes() == 1);
    assert!(runner.stop(WAIT));
}

/// A stop ends every lane and the coordinator inside the wait, with no round left running.
#[test]
fn a_stop_ends_every_lane_within_the_wait() {
    let (dir, catalog_path, a, b) = two_folders("stop").unwrap();
    let drives = Fake(vec![("a", disk(1)), ("b", disk(2))]);
    let (runner, _quiet) = start(&dir, &catalog_path, drives, Features::ALL).unwrap();
    runner.scan(vec![a, b]);
    pg_testkit::wait_until(WAIT, || "two lanes", || runner.lanes() == 2);
    let began = Instant::now();
    assert!(runner.stop(WAIT), "every thread ends");
    assert!(began.elapsed() < WAIT);
    assert!(runner.idle(), "no lane is in a round after the stop");
}

/// Each lane reports its drive's label with its progress: two drives, two labelled lanes, in the order of their roots.
#[test]
fn each_lane_reports_its_drive_label() {
    let (dir, catalog_path, a, b) = two_folders("labels").unwrap();
    let drives = Fake(vec![("a", disk(1)), ("b", disk(2))]);
    let (runner, _quiet) = start(&dir, &catalog_path, drives, Features::ALL).unwrap();
    runner.scan(vec![a, b]);
    pg_testkit::wait_until(WAIT, || "two lanes", || runner.lanes() == 2);
    pg_testkit::wait_until(
        WAIT,
        || "both lanes to report their labels",
        || {
            let lanes = runner.lane_progress();
            lanes.len() == 2 && lanes.iter().all(|lane| !lane.label.is_empty())
        },
    );
    let lanes = runner.lane_progress();
    assert_ne!(lanes[0].label, lanes[1].label, "one drive's label is not another's");
    assert!(runner.stop(WAIT));
}

/// A lane's time since work agrees with its phase in the same read: a lane whose phase runs reports no time since work
/// (`Some(ZERO)`), and once a lane has had work its time since work is known. Waits for that, not for a phase to be seen:
/// a short phase can end between two reads.
#[test]
fn a_lane_reports_its_time_since_work_with_its_phase() {
    let (dir, catalog_path, a, b) = two_folders("since-work").unwrap();
    let drives = Fake(vec![("a", disk(1)), ("b", disk(2))]);
    let (runner, _quiet) = start(&dir, &catalog_path, drives, Features::ALL).unwrap();
    runner.scan(vec![a, b]);
    pg_testkit::wait_until(WAIT, || "two lanes", || runner.lanes() == 2);
    pg_testkit::wait_until(
        WAIT,
        || "a lane to have had work",
        || runner.lane_progress().iter().any(|lane| lane.since_work.is_some()),
    );
    for lane in runner.lane_progress() {
        if lane.progress.phase != PassPhase::Idle {
            assert_eq!(lane.since_work, Some(Duration::ZERO), "a running phase has no time since work");
        }
    }
    assert!(runner.stop(WAIT));
}

/// A pause of one lane (L7) leaves the other lanes running: only the paused lane reports itself paused, the run's global
/// pause is not set, and a number that no lane has is refused.
#[test]
fn a_per_lane_pause_pauses_only_its_lane() {
    let (dir, catalog_path, a, b) = two_folders("lane-pause").unwrap();
    let drives = Fake(vec![("a", disk(1)), ("b", disk(2))]);
    let (runner, _quiet) = start(&dir, &catalog_path, drives, Features::ALL).unwrap();
    runner.scan(vec![a, b]);
    pg_testkit::wait_until(WAIT, || "two lanes", || runner.lanes() == 2);
    let first = runner.lane_progress()[0].number;
    let second = runner.lane_progress()[1].number;
    assert!(runner.set_lane_paused(first, true));
    pg_testkit::wait_until(
        WAIT,
        || "the first lane to report itself paused",
        || {
            let lanes = runner.lane_progress();
            lanes.iter().any(|lane| lane.number == first && lane.paused)
        },
    );
    let lanes = runner.lane_progress();
    assert!(lanes.iter().any(|lane| lane.number == second && !lane.paused), "the other lane runs on");
    assert!(!runner.is_paused(), "a lane's pause is not the run's pause");
    assert!(!runner.set_lane_paused(first.wrapping_add(1_000), true), "no such lane");
    assert!(runner.set_lane_paused(first, false));
    assert!(runner.stop(WAIT));
}

/// A removal parks its folder's lanes as the app begins it (`park_removal`), and the removal job releases them once the
/// folder is hidden: a scan after the removal runs a round, so no park was left behind (section 1, D1 and D2). The folder
/// is empty, so no file of it has a volume and every lane is parked (D2's case).
#[test]
fn a_removal_releases_its_parks_once_its_folder_is_hidden() {
    let (dir, catalog_path, a, b) = two_folders("removal_release").unwrap();
    let drives = Fake(vec![("a", disk(1)), ("b", disk(2))]);
    let (runner, _quiet) = start(&dir, &catalog_path, drives, Features::ALL).unwrap();
    runner.scan(vec![a.clone(), b.clone()]);
    pg_testkit::wait_until(WAIT, || "two lanes", || runner.lanes() == 2);
    pg_testkit::wait_until(WAIT, || "a first round", || runner.rounds() > 0);
    let catalog = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
    let root = catalog.root_id(&a).unwrap().expect("the folder is a root");
    let Begun::Started { location: path, volumes } = catalog.begin_removal(root, &a).unwrap() else {
        panic!("the removal did not start");
    };
    assert!(volumes.all, "an empty folder has no volume: every lane is parked");
    runner.park_removal(&path, &volumes);
    runner.wake_removals();
    pg_testkit::wait_until(WAIT, || "the removal finished", || catalog.removal_markers().is_ok_and(|m| m.is_empty()));
    let before = runner.rounds();
    runner.scan(vec![b]);
    pg_testkit::wait_until(WAIT, || "a round after the removal", || runner.rounds() > before);
    assert!(runner.stop(WAIT));
}

/// A pause of a lane is recorded by its disk in the catalog, so a new run's lane on that disk starts paused (D-L27): the
/// pause survives a restart, and only the paused disk's lane is paused.
#[test]
fn a_pause_is_read_back_by_a_new_run() {
    let (dir, catalog_path, a, b) = two_folders("pause-restart").unwrap();
    let drives = || Fake(vec![("a", disk(1)), ("b", disk(2))]);
    let (runner, first_quiet) = start(&dir, &catalog_path, drives(), Features::ALL).unwrap();
    runner.scan(vec![a.clone(), b.clone()]);
    pg_testkit::wait_until(WAIT, || "two lanes", || runner.lanes() == 2);
    let paused = runner.lane_progress()[0].number;
    assert!(runner.set_lane_paused(paused, true));
    // The record is written by the coordinator's next round: the run stops only once it is there.
    pg_testkit::wait_until(
        WAIT,
        || "the pause to be recorded",
        || {
            Catalog::open(&catalog_path, PATH_RULES, Role::Keeper)
                .and_then(|c| c.paused_disks())
                .is_ok_and(|rows| rows.len() == 1)
        },
    );
    assert!(runner.stop(WAIT));
    drop(first_quiet);

    let (runner, _quiet) = start(&dir, &catalog_path, drives(), Features::ALL).unwrap();
    runner.scan(vec![a, b]);
    pg_testkit::wait_until(WAIT, || "two lanes", || runner.lanes() == 2);
    pg_testkit::wait_until(
        WAIT,
        || "the disk's lane to start paused",
        || runner.lane_progress().iter().filter(|lane| lane.paused).count() == 1,
    );
    assert_eq!(runner.lane_progress().len(), 2, "the other disk's lane runs on, unpaused");
    assert!(runner.stop(WAIT));
}
