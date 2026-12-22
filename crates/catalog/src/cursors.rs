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
//! a pass's feed. S0, the run number (`meta.run`) and the known total (the root sets, `root_sets`) are read in the cursor's
//! first transaction, with the volumes its roots are on. Each page is one short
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

use pg_model::bytes::ByteUnits;
use pg_model::ids::{FileId, FolderId, RootId};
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
use crate::error::{Error, Result};
use crate::keyset::{Dir, Key, KeySeek};
use crate::types::{FOLDER_PATH, PlaceholderWork, RootSet, WorkItem, kind_at};

/// The placeholder work's condition, over the file's link `link` (a `JOIN links` clause: `work_link!()` for the whole
/// catalog, a lane's link for a root set, `RootSet::lane_link`): the present, non-pending files whose analysis is good and
/// whose placeholder is not at their identity and the current version (`?1`). A file the app is writing is left out until
/// the write is done, and a file the Thumbs pass failed at its identity is left out until it changes or Retry clears its
/// row. The placeholder cursor reads it, and so do the work lists' queries (`work`).
pub(crate) fn owed_placeholders_over(link: &str) -> String {
    format!(
        concat!(
            "FROM files f{link}JOIN analysis a ON a.file_id = f.id AND a.error IS NULL
             LEFT JOIN placeholders p ON p.file_id = f.id AND p.size = f.size AND p.mtime = f.mtime
                 AND p.rotation = f.turns AND p.version = ?1
             WHERE ",
            present_ready!(f),
            " AND p.file_id IS NULL
               AND NOT EXISTS (SELECT 1 FROM file_writes w WHERE w.file_id = f.id AND w.temp IS NOT NULL)
               AND ",
            thumbs_not_failed!("f")
        ),
        link = link,
    )
}

/// The whole catalog's link for the placeholder work's count (`Catalog::owed_placeholders`): the work link of every file.
pub(crate) const WHOLE_LINK: &str = work_link!();

/// The most rows a page examines: the bound of a fetch, whatever the list. A feed asks for at most this many.
pub const PAGE_ROWS: usize = 4096;

/// The page cache of a cursor's connection, in bytes: its reads are one page of index rows and one probe a row.
const CACHE: u64 = 4 * u64::MIB;

/// The width of a hashes row's sort key: a volume, a record and a file id, eight bytes each, big-endian.
const KEY_BYTES: usize = 24;

/// One page of a cursor: the items it yields, and what its examined rows came to for the feed's total. `skipped` is always
/// 0: a row the cursor does not yield never lowers a known total (D6, the module's docs), so no feed lowers a total for it.
/// `found` counts the items yielded past a total that was not known, which raise it. The import's and the borders' totals are
/// known, for any set of roots (the root sets' counts, D17); the hashes' is known once its owed set is built, and the
/// placeholders' is not.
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
    /// The run the cursor starts in (`meta.run`): a file marked unreadable in this run is skipped, and a mark of an earlier
    /// run is not (D11). Bound as `?2` in the probes that test a mark.
    run: i64,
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
    /// Per volume of `volumes` (empty for the other shapes): whether the set's roots cover every root on the volume. Only
    /// a covered volume's mark may be stored: a set that lists part of a volume checks only that part (D-6, D18).
    covered: Vec<bool>,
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
            // `record` returns the span itself, so its items are set on the same chain.
            span.record("spilled", walk.sort.is_some()).items(self.reads.examined);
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
                probe_row(&tx, &reads.probe, &mut reads.folders, &mut reads.last_volume, reads.shape, reads.run, id)?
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
        if let Some(found) =
            probe_row(&tx, &reads.probe, &mut reads.folders, &mut reads.last_volume, reads.shape, reads.run, id)?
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
        if let Some(key) = owed_key(&tx, &reads.key_probe, id, reads.run)? {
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

/// The sort key of an owed file, when it is owed now (present, not pending, in the set, not marked in `run`).
fn owed_key(conn: &Connection, sql: &str, id: i64, run: i64) -> Result<Option<OwedKey>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let mut rows = stmt.query(rusqlite::params![id, run])?;
    let Some(r) = rows.next()? else {
        return Ok(None);
    };
    Ok(Some((r.get(0)?, r.get(1)?, id)))
}

/// The row of file `id` as the shape's probe reads it, if it still qualifies. Its folder's volume is read once for a run
/// of rows of one folder (`last_volume`, the last folder's). The probe's parameters are the file id and the run (`?1`,
/// `?2`), or for a placeholders probe the version and the id.
fn probe_row(
    conn: &Connection,
    sql: &str,
    folders: &mut FolderCache,
    last_volume: &mut Option<(i64, u64)>,
    shape: Shape,
    run: i64,
    id: i64,
) -> Result<Option<Found>> {
    let params: Vec<Value> = if shape == Shape::Placeholders {
        vec![Value::Integer(PLACEHOLDER_VERSION), Value::Integer(id)]
    } else {
        vec![Value::Integer(id), Value::Integer(run)]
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
/// mark when one is stored at the current version and not past `s0`, and none for a volume the set does not cover
/// (`covered`, parallel to `volumes`).
fn placeholder_marks(conn: &Connection, volumes: &[i64], covered: &[bool], s0: i64) -> Result<Vec<Option<i64>>> {
    let _named = pg_span::in_statement("placeholders.marks");
    let mut mark_of = conn.prepare_cached("SELECT version, through FROM placeholder_marks WHERE volume = ?1")?;
    let mut marks = Vec::with_capacity(volumes.len());
    for (&volume, &covered) in volumes.iter().zip(covered) {
        if !covered {
            marks.push(None);
            continue;
        }
        let stored: Option<(i64, i64)> = mark_of.query_row([volume], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        marks.push(stored.and_then(|(version, through)| mark_through(version, through, s0)));
    }
    Ok(marks)
}

/// The known total of an import or borders list over `roots` at `run` (D12, D17): the root-set rows whose set meets the
/// roots, summed (each file is in exactly one row, so it counts once), less the files the list skips in this run through
/// their marks. A mark of an earlier run is not skipped, so it is not subtracted (D11). `None` for the shapes whose total
/// is not kept (the hashes', built later, and the placeholders', unknown), and while the Upgrade still counts the files
/// (`root_sets::counted_below`): the rows are a part of the library then, and a part is never shown as the whole. Read in the
/// cursor's first transaction.
fn root_set_total(conn: &Connection, roots: &RootSet, shape: Shape, run: i64) -> Result<Option<u64>> {
    let _named = pg_span::in_statement("cursor.root_set_total");
    let Some(sql) = root_set_sql(roots, shape) else {
        return Ok(None);
    };
    if crate::root_sets::counted_below(conn)? != crate::counts::IDLE {
        return Ok(None);
    }
    let total: i64 = conn.query_row(&sql, [run], |r| r.get(0))?;
    Ok(Some(u64::try_from(total).unwrap_or(0)))
}

/// The statement of [`root_set_total`] (`?1` the run), for the shapes whose total the root sets keep.
fn root_set_sql(roots: &RootSet, shape: Shape) -> Option<String> {
    match shape {
        Shape::Import => Some(format!(
            "SELECT coalesce(sum(pending - CASE WHEN marks_run = ?1 THEN marks ELSE 0 END), 0)
             FROM root_sets WHERE {}",
            roots.meets("roots")
        )),
        Shape::Borders => Some(format!(
            "SELECT coalesce(sum(borders_due - CASE WHEN borders_marks_run = ?1 THEN borders_marks ELSE 0 END), 0)
             FROM root_sets WHERE {}",
            roots.meets("roots")
        )),
        Shape::Placeholders | Shape::Hashes => None,
    }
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
        // Only the volumes the set covers fully are checked by the list (a volume it lists in part is not): their marks.
        let (volumes, changes_only) = match &self.walk {
            Walk::Index(walk) => {
                let mut volumes = Vec::new();
                let mut every_marked = true;
                for (volume, (&covered, mark)) in walk.volumes.iter().zip(walk.covered.iter().zip(walk.marks.iter())) {
                    if covered {
                        volumes.push(*volume);
                        every_marked &= mark.is_some();
                    }
                }
                let changes_only = !volumes.is_empty() && every_marked;
                (volumes, changes_only)
            }
            Walk::Owed(_) => (Vec::new(), false),
        };
        PlaceholderMark { through: self.reads.s0, volumes, changes_only }
    }
}

/// The probe of a file's row (`?1` the id, `?2` the run): the shape's predicate over the set's lane link (which is also the
/// membership test, `RootSet::lane_link`), and the row's columns (the work columns, the change number, and a placeholder's
/// poster time, else NULL). A file marked unreadable in the run (its own mark: import, borders, hashes) is not listed.
fn probe_text(shape: Shape, roots: &RootSet) -> String {
    let columns = work_columns!();
    let lane = roots.lane_link("f");
    match shape {
        Shape::Import => format!(
            concat!(
                "SELECT {columns}, f.seq, NULL FROM files f{lane}",
                "WHERE f.id = ?1 AND f.missing = 0 AND f.pending = 1 AND f.unreadable_run IS NOT ?2"
            ),
            columns = columns,
            lane = lane,
        ),
        Shape::Borders => format!(
            concat!(
                "SELECT {columns}, f.seq, NULL FROM files f{lane}",
                "WHERE f.id = ?1 AND f.missing = 0 AND f.pending = 0 AND f.borders_due = 1
                   AND f.borders_unreadable_run IS NOT ?2 AND {thumbs}"
            ),
            columns = columns,
            lane = lane,
            thumbs = thumbs_not_failed!("f"),
        ),
        Shape::Placeholders => format!(
            "SELECT {columns}, f.seq, CASE WHEN f.kind = {} THEN coalesce(a.poster_ms, 0) END {} AND f.id = ?2",
            pg_model::kind_video!(),
            owed_placeholders_over(&lane),
        ),
        Shape::Hashes => format!(
            concat!(
                "SELECT {columns}, f.seq, NULL FROM hashes_owed h JOIN files f ON f.id = h.file_id{lane}",
                "JOIN analysis a ON a.file_id = f.id
               WHERE h.file_id = ?1 AND f.missing = 0 AND f.pending = 0 AND f.hashes_unreadable_run IS NOT ?2"
            ),
            columns = columns,
            lane = lane,
        ),
    }
}

/// The hashes build's probe (`?1` the file id, `?2` the run): the sort key of an owed row, the volume and the record, over
/// the set's lane link and not marked in the run (as `probe_text`'s hashes probe).
fn key_probe_text(roots: &RootSet) -> String {
    format!(
        "SELECT coalesce(f.volume, 0), (f.file_ref & 0xFFFFFFFFFFFF) FROM hashes_owed h JOIN files f ON f.id = h.file_id{}
           JOIN analysis a ON a.file_id = f.id
           WHERE h.file_id = ?1 AND f.missing = 0 AND f.pending = 0 AND f.hashes_unreadable_run IS NOT ?2",
        roots.lane_link("f")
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
    /// The import's list, in the order the import reads it: the files pending in the lanes' `roots` (`files_to_import`, the
    /// file's present link in a root or below it: D17). The total is the root sets' pending count of the roots, less the
    /// files marked unreadable in this run, read with S0 in one transaction (a file that changed after S0 is skipped and
    /// does not lower it: D6). It is known for any set of roots, an empty set's being 0.
    ///
    /// Gated (D32): `Error::UpgradePending` while the import's Upgrade step has not landed (`upgrade`), and
    /// `Error::IndexesSetAside` while a first import's walk has its index set aside (`deferred`).
    pub fn import_cursor(&self, roots: &[RootId]) -> Result<Cursor<WorkItem>> {
        self.gate(crate::upgrade::Need::Import)?;
        crate::deferred_ddl::gate(&self.conn, crate::deferred_ddl::IMPORT_NEEDS)?;
        self.open_cursor(Shape::Import, &RootSet::new(roots), PathBuf::new(), |item, _| item)
    }

    /// The borders' list: the borders due in the roots (`files_borders_due`), not failed by the thumbnails, not marked
    /// unreadable by the borders pass in this run. The total is the root sets' borders count less the borders marks of
    /// this run, known for any set of roots (as the import's). Gated (D32) on the import's and the borders' steps.
    pub fn borders_cursor(&self, roots: &[RootId]) -> Result<Cursor<WorkItem>> {
        self.gate(crate::upgrade::Need::Borders)?;
        self.open_cursor(Shape::Borders, &RootSet::new(roots), PathBuf::new(), |item, _| item)
    }

    /// The placeholders' list: the present files in the roots that owe a placeholder (the anti-join on `placeholders`,
    /// `owed_placeholders_over`), in (volume, place) order. The total is unknown: the items found raise it. Gated:
    /// `Error::IndexesSetAside` while a first import's walk has the indexes it reads set aside (`deferred`).
    pub fn placeholders_cursor(&self, roots: &[RootId]) -> Result<Cursor<PlaceholderWork>> {
        crate::deferred_ddl::gate(&self.conn, crate::deferred_ddl::WALKS_NEED)?;
        self.open_cursor(Shape::Placeholders, &RootSet::new(roots), PathBuf::new(), |item, poster_ms| PlaceholderWork {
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
            let mut stored = 0;
            for &volume in &mark.volumes {
                // A row per volume that is still there: a volume removed since its read has none, by design, and is not an
                // error. The rows stored are counted, so the gap is visible.
                stored += store.execute(rusqlite::params![volume, PLACEHOLDER_VERSION, mark.through])?;
            }
            tracing::debug!(volumes = mark.volumes.len(), stored, "placeholders.checked.stored");
        }
        tx.commit()?;
        Ok(true)
    }

    /// The volumes `roots` are on, by serial, ascending: the volumes a pass's progress is carried on (D13). A root the
    /// catalog does not hold names no volume. The roots are read with their locations (`roots`), not the lists.
    pub fn root_volumes(&self, roots: &[RootId]) -> Result<Vec<u64>> {
        let mut volumes: Vec<u64> =
            self.roots()?.iter().filter(|root| roots.contains(&root.id)).map(|root| root.location.volume()).collect();
        volumes.sort_unstable();
        volumes.dedup();
        Ok(volumes)
    }

    /// The hashes' list: the owed hashes of present, not pending files in the roots, in (volume, place) order. The owed
    /// set is sorted in `scratch` (a folder that exists) only when it does not fit one page. The total is unknown until
    /// the set is built ([`Cursor::build`]), and the owed set's size after.
    ///
    /// Gated (D32) on the import's step.
    pub fn hashes_cursor(&self, roots: &[RootId], scratch: &Path) -> Result<Cursor<WorkItem>> {
        self.gate(crate::upgrade::Need::Hashes)?;
        self.open_cursor(Shape::Hashes, &RootSet::new(roots), scratch.to_path_buf(), |item, _| item)
    }

    /// A cursor of `shape` over the lanes' `roots`, on a connection of its own. S0, the run and the root sets' total are
    /// read in one transaction, with the volumes the roots are on: a cursor is made of one snapshot.
    fn open_cursor<T>(
        &self,
        shape: Shape,
        roots: &RootSet,
        scratch: PathBuf,
        make: fn(WorkItem, i64) -> T,
    ) -> Result<Cursor<T>> {
        let Some(file) = self.file() else {
            return Err(Error::bare(std::io::Error::other(
                "a work cursor reads the catalog's own file, and this catalog is in memory",
            )));
        };
        let conn = read_only(file, self.rules(), CACHE, self.temp_folder())?;
        let tx = conn.unchecked_transaction()?;
        let s0: i64 = tx.query_row("SELECT value FROM meta WHERE key = 'seq'", [], |r| r.get(0))?;
        let run: i64 = tx.query_row("SELECT value FROM meta WHERE key = 'run'", [], |r| r.get(0))?;
        let total = root_set_total(&tx, roots, shape, run)?;
        let volume_ids: Vec<i64> = if shape == Shape::Hashes {
            Vec::new()
        } else {
            let mut stmt = tx.prepare(&roots.volumes_sql())?;
            stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?
        };
        // A placeholders mark is kept for a volume the set covers fully only (D-6): a partial list checks part of it.
        let (covered, marks) = if shape == Shape::Placeholders {
            let uncovered: BTreeSet<i64> = {
                let mut stmt = tx.prepare(&roots.uncovered_volumes_sql())?;
                stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<BTreeSet<i64>>>()?
            };
            let covered: Vec<bool> = volume_ids.iter().map(|volume| !uncovered.contains(volume)).collect();
            let marks = placeholder_marks(&tx, &volume_ids, &covered, s0)?;
            (covered, marks)
        } else {
            (Vec::new(), Vec::new())
        };
        tx.commit()?;
        let volumes_listed = volume_ids.len();
        let (known, total) = match total {
            Some(total) => (true, total),
            None => (false, 0),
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
                covered,
            }),
        };
        let reads = Reads {
            conn,
            folders: FolderCache::default(),
            shape,
            probe: probe_text(shape, roots),
            key_probe: key_probe_text(roots),
            s0,
            run,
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

    /// A catalog in a file of its own (a cursor reads a file), on the Windows rules, so each drive is a volume of its own.
    /// Three drives' folders are roots: `D:\x` (folder 1), `E:\y` (folder 2) and `G:\z` (folder 3). Six files, with records
    /// out of id order: files 1 and 2 are on D, 3 and 4 on E, 5 and 6 on G (each file's volume is its folder's). Files 1,
    /// 3 and 4 are analysed (so their hashes, borders and placeholders are owed), and 2, 5 and 6 are pending: the import
    /// lists 2, 6 and 5 in that order. Returns the folder the hashes' sort may use.
    fn catalog() -> (Catalog, PathBuf) {
        let rules = PathRules::Windows;
        let dir = pg_testkit::run_folder("scratch_cursors", "cursors").unwrap();
        let mut c = Catalog::prepare(&dir.join("catalog.db"), versions(), rules).unwrap();
        state::add_scan(&c, 1, &crate::browse::fixtures::spelled(rules, "D:")).unwrap();
        for (id, path) in [(1, r"D:\x"), (2, r"E:\y"), (3, r"G:\z")] {
            state::add_folder(&c, id, &crate::browse::fixtures::spelled(rules, path)).unwrap();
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
        let all = every_root(&c);
        for id in [1, 3, 4] {
            let items = c.pending_import(&all).unwrap().items;
            let item = items.iter().find(|i| i.id == FileId::new(id)).unwrap().clone();
            store_taken(&mut c, &item, None);
        }
        (c, dir)
    }

    /// Every root of the catalog: the set the work lists take for the whole library.
    fn every_root(c: &Catalog) -> Vec<RootId> {
        c.roots().unwrap().iter().map(|r| r.id).collect()
    }

    /// The root at `text` (a Windows path, as the fixture spells it).
    fn root_of(c: &Catalog, text: &str) -> RootId {
        c.root_id(&crate::fixture::location(PathRules::Windows, text).unwrap()).unwrap().unwrap()
    }

    /// Every `root_sets` row as text (its key and its counts), in key order: what a recount must reproduce exactly.
    fn root_set_rows(c: &Catalog) -> Vec<String> {
        c.conn
            .prepare(
                "SELECT roots || ' ' || present || ' ' || pending || ' ' || borders_due || ' ' || marks || ' ' || marks_run
                        || ' ' || borders_marks || ' ' || borders_marks_run FROM root_sets ORDER BY roots",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// The root sets the drains are checked on: every root, the E root alone, and the D and G roots.
    fn lane_sets(c: &Catalog) -> Vec<Vec<RootId>> {
        vec![every_root(c), vec![root_of(c, r"E:\y")], vec![root_of(c, r"D:\x"), root_of(c, r"G:\z")]]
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
        let want: Vec<i64> = c.pending_import(&every_root(&c)).unwrap().items.iter().map(|i| i.id.get()).collect();
        assert!(!want.is_empty());
        for page in [1, 2, 7, 1024] {
            let cursor = c.import_cursor(&every_root(&c)).unwrap().with_page(page);
            assert_eq!(drain(cursor, page, |i| i.id.get()), want, "page {page}");
        }
    }

    /// The known total of the import and of the borders is the list's yield, at every page size and for every root set:
    /// the total counts the list (D12, D17), so a drain that skips nothing yields exactly it.
    #[test]
    fn the_known_totals_are_the_list_yield_at_every_page_size() {
        let (c, _dir) = catalog();
        for set in lane_sets(&c) {
            for page in [1, 2, 7, 1024] {
                let import = c.import_cursor(&set).unwrap().with_page(page);
                assert!(import.total_known(), "{set:?}");
                let total = import.total();
                let yielded = drain(import, page, |i| i.id.get());
                assert_eq!(count_u64(yielded.len()), total, "import {set:?} page {page}");

                let borders = c.borders_cursor(&set).unwrap().with_page(page);
                assert!(borders.total_known(), "{set:?}");
                let total = borders.total();
                let yielded = drain(borders, page, |i| i.id.get());
                assert_eq!(count_u64(yielded.len()), total, "borders {set:?} page {page}");
            }
        }
    }

    /// The placeholders' and the hashes' totals are not kept: unknown at the start (the hashes' is known once built).
    #[test]
    fn the_placeholder_and_hashes_totals_are_unknown_at_the_start() {
        let (c, dir) = catalog();
        let all = every_root(&c);
        assert!(!c.placeholders_cursor(&all).unwrap().total_known());
        assert!(!c.hashes_cursor(&all, &dir).unwrap().total_known());
    }

    /// An empty root set lists nothing, and its import and borders totals are known and 0.
    #[test]
    fn an_empty_root_set_lists_nothing_and_its_totals_are_0() {
        let (c, _dir) = catalog();
        let import = c.import_cursor(&[]).unwrap();
        assert!(import.total_known());
        assert_eq!(import.total(), 0);
        assert!(drain(import, 1024, |i| i.id.get()).is_empty());
        let borders = c.borders_cursor(&[]).unwrap();
        assert!(borders.total_known());
        assert_eq!(borders.total(), 0);
        assert!(drain(borders, 1024, |i| i.id.get()).is_empty());
    }

    /// A file whose only links are outside every root is in neither the list nor the total, though it is pending.
    #[test]
    fn a_file_outside_the_roots_is_in_neither_the_list_nor_the_total() {
        let (c, _dir) = catalog();
        state::add_folder(&c, 4, &crate::browse::fixtures::spelled(PathRules::Windows, r"F:\z")).unwrap();
        let file = File { file_ref: 4, ..File::new(FileId::new(7), FolderId::new(4), "g.jpg", 10, 100) };
        insert(&c, &[file]).unwrap();
        raw::set_volume(&c, FileId::new(7), Some(i64::from(b'F')));
        let all = every_root(&c);
        let listed: Vec<i64> = c.pending_import(&all).unwrap().items.iter().map(|i| i.id.get()).collect();
        assert_eq!(listed, vec![2, 6, 5], "file 7 is pending and outside the roots");
        let cursor = c.import_cursor(&all).unwrap();
        assert_eq!(cursor.total(), 3, "the total of the roots' pending files");
        assert_eq!(drain(cursor, 1024, |i| i.id.get()), vec![2, 6, 5]);
    }

    /// A file with present links in two roots of one drive (`D:\x` and `D:\y`) is listed once and counted once in the
    /// set of both roots, and in each root's own set it is counted in that root's lane (D16, D17).
    #[test]
    fn a_file_in_two_roots_is_listed_and_counted_once() {
        let (c, _dir) = catalog();
        state::add_folder(&c, 5, &crate::browse::fixtures::spelled(PathRules::Windows, r"D:\y")).unwrap();
        assert!(c.add_root(&crate::fixture::location(PathRules::Windows, r"D:\y").unwrap()).unwrap());
        let file = File { file_ref: 8, ..File::new(FileId::new(8), FolderId::new(1), "h.jpg", 10, 100) };
        insert(&c, &[file]).unwrap();
        raw::set_volume(&c, FileId::new(8), Some(i64::from(b'D')));
        c.conn
            .execute_batch(
                "INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 SELECT file_id, 5, (SELECT mid FROM folders WHERE id = 5), name, ext, size, mtime, 0, changed
                 FROM links WHERE file_id = 8",
            )
            .unwrap();
        let all = every_root(&c);
        let cursor = c.import_cursor(&all).unwrap().with_page(1024);
        assert_eq!(cursor.total(), 4, "files 2, 5, 6 and 8, once each");
        let yielded = drain(cursor, 1024, |i| i.id.get());
        assert_eq!(yielded.iter().filter(|&&id| id == 8).count(), 1, "{yielded:?}");
        // Each root's lane counts the file once too: file 2 and file 8 are on D:\x, file 8 alone on D:\y.
        for (text, want) in [(r"D:\x", 2), (r"D:\y", 1)] {
            let cursor = c.import_cursor(&[root_of(&c, text)]).unwrap().with_page(1024);
            assert_eq!(cursor.total(), want, "{text}");
            let yielded = drain(cursor, 1024, |i| i.id.get());
            assert_eq!(count_u64(yielded.len()), want, "{text}: {yielded:?}");
            assert!(yielded.contains(&8), "{text}: {yielded:?}");
        }
    }

    /// A folder moved from one root into another root of the same drive (`D:\x\m` into `D:\y`) takes its files with it: they are
    /// listed and counted under the new root, and not under the old one. The move changes only `folders.parent_id`, which no
    /// trigger watches, so the root sets must be remapped by the move itself. Each root's total must equal its list.
    #[test]
    fn a_folder_moved_into_another_root_moves_its_files_into_that_root() {
        let (c, _dir) = catalog();
        state::add_folder(&c, 5, &crate::browse::fixtures::spelled(PathRules::Windows, r"D:\y")).unwrap();
        assert!(c.add_root(&crate::fixture::location(PathRules::Windows, r"D:\y").unwrap()).unwrap());
        state::add_folder(&c, 6, &crate::browse::fixtures::spelled(PathRules::Windows, r"D:\x\m")).unwrap();
        let file = File { file_ref: 11, ..File::new(FileId::new(9), FolderId::new(6), "m.jpg", 10, 100) };
        insert(&c, &[file]).unwrap();
        raw::set_volume(&c, FileId::new(9), Some(i64::from(b'D')));
        let x = root_of(&c, r"D:\x");
        let y = root_of(&c, r"D:\y");
        // The root's total, then its list drained: the two must agree.
        let check = |c: &Catalog, root: RootId| {
            let cursor = c.import_cursor(&[root]).unwrap().with_page(1024);
            let total = cursor.total();
            (total, drain(cursor, 1024, |i| i.id.get()))
        };
        let (_, before) = check(&c, x);
        assert!(before.contains(&9), "before the move, D:\\x lists file 9: {before:?}");

        let moved = crate::tree::move_folder(
            &c.conn,
            PathRules::Windows,
            6,
            &crate::fixture::location(PathRules::Windows, r"D:\y\m").unwrap(),
        )
        .unwrap();
        assert_eq!(moved.0, 6, "the moved folder keeps its row");

        let (x_total, x_list) = check(&c, x);
        assert!(!x_list.contains(&9), "after the move, D:\\x no longer lists file 9: {x_list:?}");
        assert_eq!(x_total, count_u64(x_list.len()), "D:\\x's total is its list");
        let (y_total, y_list) = check(&c, y);
        assert!(y_list.contains(&9), "after the move, D:\\y lists file 9: {y_list:?}");
        assert_eq!(y_total, count_u64(y_list.len()), "D:\\y's total is its list");
        // Every row, not just the totals: the sets equal a recount of the same catalog.
        let delta = root_set_rows(&c);
        crate::root_sets::backfill(&c.conn).unwrap();
        assert_eq!(delta, root_set_rows(&c), "the root sets after the move equal a recount");
    }

    /// A folder moved onto a folder row that already exists at its new place (a merge: the scan saw the new place first) takes
    /// its files with it, and the totals stay exact (`root_sets::across_a_move`).
    #[test]
    fn a_folder_moved_onto_an_existing_row_merges_and_its_files_move_with_it() {
        let (c, _dir) = catalog();
        state::add_folder(&c, 5, &crate::browse::fixtures::spelled(PathRules::Windows, r"D:\y")).unwrap();
        assert!(c.add_root(&crate::fixture::location(PathRules::Windows, r"D:\y").unwrap()).unwrap());
        state::add_folder(&c, 6, &crate::browse::fixtures::spelled(PathRules::Windows, r"D:\x\m")).unwrap();
        state::add_folder(&c, 7, &crate::browse::fixtures::spelled(PathRules::Windows, r"D:\y\m")).unwrap();
        let file = File { file_ref: 11, ..File::new(FileId::new(9), FolderId::new(6), "m.jpg", 10, 100) };
        insert(&c, &[file]).unwrap();
        raw::set_volume(&c, FileId::new(9), Some(i64::from(b'D')));
        let x = root_of(&c, r"D:\x");
        let y = root_of(&c, r"D:\y");
        let check = |c: &Catalog, root: RootId| {
            let cursor = c.import_cursor(&[root]).unwrap().with_page(1024);
            let total = cursor.total();
            (total, drain(cursor, 1024, |i| i.id.get()))
        };

        let moved = crate::tree::move_folder(
            &c.conn,
            PathRules::Windows,
            6,
            &crate::fixture::location(PathRules::Windows, r"D:\y\m").unwrap(),
        )
        .unwrap();
        assert_eq!(moved.0, 6, "the moved folder keeps its row");

        let (x_total, x_list) = check(&c, x);
        assert!(!x_list.contains(&9), "D:\\x no longer lists file 9: {x_list:?}");
        assert_eq!(x_total, count_u64(x_list.len()), "D:\\x's total is its list");
        let (y_total, y_list) = check(&c, y);
        assert!(y_list.contains(&9), "D:\\y lists file 9 after the merge: {y_list:?}");
        assert_eq!(y_total, count_u64(y_list.len()), "D:\\y's total is its list");
        let delta = root_set_rows(&c);
        crate::root_sets::backfill(&c.conn).unwrap();
        assert_eq!(delta, root_set_rows(&c), "the root sets after the merge equal a recount");
    }

    /// The file id the lane totals' count has reached.
    fn counted_below(c: &Catalog) -> i64 {
        crate::root_sets::counted_below(&c.conn).unwrap()
    }

    /// Runs the Upgrade's batches of `batch` files until nothing is due: the lane totals' count, when it is the one owed.
    fn count_to_the_end(c: &Catalog, batch: i64) {
        while c.upgrade_step_sized("test", batch).unwrap() != crate::Progress::Done {}
    }

    /// The count the migration owes makes the recount's rows however its batches split the files, marks included (a mark of
    /// one run and of another in different batches), and leaves every file counted.
    #[test]
    fn the_count_in_batches_makes_the_recounts_rows_however_the_batches_fall() {
        let (c, _dir) = catalog();
        c.conn
            .execute_batch(
                "UPDATE files SET unreadable_run = 2 WHERE id IN (1, 6);
                 UPDATE files SET unreadable_run = 1 WHERE id = 3;",
            )
            .unwrap();
        crate::root_sets::backfill(&c.conn).unwrap();
        let recount = root_set_rows(&c);
        for files in [1, 2, 4, 100] {
            crate::root_sets::owe(&c.conn);
            count_to_the_end(&c, files);
            assert_eq!(root_set_rows(&c), recount, "a count in batches of {files} files is the recount");
            assert_eq!(counted_below(&c), crate::counts::IDLE, "every file is counted, the ones to come too");
        }
    }

    /// A count stopped between two batches (a kill) is still owed at the next start, which opens the catalog without it: the
    /// totals are unknown, never a part of the library, the lists yield every file, and the count goes on where it stopped.
    #[test]
    fn a_count_stopped_between_batches_goes_on_after_the_next_start_with_its_totals_unknown_meanwhile() {
        let (c, _dir) = catalog();
        let path = PathBuf::from(c.conn.path().unwrap());
        let all = every_root(&c);
        let (import, borders) = (c.import_cursor(&all).unwrap().total(), c.borders_cursor(&all).unwrap().total());
        assert!(import > 0 && borders > 0);
        crate::root_sets::backfill(&c.conn).unwrap();
        let recount = root_set_rows(&c);
        crate::root_sets::owe(&c.conn);
        assert_eq!(
            c.upgrade_step_sized("test", 2).unwrap(),
            crate::Progress::Batch { step: crate::step::Step::RootSets, rows: 2 }
        );
        drop(c);

        let c = Catalog::prepare(&path, versions(), PathRules::Windows).unwrap();
        assert_eq!(counted_below(&c), 3, "the start counted nothing: files 1 and 2 are in, as before it");
        for (what, cursor, yields) in
            [("import", c.import_cursor(&all).unwrap(), import), ("borders", c.borders_cursor(&all).unwrap(), borders)]
        {
            assert!(!cursor.total_known(), "{what}: a part is not a total");
            assert_eq!(count_u64(drain(cursor, 1024, |i| i.id.get()).len()), yields, "{what}: the list is whole");
        }
        // The lease of the run that was killed is this run's to take, as it is the same holder.
        count_to_the_end(&c, 2);
        assert_eq!(root_set_rows(&c), recount, "the resumed count is the recount");
        let cursor = c.import_cursor(&all).unwrap();
        assert!(cursor.total_known() && cursor.total() == import, "the total is known once the count is done");
    }

    /// The `root_sets` rows as a reader at `run` takes them: a marks count of another run is no count (D11), and a row that
    /// counts nothing is no row. The triggers keep a zero count at the run it was made in, and a recount gives it run 0; no
    /// reader tells the two apart.
    fn root_sets_at(c: &Catalog, run: i64) -> Vec<String> {
        c.conn
            .prepare(
                "SELECT roots || ' ' || present || ' ' || pending || ' ' || borders_due || ' ' || m || ' ' || bm FROM (
                     SELECT roots, present, pending, borders_due, CASE WHEN marks_run = ?1 THEN marks ELSE 0 END AS m,
                         CASE WHEN borders_marks_run = ?1 THEN borders_marks ELSE 0 END AS bm
                     FROM root_sets)
                 WHERE present <> 0 OR pending <> 0 OR borders_due <> 0 OR m <> 0 OR bm <> 0 ORDER BY roots",
            )
            .unwrap()
            .query_map([run], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// The rows [`root_sets_at`] should read, counted a file at a time from the library: each file the count has reached, its set
    /// from its present links, and its state from its own row. Written apart from the count's statement and the triggers, so
    /// the three are checked against one another.
    fn counted_by_hand(c: &Catalog, run: i64) -> Vec<String> {
        c.conn
            .prepare(
                "SELECT k || ' ' || count(*) || ' ' || sum(p) || ' ' || sum(b) || ' ' || sum(p AND u IS ?1) || ' '
                        || sum(b AND bu IS ?1)
                 FROM (SELECT (SELECT group_concat(r.id, ',' ORDER BY r.id) FROM roots r WHERE EXISTS (
                                  SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                                  WHERE l.file_id = f.id AND l.missing = 0 AND fr.root = r.id)) AS k,
                              f.pending = 1 AS p, f.unreadable_run AS u, f.borders_unreadable_run AS bu,
                              f.pending = 0 AND f.borders_due = 1 AND NOT EXISTS (
                                  SELECT 1 FROM file_failures x WHERE x.file_id = f.id AND x.pass = 'thumbs'
                                      AND x.retry = 0 AND x.size = f.size AND x.mtime = f.mtime AND x.rotation = f.turns) AS b
                       FROM files f WHERE f.id < (SELECT value FROM meta WHERE key = 'upgrade_root_sets'))
                 WHERE k IS NOT NULL GROUP BY k ORDER BY k",
            )
            .unwrap()
            .query_map([run], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// `folder_roots` as it is stored: each folder under a root, and the root.
    fn folder_roots(c: &Catalog) -> Vec<(i64, i64)> {
        c.conn
            .prepare("SELECT folder_id, root FROM folder_roots ORDER BY folder_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// The rows [`folder_roots`] should read, by a walk up the tree from each folder (roots never nest, so there is one).
    fn folder_roots_by_hand(c: &Catalog) -> Vec<(i64, i64)> {
        c.conn
            .prepare(
                "WITH RECURSIVE up(folder, at) AS (
                     SELECT id, id FROM folders
                     UNION ALL
                     SELECT up.folder, p.parent_id FROM up JOIN folders p ON p.id = up.at WHERE p.parent_id IS NOT NULL)
                 SELECT up.folder, r.id FROM up JOIN roots r ON r.folder_id = up.at ORDER BY up.folder",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// The invariant (LANE_TOTALS_PLAN, Phase 1; STARTUP_PLAN 2.1): after each write of a deterministic random sequence,
    /// `root_sets` is the count of the files the Upgrade has reached, as a reader at the current run takes it. The writes
    /// change a file's state (pending, borders, both marks, size, its thumbnail's failure), its links (missing, removed, added
    /// in another root), the files themselves, the run, and the tree: a folder moved across roots, moved onto a row that is at
    /// its new place, and merged with a row that is a root or is not; roots removed, added, and replaced by one above them.
    /// Batches of the count run in between, at three sizes, and a count that has ended starts over now and then.
    #[test]
    fn root_sets_is_the_recount_after_every_write_of_a_random_sequence() {
        for batch in [1, 7, 100_000] {
            random_writes_keep_the_root_sets(batch);
        }
    }

    fn random_writes_keep_the_root_sets(batch: i64) {
        let (c, _dir) = catalog();
        let rules = PathRules::Windows;
        let at = |text: &str| crate::fixture::location(rules, text).unwrap();
        let row = |text: &str| crate::tree::row_of(&c.conn, rules, &at(text)).unwrap().map(|(id, _)| id);
        let made = |text: &str| crate::tree::ensure_place(&c.conn, rules, &at(text)).unwrap().0;
        let next = std::cell::Cell::new(7_i64);
        // A new file, pending, in `folder`.
        let file_in = |folder: i64| {
            let id = next.replace(next.get() + 1);
            let name: &'static str = Box::leak(format!("n{id}.jpg").into_boxed_str());
            insert(&c, &[File::new(FileId::new(id), FolderId::new(folder), name, 10, 100)]).unwrap();
        };
        let mut run: i64 = 1;
        // The place of the folder that moves, the place of the G root, and the E root's state: `E:\y`, then `E:\` in its
        // place, then none.
        let mut moving = r"D:\x\m";
        let mut g_root = r"G:\z";
        let mut e_root = 0;
        let made_id = made(moving);
        assert_eq!(row(moving), Some(made_id), "the folder that moves has its row");
        crate::root_sets::owe(&c.conn);
        // xorshift: a fixed sequence, so a failure names a write that repeats.
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut step = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let (mut interrupted, mut merged) = (0, 0);
        for op in 0..1_500 {
            let roll = step() % 25;
            let chance = step();
            let file = 1 + i64::try_from(step() % u64::try_from(next.get() - 1).unwrap()).unwrap();
            let on_file = |sql: &str| c.conn.execute(sql, [file]).map(drop).unwrap();
            let folder = row(moving).expect("the folder that moves has its row");
            interrupted += i32::from(counted_below(&c) != crate::counts::IDLE);
            match roll {
                // More files are made than deleted, so the sequence does not run dry.
                0..=2 => file_in(folder),
                3 | 4 => on_file("UPDATE files SET pending = 1 - pending WHERE id = ?1"),
                5 => on_file("UPDATE files SET borders_due = 1 - borders_due WHERE id = ?1"),
                6 | 7 => {
                    let column = if roll == 6 { "unreadable_run" } else { "borders_unreadable_run" };
                    c.conn
                        .execute(&format!("UPDATE files SET {column} = ?2 WHERE id = ?1"), rusqlite::params![file, run])
                        .map(drop)
                        .unwrap();
                }
                8 => on_file("UPDATE files SET size = size + 1 WHERE id = ?1"),
                9 | 10 => on_file("UPDATE links SET missing = 1 - missing WHERE file_id = ?1"),
                11 => on_file("DELETE FROM links WHERE id = (SELECT max(id) FROM links WHERE file_id = ?1)"),
                12 => {
                    // A second link, in the G root: the file's set has two roots. Its id is past the fixture's, which gives
                    // a file's first link the file's id.
                    c.conn
                        .execute(
                            "INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                             SELECT 1000000 + ?2, f.id, fo.id, fo.mid, CAST('l' || ?2 AS BLOB), 0, f.size, f.mtime, 0, 0
                             FROM files f, folders fo WHERE f.id = ?1 AND fo.id = ?3",
                            rusqlite::params![file, op, row(g_root).expect("the G root has its row")],
                        )
                        .map(drop)
                        .unwrap();
                }
                13 => on_file(
                    "INSERT INTO file_failures(file_id, pass, mtime, size, rotation, error, retry, first_seen)
                     SELECT id, 'thumbs', mtime, size, turns, 'x', 0, 0 FROM files WHERE id = ?1
                     ON CONFLICT(file_id, pass) DO UPDATE SET
                         mtime = excluded.mtime, size = excluded.size, rotation = excluded.rotation",
                ),
                14 => on_file("DELETE FROM file_failures WHERE file_id = ?1 AND pass = 'thumbs'"),
                15 => on_file("DELETE FROM files WHERE id = ?1"),
                16 => run += 1,
                // The folder moves between the roots D:\x and E:\y, while E is one. Half the moves find a row at the new place,
                // with a file of its own and a child of the same name as the mover's, so the two are merged down the subtree.
                17 | 18 if e_root < 2 => {
                    let to = if moving == r"D:\x\m" { r"E:\y\m" } else { r"D:\x\m" };
                    if chance.is_multiple_of(2) {
                        file_in(made(to));
                        file_in(made(&format!(r"{to}\k")));
                        file_in(made(&format!(r"{moving}\k")));
                        merged += 1;
                    }
                    let moved = crate::tree::move_folder(&c.conn, rules, folder, &at(to)).unwrap();
                    assert_eq!(moved.0, folder, "the moved folder keeps its row");
                    moving = to;
                }
                // The G root's row is merged into another row, as the keys step merges two spellings of one place: the other is
                // a root too in half of them, and keeps its own.
                19 => {
                    let other = if g_root == r"G:\z" { r"G:\z2" } else { r"G:\z" };
                    if chance.is_multiple_of(2) {
                        assert!(c.add_root(&at(other)).unwrap());
                    }
                    let (keep, drop) = (made(other), row(g_root).expect("the G root has its row"));
                    file_in(keep);
                    // The links moved are the links the dropped row held: all of them move, and the count says so.
                    let held: i64 = c
                        .conn
                        .query_row("SELECT count(*) FROM links WHERE folder_id = ?1", [drop], |r| r.get(0))
                        .unwrap();
                    let moved = crate::tree::merge_folder(&c.conn, rules, keep, drop).unwrap();
                    assert_eq!(moved, u64::try_from(held).unwrap(), "the links the dropped row held moved");
                    g_root = other;
                    merged += 1;
                }
                // The E root's turn: replaced by the root above it, then removed with its files, then added again.
                20 => {
                    match e_root {
                        0 => assert!(c.add_root(&at(r"E:\")).unwrap()),
                        1 => {
                            assert!(c.remove_root(root_of(&c, r"E:\")).unwrap().is_some(), "the E root is removed");
                            if row(moving).is_none() {
                                moving = r"D:\x\m";
                                let made_id = made(moving);
                                assert_eq!(row(moving), Some(made_id), "the folder that moves has its row");
                            }
                        }
                        _ => assert!(c.add_root(&at(r"E:\y")).unwrap()),
                    }
                    e_root = (e_root + 1) % 3;
                }
                // A batch of the count; one that has ended starts over in some of these.
                _ => {
                    if counted_below(&c) == crate::counts::IDLE && chance.is_multiple_of(8) {
                        crate::root_sets::owe(&c.conn);
                    }
                    // The test is the only holder of the upgrade's lease, so a step is never `Busy`.
                    let progress = c.upgrade_step_sized("test", batch).unwrap();
                    assert_ne!(
                        progress,
                        crate::upgrade::Progress::Busy,
                        "after write {op}: the test's own lease is never busy"
                    );
                }
            }
            assert_eq!(
                root_sets_at(&c, run),
                counted_by_hand(&c, run),
                "after write {op} (roll {roll}, file {file}, run {run}, batches of {batch}, counted below {})",
                counted_below(&c)
            );
            // The recount above reads each folder's root from `folder_roots`, so that is checked against the tree itself.
            assert_eq!(folder_roots(&c), folder_roots_by_hand(&c), "after write {op} (roll {roll})");
        }
        assert!(merged > 20, "{merged} merges in the sequence");
        assert!(batch > 1_000 || interrupted > 300, "{interrupted} writes met a count under way");
        count_to_the_end(&c, batch);
        let live = root_sets_at(&c, run);
        assert_eq!(live, counted_by_hand(&c, run), "the finished count, batches of {batch}");
        crate::root_sets::backfill(&c.conn).unwrap();
        assert_eq!(live, root_sets_at(&c, run), "the whole recount agrees, batches of {batch}");
    }

    /// The count reads its files' links by the file, and each folder's root by key: no scan of `files`, `links` or `folder_roots`,
    /// with no statistics and with those of a library of a billion files. It runs thousands of times over such a library.
    #[test]
    fn the_counts_batch_reads_only_its_files() {
        let (c, _dir) = catalog();
        let check = |conn: &Connection| {
            let plan = Plan::of(conn, crate::root_sets::fill_statement()).unwrap();
            let by_file =
                plan.steps.iter().filter(|s| s.detail.contains("links_file (file_id>? AND file_id<?)")).count();
            assert_eq!(by_file, 2, "the folders' read and the sets': {:?}", steps_of(&plan));
            for table in ["f", "l", "links", "files", "folder_roots", "fr"] {
                assert!(
                    !plan.steps.iter().any(|s| s.detail.split(' ').take(2).eq(["SCAN", table])),
                    "{table} is scanned: {:?}",
                    steps_of(&plan)
                );
            }
        };
        check(&c.conn);
        with_billion_stats(&c.conn, LIBRARY_STATS, |conn| {
            check(conn);
            Ok(())
        })
        .unwrap();
    }

    /// A measurement, not a check (LANE_TOTALS_PLAN, Phase 1): the count's time per batch on a synthetic library of 300,000
    /// files over six roots, and the one-statement recount's time for comparison. It asserts each split gives the recount's
    /// rows. Run by hand: `cargo test -p pg-catalog --lib measure_the_count_by_batch_size -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, run by hand: prints the count's time per batch size"]
    fn measure_the_count_by_batch_size() {
        const FILES: i64 = 300_000;
        let rules = PathRules::Windows;
        let dir = pg_testkit::run_folder("scratch_cursors", "fill-measure").unwrap();
        let c = Catalog::prepare(&dir.join("catalog.db"), versions(), rules).unwrap();
        state::add_scan(&c, 1, &crate::browse::fixtures::spelled(rules, "D:")).unwrap();
        for id in 1..=6 {
            let text = format!(r"D:\r{id}");
            state::add_folder(&c, id, &crate::browse::fixtures::spelled(rules, &text)).unwrap();
            assert!(c.add_root(&crate::fixture::location(rules, &text).unwrap()).unwrap());
        }
        c.conn.execute_batch("BEGIN").unwrap();
        let mut batch = Vec::new();
        for i in 1..=FILES {
            let name: &'static str = Box::leak(format!("f{i}.jpg").into_boxed_str());
            batch.push(File::new(FileId::new(i), FolderId::new(i % 6 + 1), name, 10, 100));
            if batch.len() == 10_000 {
                insert(&c, &batch).unwrap();
                batch.clear();
            }
        }
        insert(&c, &batch).unwrap();
        c.conn.execute_batch("COMMIT").unwrap();

        let started = std::time::Instant::now();
        crate::root_sets::backfill(&c.conn).unwrap();
        println!("one-statement recount of {FILES} files: {:?}", started.elapsed());
        let recount = root_set_rows(&c);
        println!("root_sets rows: {}", recount.len());
        for size in [1_000, crate::upgrade::BATCH_ROWS, 50_000, 300_000] {
            crate::root_sets::owe(&c.conn);
            let started = std::time::Instant::now();
            let (mut batches, mut slowest) = (0u32, std::time::Duration::ZERO);
            loop {
                let at = std::time::Instant::now();
                if c.upgrade_step_sized("test", size).unwrap() == crate::Progress::Done {
                    break;
                }
                slowest = slowest.max(at.elapsed());
                batches += 1;
            }
            assert_eq!(root_set_rows(&c), recount, "the count in batches of {size} files is the recount");
            println!("{batches} batches of {size} files: total {:?}, slowest {slowest:?}", started.elapsed());
        }
    }

    /// A file marked unreadable in this run is skipped by the list and by the total, and listed again in the next run,
    /// when its mark is of an earlier run (D11). The marks are the triggers' count (`root_sets`).
    #[test]
    fn a_file_marked_unreadable_in_this_run_is_skipped_until_the_next_run() {
        let (c, _dir) = catalog();
        let all = every_root(&c);
        c.conn
            .execute_batch("UPDATE files SET unreadable_run = (SELECT value FROM meta WHERE key = 'run') WHERE id = 2")
            .unwrap();
        let cursor = c.import_cursor(&all).unwrap().with_page(1024);
        assert_eq!(cursor.total(), 2, "file 2 is marked in this run");
        assert_eq!(drain(cursor, 1024, |i| i.id.get()), vec![6, 5]);

        c.conn.execute_batch("UPDATE meta SET value = value + 1 WHERE key = 'run'").unwrap();
        let cursor = c.import_cursor(&all).unwrap().with_page(1024);
        assert_eq!(cursor.total(), 3, "the mark is of an earlier run now");
        assert_eq!(drain(cursor, 1024, |i| i.id.get()), vec![2, 6, 5]);
    }

    /// A marked file whose content changes is listed and counted again in the same run (D20): the mark was made of bytes that
    /// are not there any more. A change that is not of its content keeps the mark.
    #[test]
    fn a_marked_file_whose_content_changes_is_listed_again_in_the_same_run() {
        let (c, _dir) = catalog();
        let all = every_root(&c);
        let listed = || {
            let cursor = c.import_cursor(&all).unwrap().with_page(1024);
            (cursor.total(), drain(cursor, 1024, |i| i.id.get()))
        };
        c.conn
            .execute_batch("UPDATE files SET unreadable_run = (SELECT value FROM meta WHERE key = 'run') WHERE id = 2")
            .unwrap();
        assert_eq!(listed(), (2, vec![6, 5]), "file 2 is marked in this run");
        c.conn.execute_batch("UPDATE files SET borders_due = 1 - borders_due WHERE id = 2").unwrap();
        assert_eq!(listed(), (2, vec![6, 5]), "its borders are not its content");
        c.conn.execute_batch("UPDATE files SET mtime = mtime + 1 WHERE id = 2").unwrap();
        assert_eq!(listed(), (3, vec![2, 6, 5]), "its content changed, in the same run");
    }

    /// A placeholders mark is stored only for a volume the lanes' roots cover fully: a set that leaves a root of the D
    /// volume out checks only part of it, so D gets no mark, and the covered volumes get theirs (D-6, D18).
    #[test]
    fn a_partly_covered_volume_gets_no_placeholder_mark() {
        let (c, _dir) = catalog();
        state::add_folder(&c, 5, &crate::browse::fixtures::spelled(PathRules::Windows, r"D:\y")).unwrap();
        assert!(c.add_root(&crate::fixture::location(PathRules::Windows, r"D:\y").unwrap()).unwrap());
        let d_volume: i64 =
            c.conn.query_row("SELECT id FROM volumes WHERE serial = ?1", [i64::from(b'D')], |r| r.get(0)).unwrap();
        let partial = [root_of(&c, r"D:\x"), root_of(&c, r"E:\y"), root_of(&c, r"G:\z")];
        let mark = c.placeholders_cursor(&partial).unwrap().placeholder_mark();
        assert_eq!(mark.volumes.len(), 2, "E and G are covered");
        assert!(!mark.volumes.contains(&d_volume), "D is not: {:?}", mark.volumes);
        let whole = c.placeholders_cursor(&every_root(&c)).unwrap().placeholder_mark();
        assert_eq!(whole.volumes.len(), 3);
        assert!(whole.volumes.contains(&d_volume));
    }

    /// The borders, placeholders and hashes drains equal their old queries at every page size, for every volume set.
    #[test]
    fn the_other_drains_equal_the_old_queries_at_every_page_size() {
        let (c, dir) = catalog();
        for set in lane_sets(&c) {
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
        let mut cursor = c.import_cursor(&every_root(&c)).unwrap().with_page(1);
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
            let want: Vec<i64> = c.pending_import(&every_root(&c)).unwrap().items.iter().map(|i| i.id.get()).collect();
            let mut done: Vec<i64> = Vec::new();
            let mut stops = 0u64;
            let mut examined = 0u64;
            loop {
                let mut cursor = c.import_cursor(&every_root(&c)).unwrap().with_page(page);
                let Some(batch) = cursor.take(page).unwrap() else { break };
                for item in &batch.items {
                    done.push(item.id.get());
                    let changed =
                        c.conn.execute("UPDATE files SET pending = 0 WHERE id = ?1", [item.id.get()]).unwrap();
                    assert_eq!(changed, 1, "file {} is updated", item.id.get());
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
        let mut cursor = c.import_cursor(&every_root(&c)).unwrap().with_page(1024);
        let total = cursor.total();
        assert!(cursor.total_known());
        assert_eq!(total, 3, "the counts' pending files at S0");
        // Changed after S0: `files_source_changed` stamps its change number past S0, so the walk must not yield it.
        c.conn.execute_batch("UPDATE files SET size = size + 1 WHERE id = 6").unwrap();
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
        let mut cursor = c.import_cursor(&every_root(&c)).unwrap().with_page(1024);
        let total = cursor.total();
        assert_eq!(total, 3, "the snapshot is files 2, 5 and 6: file 4 is not pending at S0");
        c.conn.execute_batch("UPDATE files SET pending = 1 WHERE id = 4").unwrap();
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
        c.conn.execute_batch("UPDATE files SET file_ref = NULL WHERE id = 2").unwrap();
        let want: Vec<i64> = c.pending_import(&every_root(&c)).unwrap().items.iter().map(|i| i.id.get()).collect();
        assert_eq!(want.first(), Some(&2), "the NULL record sorts first: {want:?}");
        for page in [1, 2, 7, 1024] {
            let cursor = c.import_cursor(&every_root(&c)).unwrap().with_page(page);
            assert_eq!(drain(cursor, page, |i| i.id.get()), want, "page {page}");
        }
    }

    /// A mutation during a pass yields each id at most once: a processed file made due again, and a due file changed, are
    /// not yielded twice.
    #[test]
    fn a_mutation_during_the_pass_yields_each_id_at_most_once() {
        let (c, _dir) = catalog();
        let mut cursor = c.import_cursor(&every_root(&c)).unwrap().with_page(1);
        let mut seen: Vec<i64> = Vec::new();
        let mut step = 0;
        while let Some(page) = cursor.take(1).unwrap() {
            for item in &page.items {
                seen.push(item.id.get());
                let changed = c.conn.execute("UPDATE files SET pending = 0 WHERE id = ?1", [item.id.get()]).unwrap();
                assert_eq!(changed, 1, "file {} is updated", item.id.get());
            }
            step += 1;
            if step == 1 {
                // A processed file is made due again, and a due file changes: both get a change number past S0.
                let changed = c.conn.execute("UPDATE files SET pending = 1 WHERE id = ?1", [seen[0]]).unwrap();
                assert_eq!(changed, 1, "the processed file is made due again");
                c.conn.execute_batch("UPDATE files SET size = size + 1 WHERE id = 6").unwrap();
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
        let first = c.placeholders_cursor(&every_root(&c)).unwrap();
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
        let mut quiet = c.placeholders_cursor(&every_root(&c)).unwrap();
        assert!(quiet.placeholder_mark().changes_only());
        while quiet.take(1024).unwrap().is_some() {}
        assert_eq!(quiet.examined(), 0, "no present file is walked when nothing changed");

        // File 3's analysis changes (its poster time; `analysis_changed` stamps the file and it stays analysed): its change
        // number passes the mark, and it alone is read and yielded. A turn would not do: it makes the file pending, and a
        // pending file owes its import first, not a placeholder.
        c.conn.execute_batch("UPDATE analysis SET poster_ms = coalesce(poster_ms, 0) + 1 WHERE file_id = 3").unwrap();
        let mut changed = c.placeholders_cursor(&every_root(&c)).unwrap();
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
        let cursor = c.borders_cursor(&every_root(&c)).unwrap();
        let whole = c.recorded_failures(FilePass::Borders).unwrap();
        assert_eq!(whole, BTreeSet::from([FileId::new(2), FileId::new(5)]));
        let every: Vec<FileId> = (1..=6).map(FileId::new).collect();
        assert_eq!(cursor.failures_among(FilePass::Borders, &every).unwrap(), whole);
        let some = [FileId::new(1), FileId::new(2), FileId::new(3)];
        assert_eq!(cursor.failures_among(FilePass::Borders, &some).unwrap(), BTreeSet::from([FileId::new(2)]));
        assert_eq!(cursor.failures_among(FilePass::Thumbs, &some).unwrap(), BTreeSet::from([FileId::new(3)]));
        assert!(cursor.failures_among(FilePass::Borders, &[]).unwrap().is_empty());
    }

    /// The import's probe is a primary-key search of the file and its lane link, with the link's membership a search of
    /// `links_file` and the ancestors a walk of `folders` by key: no scan of `files`, `links` or `folders` (the probe runs
    /// once a row, so a scan would cost the library per row). The walk stays on `files_to_import`. Checked with no
    /// statistics, then with those of a 1B-row library.
    #[test]
    fn the_probes_are_key_searches_with_no_scan_of_the_library() {
        let (c, _dir) = catalog();
        let roots = RootSet::new(&every_root(&c));
        let check = |conn: &Connection| {
            for shape in [Shape::Import, Shape::Borders, Shape::Hashes, Shape::Placeholders] {
                let sql = match shape {
                    Shape::Hashes => key_probe_text(&roots),
                    _ => probe_text(shape, &roots),
                };
                let plan = Plan::of(conn, &sql).unwrap();
                assert!(
                    plan.steps.iter().any(|s| s.detail.contains("INTEGER PRIMARY KEY")),
                    "{shape:?}: {:?}",
                    steps_of(&plan)
                );
                assert_bounded(&plan, &["up"]);
            }
        };
        check(&c.conn);
        with_billion_stats(&c.conn, LIBRARY_STATS, |conn| {
            check(conn);
            Ok(())
        })
        .unwrap();
    }

    /// The planner's statistics of a library of a billion files, each with a link, in a million folders.
    const LIBRARY_STATS: &[crate::fixture::plan::Stat<'_>] = &[
        ("files", None, "1000000000"),
        ("links", None, "1000000000"),
        ("folders", None, "1000000"),
        ("folder_roots", None, "1000000"),
    ];

    /// `sql` with each `old.column` and `new.column` as a parameter: a trigger's statement as one that can be planned alone.
    fn unbound(sql: &str) -> String {
        let mut out = String::new();
        let mut rest = sql;
        while let Some(at) = ["old.", "new."].iter().filter_map(|row| rest.find(row)).min() {
            let (before, from) = rest.split_at(at);
            out.push_str(before);
            let (row, named) = from.split_at("old.".len());
            let end = named.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(named.len());
            let (column, after) = named.split_at(end);
            if before.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
                // The end of a longer name (`threshold.`), not the row.
                out.push_str(row);
                out.push_str(column);
            } else {
                out.push_str("?1");
            }
            rest = after;
        }
        out.push_str(rest);
        out
    }

    /// Every statement of the lane totals' triggers finds its file, its links and its `root_sets` row by key (LANE_TOTALS_PLAN,
    /// Phase 2): they run once a written row, so a scan of the library would cost it per row. Only `roots` is scanned (the
    /// key is built in its id order, see `v5_scope_counts.sql`). So do the triggers that keep `folder_roots`
    /// (`v7_folder_roots.sql`), which scan only the subtree they go down (`sub`).
    #[test]
    fn the_scope_triggers_find_their_rows_by_key() {
        let (c, _dir) = catalog();
        let triggers: Vec<(String, String)> = c
            .conn
            .prepare(
                "SELECT name, sql FROM sqlite_schema WHERE type = 'trigger'
                 AND (name LIKE 'scope\\_%' ESCAPE '\\' OR name LIKE 'folder\\_roots\\_%' ESCAPE '\\')",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(triggers.len() >= 16, "the triggers are in the schema: {triggers:?}");
        let check = |conn: &Connection| {
            for (name, sql) in &triggers {
                let body = sql.split_once("BEGIN").unwrap().1.trim_end().strip_suffix("END").unwrap();
                // The comments go first: one may hold a `;`.
                let body: String =
                    body.lines().filter(|l| !l.trim_start().starts_with("--")).collect::<Vec<_>>().join("\n");
                for statement in body.split(';').filter(|s| !s.trim().is_empty()) {
                    let plan = Plan::of(conn, &unbound(statement)).unwrap();
                    assert!(!plan.steps.is_empty(), "{name}: nothing was planned");
                    let scanned: &[&str] = if name.starts_with("scope_") { &["r"] } else { &["sub"] };
                    assert_bounded(&plan, scanned);
                    // A scan of an index of `roots` is in that index's order, and makes another key of the same set.
                    assert!(
                        !plan.steps.iter().any(|s| s.detail.starts_with("SCAN r USING")),
                        "{name}: a key is built in the order of `roots`' ids: {:?}",
                        steps_of(&plan)
                    );
                }
            }
        };
        check(&c.conn);
        with_billion_stats(&c.conn, LIBRARY_STATS, |conn| {
            check(conn);
            Ok(())
        })
        .unwrap();
    }

    /// The total reads only `root_sets`, which holds one row per distinct set of roots (bounded by the roots, not the
    /// library): its plan names no `files` or `links`.
    #[test]
    fn the_root_set_total_reads_only_the_root_sets() {
        let (c, _dir) = catalog();
        let roots = RootSet::new(&every_root(&c));
        for shape in [Shape::Import, Shape::Borders] {
            let sql = root_set_sql(&roots, shape).unwrap();
            let plan = Plan::of(&c.conn, &sql).unwrap();
            assert!(
                plan.steps.iter().all(|s| !s.detail.contains("files") && !s.detail.contains("links")),
                "{shape:?}: {:?}",
                steps_of(&plan)
            );
        }
        assert!(root_set_sql(&roots, Shape::Hashes).is_none());
        assert!(root_set_sql(&roots, Shape::Placeholders).is_none());
    }
}
