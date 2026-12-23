//! What the catalog's tests share: the versions this build stamps, paths in either rules' form, and the catalog
//! fixtures the tests of more than one module use (`core`, `lifecycle` and `writers` each test their own code).

use crate::browse::fixtures::spelled;
use crate::fixture::{self, raw};
use crate::seen_count::Settling;
use crate::{Catalog, Prior, Recorded, ScanLease, ScannedFile, Versions, WorkItem, queue};
use pg_model::analysis::{Analysis, ImageFacts, Media, Taken};
use pg_model::format::Format;
use pg_model::ids::{FileId, FileIdentity, FolderId, LinkId, RootId, ScanId};
use pg_model::location::Location;
use pg_model::media::Ext;
use pg_model::name::Name;
use pg_model::orientation::Orientation;
use pg_model::rules::{Path as RulePath, PathRules};
use pg_model::turns::Turns;
use pg_model::versions::IMPORT_VERSION;
use std::mem::ManuallyDrop;
use std::path::Path;

/// The layout before the order key (2026-10-31), as the catalogs made with it have it: its folders store their paths
/// (no `volume` per folder), so a carry of it places them through the mount table.
pub(crate) const BEFORE_ORDER_KEY: &str = r"
        PRAGMA journal_mode = WAL;
        CREATE TABLE meta(key TEXT PRIMARY KEY, value ANY NOT NULL);
        INSERT INTO meta(key, value) VALUES ('path_rules', 'windows');
        CREATE TABLE scans(id INTEGER PRIMARY KEY, root TEXT NOT NULL, started INTEGER NOT NULL, finished INTEGER);
        CREATE TABLE folders(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE);
        CREATE TABLE files(id INTEGER PRIMARY KEY, volume INTEGER NOT NULL, file_ref INTEGER NOT NULL,
            folder_id INTEGER NOT NULL, name TEXT NOT NULL, ext TEXT NOT NULL, kind TEXT NOT NULL,
            size INTEGER NOT NULL, mtime INTEGER NOT NULL, last_scan INTEGER NOT NULL,
            missing INTEGER NOT NULL DEFAULT 0, rotation INTEGER NOT NULL DEFAULT 0, UNIQUE(volume, file_ref));
        CREATE TABLE analysis(file_id INTEGER PRIMARY KEY, version INTEGER NOT NULL, size INTEGER NOT NULL,
            mtime INTEGER NOT NULL, analyzed INTEGER NOT NULL, error TEXT, file_hash BLOB, pixel_hash BLOB,
            format TEXT, orientation INTEGER, width INTEGER, height INTEGER, pdq BLOB, pdq_quality INTEGER,
            thumbhash BLOB, frames INTEGER, taken INTEGER, duration_ms INTEGER, poster_ms INTEGER);
        CREATE TABLE pdq_pairs(a INTEGER NOT NULL, b INTEGER NOT NULL, distance INTEGER NOT NULL,
            variant INTEGER NOT NULL, PRIMARY KEY(a, b)) WITHOUT ROWID;
        CREATE TABLE roots(path TEXT PRIMARY KEY, added INTEGER NOT NULL);
        CREATE TABLE ratings(file_id INTEGER PRIMARY KEY, rating INTEGER NOT NULL, updated INTEGER NOT NULL);
        CREATE TABLE file_ratings(file_id INTEGER PRIMARY KEY, value INTEGER NOT NULL);
        CREATE TABLE file_writes(file_id INTEGER NOT NULL, kind TEXT NOT NULL, value INTEGER NOT NULL,
            queued INTEGER NOT NULL, attempts INTEGER NOT NULL DEFAULT 0, error TEXT, temp TEXT, temp_value INTEGER,
            PRIMARY KEY(file_id, kind));
        CREATE TABLE views(name TEXT PRIMARY KEY, folder TEXT NOT NULL, recursive INTEGER NOT NULL,
            query TEXT NOT NULL, sort TEXT NOT NULL);
        CREATE TABLE session(key TEXT PRIMARY KEY, value TEXT NOT NULL);
        PRAGMA user_version = 1;";

/// A test's own writes on a connection, each with the rows it changes.
pub(crate) trait ChangeRows {
    /// Runs `sql`, one INSERT, UPDATE or DELETE with no parameters, which must change `rows` rows. A statement that
    /// changes another number of rows is an error: the test did not set up what it says.
    fn change(&self, rows: usize, sql: &str) -> crate::error::Result<()>;
}

impl ChangeRows for rusqlite::Connection {
    fn change(&self, rows: usize, sql: &str) -> crate::error::Result<()> {
        Ok(pg_dbfile::expect_rows(self.execute(sql, [])?, rows, sql)?)
    }
}

/// The versions this build's analyses are stamped with, as the library passes them to [`Catalog::prepare`].
pub(crate) fn versions() -> Versions {
    Versions::current()
}

/// A location under `rules`, from its text as the tests write it, in the Windows form (`D:\p\sub`), which [`spelled`]
/// turns into the form of `rules` (`/p/sub` under POSIX): the test drive's volume and the parts
/// ([`fixture::location`]).
pub(crate) fn p(rules: PathRules, text: &str) -> Location {
    fixture::location(rules, &spelled(rules, text)).expect("a test path")
}

/// A full path under `rules`, from its text as [`p`] reads it: for what stays a path (a folder the user picks, a path
/// the system names).
pub(crate) fn full(rules: PathRules, text: &str) -> RulePath {
    rules.parse(&spelled(rules, text)).expect("a test path")
}

/// An in-memory catalog under `rules` with the library root `D:\r`: the start of the root and removal tests.
pub(crate) fn rooted(rules: PathRules) -> Catalog {
    let c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
    // The library folder is the tests' folder 1: its row is made here, under that id, and `add_root` finds it.
    crate::fixture::state::add_folder(&c, 1, &crate::browse::fixtures::spelled(rules, r"D:\r")).unwrap();
    assert!(c.add_root(&p(rules, r"D:\r")).unwrap());
    c
}

/// A catalog with one file in it, under `rules`.
pub(crate) fn one_file(rules: PathRules) -> (Catalog, i64) {
    one_file_at(rules, Path::new(":memory:"))
}

/// [`one_file`] at `path` (`:memory:`, or a new file).
pub(crate) fn one_file_at(rules: PathRules, path: &Path) -> (Catalog, i64) {
    let c = Catalog::prepare(path, versions(), rules).unwrap();
    crate::fixture::state::add_scan(&c, 1, &spelled(rules, "D:")).unwrap();
    crate::fixture::state::add_folder(&c, 1, &spelled(rules, r"D:\x")).unwrap();
    fixture::insert(&c, &[fixture::File::new(FileId::new(1), FolderId::new(1), "a.jpg", 10, 100)]).unwrap();
    (c, 1)
}

/// A turn the file can't hold, written by the writer: the catalog keeps it.
pub(crate) fn turn_kept(c: &Catalog, id: FileId, turns: i64) {
    let turns = Turns::new(u8::try_from(turns).unwrap());
    let job = queue::Job { file_id: id, write: pg_model::write::Write::Rotation(turns), temp: None, attempts: 0 };
    c.write_done(&job, queue::CatalogEffect::KeptInCatalog(turns)).unwrap();
}

/// Every root the catalog holds: the roots a test's work lists read (D18: the lists take roots, not volumes). A test that
/// wants a file imported adds its root first.
pub(crate) fn all_roots(c: &Catalog) -> Vec<RootId> {
    c.roots().unwrap().into_iter().map(|r| r.id).collect()
}

/// Whether the import would analyze file `id` now.
pub(crate) fn due(c: &Catalog, id: FileId) -> bool {
    c.pending_import(&all_roots(c)).unwrap().items.iter().any(|i| i.id == id)
}

/// Whether file `id` is due for the import, and its change number (`files.seq`).
pub(crate) fn state(c: &Catalog, id: FileId) -> (bool, i64) {
    (due(c, id), raw::file_seq(c, id))
}

/// A walk of `root` begun: its `scans` row and its lease, which it keeps until its end ([`lease`]), so its writes find
/// it. Written as `Catalog::begin_scan` writes them, without its refusal of an overlapping walk: the tests of the
/// writers begin walks one after another, or several of one folder, without ending them (the lease's own rules are
/// tested through `begin_scan`).
pub(crate) fn begin(c: &mut Catalog, root: &Location) -> ScanId {
    let settling = crate::roots::settling(&c.conn, c.rules(), root).unwrap();
    begin_settling(c, root, settling)
}

/// [`begin`], with the walk's new rows written unpaired even when `root` holds no link: the pairing at the walk's end
/// decides them, as on a folder with links (the reference the settled writes are checked against).
pub(crate) fn begin_unsettled(c: &mut Catalog, root: &Location) -> ScanId {
    begin_settling(c, root, Settling::None)
}

/// [`begin`], with the walk's new rows settled by `settling` whatever the folder holds.
pub(crate) fn begin_settling(c: &mut Catalog, root: &Location, settling: Settling) -> ScanId {
    let rules = c.rules();
    crate::roots::ensure_seen(&c.conn).unwrap();
    // As `begin_scan` does: a walk starts with no rows seen (the previous walk's set went with its lease), and settles
    // its new rows by its rule.
    pg_dbfile::any_rows(c.conn.execute("DELETE FROM temp.scan_seen", []).unwrap());
    pg_dbfile::any_rows(c.conn.execute("DELETE FROM temp.scan_seen_links", []).unwrap());
    c.seen.reset();
    c.seen.begin_settling(settling);
    crate::roots::open_walk(&c.conn, rules, root, "a test").unwrap()
}

/// The lease of the walk `scan` of `root` ([`begin`]), to run its end through (`pair_after_scan`, `mark_missing`) as
/// the walk does. It is not given back when dropped: the test goes on with the walk, or ends it (`mark_missing` does).
pub(crate) fn lease<'c>(c: &'c mut Catalog, scan: ScanId, root: &Location) -> ManuallyDrop<ScanLease<'c>> {
    ManuallyDrop::new(ScanLease::new(c, scan, root.clone()))
}

/// The rows a walk compares `listed` with, the files it listed in `folder` just now, each by its identity and the name it
/// was listed by: the folder's links, read before the listing ([`Catalog::folder_rows`]), then the others' by identity
/// ([`Catalog::prior_states`]).
pub(crate) fn listed(c: &Catalog, folder: &Location, listed: &[(FileIdentity, &str)]) -> Vec<Option<Prior>> {
    let rows = c.folder_rows(folder).unwrap();
    let names: Vec<Name> = listed.iter().map(|(_, name)| Name::from(*name)).collect();
    let listed: Vec<(FileIdentity, &Name)> =
        listed.iter().zip(&names).map(|((identity, _), name)| (*identity, name)).collect();
    c.prior_states(&rows, &listed).unwrap()
}

/// The disk's answer a test's walk gives `ScanWriter::record_file` when a file is listed at a new name: the places of its
/// other links no longer hold it (it moved), so the first of them moves to the listed name.
pub(crate) fn left(_place: &Location, _identity: FileIdentity) -> bool {
    false
}

/// The disk's answer for a file with another name (a hard link): the places of its other links still hold it, so the
/// listed name is a new link.
pub(crate) fn still_there(_place: &Location, _identity: FileIdentity) -> bool {
    true
}

/// The scanner finding file 7 on volume 1 in D:\x like this, its folder listed just before; whether that changed the
/// catalog.
pub(crate) fn scanned(c: &mut Catalog, scan: pg_model::ids::ScanId, name: &str, size: u64, mtime: i64) -> bool {
    let rules = c.rules();
    let identity = FileIdentity::new(1, 7);
    let prior = listed(c, &p(rules, r"D:\x"), &[(identity, name)]).remove(0);
    let tx = c.tx().unwrap();
    let mut writer = tx.scan_writer(scan, &p(rules, r"D:\x")).unwrap();
    let folder = writer.folder(&p(rules, r"D:\x")).unwrap();
    let ext = Ext::of_name(name).unwrap();
    let file = ScannedFile { identity, name: &Name::from(name), ext, size, mtime, created: None, prior };
    let changed = writer.record_file(&folder, &file, &mut left).unwrap() == Recorded::Changed;
    drop(writer);
    tx.commit().unwrap();
    changed
}

/// The facts of a JPEG with no rating, for the analyses the tests store (the hashes are the Hashes pass's: a test stores
/// them with `store_hashes`).
pub(crate) fn a_jpeg() -> Media {
    Media::Image(ImageFacts { format: Format::Jpeg, file_rating: None })
}

/// The import storing what it made of `item` (a failure: it counts as made, and needs no Analysis). The store must
/// happen: the file is as it was listed.
pub(crate) fn analyzed(c: &mut Catalog, item: &WorkItem) {
    assert!(stored_failure(c, item), "the file is as it was listed: the failure is stored");
}

/// The import's failure store of `item`, whether it was stored: `false` for a file that changed since it was listed, so
/// nothing is written.
pub(crate) fn stored_failure(c: &mut Catalog, item: &WorkItem) -> bool {
    let tx = c.tx().unwrap();
    let stored =
        tx.analysis_writer(versions().import).unwrap().store_failure(item, "a stand-in for an analysis").unwrap();
    tx.commit().unwrap();
    stored
}

pub(crate) fn next_work(c: &Catalog) -> WorkItem {
    let mut work = c.pending_import(&all_roots(c)).unwrap();
    assert_eq!(work.len(), 1);
    work.items.remove(0)
}

/// Stores an import of `item` with `taken` as its time, as the import stores it.
pub(crate) fn store_taken(c: &mut Catalog, item: &WorkItem, taken: Option<Taken>) {
    let analysis = Analysis {
        version: IMPORT_VERSION,
        orientation: Orientation::UPRIGHT,
        exif_orientation: Orientation::UPRIGHT,
        width: 400,
        height: 300,
        frames: 1,
        taken,
        media: a_jpeg(),
    };
    let tx = c.tx().unwrap();
    let stored = tx.analysis_writer(versions().import).unwrap().store_analysis(item, &analysis);
    assert!(stored.unwrap(), "the file is as it was listed: the analysis is stored");
    tx.commit().unwrap();
}

/// `analysis.taken` and `analysis.taken_utc` of file 1.
pub(crate) fn taken_columns(c: &Catalog) -> (Option<i64>, Option<i64>) {
    c.conn
        .query_row("SELECT taken, taken_utc FROM analysis WHERE file_id = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
}

/// The local wall clock of a UTC instant in this system's zone, as SQLite converts it.
pub(crate) fn local_of(c: &Catalog, instant: i64) -> i64 {
    c.conn.query_row("SELECT unixepoch(?1, 'unixepoch', 'localtime')", [instant], |r| r.get(0)).unwrap()
}

/// The entries (links) whose change number is after `since`, in id order, and the catalog's change number now
/// (`meta.seq`), read in one snapshot: what a client that kept its list as of `since` would fetch again. An entry's change
/// number is the greater of its link's `changed` and its file's. The stamps are the schema's triggers; nothing in the app
/// reads them yet; a planned change will.
pub(crate) fn changed_since(c: &Catalog, since: i64) -> (Vec<LinkId>, i64) {
    let snapshot = c.conn.unchecked_transaction().unwrap();
    let now: i64 = snapshot.query_row("SELECT value FROM meta WHERE key = 'seq'", [], |r| r.get(0)).unwrap();
    let links = snapshot
        .prepare("SELECT l.id FROM links l JOIN files f ON f.id = l.file_id WHERE max(l.changed, f.changed) > ?1 ORDER BY l.id")
        .unwrap()
        .query_map([since], |r| Ok(LinkId::new(r.get(0)?)))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    (links, now)
}

/// The rows a walk marks seen, for files of a fixture catalog (`fixture::insert`, where a file's one link has the file's
/// id): each `(file, unpaired)` at its link.
pub(crate) fn fixture_seen(rows: &[(i64, bool)]) -> Vec<crate::SeenRow> {
    rows.iter().map(|&(file, unpaired)| crate::SeenRow { link: file, file, unpaired }).collect()
}

/// [`changed_since`]'s entries as their files, in id order, each once: for a test that names the file a change is of.
pub(crate) fn changed_files_since(c: &Catalog, since: i64) -> (Vec<FileId>, i64) {
    let (links, now) = changed_since(c, since);
    let mut files: Vec<FileId> = links
        .iter()
        .map(|link| {
            c.conn.query_row("SELECT file_id FROM links WHERE id = ?1", [link.get()], |r| Ok(FileId::new(r.get(0)?)))
        })
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    files.sort_unstable();
    files.dedup();
    (files, now)
}
