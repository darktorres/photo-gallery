//! The catalog's type, `Catalog`: its connection, its path rules and its hold on the file, with the methods that need
//! nothing else of the crate (the connection's settings and page cache, its WAL, and the read-only [`Reader`]s).
//! Its preparation and opening are in `open`, its transaction `Tx` in `tx`, and a walk's lease `ScanLease` in
//! `scan_lease`. Every other concern's methods are in its own module's `impl Catalog` (`roots`, `lookup`, `work`,
//! `borders`, `browse`, `queue`, `dups`, `inbox`, `ledger`, `lifecycle`'s and the rest); this module calls none of them.

use std::collections::BTreeSet;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use std::path::{Path, PathBuf};

use pg_dbfile::CheckpointMode;
use rusqlite::{Connection, OpenFlags};

use pg_model::num::count_u64;
use pg_model::rules::PathRules;

use crate::cache::CacheTally;
use crate::error::{Error, Result};
use crate::role::Role;
use crate::schema::register;
use crate::seen_count::SeenCount;
use crate::transaction::{caller_here, checkpoint, checkpoint_truncate_by};
use crate::types::Rebuilt;

/// An open catalog: its connection, the path rules its paths are stored under, and the hold on the file while it is open.
pub struct Catalog {
    /// The connection's entry in the page-cache registry ([`crate::cache`]). Declared before `conn`, so the entry is removed
    /// before the connection closes.
    pub(crate) _cache: CacheTally,
    pub(crate) conn: Connection,
    /// The path rules the catalog's paths are stored under (`meta.path_rules`, checked when it opens).
    pub(crate) rules: PathRules,
    /// What this connection is for ([`Role`]): its cache was set from it, and the census labels it with it.
    pub(crate) role: Role,
    /// The catalog this build moved aside to make this one, when [`Catalog::prepare`] made one.
    pub(crate) rebuilt: Option<Rebuilt>,
    /// The shared hold on the file (`pg_dbfile::Live`) for as long as the catalog is open: a rebuild elsewhere waits
    /// for it to go. `None` for `:memory:`. Declared after `conn`, so it is released after the connection closes.
    pub(crate) _live: Option<pg_dbfile::Live>,
    /// The scratch folder of SQLite's temporary files (D21), claimed for the life of the process (`open::claim_temp`), so
    /// it stays valid for every connection that took it. `None` for `:memory:`.
    pub(crate) temp: Option<PathBuf>,
    /// How many PASSIVE checkpoints this catalog has run ([`Catalog::checkpoint_passive`]).
    pub(crate) passive: AtomicU64,
    /// The rows this connection's walk has marked in its set (`temp.scan_seen`), and the fresh ones: the pairing's total,
    /// and the gauges' share of the process ([`SeenCount`]).
    pub(crate) seen: SeenCount,
    /// The set-aside indexes this connection has made again (`Catalog::indexes_built`).
    pub(crate) indexes_built: std::cell::Cell<u64>,
}

impl Catalog {
    /// A number that changes when another connection (in this process or another) commits a change to the catalog:
    /// what tells a poll that something it reads may have changed. Read outside a transaction.
    pub fn data_version(&self) -> Result<i64> {
        Ok(self.conn.query_row("PRAGMA data_version", [], |r| r.get(0))?)
    }

    /// Merge the WAL into the file, then close the connection (on drop, too, without the merge). The last connection
    /// to a file to close deletes its WAL; the merge keeps the file whole if the process ends before the others close.
    /// A merge that another connection's pages kept from finishing is an error ([`Error::WalNotMerged`]). The merge is
    /// recorded as `catalog.checkpoint` with the caller `catalog.close`.
    pub fn close(self) -> Result<()> {
        checkpoint_truncate_by(&self.conn, "catalog.close")
    }

    /// Move the WAL's finished pages into the file, without waiting for readers (PASSIVE). The thread that wrote the WAL
    /// calls this at the end of its work (a lane's round, a removal's deletes, the writeback's drain), so no writer's commit
    /// pays for the checkpoint (`SETTINGS` turns the automatic one off). A reader in the way is not an error: the pages it
    /// holds are moved by a later checkpoint.
    ///
    /// Recorded as [`Catalog::checkpoint_passive_by`] records it, with the current span's name as the caller (`unnamed`
    /// outside every span). A caller that can name itself calls that instead.
    pub fn checkpoint_passive(&self) -> Result<()> {
        self.checkpoint_passive_by(caller_here()).map(|_| ())
    }

    /// [`Catalog::checkpoint_passive`], run as the named statement `wal_checkpoint(passive)` and recorded as the event
    /// `catalog.checkpoint` with `caller` (the code that asked for it: `lane.round`, `removal`, `writeback.drain`), the
    /// mode, SQLite's result row (`busy`, `log_frames`, `ckpt_frames`), the frames it left, the WAL file's bytes before and
    /// after, and its time. Returns what it did.
    pub fn checkpoint_passive_by(&self, caller: &str) -> Result<pg_dbfile::Checkpoint> {
        let done = checkpoint(&self.conn, CheckpointMode::Passive, caller)?;
        // The one writer is the thread that holds this catalog: `Catalog` is `!Sync` (its connection and its `Cell`), so no
        // other thread can reach the counter. A load and a store are therefore the count.
        self.passive.store(self.passive.load(Ordering::SeqCst) + 1, Ordering::SeqCst);
        Ok(done)
    }

    /// How many PASSIVE checkpoints this catalog has run. The writers' call sites are checked through it: a lane's round,
    /// a removal's deletes and a writeback drain each run one.
    pub fn passive_checkpoints(&self) -> u64 {
        self.passive.load(Ordering::SeqCst)
    }

    /// The WAL file's size in bytes: `0` for an in-memory catalog, which has none (`pg_dbfile::wal_bytes`).
    pub fn wal_bytes(&self) -> Result<u64> {
        Ok(pg_dbfile::wal_bytes(&self.conn))
    }

    /// A PASSIVE checkpoint when the WAL is over `bytes`; `true` when it ran. For a writer that is not one of the three
    /// threads above and so has no round or drain to checkpoint at its end (the session's saves): its writes are bounded
    /// by this, and the checkpoint is not a commit's. Recorded with the current span's name as its caller; see
    /// [`Catalog::checkpoint_if_wal_over_by`].
    pub fn checkpoint_if_wal_over(&self, bytes: u64) -> Result<bool> {
        self.checkpoint_if_wal_over_by(bytes, caller_here())
    }

    /// [`Catalog::checkpoint_if_wal_over`], its checkpoint recorded with `caller` ([`Catalog::checkpoint_passive_by`]).
    pub fn checkpoint_if_wal_over_by(&self, bytes: u64, caller: &str) -> Result<bool> {
        if self.wal_bytes()? <= bytes {
            return Ok(false);
        }
        self.checkpoint_passive_by(caller).map(|_| true)
    }
}

/// The catalog files this process has opened, for the gauge `catalog.wal_ckpt_lag_frames`. Grows with the files opened
/// (one in the app), not with the library.
static CATALOG_FILES: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Registers the gauge `catalog.wal_ckpt_lag_frames` (idempotent, as every gauge is) and adds `file`, a catalog file just
/// opened (`None` in memory), to the files it reads. Its value is the sum over those files of the WAL frames no checkpoint
/// has moved into the file yet, as this process last saw them (`pg_dbfile::wal_lag_frames`): the catalog turns the
/// automatic checkpoint off (`SETTINGS`), so this is the lag its writers' checkpoints leave, and its growth between them.
/// Derived from the commits' WAL hook and the checkpoints' result rows, so reading it costs no statement.
pub(crate) fn register_wal_gauge(file: Option<&str>) {
    if let Some(file) = file.filter(|f| !f.is_empty()) {
        let mut files = CATALOG_FILES.lock().unwrap_or_else(PoisonError::into_inner);
        if !files.contains(file) {
            files.extend([file.to_owned()]);
        }
    }
    pg_span::gauge("catalog.wal_ckpt_lag_frames", || {
        let files = CATALOG_FILES.lock().unwrap_or_else(PoisonError::into_inner);
        files.iter().map(|file| u64::from(pg_dbfile::wal_lag_frames(file))).sum()
    });
}

impl Catalog {
    /// The path rules the catalog's paths are stored under.
    pub fn rules(&self) -> PathRules {
        self.rules
    }

    /// What this connection is for ([`Role`]): the census and the log name it by this.
    pub fn role(&self) -> Role {
        self.role
    }

    /// The catalog this build moved aside to make this one, when [`Catalog::prepare`] did; `None` when the catalog was
    /// kept (or opened with [`Catalog::open`]).
    pub fn rebuilt(&self) -> Option<&Rebuilt> {
        self.rebuilt.as_ref()
    }

    /// The id made with the catalog (`meta.catalog_id`).
    pub fn catalog_id(&self) -> Result<String> {
        Ok(self.conn.query_row("SELECT value FROM meta WHERE key = 'catalog_id'", [], |r| r.get(0))?)
    }

    /// Stop the statements on this connection while `cancel` is set (from any thread): each fails with an error for
    /// which [`Error::Interrupted`] is returned, including those started after it was set, until it is cleared. Unlike
    /// SQLite's interrupt, which only reaches the statements running at that moment, it can't fall between two
    /// statements of a read.
    pub fn cancel_when(&mut self, cancel: Arc<AtomicBool>) -> Result<()> {
        // Checked every 1000 virtual-machine steps: microseconds. Replaces the handler every connection installed at open.
        Ok(pg_dbfile::install_progress(&mut self.conn, Some(cancel))?)
    }

    /// Give back this connection's page cache (the reader does it after each list it made).
    pub fn release_memory(&self) -> Result<()> {
        Ok(self.conn.release_memory()?)
    }

    /// Set this connection's page cache to `bytes`. Every connection starts with its role's (`Role::cache_size`); the grid
    /// reader's is large, since its reads touch most of the catalog, and it gives the pages back after each read.
    pub fn set_cache_size(&self, bytes: u64) -> Result<()> {
        Ok(pg_dbfile::set_cache_size(&self.conn, bytes)?)
    }

    /// How long a statement on this connection waits for a lock another connection holds before it fails with
    /// `SQLITE_BUSY` ([`Error::is_busy`]). Every connection starts at `pg_dbfile::BUSY_TIMEOUT`; a writer
    /// that retries on its own, and checks for a stop between tries, sets a shorter one.
    pub fn set_busy_timeout(&self, timeout: Duration) -> Result<()> {
        Ok(self.conn.busy_timeout(timeout)?)
    }

    /// A connection of its own for one long read ([`Reader`]), whose page cache is at most `cache` bytes and goes when
    /// it is dropped: a read of a whole table (the pairing pass's) leaves neither its pages in this connection's cache
    /// (the catalog's own, its role's) nor the cache in the process. It opens the same file read-only, so it needs no
    /// check of the schema (this connection's open made it), and this catalog's shared hold on the file keeps a rebuild
    /// out. An in-memory catalog (the tests') has no file another connection could open: its reads run on this one.
    pub fn reader(&self, cache: u64) -> Result<Reader<'_>> {
        let Some(file) = self.file() else {
            return Ok(Reader { catalog: self, own: None, cache });
        };
        Ok(Reader { catalog: self, own: Some(read_only(file, self.rules, cache, self.temp_folder())?), cache })
    }

    /// The scratch folder of the catalog's temporary files (D21), `None` in memory. Every connection the catalog opens for
    /// its file takes it ([`crate::schema::set_temp_directory`]).
    pub(crate) fn temp_folder(&self) -> Option<&Path> {
        self.temp.as_deref()
    }

    /// The catalog's file, `None` in memory: what a [`crate::roots::FolderRowReader`] opens.
    pub fn file(&self) -> Option<&str> {
        self.conn.path().filter(|f| !f.is_empty())
    }

    /// Bound this connection's page cache to `bytes` until the guard is dropped, which restores the cache's size and
    /// gives back the pages over it (`sqlite3_db_release_memory`), however the holder leaves (an error, a stop, a panic).
    /// The pairing pass's writes read every owed analysis through this connection, which would otherwise fill its cache
    /// and keep it filled after the pass (the app keeps its catalog open across passes).
    pub fn bounded_cache(&mut self, bytes: u64) -> Result<BoundedCache<'_>> {
        let before = pg_dbfile::cache_size(&self.conn)?;
        pg_dbfile::set_cache_size(&self.conn, bytes)?;
        Ok(BoundedCache { catalog: self, before })
    }

    /// Raise this connection's page cache to at least `bytes` until the guard is dropped, which restores and gives back
    /// as [`Catalog::bounded_cache`] does; a cache already that large is left as it is. A walk holds it (`pg_scan`): its
    /// batches insert into the tables' and indexes' pages across the catalog, which a writer's small cache keeps reading
    /// again and spilling (FAST_FIRST_IMPORT_PLAN step K). A fixed size chosen for speed, held only for the walk.
    pub fn cache_at_least(&mut self, bytes: u64) -> Result<BoundedCache<'_>> {
        let before = pg_dbfile::cache_size(&self.conn)?;
        if before < bytes {
            pg_dbfile::set_cache_size(&self.conn, bytes)?;
        }
        Ok(BoundedCache { catalog: self, before })
    }
}

/// A read-only connection to the catalog's `file` with a page cache of `cache` bytes: a [`Reader`]'s. It has the
/// catalog's functions (its reads seek and order by the name key), under the catalog's `rules`.
/// `temp` is the catalog's scratch folder for its temporary files (D21), when it has one.
pub(crate) fn read_only(file: &str, rules: PathRules, cache: u64, temp: Option<&Path>) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    pg_dbfile::configure_sqlite();
    let mut conn =
        Connection::open_with_flags(file, flags).map_err(|e| Error::step(format!("catalog {file}: opening it"), e))?;
    pg_dbfile::install_progress(&mut conn, None)?;
    conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)?;
    pg_dbfile::set_cache_size(&conn, cache)?;
    if let Some(folder) = temp {
        crate::schema::set_temp_directory(&conn, folder)
            .map_err(|e| Error::step(format!("catalog {file}: its temporary folder"), e))?;
    }
    register(&conn, rules)?;
    Ok(conn)
}

/// A read of the catalog on a connection of its own ([`Catalog::reader`]), or on the catalog's when it is in memory.
pub struct Reader<'c> {
    catalog: &'c Catalog,
    /// The read-only connection; `None` for an in-memory catalog, whose reads run on its own connection.
    own: Option<Connection>,
    /// Its page cache, in bytes: the budget a read on several connections shares ([`Reader::opener`]).
    cache: u64,
}

impl Reader<'_> {
    /// The connection the reads run on.
    pub(crate) fn conn(&self) -> &Connection {
        self.own.as_ref().unwrap_or(&self.catalog.conn)
    }

    /// What opens more read-only connections to the file, for a read split over `n`: each gets an `n`th of this
    /// reader's cache, so the read's connections share its budget. `None` in memory, where there is one connection.
    pub(crate) fn opener(&self, n: usize) -> Option<ReadOnly> {
        let file = self.own.as_ref().and_then(|_| self.catalog.file())?;
        let share = self.cache / count_u64(n.max(1));
        Some(ReadOnly {
            file: file.to_owned(),
            rules: self.catalog.rules,
            cache: share,
            temp: self.catalog.temp_folder().map(Path::to_path_buf),
        })
    }
}

/// Opens read-only connections to a catalog's file ([`Reader::opener`]), on any thread.
pub(crate) struct ReadOnly {
    file: String,
    rules: PathRules,
    /// Each connection's page cache, in bytes.
    cache: u64,
    /// The catalog's scratch folder for temporary files (D21), copied: the catalog's claim keeps it while the catalog lives.
    temp: Option<PathBuf>,
}

impl ReadOnly {
    pub(crate) fn open(&self) -> Result<Connection> {
        read_only(&self.file, self.rules, self.cache, self.temp.as_deref())
    }
}

/// The catalog with its connection's page cache bounded ([`Catalog::bounded_cache`]); used as the catalog, through
/// `Deref`. Dropping it restores the cache.
pub struct BoundedCache<'c> {
    catalog: &'c mut Catalog,
    /// The cache's size before, in bytes.
    before: u64,
}

impl Deref for BoundedCache<'_> {
    type Target = Catalog;

    fn deref(&self) -> &Catalog {
        &*self.catalog
    }
}

impl DerefMut for BoundedCache<'_> {
    fn deref_mut(&mut self) -> &mut Catalog {
        &mut *self.catalog
    }
}

impl Drop for BoundedCache<'_> {
    /// A drop cannot return an error: a pragma that fails leaves the cache bounded, which costs only speed, and is logged.
    fn drop(&mut self) {
        if let Err(e) = pg_dbfile::set_cache_size(&self.catalog.conn, self.before) {
            tracing::warn!(error = %e, "catalog.bounded_cache.restore_failed");
        }
        if let Err(e) = self.catalog.conn.release_memory() {
            tracing::warn!(error = %e, "catalog.bounded_cache.release_failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Catalog;
    use crate::browse::fixtures::{spelled, under_both_rules};
    use crate::fixture::{self, raw};
    use crate::test_support::*;
    use crate::types::Recorded;
    use crate::{Error, ScannedFile, queue};
    use pg_dbfile::cache_size;
    use pg_model::bytes::ByteUnits;
    use pg_model::ids::{FileId, FileIdentity, FolderId};
    use pg_model::media::{Ext, Kind};
    use pg_model::name::Name;
    use pg_model::rules::PathRules;
    use pg_model::turns::Turns;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    /// The one-time upgrade's record carries both versions and where the old file is kept. The copy's path is this test's
    /// own, so the record is found among any other thread's.
    #[test]
    fn the_upgrade_record_names_both_versions_and_the_copy() {
        let copy = r"D:\c\catalog.sqlite.pre-v18.bak";
        let ((), records) = pg_testkit::capture(|| crate::open::note_upgrade(18, 20, Some(Path::new(copy))));
        let Some(upgrade) = records.iter().find(|r| r.field("copy") == Some(copy)) else {
            panic!("no upgrade record among {records:?}");
        };
        assert_eq!(upgrade.level, tracing::Level::INFO);
        assert_eq!(upgrade.field("from"), Some("18"));
        assert_eq!(upgrade.field("to"), Some("20"));
        // An upgrade that keeps no copy names none.
        let ((), records) = pg_testkit::capture(|| crate::open::note_upgrade(1018, 1020, None));
        let Some(upgrade) = records.iter().find(|r| r.field("from") == Some("1018")) else {
            panic!("no upgrade record among {records:?}");
        };
        assert_eq!((upgrade.field("to"), upgrade.field("copy")), (Some("1020"), None));
    }

    /// The bundled SQLite is built with the photo gallery's defaults (the fork's `photo-gallery-defaults` feature): no
    /// process-wide memory statistics, and a lookaside of 200 slots of 1200 bytes.
    #[test]
    fn sqlite_is_built_with_the_photo_gallery_defaults() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let options: Vec<String> = conn
            .prepare("PRAGMA compile_options")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(options.iter().any(|o| o == "DEFAULT_MEMSTATUS=0"), "{options:?}");
        // SQLite prints this option's value with a trailing comma (its `CTIMEOPT_VAL` for a value with a comma).
        assert!(options.iter().any(|o| o.trim_end_matches(',') == "DEFAULT_LOOKASIDE=1200,200"), "{options:?}");
    }

    fn roots_never_nest(rules: PathRules) {
        let c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        assert!(c.add_root(&p(rules, r"D:\a\b")).unwrap());
        assert!(c.add_root(&p(rules, r"D:\a\bc")).unwrap());
        // The same folder spelled another way: on Windows another drive letter and case, which the root covers. POSIX
        // names are case-sensitive, so there the spelling is the same path.
        let same_folder = match rules {
            PathRules::Windows => r"d:\A\b\c",
            PathRules::Posix => "/a/b/c",
        };
        assert!(!c.add_root(&p(rules, same_folder)).unwrap(), "inside an existing root");
        assert!(c.add_root(&p(rules, r"D:\a")).unwrap(), "replaces both");
        let paths = |c: &Catalog| c.roots().unwrap().into_iter().map(|r| r.location).collect::<Vec<_>>();
        assert_eq!(paths(&c), [p(rules, r"D:\a")]);
        let id = c.root_id(&p(rules, r"D:\a")).unwrap().expect("a library folder has an id");
        assert_eq!(c.remove_root(id).unwrap(), Some(0));
        assert!(paths(&c).is_empty());
        assert_eq!(c.remove_root(id).unwrap(), None, "not a library folder any more");
    }

    under_both_rules!(roots_never_nest, roots_never_nest_windows, roots_never_nest_posix);

    fn cancelled_until_cleared(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        c.cancel_when(cancel.clone()).unwrap();
        let run = || raw::slow_count(&c).map_err(Error::from);
        assert_eq!(run().unwrap(), 100_000);
        // Set between statements (SQLite's own interrupt would be lost there): every statement fails.
        cancel.store(true, Ordering::SeqCst);
        assert!(matches!(run().unwrap_err(), Error::Interrupted));
        assert!(matches!(run().unwrap_err(), Error::Interrupted));
        cancel.store(false, Ordering::SeqCst);
        assert_eq!(run().unwrap(), 100_000);
    }

    under_both_rules!(cancelled_until_cleared, cancelled_until_cleared_windows, cancelled_until_cleared_posix);

    fn pending_follows_what_the_analysis_was_made_from(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        // The import lists the roots' files: this walk's folder is one.
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let scan = begin(&mut c, &p(rules, r"D:\x"));
        // New: pending.
        assert!(scanned(&mut c, scan, "a.jpg", 10, 100));
        let first = next_work(&c);
        let id = first.id;
        assert!(due(&c, id));
        // Analyzed as it is: done. A failure counts as done; only the user's Retry redoes it.
        analyzed(&mut c, &first);
        assert!(!due(&c, id));
        assert!(c.pending_import(&all_roots(&c)).unwrap().is_empty());
        // A rescan that changes nothing changes nothing, for the import or the thumbnails.
        let seq = raw::file_seq(&c, id);
        assert!(!scanned(&mut c, scan, "a.jpg", 10, 100));
        assert_eq!(state(&c, id), (false, seq));
        // Changed while it was being analyzed: what's stored is of the old file.
        let old = crate::work::work_item(&c.conn, id).unwrap().unwrap();
        assert!(scanned(&mut c, scan, "a.jpg", 11, 101));
        assert!(!stored_failure(&mut c, &old), "an analysis of the file as it was listed is refused");
        assert!(due(&c, id));
        let current = next_work(&c);
        analyzed(&mut c, &current);
        assert!(!due(&c, id));
        // Turned in the catalog: analyzed again with the turn, and the thumbnails' source moved on.
        turn_kept(&c, id, 1);
        let (pending, after) = state(&c, id);
        assert!(pending && after > seq);
        let turned = next_work(&c);
        assert_eq!(turned.turns, Turns::new(1));
        analyzed(&mut c, &turned);
        // Rewritten by the app: a metadata write carries the analysis along; a pixel write leaves it stale.
        let rewritten = |c: &Catalog, before, after, metadata_only| {
            // A write that leaves what the file holds as it was (no turn), so only its size and mtime change.
            let write = pg_model::write::Write::Rotation(Turns::NONE);
            let job = queue::Job { file_id: id, write, temp: None, attempts: 0 };
            let rewrite = queue::Rewrite { before: Some(before), after, metadata_only };
            let generations = c
                .write_done(
                    &job,
                    queue::WriteEffect::TurnedBack {
                        rewrite,
                        turns: Turns::NONE,
                        exif: pg_model::orientation::Orientation::UPRIGHT,
                    },
                )
                .unwrap();
            assert!(generations.is_some(), "a rewrite of the file's content gives its generations");
        };
        rewritten(&c, (11, 101), (12, 102), Some(pg_model::analysis::FileHash([0; 32])));
        assert!(!due(&c, id));
        rewritten(&c, (12, 102), (13, 103), None);
        assert!(due(&c, id));
        let rewritten = next_work(&c);
        analyzed(&mut c, &rewritten);
        // Renamed to another kind: analyzed again as that.
        assert!(scanned(&mut c, scan, "a.mp4", 13, 103));
        let renamed = next_work(&c);
        assert_eq!(renamed.kind, Kind::Video);
        analyzed(&mut c, &renamed);
        assert!(!due(&c, id));
        // Gone (a complete scan that didn't see it), then back (the next scan): nothing to import, but the thumbnails
        // look at it both times.
        let seq = raw::file_seq(&c, id);
        let next = begin(&mut c, &p(rules, r"D:\x"));
        assert_eq!(lease(&mut c, next, &p(rules, r"D:\x")).mark_missing(&[]).unwrap(), 1);
        let gone = raw::file_seq(&c, id);
        let back = begin(&mut c, &p(rules, r"D:\x"));
        assert!(scanned(&mut c, back, "a.mp4", 13, 103));
        assert_eq!(c.pending_import(&all_roots(&c)).unwrap().len(), 0);
        assert!(seq < gone && gone < raw::file_seq(&c, id));
    }

    under_both_rules!(
        pending_follows_what_the_analysis_was_made_from,
        pending_follows_what_the_analysis_was_made_from_windows,
        pending_follows_what_the_analysis_was_made_from_posix
    );

    fn a_folder_the_scan_could_not_list_keeps_its_files(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        let put = |c: &mut Catalog, scan: pg_model::ids::ScanId, folder: &str, name: &str, file_ref: u64| {
            let identity = FileIdentity::new(1, file_ref);
            let prior = listed(c, &p(rules, folder), &[(identity, name)]).remove(0);
            let tx = c.tx().unwrap();
            let mut writer = tx.scan_writer(scan, &p(rules, r"D:\x")).unwrap();
            let folder = writer.folder(&p(rules, folder)).unwrap();
            let ext = Ext::of_name(name).unwrap();
            let file = ScannedFile { identity, name: &Name::from(name), ext, size: 1, mtime: 1, created: None, prior };
            let recorded = writer.record_file(&folder, &file, &mut left).unwrap();
            drop(writer);
            tx.commit().unwrap();
            recorded
        };
        let first = begin(&mut c, &p(rules, r"D:\x"));
        assert!(put(&mut c, first, r"D:\x\ok", "a.jpg", 1) == Recorded::Changed);
        assert!(put(&mut c, first, r"D:\x\locked", "b.jpg", 2) == Recorded::Changed);
        assert!(put(&mut c, first, r"D:\x\locked\deep", "c.jpg", 3) == Recorded::Changed);

        // The next scan lists only D:\x\ok: D:\x\locked couldn't be read, so its files weren't seen, and aren't missing.
        let next = begin(&mut c, &p(rules, r"D:\x"));
        assert!(put(&mut c, next, r"D:\x\ok", "a.jpg", 1) == Recorded::Same);
        let locked =
            crate::types::Skip { location: p(rules, r"D:\x\locked"), reason: crate::types::SkipReason::Unreadable };
        assert_eq!(lease(&mut c, next, &p(rules, r"D:\x")).mark_missing(&[locked]).unwrap(), 0);
        assert_eq!(raw::missing_count(&c), 0);

        // Once it can be listed again, a scan that doesn't see its files marks them.
        let later = begin(&mut c, &p(rules, r"D:\x"));
        assert!(put(&mut c, later, r"D:\x\ok", "a.jpg", 1) == Recorded::Same);
        assert_eq!(lease(&mut c, later, &p(rules, r"D:\x")).mark_missing(&[]).unwrap(), 2);
        assert_eq!(raw::missing_count(&c), 2);
    }

    under_both_rules!(
        a_folder_the_scan_could_not_list_keeps_its_files,
        a_folder_the_scan_could_not_list_keeps_its_files_windows,
        a_folder_the_scan_could_not_list_keeps_its_files_posix
    );

    fn files_marked_are_imported_again_once(rules: PathRules) {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        crate::fixture::state::add_scan(&c, 1, &spelled(rules, "D:")).unwrap();
        crate::fixture::state::add_folder(&c, 1, &spelled(rules, r"D:\x")).unwrap();
        crate::fixture::state::add_folder(&c, 2, &spelled(rules, r"D:\x\y")).unwrap();
        crate::fixture::state::add_folder(&c, 3, &spelled(rules, r"D:\xy")).unwrap();
        crate::fixture::state::add_folder(&c, 4, &spelled(rules, r"D:\x\y\z")).unwrap();
        // The files are in the two roots: D:\x and its subfolders, and D:\xy (not under D:\x).
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        assert!(c.add_root(&p(rules, r"D:\xy")).unwrap());
        let files = [(1, 1, "a.jpg"), (2, 2, "b.jpg"), (3, 3, "c.jpg"), (4, 4, "d.jpg"), (5, 4, "e.jpg")];
        let files =
            files.map(|(id, folder, name)| fixture::File::new(FileId::new(id), FolderId::new(folder), name, 10, 100));
        fixture::insert(&c, &files).unwrap();
        for item in c.pending_import(&all_roots(&c)).unwrap().items {
            analyzed(&mut c, &item);
        }
        // Analyzed, then gone.
        raw::set_missing(&c, FileId::new(5));
        assert!(c.pending_import(&all_roots(&c)).unwrap().is_empty());

        // A folder holds the files of its subfolders, not those of a folder named like it; missing ones aren't there.
        let mut under = c.files_under(&p(rules, r"D:\x\y")).unwrap();
        under.sort();
        assert_eq!(under, [FileId::new(2), FileId::new(4)]);
        assert_eq!(c.files_under(&p(rules, r"D:\x")).unwrap().len(), 3);
        assert!(c.files_under(&p(rules, r"D:\q")).unwrap().is_empty());

        // Marked: due, whatever their analysis, the missing one left. A file that becomes due is stamped at a new change
        // number (`files_pending_stamp`, D8), so its seq moves up.
        let seq = raw::file_seq(&c, FileId::new(2));
        assert_eq!(c.mark_pending(&[FileId::new(2), FileId::new(4), FileId::new(5)]).unwrap(), 2);
        let (pending, stamped) = state(&c, FileId::new(2));
        assert!(pending && stamped > seq, "due at a new change number: {stamped} after {seq}");
        assert!(due(&c, FileId::new(4)) && !due(&c, FileId::new(5)) && !due(&c, FileId::new(1)));
        let work = c.pending_import(&all_roots(&c)).unwrap();
        assert_eq!(work.items.iter().map(|i| i.id).collect::<Vec<_>>(), [FileId::new(2), FileId::new(4)]);
        // Analyzed again, as they are: done.
        for item in work.items {
            analyzed(&mut c, &item);
        }
        assert!(c.pending_import(&all_roots(&c)).unwrap().is_empty());
    }

    under_both_rules!(
        files_marked_are_imported_again_once,
        files_marked_are_imported_again_once_windows,
        files_marked_are_imported_again_once_posix
    );

    /// A PASSIVE checkpoint leaves the frames a reader's snapshot still needs in the WAL, and is not an error: the frames
    /// written after the snapshot stay until the reader ends, and the next checkpoint moves them.
    #[test]
    fn a_passive_checkpoint_leaves_the_frames_a_reader_holds() {
        let dir = pg_testkit::run_folder("scratch_catalog", "passive-reader-holds").unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, versions(), pg_platform::native::PATH_RULES).unwrap();
        let reader = rusqlite::Connection::open(&path).unwrap();
        reader.execute_batch("BEGIN; SELECT count(*) FROM meta").unwrap();
        for i in 0..200 {
            assert_eq!(
                c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'taken_zone'", [format!("zone {i}")]).unwrap(),
                1
            );
        }
        c.checkpoint_passive().unwrap();
        let (log, done): (i64, i64) =
            c.conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| Ok((r.get(1)?, r.get(2)?))).unwrap();
        assert!(log > 0, "the writes are in the WAL");
        assert!(done < log, "the frames after the reader's snapshot stay in the WAL: {done} of {log}");
        reader.execute_batch("COMMIT").unwrap();
        drop(reader);
        c.checkpoint_passive().unwrap();
        assert_eq!(c.passive_checkpoints(), 2, "each checkpoint call is counted");
        let (log, done): (i64, i64) =
            c.conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| Ok((r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(done, log, "with the reader gone, every frame moves");
        drop(c);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A close with a reader holding pages of the file does not merge them all, and says so: the merge is an error, and
    /// the changes stay in the WAL.
    #[test]
    fn a_close_with_a_reader_in_the_way_is_an_error_not_a_merge() {
        let dir = pg_testkit::run_folder("scratch_catalog", "close-reader-in-the-way").unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, versions(), pg_platform::native::PATH_RULES).unwrap();
        c.set_busy_timeout(Duration::ZERO).unwrap();
        let reader = rusqlite::Connection::open(&path).unwrap();
        reader.execute_batch("BEGIN; SELECT count(*) FROM meta").unwrap();
        for i in 0..200 {
            assert_eq!(
                c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'taken_zone'", [format!("zone {i}")]).unwrap(),
                1
            );
        }
        let err = c.close().unwrap_err();
        assert!(matches!(err, Error::WalNotMerged { .. }), "{err}");
        reader.execute_batch("COMMIT").unwrap();
        drop(reader);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A writer with no round or drain checkpoints its WAL only when it is over a bound (`checkpoint_if_wal_over`): under
    /// it nothing runs, over it a PASSIVE checkpoint runs and moves the frames.
    #[test]
    fn a_wal_over_the_bound_is_checkpointed_and_one_under_it_is_not() {
        let dir = pg_testkit::run_folder("scratch_catalog", "wal-bound").unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, versions(), pg_platform::native::PATH_RULES).unwrap();
        assert_eq!(
            Catalog::prepare(Path::new(":memory:"), versions(), pg_platform::native::PATH_RULES)
                .unwrap()
                .wal_bytes()
                .unwrap(),
            0
        );
        for i in 0..200 {
            assert_eq!(
                c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'taken_zone'", [format!("zone {i}")]).unwrap(),
                1
            );
        }
        assert!(c.wal_bytes().unwrap() > 0, "the writes are in the WAL");
        assert!(!c.checkpoint_if_wal_over(u64::MAX).unwrap(), "under the bound: nothing runs");
        assert_eq!(c.passive_checkpoints(), 0);
        assert!(c.checkpoint_if_wal_over(0).unwrap(), "over the bound: a checkpoint runs");
        assert_eq!(c.passive_checkpoints(), 1);
        drop(c);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// The last connection to a catalog file to close leaves no WAL behind, even with no checkpoint point reached: SQLite
    /// checkpoints the file and deletes the WAL when it closes. So a writer that never reaches a checkpoint point (its
    /// round, its drain) leaves nothing after the process closes the catalog (section 11).
    #[test]
    fn the_last_connection_to_close_leaves_no_wal() {
        let dir = pg_testkit::run_folder("scratch_catalog", "close-leaves-no-wal").unwrap();
        let path = dir.join("catalog.sqlite");
        let wal = dir.join("catalog.sqlite-wal");
        let c = Catalog::prepare(&path, versions(), pg_platform::native::PATH_RULES).unwrap();
        for i in 0..200 {
            assert_eq!(
                c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'taken_zone'", [format!("zone {i}")]).unwrap(),
                1
            );
        }
        let before = std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0);
        assert!(before > 0, "the writes are in the WAL");
        drop(c);
        let after = std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0);
        assert_eq!(after, 0, "closing the last connection removed the WAL ({before} bytes before)");
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A catalog connection does not checkpoint on a commit (`SETTINGS`): the WAL grows until the thread that wrote it
    /// checkpoints at the end of its work.
    #[test]
    fn a_catalog_connection_does_not_checkpoint_on_a_commit() {
        let dir = pg_testkit::run_folder("scratch_catalog", "no-autocheckpoint").unwrap();
        let c = Catalog::prepare(&dir.join("catalog.sqlite"), versions(), pg_platform::native::PATH_RULES).unwrap();
        let auto: i64 = c.conn.query_row("PRAGMA wal_autocheckpoint", [], |r| r.get(0)).unwrap();
        assert_eq!(auto, 0);
        drop(c);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A named PASSIVE checkpoint returns SQLite's row, and the WAL lag the commits made (the gauge
    /// `catalog.wal_ckpt_lag_frames`'s share of this file) is gone once it moved every frame.
    #[test]
    fn a_passive_checkpoint_returns_its_row_and_the_lag_follows_it() {
        let dir = pg_testkit::run_folder("scratch_catalog", "passive-row").unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, versions(), pg_platform::native::PATH_RULES).unwrap();
        for i in 0..200 {
            assert_eq!(
                c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'taken_zone'", [format!("zone {i}")]).unwrap(),
                1
            );
        }
        let file = c.file().unwrap().to_owned();
        assert!(pg_dbfile::wal_lag_frames(&file) > 0, "the commits left frames no checkpoint moved");
        let done = c.checkpoint_passive_by("test.passive-row").unwrap();
        assert!(!done.busy, "{done:?}");
        assert!(done.log_frames > 0 && done.frames_left() == 0, "every frame moved: {done:?}");
        assert!(done.wal_bytes_before > 0, "{done:?}");
        assert_eq!(c.passive_checkpoints(), 1, "a named checkpoint is counted as the others are");
        assert_eq!(pg_dbfile::wal_lag_frames(&file), 0);
        assert!(pg_span::read_gauges().iter().any(|(name, _)| *name == "catalog.wal_ckpt_lag_frames"));
        drop(c);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A PASSIVE checkpoint moves the frames no reader holds, and a reader in the way is not an error.
    #[test]
    fn a_passive_checkpoint_moves_the_wal_and_a_reader_in_the_way_is_no_error() {
        let dir = pg_testkit::run_folder("scratch_catalog", "passive-checkpoint").unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, versions(), pg_platform::native::PATH_RULES).unwrap();
        for i in 0..200 {
            assert_eq!(
                c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'taken_zone'", [format!("zone {i}")]).unwrap(),
                1
            );
        }
        let reader = rusqlite::Connection::open(&path).unwrap();
        reader.execute_batch("BEGIN; SELECT count(*) FROM meta").unwrap();
        c.checkpoint_passive().unwrap();
        reader.execute_batch("COMMIT").unwrap();
        drop(reader);
        c.checkpoint_passive().unwrap();
        // Still in the WAL until the next write resets it, so a further PASSIVE checkpoint reports them all as done.
        let (busy, log, done): (i64, i64, i64) =
            c.conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(busy, 0);
        assert!(log > 0, "the writes are in the WAL");
        assert_eq!(done, log, "the checkpoint moved every frame");
        drop(c);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A file catalog's reader is a connection of its own: read-only, its cache bounded, and it sees what was committed
    /// before it opened. An in-memory catalog's reads run on its own connection (another one would be another, empty
    /// database).
    #[test]
    fn a_reader_reads_the_catalog_file_on_a_bounded_read_only_connection() {
        let rules = pg_platform::native::PATH_RULES;
        let dir = pg_testkit::run_folder("scratch_catalog", "reader").unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        assert_eq!(c.conn.execute("UPDATE meta SET value = 'just before' WHERE key = 'taken_zone'", []).unwrap(), 1);
        let reader = c.reader(u64::MIB).unwrap();
        assert!(reader.own.is_some());
        let zone: String =
            reader.conn().query_row("SELECT value FROM meta WHERE key = 'taken_zone'", [], |r| r.get(0)).unwrap();
        assert_eq!(zone, "just before");
        assert_eq!(cache_size(reader.conn()).unwrap(), u64::MIB);
        assert_eq!(
            cache_size(&c.conn).unwrap(),
            8 * u64::MIB,
            "the catalog's own cache is left as it is: a writer's, small"
        );
        c.set_cache_size(256 * u64::MIB).unwrap();
        assert_eq!(cache_size(&c.conn).unwrap(), 256 * u64::MIB, "the grid reader's is set by the holder");
        assert!(
            reader.conn().execute("UPDATE meta SET value = 'x' WHERE key = 'taken_zone'", []).is_err(),
            "read-only"
        );
        drop(reader);
        drop(c);
        pg_testkit::remove_app_folder(&dir).unwrap();

        let memory = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        let reader = memory.reader(u64::MIB).unwrap();
        assert!(reader.own.is_none());
        assert!(std::ptr::eq(reader.conn(), &memory.conn));
    }

    /// The bound holds while the guard does, and the app's cache comes back however its holder leaves.
    #[test]
    fn a_bounded_cache_is_restored_when_its_guard_goes() {
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), pg_platform::native::PATH_RULES).unwrap();
        let fails = |c: &mut Catalog| -> crate::error::Result<()> {
            let bounded = c.bounded_cache(2 * u64::MIB)?;
            assert_eq!(cache_size(&bounded.conn).unwrap(), 2 * u64::MIB);
            bounded.conn.execute_batch("SELECT * FROM no_such_table")?;
            Ok(())
        };
        assert!(fails(&mut c).is_err());
        assert_eq!(cache_size(&c.conn).unwrap(), 8 * u64::MIB, "restored after an error");
        let panics = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _bounded = c.bounded_cache(2 * u64::MIB).unwrap();
            panic!("the holder panics");
        }));
        assert!(panics.is_err());
        assert_eq!(cache_size(&c.conn).unwrap(), 8 * u64::MIB, "restored after a panic");
    }
}
