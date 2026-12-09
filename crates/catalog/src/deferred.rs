//! The indexes a first import's walk sets aside (FAST_FIRST_IMPORT_PLAN step 1, V2): dropped for the walk's run, so its
//! batches don't keep them in order row by row, and made again from their saved statements once it ends, each in one
//! sorted pass.
//!
//! - **Set aside** ([`ScanLease::set_aside_indexes`]): only by a walk that begins on a catalog with no files (D2: a build
//!   covers every row of the table, so it pays only when the walk writes nearly all of them). In one transaction, each
//!   index of [`DEFERRABLE`] gets its row in `deferred_ddl` (its name, its statement, the walk's scan) and is dropped.
//! - **Owed, not drift:** a listed index the file lacks is left out of the schema check (`schema::mismatch`), so every
//!   connection opens meanwhile, in this process or another.
//! - **Gated:** a read that names a listed index (`INDEXED BY`) or needs it to be fast waits for it ([`gate`]): its pass
//!   is skipped for the run (`Error::IndexesSetAside`, `skip_while_upgrading`), and the lane that walked wakes the others
//!   once the indexes are back (`Catalog::indexes_built`).
//! - **Made again** ([`Catalog::build_set_aside`]): by the walk when it ends, however it ends; and the rows of a walk whose
//!   lease is gone (a crash) by `Catalog::prepare` (D4), or, when the app started again within that lease, by the next
//!   walk as it begins ([`Catalog::build_orphaned`]). One index per transaction, each idempotent (the row is read again in
//!   the transaction, and the index is made only when the file lacks it), so two builders in turn make each once.
//!
//! **The WAL (D18).** A build is one statement, so its index goes into the WAL whole: at 100M files that is past the
//! 512 MiB ceiling, by one index at most (user decision, 2026-12-09). A TRUNCATE checkpoint follows each build, so the
//! overshoot lasts one build.

use std::time::Instant;

use rusqlite::{Connection, OptionalExtension, params};

use crate::core::Catalog;
use crate::error::{Error, Result};
use crate::scan_lease::ScanLease;
use crate::transaction::{checkpoint_truncate_by, write_transaction};
use crate::types::SCAN_LEASE_SECS;

/// The indexes a first import sets aside: written in near-random order per new row, and read by no statement of the walk
/// (each reader is gated, [`gate`]). Measured at 1M files (FAST_FIRST_IMPORT_PLAN, Results): each of these two saved the
/// walk about 2.4 s for a 0.8 s build; `files_seq` saved 0.3 s for a 0.4 s build and `links_name` none for 0.8 s, so those
/// stay live (step N). The gates name what each read needs, whatever is set aside: a row an older set left is still made
/// again from its statement.
pub(crate) const DEFERRABLE: &[&str] = &["files_to_import", "files_present_order"];

/// What the import's list reads (`cursors::import_cursor`): the pending files by volume and place.
pub(crate) const IMPORT_NEEDS: &[&str] = &["files_to_import"];
/// What the pairing's work list reads (`work::PRESENT`, `work::PRESENT_PENDING`).
pub(crate) const PAIRING_NEEDS: &[&str] = &["files_present_order", "files_to_import"];
/// What the placeholders' and thumbnails' walks read: the present files in place order, and the changes since a mark.
pub(crate) const WALKS_NEED: &[&str] = &["files_present_order", "files_seq"];

/// Whether `conn`'s catalog has the table of set-aside objects (a catalog of an earlier version, judged before its
/// migration, does not).
fn has_table(conn: &Connection) -> Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM main.sqlite_schema WHERE type = 'table' AND name = 'deferred_ddl')",
        )?
        .query_row([], |r| r.get(0))?)
}

/// The objects set aside that the file lacks, each by its kind and name: owed, so not drift (`schema::mismatch`).
pub(crate) fn missing(conn: &Connection) -> Result<Vec<(String, String)>> {
    if !has_table(conn)? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare_cached(
        "SELECT kind, name FROM deferred_ddl
         WHERE NOT EXISTS (SELECT 1 FROM main.sqlite_schema s WHERE s.name = deferred_ddl.name) ORDER BY name",
    )?;
    Ok(stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
}

/// Checks that none of the indexes `needs` names is set aside: [`Error::IndexesSetAside`] names those that are. The reads
/// that need one call it before they read, so their pass is skipped for the run rather than failed or left scanning.
pub(crate) fn gate(conn: &Connection, needs: &[&str]) -> Result<()> {
    let owed: Vec<String> =
        missing(conn)?.into_iter().map(|(_, name)| name).filter(|n| needs.contains(&n.as_str())).collect();
    if owed.is_empty() { Ok(()) } else { Err(Error::IndexesSetAside { names: owed }) }
}

impl ScanLease<'_> {
    /// Sets aside the indexes of `DEFERRABLE` (this module's set) for this walk, when the catalog has no files (D2): each
    /// one's statement is saved in `deferred_ddl` under the walk's scan and the index dropped, in one transaction. The
    /// names set aside; none on a catalog with files, or with an index already set aside (another walk's, or a crashed
    /// one's that `prepare` has not made yet).
    pub fn set_aside_indexes(&self) -> Result<Vec<String>> {
        let span = pg_span::pg_span!(
            tracing::Level::INFO,
            "scan.defer",
            scan_id = self.id().get(),
            set_aside = tracing::field::Empty
        );
        let _entered = span.enter();
        let tx = write_transaction(&self.conn)?;
        self.held().hold(&tx)?;
        let empty: bool = tx.query_row("SELECT NOT EXISTS (SELECT 1 FROM files)", [], |r| r.get(0))?;
        // The walk of an empty catalog reads no rows by identity (`ScanLease::prior_states`), whether or not it sets
        // anything aside.
        self.began_empty.set(empty);
        let listed: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM deferred_ddl)", [], |r| r.get(0))?;
        if !empty || listed {
            span.record("set_aside", 0);
            return Ok(Vec::new());
        }
        let mut names = Vec::new();
        for &name in DEFERRABLE {
            let sql: Option<String> = tx
                .query_row("SELECT sql FROM main.sqlite_schema WHERE type = 'index' AND name = ?1", [name], |r| {
                    r.get(0)
                })
                .optional()?;
            let Some(sql) = sql else { continue };
            tx.execute(
                "INSERT INTO deferred_ddl(name, kind, sql, scan) VALUES (?1, 'index', ?2, ?3)",
                params![name, sql, self.id().get()],
            )?;
            // The name is one of `DEFERRABLE`'s constants, not input.
            tx.execute_batch(&format!("DROP INDEX {name}"))?;
            names.push(name.to_string());
        }
        tx.commit()?;
        span.record("set_aside", names.len());
        Ok(names)
    }
}

impl Catalog {
    /// Makes again the indexes set aside by the walk `scan` ([`ScanLease::set_aside_indexes`]): the walk's end, however it
    /// ended. The names made.
    pub fn build_set_aside(&self, scan: pg_model::ids::ScanId) -> Result<Vec<String>> {
        let built = build(&self.conn, Some(scan.get()))?;
        self.indexes_built.set(self.indexes_built.get() + pg_model::num::count_u64(built.len()));
        Ok(built)
    }

    /// Makes the indexes set aside by walks whose lease is gone (this module's `orphaned`): a walk calls it as it begins.
    /// A crash's are `prepare`'s to make, but the app starts again within the dead walk's lease, which still looks live
    /// then; the walk of that folder is asked for again, and once the lease has expired and it begins, it makes them. The
    /// names made.
    pub fn build_orphaned(&self) -> Result<Vec<String>> {
        let built = build_orphaned(&self.conn)?;
        self.indexes_built.set(self.indexes_built.get() + pg_model::num::count_u64(built.len()));
        Ok(built)
    }

    /// How many set-aside indexes this connection has made again: a lane that reads it before and after a walk knows the
    /// other lanes' skipped passes can run now.
    pub fn indexes_built(&self) -> u64 {
        self.indexes_built.get()
    }

    /// Whether the thumbnails' and the placeholders' walks can read: [`Error::IndexesSetAside`] while a first import's walk
    /// has the indexes they read set aside. Their passes ask first, through `skip_while_upgrading`, and are skipped for the
    /// run (their pages are gated too, `thumb_walk_page`, `placeholders_cursor`).
    pub fn walks_ready(&self) -> Result<()> {
        gate(&self.conn, WALKS_NEED)
    }
}

/// The indexes `prepare` finds owed: those set aside by walks whose lease is gone (a crash, or a process that ended before
/// its walk's builds). A live walk's are its own to make.
pub(crate) fn orphaned(conn: &Connection) -> Result<Vec<String>> {
    if !has_table(conn)? {
        return Ok(Vec::new());
    }
    owed(conn, None)
}

/// Makes the [`orphaned`] indexes. The names made.
pub(crate) fn build_orphaned(conn: &Connection) -> Result<Vec<String>> {
    if !has_table(conn)? {
        return Ok(Vec::new());
    }
    build(conn, None)
}

/// The set-aside indexes of the walk `scan` (`Some`), or of every walk whose lease is gone (`None`: none in `scan_leases`
/// with a heartbeat within [`SCAN_LEASE_SECS`], the lease's own expiry), by name.
fn owed(conn: &Connection, scan: Option<i64>) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT d.name FROM deferred_ddl d
         WHERE ?1 IS NULL AND NOT EXISTS (SELECT 1 FROM scan_leases l
                                          WHERE l.id = d.scan AND l.heartbeat >= unixepoch() - ?2)
            OR d.scan = ?1
         ORDER BY d.name",
    )?;
    Ok(stmt.query_map(params![scan, SCAN_LEASE_SECS], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

/// Makes the [`owed`] indexes of `scan`, one per transaction: the row read again in it, the index made when the file lacks
/// it, the row deleted. A TRUNCATE checkpoint follows each build (the WAL held the whole index, past the ceiling: the
/// module's docs); a busy one is said and left to the next checkpoint. Each build is the span `scan.index`, with its name
/// and its time.
fn build(conn: &Connection, scan: Option<i64>) -> Result<Vec<String>> {
    let names = owed(conn, scan)?;
    if names.is_empty() {
        return Ok(names);
    }
    // The builds' sorts run on [`BUILD_THREADS`] helper threads of SQLite's (`PRAGMA threads`), and the connection is set
    // back to what it had however the builds end.
    let before: i64 = conn.query_row("PRAGMA threads", [], |r| r.get(0))?;
    conn.pragma_update(None, "threads", BUILD_THREADS)?;
    let built = build_each(conn, names);
    let restored = conn.pragma_update(None, "threads", before);
    let built = built?;
    restored?;
    Ok(built)
}

/// The helper threads an index build's sort may use (`PRAGMA threads`): a build sorts every row of its table, which on a
/// large catalog runs as sorted runs merged at the end, and the runs are sorted and merged on these threads beside the
/// connection's own. A fixed count chosen for speed; each thread's buffer is the connection's cache size at most.
const BUILD_THREADS: i64 = 4;

/// [`build`]'s loop: each of `names` made in a transaction of its own, then the WAL emptied.
fn build_each(conn: &Connection, names: Vec<String>) -> Result<Vec<String>> {
    let mut built = Vec::new();
    for name in names {
        let span = pg_span::pg_span!(tracing::Level::INFO, "scan.index", index = %name, ms = tracing::field::Empty);
        let _entered = span.enter();
        let began = Instant::now();
        let tx = write_transaction(conn)?;
        let sql: Option<String> =
            tx.query_row("SELECT sql FROM deferred_ddl WHERE name = ?1", [&name], |r| r.get(0)).optional()?;
        let Some(sql) = sql else { continue };
        let present: bool =
            tx.query_row("SELECT EXISTS (SELECT 1 FROM main.sqlite_schema WHERE name = ?1)", [&name], |r| r.get(0))?;
        if !present {
            let _statement = pg_span::in_statement("scan.index");
            tx.execute_batch(&sql)?;
        }
        tx.execute("DELETE FROM deferred_ddl WHERE name = ?1", [&name])?;
        tx.commit()?;
        span.record("ms", u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX));
        if let Err(error) = checkpoint_truncate_by(conn, "scan.index") {
            tracing::info!(index = %name, error = %error, "the WAL after an index build was not emptied; the next checkpoint merges it");
        }
        built.push(name);
    }
    Ok(built)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use pg_model::refusal::CatalogRefusal;
    use pg_model::rules::PathRules;

    use super::*;
    use crate::test_support::{begin, lease, one_file, p, versions};
    use crate::types::VolumeSet;
    use crate::{Role, skip_while_upgrading};

    const RULES: PathRules = pg_platform::native::PATH_RULES;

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

    /// A first import's walk sets its indexes aside: they are owed, not drift, so another connection opens the catalog
    /// meanwhile; the reads that need them are gated, and their passes skipped. Made again, the catalog is this build's
    /// schema, the rows are gone, and a second build makes nothing.
    #[test]
    fn a_first_imports_indexes_are_set_aside_owed_gated_and_made_again() {
        let (path, mut c) = file_catalog("deferred-set-aside");
        let root = p(RULES, r"D:\x");
        let scan = begin(&mut c, &root);
        let mut set_aside = lease(&mut c, scan, &root).set_aside_indexes().unwrap();
        set_aside.sort();
        assert_eq!(set_aside, all());
        assert!(present(&c).is_empty());
        assert_eq!(missing(&c.conn).unwrap().len(), DEFERRABLE.len());
        let other = Catalog::open(&path, RULES, Role::Lane).expect("set aside, not drift: the catalog opens");

        let import = other.import_cursor(&VolumeSet::All).err().unwrap();
        assert!(
            matches!(&import, Error::IndexesSetAside { names } if names == &["files_to_import".to_string()]),
            "{import:?}"
        );
        assert!(skip_while_upgrading(other.import_cursor(&VolumeSet::All)).unwrap().is_none(), "the pass is skipped");
        assert!(skip_while_upgrading(other.placeholders_cursor(&VolumeSet::All)).unwrap().is_none());
        assert!(skip_while_upgrading(other.walks_ready()).unwrap().is_none());
        assert!(skip_while_upgrading(other.thumb_walk_page(1, None, 10)).unwrap().is_none());

        assert_eq!(c.build_set_aside(scan).unwrap(), all());
        assert_eq!(present(&c), all());
        assert_eq!(c.indexes_built(), u64::try_from(DEFERRABLE.len()).unwrap());
        let rows: i64 = c.conn.query_row("SELECT count(*) FROM deferred_ddl", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0);
        assert_eq!(crate::schema::mismatch(&c.conn, crate::schema::current_expected().unwrap()).unwrap(), None);
        assert!(other.import_cursor(&VolumeSet::All).is_ok() && other.walks_ready().is_ok(), "the gates open");
        assert!(c.build_set_aside(scan).unwrap().is_empty(), "made once");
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
        lease(&mut c, scan, &root).set_aside_indexes().unwrap();
        drop(c);
        let c = Catalog::prepare(&path, versions(), RULES).unwrap();
        assert!(present(&c).is_empty(), "the walk's lease is live: its indexes are its own");
        c.conn.execute("UPDATE scan_leases SET heartbeat = heartbeat - 2 * ?1", [SCAN_LEASE_SECS]).unwrap();
        drop(c);
        let c = Catalog::prepare(&path, versions(), RULES).unwrap();
        assert_eq!(present(&c), all(), "the lease expired: made at the start");
        assert!(missing(&c.conn).unwrap().is_empty());
        drop(c);
        Catalog::open(&path, RULES, Role::Lane).unwrap();
    }

    /// The app started again within a crashed walk's lease, so `prepare` left its indexes: the next walk makes them as it
    /// begins, once the lease has expired, and not before (a live walk's are its own).
    #[test]
    fn a_walk_makes_a_crashed_walks_indexes_once_its_lease_has_expired() {
        let mut c = Catalog::prepare(std::path::Path::new(":memory:"), versions(), RULES).unwrap();
        let root = p(RULES, r"D:\x");
        let crashed = begin(&mut c, &root);
        lease(&mut c, crashed, &root).set_aside_indexes().unwrap();
        assert!(c.build_orphaned().unwrap().is_empty(), "the lease is live");
        c.conn.execute("UPDATE scan_leases SET heartbeat = heartbeat - 2 * ?1", [SCAN_LEASE_SECS]).unwrap();
        assert_eq!(c.build_orphaned().unwrap(), all());
        assert_eq!(present(&c), all());
        assert_eq!(c.indexes_built(), u64::try_from(DEFERRABLE.len()).unwrap(), "counted, so the lanes are woken");
    }

    /// A file of an earlier version has no table of set-aside objects: none is owed.
    #[test]
    fn a_file_without_the_table_owes_nothing() {
        let conn = Connection::open_in_memory().unwrap();
        assert!(missing(&conn).unwrap().is_empty() && orphaned(&conn).unwrap().is_empty());
    }
}
