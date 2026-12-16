//! What `Catalog::prepare` reports while it works: the phase it is in, and the bytes of a copy. It is report only: a
//! `PrepareProgress` can't stop the work. Quitting in the middle of a change is safe because every step is
//! crash-atomic, and the next start resumes from the file's `user_version`. There is no cancel, and no SQLite
//! progress handler.

/// The free bytes of a volume, as a test reports them in place of the volume's own (`Prepare::free_space`). Defined here,
/// a leaf module, so the room check (`lifecycle`) and the builder (`core`) both name it without a cycle between them.
pub type FreeSpace<'a> = dyn Fn(&std::path::Path) -> Option<u64> + Send + Sync + 'a;

use pg_model::progress::PreparePhase;

/// Receives a preparation's progress. The methods return nothing, and the work does not wait for them.
pub trait PrepareProgress: Send + Sync {
    /// The preparation has entered `phase`.
    fn phase(&self, _phase: PreparePhase) {}

    /// A copy has done `done` of `total` bytes (`total` is the size of the file copied).
    fn bytes(&self, _done: u64, _total: u64) {}
}

/// Reports nothing: the progress of a preparation nobody watches.
pub struct NoProgress;

impl PrepareProgress for NoProgress {}

/// [`NoProgress`], as a static, for the places that take a reference to one.
pub(crate) static NO_PROGRESS: NoProgress = NoProgress;

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::role::Role;

    /// Records the phases and the byte counts, each in the order reported.
    #[derive(Default)]
    struct Recorder {
        phases: Mutex<Vec<PreparePhase>>,
        bytes: Mutex<Vec<(u64, u64)>>,
    }

    impl PrepareProgress for Recorder {
        fn phase(&self, phase: PreparePhase) {
            if let Ok(mut phases) = self.phases.lock() {
                phases.push(phase);
            }
        }

        fn bytes(&self, done: u64, total: u64) {
            if let Ok(mut bytes) = self.bytes.lock() {
                bytes.push((done, total));
            }
        }
    }

    #[test]
    fn the_default_methods_do_nothing_and_a_recorder_keeps_the_order() {
        NoProgress.phase(PreparePhase::Check);
        NoProgress.bytes(1, 2);
        let recorder = Recorder::default();
        recorder.phase(PreparePhase::Check);
        recorder.phase(PreparePhase::Migrate { from: 1, to: 2, step: 0, steps: 3 });
        recorder.bytes(5, 0);
        assert_eq!(
            *recorder.phases.lock().unwrap(),
            vec![PreparePhase::Check, PreparePhase::Migrate { from: 1, to: 2, step: 0, steps: 3 }]
        );
        assert_eq!(*recorder.bytes.lock().unwrap(), vec![(5, 0)]);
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
            Catalog::preparing(&dir.join("catalog.sqlite"), versions(), PATH_RULES).progress(&recorder).run().unwrap();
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
        let catalog =
            Catalog::preparing(&path, versions(), PATH_RULES).schemas(&set).progress(&recorder).run().unwrap();
        let tables: i64 = catalog
            .conn
            .query_row("SELECT count(*) FROM sqlite_master WHERE name IN ('extra', 'extra2')", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tables, 2, "both steps ran");
        drop(catalog);
        let from = current_version().unwrap();
        assert!(crate::rebuild::backup_path(&path, from).exists(), "the catalog as it was is kept");
        let migrate = |step| PreparePhase::Migrate { from, to: from + 1, step, steps: 2 };
        let backup = vec![PreparePhase::Check, PreparePhase::Backup, PreparePhase::Checkpoint, PreparePhase::Fsync];
        assert_eq!(phases(&recorder), [backup, vec![migrate(0), migrate(1)]].concat());
        let last_copied = recorder.bytes.lock().unwrap().last().copied();
        assert_eq!(last_copied, Some((len, len)), "the copy reports all of its bytes");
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
            .progress(&recorder)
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
        let catalog = Catalog::preparing(&path, versions(), PATH_RULES).progress(&recorder).run().unwrap();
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
        let catalog = Catalog::preparing(&path, versions(), PATH_RULES).progress(&recorder).run().unwrap();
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
        let catalog = Catalog::preparing(&path, versions(), PATH_RULES).progress(&recorder).run().unwrap();
        drop(catalog);
        let expected = [PreparePhase::Check, PreparePhase::Checkpoint, PreparePhase::Vacuum, PreparePhase::Checkpoint];
        assert_eq!(phases(&recorder), expected);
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
