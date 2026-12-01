//! The write-back queue's prober: checks the library folders and folders that parked jobs wait on (`catalog`'s
//! `queue::park`), and applies the answers there.
//!
//! Each probe runs on a thread of its own, so a probe that hangs (a share that stopped answering) holds only its own
//! answer. A tick never waits for a probe: a probe still running at [`PROBE_WAIT`] is taken as absent (its target is
//! parked as away, which is not an attempt), and its target is not probed again until the probe answers. A tick starts
//! at most [`PROBE_ROOTS`] library-folder probes and [`PROBE_FOLDERS`] folder probes, and only the ones due on the
//! catalog's schedule. A folder is probed only under a library folder that is present, so while one is absent its
//! folders cost nothing: the library folder is probed on its own.
//!
//! The writer ticks at least every [`PROBE_WAIT`] while anything is parked. Each tick takes the time from its caller, so a
//! test drives the schedule with its own clock. An answer is applied as of the time its probe started (a folder probed at
//! 30 s and found away is due again at 60 s, whenever its answer arrives).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use pg_catalog::Catalog;
use pg_model::ids::{FolderId, RootId};
use pg_platform::names::disk_path;

use crate::error::Result;

/// How long a probe may take before it is taken as absent. A share slower than this is parked, not counted as an
/// attempt.
pub(crate) const PROBE_WAIT: Duration = Duration::from_secs(5);
/// The most library-folder probes one tick starts.
pub(crate) const PROBE_ROOTS: usize = 16;
/// The most folder probes one tick starts.
pub(crate) const PROBE_FOLDERS: usize = 16;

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

/// A probe that has started and not answered: when it started (Unix seconds), and whether it was already taken as absent
/// at [`PROBE_WAIT`].
struct Flight {
    started: i64,
    timed_out: bool,
}

/// The prober: the probes in flight, and the channel their answers come back on.
pub(crate) struct Prober {
    probe: Probe,
    answers: Sender<(Target, bool)>,
    received: Receiver<(Target, bool)>,
    flights: BTreeMap<Target, Flight>,
    next_tick: Instant,
}

/// Whether the disk path is there (a folder, for a library folder or a folder with parked jobs).
pub(crate) fn is_there(path: &Path) -> bool {
    path.is_dir()
}

impl Prober {
    /// A prober that checks the disk.
    pub(crate) fn new() -> Prober {
        Prober::with_probe(Arc::new(is_there))
    }

    /// A prober that checks with `probe` (the tests': a probe that counts, or that hangs).
    pub(crate) fn with_probe(probe: Probe) -> Prober {
        let (answers, received) = channel();
        Prober { probe, answers, received, flights: BTreeMap::new(), next_tick: Instant::now() }
    }

    /// Whether a tick is due at `at` (the writer asks before each job, so a tick comes at least every [`PROBE_WAIT`]).
    pub(crate) fn due(&self, at: Instant) -> bool {
        at >= self.next_tick
    }

    /// One tick at `now` (Unix seconds): applies the answers that came in, takes the probes that ran past [`PROBE_WAIT`]
    /// as absent, and starts the probes that are due. Never waits for a probe.
    pub(crate) fn tick(&mut self, catalog: &Catalog, now: i64) -> Result<()> {
        self.next_tick = Instant::now() + PROBE_WAIT;
        // The answers that came in, each as of the time its probe started. One already taken as absent is applied at
        // this tick: its time has passed.
        while let Ok((target, present)) = self.received.try_recv() {
            let at = match self.flights.remove(&target) {
                Some(flight) if !flight.timed_out => flight.started,
                _ => now,
            };
            apply(catalog, target, present, at)?;
        }
        // The probes that ran past PROBE_WAIT: away for now. Each stays in flight until it answers, so it is not started
        // again meanwhile.
        let wait = i64::try_from(PROBE_WAIT.as_secs()).unwrap_or(i64::MAX);
        let late: Vec<Target> = self
            .flights
            .iter()
            .filter(|(_, flight)| !flight.timed_out && now >= flight.started.saturating_add(wait))
            .map(|(target, _)| *target)
            .collect();
        for target in late {
            if let Some(flight) = self.flights.get_mut(&target) {
                flight.timed_out = true;
            }
            apply(catalog, target, false, now)?;
        }
        let rules = catalog.rules();
        // The library folders due: at most PROBE_ROOTS, none already in flight.
        let roots_in_flight = self.flights.keys().filter(|t| matches!(t, Target::Root(_))).count();
        let mut started = 0;
        for root in catalog.parked_roots_due(now, PROBE_ROOTS + roots_in_flight)? {
            if started == PROBE_ROOTS {
                break;
            }
            if self.flights.contains_key(&Target::Root(root.root)) {
                continue;
            }
            self.start(Target::Root(root.root), disk_path(rules, &root.path), now);
            started += 1;
        }
        // The folders due under the present library folders: at most PROBE_FOLDERS.
        let mut started = 0;
        'roots: for root in catalog.parked_roots_present()? {
            let folders_in_flight = self.flights.keys().filter(|t| matches!(t, Target::Folder(_))).count();
            for folder in catalog.parked_folders_due(root.root, now, PROBE_FOLDERS + folders_in_flight)? {
                if started == PROBE_FOLDERS {
                    break 'roots;
                }
                if self.flights.contains_key(&Target::Folder(folder.folder)) {
                    continue;
                }
                self.start(Target::Folder(folder.folder), disk_path(rules, &folder.path), now);
                started += 1;
            }
        }
        Ok(())
    }

    /// Starts the probe of `target` at `path` (its disk path), at `now`. A thread that can't be started is a failure
    /// recorded, and the target stays due for the next tick.
    fn start(&mut self, target: Target, path: PathBuf, now: i64) {
        let probe = self.probe.clone();
        let answers = self.answers.clone();
        let spawned = std::thread::Builder::new().name("write-probe".into()).spawn(move || {
            let present = probe(&path);
            // The writer may be gone by then: the answer has nowhere to go, and nothing is lost by it.
            let _ = answers.send((target, present));
        });
        match spawned {
            Ok(_) => {
                self.flights.insert(target, Flight { started: now, timed_out: false });
            }
            Err(e) => pg_platform::diag::failure("probe_not_started", &e.to_string()),
        }
    }

    /// The number of probes in flight (started, not answered).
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

/// Applies a probe's answer to the catalog: a library folder's or a parked folder's state, as of `at`.
fn apply(catalog: &Catalog, target: Target, present: bool, at: i64) -> Result<()> {
    match target {
        Target::Root(root) => catalog.root_answer(root, present, at)?,
        Target::Folder(folder) => catalog.folder_answer(folder, present, at)?,
    }
    Ok(())
}

// The tests drive the probes on Windows (the disk paths and their `\p` folders are Windows's); elsewhere the module is not
// built. A plain `cfg(test)` ancestor is what makes the test code exempt from the panic-freedom lints (clippy.toml).
#[cfg(test)]
#[cfg(windows)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use pg_catalog::queue::ROOT_PRESENT;
    use pg_model::rules::PathRules;

    use super::*;

    /// A catalog file in a run folder, with the library folder `D:` (id 1), the folder `D:\p` (id 1, its own mid), and
    /// `folders` more folders under it (ids from 2), each parked under `D:` with `recheck_at` `recheck`. The library
    /// folder's row is `present` or not. The catalog is made and written to with raw SQL, as the catalog's own fixtures
    /// are not reachable from here.
    fn parked_tree(name: &str, folders: i64, present: bool, recheck: i64) -> Catalog {
        let dir = pg_testkit::run_folder("scratch_writeback", name).unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, pg_catalog::Versions::current(), PathRules::Windows).unwrap());
        let raw = rusqlite::Connection::open(&path).unwrap();
        let root = PathRules::Windows.join(&PathRules::Windows.parse("D:").unwrap());
        raw.execute("INSERT INTO roots(id, path, added) VALUES (1, ?1, 0)", [&root]).unwrap();
        raw.execute("INSERT INTO mfolders(id, key) VALUES (1, X'01')", []).unwrap();
        raw.execute(
            "INSERT INTO folders(id, path, path_key, mid) VALUES (1, CAST('D:\\p' AS BLOB), CAST('d:\\p' AS BLOB), 1)",
            [],
        )
        .unwrap();
        raw.execute(
            "WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
             INSERT INTO folders(id, path, path_key, mid)
             SELECT i, CAST('D:\\p\\f' || i AS BLOB), CAST('d:\\p\\f' || i AS BLOB), 1 FROM n",
            [folders + 1],
        )
        .unwrap();
        raw.execute(
            "INSERT INTO write_parked_folders(folder_id, root_id, recheck_at) SELECT id, 1, ?1 FROM folders WHERE id > 1",
            [recheck],
        )
        .unwrap();
        raw.execute(
            "INSERT INTO write_parked_roots(root_id, path, recheck_at, state) VALUES (1, ?1, 0, ?2)",
            rusqlite::params![root, if present { ROOT_PRESENT } else { 1 }],
        )
        .unwrap();
        drop(raw);
        Catalog::open(&path, PathRules::Windows, pg_catalog::Role::Pool).unwrap()
    }

    /// A probe that counts its checks by kind (a folder's disk path is under `\p`, a library folder's is not), and
    /// answers `root_there` for a library folder and `folder_there` for a folder.
    fn counting(root_there: bool, folder_there: bool) -> (Probe, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let (roots, folders) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (r, f) = (roots.clone(), folders.clone());
        let probe: Probe = Arc::new(move |path: &Path| {
            if path.to_string_lossy().contains(r"\p") {
                f.fetch_add(1, Ordering::SeqCst);
                folder_there
            } else {
                r.fetch_add(1, Ordering::SeqCst);
                root_there
            }
        });
        (probe, roots, folders)
    }

    /// Lets the probes the last tick started answer before the next tick (they are threads). Fifty milliseconds is ample
    /// for a probe that does nothing; the schedule itself runs on the clock the tests pass.
    fn let_answer() {
        std::thread::sleep(Duration::from_millis(50));
    }

    /// 10^5 parked folders under an absent library folder: the library folder is probed once per recheck (30 s), and its
    /// folders not at all. Ticks every 5 s for 300 s, on the test's clock.
    #[test]
    fn an_absent_root_is_probed_once_per_recheck_and_its_folders_not_at_all() {
        let c = parked_tree("prober-absent", 100_000, false, 0);
        let (probe, roots, folders) = counting(false, true);
        let mut prober = Prober::with_probe(probe);
        for now in (0..=300).step_by(5) {
            prober.tick(&c, now).unwrap();
            let_answer();
        }
        assert_eq!(roots.load(Ordering::SeqCst), 11, "one probe at 0, 30, ..., 300");
        assert_eq!(folders.load(Ordering::SeqCst), 0, "no folder under an absent library folder is probed");
    }

    /// A present library folder's folders are probed, at most [`PROBE_FOLDERS`] per tick.
    #[test]
    fn a_tick_starts_at_most_sixteen_folder_probes() {
        let c = parked_tree("prober-budget", 100, true, 0);
        let (probe, _, folders) = counting(true, true);
        let mut prober = Prober::with_probe(probe);
        prober.tick(&c, 0).unwrap();
        let_answer();
        assert_eq!(folders.load(Ordering::SeqCst), PROBE_FOLDERS, "the first tick's share");
        prober.tick(&c, 5).unwrap();
        let_answer();
        assert_eq!(folders.load(Ordering::SeqCst), 2 * PROBE_FOLDERS, "the next tick takes the next share");
    }

    /// A probe that blocks does not hold the tick: the tick returns at once, the probe is taken as absent at PROBE_WAIT,
    /// and it is not started again while it hangs. When it answers, the answer is applied.
    #[test]
    fn a_hung_probe_does_not_stall_the_tick() {
        // The folder is not due in the test: once the library folder is found present, only the root's probes are counted.
        let c = parked_tree("prober-hung", 1, false, 1000);
        let (release, hold) = channel::<()>();
        let hold = Arc::new(Mutex::new(hold));
        let starts = Arc::new(AtomicUsize::new(0));
        let (s, h) = (starts.clone(), hold.clone());
        let probe: Probe = Arc::new(move |_: &Path| {
            s.fetch_add(1, Ordering::SeqCst);
            // Blocks until the test releases it (the probe of a share that has stopped answering).
            let _ = h.lock().unwrap().recv();
            true
        });
        let mut prober = Prober::with_probe(probe);
        let began = Instant::now();
        prober.tick(&c, 0).unwrap();
        assert!(began.elapsed() < Duration::from_secs(2), "the tick does not wait for the probe");
        // The probe runs on its own thread, which may not have reached the probe yet: wait for it to start.
        let deadline = Instant::now() + Duration::from_secs(5);
        while starts.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        // At PROBE_WAIT the hung probe is away; the library folder is due again at 30 s, and is still in flight then.
        prober.tick(&c, 5).unwrap();
        prober.tick(&c, 30).unwrap();
        prober.tick(&c, 60).unwrap();
        assert_eq!(starts.load(Ordering::SeqCst), 1, "one probe per target while it hangs");
        assert_eq!(prober.in_flight(), 1);
        // Released: its answer (present) comes back and is applied at the next tick.
        release.send(()).unwrap();
        let_answer();
        prober.tick(&c, 61).unwrap();
        assert_eq!(prober.in_flight(), 0, "answered, so probed again when due");
    }

    /// Nothing is probed that is not due: a present library folder is due at once, its folders at their recheck time.
    #[test]
    fn nothing_is_probed_that_is_not_due() {
        let c = parked_tree("prober-due", 10, true, 1000);
        let (probe, roots, folders) = counting(true, true);
        let mut prober = Prober::with_probe(probe);
        prober.tick(&c, 0).unwrap();
        let_answer();
        assert_eq!(folders.load(Ordering::SeqCst), 0);
        assert_eq!(roots.load(Ordering::SeqCst), 1, "the library folder is due at once, and is probed");
    }
}
