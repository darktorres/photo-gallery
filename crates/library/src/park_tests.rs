//! The removals' parks, checked on the job itself (section 1), through its hooks (`shared::TestHooks`): a lane's round is
//! held at its start, and a removal is held before it hides its folder. The folders sit on fake drives, all on this
//! machine's one real volume, so a park of a folder's volume parks every lane here. What a park does to a lane on another
//! volume is checked by the registry's own tests (`shared::parks_tests`), and, with a second real volume, by
//! `a_park_on_one_volume_leaves_a_lane_on_another_running`.
//!
//! Two facts shape these tests. A lane retires when its drive's last folder is removed, and a lane reads only its own
//! volumes; so a test that removes a folder keeps a second folder on the same drive. And a wake with no work starts no round,
//! so a test that needs a round asks for one with a scan.
//!
//! A test that checks that something does NOT happen waits `SETTLE` first: a lane that could start its round has had that
//! long to do it. Such a check is bounded, not a proof, and the step after it shows the thing happens once allowed.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pg_catalog::{Catalog, Role};
use pg_jobs::control::Control;
use pg_model::features::Features;
use pg_model::location::Location;
use pg_model::removal::{Begun, Volumes};
use pg_model::size::ThumbHeight;
use pg_platform::drive::{DiskId, Drive, DriveKey, Drives, Kind};
use pg_platform::native::PATH_RULES;
use pg_thumbcache::ThumbCache;

use crate::runner::Runner;
use crate::shared::{FeatureCell, HeightCell, TestHooks};

/// The tests' result: any error of the crates they use.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// How long a test waits for the job to show what it should.
const WAIT: Duration = Duration::from_secs(30);
/// How long a check that something does not happen waits before it looks.
const SETTLE: Duration = Duration::from_millis(300);

/// Each library folder's drive, by the folder's name.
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

/// The folder at `path` (in a run folder) as the catalog holds it: its location on its volume.
fn location(path: &Path) -> Result<Location> {
    Ok(pg_platform::testing::located(path)?.1)
}

/// The drive of one physical disk, by a test identity (the number is the disk's identity in the fake).
fn disk(number: u64) -> DriveKey {
    DriveKey::Disks(BTreeSet::from([DiskId::Identity(number)]))
}

/// A run folder with two empty library folders `a` and `b`, their catalog with both added as roots.
fn two_folders(prefix: &str) -> (PathBuf, PathBuf, Location, Location) {
    let dir = pg_testkit::run_folder("scratch_library", prefix).unwrap();
    std::fs::create_dir_all(dir.join("a")).unwrap();
    std::fs::create_dir_all(dir.join("b")).unwrap();
    let catalog_path = dir.join("catalog.sqlite");
    let c = Catalog::prepare(&catalog_path, crate::versions(), PATH_RULES).unwrap();
    let a = location(&dir.join("a")).unwrap();
    let b = location(&dir.join("b")).unwrap();
    assert!(c.add_root(&a).unwrap());
    assert!(c.add_root(&b).unwrap());
    (dir, catalog_path, a, b)
}

/// Creates the library folder `name` under `dir` and adds it to the catalog as a root. A caller that needs its location
/// takes `location` of the folder's path.
fn add_folder(dir: &Path, catalog_path: &Path, name: &str) {
    let folder = dir.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let path = location(&folder).unwrap();
    assert!(Catalog::open(catalog_path, PATH_RULES, Role::Keeper).unwrap().add_root(&path).unwrap());
}

/// A runner over `catalog_path` with `hooks` in place, whose drives are asked of `drives`.
fn start(
    dir: &Path,
    catalog_path: &Path,
    drives: Fake,
    hooks: Arc<TestHooks>,
) -> Result<(Runner, pg_jobs_testkit::Quiet<pg_thumbcache::Event>)> {
    let id = Catalog::open(catalog_path, PATH_RULES, Role::Keeper)?.catalog_id()?;
    let (events, quiet) = pg_jobs_testkit::Quiet::bus();
    let cache = ThumbCache::open(&dir.join("thumbs.sqlite"), &id, None, pg_model::versions::THUMBS_VERSION, events)?;
    let heights = HeightCell::default();
    heights.set(ThumbHeight::new(64).ok_or("64 is not a thumbnail height")?);
    let runner = Runner::start_hooked(
        catalog_path.to_path_buf(),
        Arc::new(cache),
        heights,
        FeatureCell::new(Features::ALL),
        Arc::new(drives),
        hooks,
    )?;
    Ok((runner, quiet))
}

/// Records the lanes' rounds as they start: the volumes each reads, one entry a round. Set before the runner starts, so no
/// round is missed.
fn counted(hooks: &TestHooks) -> Arc<Mutex<Vec<pg_catalog::VolumeSet>>> {
    let rounds = Arc::new(Mutex::new(Vec::new()));
    let record = rounds.clone();
    hooks.on_round(move |volumes| {
        record.lock().unwrap_or_else(PoisonError::into_inner).push(volumes.clone());
    });
    rounds
}

/// How many rounds [`counted`] has recorded so far.
fn count_of(rounds: &Mutex<Vec<pg_catalog::VolumeSet>>) -> usize {
    rounds.lock().unwrap_or_else(PoisonError::into_inner).len()
}

/// The removal's hide over 100,000 files, timed with no lane to wait for: the lower bound of the park window, which the cost
/// prediction in section 1 extrapolates from. A measurement, not a check. The files go on `PG_TEST_OTHER_VOLUME` when it is
/// set (the volume the section's earlier measurement used), else in the run folder.
/// `cargo test -p pg-library --lib -- --ignored hide_window --nocapture`.
#[test]
#[ignore = "a measurement: 100,000 files, run with --ignored --nocapture"]
fn hide_window_for_100k_files() {
    let base = match std::env::var_os(pg_testkit::inputs::OTHER_VOLUME) {
        Some(other) => PathBuf::from(other),
        None => pg_testkit::run_folder("scratch_library", "hide-100k").unwrap(),
    };
    let stamp = pg_platform::clock::unix_now_ms();
    let dir = base.join(format!("pg-hide-100k-{}-{stamp}", std::process::id()));
    let folder = dir.join("a");
    std::fs::create_dir_all(&folder).unwrap();
    for i in 0..100_000 {
        std::fs::write(folder.join(format!("{i:06}.png")), b"x").unwrap();
    }
    let catalog_path = dir.join("catalog.sqlite");
    let c = Catalog::prepare(&catalog_path, crate::versions(), PATH_RULES).unwrap();
    let a = location(&folder).unwrap();
    assert!(c.add_root(&a).unwrap());
    drop(c);
    let scanned = Instant::now();
    scan_into(&catalog_path, &a);
    println!("scan of 100,000 files: {:?}", scanned.elapsed());
    let c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
    let hidden_in = Instant::now();
    let hidden = c.hide_pages(&a).unwrap();
    println!("hide of {hidden} files: {:?}", hidden_in.elapsed());
    drop(c);
    std::fs::remove_dir_all(&dir).expect("the test's folder is removed");
}

/// The held round of a lane's start: `hooks` holds the first round at its start, until `held` is opened.
fn hold_first_round(hooks: &TestHooks, held: &Arc<Gate>) {
    let first = Arc::new(AtomicBool::new(true));
    let held = held.clone();
    hooks.on_round(move |_| {
        if first.swap(false, Ordering::SeqCst) {
            held.enter();
        }
    });
}

/// A one-shot gate: the hook that `enter`s it waits until the test `open`s it. `entered` says the hook was reached.
#[derive(Default)]
struct Gate {
    state: Mutex<GateState>,
    changed: Condvar,
}

#[derive(Default)]
struct GateState {
    entered: bool,
    open: bool,
}

impl Gate {
    fn enter(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.entered = true;
        self.changed.notify_all();
        while !state.open {
            state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn entered(&self) -> bool {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).entered
    }

    fn open(&self) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).open = true;
        self.changed.notify_all();
    }
}

/// Opens `gate` when it is dropped. A test declares it after its runner, so it drops first: a failed assertion then does not
/// leave a lane held in the gate, which the runner's shutdown would wait for.
struct Release(Arc<Gate>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.open();
    }
}

/// Begins the removal of `folder` as the app does (`Catalog::begin_removal`), and returns its parks.
fn begin(catalog_path: &Path, folder: &Location) -> (Location, Volumes) {
    let catalog = Catalog::open(catalog_path, PATH_RULES, Role::Keeper).unwrap();
    let root = catalog.root_id(folder).unwrap().expect("the folder is a root");
    match catalog.begin_removal(root, folder).unwrap() {
        Begun::Started { location, volumes } => (location, volumes),
        other => panic!("the removal did not start: {other:?}"),
    }
}

/// Begins the removal of `folder` as [`begin`] does, for a test that needs none of its parks.
fn begin_only(catalog_path: &Path, folder: &Location) {
    let catalog = Catalog::open(catalog_path, PATH_RULES, Role::Keeper).unwrap();
    let root = catalog.root_id(folder).unwrap().expect("the folder is a root");
    let begun = catalog.begin_removal(root, folder).unwrap();
    assert!(matches!(begun, Begun::Started { .. }), "the removal did not start: {begun:?}");
}

/// How many removal markers the catalog holds.
fn markers(catalog_path: &Path) -> Result<usize> {
    Ok(Catalog::open(catalog_path, PATH_RULES, Role::Keeper)?.removal_markers()?.len())
}

/// A small real picture, as PNG bytes: the import decodes what the scan found, so the files have to be pictures.
fn picture() -> Result<Vec<u8>> {
    let pixels: Vec<u8> =
        (0..8 * 8 * 3).map(|i| u8::try_from(i % 251)).collect::<std::result::Result<_, std::num::TryFromIntError>>()?;
    Ok(pg_codec::fixtures::png_rgb(8, 8, &pixels)?)
}

/// A run folder with the library folder `a` holding `pictures` pictures, and its catalog with `a` as a root. The pictures
/// are catalogued by a scan only when `scanned`; otherwise a scan of the job does it.
fn folder_with_pictures(prefix: &str, pictures: usize, scanned: bool) -> (PathBuf, PathBuf, Location) {
    let dir = pg_testkit::run_folder("scratch_library", prefix).unwrap();
    let folder = dir.join("a");
    std::fs::create_dir_all(&folder).unwrap();
    let png = picture().unwrap();
    for i in 0..pictures {
        std::fs::write(folder.join(format!("{i:05}.png")), &png).unwrap();
    }
    let catalog_path = dir.join("catalog.sqlite");
    let c = Catalog::prepare(&catalog_path, crate::versions(), PATH_RULES).unwrap();
    let a = location(&folder).unwrap();
    assert!(c.add_root(&a).unwrap());
    drop(c);
    if scanned {
        scan_into(&catalog_path, &a);
    }
    (dir, catalog_path, a)
}

/// Scans `folder` into the catalog: its files are catalogued, and not imported.
fn scan_into(catalog_path: &Path, folder: &Location) {
    let mut c = Catalog::open(catalog_path, PATH_RULES, Role::Keeper).unwrap();
    let mounts = pg_platform::testing::system_mounts().0.table();
    let stats = pg_scan::scan(&mut c, folder, &mounts, &Control::new()).unwrap();
    assert!(stats.complete, "the scan completes");
}

/// The removal of a folder waits for the round its lane is in: the job is held at its hide while the lane's round is held
/// (the round's hook, as a pass would hold it), and the marker stays until the round ends (D1).
#[test]
fn a_removal_waits_for_the_round_its_lanes_are_in() {
    let (dir, catalog_path, a, _b) = two_folders("wait_for_round");
    // A second folder on `a`'s drive keeps the lane alive through the removal.
    add_folder(&dir, &catalog_path, "c");
    let hooks = Arc::new(TestHooks::default());
    let held = Arc::new(Gate::default());
    hold_first_round(&hooks, &held);
    let (runner, _quiet) = start(&dir, &catalog_path, Fake(vec![("a", disk(1)), ("c", disk(1))]), hooks).unwrap();
    let _release = Release(held.clone());
    runner.scan(vec![a.clone()]);
    pg_testkit::wait_until(WAIT, || "the lane is in its round", || held.entered());
    let (path, volumes) = begin(&catalog_path, &a);
    runner.park_removal(&path, &volumes);
    runner.wake_removals();
    std::thread::sleep(SETTLE);
    assert_eq!(markers(&catalog_path).unwrap(), 1, "the removal waits while the lane's round runs");
    held.open();
    pg_testkit::wait_until(WAIT, || "the removal finished", || markers(&catalog_path).is_ok_and(|n| n == 0));
    assert!(runner.stop(WAIT));
}

/// A removal an earlier run left holds its lanes from the start (D5): a lane on the folder's volumes starts no round until
/// the folder is hidden. The removal job is held at its hide, so the hold is seen while the folder is still there.
#[test]
fn a_removal_an_earlier_run_left_holds_the_lanes_until_its_folder_is_hidden() {
    let (dir, catalog_path, a, b) = two_folders("earlier_removal");
    // The earlier run began the removal and stopped before it hid the folder: the marker is kept.
    begin_only(&catalog_path, &a);
    let hooks = Arc::new(TestHooks::default());
    let held = Arc::new(Gate::default());
    {
        let held = held.clone();
        hooks.on_hide(move |_| held.enter());
    }
    let rounds = counted(&hooks);
    let (runner, _quiet) = start(&dir, &catalog_path, Fake(vec![("a", disk(1)), ("b", disk(2))]), hooks).unwrap();
    let _release = Release(held.clone());
    pg_testkit::wait_until(WAIT, || "the removal is held", || held.entered());
    runner.scan(vec![b]);
    std::thread::sleep(SETTLE);
    assert_eq!(count_of(&rounds), 0, "no lane starts a round before the folder is hidden");
    held.open();
    pg_testkit::wait_until(WAIT, || "a round once the folder is hidden", || count_of(&rounds) > 0);
    pg_testkit::wait_until(WAIT, || "the removal finished", || markers(&catalog_path).is_ok_and(|n| n == 0));
    assert!(runner.stop(WAIT));
}

/// A lane spawned while a removal is parked starts no round until the removal releases its parks (D6): the lane for
/// `b`'s drive is new when the removal is held before it hides `a`.
#[test]
fn a_lane_spawned_during_a_removal_waits_for_it() {
    let (dir, catalog_path, a, b) = two_folders("spawned_during");
    let hooks = Arc::new(TestHooks::default());
    let held = Arc::new(Gate::default());
    {
        let held = held.clone();
        hooks.on_hide(move |_| held.enter());
    }
    let rounds = counted(&hooks);
    let (runner, _quiet) = start(&dir, &catalog_path, Fake(vec![("a", disk(1)), ("b", disk(2))]), hooks).unwrap();
    let _release = Release(held.clone());
    let (path, volumes) = begin(&catalog_path, &a);
    runner.park_removal(&path, &volumes);
    runner.wake_removals();
    pg_testkit::wait_until(WAIT, || "the removal is held", || held.entered());
    // The lanes the library starts run their own first rounds, before any of this: the count is taken after them.
    std::thread::sleep(SETTLE);
    let before = count_of(&rounds);
    runner.scan(vec![b]);
    std::thread::sleep(SETTLE);
    assert_eq!(count_of(&rounds), before, "a lane spawned during the removal starts no round before it");
    held.open();
    pg_testkit::wait_until(WAIT, || "a round after the hide", || count_of(&rounds) > before);
    pg_testkit::wait_until(WAIT, || "the removal finished", || markers(&catalog_path).is_ok_and(|n| n == 0));
    assert!(runner.stop(WAIT));
}

/// A stop that reaches a removal while it waits for its lanes' rounds leaves the marker and the park in place: no round runs
/// on the folder meanwhile, and the next try finishes the removal (section 1, the park that stops).
#[test]
fn a_stop_while_the_removal_waits_keeps_the_folder_parked() {
    let (dir, catalog_path, a, _b) = two_folders("stop_keeps_park");
    add_folder(&dir, &catalog_path, "c");
    let c = location(&dir.join("c")).unwrap();
    let hooks = Arc::new(TestHooks::default());
    let held = Arc::new(Gate::default());
    hold_first_round(&hooks, &held);
    // The removal is held at its hide, which comes after its try is admitted. A stop asked before the admission is
    // cleared by it (`Control::begin_round`), so the stop is asked once the try is known to be running, not after a
    // sleep.
    let hiding = Arc::new(Gate::default());
    let at_hide = hiding.clone();
    hooks.on_hide(move |_| at_hide.enter());
    let (runner, _quiet) = start(&dir, &catalog_path, Fake(vec![("a", disk(1)), ("c", disk(1))]), hooks).unwrap();
    let _release = Release(held.clone());
    let _hide_release = Release(hiding.clone());
    // The hide job's first pass runs at its start. The removal begins only after it: a first pass that came late would take
    // the removal as its own try, and the wake's would be a second one, which clears the stop and finishes the removal.
    pg_testkit::wait_until(WAIT, || "the hide job's first pass", || runner.hide_passes() >= 1);
    runner.scan(vec![a.clone()]);
    pg_testkit::wait_until(WAIT, || "the lane is in its round", || held.entered());
    let (path, volumes) = begin(&catalog_path, &a);
    runner.park_removal(&path, &volumes);
    runner.wake_removals();
    pg_testkit::wait_until(WAIT, || "the removal is hiding", || hiding.entered());
    // The stop reaches the removal while it waits for the round: its wait ends, and it leaves the marker parked.
    runner.lanes.removal_ctl.request_stop();
    hiding.open();
    held.open();
    pg_testkit::wait_until(WAIT, || "the round ended", || runner.rounds() >= 1);
    std::thread::sleep(SETTLE);
    assert_eq!(markers(&catalog_path).unwrap(), 1, "a stopped removal leaves its marker");
    let before = runner.rounds();
    runner.scan(vec![c.clone()]);
    std::thread::sleep(SETTLE);
    assert_eq!(runner.rounds(), before, "the park stands after the stop: the lane runs no round");
    // The next try: its round admits it with the stop cleared (`run_hides`), and the removal runs to its end.
    runner.wake_removals();
    pg_testkit::wait_until(WAIT, || "the removal finished", || markers(&catalog_path).is_ok_and(|n| n == 0));
    pg_testkit::wait_until(
        WAIT,
        || "a round once the removal finished",
        || {
            runner.scan(vec![c.clone()]);
            runner.rounds() > before
        },
    );
    assert!(runner.stop(WAIT));
}

/// A hide that fails with its lanes parked keeps the park: no round runs on the folder until the hide completes, and the
/// next try finishes it (section 1, the failure path of the hide).
#[test]
fn a_failed_hide_keeps_the_folder_parked_until_it_completes() {
    let (dir, catalog_path, a, _b) = two_folders("failed_hide");
    add_folder(&dir, &catalog_path, "c");
    let c = location(&dir.join("c")).unwrap();
    let hooks = Arc::new(TestHooks::default());
    let fails = Arc::new(AtomicBool::new(true));
    {
        let fails = fails.clone();
        hooks.on_parked(move |_| {
            if fails.swap(false, Ordering::SeqCst) { Err("the disk refused the write".to_owned()) } else { Ok(()) }
        });
    }
    let (runner, _quiet) = start(&dir, &catalog_path, Fake(vec![("a", disk(1)), ("c", disk(1))]), hooks).unwrap();
    // The hide job's first pass runs at its start, and finds no removal. The test begins one only after that pass, so the
    // first try the wake makes is the one the hook fails (a pass that found the removal first would take the hook's failure
    // and the wake's retry would hide it).
    pg_testkit::wait_until(WAIT, || "the hide job's first pass", || runner.hide_passes() >= 1);
    runner.scan(vec![a.clone(), c.clone()]);
    pg_testkit::wait_until(WAIT, || "the lane has run", || runner.rounds() >= 1 && runner.idle());
    let (path, volumes) = begin(&catalog_path, &a);
    runner.park_removal(&path, &volumes);
    runner.wake_removals();
    pg_testkit::wait_until(WAIT, || "the hide was tried", || !fails.load(Ordering::SeqCst));
    std::thread::sleep(SETTLE);
    assert_eq!(markers(&catalog_path).unwrap(), 1, "a failed hide keeps the marker");
    let before = runner.rounds();
    runner.scan(vec![c.clone()]);
    std::thread::sleep(SETTLE);
    assert_eq!(runner.rounds(), before, "a failed hide keeps the folder parked: the lane runs no round");
    runner.wake_removals();
    pg_testkit::wait_until(WAIT, || "the removal finished", || markers(&catalog_path).is_ok_and(|n| n == 0));
    pg_testkit::wait_until(
        WAIT,
        || "a round once the hide completed",
        || {
            runner.scan(vec![c.clone()]);
            runner.rounds() > before
        },
    );
    assert!(runner.stop(WAIT));
}

/// Two holds on one volume, a crop's (`Lanes::park`) and a removal's (`Lanes::park_owners`), both stand: the lane runs no
/// round until both are released (section 1, the overlapping parks).
#[test]
fn a_crop_park_and_a_removal_park_on_one_volume_both_hold_the_lane() {
    let (dir, catalog_path, a, _b) = two_folders("overlap_parks");
    let (runner, _quiet) =
        start(&dir, &catalog_path, Fake(vec![("a", disk(1))]), Arc::new(TestHooks::default())).unwrap();
    runner.scan(vec![a.clone()]);
    pg_testkit::wait_until(WAIT, || "the lane has run", || runner.rounds() >= 1 && runner.idle());
    let volumes = BTreeSet::from([a.volume()]);
    let crop = runner.lanes.park(&volumes).expect("the crop's park did not hold");
    let removal = runner
        .lanes
        .park_owners(&Volumes { volumes, all: false }, &Control::new())
        .expect("the removal's park did not hold");
    let before = runner.rounds();
    drop(crop);
    runner.scan(vec![a.clone()]);
    std::thread::sleep(SETTLE);
    assert_eq!(runner.rounds(), before, "the removal's hold stands once the crop's is released");
    drop(removal);
    pg_testkit::wait_until(
        WAIT,
        || "a round once both are released",
        || {
            runner.scan(vec![a.clone()]);
            runner.rounds() > before
        },
    );
    assert!(runner.stop(WAIT));
}

/// A removal begun after a lane's first round, with its folder's pictures catalogued and waiting to be imported: a round
/// the lane starts while the removal is held imports none of them (section 1, P1). The pictures are catalogued after the
/// first round, so nothing is waiting to be imported then.
#[test]
fn a_lane_in_a_round_is_not_quiescent_until_the_round_ends() {
    let (dir, catalog_path, _a) = folder_with_pictures("quiescent_round", 3, false);
    let hooks = Arc::new(TestHooks::default());
    let held = Arc::new(Gate::default());
    hold_first_round(&hooks, &held);
    let (runner, _quiet) = start(&dir, &catalog_path, Fake(vec![("a", disk(1))]), hooks).unwrap();
    let _release = Release(held.clone());
    pg_testkit::wait_until(WAIT, || "the lane's first round is held", || held.entered());
    assert!(!runner.quiescent(), "a lane in a round is not quiet");
    held.open();
    pg_testkit::wait_until(WAIT, || "the round ends and the job is quiet", || runner.quiescent());
    assert!(runner.stop(WAIT));
    // The runner holds the catalog's connections: they close with it, before the folder is removed.
    drop(runner);
    pg_testkit::remove_app_folder(&dir).unwrap();
}

#[test]
fn a_round_held_when_its_folder_is_removed_imports_none_of_it() {
    let (dir, catalog_path, a) = folder_with_pictures("p1_import", 20, false);
    // A second folder on `a`'s drive keeps the lane alive through the removal.
    add_folder(&dir, &catalog_path, "c");
    let c = location(&dir.join("c")).unwrap();
    let hooks = Arc::new(TestHooks::default());
    let hide = Arc::new(Gate::default());
    {
        let hide = hide.clone();
        hooks.on_hide(move |_| hide.enter());
    }
    let (runner, _quiet) = start(&dir, &catalog_path, Fake(vec![("a", disk(1)), ("c", disk(1))]), hooks).unwrap();
    let _hide_release = Release(hide.clone());
    pg_testkit::wait_until(WAIT, || "the lane has run its first round", || runner.rounds() >= 1 && runner.idle());
    let imports_before = runner.generation().imports;
    scan_into(&catalog_path, &a);
    let catalogued = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap().files_under(&a).unwrap();
    assert_eq!(catalogued.len(), 20, "the pictures are catalogued");
    let (path, volumes) = begin(&catalog_path, &a);
    runner.park_removal(&path, &volumes);
    runner.wake_removals();
    pg_testkit::wait_until(WAIT, || "the removal is held", || hide.entered());
    // A round of the lane now would import the pictures before they are hidden: the scan asks for one.
    runner.scan(vec![c]);
    std::thread::sleep(SETTLE);
    assert_eq!(
        runner.generation().imports,
        imports_before,
        "no picture of the removed folder was imported in the window before its hide"
    );
    hide.open();
    pg_testkit::wait_until(WAIT, || "the removal finished", || markers(&catalog_path).is_ok_and(|n| n == 0));
    assert!(runner.stop(WAIT));
}

/// A removal begun while a scan of its folder is held at the start of its round: the scan puts none of the folder's files
/// back, and at the end the folder is not a root and holds no file (the manual check, "remove a folder during a large
/// scan"). The folder is the only one on its drive, so its lane retires with the removal.
#[test]
fn a_removal_begun_during_a_scan_leaves_no_file_of_the_folder() {
    let (dir, catalog_path, a) = folder_with_pictures("remove_during_scan", 30, false);
    let hooks = Arc::new(TestHooks::default());
    let held = Arc::new(Gate::default());
    hold_first_round(&hooks, &held);
    let (runner, _quiet) = start(&dir, &catalog_path, Fake(vec![("a", disk(1))]), hooks).unwrap();
    let _release = Release(held.clone());
    runner.scan(vec![a.clone()]);
    pg_testkit::wait_until(WAIT, || "the scan's round is held", || held.entered());
    let (path, volumes) = begin(&catalog_path, &a);
    runner.park_removal(&path, &volumes);
    runner.wake_removals();
    std::thread::sleep(SETTLE);
    held.open();
    pg_testkit::wait_until(WAIT, || "the removal finished", || markers(&catalog_path).is_ok_and(|n| n == 0));
    let catalog = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
    assert!(catalog.files_under(&a).unwrap().is_empty(), "no file of the removed folder is left");
    assert!(catalog.root_id(&a).unwrap().is_none(), "the removed folder is no longer a root");
    assert!(runner.stop(WAIT));
}

/// A park holds only the lanes on its volume (D2): a removal of a folder on one volume is parked while a lane on another
/// volume keeps running its rounds. This needs a second real volume: `PG_TEST_OTHER_VOLUME` names a directory on it, and
/// without one, or with one that is not a real drive (a RAM disk, a file-backed virtual disk), the test is skipped, which
/// its output says. The drive policy refuses a virtual drive (`Refused(UnsupportedDrive)`), so the test would fail there.
#[test]
fn a_park_on_one_volume_leaves_a_lane_on_another_running() {
    let Some(other) = std::env::var_os(pg_testkit::inputs::OTHER_VOLUME).map(PathBuf::from) else {
        eprintln!("skipped: PG_TEST_OTHER_VOLUME names no directory on a second real volume");
        return;
    };
    if !matches!(pg_platform::drive::SystemDrives.of(&other), Ok(Drive { key: DriveKey::Disks(_), .. })) {
        eprintln!(
            "skipped: PG_TEST_OTHER_VOLUME names no directory on a second real volume (its drive is not a real disk)"
        );
        return;
    }
    let (dir, catalog_path, a) = folder_with_pictures("other_volume", 5, false);
    // The second folder lives on the other volume. Both are catalogued, so each lane's volume is known.
    let stamp = pg_platform::clock::unix_now_ms();
    let elsewhere = other.join(format!("pg-park-{}-{stamp}", std::process::id()));
    let b_dir = elsewhere.join("b");
    std::fs::create_dir_all(&b_dir).unwrap();
    let png = picture().unwrap();
    for i in 0..5 {
        std::fs::write(b_dir.join(format!("{i:05}.png")), &png).unwrap();
    }
    let b = location(&b_dir).unwrap();
    // A third folder on `a`'s drive: removing `a` must not retire its lane. The test is about two lanes on two volumes.
    add_folder(&dir, &catalog_path, "c");
    assert!(Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap().add_root(&b).unwrap());
    scan_into(&catalog_path, &a);
    scan_into(&catalog_path, &b);
    let volume_a = a.volume();
    assert_ne!(volume_a, b.volume(), "the second folder is on another volume");

    let seen_on_a = Arc::new(Mutex::new(Vec::<bool>::new()));
    let hooks = Arc::new(TestHooks::default());
    {
        let seen = seen_on_a.clone();
        hooks.on_round(move |volumes| {
            seen.lock().unwrap_or_else(PoisonError::into_inner).push(volumes.contains(volume_a));
        });
    }
    let held = Arc::new(Gate::default());
    {
        let held = held.clone();
        hooks.on_hide(move |_| held.enter());
    }
    let (runner, _quiet) =
        start(&dir, &catalog_path, Fake(vec![("a", disk(1)), ("c", disk(1)), ("b", disk(2))]), hooks).unwrap();
    let _release = Release(held.clone());
    // The lanes are idle before the park: a round admitted before it records its start after it, so only rounds the park
    // admits may be in the record.
    pg_testkit::wait_until(WAIT, || "the lanes have run", || runner.rounds() >= 1 && runner.idle());
    seen_on_a.lock().unwrap_or_else(PoisonError::into_inner).clear();
    let (path, volumes) = begin(&catalog_path, &a);
    runner.park_removal(&path, &volumes);
    runner.wake_removals();
    pg_testkit::wait_until(WAIT, || "the removal is held", || held.entered());
    runner.scan(vec![b]);
    pg_testkit::wait_until(
        WAIT,
        || "the lane on the other volume runs a round",
        || !seen_on_a.lock().unwrap_or_else(PoisonError::into_inner).is_empty(),
    );
    let seen = seen_on_a.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert!(seen.iter().all(|on_a| !on_a), "no round on the parked volume while the removal holds it: {seen:?}");
    held.open();
    pg_testkit::wait_until(WAIT, || "the removal finished", || markers(&catalog_path).is_ok_and(|n| n == 0));
    assert!(runner.stop(WAIT));
    std::fs::remove_dir_all(&elsewhere).expect("the test's folder is removed");
}

/// A removal begun while another's delete pass is held hides its files before that pass ends: the hide job does not wait for
/// the delete job (section 1). Folder `a`'s delete pass is held at its first batch; folder `b` is removed then, and its files
/// are hidden while `a`'s pass is still held, which keeps `a`'s marker until the pass is let on.
#[test]
fn a_removal_begun_during_a_delete_pass_is_hidden_before_that_pass_ends() {
    let (dir, catalog_path, a) = folder_with_pictures("hide_during_delete", 5, true);
    add_folder(&dir, &catalog_path, "b");
    let b = location(&dir.join("b")).unwrap();
    let png = picture().unwrap();
    for i in 0..3 {
        std::fs::write(dir.join("b").join(format!("{i:05}.png")), &png).unwrap();
    }
    scan_into(&catalog_path, &b);
    assert_eq!(
        Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap().files_under(&b).unwrap().len(),
        3,
        "b's pictures are catalogued"
    );
    // A third folder on the same drive keeps the lane alive through both removals.
    add_folder(&dir, &catalog_path, "c");
    let hooks = Arc::new(TestHooks::default());
    let held = Arc::new(Gate::default());
    {
        let held = held.clone();
        let first = AtomicBool::new(true);
        hooks.on_delete(move || {
            if first.swap(false, Ordering::SeqCst) {
                held.enter();
            }
        });
    }
    let drives = Fake(vec![("a", disk(1)), ("b", disk(1)), ("c", disk(1))]);
    let (runner, _quiet) = start(&dir, &catalog_path, drives, hooks).unwrap();
    let _release = Release(held.clone());
    let (path_a, volumes_a) = begin(&catalog_path, &a);
    runner.park_removal(&path_a, &volumes_a);
    runner.wake_removals();
    pg_testkit::wait_until(WAIT, || "a's delete pass is held", || held.entered());
    let (path_b, volumes_b) = begin(&catalog_path, &b);
    runner.park_removal(&path_b, &volumes_b);
    runner.wake_removals();
    pg_testkit::wait_until(
        WAIT,
        || "b's files are hidden while a's delete pass is held",
        || {
            Catalog::open(&catalog_path, PATH_RULES, Role::Keeper)
                .and_then(|c| c.files_under(&b))
                .is_ok_and(|ids| ids.is_empty())
        },
    );
    assert_eq!(markers(&catalog_path).unwrap(), 2, "a's removal is not finished while its delete pass is held");
    held.open();
    pg_testkit::wait_until(WAIT, || "both removals finished", || markers(&catalog_path).is_ok_and(|n| n == 0));
    assert!(runner.stop(WAIT));
}

/// The park's wait while an import runs: the time from the removal's park to the parked hook, which runs once the lanes'
/// rounds have ended. A measurement, not a check: `cargo test -p pg-library --lib -- --ignored park_wait --nocapture`.
#[test]
#[ignore = "a measurement: run with --ignored --nocapture"]
fn park_wait_under_an_import() {
    let (dir, catalog_path, a) = folder_with_pictures("park_wait", 3000, true);
    let hooks = Arc::new(TestHooks::default());
    let parked_at = Arc::new(Mutex::new(None::<Instant>));
    {
        let parked_at = parked_at.clone();
        hooks.on_parked(move |_| {
            // The first park is the one timed: a later park of the same removal keeps it.
            let mut first = parked_at.lock().unwrap_or_else(PoisonError::into_inner);
            if first.is_none() {
                *first = Some(Instant::now());
            }
            Ok(())
        });
    }
    let (runner, _quiet) = start(&dir, &catalog_path, Fake(vec![("a", disk(1))]), hooks).unwrap();
    pg_testkit::wait_until(WAIT, || "the import is running", || !runner.idle());
    let imports_at_begin = runner.generation().imports;
    let (path, volumes) = begin(&catalog_path, &a);
    let busy_at_park = !runner.idle();
    let began = Instant::now();
    runner.park_removal(&path, &volumes);
    runner.wake_removals();
    pg_testkit::wait_until(
        WAIT,
        || "the removal is parked",
        || parked_at.lock().unwrap_or_else(PoisonError::into_inner).is_some(),
    );
    let parked = parked_at.lock().unwrap_or_else(PoisonError::into_inner).unwrap_or(began);
    println!(
        "park wait under an import of 3000 pictures (busy when the removal began: {busy_at_park}, imports done: \
         {imports_at_begin}): {:?}",
        parked.saturating_duration_since(began)
    );
    pg_testkit::wait_until(WAIT, || "the removal finished", || markers(&catalog_path).is_ok_and(|n| n == 0));
    assert!(runner.stop(WAIT));
}
