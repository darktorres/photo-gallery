//! The write-back queue's prober: checks the library folders and folders that parked jobs wait on (`catalog`'s
//! `queue::park`), and applies the answers there.
//!
//! Each probe runs on a thread of its own, so a probe that hangs (a share that stopped answering) holds only its own
//! answer. A pass never waits for a probe: a probe still running at [`PROBE_WAIT`] is taken as away (its target is parked
//! as away, which is not an attempt), and it stays in flight until it answers, so its target is not started again meanwhile.
//! At most [`MAX_FLIGHTS`] probes are in flight, so a share that hangs for every probe cannot add a thread per probe.
//!
//! A pass does two things. It always applies the answers that came in, and the probes past their deadline (a wake for an
//! answer comes at once). It starts the probes that are due, at most once per [`START_EVERY`]: a folder is probed only
//! under a library folder that is present, and a drive that shows nothing is answered without a probe ([`absent_answer`]).
//! The writer waits until the next thing to do ([`wait_for`]), so it is woken by an answer, a deadline or a due time.
//!
//! Each pass takes its clock from its caller, twice: the writer's [`Instant`] (the probes' deadlines, the start pace) and
//! Unix seconds (the schedule in the catalog). So a test drives the schedule with its own clock.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use pg_catalog::Catalog;
use pg_catalog::queue::{Answer, RECHECK_HORIZON_SECS};
use pg_jobs::service::Notifier;
use pg_model::ids::{FolderId, RootId};
use pg_model::location::Location;
use pg_platform::mounts::{MountTable, Status};
use pg_platform::names::disk_path;

use crate::error::{Error, Result};

/// How long a probe may take before it is taken as away. A share slower than this is parked, not counted as an attempt.
pub(crate) const PROBE_WAIT: Duration = Duration::from_secs(5);
/// The most probes in flight at once, library folders and folders together.
pub(crate) const MAX_FLIGHTS: usize = 16;
/// How often the start step runs: the probes that are due are started at most this often.
pub(crate) const START_EVERY: Duration = Duration::from_secs(5);

/// What a probe checks: a library folder, or a folder with parked jobs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Target {
    /// A library folder (`roots.id`).
    Root(RootId),
    /// A folder (`folders.id`).
    Folder(FolderId),
}

/// The check itself: whether the path is there now. The writer uses [`is_there`].
pub(crate) type Probe = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// A probe that has started and not answered.
struct Flight {
    /// When it started, in Unix seconds: its answer is as of then.
    started: i64,
    /// When it started, on the writer's clock: its deadline is this plus [`PROBE_WAIT`].
    started_at: Instant,
    /// The volume its path is on: a probe answered absent is offline when the volume is not connected.
    volume: u64,
    /// Set when it was taken as away at its deadline: it is still in flight until its answer comes.
    timed_out: bool,
}

/// One pass's sources and clocks: the catalog, the drives' table, the writer's notifier, and the time of the pass.
struct Pass<'a> {
    catalog: &'a Catalog,
    table: &'a MountTable,
    notifier: &'a Notifier,
    /// The writer's clock: the probes' deadlines and the start pace are on it.
    at: Instant,
    /// Unix seconds: the schedule's clock.
    now: i64,
}

/// The prober: the probes in flight, and the channel their answers come back on.
pub(crate) struct Prober {
    probe: Probe,
    answers: Sender<(Target, bool)>,
    received: Receiver<(Target, bool)>,
    flights: BTreeMap<Target, Flight>,
    /// The start step runs at or after this time.
    next_start: Instant,
}

/// Whether the disk path is there (a folder, for a library folder or a folder with parked jobs).
pub(crate) fn is_there(path: &Path) -> bool {
    path.is_dir()
}

/// The answer for a folder that is not there, or not checked, on `volume`: away when its drive is connected, offline when
/// it is not (or has no usable mount: a probe of it could not reach the disk).
pub(crate) fn absent_answer(table: &MountTable, volume: u64) -> Answer {
    match table.status_of(volume) {
        Status::Online => Answer::Away,
        Status::Offline | Status::Unavailable => Answer::Offline,
    }
}

/// The answer of a probe: there, or absent on its volume ([`absent_answer`]).
fn answer_of(present: bool, volume: u64, table: &MountTable) -> Answer {
    if present { Answer::Present } else { absent_answer(table, volume) }
}

/// Applies `answer` for `target` to the catalog, as of `as_of` (Unix seconds).
fn apply_answer(catalog: &Catalog, target: Target, answer: Answer, as_of: i64) -> Result<()> {
    match target {
        Target::Root(root) => catalog.root_answer(root, answer, as_of)?,
        Target::Folder(folder) => catalog.folder_answer(folder, answer, as_of)?,
    }
    Ok(())
}

impl Prober {
    /// A prober that checks the disk.
    pub(crate) fn new() -> Prober {
        Prober::with_probe(Arc::new(is_there))
    }

    /// A prober that checks with `probe` (the tests': a probe that counts, or that hangs).
    pub(crate) fn with_probe(probe: Probe) -> Prober {
        let (answers, received) = channel();
        Prober { probe, answers, received, flights: BTreeMap::new(), next_start: Instant::now() }
    }

    /// One pass at `at` (the writer's clock) and `now` (Unix seconds). Applies the answers that came in and the probes past
    /// their deadline; then, when the start pace is due, starts the probes that are due. Never waits for a probe.
    pub(crate) fn tick(
        &mut self,
        catalog: &Catalog,
        table: &MountTable,
        notifier: &Notifier,
        at: Instant,
        now: i64,
    ) -> Result<()> {
        let pass = Pass { catalog, table, notifier, at, now };
        self.apply(&pass)?;
        if at >= self.next_start {
            self.next_start = at + START_EVERY;
            self.start_due(&pass)?;
        }
        Ok(())
    }

    /// How long the writer may wait after a pass at `at` (Unix seconds `now`), given the catalog's next probe time: see
    /// [`wait_for`]. `cap` bounds the wait (a clock that jumps back must not sleep far too long).
    pub(crate) fn wait(&self, next_probe: Option<i64>, at: Instant, now: i64, cap: Duration) -> Option<Duration> {
        let deadlines = self.flights.values().filter(|f| !f.timed_out).map(|f| f.started_at + PROBE_WAIT);
        wait_for(next_probe, deadlines, self.next_start, at, now, cap)
    }

    /// Applies the answers that came in, each as of the time its probe started (one taken as away at its deadline is
    /// applied as of now), then takes the probes past [`PROBE_WAIT`] as away. Each of those stays in flight until its
    /// answer, so it is not started again meanwhile.
    fn apply(&mut self, pass: &Pass<'_>) -> Result<()> {
        while let Ok((target, present)) = self.received.try_recv() {
            let Some(flight) = self.flights.remove(&target) else { continue };
            let as_of = if flight.timed_out { pass.now } else { flight.started };
            apply_answer(pass.catalog, target, answer_of(present, flight.volume, pass.table), as_of)?;
        }
        let late: Vec<Target> = self
            .flights
            .iter()
            .filter(|(_, flight)| !flight.timed_out && pass.at >= flight.started_at + PROBE_WAIT)
            .map(|(target, _)| *target)
            .collect();
        for target in late {
            if let Some(flight) = self.flights.get_mut(&target) {
                flight.timed_out = true;
            }
            apply_answer(pass.catalog, target, Answer::Away, pass.now)?;
        }
        Ok(())
    }

    /// Starts the probes that are due, at most [`MAX_FLIGHTS`] in flight in all: the library folders first, then the
    /// folders under the present ones. A target already in flight is not started again.
    fn start_due(&mut self, pass: &Pass<'_>) -> Result<()> {
        let mut budget = MAX_FLIGHTS.saturating_sub(self.flights.len());
        if budget == 0 {
            return Ok(());
        }
        for root in pass.catalog.parked_roots_due(pass.now, budget + self.flights.len())? {
            if budget == 0 {
                return Ok(());
            }
            let target = Target::Root(root.root);
            if self.flights.contains_key(&target) {
                continue;
            }
            self.check(pass, target, &root.location)?;
            budget -= 1;
        }
        for root in pass.catalog.parked_roots_present()? {
            for folder in pass.catalog.parked_folders_due(root.root, pass.now, budget + self.flights.len())? {
                if budget == 0 {
                    return Ok(());
                }
                let target = Target::Folder(folder.folder);
                if self.flights.contains_key(&target) {
                    continue;
                }
                self.check(pass, target, &folder.location)?;
                budget -= 1;
            }
        }
        Ok(())
    }

    /// Checks one target at its disk path, when its drive shows that place; a drive that shows nothing answers without a
    /// probe ([`absent_answer`]).
    fn check(&mut self, pass: &Pass<'_>, target: Target, location: &Location) -> Result<()> {
        let volume = location.volume();
        match pass.table.full(location) {
            Some(full) => {
                let path = disk_path(pass.catalog.rules(), &full);
                self.start(pass, target, path, volume)?;
            }
            None => apply_answer(pass.catalog, target, absent_answer(pass.table, volume), pass.now)?,
        }
        Ok(())
    }

    /// Starts the probe of `target` at `path` (its disk path), on `volume`, at the pass's time. The probe wakes the writer
    /// when it answers. A thread that can't be started is a failure recorded, and the target stays due for the next start.
    /// A target already in flight is an error: `start_due` never starts one.
    fn start(&mut self, pass: &Pass<'_>, target: Target, path: PathBuf, volume: u64) -> Result<()> {
        let probe = self.probe.clone();
        let answers = self.answers.clone();
        let notifier = pass.notifier.clone();
        let spawned = std::thread::Builder::new().name("write-probe".into()).spawn(move || {
            // Registers this thread's pulse, so a probe stuck on a sleeping drive is listed by the watchdog.
            pg_span::tick();
            let present = probe(&path);
            // The writer may be gone by then: the answer has nowhere to go, and nothing is lost by it.
            if answers.send((target, present)).is_err() {
                tracing::debug!("a probe answered after the writer stopped listening");
            }
            notifier.wake_by("writeback.probe_answered");
        });
        match spawned {
            Ok(_) => {
                let flight = Flight { started: pass.now, started_at: pass.at, volume, timed_out: false };
                // `start_due` skips a target in flight, so the target is new here: a flight it replaced would be lost.
                if self.flights.insert(target, flight).is_some() {
                    return Err(Error::invalid("a probe started for a target already in flight"));
                }
            }
            Err(e) => pg_platform::diag::failure("probe_not_started", &e.to_string()),
        }
        Ok(())
    }

    /// The number of probes in flight (started, not answered). Read by the tests.
    #[cfg(test)]
    pub(crate) fn in_flight(&self) -> usize {
        self.flights.len()
    }
}

impl Default for Prober {
    fn default() -> Prober {
        Prober::new()
    }
}

/// How long the writer waits, from `at` (its clock) and `now` (Unix seconds): until the earliest of the probes' deadlines
/// (`deadlines`, in flight and not taken as away), the catalog's next probe (`next_probe`, the earliest due time), and
/// the start step (`next_start`), and never longer than `cap`. `None` when nothing is in flight and nothing is parked to
/// probe: the writer then waits for a wake alone.
///
/// A probe due now, or due further ahead than the horizon (a clock that went back), waits for the start step: a due row
/// never gives a zero wait, since the start step's pace is the floor. A time still ahead waits until it comes.
pub(crate) fn wait_for(
    next_probe: Option<i64>,
    deadlines: impl Iterator<Item = Instant>,
    next_start: Instant,
    at: Instant,
    now: i64,
    cap: Duration,
) -> Option<Duration> {
    let mut wake: Option<Instant> = None;
    let mut want = |when: Instant| wake = Some(wake.map_or(when, |earliest| earliest.min(when)));
    for deadline in deadlines {
        want(deadline);
    }
    if let Some(due) = next_probe {
        if due <= now || due > now.saturating_add(RECHECK_HORIZON_SECS) {
            want(next_start);
        } else {
            want(at + Duration::from_secs(u64::try_from(due - now).unwrap_or(0)));
        }
    }
    let wake = wake?;
    Some(wake.saturating_duration_since(at).min(cap))
}

/// The drives the writer's tests are on: the test drive `D:` (serial `D`, the catalog's volume) mounted at its root, under the
/// host's rules (`D:\` on Windows, `/` elsewhere). The probes the tests run are fakes, so no disk is read.
#[cfg(test)]
pub(crate) fn drive_d() -> MountTable {
    use pg_platform::mounts::{Mount, MountPoint};
    let rules = pg_platform::native::PATH_RULES;
    let root = rules.parse(if cfg!(windows) { r"D:\" } else { "/" }).expect("a root is a path");
    let mount = Mount {
        volume: u64::from(b'D'),
        label: String::new(),
        guid_path: String::new(),
        points: vec![MountPoint::whole(root)],
    };
    MountTable::new(rules, vec![mount])
}

// The tests run on every platform: the catalog is on the host's rules, its drive `D:` is the one `drive_d` mounts, and a
// probe is a fake that tells a library folder's disk path (the volume's root, with no file name) from a folder's. A plain
// `cfg(test)` ancestor is what makes the test code exempt from the panic-freedom lints (clippy.toml).
#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use pg_catalog::queue::ROOT_PRESENT;
    use pg_jobs::service::{Service, Woke};
    use pg_platform::native::PATH_RULES;

    use super::*;

    /// A catalog file in a run folder, with the library folder `D:` (id 1), the folder `D:\p` (id 1, its own mid), and
    /// `folders` more folders under it (ids from 2), each parked under `D:` with `recheck_at` `recheck`. The library
    /// folder's row is `present` or not. The catalog is made by `prepare`, and its parked rows are written by the catalog's
    /// test fixture (the write-back has no SQLite access of its own).
    fn parked_tree(name: &str, folders: i64, present: bool, recheck: i64) -> Catalog {
        let dir = pg_testkit::run_folder("scratch_writeback", name).unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, pg_catalog::Versions::current(), PATH_RULES).unwrap());
        let state = if present { ROOT_PRESENT } else { 1 };
        pg_catalog::fixture::state::park_tree_on_disk(&path, folders, state, recheck).unwrap();
        Catalog::open(&path, PATH_RULES, pg_catalog::Role::Pool).unwrap()
    }

    /// The mounts the tests' catalog is on: [`drive_d`].
    fn on_d() -> MountTable {
        drive_d()
    }

    /// The probes the tests count: each probe, on its own thread, records the path it checked. The tests read how many.
    #[derive(Default)]
    struct Count(Mutex<Vec<PathBuf>>);

    impl Count {
        fn bump(&self, path: &Path) {
            self.0.lock().unwrap().push(path.to_path_buf());
        }

        fn get(&self) -> usize {
            self.0.lock().unwrap().len()
        }
    }

    /// A probe that counts its checks by kind (a folder's disk path has a file name, a library folder's, the volume's root,
    /// has none), and answers `root_there` for a library folder and `folder_there` for a folder.
    fn counting(root_there: bool, folder_there: bool) -> (Probe, Arc<Count>, Arc<Count>) {
        let (roots, folders) = (Arc::new(Count::default()), Arc::new(Count::default()));
        let (r, f) = (roots.clone(), folders.clone());
        let probe: Probe = Arc::new(move |path: &Path| {
            if path.file_name().is_some() {
                f.bump(path);
                folder_there
            } else {
                r.bump(path);
                root_there
            }
        });
        (probe, roots, folders)
    }

    /// Waits until the probes in flight have answered and their answers are applied (the probes are threads). It repeats
    /// the pass at `when` and `now`: a pass applies what came in, and at a time a pass has started probes, or one short of
    /// the pace after it, it starts none. The schedule itself runs on the clock the tests pass.
    fn let_answer(prober: &mut Prober, c: &Catalog, notifier: &Notifier, when: Instant, now: i64) {
        pg_testkit::wait_until(
            Duration::from_secs(60),
            || "the probes to answer",
            || {
                prober.tick(c, &on_d(), notifier, when, now).unwrap();
                prober.in_flight() == 0
            },
        );
    }

    /// The writer's clock for a test: `base` plus `secs` (the schedule runs on the test's own Unix seconds).
    fn at(base: Instant, secs: i64) -> Instant {
        base + Duration::from_secs(u64::try_from(secs).unwrap_or(0))
    }

    /// A notifier of a service whose body only waits: the stand-in for the writer's waker.
    fn notifier() -> (Service, Notifier) {
        let (tx, rx) = channel();
        let service = Service::start("prober-test", pg_span::resident!("service.test"), move |waker| {
            tx.send(waker.notifier()).unwrap();
            // Waits until the service is asked to stop: a wake that is not the stop is waited through.
            loop {
                if waker.wait(None) == Woke::Quit {
                    return;
                }
            }
        })
        .unwrap();
        (service, rx.recv().unwrap())
    }

    /// 10^5 parked folders under an absent library folder: the library folder is probed once per recheck (30 s), and its
    /// folders not at all. Passes every 5 s for 300 s, on the test's clock.
    #[test]
    fn an_absent_root_is_probed_once_per_recheck_and_its_folders_not_at_all() {
        let c = parked_tree("prober-absent", 100_000, false, 0);
        let (probe, roots, folders) = counting(false, true);
        let mut prober = Prober::with_probe(probe);
        let (_service, notifier) = notifier();
        let base = Instant::now();
        for now in (0..=300).step_by(5) {
            prober.tick(&c, &on_d(), &notifier, at(base, now), now).unwrap();
            let_answer(&mut prober, &c, &notifier, at(base, now), now);
        }
        assert_eq!(roots.get(), 11, "one probe at 0, 30, ..., 300");
        assert_eq!(folders.get(), 0, "no folder under an absent library folder is probed");
    }

    /// At most [`MAX_FLIGHTS`] probes are in flight: the library folder and the folders share the budget, and the answers
    /// of the last start free it for the next.
    #[test]
    fn a_pass_starts_no_more_than_the_probes_in_flight_allow() {
        let c = parked_tree("prober-budget", 100, true, 0);
        let (probe, roots, folders) = counting(true, true);
        let mut prober = Prober::with_probe(probe);
        let (_service, notifier) = notifier();
        let base = Instant::now();
        prober.tick(&c, &on_d(), &notifier, at(base, 0), 0).unwrap();
        let_answer(&mut prober, &c, &notifier, at(base, 0), 0);
        let started = roots.get() + folders.get();
        assert_eq!(started, MAX_FLIGHTS, "the first pass's share, the library folder among them");
        prober.tick(&c, &on_d(), &notifier, at(base, 5), 5).unwrap();
        let_answer(&mut prober, &c, &notifier, at(base, 5), 5);
        let started = roots.get() + folders.get();
        assert_eq!(started, 2 * MAX_FLIGHTS, "the answers freed the budget for the next share");
    }

    /// A probe that blocks does not hold the pass: the pass returns at once, the probe is taken as away at [`PROBE_WAIT`],
    /// and it is not started again while it hangs. When it answers, the answer is applied.
    #[test]
    fn a_hung_probe_does_not_stall_the_pass() {
        // The library folder is due at once; its folders are not due in the test.
        let c = parked_tree("prober-hung", 1, false, 0);
        let (release, hold) = channel::<()>();
        let hold = Arc::new(Mutex::new(hold));
        let starts = Arc::new(Count::default());
        let (s, h) = (starts.clone(), hold);
        let probe: Probe = Arc::new(move |path: &Path| {
            s.bump(path);
            // Blocks until the test releases it (the probe of a share that has stopped answering). A release is a send,
            // or the test dropping its sender: either way the probe answers.
            if h.lock().unwrap().recv().is_err() {
                tracing::debug!("the probe's release was the test's sender dropping");
            }
            true
        });
        let mut prober = Prober::with_probe(probe);
        let (_service, notifier) = notifier();
        let base = Instant::now();
        let began = Instant::now();
        prober.tick(&c, &on_d(), &notifier, at(base, 0), 0).unwrap();
        assert!(began.elapsed() < Duration::from_secs(2), "the pass does not wait for the probe");
        // The probe runs on its own thread, which may not have reached the probe yet: wait for it to start.
        let deadline = Instant::now() + Duration::from_secs(5);
        while starts.get() == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(starts.get(), 1);
        // At PROBE_WAIT the hung probe is away, and the library folder is due again at its retry (35 s); it is still in
        // flight then, so it is not started again.
        prober.tick(&c, &on_d(), &notifier, at(base, 5), 5).unwrap();
        prober.tick(&c, &on_d(), &notifier, at(base, 30), 30).unwrap();
        prober.tick(&c, &on_d(), &notifier, at(base, 60), 60).unwrap();
        assert_eq!(starts.get(), 1, "one probe per target while it hangs");
        assert_eq!(prober.in_flight(), 1);
        // Released: its answer (present) comes back and is applied at the next pass.
        release.send(()).unwrap();
        // Fails unless the answer comes and is applied, which lets the target be probed again when due.
        let_answer(&mut prober, &c, &notifier, at(base, 61), 61);
    }

    /// Nothing is probed that is not due: a present library folder is due at once, its folders at their recheck time.
    #[test]
    fn nothing_is_probed_that_is_not_due() {
        // A folder's time within the horizon ahead: not due yet (a time past the horizon is due, as a clock that went back).
        let c = parked_tree("prober-due", 10, true, 20);
        let (probe, roots, folders) = counting(true, true);
        let mut prober = Prober::with_probe(probe);
        let (_service, notifier) = notifier();
        let base = Instant::now();
        prober.tick(&c, &on_d(), &notifier, at(base, 0), 0).unwrap();
        let_answer(&mut prober, &c, &notifier, at(base, 0), 0);
        assert_eq!(folders.get(), 0);
        assert_eq!(roots.get(), 1, "the library folder is due at once, and is probed");
    }

    /// Answers are applied on a pass that starts nothing: a pass between two starts applies the answers, and the next
    /// start waits for its pace.
    #[test]
    fn the_answers_are_applied_between_starts_and_the_starts_stay_paced() {
        let c = parked_tree("prober-paced", 100, true, 0);
        let (probe, _, folders) = counting(true, true);
        let mut prober = Prober::with_probe(probe);
        let (_service, notifier) = notifier();
        let base = Instant::now();
        prober.tick(&c, &on_d(), &notifier, at(base, 0), 0).unwrap();
        // One second later: the answers are applied, but the start step waits for its pace.
        let_answer(&mut prober, &c, &notifier, at(base, 1), 1);
        let first = folders.get();
        assert_eq!(first, MAX_FLIGHTS - 1, "no start before the pace: the first pass's share alone");
        prober.tick(&c, &on_d(), &notifier, at(base, 5), 5).unwrap();
        let_answer(&mut prober, &c, &notifier, at(base, 5), 5);
        assert!(folders.get() > first, "the start step runs at its pace");
    }

    /// The wait is the earliest of a deadline, the due time and the start pace; nothing when nothing waits.
    #[test]
    fn the_wait_is_the_earliest_thing_to_do_and_none_when_nothing_waits() {
        // The library folder is due at once and answered; the folder is due in 19 s, within the horizon.
        let c = parked_tree("prober-wait", 1, true, 20);
        let mut prober = Prober::with_probe(Arc::new(|_: &Path| true));
        let (_service, notifier) = notifier();
        let base = Instant::now();
        prober.tick(&c, &on_d(), &notifier, at(base, 0), 0).unwrap();
        let_answer(&mut prober, &c, &notifier, at(base, 1), 1);
        let cap = Duration::from_secs(10);
        let next = c.next_probe().unwrap();
        assert_eq!(next, Some(20), "the folder's time is the next thing to do");
        assert_eq!(prober.wait(next, at(base, 1), 1, cap), Some(cap), "19 s away, capped at 10 s");
        assert_eq!(prober.wait(None, at(base, 1), 1, cap), None, "nothing parked, nothing in flight");
    }
}

/// [`wait_for`] is pure: its tests run on every platform.
#[cfg(test)]
mod wait_tests {
    use super::*;

    const CAP: Duration = Duration::from_secs(30);

    fn base() -> Instant {
        Instant::now()
    }

    #[test]
    fn nothing_in_flight_and_nothing_to_probe_waits_for_nothing() {
        let at = base();
        assert_eq!(wait_for(None, std::iter::empty(), at, at, 100, CAP), None);
    }

    #[test]
    fn a_flight_waits_to_its_deadline() {
        let at = base();
        let deadline = at + Duration::from_secs(3);
        assert_eq!(wait_for(None, std::iter::once(deadline), at, at, 100, CAP), Some(Duration::from_secs(3)));
    }

    #[test]
    fn a_due_row_waits_for_the_start_pace_and_never_for_zero() {
        let at = base();
        let next_start = at + Duration::from_secs(4);
        assert_eq!(wait_for(Some(95), std::iter::empty(), next_start, at, 100, CAP), Some(Duration::from_secs(4)));
        assert_eq!(wait_for(Some(100), std::iter::empty(), next_start, at, 100, CAP), Some(Duration::from_secs(4)));
    }

    #[test]
    fn a_time_ahead_waits_until_it_comes() {
        let at = base();
        assert_eq!(wait_for(Some(112), std::iter::empty(), at, at, 100, CAP), Some(Duration::from_secs(12)));
    }

    #[test]
    fn a_wait_is_capped_at_the_idle_check() {
        let at = base();
        let short = Duration::from_secs(10);
        assert_eq!(
            wait_for(Some(125), std::iter::empty(), at, at, 100, short),
            Some(short),
            "25 s ahead, capped at 10"
        );
    }

    #[test]
    fn a_time_past_the_horizon_is_due_and_waits_for_the_start_pace() {
        let at = base();
        let next_start = at + Duration::from_secs(5);
        let far = 100 + RECHECK_HORIZON_SECS + 1;
        assert_eq!(wait_for(Some(far), std::iter::empty(), next_start, at, 100, CAP), Some(Duration::from_secs(5)));
    }

    #[test]
    fn the_earliest_of_the_deadlines_and_the_due_time_wins() {
        let at = base();
        let deadline = at + Duration::from_secs(2);
        let next_start = at + Duration::from_secs(5);
        let deadlines = vec![deadline].into_iter();
        assert_eq!(wait_for(Some(110), deadlines, next_start, at, 100, CAP), Some(Duration::from_secs(2)));
    }
}
