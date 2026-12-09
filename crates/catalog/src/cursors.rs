//! The work cursors: the lists the passes read, a page at a time (plan 4.1). A pass does not take its list whole: a cursor
//! reads the list in keyset pages of at most [`PAGE_ROWS`] examined rows, so what a pass holds for its list is one page,
//! whatever the library holds.
//!
//! **The index walks** (import, borders, placeholders) read their partial index per volume: the volumes in id order (the
//! old `ORDER BY f.volume` ordered by the interned id), and within a volume the index's order, `file_ref & 0xFFFFFFFFFFFF`
//! and then the file id (every index holds the rowid as its last column, so the order needs no sort). A page is a
//! keyset seek of the index rows after the last one read ([`KeySeek::next_page`]): the first key past the cursor's record
//! (`expr >= ?`, with the volume an equality), so a page is one range on its index wherever it is in the volume. (The
//! row-value form, `(expr, id) > (?, ?)`, is not served as a range over an expression key, so it is not used here.) The
//! index rows of a page are
//! then checked one by one by a probe of the file's own row: a row that no longer qualifies, or whose change number is
//! past the start (S0), is not yielded. A page examines at most [`PAGE_ROWS`] index rows, and each is one probe.
//!
//! The probe runs after the page, not in the page's `WHERE`: SQL's `LIMIT` counts the rows a statement returns, so a
//! filter in the statement would let one page examine any number of index rows. Here a page examines exactly its rows.
//!
//! **The hashes list** (`hashes_owed`) is keyed by file id alone, so it has no (volume, place) order. Its owed set is read
//! in file-id pages. When the set fits one page it is sorted in memory; beyond a page each row goes through an external
//! sort by (volume, record, file id) ([`pg_spill::extsort`]), and the sorted stream is read a page at a time: the merge
//! holds one head per run and the sort's fixed buffer, whatever the set's size.
//!
//! **A stop, and the hashes' cost.** A stop drops the cursor, and with it the sort's runs; the next start rebuilds the
//! owed set from the catalog. The build is one pass over the owed set per start: each owed row is read and probed once, and
//! written to the sort. So a start costs O(owed) reads and probes and O(owed log owed) sort I/O, and the memory stays
//! bounded. The 4,096 bound holds per fetch, not across starts: a start re-examines every owed row, so a pass that starts
//! `s` times examines up to `(s + 1) × owed` rows, not `owed + s × PAGE_ROWS`. Resuming from the last emitted key would not
//! cut that: the order needs every owed row read first, and the runs are not kept. Resuming is still correct, because a
//! processed file is no longer owed (its hashes are stored), and one not yet processed is still owed. Starts are per run,
//! not per page, so the cost is a run's, not the page count's.
//!
//! **Snapshots (D6, D31).** Each cursor reads its own connection (read-only, on the catalog's file), so it can move into
//! a pass's feed. S0 and the known total (the counts) are read in the cursor's first transaction. Each page is one short
//! transaction. The walk reads the index as it stands at each page, so a row that became due after S0 is listed when the
//! walk reaches it, and a row changed after S0 that still qualifies is listed too. Both carry a change number past S0,
//! and the walk does not yield them: the list is the subset of the start snapshot whose change numbers are at or before S0.
//!
//! **The total (D6, as amended).** A row this cursor does not yield never lowers a known total. Of the rows it skips, a
//! snapshot row re-stamped mid-pass (which the total counts) and a row that became due mid-pass (which it does not) both
//! carry a change number past S0, and the snapshot's membership is not stored (D6 rejects an O(n) snapshot), so the two
//! cannot be told apart. A row at or before S0 is exact: it is in the snapshot exactly when it still qualifies, and then it
//! is yielded. So the known total is an upper bound on what the pass yields: done never passes it, and done reaches it
//! unless a snapshot row was re-stamped or left the list mid-pass. Only the stamping decides "re-stamped": `files.seq` is set
//! by the triggers that stamp a change (a file's pending 0→1, its size, mtime, turns or missing, an analysis's change).
//! The borders' flag is stamped too (`files_borders_stamp`, `baseline.sql`): a file whose `borders_due` turns on carries a
//! change number past the start, so the walk skips it and the borders total stays exact.
//!
//! **Hook for the bulk walk (2.5).** While `bulk_walk_<kind>` is not `done`, the second stream (flag-2 rows, the Upgrade's
//! stale marks) is merged in key order by the index walk. Not built: its meta keys are not seeded yet (step 2.1). The
//! import's list is `pending = 1` only, as before.

use std::cmp::Ordering;
use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use pg_model::ids::{FileId, FolderId};
use pg_model::notice::FilePass;
use pg_model::path::FolderCache;
use pg_model::turns::Turns;
use pg_model::versions::PLACEHOLDER_VERSION;
use pg_span::Counts as _;
use pg_spill::SpillDir;
use pg_spill::extsort::{DEFAULT_SORT_BUFFER, ExtSort, Sorted};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params_from_iter};

use crate::core::{Catalog, read_only};
use crate::counts;
use crate::error::{Error, Result};
use crate::keyset::{Dir, Key, KeySeek};
use crate::types::{FOLDER_PATH, PlaceholderWork, VolumeSet, WorkItem, kind_at};

/// The placeholder work (`Catalog::pending_placeholders`, `Catalog::owed_placeholders`): the present, non-pending files
/// whose analysis is good and whose placeholder is not at their identity and the current version (`?1`). A file the app
/// is writing is left out until the write is done, and a file the Thumbs pass failed at its identity is left out until
/// it changes or Retry clears its row. The placeholder cursor reads it, and so do the work lists' queries (`work`).
pub(crate) const OWED_PLACEHOLDERS: &str = concat!(
    "FROM files f",
    work_link!(),
    "JOIN analysis a ON a.file_id = f.id AND a.error IS NULL
     LEFT JOIN placeholders p ON p.file_id = f.id AND p.size = f.size AND p.mtime = f.mtime
         AND p.rotation = f.turns AND p.version = ?1
     WHERE ",
    present_ready!(f),
    " AND p.file_id IS NULL
       AND NOT EXISTS (SELECT 1 FROM file_writes w WHERE w.file_id = f.id AND w.temp IS NOT NULL)
       AND ",
    thumbs_not_failed!("f")
);

/// The most rows a page examines: the bound of a fetch, whatever the list. A feed asks for at most this many.
pub const PAGE_ROWS: usize = 4096;

/// The cache of a cursor's connection, in KiB: its reads are one page of index rows and one probe a row.
const CACHE_KIB: u32 = 4096;

/// The width of a hashes row's sort key: a volume, a record and a file id, eight bytes each, big-endian.
const KEY_BYTES: usize = 24;

/// One page of a cursor: the items it yields, and what its examined rows came to for the feed's total. `skipped` is always
/// 0: a row the cursor does not yield never lowers a known total (D6, the module's docs), so no feed lowers a total for it.
/// `found` counts the items yielded past a total that was not known, which raise it. A total is known for the import, and
/// for the borders of every volume; the others are unknown.
#[derive(Debug)]
pub struct Page<T> {
    /// The items, in the list's order.
    pub items: Vec<T>,
    /// Always 0 (see above). Kept as the page's record of what its rows came to.
    pub skipped: u64,
    /// The items yielded, when the total was not known at the start.
    pub found: u64,
}

/// The kind of list a cursor reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// `files_to_import`: pending files, by volume and record.
    Import,
    /// `files_borders_due`: the borders due, by volume and record, and not failed by the thumbnails.
    Borders,
    /// `files_present_order`: present files that owe a placeholder.
    Placeholders,
    /// `hashes_owed`: present, not pending files that owe their duplicate hashes.
    Hashes,
}

/// A work list read a page at a time, in keyset order (the module's docs). A [`Cursor`] is a value of its own, so a
/// pass's feed owns it.
pub struct Cursor<T> {
    reads: Reads<T>,
    walk: Walk,
    /// The items fetched and not yet taken.
    ready: VecDeque<T>,
    /// The walk has no more pages.
    ended: bool,
}

/// What a cursor reads its pages with: its connection, the folder paths, the probes, S0, the total, and what a page examines.
struct Reads<T> {
    conn: Connection,
    folders: FolderCache,
    shape: Shape,
    /// The probe of one file's row by id (`?1`; a placeholders probe takes the version as `?1` and the id as `?2`).
    probe: String,
    /// The probe of one `hashes_owed` row's sort key by file id (`?1`).
    key_probe: String,
    /// S0: the change number at the start. A row past it is skipped.
    s0: i64,
    /// Whether the total was known at the start.
    known: bool,
    /// The total at the start, when known (else 0).
    total: u64,
    /// The rows a page examines (at most [`PAGE_ROWS`]).
    page: usize,
    /// Every row examined so far.
    examined: u64,
    /// Makes an item from the file's item and its poster time (a placeholder's; 0 for the others).
    make: fn(WorkItem, i64) -> T,
    /// The folder a hashes sort's files are made in (created on the first spill).
    scratch: PathBuf,
    /// The items yielded so far, and the volumes an index walk has finished.
    yielded: u64,
    volumes_done: u64,
    /// The last folder whose volume a probe read, with that volume: the rows of a page are mostly of one folder, so one
    /// remembered folder saves most of the probes' volume lookups (one entry: no growth).
    last_volume: Option<(i64, u64)>,
}

/// How a cursor walks its list.
///
/// **Hook (2.5, not built).** While `bulk_walk_<kind>` is not `done`, the index walk would merge a second stream into its
/// pages: the flag-2 rows (`pending = 2`, `borders_due = 2`: stale since an Upgrade Pass A), read from the same index's
/// order and returned in key order. That needs the `bulk_walk_*` meta keys (step 2.1), which are not seeded yet; until
/// then the walk reads the flag-1 rows only, as it always did.
enum Walk {
    /// An index walk: the volumes in order, and the position in the current one.
    Index(IndexWalk),
    /// The hashes list: the owed set read by file id, then in key order. Boxed: it is much larger than an index walk.
    Owed(Box<OwedWalk>),
}

/// An index walk's position.
struct IndexWalk {
    /// The keyset over (record, file id), with the index's order.
    seek: KeySeek,
    /// The index's columns and table, as [`index_select`] gives them for the shape.
    select: &'static str,
    /// The index's condition, with the volume as `?1`.
    filter: &'static str,
    /// The volume ids, ascending: the order of the old `ORDER BY f.volume`.
    volumes: Vec<i64>,
    /// The position in `volumes`.
    at: usize,
    /// The key of the last row read in the current volume.
    last: Option<Vec<Value>>,
    /// The placeholders' marks, one per volume of `volumes` (empty for the other shapes): the change number a complete
    /// pass checked the volume through ([`Catalog::placeholders_checked`]). A volume with a mark is read by its changes
    /// since the mark ([`changes_page`]), not by its whole index: D-6.
    marks: Vec<Option<i64>>,
}

/// A hashes row's sort key: the volume, the record and the file id.
type OwedKey = (i64, i64, i64);

/// The hashes walk: the build (the owed set, read by file id) and then the key order.
struct OwedWalk {
    /// The last `hashes_owed` file id the build read.
    after: Option<i64>,
    /// The owed keys, while they fit one page.
    keys: Vec<OwedKey>,
    /// The external sort, once the owed set outgrew a page.
    sort: Option<ExtSort>,
    /// The key order, once the build has read every owed row.
    ready: Option<Ready>,
    /// The owed rows the build kept (owed now, in the volume set): the set's size once it is built.
    owed: u64,
}

/// The key order of the owed set: sorted in memory, or the external sort's merged stream.
enum Ready {
    /// The keys of a set that fit one page.
    Memory(std::vec::IntoIter<OwedKey>),
    /// The external sort's stream, in key order.
    Sorted(Sorted<Reduce>),
}

/// The merge's combine: none (a hashes row is one record).
type Reduce = fn(&[u8], &[u8]) -> Option<Vec<u8>>;

/// A file's row as its probe reads it, when it qualifies.
struct Found {
    item: WorkItem,
    /// The file's change number.
    seq: i64,
    /// The poster time (a video's placeholder), 0 otherwise.
    poster: i64,
}

impl<T> Cursor<T> {
    /// The total the cursor starts with: the items it yields, when known (see [`Cursor::total_known`]); else 0.
    pub fn total(&self) -> u64 {
        self.reads.total
    }

    /// Whether the total is known at the start. A known total is an upper bound on what the cursor yields and is never
    /// lowered by a skip (D6); a total that is not known is raised by the items yielded.
    pub fn total_known(&self) -> bool {
        self.reads.known
    }

    /// The most items the cursor can still yield, when its total is known (a feed's size hint).
    pub fn size_hint(&self) -> Option<usize> {
        self.reads.known.then(|| usize::try_from(self.reads.total).unwrap_or(usize::MAX))
    }

    /// The rows examined so far, read or skipped.
    pub fn examined(&self) -> u64 {
        self.reads.examined
    }

    /// The items yielded so far (of the rows examined, those that qualified).
    pub fn yielded(&self) -> u64 {
        self.reads.yielded
    }

    /// The volumes an index walk has finished so far (0 for the hashes' list).
    pub fn volumes_done(&self) -> u64 {
        self.reads.volumes_done
    }

    /// Builds the hashes' owed set now, to the end, and sorts it (D-2 of `docs/plans/IMPORT_TRACING_PLAN.md`): a pass
    /// calls it before its readers start, so the build is a step of its own (the `cursor.build` span, info, with its
    /// pages' `cursor.build_page` steps, then `cursor.sort`), and the owed set's size is then the cursor's known total
    /// (an upper bound on what it yields, as D6 asks: a row is yielded only if it still qualifies). `stopped` is asked
    /// before each page: `None` when it said stop (nothing is lost: the next start builds again). An index walk has
    /// nothing to build: its total as it stands. Without this call, the hashes' list builds itself in its first pages, as
    /// before.
    pub fn build(&mut self, stopped: &dyn Fn() -> bool) -> Result<Option<u64>> {
        let Walk::Owed(walk) = &mut self.walk else {
            return Ok(Some(self.reads.total));
        };
        if walk.ready.is_none() {
            let span = pg_span::pg_span!(
                tracing::Level::INFO,
                "cursor.build",
                shape = "hashes",
                page = self.reads.page,
                sort_buffer = DEFAULT_SORT_BUFFER,
                spilled = tracing::field::Empty
            );
            let entered = span.enter();
            let live = pg_span::live(&span);
            loop {
                if stopped() {
                    return Ok(None);
                }
                let before = self.reads.examined;
                if !build_page(walk, &mut self.reads, BUILD_PAGE_STEP)? {
                    break;
                }
                live.items(self.reads.examined.saturating_sub(before));
            }
            span.record("spilled", walk.sort.is_some());
            span.items(self.reads.examined);
            span.total(walk.owed);
            drop(entered);
            walk.ready = Some(walk.finish(SORT_STEP)?);
        }
        self.reads.known = true;
        self.reads.total = walk.owed;
        Ok(Some(walk.owed))
    }

    /// The files of `ids` that `pass`'s failure ledger holds, read on the cursor's own connection in one statement: a
    /// feed's probe of the page it has fetched (plan 4.2), in place of a read of the whole ledger at the start.
    pub fn failures_among(&self, pass: FilePass, ids: &[FileId]) -> Result<BTreeSet<FileId>> {
        crate::writers::failures_among(&self.reads.conn, pass, ids)
    }

    /// The rows a page examines: from 1 to [`PAGE_ROWS`] (the default). A test's page size; a pass keeps the default.
    pub fn with_page(mut self, rows: usize) -> Self {
        self.reads.page = rows.clamp(1, PAGE_ROWS);
        self
    }

    /// The next items, at most `want` of them, and what the pages fetched for them came to. `Ok(Some)` with no items is a
    /// page whose rows were all skipped: the walk is not over. `Ok(None)` is the end of the list.
    pub fn take(&mut self, want: usize) -> Result<Option<Page<T>>> {
        let mut out = Page { items: Vec::new(), skipped: 0, found: 0 };
        if self.ready.is_empty() {
            if self.ended {
                return Ok(None);
            }
            let Some(fetched) = self.fetch()? else {
                self.ended = true;
                return Ok(None);
            };
            out.skipped = fetched.skipped;
            out.found = fetched.found;
            self.ready.extend(fetched.items);
        }
        let n = want.max(1).min(self.ready.len());
        out.items.extend(self.ready.drain(..n));
        Ok(Some(out))
    }

    /// One page of the walk: its items, or `None` at the end.
    fn fetch(&mut self) -> Result<Option<Page<T>>> {
        let reads = &mut self.reads;
        match &mut self.walk {
            Walk::Index(walk) => index_page(walk, reads),
            Walk::Owed(walk) => owed_page(walk, reads),
        }
    }
}

impl<T> Reads<T> {
    /// A page of `items`, as the total's kind takes them: a known total is neither lowered nor raised by it (D6: no skip
    /// lowers it), and an unknown one is raised by the items yielded.
    fn page(&self, items: Vec<T>) -> Page<T> {
        if self.known {
            Page { items, skipped: 0, found: 0 }
        } else {
            let found = u64::try_from(items.len()).unwrap_or(u64::MAX);
            Page { items, skipped: 0, found }
        }
    }
}

/// The index walk's page: the next rows of the current volume's index, each probed, or the next volume's when this one
/// has no more. `None` once every volume is read.
fn index_page<T>(walk: &mut IndexWalk, reads: &mut Reads<T>) -> Result<Option<Page<T>>> {
    loop {
        let Some(&volume) = walk.volumes.get(walk.at) else {
            return Ok(None);
        };
        let tx = reads.conn.unchecked_transaction()?;
        // The page's statements, named while they run (the keyset read and its probes).
        let _statement = pg_span::in_statement("cursor.index_page");
        // A placeholders volume with a mark is read by its changes since the mark (D-6); every other volume by its index.
        let rows = match walk.marks.get(walk.at).copied().flatten() {
            Some(through) => changes_page(&tx, volume, through, walk.last.as_deref(), reads.page)?,
            None => walk.seek.next_page(
                &tx,
                walk.select,
                walk.filter,
                &[Value::Integer(volume)],
                walk.last.as_deref(),
                reads.page,
                |_: &rusqlite::Row<'_>| Ok::<(), rusqlite::Error>(()),
            )?,
        };
        if rows.is_empty() {
            tx.commit()?;
            walk.at += 1;
            walk.last = None;
            reads.volumes_done += 1;
            continue;
        }
        walk.last = rows.last().map(|(key, _)| key.clone());
        reads.examined += u64::try_from(rows.len()).unwrap_or(u64::MAX);
        let mut items = Vec::with_capacity(rows.len());
        for (key, ()) in &rows {
            // An index row without an integer file id cannot be probed: it is examined and not yielded.
            let Some(id) = key_int(key.get(1)) else {
                continue;
            };
            if let Some(found) =
                probe_row(&tx, &reads.probe, &mut reads.folders, &mut reads.last_volume, reads.shape, id)?
                    .filter(|found| found.seq <= reads.s0)
            {
                items.push((reads.make)(found.item, found.poster));
            }
        }
        tx.commit()?;
        reads.yielded += u64::try_from(items.len()).unwrap_or(u64::MAX);
        return Ok(Some(reads.page(items)));
    }
}

/// The hashes walk's page: while the build has rows to read, one page of `hashes_owed` (an empty page, the walk is not
/// over); then the key order, a page of it, each probed.
fn owed_page<T>(walk: &mut OwedWalk, reads: &mut Reads<T>) -> Result<Option<Page<T>>> {
    if walk.ready.is_none() {
        // Built here, in the list's first pages, when the pass did not build it first (`Cursor::build`): each page is a
        // nested step of the feed's page.
        if build_page(walk, reads, BUILD_PAGE_NESTED)? {
            return Ok(Some(reads.page(Vec::new())));
        }
        walk.ready = Some(walk.finish(SORT_NESTED)?);
    }
    let Some(ready) = walk.ready.as_mut() else {
        return Ok(None);
    };
    let keys = ready.next_keys(reads.page)?;
    if keys.is_empty() {
        return Ok(None);
    }
    reads.examined += u64::try_from(keys.len()).unwrap_or(u64::MAX);
    let tx = reads.conn.unchecked_transaction()?;
    let mut items = Vec::with_capacity(keys.len());
    for (_, _, id) in keys {
        if let Some(found) = probe_row(&tx, &reads.probe, &mut reads.folders, &mut reads.last_volume, reads.shape, id)?
            .filter(|found| found.seq <= reads.s0)
        {
            items.push((reads.make)(found.item, found.poster));
        }
    }
    tx.commit()?;
    reads.yielded += u64::try_from(items.len()).unwrap_or(u64::MAX);
    Ok(Some(reads.page(items)))
}

/// One page of the owed set's build, as a step of `class` (items: the owed rows it read): the next `hashes_owed` ids by
/// file id (the statement `cursor.owed_ids`), each probed for its sort key and pushed to the sort. Whether there was a page
/// (false: the build has read every owed row).
fn build_page<T>(walk: &mut OwedWalk, reads: &mut Reads<T>, class: pg_span::Class) -> Result<bool> {
    let mut step = pg_span::tally_timer(class);
    let tx = reads.conn.unchecked_transaction()?;
    let ids = {
        let _statement = pg_span::in_statement("cursor.owed_ids");
        owed_ids(&tx, walk.after, reads.page)?
    };
    let Some(&last) = ids.last() else {
        tx.commit()?;
        return Ok(false);
    };
    walk.after = Some(last);
    let examined = u64::try_from(ids.len()).unwrap_or(u64::MAX);
    reads.examined += examined;
    step.items(examined);
    for id in ids {
        if let Some(key) = owed_key(&tx, &reads.key_probe, id)? {
            walk.push(key, reads.page, &reads.scratch)?;
        }
    }
    tx.commit()?;
    Ok(true)
}

impl OwedWalk {
    /// Adds an owed row to the build. The keys stay in memory while they fit `page` rows; the one past it moves them all
    /// into an external sort, which takes the rest.
    fn push(&mut self, key: OwedKey, page: usize, scratch: &Path) -> Result<()> {
        self.owed += 1;
        if let Some(sort) = self.sort.as_mut() {
            return sort.push(&encode(key)).map_err(Error::bare);
        }
        self.keys.push(key);
        if self.keys.len() > page {
            let dir = SpillDir::create(&scratch.join(sort_folder_name())).map_err(Error::bare)?;
            tracing::debug!(owed = self.keys.len(), sort_buffer = DEFAULT_SORT_BUFFER, "cursor.spill");
            let mut sort = ExtSort::new(dir, DEFAULT_SORT_BUFFER, by_key);
            for key in self.keys.drain(..) {
                sort.push(&encode(key)).map_err(Error::bare)?;
            }
            self.sort = Some(sort);
        }
        Ok(())
    }

    /// The build is over: the key order of what it read, as a step of `class` (`cursor.sort`; items: the owed rows):
    /// the keys sorted in memory, or the external sort's runs merged.
    fn finish(&mut self, class: pg_span::Class) -> Result<Ready> {
        let mut step = pg_span::tally_timer(class);
        step.items(self.owed);
        match self.sort.take() {
            None => {
                self.keys.sort_unstable();
                Ok(Ready::Memory(std::mem::take(&mut self.keys).into_iter()))
            }
            Some(sort) => Ok(Ready::Sorted(sort.merge_reduce::<Reduce>(no_reduce).map_err(Error::bare)?)),
        }
    }
}

// The steps of the hashes' build: as steps of their own when the pass builds the set first (`Cursor::build`, on the
// pass's thread), and nested in the feed's page when the list builds itself in its first pages.
const BUILD_PAGE_STEP: pg_span::Class = pg_span::Class::step("cursor.build_page");
const BUILD_PAGE_NESTED: pg_span::Class = pg_span::Class::nested("cursor.build_page");
const SORT_STEP: pg_span::Class = pg_span::Class::step("cursor.sort");
const SORT_NESTED: pg_span::Class = pg_span::Class::nested("cursor.sort");

impl Ready {
    /// The next keys in order, at most `limit` of them (none at the end).
    fn next_keys(&mut self, limit: usize) -> Result<Vec<OwedKey>> {
        let mut keys = Vec::new();
        match self {
            Ready::Memory(iter) => keys.extend(iter.by_ref().take(limit)),
            Ready::Sorted(sorted) => {
                while keys.len() < limit {
                    match sorted.next() {
                        Some(Ok(record)) => keys.push(decode(&record)),
                        Some(Err(e)) => return Err(Error::bare(e)),
                        None => break,
                    }
                }
            }
        }
        Ok(keys)
    }
}

/// The file ids of the `hashes_owed` rows after `after`, at most `limit` of them, in id order.
fn owed_ids(conn: &Connection, after: Option<i64>, limit: usize) -> Result<Vec<i64>> {
    let last: Option<Vec<Value>> = after.map(|id| vec![Value::Integer(id)]);
    let rows = KeySeek::single("h.file_id", Dir::Asc).next_page(
        conn,
        "SELECT h.file_id FROM hashes_owed h",
        "1",
        &[],
        last.as_deref(),
        limit,
        |r| r.get::<_, i64>(0),
    )?;
    Ok(rows.into_iter().map(|(_, id)| id).collect())
}

/// The sort key of an owed file, when it is owed now (present, not pending, in the set).
fn owed_key(conn: &Connection, sql: &str, id: i64) -> Result<Option<OwedKey>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let mut rows = stmt.query([id])?;
    let Some(r) = rows.next()? else {
        return Ok(None);
    };
    Ok(Some((r.get(0)?, r.get(1)?, id)))
}

/// The row of file `id` as the shape's probe reads it, if it still qualifies. Its folder's volume is read once for a run
/// of rows of one folder (`last_volume`, the last folder's).
fn probe_row(
    conn: &Connection,
    sql: &str,
    folders: &mut FolderCache,
    last_volume: &mut Option<(i64, u64)>,
    shape: Shape,
    id: i64,
) -> Result<Option<Found>> {
    let params: Vec<Value> = if shape == Shape::Placeholders {
        vec![Value::Integer(PLACEHOLDER_VERSION), Value::Integer(id)]
    } else {
        vec![Value::Integer(id)]
    };
    pg_span::tick();
    let mut stmt = conn.prepare_cached(sql)?;
    let mut rows = stmt.query(params_from_iter(params.iter()))?;
    let Some(r) = rows.next()? else {
        return Ok(None);
    };
    let folder_id: i64 = r.get(1)?;
    let folder = folders.get_or_insert_with(FolderId::new(folder_id), || folder_bytes(conn, folder_id))?;
    let volume = match *last_volume {
        Some((folder, volume)) if folder == folder_id => volume,
        _ => {
            let volume = folder_volume(conn, folder_id)?;
            *last_volume = Some((folder_id, volume));
            volume
        }
    };
    let item = WorkItem {
        id: FileId::new(r.get(0)?),
        folder_volume: volume,
        folder,
        name: Box::from(r.get_ref(2)?.as_blob()?),
        size: r.get(3)?,
        mtime: r.get(4)?,
        turns: Turns::new(r.get(5)?),
        kind: kind_at(r, 6)?,
        content_gen: r.get(7)?,
    };
    let seq: i64 = r.get(8)?;
    let poster: Option<i64> = r.get(9)?;
    Ok(Some(Found { item, seq, poster: poster.unwrap_or(0) }))
}

/// A folder's place, as stored.
pub(crate) fn folder_bytes(conn: &Connection, folder: i64) -> Result<Vec<u8>> {
    let mut stmt = conn.prepare_cached(FOLDER_PATH)?;
    Ok(stmt.query_row([folder], |r| r.get(0))?)
}

/// A folder's volume (its serial): one seek of the folders' and the volumes' primary keys.
pub(crate) fn folder_volume(conn: &Connection, folder: i64) -> Result<u64> {
    let mut stmt =
        conn.prepare_cached("SELECT v.serial FROM folders fo JOIN volumes v ON v.id = fo.volume WHERE fo.id = ?1")?;
    Ok(stmt.query_row([folder], |r| r.get::<_, i64>(0))?.cast_unsigned())
}

/// The integer of a key column, if it is one.
fn key_int(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::Integer(i)) => Some(*i),
        _ => None,
    }
}

/// The index walk's columns: the record and the file id, which are its keys (in that order). The import's list names its
/// partial index: with no statistics the planner ties `files_to_import` with `files_present_order`, and would scan every
/// present file when the import has nothing to do (the plan guard the index walks' pages pass).
fn index_select(shape: Shape) -> &'static str {
    match shape {
        Shape::Import => "SELECT (f.file_ref & 0xFFFFFFFFFFFF), f.id FROM files f INDEXED BY files_to_import",
        Shape::Borders => "SELECT (f.file_ref & 0xFFFFFFFFFFFF), f.id FROM files f INDEXED BY files_borders_due",
        Shape::Placeholders | Shape::Hashes => "SELECT (f.file_ref & 0xFFFFFFFFFFFF), f.id FROM files f",
    }
}

/// The index walk's keyset: the record, then the file id, both ascending (the index's order).
fn index_seek() -> KeySeek {
    KeySeek::new(vec![
        Key { column: "(f.file_ref & 0xFFFFFFFFFFFF)", dir: Dir::Asc },
        Key { column: "f.id", dir: Dir::Asc },
    ])
}

/// The index walk's condition (with the volume as `?1`), written out as the partial index's, so the planner uses it.
fn index_filter(shape: Shape) -> &'static str {
    match shape {
        Shape::Import => "f.missing = 0 AND f.pending = 1 AND f.volume = ?1",
        Shape::Borders => "f.missing = 0 AND f.pending = 0 AND f.borders_due = 1 AND f.volume = ?1",
        Shape::Placeholders => "f.missing = 0 AND f.volume = ?1",
        Shape::Hashes => "1",
    }
}

/// The placeholders' changes page (D-6): the rows of `files_seq` past a volume's mark, in change-number order. The volume
/// and the presence are checked on each row (`+f.volume` keeps the planner on the change index), and the probe checks the
/// rest, as it does for an index page.
const CHANGES_SELECT: &str = "SELECT f.seq, f.id FROM files f INDEXED BY files_seq";

/// The changes page's condition: the volume (`?1`), past the mark (`?2`), present.
const CHANGES_FILTER: &str = "f.seq > ?2 AND +f.volume = ?1 AND f.missing = 0";

/// The change number of a stored mark (`placeholder_marks`' `version` and `through`), when it was made at the current
/// placeholder version and is not past `s0` (a mark past the change number now belongs to another history of the file,
/// and is not trusted).
fn mark_through(version: i64, through: i64, s0: i64) -> Option<i64> {
    (version == PLACEHOLDER_VERSION && through <= s0).then_some(through)
}

/// The keyset of a changes page: the change number, then the file id (`files_seq`'s order, the rowid last).
fn changes_seek() -> KeySeek {
    KeySeek::new(vec![Key { column: "f.seq", dir: Dir::Asc }, Key { column: "f.id", dir: Dir::Asc }])
}

/// One page of a placeholders volume's changes since its mark `through`: at most `limit` rows of the change index, after
/// `last`. Each row's key is (change number, file id), so the index walk reads the file id where it does for an index page.
fn changes_page(
    conn: &Connection,
    volume: i64,
    through: i64,
    last: Option<&[Value]>,
    limit: usize,
) -> Result<Vec<(Vec<Value>, ())>> {
    let _named = pg_span::in_statement("placeholders.changes_page");
    changes_seek().next_page(
        conn,
        CHANGES_SELECT,
        CHANGES_FILTER,
        &[Value::Integer(volume), Value::Integer(through)],
        last,
        limit,
        |_: &rusqlite::Row<'_>| Ok::<(), rusqlite::Error>(()),
    )
}

/// The placeholders' marks of `volumes` (their ids, ascending), read in the cursor's first transaction: each volume's
/// mark when one is stored at the current version and not past `s0`.
fn placeholder_marks(conn: &Connection, volumes: &[i64], s0: i64) -> Result<Vec<Option<i64>>> {
    let _named = pg_span::in_statement("placeholders.marks");
    let mut mark_of = conn.prepare_cached("SELECT version, through FROM placeholder_marks WHERE volume = ?1")?;
    let mut marks = Vec::with_capacity(volumes.len());
    for &volume in volumes {
        let stored: Option<(i64, i64)> = mark_of.query_row([volume], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        marks.push(stored.and_then(|(version, through)| mark_through(version, through, s0)));
    }
    Ok(marks)
}

/// What a placeholders pass checked, when it ran its list to the end: the cursor's start (S0) and the volumes it read.
/// Given back to [`Catalog::placeholders_checked`], it marks those volumes as checked through S0, so the next pass reads
/// their changes since (D-6) and not every present file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceholderMark {
    /// S0: the change number the cursor started at. A file changed after it is past the mark.
    through: i64,
    /// The ids of the volumes the cursor read.
    volumes: Vec<i64>,
    /// Whether the cursor read every volume by its changes (true) or walked at least one whole (false).
    changes_only: bool,
}

impl PlaceholderMark {
    /// Whether every volume the cursor read had a mark, so the pass read changes only (the log's `mode`).
    pub fn changes_only(&self) -> bool {
        self.changes_only
    }
}

impl Cursor<PlaceholderWork> {
    /// What this cursor would mark as checked once its pass has run the list to its end ([`PlaceholderMark`]).
    pub fn placeholder_mark(&self) -> PlaceholderMark {
        let (volumes, changes_only) = match &self.walk {
            Walk::Index(walk) if !walk.marks.is_empty() => {
                (walk.volumes.clone(), walk.marks.iter().all(Option::is_some))
            }
            Walk::Index(_) | Walk::Owed(_) => (Vec::new(), false),
        };
        PlaceholderMark { through: self.reads.s0, volumes, changes_only }
    }
}

/// The probe of a file's row (`?1` the id): the shape's predicate, and the row's columns (the work columns, the change
/// number, and a placeholder's poster time, else NULL).
fn probe_text(shape: Shape, volumes: &VolumeSet) -> String {
    let columns = work_columns!();
    match shape {
        Shape::Import => format!(
            concat!(
                "SELECT {columns}, f.seq, NULL FROM files f",
                work_link!(),
                "WHERE f.id = ?1 AND f.missing = 0 AND f.pending = 1"
            ),
            columns = columns
        ),
        Shape::Borders => format!(
            concat!(
                "SELECT {columns}, f.seq, NULL FROM files f",
                work_link!(),
                "WHERE f.id = ?1 AND f.missing = 0 AND f.pending = 0 AND f.borders_due = 1 AND {}"
            ),
            thumbs_not_failed!("f"),
            columns = columns
        ),
        Shape::Placeholders => format!(
            "SELECT {columns}, f.seq, CASE WHEN f.kind = {} THEN coalesce(a.poster_ms, 0) END {OWED} AND f.id = ?2",
            pg_model::kind_video!(),
            OWED = OWED_PLACEHOLDERS,
        ),
        Shape::Hashes => format!(
            concat!(
                "SELECT {columns}, f.seq, NULL FROM hashes_owed h JOIN files f ON f.id = h.file_id",
                work_link!(),
                "JOIN analysis a ON a.file_id = f.id
               WHERE h.file_id = ?1 AND f.missing = 0 AND f.pending = 0{}"
            ),
            volumes.and_in("f.volume"),
            columns = columns
        ),
    }
}

/// The hashes build's probe (`?1` the file id): the sort key of an owed row, the volume and the record.
fn key_probe_text(volumes: &VolumeSet) -> String {
    format!(
        "SELECT coalesce(f.volume, 0), (f.file_ref & 0xFFFFFFFFFFFF) FROM hashes_owed h JOIN files f ON f.id = h.file_id
           JOIN analysis a ON a.file_id = f.id
           WHERE h.file_id = ?1 AND f.missing = 0 AND f.pending = 0{}",
        volumes.and_in("f.volume")
    )
}

/// The sort key's bytes: the volume, the record and the file id, each as its order-preserving big-endian word.
fn encode(key: OwedKey) -> [u8; KEY_BYTES] {
    let mut out = [0u8; KEY_BYTES];
    out[0..8].copy_from_slice(&ordered(key.0).to_be_bytes());
    out[8..16].copy_from_slice(&ordered(key.1).to_be_bytes());
    out[16..24].copy_from_slice(&ordered(key.2).to_be_bytes());
    out
}

/// The key of [`encode`]'s bytes.
fn decode(record: &[u8]) -> OwedKey {
    let word = |at: usize| -> i64 {
        record
            .get(at..at + 8)
            .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
            .map_or(0, |bytes| unordered(u64::from_be_bytes(bytes)))
    };
    (word(0), word(8), word(16))
}

/// An integer as an unsigned word whose order is the integer's.
fn ordered(v: i64) -> u64 {
    v.cast_unsigned() ^ (1 << 63)
}

/// The inverse of [`ordered`].
fn unordered(u: u64) -> i64 {
    (u ^ (1 << 63)).cast_signed()
}

/// The sort's order: the key's bytes, which compare as the keys do.
fn by_key(a: &[u8], b: &[u8]) -> Ordering {
    a.get(..KEY_BYTES).cmp(&b.get(..KEY_BYTES))
}

/// The merge's combine: none, as a hashes row is one record.
fn no_reduce(_: &[u8], _: &[u8]) -> Option<Vec<u8>> {
    None
}

/// A name for a sort's folder under the scratch folder: unique to this process and moment.
fn sort_folder_name() -> String {
    let nanos = pg_platform::clock::unix_now_nanos();
    format!("hashes-sort-{}-{nanos}", std::process::id())
}

impl Catalog {
    /// The import's list, in the order the import reads it: the files pending in `volumes` (`files_to_import`). When every
    /// volume is listed, the total is `counts.pending` at the start, read with S0 in one transaction (a file that changed
    /// after S0 is skipped and does not lower it: D6); a set of some volumes has no count of its own, so its total is unknown.
    ///
    /// Gated (D32): `Error::UpgradePending` while the import's Upgrade step has not landed (`upgrade`), and
    /// `Error::IndexesSetAside` while a first import's walk has its index set aside (`deferred`).
    pub fn import_cursor(&self, volumes: &VolumeSet) -> Result<Cursor<WorkItem>> {
        self.gate(crate::upgrade::Need::Import)?;
        crate::deferred_ddl::gate(&self.conn, crate::deferred_ddl::IMPORT_NEEDS)?;
        self.open_cursor(Shape::Import, volumes, PathBuf::new(), |item, _| item)
    }

    /// The borders' list: the borders due in `volumes` (`files_borders_due`), not failed by the thumbnails. The total is
    /// `counts.borders_due` when every volume is listed; otherwise unknown. Gated (D32) on the import's and the borders' steps.
    pub fn borders_cursor(&self, volumes: &VolumeSet) -> Result<Cursor<WorkItem>> {
        self.gate(crate::upgrade::Need::Borders)?;
        self.open_cursor(Shape::Borders, volumes, PathBuf::new(), |item, _| item)
    }

    /// The placeholders' list: the present files in `volumes` that owe a placeholder (the anti-join on `placeholders`,
    /// `OWED_PLACEHOLDERS`), in (volume, place) order. The total is unknown: the items found raise it. Gated:
    /// `Error::IndexesSetAside` while a first import's walk has the indexes it reads set aside (`deferred`).
    pub fn placeholders_cursor(&self, volumes: &VolumeSet) -> Result<Cursor<PlaceholderWork>> {
        crate::deferred_ddl::gate(&self.conn, crate::deferred_ddl::WALKS_NEED)?;
        self.open_cursor(Shape::Placeholders, volumes, PathBuf::new(), |item, poster_ms| PlaceholderWork {
            item,
            poster_ms,
        })
    }

    /// A placeholders pass ran its list to the end with nothing left owed by it (no file it could not read, none changed
    /// under it): its volumes are checked through the cursor's start (`mark`), and the next pass reads only the files
    /// changed since on each of them (D-6), instead of every present file. Every way a file comes to owe a placeholder
    /// stamps its change number: it is analyzed, changed, turned, back from missing, or relisted by a Retry of the Thumbs
    /// ledger (`failures_relisted!`); a new placeholder version is a new mark. A file left out because the app is writing
    /// it is the one owed file no stamp may follow (a write that is discarded leaves the file as it was), so no mark is
    /// stored while any write is recorded: the next pass walks those volumes again. Returns whether the marks were stored.
    pub fn placeholders_checked(&self, mark: &PlaceholderMark) -> Result<bool> {
        if mark.volumes.is_empty() {
            return Ok(false);
        }
        let tx = crate::transaction::write_transaction(&self.conn)?;
        let writing: bool = {
            let _named = pg_span::in_statement("placeholders.checked.writes");
            tx.query_row("SELECT EXISTS(SELECT 1 FROM file_writes WHERE temp IS NOT NULL)", [], |r| r.get(0))?
        };
        if writing {
            tx.commit()?;
            return Ok(false);
        }
        {
            let _named = pg_span::in_statement("placeholders.checked.store");
            // A volume removed since the cursor read it has no row to mark: the join leaves it out.
            let mut store = tx.prepare_cached(
                "INSERT INTO placeholder_marks(volume, version, through) SELECT id, ?2, ?3 FROM volumes WHERE id = ?1
                 ON CONFLICT(volume) DO UPDATE SET version = excluded.version, through = excluded.through",
            )?;
            for &volume in &mark.volumes {
                store.execute(rusqlite::params![volume, PLACEHOLDER_VERSION, mark.through])?;
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// The hashes' list: the owed hashes of present, not pending files in `volumes`, in (volume, place) order. The owed
    /// set is sorted in `scratch` (a folder that exists) only when it does not fit one page. The total is unknown until
    /// the set is built ([`Cursor::build`]), and the owed set's size after.
    ///
    /// Gated (D32) on the import's step.
    pub fn hashes_cursor(&self, volumes: &VolumeSet, scratch: &Path) -> Result<Cursor<WorkItem>> {
        self.gate(crate::upgrade::Need::Hashes)?;
        self.open_cursor(Shape::Hashes, volumes, scratch.to_path_buf(), |item, _| item)
    }

    /// A cursor of `shape` over `volumes`, on a connection of its own. S0 and the counts are read in one transaction, and
    /// the volumes are listed in it: a cursor is made of one snapshot.
    fn open_cursor<T>(
        &self,
        shape: Shape,
        volumes: &VolumeSet,
        scratch: PathBuf,
        make: fn(WorkItem, i64) -> T,
    ) -> Result<Cursor<T>> {
        let Some(file) = self.file() else {
            return Err(Error::bare(std::io::Error::other(
                "a work cursor reads the catalog's own file, and this catalog is in memory",
            )));
        };
        let conn = read_only(file, self.rules(), CACHE_KIB)?;
        let tx = conn.unchecked_transaction()?;
        let s0: i64 = tx.query_row("SELECT value FROM meta WHERE key = 'seq'", [], |r| r.get(0))?;
        let totals = counts::read(&tx)?;
        let volume_ids: Vec<i64> = if shape == Shape::Hashes {
            Vec::new()
        } else {
            let mut stmt =
                tx.prepare(&format!("SELECT id FROM volumes WHERE 1{} ORDER BY id", volumes.and_in("id")))?;
            stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?
        };
        // The placeholders' marks are read with S0, in the same snapshot (D-6).
        let marks = if shape == Shape::Placeholders { placeholder_marks(&tx, &volume_ids, s0)? } else { Vec::new() };
        tx.commit()?;
        let volumes_listed = volume_ids.len();
        // The counts are of every volume: a total is known only when the list is of every volume too.
        let (known, total) = match shape {
            Shape::Import if *volumes == VolumeSet::All => (true, totals.pending),
            Shape::Borders if *volumes == VolumeSet::All => (true, totals.borders_due),
            _ => (false, 0),
        };
        let walk = match shape {
            Shape::Hashes => {
                Walk::Owed(Box::new(OwedWalk { after: None, keys: Vec::new(), sort: None, ready: None, owed: 0 }))
            }
            _ => Walk::Index(IndexWalk {
                seek: index_seek(),
                select: index_select(shape),
                filter: index_filter(shape),
                volumes: volume_ids,
                at: 0,
                last: None,
                marks,
            }),
        };
        let reads = Reads {
            conn,
            folders: FolderCache::default(),
            shape,
            probe: probe_text(shape, volumes),
            key_probe: key_probe_text(volumes),
            s0,
            known,
            total,
            page: PAGE_ROWS,
            examined: 0,
            make,
            scratch,
            yielded: 0,
            volumes_done: 0,
            last_volume: None,
        };
        tracing::debug!(shape = ?shape, s0, known, total, volumes = volumes_listed, "cursor.open");
        Ok(Cursor { reads, walk, ready: VecDeque::new(), ended: false })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::plan::{Plan, assert_bounded, assert_streaming, steps_of, with_billion_stats};
    use crate::fixture::{File, insert, raw, state};
    use crate::test_support::{store_taken, versions};
    use pg_model::ids::FolderId;
    use pg_model::num::count_u64;
    use pg_model::rules::PathRules;

    /// A catalog in a file of its own (a cursor reads a file), with six files on volumes 1, 3 and 7 whose records are out of
    /// id order. Files 1, 3 and 4 are analysed (so their hashes, borders and placeholders are owed), and 2, 5 and 6 are
    /// pending: the import lists 2, 6 and 5 in that order, as `three_volumes` in `work.rs` does. Returns the folder the
    /// hashes' sort may use.
    fn catalog() -> (Catalog, PathBuf) {
        let dir = pg_testkit::run_folder("scratch_cursors", "cursors").unwrap();
        let mut c = Catalog::prepare(&dir.join("catalog.db"), versions(), PathRules::Posix).unwrap();
        state::add_scan(&c, 1, &crate::browse::fixtures::spelled(PathRules::Posix, "D:")).unwrap();
        state::add_folder(&c, 1, &crate::browse::fixtures::spelled(PathRules::Posix, r"D:\x")).unwrap();
        let file = |id: i64, file_ref: i64, name: &'static str| File {
            file_ref,
            ..File::new(FileId::new(id), FolderId::new(1), name, 10, 100)
        };
        insert(
            &c,
            &[
                file(1, 2, "a.jpg"),
                file(2, 1, "b.jpg"),
                file(3, 9, "c.jpg"),
                file(4, 5, "d.jpg"),
                file(5, 7, "e.jpg"),
                file(6, 3, "f.jpg"),
            ],
        )
        .unwrap();
        for (id, volume) in [(1, 1), (2, 1), (3, 3), (4, 3), (5, 7), (6, 7)] {
            raw::set_volume(&c, FileId::new(id), Some(volume));
        }
        for id in [1, 3, 4] {
            let items = c.pending_import(&VolumeSet::All).unwrap().items;
            let item = items.iter().find(|i| i.id == FileId::new(id)).unwrap().clone();
            store_taken(&mut c, &item, None);
        }
        (c, dir)
    }

    /// The ids a cursor yields, drained `want` at a time.
    fn drain<T>(mut cursor: Cursor<T>, want: usize, id: impl Fn(&T) -> i64) -> Vec<i64> {
        let mut out = Vec::new();
        while let Some(page) = cursor.take(want).unwrap() {
            out.extend(page.items.iter().map(&id));
        }
        out
    }

    /// The import list's drain equals the old query at every page size.
    #[test]
    fn the_import_drains_equal_the_old_query_at_every_page_size() {
        let (c, _dir) = catalog();
        let want: Vec<i64> = c.pending_import(&VolumeSet::All).unwrap().items.iter().map(|i| i.id.get()).collect();
        assert!(!want.is_empty());
        for page in [1, 2, 7, 1024] {
            let cursor = c.import_cursor(&VolumeSet::All).unwrap().with_page(page);
            assert_eq!(drain(cursor, page, |i| i.id.get()), want, "page {page}");
        }
    }

    /// The borders, placeholders and hashes drains equal their old queries at every page size, for every volume set.
    #[test]
    fn the_other_drains_equal_the_old_queries_at_every_page_size() {
        let (c, dir) = catalog();
        for set in [VolumeSet::All, VolumeSet::only(&[3]), VolumeSet::only(&[1, 7])] {
            let borders: Vec<i64> = c.pending_borders(&set).unwrap().items.iter().map(|i| i.id.get()).collect();
            let hashes: Vec<i64> = c.pending_hashes(&set).unwrap().items.iter().map(|i| i.id.get()).collect();
            let owed: Vec<i64> = c.pending_placeholders(&set).unwrap().items.iter().map(|p| p.item.id.get()).collect();
            for page in [1, 2, 7, 1024] {
                let b = c.borders_cursor(&set).unwrap().with_page(page);
                assert_eq!(drain(b, page, |i| i.id.get()), borders, "borders {set:?} page {page}");
                // The hashes sort goes to disk at page 1 (the owed set is three rows) and stays in memory at 1024.
                let h = c.hashes_cursor(&set, &dir).unwrap().with_page(page);
                assert_eq!(drain(h, page, |i| i.id.get()), hashes, "hashes {set:?} page {page}");
                let p = c.placeholders_cursor(&set).unwrap().with_page(page);
                assert_eq!(drain(p, page, |i| i.item.id.get()), owed, "placeholders {set:?} page {page}");
            }
        }
    }

    /// A walk of a page size examines at most a page per fetch, and the drain's total examined is the rows it read.
    #[test]
    fn a_fetch_examines_at_most_one_page() {
        let (c, _dir) = catalog();
        let mut cursor = c.import_cursor(&VolumeSet::All).unwrap().with_page(1);
        let mut fetches: u64 = 0;
        while cursor.take(1).unwrap().is_some() {
            fetches += 1;
            assert!(cursor.examined() <= fetches, "{} examined in {fetches} fetches", cursor.examined());
        }
        assert_eq!(cursor.examined(), 3, "the import's three rows, one examined a fetch");
    }

    /// Stopping at every fetch and starting again over what is left drains each id once, and the rows examined stay
    /// within the rows read plus one page per stop (plan 4.1). The processing of a yielded file clears its owed state, as
    /// the pass's writes do.
    #[test]
    fn a_stop_at_every_fetch_drains_the_rest_each_id_once() {
        for page in [1usize, 2] {
            // Each page size drains a catalog of its own: the drain marks the files it yields as done.
            let (c, _dir) = catalog();
            let want: Vec<i64> = c.pending_import(&VolumeSet::All).unwrap().items.iter().map(|i| i.id.get()).collect();
            let mut done: Vec<i64> = Vec::new();
            let mut stops = 0u64;
            let mut examined = 0u64;
            loop {
                let mut cursor = c.import_cursor(&VolumeSet::All).unwrap().with_page(page);
                let Some(batch) = cursor.take(page).unwrap() else { break };
                for item in &batch.items {
                    done.push(item.id.get());
                    c.conn.execute("UPDATE files SET pending = 0 WHERE id = ?1", [item.id.get()]).unwrap();
                }
                stops += 1;
                examined += cursor.examined();
                if batch.items.is_empty() && batch.skipped == 0 {
                    break;
                }
            }
            assert_eq!(done.len(), want.len(), "page {page}");
            let mut sorted = done.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted.len(), done.len(), "each id once, page {page}");
            assert!(examined <= count_u64(want.len()) + stops * count_u64(page), "page {page}: {examined} examined");
        }
    }

    /// A snapshot row re-stamped after S0 is examined, not yielded, and does not move the known total (D6): the total is
    /// the snapshot's count, and a skip cannot tell this row from a newcomer, so neither lowers it.
    #[test]
    fn a_row_changed_after_s0_is_skipped_and_leaves_the_known_total() {
        let (c, _dir) = catalog();
        let mut cursor = c.import_cursor(&VolumeSet::All).unwrap().with_page(1024);
        let total = cursor.total();
        assert!(cursor.total_known());
        assert_eq!(total, 3, "the counts' pending files at S0");
        // Changed after S0: `files_source_changed` stamps its change number past S0, so the walk must not yield it.
        c.conn.execute("UPDATE files SET size = size + 1 WHERE id = 6", []).unwrap();
        let mut yielded = Vec::new();
        while let Some(page) = cursor.take(1024).unwrap() {
            yielded.extend(page.items.iter().map(|i| i.id.get()));
            assert_eq!((page.skipped, page.found), (0, 0), "a known total is neither lowered nor raised");
        }
        assert_eq!(yielded, vec![2, 5], "file 6 is past S0");
        assert_eq!(cursor.examined(), total, "all three were examined: file 6 skipped");
        assert_eq!(cursor.total(), total, "the total stays the snapshot's");
    }

    /// A row that became due after S0 is listed when the walk reaches it, skipped (its change number is past S0), and does
    /// not lower the total: it was not in the snapshot, so the total does not count it.
    #[test]
    fn a_row_that_becomes_due_after_s0_is_skipped_and_leaves_the_known_total() {
        let (c, _dir) = catalog();
        // File 4 was analysed, so it is not pending at S0 (the cursor's snapshot, taken here); it becomes due after it, and
        // `files_pending_stamp` stamps it past S0.
        let mut cursor = c.import_cursor(&VolumeSet::All).unwrap().with_page(1024);
        let total = cursor.total();
        assert_eq!(total, 3, "the snapshot is files 2, 5 and 6: file 4 is not pending at S0");
        c.conn.execute("UPDATE files SET pending = 1 WHERE id = 4", []).unwrap();
        let mut yielded = Vec::new();
        while let Some(page) = cursor.take(1024).unwrap() {
            yielded.extend(page.items.iter().map(|i| i.id.get()));
            assert_eq!((page.skipped, page.found), (0, 0), "a known total is neither lowered nor raised");
        }
        yielded.sort_unstable();
        assert_eq!(yielded, vec![2, 5, 6], "file 4 is past S0 and is skipped");
        assert_eq!(cursor.examined(), 4, "the walk reads file 4 too");
        assert_eq!(cursor.total(), total);
    }

    /// A file whose `file_ref` is NULL (a displaced row keeps no record) is listed in its order, the NULL first on its
    /// volume, and the pages after a NULL cursor continue the list: the drain equals the oracle's at every page size.
    #[test]
    fn a_null_file_ref_is_listed_first_on_its_volume_and_the_pages_continue() {
        let (c, _dir) = catalog();
        c.conn.execute("UPDATE files SET file_ref = NULL WHERE id = 2", []).unwrap();
        let want: Vec<i64> = c.pending_import(&VolumeSet::All).unwrap().items.iter().map(|i| i.id.get()).collect();
        assert_eq!(want.first(), Some(&2), "the NULL record sorts first: {want:?}");
        for page in [1, 2, 7, 1024] {
            let cursor = c.import_cursor(&VolumeSet::All).unwrap().with_page(page);
            assert_eq!(drain(cursor, page, |i| i.id.get()), want, "page {page}");
        }
    }

    /// A mutation during a pass yields each id at most once: a processed file made due again, and a due file changed, are
    /// not yielded twice.
    #[test]
    fn a_mutation_during_the_pass_yields_each_id_at_most_once() {
        let (c, _dir) = catalog();
        let mut cursor = c.import_cursor(&VolumeSet::All).unwrap().with_page(1);
        let mut seen: Vec<i64> = Vec::new();
        let mut step = 0;
        while let Some(page) = cursor.take(1).unwrap() {
            for item in &page.items {
                seen.push(item.id.get());
                c.conn.execute("UPDATE files SET pending = 0 WHERE id = ?1", [item.id.get()]).unwrap();
            }
            step += 1;
            if step == 1 {
                // A processed file is made due again, and a due file changes: both get a change number past S0.
                c.conn.execute("UPDATE files SET pending = 1 WHERE id = ?1", [seen[0]]).unwrap();
                c.conn.execute("UPDATE files SET size = size + 1 WHERE id = 6", []).unwrap();
            }
        }
        let mut unique = seen.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), seen.len(), "{seen:?}");
    }

    /// The hashes list's sorted stream is in (volume, record, file id) order, whatever the page size.
    #[test]
    fn the_owed_keys_round_trip_and_order_as_the_bytes_do() {
        for key in [(-3i64, 9i64, 4i64), (1, 2, 3), (1, -2, 3), (i64::MIN, 0, 0), (i64::MAX, i64::MIN, 7)] {
            assert_eq!(decode(&encode(key)), key);
        }
        assert_eq!(by_key(&encode((-1, 0, 0)), &encode((1, 0, 0))), Ordering::Less);
        assert_eq!(by_key(&encode((1, 2, 3)), &encode((1, 2, 3))), Ordering::Equal);
    }

    /// The plan of a page statement is a search of its index, with no scan, no temp b-tree and no materialized or automatic
    /// structure (the guard the index walks' pages must pass, `assert_streaming` and `assert_bounded`).
    fn assert_index_seek(plan: &Plan, index: &str, shape: Shape) {
        // A range is EXPLAIN's `>` in the search's parenthesis (`(volume=? AND ...>...)`): an equality alone is no seek.
        let ranged = plan
            .steps
            .iter()
            .any(|s| s.detail.starts_with("SEARCH ") && s.detail.contains(index) && s.detail.contains('>'));
        assert!(ranged, "{shape:?}: no range search of {index}: {:?}", steps_of(plan));
        assert_bounded(plan, &[]);
        assert_streaming(plan);
    }

    /// Each index walk's page is a search of its index, with no scan and no sort: the keyset page at a non-NULL cursor.
    /// It is checked with the planner's own statistics and then with those of a 1B-row library (the toolkit leaves the
    /// statistics loaded on this connection, so the billion-row ones come last). The hashes list's page is a seek on
    /// `hashes_owed`'s primary key.
    #[test]
    fn the_page_statements_are_index_seeks_with_no_sort() {
        let (c, _dir) = catalog();
        let pages = [
            (Shape::Import, "files_to_import"),
            (Shape::Borders, "files_borders_due"),
            (Shape::Placeholders, "files_present_order"),
        ];
        let last = [Value::Integer(7), Value::Integer(3)];
        let statement = |shape: Shape| {
            let base = [Value::Integer(3)];
            index_seek().page_statement(index_select(shape), index_filter(shape), &base, Some(&last[..]), PAGE_ROWS).0
        };
        for (shape, index) in pages {
            let plan = Plan::of(&c.conn, &statement(shape)).unwrap();
            assert_index_seek(&plan, index, shape);
        }
        for (shape, index) in pages {
            let stats = [("files", None, "1000000000"), ("files", Some(index), "1000000000 1000000 1")];
            let plan = with_billion_stats(&c.conn, &stats, |conn| Plan::of(conn, &statement(shape))).unwrap();
            assert_index_seek(&plan, index, shape);
        }
        // The hashes list's page (`owed_ids`): a seek on the file id, the primary key.
        let owed = KeySeek::single("h.file_id", Dir::Asc).page_statement(
            "SELECT h.file_id FROM hashes_owed h",
            "1",
            &[],
            Some(&[Value::Integer(7)][..]),
            PAGE_ROWS,
        );
        let plan = Plan::of(&c.conn, &owed.0).unwrap();
        let seek = plan.steps.iter().any(|s| {
            s.detail.starts_with("SEARCH ") && s.detail.contains("INTEGER PRIMARY KEY") && s.detail.contains('>')
        });
        assert!(seek, "the owed page is not a primary-key seek: {:?}", steps_of(&plan));
        assert_bounded(&plan, &[]);
        assert_streaming(&plan);
    }

    /// D-6: once a placeholders pass has marked its volumes checked, the next cursor reads only the files changed since on
    /// them (`files_seq`), not every present file: an unchanged owed file is not examined, and a changed one is yielded.
    #[test]
    fn a_marked_volume_reads_only_its_changes() {
        let (c, _dir) = catalog();
        let first = c.placeholders_cursor(&VolumeSet::All).unwrap();
        let mark = first.placeholder_mark();
        assert!(!mark.changes_only(), "no volume has a mark yet: the first pass walks them");
        // The walk reads in (volume, place) order, not by id.
        let mut owed = drain(first, 1024, |p| p.item.id.get());
        owed.sort_unstable();
        assert_eq!(owed, vec![1, 3, 4], "the analysed files owe their placeholders");
        assert!(c.placeholders_checked(&mark).unwrap(), "no write is recorded: the marks are stored");
        // The marks are rows of their own: the catalog's `meta` keys stay the schema's, so it reopens without a drift.
        let stray: i64 =
            c.conn.query_row("SELECT count(*) FROM meta WHERE key LIKE 'placeholders%'", [], |r| r.get(0)).unwrap();
        assert_eq!(stray, 0);

        // Nothing changed since the mark: the cursor reads the changes only, and there are none.
        let mut quiet = c.placeholders_cursor(&VolumeSet::All).unwrap();
        assert!(quiet.placeholder_mark().changes_only());
        while quiet.take(1024).unwrap().is_some() {}
        assert_eq!(quiet.examined(), 0, "no present file is walked when nothing changed");

        // File 3's analysis changes (its poster time; `analysis_changed` stamps the file and it stays analysed): its change
        // number passes the mark, and it alone is read and yielded. A turn would not do: it makes the file pending, and a
        // pending file owes its import first, not a placeholder.
        c.conn.execute("UPDATE analysis SET poster_ms = coalesce(poster_ms, 0) + 1 WHERE file_id = 3", []).unwrap();
        let mut changed = c.placeholders_cursor(&VolumeSet::All).unwrap();
        let mut yielded = Vec::new();
        while let Some(page) = changed.take(1024).unwrap() {
            yielded.extend(page.items.iter().map(|p| p.item.id.get()));
        }
        assert_eq!(yielded, vec![3]);
        assert_eq!(changed.examined(), 1, "only the changed file is examined");
    }

    /// A mark is trusted only at the current placeholder version and not past the change number now: a new version, or a
    /// catalog whose history is behind the mark (a restore), walks the volume again.
    #[test]
    fn a_mark_of_another_version_or_past_s0_is_not_trusted() {
        assert_eq!(mark_through(PLACEHOLDER_VERSION, 5, 9), Some(5));
        assert_eq!(mark_through(PLACEHOLDER_VERSION, 9, 9), Some(9));
        assert_eq!(mark_through(PLACEHOLDER_VERSION, 10, 9), None, "past S0");
        assert_eq!(mark_through(PLACEHOLDER_VERSION + 1, 5, 9), None, "another version");
    }

    /// The changes page is a range search of `files_seq` with no scan, no sort and no temp structure, with the planner's
    /// statistics and with those of a 1B-row library.
    #[test]
    fn the_changes_page_is_a_seek_of_the_change_index() {
        let (c, _dir) = catalog();
        let last = [Value::Integer(7), Value::Integer(3)];
        let base = [Value::Integer(3), Value::Integer(5)];
        let statement =
            changes_seek().page_statement(CHANGES_SELECT, CHANGES_FILTER, &base, Some(&last[..]), PAGE_ROWS).0;
        let plan = Plan::of(&c.conn, &statement).unwrap();
        assert_index_seek(&plan, "files_seq", Shape::Placeholders);
        let stats = [("files", None, "1000000000"), ("files", Some("files_seq"), "1000000000 1")];
        let plan = with_billion_stats(&c.conn, &stats, |conn| Plan::of(conn, &statement)).unwrap();
        assert_index_seek(&plan, "files_seq", Shape::Placeholders);
    }

    /// A page's probe of the failure ledger is the pass's rows among the page's files: the whole ledger (`recorded_failures`)
    /// restricted to the ids, for any ids, and a thumbnails' row is not a borders row (plan 4.2). No ids is no read.
    #[test]
    fn the_page_probe_is_the_borders_rows_among_its_ids() {
        let (c, _dir) = catalog();
        c.conn
            .execute_batch(
                "INSERT INTO file_failures(file_id, pass, mtime, size, rotation, error, retry, first_seen)
                     SELECT id, 'borders', mtime, size, turns, 'x', 0, 0 FROM files WHERE id IN (2, 5);
                 INSERT INTO file_failures(file_id, pass, mtime, size, rotation, error, retry, first_seen)
                     SELECT id, 'thumbs', mtime, size, turns, 'x', 0, 0 FROM files WHERE id = 3;",
            )
            .unwrap();
        let cursor = c.borders_cursor(&VolumeSet::All).unwrap();
        let whole = c.recorded_failures(FilePass::Borders).unwrap();
        assert_eq!(whole, BTreeSet::from([FileId::new(2), FileId::new(5)]));
        let every: Vec<FileId> = (1..=6).map(FileId::new).collect();
        assert_eq!(cursor.failures_among(FilePass::Borders, &every).unwrap(), whole);
        let some = [FileId::new(1), FileId::new(2), FileId::new(3)];
        assert_eq!(cursor.failures_among(FilePass::Borders, &some).unwrap(), BTreeSet::from([FileId::new(2)]));
        assert_eq!(cursor.failures_among(FilePass::Thumbs, &some).unwrap(), BTreeSet::from([FileId::new(3)]));
        assert!(cursor.failures_among(FilePass::Borders, &[]).unwrap().is_empty());
    }
}
