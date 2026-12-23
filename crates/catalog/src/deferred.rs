//! The indexes a first import's walk sets aside (FAST_FIRST_IMPORT_PLAN step 1, V2): dropped for the walk's run, so its
//! batches don't keep them in order row by row, and made again from their saved statements once it ends, each in one
//! sorted pass.
//!
//! - **Set aside** ([`ScanLease::set_aside_indexes`]): only by a walk that begins on a catalog with no files (D2: a build
//!   covers every row of the table, so it pays only when the walk writes nearly all of them), or that continues a first
//!   import a stop or a crash cut short (D7, `deferred_ddl::first_walk_continues`: the library folder's first walk has
//!   not completed, and the catalog holds its rows alone). In one transaction, each index of [`DEFERRABLE`] gets its row
//!   in `deferred_ddl` (its name, its statement, the walk's scan) and is dropped; a continuing walk first takes over the
//!   rows the cut-short walk left (`deferred_ddl::adopt_orphaned`), so they stay set aside to the import's end.
//! - **Owed, not drift:** a listed index the file lacks is left out of the schema check (`schema::mismatch`, through
//!   `deferred_ddl::missing`), so every connection opens meanwhile, in this process or another.
//! - **Gated:** a read that names a listed index (`INDEXED BY`) or needs it to be fast waits for it
//!   (`deferred_ddl::gate`): its pass is skipped for the run (`Error::IndexesSetAside`, `skip_while_upgrading`), and the
//!   lane that walked wakes the others once the indexes are back (`Catalog::indexes_built`).
//! - **Made again** ([`Catalog::build_set_aside`]): by the walk when it ends, unless it was stopped (the app closing, a
//!   preemption): a stop stops the builds, the running one too, and leaves them owed (R6). Owed rows whose walk's lease is
//!   gone are taken over by a walk that continues the first import, or else made by the next walk as it begins
//!   ([`Catalog::build_orphaned`]) or by `Catalog::prepare` at the next start (D4), which leaves them to a continuing
//!   walk that is asked for (`deferred_ddl::left_to_a_continuation`). One index per transaction, each idempotent (the
//!   row is read again in the transaction, and the index is made only when the file lacks it), so two builders in turn
//!   make each once.
//!
//! The table's reads, gates and builds on a connection are `deferred_ddl`'s, a leaf below `core` and `schema` (the schema
//! check needs them, and `core` needs the schema): this module holds the walk's and the catalog's methods over them.
//! The WAL a build fills (D18) is in `deferred_ddl`'s docs.

use pg_dbfile::expect_rows;
use pg_span::set_field;
use rusqlite::{OptionalExtension, params};

use crate::core::Catalog;
use crate::deferred_ddl::{self, DEFERRABLE, WALKS_NEED};
use crate::error::Result;
use crate::scan_lease::ScanLease;
use crate::transaction::write_transaction;

impl ScanLease<'_> {
    /// Sets aside the indexes of `DEFERRABLE` (`deferred_ddl`) for this walk, when it is a first import: the catalog has
    /// no files (D2), or the walk continues a first import that was cut short (D7, `deferred_ddl::first_walk_continues`).
    /// The rows of walks whose lease is gone are taken over first; then each index still there has its statement saved in
    /// `deferred_ddl` under the walk's scan and is dropped, in one transaction. The names this walk now owes; none on a
    /// walk that is not a first import (the next steps make the rows of a gone lease: `build_orphaned`), and only those
    /// taken over while a live walk has its own set aside.
    pub fn set_aside_indexes(&self) -> Result<Vec<String>> {
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "scan.defer",
            scan_id = self.id().get(),
            continued = tracing::field::Empty,
            set_aside = tracing::field::Empty,
        );
        let _entered = span.enter();
        let tx = write_transaction(&self.conn)?;
        self.held().hold(&tx)?;
        let empty: bool = tx.query_row("SELECT NOT EXISTS (SELECT 1 FROM files)", [], |r| r.get(0))?;
        // The walk of an empty catalog reads no rows by identity (`ScanLease::prior_states`) and probes none of a relist's
        // entries (`ScanLease::probe`), whether or not it sets anything aside. A continued first import reads them: the
        // rows its earlier walk wrote are older than its listings.
        self.began_empty.set(empty);
        let continued = !empty && deferred_ddl::first_walk_continues(&tx, self.rules, self.root())?;
        set_field(&span, "continued", continued);
        if !empty && !continued {
            set_field(&span, "set_aside", 0);
            return Ok(Vec::new());
        }
        let mut names = deferred_ddl::adopt_orphaned(&tx, self.id().get())?;
        // A live walk's own rows (another first import, of another library folder) are its to make: nothing more is set
        // aside meanwhile.
        let live: bool = tx
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM deferred_ddl WHERE scan <> ?1)")?
            .query_row([self.id().get()], |r| r.get(0))?;
        if !live {
            for &name in DEFERRABLE {
                let sql: Option<String> = tx
                    .query_row("SELECT sql FROM main.sqlite_schema WHERE type = 'index' AND name = ?1", [name], |r| {
                        r.get(0)
                    })
                    .optional()?;
                let Some(sql) = sql else { continue };
                expect_rows(
                    tx.execute(
                        "INSERT INTO deferred_ddl(name, kind, sql, scan) VALUES (?1, 'index', ?2, ?3)",
                        params![name, sql, self.id().get()],
                    )?,
                    1,
                    format_args!("the owed row of the index {name}"),
                )?;
                // The name is one of `DEFERRABLE`'s constants, not input.
                tx.execute_batch(&format!("DROP INDEX {name}"))?;
                names.push(name.to_string());
            }
        }
        tx.commit()?;
        names.sort();
        set_field(&span, "set_aside", names.len());
        Ok(names)
    }
}

impl Catalog {
    /// Makes again the indexes set aside by the walk `scan` ([`ScanLease::set_aside_indexes`]): the walk's end. `stop` is
    /// the walk's: a stop ends the builds, the running one included, and leaves the rest owed (`deferred_ddl::build`). The
    /// names made.
    pub fn build_set_aside(
        &self,
        scan: pg_model::ids::ScanId,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<Vec<String>> {
        let built = deferred_ddl::build(&self.conn, Some(scan.get()), stop)?;
        self.indexes_built.set(self.indexes_built.get() + pg_model::num::count_u64(built.len()));
        Ok(built)
    }

    /// Makes the indexes set aside by walks whose lease is gone (`deferred_ddl::orphaned`), until `stop`: a walk calls it
    /// as it begins, once a continuing first import has taken over its own ([`ScanLease::set_aside_indexes`]). A crash's
    /// are `prepare`'s to make, but the app starts again within the dead walk's lease, which still looks live then; the
    /// walk of that folder is asked for again, and once the lease has expired and it begins, it takes them over or makes
    /// them. So are the rows of a walk stopped before its builds whose next walk is another folder's. The names made.
    pub fn build_orphaned(&self, stop: &(dyn Fn() -> bool + Sync)) -> Result<Vec<String>> {
        let built = deferred_ddl::build_orphaned(&self.conn, stop, &|_, _| {})?;
        self.indexes_built.set(self.indexes_built.get() + pg_model::num::count_u64(built.len()));
        Ok(built)
    }

    /// How many set-aside indexes this connection has made again: a lane that reads it before and after a walk knows the
    /// other lanes' skipped passes can run now.
    pub fn indexes_built(&self) -> u64 {
        self.indexes_built.get()
    }

    /// Whether the thumbnails' and the placeholders' walks can read: [`crate::Error::IndexesSetAside`] while a first
    /// import's walk has the indexes they read set aside. Their passes ask first, through `skip_while_upgrading`, and are
    /// skipped for the run (their pages are gated too, `thumb_walk_page`, `placeholders_cursor`).
    pub fn walks_ready(&self) -> Result<()> {
        deferred_ddl::gate(&self.conn, WALKS_NEED)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use pg_model::ids::{FileIdentity, ScanId};
    use pg_model::location::Location;
    use pg_model::media::Ext;
    use pg_model::name::Name;
    use pg_model::refusal::CatalogRefusal;
    use pg_model::rules::PathRules;
    use rusqlite::functions::FunctionFlags;

    use super::*;
    use crate::deferred_ddl::missing;
    use crate::error::Error;
    use crate::test_support::{all_roots, begin, lease, left, one_file, p, versions};
    use crate::types::{Recorded, SCAN_LEASE_SECS};
    use crate::{Role, ScannedFile, skip_while_upgrading};

    const RULES: PathRules = pg_platform::native::PATH_RULES;

    /// No stop: the builds run to their end.
    const NEVER: &(dyn Fn() -> bool + Sync) = &|| false;

    /// A new catalog file, prepared, in a folder of its own.
    fn file_catalog(name: &str) -> (PathBuf, Catalog) {
        let dir = pg_testkit::run_folder("scratch_catalog", name).unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, versions(), RULES).unwrap();
        (path, c)
    }

    /// Which of [`DEFERRABLE`] the file has, by name.
    fn present(c: &Catalog) -> Vec<String> {
        let has = |name: &&&str| -> bool {
            c.conn
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'index' AND name = ?1)",
                    [**name],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let mut names: Vec<String> = DEFERRABLE.iter().filter(has).map(|name| (*name).to_string()).collect();
        names.sort();
        names
    }

    /// Every index of [`DEFERRABLE`], by name (the order the builds take).
    fn all() -> Vec<String> {
        let mut names: Vec<String> = DEFERRABLE.iter().map(|n| (*n).to_string()).collect();
        names.sort();
        names
    }

    /// The walk `scan` of `root` records the file `name` in `root` itself, its identity `file_ref` on `root`'s volume, in a
    /// batch of its own.
    fn record(c: &mut Catalog, scan: ScanId, root: &Location, name: &str, file_ref: u64) {
        let identity = FileIdentity::new(root.volume(), file_ref);
        let tx = c.tx().unwrap();
        let mut writer = tx.scan_writer(scan, root).unwrap();
        let folder = writer.folder(root).unwrap();
        let ext = Ext::of_name(name).unwrap();
        let file =
            ScannedFile { identity, name: &Name::from(name), ext, size: 1, mtime: 1, created: None, prior: None };
        assert_eq!(writer.record_file(&folder, &file, &mut left).unwrap(), Recorded::Changed, "a new file");
        drop(writer);
        tx.commit().unwrap();
    }

    /// A library folder's first walk, begun on an empty catalog, which set its indexes aside, recorded a file, and was
    /// stopped before its builds (its lease given back, its scan left unfinished): what an app closed mid-import leaves.
    fn stopped_first_walk(c: &mut Catalog, root: &Location) {
        assert!(c.add_root(root).unwrap());
        let scan = begin(c, root);
        assert_eq!(lease(c, scan, root).set_aside_indexes().unwrap(), all());
        record(c, scan, root, "a.jpg", 1);
        std::mem::ManuallyDrop::into_inner(lease(c, scan, root)).release().unwrap();
    }

    /// A first import's walk sets its indexes aside: they are owed, not drift, so another connection opens the catalog
    /// meanwhile; the reads that need them are gated, and their passes skipped. Made again, the catalog is this build's
    /// schema, the rows are gone, and a second build makes nothing.
    #[test]
    fn a_first_imports_indexes_are_set_aside_owed_gated_and_made_again() {
        let (path, mut c) = file_catalog("deferred-set-aside");
        let root = p(RULES, r"D:\x");
        // The import's lists read the roots: the walk's folder is one, as `stopped_first_walk` makes it.
        assert!(c.add_root(&root).unwrap());
        let roots = all_roots(&c);
        let scan = begin(&mut c, &root);
        let set_aside = lease(&mut c, scan, &root).set_aside_indexes().unwrap();
        assert_eq!(set_aside, all());
        assert!(present(&c).is_empty());
        assert_eq!(missing(&c.conn).unwrap().len(), DEFERRABLE.len());
        let other = Catalog::open(&path, RULES, Role::Lane).expect("set aside, not drift: the catalog opens");

        let import = other.import_cursor(&roots).err().unwrap();
        assert!(
            matches!(&import, Error::IndexesSetAside { names } if names == &["files_to_import".to_string()]),
            "{import:?}"
        );
        assert!(skip_while_upgrading(other.import_cursor(&roots)).unwrap().is_none(), "the pass is skipped");
        assert!(skip_while_upgrading(other.placeholders_cursor(&roots)).unwrap().is_none());
        assert!(skip_while_upgrading(other.walks_ready()).unwrap().is_none());
        assert!(skip_while_upgrading(other.thumb_walk_page(&roots, 1, None, 10)).unwrap().is_none());

        assert_eq!(c.build_set_aside(scan, NEVER).unwrap(), all());
        assert_eq!(present(&c), all());
        assert_eq!(c.indexes_built(), u64::try_from(DEFERRABLE.len()).unwrap());
        let rows: i64 = c.conn.query_row("SELECT count(*) FROM deferred_ddl", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0);
        assert_eq!(crate::schema::mismatch(&c.conn, crate::schema::current_expected().unwrap()).unwrap(), None);
        assert!(other.import_cursor(&roots).is_ok() && other.walks_ready().is_ok(), "the gates open");
        assert!(c.build_set_aside(scan, NEVER).unwrap().is_empty(), "made once");
    }

    /// A catalog with files keeps its indexes: a build covers the whole table, so only a first import sets them aside.
    #[test]
    fn a_catalog_with_files_sets_nothing_aside() {
        let (mut c, _) = one_file(RULES);
        let root = p(RULES, r"D:\x");
        let scan = begin(&mut c, &root);
        assert!(lease(&mut c, scan, &root).set_aside_indexes().unwrap().is_empty());
        assert_eq!(present(&c), all());
    }

    /// A library folder's first walk cut short leaves its rows and its indexes set aside: the next walk of the folder
    /// continues the first import, takes the indexes over (they stay set aside, under its scan), reads by identity again
    /// (its catalog has files), and makes them at its end.
    #[test]
    fn a_continued_first_import_takes_the_cut_short_walks_indexes_over() {
        let mut c = Catalog::prepare(std::path::Path::new(":memory:"), versions(), RULES).unwrap();
        let root = p(RULES, r"D:\x");
        stopped_first_walk(&mut c, &root);
        assert!(present(&c).is_empty(), "owed: the walk was stopped before its builds");
        let next = c.begin_scan(&root).unwrap();
        assert_eq!(next.set_aside_indexes().unwrap(), all(), "taken over");
        assert!(!next.began_empty.get(), "the catalog holds the first walk's rows");
        let scan = next.id();
        drop(next);
        let owner: i64 = c.conn.query_row("SELECT DISTINCT scan FROM deferred_ddl", [], |r| r.get(0)).unwrap();
        assert_eq!(owner, scan.get(), "the rows name the walk that continues");
        assert!(present(&c).is_empty(), "still set aside");
        assert_eq!(c.build_set_aside(scan, NEVER).unwrap(), all());
        assert_eq!(present(&c), all());
    }

    /// The first import is continued only while the library folder's first walk has not completed and the catalog holds
    /// its rows alone: another folder's files, a completed walk, or a file on another volume end it, and the indexes stay.
    #[test]
    fn a_first_import_is_continued_only_while_the_folder_holds_the_catalogs_rows_alone() {
        let root = p(RULES, r"D:\x");
        let continues = |c: &Catalog| crate::deferred_ddl::first_walk_continues(&c.conn, RULES, &root).unwrap();
        let fresh = || {
            let mut c = Catalog::prepare(std::path::Path::new(":memory:"), versions(), RULES).unwrap();
            stopped_first_walk(&mut c, &root);
            assert_eq!(c.build_orphaned(NEVER).unwrap(), all(), "the stopped walk's lease is gone");
            c
        };

        let c = fresh();
        assert!(continues(&c));
        let sub = p(RULES, r"D:\x\sub");
        assert!(!crate::deferred_ddl::first_walk_continues(&c.conn, RULES, &sub).unwrap(), "not a library folder");

        let mut c = fresh();
        let other = p(RULES, r"E:\y");
        assert!(c.add_root(&other).unwrap());
        let scan = begin(&mut c, &other);
        record(&mut c, scan, &other, "b.jpg", 2);
        assert!(!continues(&c), "another library folder has files");

        let mut c = fresh();
        let scan = begin(&mut c, &root);
        c.finish_scan(scan).unwrap();
        assert!(!continues(&c), "a walk of the folder completed");

        let mut c = fresh();
        let scan = begin(&mut c, &root);
        let tx = c.tx().unwrap();
        let mut writer = tx.scan_writer(scan, &root).unwrap();
        let folder = writer.folder(&root).unwrap();
        let (name, ext) = (Name::from("c.jpg"), Ext::of_name("c.jpg").unwrap());
        let identity = FileIdentity::new(root.volume() + 1, 3);
        let file = ScannedFile { identity, name: &name, ext, size: 1, mtime: 1, created: None, prior: None };
        assert_eq!(writer.record_file(&folder, &file, &mut left).unwrap(), Recorded::Changed, "a new file");
        drop(writer);
        tx.commit().unwrap();
        assert!(!continues(&c), "a file on another volume");
        let next = begin(&mut c, &root);
        assert!(lease(&mut c, next, &root).set_aside_indexes().unwrap().is_empty());
        assert_eq!(present(&c), all());
    }

    /// Only a listed index is owed: one missing that no walk set aside is drift, and the catalog is refused.
    #[test]
    fn an_index_missing_that_no_walk_set_aside_is_drift() {
        let (path, c) = file_catalog("deferred-unlisted");
        c.conn.execute_batch("DROP INDEX files_seq").unwrap();
        drop(c);
        let refused = Catalog::open(&path, RULES, Role::Lane).err().unwrap();
        assert!(
            matches!(&refused, Error::Refused { reason, .. } if matches!(reason.as_ref(), CatalogRefusal::Drift { .. })),
            "{refused:?}"
        );
    }

    /// `prepare` makes the indexes of a walk whose lease is gone (a crash), and leaves a live walk's to it: the catalog
    /// opens either way.
    #[test]
    fn prepare_makes_a_crashed_walks_indexes_and_leaves_a_live_walks() {
        let (path, mut c) = file_catalog("deferred-prepare");
        let root = p(RULES, r"D:\x");
        let scan = begin(&mut c, &root);
        assert_eq!(lease(&mut c, scan, &root).set_aside_indexes().unwrap(), all());
        drop(c);
        let c = Catalog::prepare(&path, versions(), RULES).unwrap();
        assert!(present(&c).is_empty(), "the walk's lease is live: its indexes are its own");
        let expire = "UPDATE scan_leases SET heartbeat = heartbeat - 2 * ?1";
        assert_eq!(c.conn.execute(expire, [SCAN_LEASE_SECS]).unwrap(), 1, "the one lease expires");
        drop(c);
        let c = Catalog::prepare(&path, versions(), RULES).unwrap();
        assert_eq!(present(&c), all(), "the lease expired: made at the start");
        assert!(missing(&c.conn).unwrap().is_empty());
        drop(c);
        drop(Catalog::open(&path, RULES, Role::Lane).expect("the catalog opens"));
    }

    /// The indexes of a first import stopped before its builds are left owed by `prepare` while its folder's walk is
    /// asked for and will continue the import (that walk takes them over), so the start does not build what the walk
    /// drops again; with no such walk asked for, `prepare` makes them (D4).
    #[test]
    fn prepare_leaves_a_stopped_first_imports_indexes_to_the_walk_that_continues_it() {
        let (path, mut c) = file_catalog("deferred-prepare-continued");
        let root = p(RULES, r"D:\x");
        stopped_first_walk(&mut c, &root);
        c.request_scan(&root).unwrap();
        drop(c);
        let c = Catalog::prepare(&path, versions(), RULES).unwrap();
        assert!(present(&c).is_empty(), "left to the walk that continues the import");
        drop(Catalog::open(&path, RULES, Role::Lane).expect("owed, not drift"));
        c.finish_scan_request(&root).unwrap();
        drop(c);
        let c = Catalog::prepare(&path, versions(), RULES).unwrap();
        assert_eq!(present(&c), all(), "no walk asked for: made at the start");
    }

    /// The app started again within a crashed walk's lease, so `prepare` left its indexes: the next walk makes them as it
    /// begins, once the lease has expired, and not before (a live walk's are its own).
    #[test]
    fn a_walk_makes_a_crashed_walks_indexes_once_its_lease_has_expired() {
        let mut c = Catalog::prepare(std::path::Path::new(":memory:"), versions(), RULES).unwrap();
        let root = p(RULES, r"D:\x");
        let crashed = begin(&mut c, &root);
        assert_eq!(lease(&mut c, crashed, &root).set_aside_indexes().unwrap(), all());
        assert!(c.build_orphaned(NEVER).unwrap().is_empty(), "the lease is live");
        let expire = "UPDATE scan_leases SET heartbeat = heartbeat - 2 * ?1";
        assert_eq!(c.conn.execute(expire, [SCAN_LEASE_SECS]).unwrap(), 1, "the one lease expires");
        assert_eq!(c.build_orphaned(NEVER).unwrap(), all());
        assert_eq!(present(&c), all());
        assert_eq!(c.indexes_built(), u64::try_from(DEFERRABLE.len()).unwrap(), "counted, so the lanes are woken");
    }

    /// A stop interrupts the build that runs (an app closing mid-build): its transaction rolls back, the index is not
    /// there and its row stays owed, and nothing else is made. Without the stop the same build runs to its end.
    #[test]
    fn a_stop_interrupts_the_running_build_and_leaves_it_owed() {
        let c = Catalog::prepare(std::path::Path::new(":memory:"), versions(), RULES).unwrap();
        // A table whose index calls `trip` per row: at row 1000 it asks for the stop (once armed), and from then on each
        // row takes a millisecond, so the build is still running when the stop is seen.
        let (stop, armed, slow) =
            (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
        let (stop_in, armed_in, slow_in) = (stop.clone(), armed, slow.clone());
        c.conn
            .create_scalar_function(
                "trip",
                1,
                FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
                move |ctx| {
                    let x: i64 = ctx.get(0)?;
                    if x == 1_000 && armed_in.swap(false, Ordering::SeqCst) {
                        slow_in.store(true, Ordering::SeqCst);
                        stop_in.store(true, Ordering::SeqCst);
                    }
                    if slow_in.load(Ordering::SeqCst) {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    Ok(x)
                },
            )
            .unwrap();
        c.conn
            .execute_batch(
                "CREATE TABLE t(x INTEGER);
                 INSERT INTO t WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 100000)
                     SELECT x FROM c;
                 INSERT INTO deferred_ddl(name, kind, sql, scan)
                     VALUES ('t_trip', 'index', 'CREATE INDEX t_trip ON t(trip(x))', 77);",
            )
            .unwrap();
        let scan = ScanId::new(77);
        let has_index = |c: &Catalog| -> bool {
            let sql = "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name = 't_trip')";
            c.conn.query_row(sql, [], |r| r.get(0)).unwrap()
        };
        let stopped = || stop.load(Ordering::SeqCst);
        let began = std::time::Instant::now();
        assert!(c.build_set_aside(scan, &stopped).unwrap().is_empty(), "stopped: nothing made");
        assert!(
            began.elapsed() < std::time::Duration::from_secs(30),
            "interrupted, not run out: {:?}",
            began.elapsed()
        );
        assert!(!has_index(&c), "the interrupted build rolled back");
        let owed: i64 =
            c.conn.query_row("SELECT count(*) FROM deferred_ddl WHERE name = 't_trip'", [], |r| r.get(0)).unwrap();
        assert_eq!(owed, 1, "still owed");
        assert!(c.conn.is_autocommit(), "no transaction left open");

        stop.store(false, Ordering::SeqCst);
        slow.store(false, Ordering::SeqCst);
        assert_eq!(c.build_set_aside(scan, &stopped).unwrap(), ["t_trip".to_string()]);
        assert!(has_index(&c));
    }
}
