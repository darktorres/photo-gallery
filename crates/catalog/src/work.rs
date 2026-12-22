//! The work the passes read: the pairing's rows (`pairing_work`), the thumbnail candidates, the counts the work lists'
//! totals come from, the files made due again (methods of `Catalog`), and a file's work item (`work_item`). The work
//! lists themselves are the cursors of `cursors.rs` (plan 4.1); the old whole-list queries are kept under `cfg(test)`
//! as their oracle (`pending_import` and the rest, with `Oracle`). Its SQL macros are from `sql`.

use std::collections::BTreeSet;

use pg_model::ids::{FileId, RootId};
use pg_model::notice::FilePass;
use pg_model::num::count_u64;
use pg_model::turns::Turns;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, OptionalExtension};

use crate::core::{Catalog, ReadOnly, Reader};
use crate::cursors::{WHOLE_LINK, owed_placeholders_over};
use crate::error::Result;
use crate::keyset::{Dir, Key, KeySeek};
use crate::transaction::{checkpoint_truncate, write_transaction};
use crate::types::{PairingWork, RootSet, WorkItem, pairing_marks};
// The oracles are the only users of this one.
#[cfg(test)]
use crate::types::PlaceholderWork;
use pg_model::versions::PLACEHOLDER_VERSION;

/// `Catalog::volumes`' query (`pg_query::volumes_sql!`): the thumbnail cache runs the same statement over the attached
/// catalog.
const VOLUMES: &str = pg_query::volumes_sql!("thumb_volumes");

/// A file that can have a thumbnail (`thumb_sources`), as the thumbs pass's candidates stream it (section 10, D10): its
/// id, where it is (its folder's id and path, its name), what it is (its time, its turns, its size, a video's poster
/// time), its change number, and its place on its volume (the pass sorts its work by it).
pub struct ThumbCandidate<'r> {
    /// The file.
    pub id: FileId,
    /// Its folder's id.
    pub folder_id: i64,
    /// Its folder's volume (the serial; the folder's, which a file under a followed link need not share).
    pub folder_volume: u64,
    /// Its folder's place on that volume, as stored.
    pub folder: &'r [u8],
    /// Its name, as stored.
    pub name: &'r [u8],
    /// Its modification time.
    pub mtime: i64,
    /// Its quarter turns.
    pub turns: u8,
    /// Its size in bytes.
    pub size: u64,
    /// A video's poster time (none for a picture).
    pub poster_ms: Option<i64>,
    /// Its change number.
    pub seq: i64,
    /// Its volume.
    pub volume: i64,
    /// Its reference on the volume.
    pub file_ref: i64,
    /// Its content generation (`files.content_gen`).
    pub content_gen: i64,
}

/// What a read of the thumbs pass's candidates saw: the catalog's change number, and whether it read since a checkpoint
/// (`since` was given and no later than that number).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CandidateRead {
    /// The catalog's change number at the read.
    pub seq: i64,
    /// Whether only the files changed since the checkpoint were read.
    pub since_checked: bool,
}

impl Catalog {
    /// The catalog's volumes, a step per volume (`thumb_volumes`): the thumbs pass's checkpoints are kept per volume.
    pub fn thumb_volumes(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare_cached(pg_query::volumes_sql!("thumb_volumes"))?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// The files of `roots` that can have a thumbnail, in file-id order, each given to `each` (section 10, D10; it returns
    /// `Break` to stop). A file is listed when a present link of it is in the set's roots (the import list's membership,
    /// D18), and it is read through that lane link (`RootSet::lane_link`), so its folder and name are the lane's. With `since` (a checkpoint's change number) no later than the catalog's, only the files
    /// changed after it; otherwise every one. The files that failed and haven't changed are left out (`thumbs_not_failed!`).
    /// The change number and the candidates are one read's. Gated with `since`: `Error::IndexesSetAside` while a first
    /// import's walk has the change index set aside (`deferred`), which that read seeks.
    pub fn thumb_candidates(
        &self,
        roots: &[RootId],
        since: Option<i64>,
        each: &mut dyn FnMut(&ThumbCandidate<'_>) -> std::ops::ControlFlow<()>,
    ) -> Result<CandidateRead> {
        if since.is_some() {
            crate::deferred_ddl::gate(&self.conn, &["files_seq"])?;
        }
        let tx = self.conn.unchecked_transaction()?;
        let seq: i64 = tx.query_row("SELECT seq FROM thumb_clock", [], |r| r.get(0))?;
        let since = since.filter(|&c| c <= seq);
        // The change index with a checkpoint, the table in id order without.
        let changed = if since.is_some() { "f.seq > ?1 AND " } else { "" };
        // The work link is the lane's (`RootSet::lane_link`), the import's: the join is the membership, and the thumbnail
        // is read through a path under the roots. The conditions are `thumb_sources`' (`source_condition`).
        let sql = format!(
            concat!(
                "SELECT f.id, l.folder_id, (SELECT path FROM folders WHERE id = l.folder_id), l.name, f.mtime, f.turns, f.size,
                        CASE WHEN f.kind = {video} THEN coalesce((SELECT poster_ms FROM analysis WHERE file_id = f.id), 0) END,
                        f.seq, v.serial, f.file_ref, f.content_gen,
                        (SELECT fv.serial FROM folders fo JOIN volumes fv ON fv.id = fo.volume WHERE fo.id = l.folder_id)
                 FROM files f JOIN volumes v ON v.id = f.volume{lane}
                 WHERE {changed}{source}
                 ORDER BY f.id"
            ),
            video = pg_model::kind_video!(),
            lane = RootSet::new(roots).lane_link("f"),
            changed = changed,
            source = source_condition()
        );
        {
            let mut stmt = tx.prepare(&sql)?;
            let mut rows = match since {
                Some(c) => stmt.query([c])?,
                None => stmt.query([])?,
            };
            while let Some(r) = rows.next()? {
                let candidate = ThumbCandidate {
                    id: FileId::new(r.get(0)?),
                    folder_id: r.get(1)?,
                    folder_volume: r.get::<_, i64>(12)?.cast_unsigned(),
                    folder: r.get_ref(2)?.as_blob()?,
                    name: r.get_ref(3)?.as_blob()?,
                    mtime: r.get(4)?,
                    turns: r.get(5)?,
                    size: r.get(6)?,
                    poster_ms: r.get(7)?,
                    seq: r.get(8)?,
                    volume: r.get(9)?,
                    file_ref: r.get(10)?,
                    content_gen: r.get(11)?,
                };
                if each(&candidate).is_break() {
                    break;
                }
            }
        }
        tx.commit()?;
        Ok(CandidateRead { seq, since_checked: since.is_some() })
    }

    /// The catalog's file-id high-water mark (`thumb_high_water`): ids are never reused, so a cache entry at or below it
    /// whose file is absent was deleted for good (section 10, D11).
    pub fn thumb_high_water(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT high FROM thumb_high_water", [], |r| r.get(0))?)
    }

    /// The catalog's file ids up to `upto`, in order, each given to `each` (it returns `Break` to stop): the sweep's side
    /// of the merge with the cache's entries (section 10, D11).
    pub fn thumb_file_ids(&self, upto: i64, each: &mut dyn FnMut(i64) -> std::ops::ControlFlow<()>) -> Result<()> {
        let mut stmt = self.conn.prepare_cached("SELECT id FROM thumb_file_ids WHERE id <= ?1 ORDER BY id")?;
        let mut rows = stmt.query([upto])?;
        while let Some(r) = rows.next()? {
            if each(r.get(0)?).is_break() {
                break;
            }
        }
        Ok(())
    }

    /// The catalog's change number as the thumbs pass reads it first (`thumb_clock`): a pass's snapshot is read before its
    /// candidates, so a change made after it is past the snapshot and is listed by the next pass.
    pub fn thumb_seq(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT seq FROM thumb_clock", [], |r| r.get(0))?)
    }

    /// The page of the thumbs walk of `volume` (its serial) after `after` (the place and the id of the last row read, `None`
    /// for the first page): the files of the volume that can have a thumbnail (the conditions of `thumb_sources`, with
    /// `files_present_order` as the index) and that `roots` list (D18), read through the lane link, in place order, at most `limit` of
    /// them. The page is one keyset seek on that index (`WALK_KEYS`), so it costs the same wherever it is on the volume. An
    /// empty page is the end of the volume. Gated: `Error::IndexesSetAside` while a first import's walk has that index set
    /// aside (`deferred`): without it each page would scan the table.
    pub fn thumb_walk_page(
        &self,
        roots: &[RootId],
        volume: i64,
        after: Option<(i64, i64)>,
        limit: usize,
    ) -> Result<Vec<WalkCandidate>> {
        crate::deferred_ddl::gate(&self.conn, &["files_present_order"])?;
        let tx = self.conn.unchecked_transaction()?;
        let Some(volume_id): Option<i64> =
            tx.query_row("SELECT id FROM volumes WHERE serial = ?1", [volume], |r| r.get(0)).optional()?
        else {
            return Ok(Vec::new());
        };
        let last: Option<Vec<Value>> = after.map(|(place, id)| vec![Value::Integer(place), Value::Integer(id)]);
        let rows = walk_keys().next_page(
            &tx,
            &walk_select(&RootSet::new(roots)),
            &walk_filter(),
            &[Value::Integer(volume_id)],
            last.as_deref(),
            limit,
            |r| {
                Ok(WalkCandidate {
                    place: r.get(0)?,
                    id: FileId::new(r.get(1)?),
                    folder_volume: r.get::<_, i64>(11)?.cast_unsigned(),
                    folder: r.get_ref(3)?.as_blob()?.into(),
                    name: r.get_ref(4)?.as_blob()?.into(),
                    mtime: r.get(5)?,
                    turns: r.get(6)?,
                    size: r.get(7)?,
                    seq: r.get(8)?,
                    poster_ms: r.get(9)?,
                    content_gen: r.get(10)?,
                })
            },
        )?;
        tx.commit()?;
        Ok(rows.into_iter().map(|(_, candidate)| candidate).collect())
    }

    /// The files of `ids` that the thumbs pass's failure ledger holds, in one statement: a page's made thumbnails are
    /// checked against it, rather than against the whole ledger (`recorded_failures`).
    pub fn thumb_failures_among(&self, ids: &[FileId]) -> Result<BTreeSet<FileId>> {
        crate::writers::failures_among(&self.conn, FilePass::Thumbs, ids)
    }
}

/// A file of a thumbs walk's page (`thumb_walk_page`): what the pass needs of it, and its place on its volume (its key,
/// with its id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkCandidate {
    /// The file's place on its volume (its record, `file_ref & 0xFFFFFFFFFFFF`): the first key of the walk.
    pub place: i64,
    /// The file.
    pub id: FileId,
    /// Its folder's volume (the serial; the folder's, which a file under a followed link need not share).
    pub folder_volume: u64,
    /// Its folder's place on that volume, as stored.
    pub folder: Box<[u8]>,
    /// Its name, as stored.
    pub name: Box<[u8]>,
    /// Its modification time.
    pub mtime: i64,
    /// Its quarter turns.
    pub turns: u8,
    /// Its size in bytes.
    pub size: u64,
    /// Its change number.
    pub seq: i64,
    /// A video's poster time (none for a picture).
    pub poster_ms: Option<i64>,
    /// Its content generation (`files.content_gen`).
    pub content_gen: i64,
}

/// The thumbs walk's keys: the file's place on its volume, then its id (unique), both ascending: `files_present_order`'s
/// order, so a page is one range on that index.
fn walk_keys() -> KeySeek {
    KeySeek::new(vec![
        Key { column: "(f.file_ref & 0xFFFFFFFFFFFF)", dir: Dir::Asc },
        Key { column: "f.id", dir: Dir::Asc },
    ])
}

/// The conditions a file must meet to be a thumbs source (the view `thumb_sources`' `WHERE`, on alias `f`): a present file,
/// with a successful analysis of its current mtime and content, that the failure ledger does not hold unchanged
/// (`thumbs_not_failed!`).
fn source_condition() -> String {
    format!(
        "f.missing = 0
         AND EXISTS (SELECT 1 FROM analysis a WHERE a.file_id = f.id AND a.error IS NULL AND a.mtime = f.mtime
                     AND a.content_gen = f.content_gen)
         AND {}",
        thumbs_not_failed!("f")
    )
}

/// The walk's columns: the keys first, then the candidate's. The file's work link is the lane's (`RootSet::lane_link`, the
/// import's): the join is the membership, so a page lists only the files under `set`'s roots, and reads each through a path
/// under them. The poster time is a video's (`kind_video!`), 0 when the analysis has none; a picture has none (NULL).
fn walk_select(set: &RootSet) -> String {
    format!(
        concat!(
            "SELECT (f.file_ref & 0xFFFFFFFFFFFF), f.id, l.folder_id, (SELECT path FROM folders WHERE id = l.folder_id),
                l.name, f.mtime, f.turns, f.size, f.seq,
                CASE WHEN f.kind = {video} THEN coalesce((SELECT poster_ms FROM analysis WHERE file_id = f.id), 0) END,
                f.content_gen,
                (SELECT v.serial FROM folders fo JOIN volumes v ON v.id = fo.volume WHERE fo.id = l.folder_id)
         FROM files f{lane}"
        ),
        video = pg_model::kind_video!(),
        lane = set.lane_link("f")
    )
}

/// The walk's condition, with the volume (its interned id) as `?1`: the present files of the volume that are thumbs sources
/// (`source_condition`). Written out as `files_present_order`'s partial condition and its columns, so the planner uses that
/// index.
fn walk_filter() -> String {
    format!("f.volume = ?1 AND {}", source_condition())
}

/// The statement the borders oracle runs: the due analyses of the set (`from`, from `borders_from`) that the Thumbs pass has
/// not failed, in volume then record order.
#[cfg(test)]
fn borders_statement(from: &str) -> String {
    format!(
        concat!(
            "SELECT {} {} AND f.missing = 0 AND f.pending = 0
               AND ",
            thumbs_not_failed!("f"),
            "
             ORDER BY f.volume, f.file_ref & 0xFFFFFFFFFFFF, f.id"
        ),
        work_columns!(),
        from,
    )
}

impl Catalog {
    /// The volumes the files `ids` are on, as the catalog stores them (the ids that are not in the catalog are none). A job
    /// that changes those files holds the lanes of those volumes while it does.
    pub fn volumes_of(&self, ids: &[FileId]) -> Result<BTreeSet<u64>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT v.serial FROM files f JOIN volumes v ON v.id = f.volume WHERE f.id = ?1")?;
        let mut volumes = BTreeSet::new();
        for id in ids {
            // A volume's serial is stored as the SQL integer of its bits: the identity edge (`convert::identity_to_sql`).
            let found: Option<i64> = stmt.query_row([id.get()], |row| row.get(0)).optional()?;
            volumes.extend(found.map(i64::cast_unsigned));
        }
        Ok(volumes)
    }

    /// The distinct volumes the catalog holds files on, as their serials, ascending. The cost is one index probe a
    /// volume (`thumb_volumes`), whatever the number of files.
    pub fn volumes(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare_cached(VOLUMES)?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }
}

/// The run's number as the oracles read it (`meta.run`): a file marked unreadable in the run is not listed (D11).
#[cfg(test)]
const RUN_NOW: &str = "(SELECT value FROM meta WHERE key = 'run')";

/// The import oracle's query (`Catalog::pending_import`), for the roots `roots`: the old whole-list statement, read in one
/// pass, in the order the cursor gives (volume, then record). The lane link is the one the cursor probes (`RootSet::lane_link`).
#[cfg(test)]
pub(crate) fn pending_import_sql(roots: &RootSet) -> String {
    format!(
        "SELECT {}, f.volume AS volume, f.file_ref & 0xFFFFFFFFFFFF AS record
         FROM files f INDEXED BY files_to_import{}
         WHERE f.missing = 0 AND f.pending = 1 AND f.unreadable_run IS NOT {RUN_NOW}
         ORDER BY f.volume, f.file_ref & 0xFFFFFFFFFFFF, f.id",
        work_columns!(),
        roots.lane_link("f"),
    )
}

/// The files whose borders are due, for the roots: the borders' condition (`files_borders_due`'s, not failed by the
/// thumbnails, not marked by the borders pass in the run), the `FROM` clause of [`borders_statement`].
#[cfg(test)]
fn borders_from(roots: &RootSet) -> String {
    format!(
        "FROM files f{}WHERE f.missing = 0 AND f.pending = 0 AND f.borders_due = 1 AND f.borders_unreadable_run IS NOT {RUN_NOW}",
        roots.lane_link("f")
    )
}

/// The owed-hashes rows joined for the roots: the hashes' condition (not marked by the hashes pass in the run), the
/// `FROM` clause of [`pending_hashes`]' statement.
#[cfg(test)]
fn hashes_from(roots: &RootSet) -> String {
    format!(
        "FROM hashes_owed h JOIN analysis a ON a.file_id = h.file_id JOIN files f ON f.id = h.file_id{}
         WHERE f.hashes_unreadable_run IS NOT {RUN_NOW}",
        roots.lane_link("f")
    )
}

/// The oracle's rows, each a work item made from `work_columns!()` (and the row's other columns, through `make`): the
/// old whole-list reads, kept for the cursors' tests.
#[cfg(test)]
fn oracle_rows<T>(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
    make: impl Fn(WorkItem, &rusqlite::Row<'_>) -> Result<T>,
) -> Result<Oracle<T>> {
    let mut stmt = conn.prepare(sql)?;
    let mut rows = stmt.query(params)?;
    let mut items = Vec::new();
    while let Some(r) = rows.next()? {
        pg_span::tick();
        let item = work_item_of(conn, r)?;
        items.push(make(item, r)?);
    }
    Ok(Oracle { items })
}

/// The whole list an oracle gave, as a `Vec` (the test oracle of a cursor's drain).
#[cfg(test)]
pub(crate) struct Oracle<T> {
    pub(crate) items: Vec<T>,
}

#[cfg(test)]
impl<T> Oracle<T> {
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// The work item of a row of `work_columns!()` (its first eight columns), its folder's path read from the catalog.
fn work_item_of(conn: &Connection, r: &rusqlite::Row<'_>) -> Result<WorkItem> {
    let folder_id: i64 = r.get(1)?;
    Ok(WorkItem {
        id: FileId::new(r.get(0)?),
        folder_volume: crate::cursors::folder_volume(conn, folder_id)?,
        folder: std::sync::Arc::from(crate::cursors::folder_bytes(conn, folder_id)?),
        name: Box::from(r.get_ref(2)?.as_blob()?),
        size: r.get(3)?,
        mtime: r.get(4)?,
        turns: Turns::new(r.get(5)?),
        kind: crate::types::kind_at(r, 6)?,
        content_gen: r.get(7)?,
    })
}

/// The item of file `id` as the work lists have it (`work_columns!`), or `None` when it isn't in the catalog.
pub(crate) fn work_item(conn: &Connection, id: FileId) -> Result<Option<WorkItem>> {
    let mut stmt =
        conn.prepare_cached(concat!("SELECT ", work_columns!(), " FROM files f", work_link!(), "WHERE f.id = ?1"))?;
    let mut rows = stmt.query([id.get()])?;
    match rows.next()? {
        Some(r) => Ok(Some(work_item_of(conn, r)?)),
        None => Ok(None),
    }
}

/// What [`Catalog::pairing_work`] reads: the analyses of a reliable quality in a range of file ids (all of them, or one
/// part of a split read), scanned in file-id order (`analysis`'s rowid order, so the `ORDER BY` costs no sort). Which of them are pictures, and which owe their pairs, comes from four id
/// sets read before it in the same snapshot, each from an index alone ([`WITH_IDENTITY`], [`PRESENT`],
/// [`PRESENT_PENDING`], [`OWED_IDS`]), and walked beside the scan: no lookup per row. A row with no stored hashes is a
/// legacy one, counted in the same scan.
///
/// A picture is the analysis of a file with an identity. A pair is a fact about two stored analyses, so a missing or
/// pending file's analysis is a partner like any other: a picture paired while its partner's file was away is never
/// owed again when the file comes back without a new analysis (a rescan that finds it, a rebind, a turn undone, an
/// mtime put back, an older build's import version), and a pair the pass left out then would never be made. A pair
/// with a missing file is hidden where pairs are shown (`present_pdq_pairs`), and every new analysis drops its file's
/// pairs and owes them again. A displaced row (no identity, `volume IS NULL`) is left out: its analysis stays only until
/// a replacement deletes it, its pairs could never be shown, and the file's new row would pair with it. So is an
/// analysis with no `files` row at all, which the foreign key's cascade leaves none of.
pub(crate) const PICTURES: &str = "SELECT file_id, pdq_dihedral, pdq_quality FROM analysis
     WHERE file_id BETWEEN ?2 AND ?3 AND pdq_quality >= ?1 ORDER BY file_id";
/// The files with an identity, from the `files_identity` index alone (NULLs sort first, so this is one range).
pub(crate) const WITH_IDENTITY: &str = "SELECT id FROM files WHERE volume IS NOT NULL";
/// The present files, and the present ones the import has yet to analyze: those of the first and not the second make
/// their pairs ([`OWED`]'s rule), and only they count as legacy. The present files are read from `files_present_order`'s
/// entries (a partial index of the present files, so no row is read), in the index's order; the caller sorts them.
pub(crate) const PRESENT: &str = "SELECT id FROM files INDEXED BY files_present_order WHERE missing = 0";
pub(crate) const PRESENT_PENDING: &str =
    "SELECT id FROM files INDEXED BY files_to_import WHERE missing = 0 AND pending = 1";
/// The pictures that owe their pairs.
const OWED_IDS: &str = "SELECT file_id FROM pairs_owed ORDER BY file_id";
/// The rows an id set's read takes between two ticks.
const TICK_ROWS: usize = 4096;

/// A set of file ids read by one statement, sorted: a sorted list rather than a bitmap, so a catalog's largest id does
/// not size it.
struct IdSet(Vec<i64>);

impl IdSet {
    /// The set `sql` reads, as the statement `name` (the thread's note while it runs, `pairing.<set>`), ticking every
    /// [`TICK_ROWS`] rows: a read of millions of ids moves, and is named while it runs.
    fn read(tx: &Connection, sql: &str, name: &str) -> Result<IdSet> {
        let _statement = pg_span::in_statement(name);
        let mut stmt = tx.prepare(sql)?;
        let mut rows = stmt.query([])?;
        let mut ids: Vec<i64> = Vec::new();
        while let Some(r) = rows.next()? {
            ids.push(r.get(0)?);
            if ids.len().is_multiple_of(TICK_ROWS) {
                pg_span::tick();
            }
        }
        ids.sort_unstable();
        Ok(IdSet(ids))
    }

    /// A walk of the set, asked about ids that never decrease.
    fn walk(&self) -> IdWalk<'_> {
        IdWalk { rest: &self.0 }
    }

    /// A walk of the set's ids from `id` on.
    fn walk_from(&self, id: i64) -> IdWalk<'_> {
        IdWalk { rest: self.0.get(self.0.partition_point(|&x| x < id)..).unwrap_or_default() }
    }
}

/// [`IdSet::walk`]: each question skips the ids below the one asked, so a walk beside a scan costs one step a member.
struct IdWalk<'s> {
    rest: &'s [i64],
}

impl IdWalk<'_> {
    /// Whether `id` is in the set: `id` is at least every id asked before.
    fn has(&mut self, id: i64) -> bool {
        while let Some((&first, rest)) = self.rest.split_first()
            && first < id
        {
            self.rest = rest;
        }
        self.rest.first() == Some(&id)
    }
}

/// A picture's stored hashes, as the load's column holds them.
type Hashes = [pg_model::pdq::Hash; pg_model::pdq::ORIENTATIONS];

/// Where a part of the load's scan puts its pictures, in id order.
trait Columns {
    fn put(&mut self, id: i64, hashes: Hashes, quality: u8);
}

/// The load's columns, grown by each picture: a load in one part, with nothing to fill first or move after.
struct Grown {
    ids: Vec<i64>,
    hashes: Vec<Hashes>,
    quality: Vec<u8>,
}

impl Grown {
    fn with_capacity(n: usize) -> Grown {
        Grown { ids: Vec::with_capacity(n), hashes: Vec::with_capacity(n), quality: Vec::with_capacity(n) }
    }
}

impl Columns for Grown {
    fn put(&mut self, id: i64, hashes: Hashes, quality: u8) {
        self.ids.push(id);
        self.hashes.push(hashes);
        self.quality.push(quality);
    }
}

/// A part's own slices of the load's columns (a split load, each part on a thread of its own), as long as its files
/// with an identity are many (the most pictures it can hold); `filled` slots are its pictures.
struct Slots<'w> {
    ids: &'w mut [i64],
    hashes: &'w mut [Hashes],
    quality: &'w mut [u8],
    filled: usize,
}

impl Columns for Slots<'_> {
    #[expect(clippy::unreachable, reason = "the caller sizes each part to its files with an identity, one slot each")]
    fn put(&mut self, id: i64, hashes: Hashes, quality: u8) {
        let at = self.filled;
        let (Some(i), Some(h), Some(q)) = (self.ids.get_mut(at), self.hashes.get_mut(at), self.quality.get_mut(at))
        else {
            unreachable!("a part has a slot for each of its files with an identity, and each picture is one");
        };
        (*i, *h, *q) = (id, hashes, quality);
        self.filled += 1;
    }
}

/// What one part of the load's scan left out of its columns, each in id order: the legacy rows (no stored hashes), and
/// the malformed ones (stored hashes that don't read as this build's: another length, or not a blob at all).
#[derive(Default)]
struct LeftOut {
    legacy: Vec<i64>,
    malformed: Vec<i64>,
}

/// Scans the file ids `lo..=hi` of `analysis` on `conn` (one statement, so one snapshot), putting the analyses of the
/// files in `identity` in `out`; returns the rows it left out. A malformed row is left out and named, not an error: one
/// bad row must not fail every pairing pass (section 6). Its picture is analysed again (`PairsWriter::repend_malformed`).
fn scan_part(conn: &Connection, identity: &IdSet, lo: i64, hi: i64, out: &mut impl Columns) -> Result<LeftOut> {
    let mut identity = identity.walk_from(lo);
    let mut stmt = conn.prepare(PICTURES)?;
    let mut rows = stmt.query(rusqlite::params![pg_model::pdq::MIN_QUALITY, lo, hi])?;
    let mut left = LeftOut::default();
    while let Some(r) = rows.next()? {
        pg_span::tick();
        let raw: i64 = r.get(0)?;
        if !identity.has(raw) {
            continue;
        }
        let hashes = match r.get_ref(1)? {
            ValueRef::Null => {
                left.legacy.push(raw);
                continue;
            }
            ValueRef::Blob(blob) => pg_model::pdq::from_blob(blob),
            ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Text(_) => None,
        };
        let quality: Option<u8> = r.get(2).ok();
        match (hashes, quality) {
            (Some(hashes), Some(quality)) => out.put(raw, hashes, quality),
            _ => left.malformed.push(raw),
        }
    }
    Ok(left)
}

/// [`Catalog::pairing_work`], read on `conn` in one transaction, with `analysis` scanned on `opener`'s connections in
/// up to `threads` parts at once (each thread started by `start`), or in `conn`'s transaction alone without one.
///
/// The parts are cut at equal counts of files with an identity. `conn` reads the pairing marks first, so every part's
/// snapshot is that one's or a later one: a change to an analysis between them moves the epoch, and the pass's writes
/// then guard every pair (`PairsWriter::write`), which is what makes pictures read in several snapshots safe. The other
/// id sets are read on `conn` while the parts scan.
fn pairing_work_on(
    conn: &Connection,
    opener: Option<ReadOnly>,
    threads: usize,
    start: &(dyn Fn() + Sync),
) -> Result<PairingWork> {
    // Gated (D32): the pairs' flags and the owed set are read as they stand, which only the Upgrade's steps make exact.
    crate::upgrade::gate_at(conn, crate::upgrade::Need::Pairing)?;
    // And while a first import's walk has the present files' indexes set aside (`deferred`): `PRESENT` names them.
    crate::deferred_ddl::gate(conn, crate::deferred_ddl::PAIRING_NEEDS)?;
    let tx = conn.unchecked_transaction()?;
    let marks = pairing_marks(&tx)?;
    // Another build prepared the catalog's pairing (section 6): its rows may be in its layout, and its pairing owes the
    // pairs, so none is read. The pass sees the version and makes nothing.
    if marks.version != pg_model::versions::PAIRING_VERSION {
        tx.commit()?;
        return Ok(PairingWork {
            ids: Vec::new(),
            owed: Vec::new(),
            hashes: Vec::new(),
            quality: Vec::new(),
            legacy: 0,
            malformed: Vec::new(),
            marks,
        });
    }
    let identity = IdSet::read(&tx, WITH_IDENTITY, "pairing.identity")?;
    let read_sets = || -> Result<[IdSet; 3]> {
        Ok([
            IdSet::read(&tx, PRESENT, "pairing.present")?,
            IdSet::read(&tx, PRESENT_PENDING, "pairing.present_pending")?,
            IdSet::read(&tx, OWED_IDS, "pairing.owed")?,
        ])
    };
    // Each picture is a file with an identity: the columns never grow.
    let bound = identity.0.len();
    let parts = threads.clamp(1, bound.max(1));
    let (columns, left, sets) = match opener {
        Some(opener) if parts > 1 => split_scan(&opener, &identity, parts, start, &read_sets)?,
        _ => {
            let mut columns = Grown::with_capacity(bound);
            let left = {
                let _statement = pg_span::in_statement("pairing.pictures");
                scan_part(&tx, &identity, i64::MIN, i64::MAX, &mut columns)?
            };
            (columns, left, read_sets()?)
        }
    };
    let LeftOut { legacy, malformed } = left;
    let [present, pending, owed] = sets;
    // Present and not pending: the pass can make its pairs, and only then is a legacy row counted.
    let (mut present_w, mut pending_w, mut owed_w) = (present.walk(), pending.walk(), owed.walk());
    let owes: Vec<bool> =
        columns.ids.iter().map(|&id| present_w.has(id) && !pending_w.has(id) && owed_w.has(id)).collect();
    let (mut present_w, mut pending_w) = (present.walk(), pending.walk());
    let legacy = count_u64(legacy.iter().filter(|&&id| present_w.has(id) && !pending_w.has(id)).count());
    tx.commit()?;
    let Grown { ids, hashes, quality } = columns;
    Ok(PairingWork {
        ids: ids.into_iter().map(FileId::new).collect(),
        owed: owes,
        hashes,
        quality,
        legacy,
        malformed: malformed.into_iter().map(FileId::new).collect(),
        marks,
    })
}

/// The scan of [`pairing_work_on`] in `parts` parts at once, each on a connection of `opener`'s and a thread of its own,
/// while `read_sets` reads the other id sets on the caller's: the columns, the legacy rows' ids and those sets. The
/// columns are filled first and each part writes a slice of its own, then the parts are moved together in id order: the
/// columns are never copied whole.
fn split_scan(
    opener: &ReadOnly,
    identity: &IdSet,
    parts: usize,
    start: &(dyn Fn() + Sync),
    read_sets: &dyn Fn() -> Result<[IdSet; 3]>,
) -> Result<(Grown, LeftOut, [IdSet; 3])> {
    let bound = identity.0.len();
    // Part k holds the identity ids cuts[k]..cuts[k + 1].
    let cuts: Vec<usize> = (0..=parts).map(|k| k * bound / parts).collect();
    let mut columns = Grown {
        ids: vec![0; bound],
        hashes: vec![[pg_model::pdq::Hash([0; 32]); pg_model::pdq::ORIENTATIONS]; bound],
        quality: vec![0; bound],
    };
    let (sets, scanned) = {
        let mut split = Vec::with_capacity(parts);
        let (mut ids, mut hashes, mut quality) =
            (&mut columns.ids[..], &mut columns.hashes[..], &mut columns.quality[..]);
        for (k, pair) in cuts.windows(2).enumerate() {
            #[expect(clippy::unreachable, reason = "`windows(2)` yields slices of length two, always")]
            let &[from, to] = pair else { unreachable!("windows of two") };
            let lo = if k == 0 { i64::MIN } else { identity.0.get(from).copied().unwrap_or(i64::MAX) };
            let hi = match identity.0.get(to) {
                Some(&next) if k + 1 < parts => next - 1,
                _ => i64::MAX,
            };
            let (part_ids, more_ids) = std::mem::take(&mut ids).split_at_mut(to - from);
            let (part_hashes, more_hashes) = std::mem::take(&mut hashes).split_at_mut(to - from);
            let (part_quality, more_quality) = std::mem::take(&mut quality).split_at_mut(to - from);
            (ids, hashes, quality) = (more_ids, more_hashes, more_quality);
            split.push((lo, hi, Slots { ids: part_ids, hashes: part_hashes, quality: part_quality, filled: 0 }));
        }
        // The parts' threads are named, and each is adopted into the span the caller is in, so its movement is the pass's.
        // On a lane's thread (`lane-K-…`), their names carry the lane (`lane-K-pair-load-0`).
        let span = tracing::Span::current();
        let lane = std::thread::current()
            .name()
            .and_then(|n| n.strip_prefix("lane-"))
            .and_then(|rest| rest.split_once('-'))
            .map(|(k, _)| k)
            .filter(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))
            .map_or_else(String::new, |k| format!("lane-{k}-"));
        /// The parts' joined results: the read's id sets, and each part's outcome.
        type Joined = (Result<[IdSet; 3]>, Vec<Result<(usize, LeftOut)>>);
        std::thread::scope(|scope| -> Result<Joined> {
            let mut handles = Vec::with_capacity(parts);
            for (k, (lo, hi, mut slots)) in split.into_iter().enumerate() {
                let span = span.clone();
                let handle = std::thread::Builder::new().name(format!("{lane}pair-load-{k}")).spawn_scoped(
                    scope,
                    move || -> Result<(usize, LeftOut)> {
                        pg_span::adopt(&span);
                        start();
                        let _statement = pg_span::in_statement("pairing.pictures");
                        let left = scan_part(&opener.open()?, identity, lo, hi, &mut slots)?;
                        Ok((slots.filled, left))
                    },
                )?;
                handles.push(handle);
            }
            let sets = read_sets();
            let waiting = pg_span::idle_for("pair load parts");
            let scanned: Vec<Result<(usize, LeftOut)>> = handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
                .collect();
            drop(waiting);
            Ok((sets, scanned))
        })?
    };
    let sets = sets?;
    let scanned = scanned.into_iter().collect::<Result<Vec<_>>>()?;
    let mut filled = 0;
    let mut left = LeftOut::default();
    for ((part, part_left), &from) in scanned.into_iter().zip(&cuts) {
        // The first part is where it belongs already.
        if from != filled {
            columns.ids.copy_within(from..from + part, filled);
            columns.hashes.copy_within(from..from + part, filled);
            columns.quality.copy_within(from..from + part, filled);
        }
        filled += part;
        left.legacy.extend(part_left.legacy);
        left.malformed.extend(part_left.malformed);
    }
    columns.ids.truncate(filled);
    columns.hashes.truncate(filled);
    columns.quality.truncate(filled);
    Ok((columns, left, sets))
}

impl Reader<'_> {
    /// [`Catalog::pairing_work`], on this reader's connection.
    pub fn pairing_work(&self) -> Result<PairingWork> {
        self.pairing_work_split(1, &|| {})
    }

    /// [`Self::pairing_work`] with `analysis` scanned in up to `threads` parts at once, each on a connection of its own
    /// that shares this reader's cache budget, and on a thread started by `start` (the pass's priority). The parts read
    /// in snapshots no older than the pairing marks' (`pairing_work_on` says why that is safe). In memory, one part.
    pub fn pairing_work_split(&self, threads: usize, start: &(dyn Fn() + Sync)) -> Result<PairingWork> {
        let opener = if threads > 1 { self.opener(threads) } else { None };
        pairing_work_on(self.conn(), opener, threads, start)
    }
}

/// The owed pictures the pairing pass can make: those of present, non-pending files (`PairingWork::owed`). A missing
/// or pending one stays owed, and the first pass after its file is back makes its pairs.
const OWED: &str = concat!("FROM pairs_owed o CROSS JOIN files f WHERE f.id = o.file_id AND ", present_ready!(f));

/// The files that owe their duplicate hashes (`hashes_owed`), of present, non-pending files: the one predicate of
/// [`Catalog::owed_hashes`] and [`Catalog::has_owed_hashes`].
const OWED_HASHES: &str =
    concat!("FROM hashes_owed h CROSS JOIN files f WHERE f.id = h.file_id AND ", present_ready!(f));

/// The old whole-list queries of the four work lists, kept as the cursors' oracle (`cursors.rs`'s tests drain each cursor
/// and compare it with these). Each is one statement, read in one pass: the list's order is the cursor's.
#[cfg(test)]
impl Catalog {
    /// Files whose analysis is absent or stale (`files.pending`) and whose present link is in the roots, in on-disk order
    /// (volume, then MFT record number). The import's oracle.
    pub(crate) fn pending_import(&self, roots: &[RootId]) -> Result<Oracle<WorkItem>> {
        oracle_rows(&self.conn, &pending_import_sql(&RootSet::new(roots)), [], |item, _| Ok(item))
    }

    /// Files whose borders are due in the roots, that the Thumbs pass has not failed, in on-disk order: the borders oracle.
    pub(crate) fn pending_borders(&self, roots: &[RootId]) -> Result<Oracle<WorkItem>> {
        oracle_rows(&self.conn, &borders_statement(&borders_from(&RootSet::new(roots))), [], |item, _| Ok(item))
    }

    /// The owed hashes of the roots' present, non-pending files, in on-disk order: the hashes oracle.
    pub(crate) fn pending_hashes(&self, roots: &[RootId]) -> Result<Oracle<WorkItem>> {
        let sql = format!(
            "SELECT {} {} AND f.missing = 0 AND f.pending = 0 ORDER BY f.volume, f.file_ref & 0xFFFFFFFFFFFF, f.id",
            work_columns!(),
            hashes_from(&RootSet::new(roots)),
        );
        oracle_rows(&self.conn, &sql, [], |item, _| Ok(item))
    }

    /// The files in the roots that owe a placeholder (`owed_placeholders_over`, on the lane's link), in on-disk order: the
    /// placeholders oracle.
    pub(crate) fn pending_placeholders(&self, roots: &[RootId]) -> Result<Oracle<PlaceholderWork>> {
        let sql = format!(
            "SELECT {}, CASE WHEN f.kind = {} THEN coalesce(a.poster_ms, 0) END AS poster_ms {}
             ORDER BY f.volume, f.file_ref & 0xFFFFFFFFFFFF, f.id",
            work_columns!(),
            pg_model::kind_video!(),
            owed_placeholders_over(&RootSet::new(roots).lane_link("f")),
        );
        oracle_rows(&self.conn, &sql, [PLACEHOLDER_VERSION], |item, r| {
            Ok(PlaceholderWork { item, poster_ms: r.get::<_, Option<i64>>(8)?.unwrap_or(0) })
        })
    }
}

impl Catalog {
    /// How many files the Placeholders pass still owes a placeholder (the rows `pending_placeholders` gives).
    pub fn owed_placeholders(&self) -> Result<u64> {
        let owed = owed_placeholders_over(WHOLE_LINK);
        Ok(self.conn.query_row(&format!("SELECT count(*) {owed}"), [PLACEHOLDER_VERSION], |r| r.get(0))?)
    }

    /// How many present, non-pending files are stored without their duplicate hashes (`hashes_owed`): the status's count
    /// of what duplicates detection, while it was off, left for the Hashes pass.
    pub fn owed_hashes(&self) -> Result<u64> {
        Ok(self.conn.query_row(&format!("SELECT count(*) {OWED_HASHES}"), [], |r| r.get(0))?)
    }

    /// The pictures the pairing pass pairs, in file-id order, read in one snapshot: a picture is an analysis with stored
    /// hashes and a reliable quality, of a file with an identity (missing and pending ones too: `PICTURES` says
    /// why). The owed ones the pass can make (a `pairs_owed` row, the file present and not pending) are among them,
    /// with the others (the stored side). One snapshot, because a file that changed between two reads could be owed a
    /// pair that its partner's read never sees. The columns are sized from the files with an identity first, so they
    /// never grow, and each row's hashes are read from the blob in place. The pass reads it
    /// on a [`Reader`] of its own ([`Reader::pairing_work`]).
    pub fn pairing_work(&self) -> Result<PairingWork> {
        pairing_work_on(&self.conn, None, 1, &|| {})
    }

    /// Owe every eligible picture its pairs again, and drop the pairs (`Catalog::pairs_again`): what the pairing pass
    /// then makes is all of them again. Returns how many are owed. The WAL this write leaves is merged into the file
    /// before returning: otherwise the pass's first commits merge it, which stalls the first of them on a library of
    /// this size.
    pub fn pairs_again(&mut self) -> Result<u64> {
        let tx = write_transaction(&self.conn)?;
        let owed = crate::lifecycle::owe_pairs_again(&tx)?;
        tx.commit()?;
        checkpoint_truncate(&self.conn)?;
        Ok(owed)
    }

    /// How many pictures owe their pairs: the files the pairing pass has yet to pair (present and not pending).
    pub fn owed_pairs(&self) -> Result<u64> {
        Ok(self.conn.query_row(&format!("SELECT count(*) {OWED}"), [], |r| r.get(0))?)
    }

    /// Whether any file owes its duplicate hashes (`hashes_owed`, present and not pending): one probe. The duplicate
    /// list waits while one does (`NOT_DUPLICATES`).
    pub fn has_owed_hashes(&self) -> Result<bool> {
        Ok(self.conn.query_row(&format!("SELECT EXISTS(SELECT 1 {OWED_HASHES})"), [], |r| r.get(0))?)
    }

    /// Whether any picture owes its pairs ([`Catalog::owed_pairs`] above zero): the pairing pass's "nothing to do",
    /// one probe.
    pub fn has_owed_pairs(&self) -> Result<bool> {
        Ok(self.conn.query_row(&format!("SELECT EXISTS(SELECT 1 {OWED})"), [], |r| r.get(0))?)
    }

    /// Make these files due for the import again (`files.pending`), whatever their analysis: after a fix to what
    /// the import reads, which does not bump IMPORT_VERSION. Their next analysis
    /// clears it, as any does (`analysis_added`). Missing files are left as they are. Returns how many it marked.
    pub fn mark_pending(&self, ids: &[FileId]) -> Result<usize> {
        let mut marked = 0;
        // Each batch of `SWEEP_BATCH` ids is a write transaction of its own, so the write lock is not held across all.
        for batch in ids.chunks(crate::types::SWEEP_BATCH) {
            let tx = write_transaction(&self.conn)?;
            {
                let mut mark = tx.prepare("UPDATE files SET pending = 1 WHERE id = ?1 AND missing = 0")?;
                for id in batch {
                    marked += mark.execute([id.get()])?;
                }
            }
            tx.commit()?;
        }
        Ok(marked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::fixtures::spelled;
    use crate::fixture::{File, insert, raw};
    use crate::test_support::{store_taken, versions};
    use pg_model::ids::FolderId;
    use pg_model::rules::PathRules;
    use std::path::Path;

    /// Six files on three drives, each a root (`D:\x`, `E:\y`, `G:\z`), their records out of id order: on E, file 4's record
    /// is below file 3's, and on G, file 6's below file 5's. Files 1 and 2 are on D, 3 and 4 on E, 5 and 6 on G. Files 1,
    /// 3 and 4 are analysed (their hashes and borders are owed, and they are placed); files 2, 5 and 6 are pending.
    fn three_volumes() -> Catalog {
        let rules = PathRules::Windows;
        let mut c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        crate::fixture::state::add_scan(&c, 1, &spelled(rules, "D:")).unwrap();
        for (id, path) in [(1, r"D:\x"), (2, r"E:\y"), (3, r"G:\z")] {
            crate::fixture::state::add_folder(&c, id, &spelled(rules, path)).unwrap();
            assert!(c.add_root(&crate::fixture::location(rules, path).unwrap()).unwrap());
        }
        let file = |id: i64, folder: i64, file_ref: i64, name: &'static str| File {
            file_ref,
            ..File::new(FileId::new(id), FolderId::new(folder), name, 10, 100)
        };
        insert(
            &c,
            &[
                file(1, 1, 2, "a.jpg"),
                file(2, 1, 1, "b.jpg"),
                file(3, 2, 9, "c.jpg"),
                file(4, 2, 5, "d.jpg"),
                file(5, 3, 7, "e.jpg"),
                file(6, 3, 3, "f.jpg"),
            ],
        )
        .unwrap();
        for (id, drive) in [(1, 'D'), (2, 'D'), (3, 'E'), (4, 'E'), (5, 'G'), (6, 'G')] {
            raw::set_volume(&c, FileId::new(id), Some(i64::from(u32::from(drive))));
        }
        let all = every(&c);
        for id in [1, 3, 4] {
            let items = c.pending_import(&all).unwrap().items;
            let item = items.iter().find(|i| i.id == FileId::new(id)).unwrap();
            store_taken(&mut c, item, None);
        }
        c
    }

    /// Every root of the catalog: the roots the work lists take for the whole library.
    fn every(c: &Catalog) -> Vec<RootId> {
        c.roots().unwrap().iter().map(|r| r.id).collect()
    }

    /// The root at `text` (a Windows path), as the lists take it.
    fn root_at(c: &Catalog, text: &str) -> RootId {
        c.root_id(&crate::fixture::location(PathRules::Windows, text).unwrap()).unwrap().unwrap()
    }

    /// The ids of the import, hashes, borders and placeholder lists for `roots`, in the order each gives them.
    fn lists(c: &Catalog, roots: &[RootId]) -> [Vec<i64>; 4] {
        [
            c.pending_import(roots).unwrap().items.iter().map(|i| i.id.get()).collect(),
            c.pending_hashes(roots).unwrap().items.iter().map(|i| i.id.get()).collect(),
            c.pending_borders(roots).unwrap().items.iter().map(|i| i.id.get()).collect(),
            c.pending_placeholders(roots).unwrap().items.iter().map(|p| p.item.id.get()).collect(),
        ]
    }

    /// The work list's loop (`work_list_mapped`) ticks the thread's pulse once per row: the three pending files of
    /// `three_volumes` move it at least three times.
    #[test]
    fn the_work_list_moves_the_pulse_for_each_row() {
        let c = three_volumes();
        let pulse = pg_span::current().expect("the test thread has a pulse");
        let before = pulse.loop_progress();
        let list = c.pending_import(&every(&c)).unwrap();
        assert_eq!(list.items.len(), 3);
        assert!(pulse.loop_progress() >= before + 3, "{} -> {}", before, pulse.loop_progress());
    }

    #[test]
    fn the_lists_of_all_roots_are_the_lists_of_each_root_in_volume_then_record_order() {
        let c = three_volumes();
        let all = lists(&c, &every(&c));
        assert_eq!(all, [vec![2, 6, 5], vec![1, 4, 3], vec![1, 4, 3], vec![1, 4, 3]]);
        let mut union: [Vec<i64>; 4] = Default::default();
        for path in [r"D:\x", r"G:\z", r"E:\y"] {
            for (acc, part) in union.iter_mut().zip(lists(&c, &[root_at(&c, path)])) {
                acc.extend(part);
            }
        }
        assert_eq!(union, all, "the roots' lists, one after another, are the whole catalog's");
        assert_eq!(
            lists(&c, &[root_at(&c, r"E:\y")]),
            [vec![], vec![4, 3], vec![4, 3], vec![4, 3]],
            "within a root, by record"
        );
    }

    /// No root lists nothing: a catalog with no roots has no work, whatever its files.
    #[test]
    fn no_roots_list_nothing() {
        let c = three_volumes();
        let no_roots: &[RootId] = &[];
        assert_eq!(lists(&c, no_roots), [Vec::<i64>::new(), Vec::new(), Vec::new(), Vec::new()]);
    }

    #[test]
    fn volumes_is_a_search_of_the_volume_index_not_a_scan_of_files() {
        let c = three_volumes();
        // Each interned volume, and a probe of the identity index for a file on it.
        let plan = raw::query_plan(&c, VOLUMES, []);
        assert!(plan.contains("files_identity (volume=?)") && !plan.contains("SCAN files"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }

    #[test]
    fn volumes_are_the_distinct_volumes_in_order_and_a_displaced_row_is_none() {
        let c = three_volumes();
        // The serials of the drives D, E and G.
        let (d, e, g) = (i64::from(b'D'), i64::from(b'E'), i64::from(b'G'));
        assert_eq!(c.volumes().unwrap(), vec![d, e, g]);
        raw::set_volume(&c, FileId::new(2), None);
        assert_eq!(c.volumes().unwrap(), vec![d, e, g], "a NULL volume is no volume, and its file is still on D");
        raw::set_volume(&c, FileId::new(1), None);
        assert_eq!(c.volumes().unwrap(), vec![e, g], "volume D has no files now");
    }

    /// The import oracle's statement reads the lane's link and the run's mark, in record order, with no `IN` list of
    /// volumes: the roots are the lane's (`RootSet::lane_link`), and the volume order is the statement's.
    #[test]
    fn the_import_oracle_reads_the_lane_link_and_the_run_mark_in_record_order() {
        let sql = pending_import_sql(&RootSet::new(&[RootId::new(1), RootId::new(2)]));
        assert!(sql.contains("JOIN links l ON l.id = (SELECT wl.id FROM links wl"), "{sql}");
        assert!(sql.contains("r.id IN (1,2)"), "{sql}");
        assert!(sql.contains("f.unreadable_run IS NOT (SELECT value FROM meta WHERE key = 'run')"), "{sql}");
        assert!(sql.ends_with("ORDER BY f.volume, f.file_ref & 0xFFFFFFFFFFFF, f.id"), "{sql}");
    }

    /// A file that is pending, on a catalog with no roots, is in no list: the lanes' roots are the only way in.
    #[test]
    fn a_file_with_no_root_is_in_no_list() {
        let (c, _id) = crate::test_support::one_file(PathRules::Posix);
        assert_eq!(c.pending_import(&[]).unwrap().len(), 0);
        assert_eq!(c.pending_borders(&[]).unwrap().len(), 0);
        assert_eq!(c.pending_hashes(&[]).unwrap().len(), 0);
        assert_eq!(c.pending_placeholders(&[]).unwrap().len(), 0);
    }
}

/// The thumbs walk's pages (`thumb_walk_page`): the candidates of a volume in place order, resumed after a key, and the
/// plan guard that the page statement uses `files_present_order` and no temp b-tree.
#[cfg(test)]
mod thumb_walk_tests {
    use super::*;
    use crate::fixture::plan::{Plan, assert_bounded, assert_streaming, steps_of};
    use crate::fixture::{File, insert, state};
    use pg_model::ids::FolderId;
    use pg_model::rules::PathRules;

    /// A catalog of three files on one volume, placed out of id order (2, 1, 3 on disk), with file 3 missing (so not a walk
    /// row), and every file analysed, under the one root `D:\x`. Returns the catalog, and its folder for the run.
    fn catalog() -> (Catalog, std::path::PathBuf) {
        let dir = pg_testkit::run_folder("scratch_thumb_walk", "walk").unwrap();
        let c = Catalog::prepare(&dir.join("catalog.db"), crate::test_support::versions(), PathRules::Windows).unwrap();
        state::add_scan(&c, 1, &crate::browse::fixtures::spelled(PathRules::Windows, "D:")).unwrap();
        state::add_folder(&c, 1, &crate::browse::fixtures::spelled(PathRules::Windows, r"D:\x")).unwrap();
        assert!(c.add_root(&crate::fixture::location(PathRules::Windows, r"D:\x").unwrap()).unwrap());
        insert(
            &c,
            &[
                File { file_ref: 30, ..File::new(FileId::new(1), FolderId::new(1), "a.jpg", 10, 100) },
                File { file_ref: 10, ..File::new(FileId::new(2), FolderId::new(1), "b.jpg", 10, 100) },
                File { file_ref: 20, missing: true, ..File::new(FileId::new(3), FolderId::new(1), "c.jpg", 10, 100) },
            ],
        )
        .unwrap();
        state::stub_analysis_of_all(&c).unwrap();
        (c, dir)
    }

    /// The volume serial of the catalog's one volume.
    fn the_volume(c: &Catalog) -> i64 {
        let volumes = c.thumb_volumes().unwrap();
        assert_eq!(volumes.len(), 1, "one volume");
        volumes[0]
    }

    /// The catalog's roots: the set the walk lists (its one root).
    fn roots(c: &Catalog) -> Vec<RootId> {
        c.roots().unwrap().into_iter().map(|r| r.id).collect()
    }

    /// The first page is the first present file in place order, the next one resumes after its key, and an empty page is the
    /// end of the volume (file 3 is missing, so it is not a row of the walk).
    #[test]
    fn a_walk_page_is_in_place_order_and_resumes_after_its_key() {
        let (c, _dir) = catalog();
        let volume = the_volume(&c);
        let roots = roots(&c);
        let first = c.thumb_walk_page(&roots, volume, None, 1).unwrap();
        assert_eq!(first.iter().map(|w| w.id.get()).collect::<Vec<_>>(), vec![2]);
        assert_eq!(first[0].place, 10);
        let second = c.thumb_walk_page(&roots, volume, Some((first[0].place, first[0].id.get())), 1).unwrap();
        assert_eq!(second.iter().map(|w| w.id.get()).collect::<Vec<_>>(), vec![1]);
        assert_eq!(second[0].place, 30);
        let end = c.thumb_walk_page(&roots, volume, Some((second[0].place, second[0].id.get())), 1).unwrap();
        assert!(end.is_empty(), "the end of the volume");
        assert!(c.thumb_walk_page(&roots, volume + 1000, None, 4096).unwrap().is_empty(), "another volume has none");
        assert!(c.thumb_walk_page(&[], volume, None, 4096).unwrap().is_empty(), "no root lists nothing");
    }

    /// A page of the walk is one keyset seek on `files_present_order`: the statement's plan names the index, uses no temp
    /// b-tree, and searches (no full scan).
    #[test]
    fn the_walk_page_uses_the_present_index_and_no_temp_b_tree() {
        let (c, _dir) = catalog();
        let volume = the_volume(&c);
        let volume_id: i64 =
            c.conn.query_row("SELECT id FROM volumes WHERE serial = ?1", [volume], |r| r.get(0)).unwrap();
        let (sql, _values) = walk_keys().page_statement(
            &walk_select(&RootSet::new(&roots(&c))),
            &walk_filter(),
            &[Value::Integer(volume_id)],
            Some(&[Value::Integer(10), Value::Integer(2)][..]),
            crate::cursors::PAGE_ROWS,
        );
        let plan = Plan::of(&c.conn, &sql).unwrap();
        assert!(plan.mentions("files_present_order"), "the plan uses the present index: {:?}", steps_of(&plan));
        assert_streaming(&plan);
        // `up` is the recursive CTE of `RootSet::reaches` (the folder's walk up to the root, one folder row a level): its
        // scan is its own queue, bounded by the folder's depth, not a scan of a table.
        assert_bounded(&plan, &["up"]);
    }

    /// The failure probe of the thumbs pass answers for the ids it is given, in one statement: a file with no failure is not
    /// in the set.
    #[test]
    fn the_thumbs_failure_probe_names_only_the_failed_ids() {
        let (c, _dir) = catalog();
        assert!(c.thumb_failures_among(&[FileId::new(1), FileId::new(2)]).unwrap().is_empty());
    }
}
