//! What `Catalog::prepare` tells the one that watches it, and asks of it: the phase it is in, how far it is in that phase,
//! and whether to stop (STARTUP_PLAN, Phase 3). Stopping is safe at any point, as quitting is: every step is
//! crash-atomic, and the next start goes on from the file's `user_version`, or from the rebuild's manifest.

/// The free bytes of a volume, as a test reports them in place of the volume's own (`Prepare::free_space`). Defined here,
/// a leaf module, so the room check (`lifecycle`) and the builder (`core`) both name it without a cycle between them.
pub type FreeSpace<'a> = dyn Fn(&std::path::Path) -> Option<u64> + Send + Sync + 'a;

use pg_model::progress::{PreparePhase, PrepareUnit};

use crate::error::{Error, Result};

/// The one that watches a preparation. The work does not wait for its reports, so they must return at once, and it is
/// asked whether to stop from more than one thread.
pub trait PrepareWatch: Send + Sync {
    /// The preparation has entered `phase`.
    fn phase(&self, _phase: PreparePhase) {}

    /// The phase has done `done` of `total`, counted in `unit`. Within a phase `done` only grows, and ends at `total`; a
    /// phase that can't tell how far it is reports none.
    fn count(&self, _done: u64, _total: u64, _unit: PrepareUnit) {}

    /// Whether to stop: the preparation then ends at its next safe point with [`Error::Cancelled`]. Once it has said so it
    /// must go on saying so.
    fn stopped(&self) -> bool {
        false
    }
}

/// Watches nothing, and never stops the work: a preparation nobody watches.
pub struct Unwatched;

impl PrepareWatch for Unwatched {}

/// [`Unwatched`], as a static, for the places that take a reference to one.
pub(crate) static UNWATCHED: Unwatched = Unwatched;

/// A point the preparation can stop at: [`Error::Cancelled`] when `watch` says to stop.
pub(crate) fn go_on(watch: &dyn PrepareWatch) -> Result<()> {
    if watch.stopped() { Err(Error::Cancelled) } else { Ok(()) }
}

/// The keys a step goes through in order, the first and the last: a table's, or `(1, 1)` for a step that is one part.
pub(crate) type Keys = (i64, i64);

/// How many keys there are, the gaps between them included.
fn size((first, last): Keys) -> u64 {
    if last < first { 0 } else { last.abs_diff(first).saturating_add(1) }
}

/// How far a phase is whose steps are done one after the other, each over keys that are known: the counts a
/// [`PrepareWatch`] is told. A step that was not given counts nothing.
pub(crate) struct Meter<'a> {
    watch: &'a dyn PrepareWatch,
    unit: PrepareUnit,
    steps: std::collections::BTreeMap<String, Keys>,
    /// The sizes of the steps that are done, added up, and of all of them.
    done: u64,
    total: u64,
}

impl<'a> Meter<'a> {
    /// Begins a count of `steps` (a phase's: a fixed number, whatever the library holds), and reports it.
    pub(crate) fn new(
        watch: &'a dyn PrepareWatch,
        unit: PrepareUnit,
        steps: impl IntoIterator<Item = (String, Keys)>,
    ) -> Meter<'a> {
        let steps: std::collections::BTreeMap<String, Keys> = steps.into_iter().collect();
        let total = steps.values().map(|&keys| size(keys)).fold(0, u64::saturating_add);
        let meter = Meter { watch, unit, steps, done: 0, total };
        if total > 0 {
            watch.count(0, total, unit);
        }
        meter
    }

    /// The step `step` has done its keys up to `key`.
    pub(crate) fn at(&self, step: &str, key: i64) {
        if let Some(&(first, last)) = self.steps.get(step) {
            let done = self.done.saturating_add(size((first, key.min(last))));
            self.watch.count(done, self.total, self.unit);
        }
    }

    /// The step `step` is done, now or in an earlier run. Told once per step: a second time counts nothing.
    pub(crate) fn done(&mut self, step: &str) {
        if let Some(keys) = self.steps.remove(step) {
            self.done = self.done.saturating_add(size(keys));
            self.watch.count(self.done, self.total, self.unit);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::role::Role;

    /// Records the phases, and the counts with the phase each was made in, in the order reported. It stops the work once
    /// `stop` is set.
    #[derive(Default)]
    pub(crate) struct Recorder {
        pub(crate) phases: Mutex<Vec<PreparePhase>>,
        pub(crate) counts: Mutex<Vec<(PreparePhase, u64, u64, PrepareUnit)>>,
        pub(crate) stop: AtomicBool,
    }

    impl PrepareWatch for Recorder {
        fn phase(&self, phase: PreparePhase) {
            self.phases.lock().unwrap().push(phase);
        }

        fn count(&self, done: u64, total: u64, unit: PrepareUnit) {
            let phase = *self.phases.lock().unwrap().last().expect("a count is within a phase");
            self.counts.lock().unwrap().push((phase, done, total, unit));
        }

        fn stopped(&self) -> bool {
            self.stop.load(Ordering::SeqCst)
        }
    }

    impl Recorder {
        /// Checks every phase's counts: they only grow, keep their total and unit, and end at the total. Returns the phases
        /// that counted, with their units.
        pub(crate) fn check_counts(&self) -> Vec<(PreparePhase, PrepareUnit)> {
            let counts = self.counts.lock().unwrap();
            let mut counted = Vec::new();
            for phase in counts.chunk_by(|a, b| a.0 == b.0) {
                let &[(name, _, total, unit), ..] = phase else { continue };
                assert!(phase.iter().all(|c| c.2 == total && c.3 == unit), "{name:?}: one total and unit: {phase:?}");
                assert!(phase.is_sorted_by_key(|c| c.1), "{name:?} only grows: {phase:?}");
                assert_eq!(phase.last().map(|c| c.1), Some(total), "{name:?} ends at its total: {phase:?}");
                counted.push((name, unit));
            }
            counted
        }
    }

    #[test]
    fn the_default_methods_do_nothing_and_never_stop() {
        Unwatched.phase(PreparePhase::Check);
        Unwatched.count(1, 2, PrepareUnit::Bytes);
        assert!(go_on(&Unwatched).is_ok());
        let recorder = Recorder::default();
        recorder.stop.store(true, Ordering::SeqCst);
        assert!(matches!(go_on(&recorder), Err(Error::Cancelled)));
    }

    /// The steps of a phase add up: a step's place is within its own keys, a step done counts whole and once, and a step that
    /// was not given counts nothing.
    #[test]
    fn a_meter_adds_up_the_steps_of_a_phase() {
        let recorder = Recorder::default();
        recorder.phase(PreparePhase::Carry);
        // Ten keys, and five that begin at 101 (a log whose older rows are gone).
        let steps = [("a".to_string(), (1, 10)), ("b".to_string(), (101, 105))];
        let mut meter = Meter::new(&recorder, PrepareUnit::Rows, steps);
        meter.at("a", 4);
        meter.at("a", 400);
        meter.done("a");
        meter.done("a");
        meter.done("unknown");
        meter.at("unknown", 3);
        meter.at("b", 102);
        meter.done("b");
        let counts: Vec<u64> = recorder.counts.lock().unwrap().iter().map(|c| c.1).collect();
        assert_eq!(counts, [0, 4, 10, 10, 12, 15]);
        assert_eq!(recorder.check_counts(), [(PreparePhase::Carry, PrepareUnit::Rows)]);
    }

    use std::path::Path;

    use pg_platform::native::PATH_RULES;

    use crate::core::Catalog;
    use crate::schema::{Migration, SchemaSet, Step, current_version, schema_and};
    use crate::test_support::versions;

    /// The steps of the migration the tests make: two tables, so a report names each step.
    static EXTRA_STEPS: &[Step] =
        &[Step::Sql("CREATE TABLE extra (x INTEGER)"), Step::Sql("CREATE TABLE extra2 (x INTEGER)")];
    static KEEPS_COPY: &[Migration] = &[Migration { steps: EXTRA_STEPS, rebuilds_tables: false, keeps_copy: true }];
    static ADDITIVE: &[Migration] = &[Migration { steps: EXTRA_STEPS, rebuilds_tables: false, keeps_copy: false }];
    /// This build's schema and that one migration, which keeps a copy of the catalog first: a catalog of this build
    /// migrates one version on under it.
    fn with_extra() -> SchemaSet<'static> {
        schema_and(KEEPS_COPY)
    }

    fn phases(recorder: &Recorder) -> Vec<PreparePhase> {
        recorder.phases.lock().map(|phases| phases.clone()).unwrap_or_default()
    }

    /// A fresh catalog is made at the baseline, with nothing to migrate: the only phase reported is the check.
    #[test]
    fn a_fresh_catalog_reports_only_the_check() {
        let dir = pg_testkit::run_folder("scratch_catalog", "fresh").unwrap();
        let recorder = Recorder::default();
        let catalog =
            Catalog::preparing(&dir.join("catalog.sqlite"), versions(), PATH_RULES).watch(&recorder).run().unwrap();
        drop(catalog);
        assert_eq!(phases(&recorder), vec![PreparePhase::Check]);
    }

    /// A migration reports the copy aside of the catalog it migrates (its checkpoint, its bytes, its flush before the
    /// rename), then each of its steps in order.
    #[test]
    fn a_migration_reports_its_backup_and_each_step() {
        let dir = pg_testkit::run_folder("scratch_catalog", "migrate").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), PATH_RULES).unwrap());
        let len = std::fs::metadata(&path).unwrap().len();
        let recorder = Recorder::default();
        let set = with_extra();
        let catalog = Catalog::preparing(&path, versions(), PATH_RULES).schemas(&set).watch(&recorder).run().unwrap();
        let tables: i64 = catalog
            .conn
            .query_row("SELECT count(*) FROM sqlite_master WHERE name IN ('extra', 'extra2')", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tables, 2, "both steps ran");
        drop(catalog);
        let from = current_version().unwrap();
        assert!(crate::rebuild::backup_path(&path, from).exists(), "the catalog as it was is kept");
        let migrate = |step| PreparePhase::Migrate { from, to: from + 1, step, steps: 2 };
        let backup = vec![PreparePhase::Check, PreparePhase::Checkpoint, PreparePhase::Backup, PreparePhase::Fsync];
        assert_eq!(phases(&recorder), [backup, vec![migrate(0), migrate(1)]].concat());
        let last_copied = recorder.counts.lock().unwrap().last().copied();
        let expected = (PreparePhase::Backup, len, len, PrepareUnit::Bytes);
        assert_eq!(last_copied, Some(expected), "the copy reports all of its bytes");
        recorder.check_counts();
    }

    fn version_and_build(path: &Path) -> (i64, String) {
        let conn = rusqlite::Connection::open(path).unwrap();
        (
            pg_dbfile::user_version(&conn).unwrap(),
            conn.query_row("SELECT value FROM meta WHERE key = 'written_by'", [], |r| r.get(0)).unwrap(),
        )
    }

    /// Writes another build's name in the catalog at `path`, as one it last changed has.
    fn written_by_an_older_build(path: &Path) {
        rusqlite::Connection::open(path)
            .unwrap()
            .execute("UPDATE meta SET value = 'an-older-build' WHERE key = 'written_by'", [])
            .unwrap();
    }

    /// A migration that only adds objects copies nothing aside, and needs the room of those objects and no more.
    #[test]
    fn an_additive_migration_makes_no_copy_and_needs_little_room() {
        let dir = pg_testkit::run_folder("scratch_catalog", "migrate-additive").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), PATH_RULES).unwrap());
        written_by_an_older_build(&path);
        let recorder = Recorder::default();
        let set = schema_and(ADDITIVE);
        let sixteen_mib = |_: &Path| Some(16_u64 << 20);
        let catalog = Catalog::preparing(&path, versions(), PATH_RULES)
            .schemas(&set)
            .watch(&recorder)
            .free_space(&sixteen_mib)
            .run()
            .unwrap();
        drop(catalog);
        let from = current_version().unwrap();
        let migrate = |step| PreparePhase::Migrate { from, to: from + 1, step, steps: 2 };
        assert_eq!(phases(&recorder), [PreparePhase::Check, migrate(0), migrate(1)]);
        assert!(!crate::rebuild::backup_path(&path, from).exists(), "nothing was copied aside");
        assert_eq!(version_and_build(&path), (from + 1, env!("CARGO_PKG_VERSION").to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A migration that fails leaves the catalog at the version it found, with the name of the build that last changed it,
    /// and its error names the kept copy only when one was made.
    #[test]
    fn a_failed_migration_leaves_the_version_it_found() {
        // It fails over the test's row alone: the build makes its expected schema on an empty file first.
        static FAILS: &[Step] = &[
            Step::Sql("CREATE TABLE extra (x INTEGER)"),
            Step::Sql("INSERT INTO volumes(serial) VALUES (7); DELETE FROM volumes WHERE serial = 7"),
        ];
        static FAILS_IN_PLACE: &[Migration] = &[Migration { steps: FAILS, rebuilds_tables: false, keeps_copy: false }];
        static FAILS_AFTER_A_COPY: &[Migration] =
            &[Migration { steps: FAILS, rebuilds_tables: false, keeps_copy: true }];
        for (more, copied) in [(FAILS_IN_PLACE, false), (FAILS_AFTER_A_COPY, true)] {
            let dir = pg_testkit::run_folder("scratch_catalog", "migrate-fails").unwrap();
            let path = dir.join("catalog.sqlite");
            drop(Catalog::prepare(&path, versions(), PATH_RULES).unwrap());
            written_by_an_older_build(&path);
            rusqlite::Connection::open(&path).unwrap().execute("INSERT INTO volumes(serial) VALUES (7)", []).unwrap();
            let set = schema_and(more);
            let failed = Catalog::preparing(&path, versions(), PATH_RULES).schemas(&set).run();
            let message = failed.err().map(|e| e.to_string()).unwrap_or_default();
            assert!(message.contains("failed"), "{message}");
            assert_eq!(message.contains(".bak"), copied, "{message}");
            let from = current_version().unwrap();
            assert_eq!(crate::rebuild::backup_path(&path, from).exists(), copied);
            assert_eq!(version_and_build(&path), (from, "an-older-build".to_string()));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A file that is not a database is moved aside and a new catalog made: the replacement is flushed, then swapped in.
    #[test]
    fn a_rebuild_of_a_file_that_is_not_a_catalog_reports_its_flush_and_swap() {
        let dir = pg_testkit::run_folder("scratch_catalog", "rebuild-phases").unwrap();
        let path = dir.join("catalog.sqlite");
        std::fs::write(&path, vec![b'x'; 8192]).unwrap();
        let recorder = Recorder::default();
        let catalog = Catalog::preparing(&path, versions(), PATH_RULES).watch(&recorder).run().unwrap();
        drop(catalog);
        assert!(dir.join("catalog.sqlite.replaced").exists(), "the file is kept");
        // Nothing is carried from a file that is not a catalog, so there is no checkpoint; the phases are the rebuild's.
        let expected = vec![
            PreparePhase::Check,
            PreparePhase::Carry,
            PreparePhase::Index,
            PreparePhase::Verify,
            PreparePhase::Derive,
            PreparePhase::Finish,
            PreparePhase::Fsync,
            PreparePhase::Swap,
        ];
        assert_eq!(phases(&recorder), expected);
    }

    /// A catalog whose schema differs from this build's (an extra index) is rebuilt with its rows carried: the old file is
    /// checkpointed, the rows carried, the replacement checkpointed and flushed, the swap made, then the compaction the
    /// copy owes.
    #[test]
    fn a_rebuild_that_carries_rows_reports_each_step() {
        let dir = pg_testkit::run_folder("scratch_catalog", "rebuild-carry-phases").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), PATH_RULES).unwrap());
        rusqlite::Connection::open(&path).unwrap().execute_batch("CREATE INDEX drift_extra ON files(size)").unwrap();
        let recorder = Recorder::default();
        let catalog = Catalog::preparing(&path, versions(), PATH_RULES).watch(&recorder).run().unwrap();
        drop(catalog);
        assert!(dir.join("catalog.sqlite.replaced").exists(), "the old file is kept");
        // The old file is checkpointed and moved aside (Start), its rows copied in batches (Carry), its indexes made, its
        // keys checked, its derived state recomputed, its triggers made (Finish), and the replacement flushed and swapped
        // in. A copy with no owed VACUUM has no compaction after it: the replacement was made incremental from its first page.
        let rebuild = [
            PreparePhase::Checkpoint,
            PreparePhase::Carry,
            PreparePhase::Index,
            PreparePhase::Verify,
            PreparePhase::Derive,
            PreparePhase::Finish,
            PreparePhase::Fsync,
            PreparePhase::Swap,
        ];
        assert_eq!(phases(&recorder), [vec![PreparePhase::Check], rebuild.to_vec()].concat());
    }

    /// A file owing its `VACUUM` (one made without incremental auto-vacuum) is compacted at its start, between the
    /// checkpoints that merge the log before and after the compaction.
    #[test]
    fn a_vacuum_owed_reports_its_checkpoints_and_the_vacuum() {
        let dir = pg_testkit::run_folder("scratch_catalog", "vacuum-phases").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), PATH_RULES).unwrap());
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("UPDATE meta SET value = 1 WHERE key = 'vacuum_owed'")
            .unwrap();
        let recorder = Recorder::default();
        let catalog = Catalog::preparing(&path, versions(), PATH_RULES).watch(&recorder).run().unwrap();
        drop(catalog);
        let expected = [PreparePhase::Check, PreparePhase::Checkpoint, PreparePhase::Vacuum, PreparePhase::Checkpoint];
        assert_eq!(phases(&recorder), expected);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Stops the preparation once it has entered its `at`th phase, and keeps the phases it entered.
    struct StopIn {
        at: usize,
        entered: Mutex<Vec<PreparePhase>>,
    }

    impl StopIn {
        fn phase(at: usize) -> StopIn {
            StopIn { at, entered: Mutex::default() }
        }
    }

    impl PrepareWatch for StopIn {
        fn phase(&self, phase: PreparePhase) {
            self.entered.lock().unwrap().push(phase);
        }

        fn stopped(&self) -> bool {
            self.entered.lock().unwrap().len() >= self.at
        }
    }

    /// The rows of the catalog that a preparation could lose, in order, with its version.
    fn rows_and_version(path: &Path) -> (i64, Vec<i64>) {
        let conn = rusqlite::Connection::open(path).unwrap();
        let mut stmt = conn.prepare("SELECT serial FROM volumes ORDER BY serial").unwrap();
        let serials = stmt.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        (pg_dbfile::user_version(&conn).unwrap(), serials)
    }

    /// A preparation stopped in any of its phases says so, as a stop and not as a failure, and the next one goes on from
    /// there to the catalog an unbroken one makes: for a rebuild, for a migration with its copy, and for a compaction.
    #[test]
    fn a_stop_in_any_phase_is_a_stop_and_the_next_start_goes_on() {
        let set = with_extra();
        let (current, extra) = (current_version().unwrap(), current_version().unwrap() + 1);
        for (what, change, set, version) in [
            ("rebuild", "CREATE INDEX drift_extra ON files(size)", None, current),
            ("migration", "SELECT 1", Some(&set), extra),
            ("vacuum", "UPDATE meta SET value = 1 WHERE key = 'vacuum_owed'", None, current),
        ] {
            let prepare = |path: &Path, watch: &dyn PrepareWatch| {
                let prepare = Catalog::preparing(path, versions(), PATH_RULES).watch(watch);
                match set {
                    Some(set) => prepare.schemas(set).run().map(drop),
                    None => prepare.run().map(drop),
                }
            };
            let mut stopped_in = Vec::new();
            for at in 1.. {
                let dir = pg_testkit::run_folder("scratch_catalog", &format!("stop-{what}-{at}")).unwrap();
                let path = dir.join("catalog.sqlite");
                drop(Catalog::prepare(&path, versions(), PATH_RULES).unwrap());
                let conn = rusqlite::Connection::open(&path).unwrap();
                conn.execute_batch("INSERT INTO volumes(serial) VALUES (7), (9)").unwrap();
                conn.execute_batch(change).unwrap();
                drop(conn);
                let watch = StopIn::phase(at);
                let ended = prepare(&path, &watch);
                let entered = watch.entered.into_inner().unwrap();
                if ended.is_ok() {
                    assert!(entered.len() <= at, "{what}: a stop in phase {at} of {entered:?} was not heard");
                }
                if let Err(error) = &ended {
                    assert!(matches!(error, Error::Cancelled), "{what}, phase {at} ({entered:?}): {error}");
                    stopped_in.extend(entered.get(at - 1).copied());
                    assert!(!dir.join(format!("catalog.sqlite.pre-v{current}.bak.partial")).exists(), "{what} {at}");
                    prepare(&path, &Unwatched).unwrap_or_else(|e| panic!("{what}, after phase {at}: {e}"));
                }
                assert_eq!(rows_and_version(&path), (version, vec![7, 9]), "{what}, phase {at}");
                let _ = std::fs::remove_dir_all(&dir);
                if entered.len() < at {
                    break;
                }
            }
            let expected: &[PreparePhase] = match what {
                "rebuild" => &[PreparePhase::Check, PreparePhase::Carry, PreparePhase::Index, PreparePhase::Derive],
                "migration" => &[PreparePhase::Check, PreparePhase::Backup],
                _ => &[PreparePhase::Check, PreparePhase::Vacuum],
            };
            assert!(expected.iter().all(|phase| stopped_in.contains(phase)), "{what}: stopped in {stopped_in:?}");
        }
    }

    /// A stop raised before the preparation begins leaves the catalog's file byte for byte as it was, though it owes a
    /// change.
    #[test]
    fn a_stop_before_the_change_begins_changes_nothing() {
        let dir = pg_testkit::run_folder("scratch_catalog", "stop-first").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), PATH_RULES).unwrap());
        rusqlite::Connection::open(&path).unwrap().execute_batch("CREATE INDEX drift_extra ON files(size)").unwrap();
        let before = std::fs::read(&path).unwrap();
        let recorder = Recorder::default();
        recorder.stop.store(true, Ordering::SeqCst);
        let ended = Catalog::preparing(&path, versions(), PATH_RULES).watch(&recorder).run();
        assert!(matches!(ended, Err(Error::Cancelled)));
        assert!(std::fs::read(&path).unwrap() == before, "the file is as it was");
        assert_eq!(phases(&recorder), [PreparePhase::Check]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// While another process prepares the catalog the wait is told, once, and a stop ends it. When the other is done the
    /// preparation goes on.
    #[test]
    fn a_wait_for_another_preparation_is_told_and_can_be_stopped() {
        let dir = pg_testkit::run_folder("scratch_catalog", "lock-wait").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), PATH_RULES).unwrap());
        let held = pg_dbfile::Lock::take(&path).unwrap();
        let watch = StopIn::phase(2);
        let ended = Catalog::preparing(&path, versions(), PATH_RULES).watch(&watch).run();
        assert!(matches!(ended, Err(Error::Cancelled)));
        assert_eq!(*watch.entered.lock().unwrap(), [PreparePhase::Check, PreparePhase::Wait]);

        let recorder = Recorder::default();
        std::thread::scope(|scope| {
            let prepared =
                scope.spawn(|| Catalog::preparing(&path, versions(), PATH_RULES).watch(&recorder).run().map(drop));
            while !phases(&recorder).contains(&PreparePhase::Wait) {
                std::thread::yield_now();
            }
            drop(held);
            prepared.join().unwrap().unwrap();
        });
        assert_eq!(phases(&recorder), [PreparePhase::Check, PreparePhase::Wait, PreparePhase::Check]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A log a process left as it ended is told with its size, and its rows are in the catalog.
    #[test]
    fn a_log_left_behind_is_recovered_and_told() {
        let dir = pg_testkit::run_folder("scratch_catalog", "recover").unwrap();
        let whole = dir.join("whole.sqlite");
        drop(Catalog::prepare(&whole, versions(), PATH_RULES).unwrap());
        // The files of a catalog whose process ended unexpectedly: the database, and the log that no close merged.
        let path = dir.join("catalog.sqlite");
        let conn = rusqlite::Connection::open(&whole).unwrap();
        conn.execute_batch("PRAGMA journal_mode = WAL; INSERT INTO volumes(serial) VALUES (7)").unwrap();
        std::fs::copy(&whole, &path).unwrap();
        let bytes = std::fs::copy(dir.join("whole.sqlite-wal"), dir.join("catalog.sqlite-wal")).unwrap();
        drop(conn);
        assert!(bytes > 0);
        let recorder = Recorder::default();
        drop(Catalog::preparing(&path, versions(), PATH_RULES).watch(&recorder).run().unwrap());
        assert_eq!(phases(&recorder), [PreparePhase::Check, PreparePhase::Recover { bytes }, PreparePhase::Check]);
        assert_eq!(rows_and_version(&path).1, [7]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A migration is refused before anything is copied when its volume has no room: the catalog is left as it was.
    #[test]
    fn a_migration_is_refused_before_the_copy_when_the_volume_has_no_room() {
        let dir = pg_testkit::run_folder("scratch_catalog", "room").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), PATH_RULES).unwrap());
        let no_room = |_: &Path| Some(0_u64);
        let set = with_extra();
        let refused = Catalog::preparing(&path, versions(), PATH_RULES).schemas(&set).free_space(&no_room).run();
        assert!(refused.is_err(), "no room is refused");
        let message = refused.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(message.contains("free some space"), "{message}");
        let from = current_version().unwrap();
        assert!(!crate::rebuild::backup_path(&path, from).exists(), "nothing was copied aside");
        assert!(Catalog::open(&path, PATH_RULES, Role::Keeper).is_ok(), "the catalog is still at this build's version");
    }
}
