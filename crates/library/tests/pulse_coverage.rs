//! Instrumentation coverage (Verification 3 of the logging plan, in git history up to 4edbffab): the long loops and the threads the passes
//! spawn, run on a scratch catalog and read through `pg_span`'s pulses. A bump on a thread must resolve to the pass span
//! the thread was spawned in: the thread enters it (`pg_span::adopt`, or its own span inside it).
//!
//! The attribution is read by [`Frames`]: a subscriber that keeps each thread's frames through `Pulse::with_frames`, as the
//! app's subscriber does, and records the spans each thread enters. It is this binary's global subscriber (no test here
//! installs another), so the spans of every thread are seen. A thread's pulse is read from `pg_span::snapshot` while it
//! lives, and from the exit hook when it ends (the spawned workers end inside the pass, so the hook is what sees them).
//! The tests run one at a time (a gate held for each test's length), and each reads the threads that moved in its window.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};
use std::time::Duration;

use common::{Result, opts, scanned};
use pg_catalog::{Catalog, PASS_BATCH};
use pg_import::pairs::{CACHE, Settings};
use pg_jobs::control::Control;
use pg_jobs::service::Service;
use pg_span::Pulse;
use tracing::level_filters::LevelFilter;
use tracing::span::{Attributes, Record};
use tracing::{Event, Id, Metadata, Subscriber};
use tracing_core::span::Current;

/// Each span's metadata (its name) and its parent's id, by the id the subscriber gave it.
static NAMES: Mutex<BTreeMap<u64, (&'static Metadata<'static>, Option<u64>)>> = Mutex::new(BTreeMap::new());
/// The span ids each thread entered, by its pulse's serial.
static ENTERED: Mutex<BTreeMap<u64, BTreeSet<u64>>> = Mutex::new(BTreeMap::new());
/// Each thread's loop progress when it ended, by its serial (written by the exit hook).
static EXITED: Mutex<BTreeMap<u64, u64>> = Mutex::new(BTreeMap::new());
/// The next span id; ids start at 1, since `Id` cannot be 0.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// The gate: one test at a time.
static GATE: Mutex<()> = Mutex::new(());
static INSTALLED: Once = Once::new();

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

thread_local! {
    /// The spans entered on this thread, innermost last: what `tracing::Span::current()` reports here.
    static STACK: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The subscriber: each span entered on a thread is pushed onto that thread's frames (and its own stack, which is what
/// `Span::current` reads) and recorded against the thread's serial.
struct Frames;

impl Subscriber for Frames {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::TRACE)
    }

    fn new_span(&self, span: &Attributes<'_>) -> Id {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        // A contextual span's parent is the span entered on this thread; an explicit one is the id it was given.
        let parent = if span.is_contextual() {
            STACK.try_with(|stack| stack.borrow().last().copied()).ok().flatten()
        } else {
            span.parent().map(|parent| parent.into_u64())
        };
        assert!(lock(&NAMES).insert(id, (span.metadata(), parent)).is_none(), "a span id is never reused");
        Id::from_u64(id)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {}

    fn enter(&self, span: &Id) {
        let id = span.into_u64();
        // Past the thread's teardown there is no stack to push on, and `current_span` then reports none: nothing to do.
        STACK.try_with(|stack| stack.borrow_mut().push(id)).unwrap_or_default();
        let Some(pulse) = pg_span::current() else { return };
        lock(&ENTERED).entry(pulse.serial()).or_default().extend([id]);
        pulse.with_frames(|frames| frames.push(id));
    }

    fn exit(&self, span: &Id) {
        let id = span.into_u64();
        // Past the thread's teardown there is no stack, so there is no entry to remove.
        STACK
            .try_with(|stack| {
                let mut stack = stack.borrow_mut();
                if let Some(at) = stack.iter().rposition(|entered| *entered == id) {
                    // The removal is the effect: the entry leaves the stack, and its value is not needed.
                    drop(stack.drain(at..=at));
                }
            })
            .unwrap_or_default();
        let Some(pulse) = pg_span::current() else { return };
        pulse.with_frames(|frames| {
            if let Some(at) = frames.iter().rposition(|frame| *frame == id) {
                // The removal is the effect: the frame leaves the stack, and its value is not needed.
                drop(frames.drain(at..=at));
            }
        });
    }

    fn current_span(&self) -> Current {
        let top = STACK.try_with(|stack| stack.borrow().last().copied()).ok().flatten();
        let meta = top.and_then(|id| lock(&NAMES).get(&id).map(|(meta, _)| (id, *meta)));
        match meta {
            Some((id, meta)) => Current::new(Id::from_u64(id), meta),
            None => Current::none(),
        }
    }
}

/// Called once for each thread's pulse as the thread ends: its final loop progress.
fn exited(pulse: &Pulse) {
    *lock(&EXITED).entry(pulse.serial()).or_default() = pulse.loop_progress();
}

/// Installs the subscriber and the exit hook, once for this binary.
fn install() {
    INSTALLED.call_once(|| {
        pg_span::set_exit_hook(exited);
        install_subscriber();
    });
}

/// Makes the test subscriber the process's global default. A second global default in this binary is a setup error, so
/// that is a panic.
#[expect(clippy::expect_used, reason = "a second global subscriber in this binary is a setup error")]
fn install_subscriber() {
    tracing::subscriber::set_global_default(Frames).expect("this binary installs no other subscriber");
}

/// Takes the gate for a test's whole length, and installs the subscriber.
fn gate() -> MutexGuard<'static, ()> {
    install();
    lock(&GATE)
}

/// Every live thread's loop progress now, by serial.
fn progress() -> BTreeMap<u64, u64> {
    pg_span::snapshot().iter().map(|pulse| (pulse.serial(), pulse.loop_progress())).collect()
}

/// A window: the threads that move between its opening and the read are the ones it reports. The test holds the gate in
/// its first local (`let _gate = gate();`), so the gate is released after the test's other locals, catalogs included, have
/// dropped: a drop that still moves a pulse is not read by the next test's window.
struct Window {
    /// Each pulse live when the window opened, by serial, with its progress then.
    before: BTreeMap<u64, u64>,
    /// The calling thread's serial.
    me: u64,
    /// The serial of a pulse made as the window opened: a pulse made later has a larger serial. A pulse that was not live
    /// at the opening but has a smaller serial is an earlier thread still tearing down, whose movement is before the window.
    base: u64,
}

/// Opens the window: the calling thread's serial, and every thread's progress as it stands (so the setup the test ran
/// before this is not in it).
fn open() -> Window {
    // A fresh thread's pulse: serials are handed out in order, so every pulse made before this has a smaller one.
    let base = std::thread::spawn(|| pg_span::current().map_or(0, |pulse| pulse.serial())).join().unwrap_or(0);
    lock(&EXITED).clear();
    let me = pg_span::current().map_or(0, |pulse| pulse.serial());
    Window { before: progress(), me, base }
}

impl Window {
    /// The other threads that moved in the window, with the progress each made in it: a pulse live at the opening moved by
    /// what it gained; a pulse made since has its whole progress.
    fn movers(&self) -> Vec<(u64, u64)> {
        let mut now = progress();
        now.extend(lock(&EXITED).iter().map(|(serial, value)| (*serial, *value)));
        now.into_iter()
            .filter(|(serial, _)| *serial != self.me)
            .filter_map(|(serial, value)| match self.before.get(&serial) {
                Some(before) => (value > *before).then_some((serial, value - before)),
                None => (serial > self.base && value > 0).then_some((serial, value)),
            })
            .collect()
    }

    /// The movers that resolve to no span called `pass`, each with its progress and the names of the spans it entered. A
    /// span resolves to `pass` when `pass` is the span itself or one of its ancestors (the tree pg-log credits along).
    fn unattributed(&self, pass: &str) -> Vec<String> {
        let movers = self.movers();
        let names = lock(&NAMES);
        let entered = lock(&ENTERED);
        // Whether the span `id` is `pass` or is inside it (its parents, up the tree).
        let inside = |mut id: Option<u64>| {
            let mut steps = 0;
            while let Some(at) = id {
                let Some((meta, parent)) = names.get(&at) else { return false };
                if meta.name() == pass {
                    return true;
                }
                steps += 1;
                if steps > 64 {
                    return false;
                }
                id = *parent;
            }
            false
        };
        movers
            .into_iter()
            .filter_map(|(serial, progress)| {
                let ids: Vec<u64> = entered.get(&serial).map(|ids| ids.iter().copied().collect()).unwrap_or_default();
                let spans: Vec<&str> = ids.iter().filter_map(|id| names.get(id).map(|(m, _)| m.name())).collect();
                let attributed = ids.iter().any(|id| inside(Some(*id)));
                (!attributed).then(|| format!("serial {serial} progress {progress} entered {spans:?}"))
            })
            .collect()
    }
}

/// A run folder whose `images` folder `write` fills, with its catalog beside it, not yet scanned: the catalog, the
/// run's control and the folder.
fn unscanned(prefix: &str, write: impl FnOnce(&Path) -> Result<()>) -> Result<(Catalog, Control, PathBuf)> {
    let dir = pg_testkit::run_folder("scratch_library", prefix)?;
    let images = dir.join("images");
    std::fs::create_dir_all(&images)?;
    write(&images)?;
    let c = Catalog::prepare(&dir.join("catalog.sqlite"), pg_library::versions(), pg_platform::native::PATH_RULES)?;
    let root = common::location(&images)?;
    if !c.add_root(&root)? {
        return Err("the images folder is already a root".into());
    }
    Ok((c, Control::new(), dir))
}

/// The root of a run folder's `images`.
fn images_root(dir: &Path) -> Result<pg_model::location::Location> {
    common::location(&dir.join("images"))
}

/// Two pictures that pair (the same) and one that does not, as the pairing tests use them: scanned, imported and hashed.
fn hashed_pictures(prefix: &str) -> Result<(Catalog, Control, PathBuf)> {
    let png = pg_codec::fixtures::Encoding::Png;
    let same = pg_codec::fixtures::encode(96, 80, &pg_testkit::textured_rgb(96, 80), png)?;
    let other = pg_codec::fixtures::encode(96, 80, &pg_testkit::other_rgb(96, 80), png)?;
    let (mut c, ctl, dir) = scanned(prefix, |images| {
        std::fs::write(images.join("a.png"), &same)?;
        std::fs::write(images.join("b.png"), &same)?;
        Ok(std::fs::write(images.join("c.png"), &other)?)
    })?;
    let roots = common::roots(&c);
    // The passes complete: the tests that use these pictures check the rows the passes leave.
    let imported = pg_import::import(&mut c, &common::mounts(), &opts(), &roots, &ctl)?;
    if !imported.complete {
        return Err("the import does not complete".into());
    }
    let hashed = pg_import::hashes::hash(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl)?;
    if !hashed.complete {
        return Err("the hashes do not complete".into());
    }
    Ok((c, ctl, dir))
}

/// A small picture's bytes, for the tests that write many files.
fn tiny_picture() -> Result<Vec<u8>> {
    Ok(pg_codec::fixtures::encode(8, 8, &pg_testkit::textured_rgb(8, 8), pg_codec::fixtures::Encoding::Png)?)
}

/// The import's store, batch by batch: `still_wanted` is asked on the writer's thread after each batch is stored, so the
/// writer's pulse read there moves between batches. The number of batches the writer is handed depends on its timing (a
/// busy writer keeps the next batch to grow), so the test asserts strictly increasing samples, one per batch handed over.
#[test]
fn the_import_store_moves_the_writers_pulse_once_per_batch() {
    let _gate = gate();
    let files = 2 * PASS_BATCH + 1;
    let tiny = tiny_picture().expect("a picture");
    let (mut c, ctl, dir) = unscanned("pulse-store", |images| {
        for i in 0..files {
            std::fs::write(images.join(format!("p{i:05}.png")), &tiny)?;
        }
        Ok(())
    })
    .expect("the folder");
    let root = images_root(&dir).expect("the root");
    assert!(pg_scan::scan(&mut c, &root, &common::mounts(), &ctl).expect("the scan").complete, "the scan completes");
    let samples = Mutex::new(Vec::new());
    let sample = || {
        if let Some(pulse) = pg_span::current() {
            lock(&samples).push(pulse.loop_progress());
        }
        true
    };
    let roots = common::roots(&c);
    let stats = pg_import::import_while(&mut c, &common::mounts(), &opts(), &roots, &sample, &ctl).expect("the import");
    assert_eq!(stats.files, files, "every file was stored");
    let samples = lock(&samples).clone();
    assert!(!samples.is_empty(), "the writer's batches were sampled");
    assert!(samples.windows(2).all(|pair| pair[0] < pair[1]), "strictly increasing per batch: {samples:?}");
}

/// The pairs' write: each write transaction is one batch on the calling thread (`write_slice`), and each bumps its pulse,
/// so a pass that writes one picture per batch moves the calling thread's pulse by at least one per picture paired.
/// (The writes are on this thread, so its pulse is read before and after the pass.)
#[test]
fn the_pairs_writes_move_the_pulse_once_per_batch() {
    let _gate = gate();
    let (mut c, ctl, _dir) = hashed_pictures("pulse-pairs-store").expect("the pictures");
    let me = pg_span::current().expect("the test thread has a pulse");
    let before = me.loop_progress();
    let settings = Settings { write: 1, ..Settings::default() };
    let stats = pg_import::pairs::pair_with(&mut c, &opts(), settings, &ctl).expect("the pairing");
    let after = me.loop_progress();
    assert!(stats.complete && stats.files >= 2, "{stats:?}");
    let batches = u64::try_from(stats.files).expect("a count");
    assert!(after >= before + batches, "one write per picture: {before} -> {after} for {batches} batches");
}

/// The import pipeline's reader, worker and writer threads (`pipeline-rdN`, `pipeline-wkN`, `pipeline-write`, spawned by
/// `pg_jobs::pipeline`) adopt the pass that runs them: every thread that moves during the import is inside its span,
/// `import.run` (`pass.import` is the lane's, which this direct call has none of).
#[test]
fn the_import_pipeline_threads_resolve_to_the_import_pass() {
    let _gate = gate();
    let png = tiny_picture().expect("a picture");
    let (mut c, ctl, _dir) = scanned("pulse-pipeline", |images| {
        for i in 0..3 {
            std::fs::write(images.join(format!("p{i}.png")), &png)?;
        }
        Ok(())
    })
    .expect("the folder");
    let window = open();
    let roots = common::roots(&c);
    let imported =
        pg_import::import_while(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl).expect("the import");
    assert!(imported.complete, "nothing asks the import to stop");
    assert!(!window.movers().is_empty(), "the pipeline's threads moved");
    let lost = window.unattributed("import.run");
    assert!(lost.is_empty(), "threads that moved outside import.run: (serial, progress) {lost:?}");
}

/// The parts of `pairing_work_split` (`pair-load-k`, in `catalog::work`) each adopt the span their caller is in, and their
/// rows move their pulses: those pulses resolve to the pairing span.
#[test]
fn a_bump_on_a_scan_part_thread_resolves_to_the_pairing_pass() {
    let _gate = gate();
    let (c, _ctl, _dir) = hashed_pictures("pulse-scan-part").expect("the pictures");
    let window = open();
    let span = pg_span::pg_span!(tracing::Level::INFO, "pass.pairing", pass = "pairing");
    let entered = span.enter();
    let work = c.reader(CACHE).expect("a reader").pairing_work_split(2, &|| {}).expect("the split scan");
    drop(entered);
    assert!(work.owed.iter().any(|owed| *owed), "the pictures are owed their pairs");
    assert!(!window.movers().is_empty(), "the parts moved their pulses");
    let lost = window.unattributed("pass.pairing");
    assert!(lost.is_empty(), "parts that moved outside pass.pairing: (serial, progress) {lost:?}");
}

/// The pairs join (`pg_dedup::join`) runs its members on threads spawned inside the `pair-join-k` thread, which is
/// adopted into `pairing.run` (`pairs::spawn_named`); the members and the store's threads (`dedup-k-team`,
/// `dedup-k-store`) adopt the span they were spawned in, so every bump of the join resolves to the pass.
#[test]
fn the_pairs_join_threads_resolve_to_the_pairing_pass() {
    let _gate = gate();
    let (mut c, ctl, _dir) = hashed_pictures("pulse-pairs-join").expect("the pictures");
    let window = open();
    let paired = pg_import::pairs::pair(&mut c, &opts(), &ctl).expect("the pairing");
    assert!(paired.complete, "nothing asks the pairing to stop");
    assert!(!window.movers().is_empty(), "the join's threads moved");
    let lost = window.unattributed("pairing.run");
    assert!(lost.is_empty(), "threads that moved outside pairing.run: (serial, progress) {lost:?}");
}

/// The walk's workers (`scan-worker-N`, spawned in `walk_leased`) list folders ahead of the walk, and tick as they list.
/// Forty folders give them work. They adopt the walk's span (`scan.walk`), so every bump resolves to the scan's own span,
/// `scan.root` (`pass.scan` is the lane's, which this direct call has none of, as for the import above).
#[test]
fn a_bump_on_a_scan_worker_resolves_to_the_scan_pass() {
    let _gate = gate();
    let (mut c, ctl, dir) = unscanned("pulse-scan-worker", |images| {
        let png = tiny_picture()?;
        for i in 0..40 {
            let folder = images.join(format!("f{i:02}"));
            std::fs::create_dir_all(&folder)?;
            std::fs::write(folder.join("a.png"), &png)?;
        }
        Ok(())
    })
    .expect("the folders");
    let root = images_root(&dir).expect("the root");
    let window = open();
    assert!(pg_scan::scan(&mut c, &root, &common::mounts(), &ctl).expect("the scan").complete, "the scan completes");
    assert!(!window.movers().is_empty(), "the walk's workers listed folders and moved");
    let lost = window.unattributed("scan.root");
    assert!(lost.is_empty(), "threads that moved outside scan.root: (serial, progress) {lost:?}");
}

/// A service thread (`pg_jobs::service`, which the lanes run their rounds on) runs in the resident span it is given, a
/// root: a bump in its body resolves to that span, and not to the span its creator was in, which the service would
/// otherwise keep open for its whole life. The thread and its span are the service's; the body is the test's.
#[test]
fn a_bump_on_a_service_thread_resolves_to_its_own_span_not_its_creators() {
    let _gate = gate();
    let window = open();
    let creator = pg_span::pg_span!(tracing::Level::INFO, "pass.service-creator");
    let entered = creator.enter();
    let resident = pg_span::resident!("service.coverage-test");
    let service = Service::start("service-test", resident, |_waker| pg_span::tick()).expect("the service starts");
    drop(entered);
    assert!(service.stop_within(Duration::from_secs(30)), "the service's body ends");
    assert!(!window.movers().is_empty(), "the service's body moved its pulse");
    let lost = window.unattributed("service.coverage-test");
    assert!(lost.is_empty(), "threads that moved outside service.coverage-test: (serial, progress) {lost:?}");
    let in_creator = window.movers().len() - window.unattributed("pass.service-creator").len();
    assert_eq!(in_creator, 0, "the service's body moved inside its creator's span");
}
