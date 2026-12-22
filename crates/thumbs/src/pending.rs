//! The thumbs pass's work (section 10, D10; plan 4.6, D35): the files a pass at a height has to make, as a feed of pages the
//! pipeline reads as its slots free up. Two sources, chosen by the marks the cache has (`ThumbCache::pending_marks`):
//!
//! - **A walk** (some volume has no checkpoint at the height: a first pass, or a height reset by an eviction or a new
//!   thumbnailer). Each volume's present files are read a page at a time in place order (`Catalog::thumb_walk_page`, a keyset
//!   seek on `files_present_order`). Each page is probed against the cache's entries at the height (`ThumbCache::entries_at`),
//!   and the owed files are fed. A walk that stops resumes from its last key, which the cache keeps (`checkpoints.walk`).
//! - **The changes** (every volume has a checkpoint). The candidates changed since it (`Catalog::thumb_candidates`, in id order)
//!   are merged with the cache's entries at the height (`ThumbCache::with_entries`, in id order). The owed files are kept in
//!   RAM while they fit one page; beyond a page they go through an external sort by (volume, place, id), and are read back in
//!   that order a page at a time.
//!
//! Every page is also checked against a memo (`ThumbCache::full_memo_matches`): a batch the cache rejected for want of room
//! in the same state is not decoded again, and the feed ends (the pass stops as cache-full, as the rejection would make it).
//!
//! No file is attached to the other: the catalog's reads and the cache's are each on its owner's connection, so a failure says
//! whose it was. The order of the reads is fixed: the catalog's change number first (a change made after it is past the
//! snapshot, so the next pass lists it), then the marks, then the pages or the merge.

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Mutex, PoisonError};

use pg_catalog::{Catalog, Role, ThumbCandidate};
use pg_jobs::control::Control;
use pg_jobs::failure::Failed as JobFailed;
use pg_jobs::pipeline::{Feed, FeedError};
use pg_model::ids::{FileId, RootId};
use pg_model::num::count_u64;
use pg_model::size::ThumbHeight;
use pg_model::turns::Turns;
use pg_span::{Class as Step, TallyHandle};
use pg_spill::SpillDir;
use pg_spill::extsort::{DEFAULT_SORT_BUFFER, ExtSort, Sorted};
use pg_thumbcache::{EntryRow, Marks, Snapshot, Source, ThumbCache, ThumbWork, WalkKey};

use crate::error::{Error, Result};

/// The changes' merge of the catalog's candidates with the cache's entries, on the pass's thread before its phase. Nested:
/// inside the pass's setup step. Items: the owed files it kept.
const MERGE: Step = Step::nested("thumbs.pending.merge");
/// The changes' first spill: the owed files held in RAM moved to the external sort, once they outgrew a page.
const SPILL: Step = Step::nested("thumbs.pending.spill");
/// The changes' sort: the external sort's runs merged into the order the feed reads.
const SORT: Step = Step::nested("thumbs.pending.sort");
/// A walk's page of catalog rows (the keyset seek of `files_present_order`), under the pipeline's feed step. Items: rows.
const WALK_PAGE: Step = Step::nested("thumbs.feed.walk_page");
/// A walk page's probes of the cache's entries at the height (one index probe per row). Items: the rows probed.
const ENTRIES: Step = Step::nested("thumbs.feed.entries");
/// The changes' read-back of a page from the external sort. Items: the files read.
const SORTED_READ: Step = Step::nested("thumbs.feed.sorted_read");
/// The memo check of a batch about to be handed out (`ThumbCache::full_memo_matches`).
const MEMO: Step = Step::nested("thumbs.feed.memo");
/// The catalog rows a walk examined: the feed's own count, logged with the pass's end (the pass reads it by its class).
pub(crate) const EXAMINED: Step = Step::flow("thumbs.flow.examined");
/// The files the feed handed out: the whole of the thumbnail pass's balance (the pass reads it by its class).
pub(crate) const FED: Step = Step::flow("thumbs.flow.fed");

/// The feed's tallies: handles on the pass's span, given to the feed with [`Owed::count_into`]. A feed that is not a
/// pass's (the bench's, a test's) keeps the inert ones it starts with.
struct FeedTallies {
    walk_page: TallyHandle,
    entries: TallyHandle,
    sorted_read: TallyHandle,
    memo: TallyHandle,
    examined: TallyHandle,
    fed: TallyHandle,
}

impl FeedTallies {
    fn new(span: &tracing::Span) -> FeedTallies {
        let on = |class| pg_span::tally_handle(span, class);
        FeedTallies {
            walk_page: on(WALK_PAGE),
            entries: on(ENTRIES),
            sorted_read: on(SORTED_READ),
            memo: on(MEMO),
            examined: on(EXAMINED),
            fed: on(FED),
        }
    }
}

/// The files one batch of a pass takes: the thumbnail pass's and the placeholder pass's (`placeholders`). It lives here, with
/// the work the batches are cut from, so the crate root and the placeholder pass both name it without a cycle through the root.
pub(crate) const BATCH: usize = 200;

/// The rows a pass reads at a time: a walk's page of catalog rows, and the changes' read-back page. Fixed, whatever the
/// library holds (the catalog's cursors read at most this many rows a fetch).
pub(crate) const PAGE: usize = pg_catalog::PAGE_ROWS;

/// The place of a file on its volume: its record, the `file_ref`'s low 48 bits (the order the walk and the sort read by).
const PLACE_MASK: i64 = 0xFFFF_FFFF_FFFF;

/// The start of a volume's walk: before every place, so no row is at or before it.
const START: (i64, i64) = (i64::MIN, i64::MIN);

/// The bytes of a sort record's key: the volume, the place and the id, each eight bytes, in order.
const KEY_BYTES: usize = 24;

/// A file the pass makes, as the feed gives it: its work, its volume, its place on the volume, and the walk position its page
/// was read after (`page`: the place and id a walk that stops before this file resumes from; `None` for a changes item,
/// whose list is read again from its checkpoint).
pub(crate) struct Item {
    pub(crate) work: ThumbWork,
    pub(crate) volume: i64,
    pub(crate) place: i64,
    pub(crate) page: Option<(i64, i64)>,
}

/// What a pass at a height has to make: the feed of its items, the snapshot its checkpoint is written from, and how many
/// items there are when that is known (`None` while a walk is open: its count is a join across the catalog and the cache,
/// R-TH2).
pub(crate) struct Pending<'a> {
    pub(crate) feed: Owed<'a>,
    pub(crate) snapshot: Snapshot,
    pub(crate) needed: Option<usize>,
}

/// What a feed shares with its pass: the stop request (set by the pass; no item after it), the first error a read gave (the
/// pass returns it, with its kind), and each walked volume's resume point, published as the feed hands items out (the
/// pass saves them when it ends short of the end, `ThumbCache::save_walks`).
#[derive(Default)]
pub(crate) struct Shared {
    pub(crate) stop: AtomicBool,
    pub(crate) error: Mutex<Option<Error>>,
    pub(crate) resume: Mutex<Vec<(i64, (i64, i64))>>,
    /// The memo ended the feed: the cache rejected the next batch in this state, so the pass is cache-full.
    pub(crate) memo_full: AtomicBool,
}

/// The pass's work at `height` over the caller's `roots` (D18), as the cache's marks say it starts: the changes since the
/// checkpoints when every volume the roots are on has one, else a walk of those volumes (resuming the walks that stopped).
/// The candidates are root-exact: a file is listed when a present link of it is under one of `roots` (`thumb_candidates`,
/// `thumb_walk_page`, the import list's membership). The checkpoints and resume points are per volume, so a volume that
/// the roots only partly cover is not yet kept apart by root set. `shared` is the feed's link to the pass, and `ctl`
/// gets a walk's totals. `rows` is the page size (`PAGE` for a pass; a test's smaller).
pub(crate) fn work<'a>(
    cache: &'a ThumbCache,
    catalog: &Catalog,
    height: ThumbHeight,
    roots: &[RootId],
    shared: &'a Shared,
    ctl: &'a Control,
    rows: usize,
) -> Result<Pending<'a>> {
    // A volume id is stored as the SQL integer of its bits (the catalog's identity edge).
    let volumes: Vec<i64> = catalog.root_volumes(roots)?.into_iter().map(|v| v.cast_signed()).collect();
    let marks = cache.pending_marks(height, &volumes).map_err(Error::CacheRead)?;
    let since = marks.since;
    match since {
        Some(since) => changes(cache, catalog, height, &volumes, roots, since, marks.evictions, shared, ctl, rows),
        None => walk(cache, catalog, height, volumes, roots, marks, shared, ctl, rows),
    }
}

/// A walk of `volumes` over `roots` at `height`, resuming the walks that stopped (`marks.walks`).
#[expect(clippy::too_many_arguments, reason = "the pass's inputs, each its own")]
fn walk<'a>(
    cache: &'a ThumbCache,
    catalog: &Catalog,
    height: ThumbHeight,
    volumes: Vec<i64>,
    roots: &[RootId],
    marks: Marks,
    shared: &'a Shared,
    ctl: &'a Control,
    rows: usize,
) -> Result<Pending<'a>> {
    // The change number first: a change after it is past the snapshot, so the next pass lists it.
    let seq = catalog.thumb_seq()?;
    let resume: Vec<Option<(i64, i64)>> = volumes
        .iter()
        .map(|volume| marks.walks.iter().find(|w| w.volume == *volume).map(|w| key_parts(&w.after)))
        .collect();
    // A resumed walk's round checkpoints at the change number its walk started at (or earlier): the part it did not walk
    // again may have changed since, and the next pass must list those.
    let seq = marks.walks.iter().fold(seq, |seq, walk| seq.min(walk.seq));
    let snapshot = Snapshot { height, seq, evictions: marks.evictions, since_checked: false, volumes: volumes.clone() };
    let walker = Walker {
        catalog: own_catalog(catalog)?,
        after: resume.first().copied().flatten(),
        at: 0,
        resume,
        volumes,
        roots: roots.to_vec(),
        examined: 0,
    };
    let feed = Owed::new(cache, height, ctl, shared, Reading::Walk(Box::new(walker)), rows);
    Ok(Pending { feed, snapshot, needed: None })
}

/// The changes at `height` since `since` over `roots` (`volumes` are their volumes, the checkpoints' keys): the candidates
/// merged with the cache's entries, the owed ones kept in order (in RAM, or in an external sort beyond a page).
#[expect(clippy::too_many_arguments, reason = "the pass's inputs, each its own")]
fn changes<'a>(
    cache: &'a ThumbCache,
    catalog: &Catalog,
    height: ThumbHeight,
    volumes: &[i64],
    roots: &[RootId],
    since: i64,
    evictions: i64,
    shared: &'a Shared,
    ctl: &'a Control,
    rows: usize,
) -> Result<Pending<'a>> {
    let mut kept = Kept::new(sort_root(catalog), rows);
    // A failure found in the callback is the merge's, and is returned after it: the callback has no way to return one.
    let mut push_error: Option<Error> = None;
    let mut bad = Bad::new(sort_root(catalog), rows);
    let mut bad_error: Option<Error> = None;
    let mut entry_error: Option<pg_thumbcache::Error> = None;
    let mut merge_step = pg_span::tally_timer(MERGE);
    let merging = pg_span::in_statement("thumbs.pending.merge");
    let read = cache
        .with_entries(height, |next| {
            let mut entry = pull(next, &mut entry_error);
            catalog.thumb_candidates(roots, Some(since), &mut |candidate| {
                // A pulse per candidate, and per cache entry the merge steps over: the query is one loop over both streams.
                pg_span::tick();
                while let Some(e) = entry
                    && e.file_id() < candidate.id
                {
                    pg_span::tick();
                    entry = pull(next, &mut entry_error);
                }
                if entry_error.is_some() {
                    return ControlFlow::Break(());
                }
                let current = match entry {
                    Some(EntryRow::Current { file_id, mtime, rotation, content_gen }) if file_id == candidate.id => {
                        mtime == candidate.mtime
                            && rotation == i64::from(candidate.turns)
                            && content_gen == candidate.content_gen
                    }
                    Some(EntryRow::Bad { file_id }) if file_id == candidate.id => {
                        if let Err(e) = bad.push(file_id) {
                            bad_error = Some(e);
                            return ControlFlow::Break(());
                        }
                        false
                    }
                    _ => false,
                };
                if !current && let Err(e) = kept.push(owed(candidate)) {
                    push_error = Some(e);
                    return ControlFlow::Break(());
                }
                ControlFlow::Continue(())
            })
        })
        .map_err(Error::CacheRead)?;
    drop(merging);
    merge_step.items(count_u64(kept.count));
    drop(merge_step);
    if let Some(e) = entry_error {
        return Err(Error::CacheRead(e));
    }
    let read = read?;
    if let Some(e) = push_error {
        return Err(e);
    }
    if let Some(e) = bad_error {
        return Err(e);
    }
    // Best effort, as a touch is: an entry that can't be forgotten now is a miss again at the next pass.
    bad.each(|file_id| {
        if let Err(e) = cache.forget_height(file_id, height) {
            pg_platform::diag::failure("forget_dropped", &e.to_string());
        }
    })?;
    let needed = kept.count;
    let snapshot =
        Snapshot { height, seq: read.seq, evictions, since_checked: read.since_checked, volumes: volumes.to_vec() };
    let feed = Owed::new(cache, height, ctl, shared, Reading::Changes(kept.finish()?), rows);
    Ok(Pending { feed, snapshot, needed: Some(needed) })
}

/// The next entry of the cache's stream; an error ends the stream, and is kept for the merge to return.
fn pull(
    next: &mut dyn FnMut() -> pg_thumbcache::Result<Option<EntryRow>>,
    error: &mut Option<pg_thumbcache::Error>,
) -> Option<EntryRow> {
    match next() {
        Ok(entry) => entry,
        Err(e) => {
            *error = Some(e);
            None
        }
    }
}

/// A candidate with no current entry, as a changes item.
fn owed(c: &ThumbCandidate<'_>) -> Item {
    Item {
        work: ThumbWork {
            id: c.id,
            folder_volume: c.folder_volume,
            folder: c.folder.into(),
            name: c.name.into(),
            source: Source { mtime: c.mtime, turns: Turns::new(c.turns), content_gen: c.content_gen },
            size: c.size,
            poster_ms: c.poster_ms,
            seq: c.seq,
        },
        volume: c.volume,
        place: c.file_ref & PLACE_MASK,
        page: None,
    }
}

/// A walk key as its place and id (the order-preserving words of [`key_of`]).
pub(crate) fn key_parts(key: &WalkKey) -> (i64, i64) {
    let (place, id) = key.split_at(8);
    (unordered(word(place)), unordered(word(id)))
}

/// A walk key of `place` and `id`: each an order-preserving big-endian word, so the keys compare as the (place, id) pairs do.
pub(crate) fn key_of(place: i64, id: i64) -> WalkKey {
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&ordered(place).to_be_bytes());
    out[8..].copy_from_slice(&ordered(id).to_be_bytes());
    out
}

/// An eight-byte big-endian word (zero for a slice of another length: a key is written by this code only).
fn word(bytes: &[u8]) -> u64 {
    <[u8; 8]>::try_from(bytes).map_or(0, u64::from_be_bytes)
}

/// An integer as an unsigned word whose order is the integer's.
fn ordered(v: i64) -> u64 {
    v.cast_unsigned() ^ (1 << 63)
}

/// The inverse of [`ordered`].
fn unordered(u: u64) -> i64 {
    (u ^ (1 << 63)).cast_signed()
}

/// The digest of a batch: its files' ids and change numbers, sorted, hashed. The memo of a rejected batch is keyed by it
/// (`ThumbCache::record_full`): a batch with the same files at the same change numbers is the same batch.
pub(crate) fn batch_digest(files: impl Iterator<Item = (FileId, i64)>) -> u64 {
    #[expect(
        clippy::collection_is_never_read,
        reason = "`pairs.hash` reads every pair into the digest, which keys the memo of a rejected batch"
    )]
    let mut pairs: Vec<(i64, i64)> = files.map(|(id, seq)| (id.get(), seq)).collect();
    pairs.sort_unstable();
    let mut hasher = DefaultHasher::new();
    pairs.hash(&mut hasher);
    hasher.finish()
}

/// The page-sized folder a changes sort is made in (`sort_root`), unique to this process and moment.
fn sort_folder_name() -> String {
    let nanos = pg_platform::clock::unix_now_nanos();
    format!("thumbs-sort-{}-{nanos}", std::process::id())
}

/// The folder the changes sort is made in: the catalog's own folder (as the hashes pass's is), or the system's temporary
/// folder for a catalog in memory.
fn sort_root(catalog: &Catalog) -> PathBuf {
    catalog
        .file()
        .and_then(|file| Path::new(file).parent())
        .filter(|folder| !folder.as_os_str().is_empty())
        .map_or_else(pg_platform::dirs::temp_folder, Path::to_path_buf)
}

/// A catalog connection of the feed's own: the walk's pages are read while the pass writes through the pass's catalog.
fn own_catalog(catalog: &Catalog) -> Result<Catalog> {
    let Some(file) = catalog.file() else {
        return Err(Error::Read {
            what: "the thumbnail pass reads its catalog's file, and this catalog is in memory".to_string(),
            source: std::io::Error::other("the catalog is in memory"),
        });
    };
    Ok(Catalog::open_for(Path::new(file), pg_platform::native::PATH_RULES, Role::Pool, "thumbs.pending")?)
}

/// Maps a sort's error into the pass's.
fn sort_error(e: impl std::fmt::Display) -> Error {
    Error::Sort(e.to_string())
}

/// The record's bytes of the external sort's comparison: its key (`KEY_BYTES`).
fn by_key(a: &[u8], b: &[u8]) -> Ordering {
    a.get(..KEY_BYTES).cmp(&b.get(..KEY_BYTES))
}

/// The sort's combine: none (a changes item is one record).
type Reduce = fn(&[u8], &[u8]) -> Option<Vec<u8>>;

fn no_reduce(_: &[u8], _: &[u8]) -> Option<Vec<u8>> {
    None
}

/// The malformed entries the changes merge meets, whose rows are forgotten once the merge is over. In RAM while they fit one
/// page, then in an external sort beyond it (plan §4.6), so the merge keeps no list that grows with them.
struct Bad {
    memory: Vec<i64>,
    sort: Option<ExtSort>,
    root: PathBuf,
    rows: usize,
}

/// A file id as the sort holds it: 8 big-endian bytes, which order as the ids do (they are not negative).
fn by_bytes(a: &[u8], b: &[u8]) -> Ordering {
    a.cmp(b)
}

impl Bad {
    fn new(root: PathBuf, rows: usize) -> Bad {
        Bad { memory: Vec::new(), sort: None, root, rows: rows.max(1) }
    }

    /// Records a malformed entry's file.
    fn push(&mut self, file_id: FileId) -> Result<()> {
        let id = file_id.get();
        if let Some(sort) = self.sort.as_mut() {
            return sort.push(&id.to_be_bytes()).map_err(sort_error);
        }
        self.memory.push(id);
        if self.memory.len() > self.rows {
            let dir = SpillDir::create(&self.root.join(sort_folder_name())).map_err(sort_error)?;
            let mut sort = ExtSort::new(dir, DEFAULT_SORT_BUFFER, by_bytes);
            for id in self.memory.drain(..) {
                sort.push(&id.to_be_bytes()).map_err(sort_error)?;
            }
            self.sort = Some(sort);
        }
        Ok(())
    }

    /// Calls `forget` with each recorded file once; beyond a page the ids are read back from the sort, in order.
    fn each(self, mut forget: impl FnMut(FileId)) -> Result<()> {
        match self.sort {
            None => {
                for id in self.memory {
                    forget(FileId::new(id));
                }
            }
            Some(sort) => {
                for record in sort.merge_reduce(no_reduce).map_err(sort_error)? {
                    let record = record.map_err(sort_error)?;
                    // Every record is the 8 bytes `push` wrote, so a record of another length is skipped, not forgotten.
                    let Ok(bytes) = <[u8; 8]>::try_from(record.as_slice()) else { continue };
                    forget(FileId::new(i64::from_be_bytes(bytes)));
                }
            }
        }
        Ok(())
    }
}

/// The changes' owed items, as the merge finds them: in RAM while they fit one page, then in an external sort by (volume,
/// place, id) beyond it (the sort's folder is made when it is needed).
struct Kept {
    memory: Vec<Item>,
    sort: Option<ExtSort>,
    root: PathBuf,
    rows: usize,
    count: usize,
}

/// The changes' items, in order: in RAM, or read back from the sort.
enum Stored {
    Memory(Vec<Item>),
    Sorted(Sorted<Reduce>),
}

impl Kept {
    fn new(root: PathBuf, rows: usize) -> Kept {
        Kept { memory: Vec::new(), sort: None, root, rows: rows.max(1), count: 0 }
    }

    /// Adds an owed item. The RAM holds at most one page of them; the one past it moves them all to the sort.
    fn push(&mut self, item: Item) -> Result<()> {
        self.count += 1;
        if let Some(sort) = self.sort.as_mut() {
            return sort.push(&encode(&item)).map_err(sort_error);
        }
        self.memory.push(item);
        if self.memory.len() > self.rows {
            let mut spill = pg_span::tally_timer(SPILL);
            spill.items(count_u64(self.memory.len()));
            tracing::info!(rows = count_u64(self.memory.len()), "thumbs.pending.spill");
            let dir = SpillDir::create(&self.root.join(sort_folder_name())).map_err(sort_error)?;
            let mut sort = ExtSort::new(dir, DEFAULT_SORT_BUFFER, by_key);
            for item in self.memory.drain(..) {
                sort.push(&encode(&item)).map_err(sort_error)?;
            }
            self.sort = Some(sort);
        }
        Ok(())
    }

    /// The merge is over: the items in order, sorted in RAM or by the sort's merge.
    fn finish(mut self) -> Result<Stored> {
        match self.sort.take() {
            None => {
                self.memory.sort_by_key(|item| (item.volume, item.place, item.work.id.get()));
                Ok(Stored::Memory(self.memory))
            }
            Some(sort) => {
                let mut sorting = pg_span::tally_timer(SORT);
                sorting.items(count_u64(self.count));
                Ok(Stored::Sorted(sort.merge_reduce::<Reduce>(no_reduce).map_err(sort_error)?))
            }
        }
    }
}

/// An item as a sort record: its key (the volume, the place and the id, order-preserving, `KEY_BYTES`), then the work's
/// fields. Read back by [`decode`].
fn encode(item: &Item) -> Vec<u8> {
    let mut out = Vec::with_capacity(KEY_BYTES + 64 + item.work.folder.len() + item.work.name.len());
    out.extend_from_slice(&ordered(item.volume).to_be_bytes());
    out.extend_from_slice(&ordered(item.place).to_be_bytes());
    out.extend_from_slice(&ordered(item.work.id.get()).to_be_bytes());
    out.extend_from_slice(&item.work.source.mtime.to_le_bytes());
    out.push(item.work.source.turns.get());
    out.extend_from_slice(&item.work.source.content_gen.to_le_bytes());
    out.extend_from_slice(&item.work.size.to_le_bytes());
    out.push(u8::from(item.work.poster_ms.is_some()));
    out.extend_from_slice(&item.work.poster_ms.unwrap_or(0).to_le_bytes());
    out.extend_from_slice(&item.work.seq.to_le_bytes());
    out.extend_from_slice(&item.work.folder_volume.to_le_bytes());
    out.extend_from_slice(&u32::try_from(item.work.folder.len()).unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(&item.work.folder);
    out.extend_from_slice(&u32::try_from(item.work.name.len()).unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(&item.work.name);
    out
}

/// The item of a sort record ([`encode`]), or `None` for a record that does not decode.
fn decode(record: &[u8]) -> Option<Item> {
    let mut fields = Fields { rest: record };
    let volume = unordered(word(fields.take(8)?));
    let place = unordered(word(fields.take(8)?));
    let id = unordered(word(fields.take(8)?));
    let mtime = i64::from_le_bytes(fields.array()?);
    let turns = fields.array::<1>()?[0];
    let content_gen = i64::from_le_bytes(fields.array()?);
    let size = u64::from_le_bytes(fields.array()?);
    let has_poster = fields.array::<1>()?[0] == 1;
    let poster = i64::from_le_bytes(fields.array()?);
    let seq = i64::from_le_bytes(fields.array()?);
    let folder_volume = u64::from_le_bytes(fields.array()?);
    let folder_len = usize::try_from(u32::from_le_bytes(fields.array()?)).ok()?;
    let folder: Box<[u8]> = fields.take(folder_len)?.into();
    let name_len = usize::try_from(u32::from_le_bytes(fields.array()?)).ok()?;
    let name: Box<[u8]> = fields.take(name_len)?.into();
    Some(Item {
        work: ThumbWork {
            id: FileId::new(id),
            folder_volume,
            folder,
            name,
            source: Source { mtime, turns: Turns::new(turns), content_gen },
            size,
            poster_ms: has_poster.then_some(poster),
            seq,
        },
        volume,
        place,
        page: None,
    })
}

/// A sort record's bytes, read from the front.
struct Fields<'a> {
    rest: &'a [u8],
}

impl<'a> Fields<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.rest.len() < n {
            return None;
        }
        let (head, rest) = self.rest.split_at(n);
        self.rest = rest;
        Some(head)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        <[u8; N]>::try_from(self.take(N)?).ok()
    }
}

/// Where a walk is: the volumes in order, the volume being read and the place and id read up to on it, and each volume's
/// resume point (where its walk last read to, or where it stopped).
struct Walker {
    catalog: Catalog,
    volumes: Vec<i64>,
    /// The roots the walk lists (D18): a page of a volume lists only the files under them.
    roots: Vec<RootId>,
    /// The index of the volume being read.
    at: usize,
    /// The last row read on the volume being read (`None`: from its start).
    after: Option<(i64, i64)>,
    /// Each volume's resume point, in `volumes`' order: its last row read, or its walk's start.
    resume: Vec<Option<(i64, i64)>>,
    /// The catalog rows the walk examined (each once: a page's rows are the ones after the last).
    examined: u64,
}

impl Walker {
    /// The next page of owed items: a page of rows of the volume being read, probed against the cache at `height`, or `None`
    /// when every volume has been read. A page may hold no owed item (all current), which is not the end.
    fn page(
        &mut self,
        cache: &ThumbCache,
        height: ThumbHeight,
        rows: usize,
        tallies: &FeedTallies,
    ) -> Result<Option<Vec<Item>>> {
        loop {
            let Some(&volume) = self.volumes.get(self.at) else {
                return Ok(None);
            };
            // A pulse per page of the walk.
            pg_span::tick();
            let read = {
                let mut step = tallies.walk_page.timer();
                let _named = pg_span::in_statement("thumbs.feed.walk_page");
                let read = self.catalog.thumb_walk_page(&self.roots, volume, self.after, rows)?;
                step.items(count_u64(read.len()));
                read
            };
            let Some(last) = read.last() else {
                // The volume is read: the next one starts at its own resume point.
                self.at += 1;
                self.after = self.resume.get(self.at).copied().flatten();
                continue;
            };
            let last = (last.place, last.id.get());
            // The page starts after the last row read (`after`, or the volume's start): an item of it is resumed from there.
            let page = self.after.unwrap_or(START);
            self.examined += u64::try_from(read.len()).unwrap_or(u64::MAX);
            self.after = Some(last);
            // One resume point per volume (`resume` is built with `volumes`): the volume being read has its slot.
            if let Some(slot) = self.resume.get_mut(self.at) {
                *slot = Some(last);
            }
            tallies.examined.add(None, count_u64(read.len()));
            let ids: Vec<FileId> = read.iter().map(|row| row.id).collect();
            let entries = {
                let mut step = tallies.entries.timer();
                step.items(count_u64(ids.len()));
                cache.entries_at(height, &ids).map_err(Error::CacheRead)?
            };
            let mut items = Vec::with_capacity(read.len());
            for (row, entry) in read.into_iter().zip(entries) {
                match entry {
                    Some(EntryRow::Current { mtime, rotation, content_gen, .. })
                        if mtime == row.mtime && rotation == i64::from(row.turns) && content_gen == row.content_gen =>
                    {
                        continue;
                    }
                    Some(EntryRow::Bad { file_id }) => {
                        if let Err(e) = cache.forget_height(file_id, height) {
                            pg_platform::diag::failure("forget_dropped", &e.to_string());
                        }
                    }
                    _ => {}
                }
                items.push(Item {
                    work: ThumbWork {
                        id: row.id,
                        folder_volume: row.folder_volume,
                        folder: row.folder,
                        name: row.name,
                        source: Source { mtime: row.mtime, turns: Turns::new(row.turns), content_gen: row.content_gen },
                        size: row.size,
                        poster_ms: row.poster_ms,
                        seq: row.seq,
                    },
                    volume,
                    place: row.place,
                    page: Some(page),
                });
            }
            return Ok(Some(items));
        }
    }
}

/// What a feed reads from: a walk, or the sorted changes (or the changes held in RAM, which are read all at once).
enum Reading {
    Walk(Box<Walker>),
    Changes(Stored),
}

/// The pass's feed (`pipeline::Feed`): its items in the order they are made. It reads a page ahead as it needs one, and
/// holds a batch back when the memo says the cache would reject it (see the module's docs).
pub(crate) struct Owed<'a> {
    cache: &'a ThumbCache,
    height: ThumbHeight,
    ctl: &'a Control,
    /// The pass's link: its stop request (no item after it), the first error (published here), and the resume points.
    shared: &'a Shared,
    walk: Option<Walker>,
    sorted: Option<Sorted<Reduce>>,
    /// Every item is read: nothing is left to read.
    finished: bool,
    /// Items read and not yet handed out, in order.
    ready: VecDeque<Item>,
    /// Items handed out so far.
    handed: usize,
    /// The handed count at which the next memo check is due (one per batch).
    memo_due: usize,
    /// The memo ended the feed: the cache rejected the next batch, so the pass stops as cache-full.
    memo_full: bool,
    /// The rows of a page.
    rows: usize,
    /// The feed's steps and counts, on the pass's span once it is given one ([`Owed::count_into`]).
    tallies: FeedTallies,
}

impl<'a> Owed<'a> {
    fn new(
        cache: &'a ThumbCache,
        height: ThumbHeight,
        ctl: &'a Control,
        shared: &'a Shared,
        reading: Reading,
        rows: usize,
    ) -> Owed<'a> {
        let (walk, sorted, finished, ready) = match reading {
            Reading::Walk(walker) => (Some(*walker), None, false, VecDeque::new()),
            Reading::Changes(Stored::Memory(items)) => (None, None, true, VecDeque::from(items)),
            Reading::Changes(Stored::Sorted(sorted)) => (None, Some(sorted), false, VecDeque::new()),
        };
        Owed {
            cache,
            height,
            ctl,
            shared,
            walk,
            sorted,
            finished,
            ready,
            handed: 0,
            memo_due: 0,
            memo_full: false,
            rows: rows.max(1),
            tallies: FeedTallies::new(&tracing::Span::none()),
        }
    }

    /// Counts the feed's steps and items into the pass's span (`span`, a tally scope).
    pub(crate) fn count_into(&mut self, span: &tracing::Span) {
        self.tallies = FeedTallies::new(span);
    }

    /// The catalog rows a walk has examined so far (a test's check that each row is read once).
    #[cfg(test)]
    pub(crate) fn rows_examined(&self) -> u64 {
        self.walk.as_ref().map_or(0, |walk| walk.examined)
    }

    /// Where each volume of a walk resumes, for a walk that did not finish: the place and id of its earliest item not yet
    /// handed out (that item's page start), else its last row read. Empty for the changes, whose list is read again.
    pub(crate) fn resume(&self) -> Vec<(i64, (i64, i64))> {
        let Some(walk) = self.walk.as_ref() else {
            return Vec::new();
        };
        walk.volumes
            .iter()
            .enumerate()
            .filter_map(|(index, &volume)| {
                let earliest = self.ready.iter().find(|item| item.volume == volume).and_then(|item| item.page);
                earliest.or_else(|| walk.resume.get(index).copied().flatten()).map(|at| (volume, at))
            })
            .collect()
    }

    /// Reads one page into `ready`: a page of the walk, or the next run of the sorted changes. Sets `finished` when there is
    /// nothing left to read.
    fn refill(&mut self) -> Result<()> {
        if let Some(walker) = self.walk.as_mut() {
            match walker.page(self.cache, self.height, self.rows, &self.tallies)? {
                Some(items) => {
                    self.ctl.raise_total(count_u64(items.len()));
                    self.ready.extend(items);
                }
                None => self.finished = true,
            }
        } else if let Some(sorted) = self.sorted.as_mut() {
            let mut step = self.tallies.sorted_read.timer();
            // A pulse per page read back from the sort.
            pg_span::tick();
            let mut read = 0;
            while read < self.rows {
                match sorted.next() {
                    Some(Ok(record)) => {
                        let item = decode(&record)
                            .ok_or_else(|| Error::Sort("a sorted record does not decode".to_string()))?;
                        self.ready.push_back(item);
                        read += 1;
                    }
                    Some(Err(e)) => return Err(sort_error(e)),
                    None => {
                        self.finished = true;
                        break;
                    }
                }
            }
            step.items(count_u64(read));
        } else {
            self.finished = true;
        }
        Ok(())
    }

    /// Reads pages until `ready` holds `at_least` items, or nothing is left to read.
    fn fill(&mut self, at_least: usize) -> Result<()> {
        while self.ready.len() < at_least && !self.finished {
            self.refill()?;
        }
        Ok(())
    }

    /// The next page, at most `want` items. At each batch boundary the batch is checked against the memo first: a batch the
    /// cache rejected in this state is not handed out, and the feed ends.
    fn read_page(&mut self, want: usize) -> Result<Option<Vec<Item>>> {
        if self.handed >= self.memo_due {
            self.fill(BATCH)?;
            self.memo_due = self.handed + BATCH;
            if !self.ready.is_empty() {
                let digest = batch_digest(self.ready.iter().take(BATCH).map(|item| (item.work.id, item.work.seq)));
                let matches = {
                    let _memo = self.tallies.memo.timer();
                    self.cache.full_memo_matches(digest).map_err(Error::CacheRead)?
                };
                if matches {
                    // The feed ends here: the pass stops as cache-full without decoding the batch the cache rejected.
                    tracing::info!(handed = count_u64(self.handed), "thumbs.memo_full");
                    self.memo_full = true;
                    self.shared.memo_full.store(true, AtomicOrdering::Relaxed);
                    self.ready.clear();
                    return Ok(None);
                }
            }
        }
        if self.ready.is_empty() {
            if self.finished {
                return Ok(None);
            }
            self.refill()?;
            if self.ready.is_empty() {
                // A page of nothing owed is not the end: the pipeline asks again.
                return Ok(Some(Vec::new()));
            }
        }
        let n = want.max(1).min(self.ready.len());
        self.handed += n;
        self.tallies.fed.add(None, count_u64(n));
        Ok(Some(self.ready.drain(..n).collect()))
    }
}

impl Owed<'_> {
    /// Publishes the feed's resume points to the pass (`Shared::resume`), as the feed stands now. The pass saves them when a
    /// walk ends short of its end: an item the pass stopped on resumes its page, and nothing before it is read again.
    fn publish(&self) {
        let resume = self.resume();
        *self.shared.resume.lock().unwrap_or_else(PoisonError::into_inner) = resume;
    }
}

impl Feed for Owed<'_> {
    type Item = Item;

    fn next_page(&mut self, want: usize) -> std::result::Result<Option<Vec<Item>>, FeedError> {
        if self.memo_full || self.shared.stop.load(AtomicOrdering::Relaxed) {
            self.publish();
            return Ok(None);
        }
        let page = self.read_page(want);
        self.publish();
        match page {
            Ok(page) => Ok(page),
            Err(e) => {
                let failed = JobFailed::other(e.to_string());
                *self.shared.error.lock().unwrap_or_else(PoisonError::into_inner) = Some(e);
                Err(failed)
            }
        }
    }

    fn volume(item: &Item) -> Option<u64> {
        Some(item.work.folder_volume)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use pg_catalog::fixture::{File, insert, state};
    use pg_jobs_testkit::Quiet;
    use pg_model::bytes::ByteUnits;
    use pg_model::cache::ThumbCap;
    use pg_model::ids::FolderId;
    use pg_model::versions::THUMBS_VERSION;
    use pg_testkit::run_folder;
    use pg_thumbcache::{Event, Thumb};

    use super::*;

    /// Where this module's tests write (`PG_TEST_DIR` when it is set).
    const SCRATCH: &str = "scratch_thumbs";

    /// The catalog in `dir`: four analyzed files, 1–3 present (3 turned once in the catalog), 4 missing.
    fn catalog_of_four(dir: &Path) -> Catalog {
        let c = Catalog::prepare(
            &dir.join("catalog.sqlite"),
            pg_catalog::Versions::current(),
            pg_platform::native::PATH_RULES,
        )
        .unwrap();
        state::add_scan(&c, 1, "D:\\p").unwrap();
        state::add_folder(&c, 1, "D:\\p").unwrap();
        // The library folder the files are in (the folder row above is its own): the roots the work lists read (D18).
        assert!(c.add_root(&pg_catalog::fixture::location(pg_platform::native::PATH_RULES, "D:\\p").unwrap()).unwrap());
        insert(
            &c,
            &[
                File { file_ref: 30, ..File::new(FileId::new(1), FolderId::new(1), "a.jpg", 1, 5) },
                File { file_ref: 10, ..File::new(FileId::new(2), FolderId::new(1), "b.jpg", 1, 5) },
                File {
                    file_ref: 20,
                    turns: Turns::new(1),
                    ..File::new(FileId::new(3), FolderId::new(1), "c.jpg", 1, 5)
                },
                File { file_ref: 40, missing: true, ..File::new(FileId::new(4), FolderId::new(1), "d.jpg", 1, 5) },
            ],
        )
        .unwrap();
        // The walk reads the volumes the roots are on.
        state::files_on_their_folders_volume(&c).unwrap();
        state::stub_analysis_of_all(&c).unwrap();
        c
    }

    /// The cache of `c` in `dir` (`thumbs.sqlite`), of `cap` bytes, with its events watched: an event the test doesn't
    /// expect fails it.
    fn cache_of(dir: &Path, c: &Catalog, cap: i64) -> (ThumbCache, Quiet<Event>) {
        let (events, watch) = Quiet::bus();
        let cache = ThumbCache::open(
            &dir.join("thumbs.sqlite"),
            &c.catalog_id().unwrap(),
            ThumbCap::from_bytes(cap),
            THUMBS_VERSION,
            events,
        )
        .unwrap();
        (cache, watch)
    }

    /// Beyond a page the malformed entries go to the sort, and each comes back once, in order.
    #[test]
    fn the_malformed_entries_beyond_a_page_are_spilled_and_come_back_in_order() {
        let dir = pg_testkit::run_folder(SCRATCH, "bad-spill").unwrap();
        let mut bad = Bad::new(dir, 2);
        for id in [9_i64, 3, 7, 3, 1] {
            bad.push(FileId::new(id)).unwrap();
        }
        let mut got = Vec::new();
        bad.each(|file| got.push(file.get())).unwrap();
        assert_eq!(got, vec![1, 3, 3, 7, 9]);
    }

    /// A thumbnail of `bytes` bytes for file `file_id` at `height` px, as of `mtime` (the file never written: its first
    /// content generation).
    fn thumb(file_id: i64, height: u32, mtime: i64, bytes: usize) -> Thumb {
        Thumb {
            file_id: FileId::new(file_id),
            height: ThumbHeight::new(height).expect("a height the cache holds"),
            source: Source { mtime, turns: Turns::new(0), content_gen: 1 },
            data: vec![file_id.to_le_bytes()[0]; bytes],
        }
    }

    /// Every root of `c`: the roots the tests' work lists are given, as the caller would pass them.
    fn every_root(c: &Catalog) -> Vec<RootId> {
        c.roots().unwrap().iter().map(|root| root.id).collect()
    }

    /// The pass's work at `height` over every root, read at `rows` a page, drained: its items in order, and its snapshot.
    fn listed_at(cache: &ThumbCache, c: &Catalog, height: ThumbHeight, rows: usize) -> (Vec<Item>, Snapshot) {
        let shared = Shared::default();
        let ctl = Control::new();
        let mut pending = work(cache, c, height, &every_root(c), &shared, &ctl, rows).unwrap();
        let items = drain(&mut pending.feed);
        (items, pending.snapshot)
    }

    /// Every item of a feed, read to its end.
    fn drain(feed: &mut Owed<'_>) -> Vec<Item> {
        let mut items = Vec::new();
        while let Some(page) = feed.next_page(3).unwrap() {
            items.extend(page);
        }
        items
    }

    /// The ids of the items, in their order.
    fn ids(items: &[Item]) -> Vec<i64> {
        items.iter().map(|item| item.work.id.get()).collect()
    }

    /// Thumbnails of `bytes` bytes for the items `which` picks, as a pass makes them.
    fn made(items: &[Item], height: u32, which: impl Fn(&Item) -> bool, bytes: usize) -> Vec<Thumb> {
        let height = ThumbHeight::new(height).expect("a height the cache holds");
        items
            .iter()
            .filter(|item| which(item))
            .map(|item| Thumb { file_id: item.work.id, height, source: item.work.source, data: vec![0; bytes] })
            .collect()
    }

    /// A made thumbnail is not listed, a changed one is, and a missing file is not listed at all.
    #[test]
    fn a_made_thumbnail_is_not_listed_and_a_missing_file_is_not_listed_at_all() {
        let dir = run_folder(SCRATCH, "pending-made").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, i64::GIB);
        // File 1 is current at 100 px; file 3 was turned since its thumbnail; file 4 is missing.
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10), thumb(3, 100, 5, 10)], None).unwrap());
        let (items, snapshot) = listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE);
        // In on-disk order (file_ref), as a walk reads a volume.
        assert_eq!(ids(&items), vec![2, 3]);
        assert!(!snapshot.since_checked);
        assert_eq!(listed_at(&cache, &c, ThumbHeight::of::<200>(), PAGE).0.len(), 3);
    }

    /// Once a pass is complete, the next one lists only the files changed since its snapshot, and a catalog behind the
    /// cache (restored from a copy) lists every file again.
    #[test]
    fn a_complete_pass_is_where_the_next_one_starts() {
        let dir = run_folder(SCRATCH, "pending-watermark").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, i64::GIB);
        let (first, first_snapshot) = listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE);
        assert_eq!(ids(&first), vec![2, 3, 1]);
        // Done, but file 2 couldn't be made: it stays in the work.
        assert!(
            cache
                .put_batch(&mut made(&first, 100, |w| w.work.id != FileId::new(2), 10), Some(ThumbHeight::of::<100>()))
                .unwrap()
        );
        let failed = first.iter().find(|w| w.work.id == FileId::new(2)).unwrap().work.seq;
        cache.checked(&first_snapshot, Some(failed)).unwrap();
        let (second, second_snapshot) = listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE);
        assert!(second_snapshot.since_checked);
        assert_eq!(ids(&second), vec![2]);
        cache.checked(&second_snapshot, None).unwrap();
        let (third, third_snapshot) = listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE);
        assert!(third_snapshot.since_checked && third.is_empty(), "{:?}", ids(&third));
        // A change in the catalog after it: only that file. (The analysis follows, as a metadata write's does.)
        state::change_mtime(&c, FileId::new(1), 6).unwrap();
        assert_eq!(ids(&listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE).0), vec![1]);
        // A catalog behind the cache (restored from a copy): every file again.
        state::set_meta_seq(&c, 1).unwrap();
        let (behind, behind_snapshot) = listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE);
        assert!(!behind_snapshot.since_checked);
        assert_eq!(ids(&behind), vec![2, 1]);
    }

    /// A height's entry dropped on its own (a thumbnail that doesn't decode): its file is listed again, with the height
    /// looked at whole, and the other files' entries stay.
    #[test]
    fn forgetting_a_height_makes_its_file_pending_again() {
        let dir = run_folder(SCRATCH, "pending-forget-height").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, 1_000_000);
        let (pass, pass_snapshot) = listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE);
        assert!(cache.put_batch(&mut made(&pass, 100, |_| true, 95), Some(ThumbHeight::of::<100>())).unwrap());
        cache.checked(&pass_snapshot, None).unwrap();
        assert!(listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE).0.is_empty());
        let file = pass[0].work.id;
        cache.forget_height(file, ThumbHeight::of::<100>()).unwrap();
        let (after, after_snapshot) = listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE);
        assert!(!after_snapshot.since_checked, "the height is looked at whole");
        assert_eq!(ids(&after), vec![file.get()]);
    }

    /// An entry that doesn't read is made again (section 10, D8), whichever read finds it: the grid's (its JPEG is no blob,
    /// which no pass looks at) after a complete pass, whose checkpoint the file is behind; or the pass's own, as a walk
    /// probes it or as the changes stream past it (its time is no number).
    #[test]
    fn an_entry_that_doesnt_read_makes_its_file_pending_again() {
        let height = ThumbHeight::of::<100>();
        let checked = |name: &str| {
            let dir = run_folder(SCRATCH, name).unwrap();
            let c = catalog_of_four(&dir);
            let (cache, quiet) = cache_of(&dir, &c, 1_000_000);
            let (pass, snapshot) = listed_at(&cache, &c, height, PAGE);
            assert!(cache.put_batch(&mut made(&pass, 100, |_| true, 95), Some(height)).unwrap());
            cache.checked(&snapshot, None).unwrap();
            assert!(listed_at(&cache, &c, height, PAGE).0.is_empty());
            (dir, c, cache, quiet)
        };
        let file = FileId::new(1);

        let (dir, c, cache, _quiet) = checked("pending-bad-jpeg");
        assert_eq!(pg_thumbcache::fault::spoil_jpegs(&dir.join("thumbs.sqlite"), 1).unwrap(), 1);
        assert!(listed_at(&cache, &c, height, PAGE).0.is_empty(), "no pass reads a JPEG");
        let source = Source { mtime: 5, turns: Turns::new(0), content_gen: 1 };
        assert!(cache.get_nearest_into(file, height, source, &mut Vec::new()).unwrap().is_none(), "a miss");
        let (after, snapshot) = listed_at(&cache, &c, height, PAGE);
        assert!(!snapshot.since_checked, "the height is looked at whole");
        assert_eq!(ids(&after), vec![1], "and only the file whose entry was dropped is listed");

        // A walk: a catalog behind the cache looks at the height whole, and probes each file's entry.
        let (dir, c, cache, _quiet) = checked("pending-bad-time-walk");
        assert_eq!(pg_thumbcache::fault::spoil_times(&dir.join("thumbs.sqlite"), 1).unwrap(), 1);
        state::set_meta_seq(&c, 1).unwrap();
        let (walked, snapshot) = listed_at(&cache, &c, height, PAGE);
        assert!(!snapshot.since_checked);
        assert_eq!(ids(&walked), vec![1]);
        assert_eq!(cache.entries_at(height, &[file]).unwrap(), vec![None], "the entry is dropped");

        // The changes since the checkpoint: the file changed, and its entry streams past the merge.
        let (dir, c, cache, _quiet) = checked("pending-bad-time-changes");
        assert_eq!(pg_thumbcache::fault::spoil_times(&dir.join("thumbs.sqlite"), 1).unwrap(), 1);
        state::change_mtime(&c, file, 6).unwrap();
        let (changed, snapshot) = listed_at(&cache, &c, height, PAGE);
        assert!(snapshot.since_checked);
        assert_eq!(ids(&changed), vec![1]);
        assert_eq!(cache.entries_at(height, &[file]).unwrap(), vec![None], "the entry is dropped");
    }

    /// A new thumbnailer (`thumbs_version`) looks at every file again, once: the files that failed under the old one are
    /// behind the checkpoint. The same version again changes nothing.
    #[test]
    fn a_new_thumbnailer_forgets_how_far_each_height_was_checked() {
        let dir = run_folder(SCRATCH, "pending-thumbs-version").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, i64::GIB);
        let (_, pass_snapshot) = listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE);
        cache.checked(&pass_snapshot, None).unwrap();
        drop(cache);
        let reopen = |version: i64| {
            let (events, watch) = Quiet::bus();
            let cache =
                ThumbCache::open(&dir.join("thumbs.sqlite"), &c.catalog_id().unwrap(), None, version, events).unwrap();
            (cache, watch)
        };
        let (same, _same_watch) = reopen(THUMBS_VERSION);
        assert!(listed_at(&same, &c, ThumbHeight::of::<100>(), PAGE).1.since_checked);
        drop(same);
        let (newer, _newer_watch) = reopen(THUMBS_VERSION + 1);
        let (_, after_snapshot) = listed_at(&newer, &c, ThumbHeight::of::<100>(), PAGE);
        assert!(!after_snapshot.since_checked);
        newer.checked(&after_snapshot, None).unwrap();
        drop(newer);
        let (again, _again_watch) = reopen(THUMBS_VERSION + 1);
        assert!(listed_at(&again, &c, ThumbHeight::of::<100>(), PAGE).1.since_checked, "forgotten once");
    }

    /// Evicting entries of a height forgets how far it was checked, and a pass that was evicted under is not stored.
    #[test]
    fn eviction_forgets_how_far_a_height_was_checked() {
        let dir = run_folder(SCRATCH, "pending-evict").unwrap();
        let c = catalog_of_four(&dir);
        // Room for three of these.
        let (cache, _quiet) = cache_of(&dir, &c, 300);
        let (pass, pass_snapshot) = listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE);
        assert!(cache.put_batch(&mut made(&pass, 100, |_| true, 95), Some(ThumbHeight::of::<100>())).unwrap());
        cache.checked(&pass_snapshot, None).unwrap();
        assert!(listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE).1.since_checked);
        // Another height's pass evicts from this one: it is looked at whole again.
        assert!(cache.put_batch(&mut vec![thumb(1, 200, 5, 95)], Some(ThumbHeight::of::<200>())).unwrap());
        let (after, after_snapshot) = listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE);
        assert!(!after_snapshot.since_checked);
        assert_eq!(after.len(), 1, "the evicted file");
        // Evicted while a pass ran: that pass's watermark isn't stored.
        let shared = Shared::default();
        let ctl = Control::new();
        let during = work(&cache, &c, ThumbHeight::of::<100>(), &every_root(&c), &shared, &ctl, PAGE).unwrap();
        cache.put(thumb(9, 300, 5, 290));
        cache.flush();
        cache.checked(&during.snapshot, None).unwrap();
        assert!(!listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE).1.since_checked);
    }

    /// Today's merge, as the oracle of the feed's order and membership: the candidates (since `since`, or all of them) in id
    /// order, merged with the cache's entries at `height` in id order, the owed ones sorted by (volume, place, id).
    fn merge_oracle(cache: &ThumbCache, c: &Catalog, height: ThumbHeight, since: Option<i64>) -> Vec<i64> {
        let roots = every_root(c);
        let mut owed: Vec<(i64, i64, i64)> = Vec::new();
        let read = cache
            .with_entries(height, |next| {
                let mut entry = next().unwrap();
                c.thumb_candidates(&roots, since, &mut |candidate| {
                    while let Some(e) = entry
                        && e.file_id() < candidate.id
                    {
                        entry = next().unwrap();
                    }
                    let current = matches!(
                        entry,
                        Some(EntryRow::Current { file_id, mtime, rotation, content_gen })
                            if file_id == candidate.id
                                && mtime == candidate.mtime
                                && rotation == i64::from(candidate.turns)
                                && content_gen == candidate.content_gen
                    );
                    if !current {
                        owed.push((candidate.volume, candidate.file_ref & PLACE_MASK, candidate.id.get()));
                    }
                    ControlFlow::Continue(())
                })
                .unwrap()
            })
            .unwrap();
        // The read is since the checkpoint exactly when one is given (its change number is the catalog's own).
        assert_eq!(read.since_checked, since.is_some(), "the read is since the checkpoint, when there is one");
        owed.sort();
        owed.into_iter().map(|(_, _, id)| id).collect()
    }

    /// The walk and the changes are today's merge: with no checkpoint, the walk lists the owed files in the order the merge
    /// sorts them (volume, then place, then id), at any page size. With a checkpoint, the changes list what the merge lists
    /// since it, in the same order, at any page size.
    #[test]
    fn the_walk_and_the_changes_are_todays_merge_at_any_page_size() {
        let dir = run_folder(SCRATCH, "pending-differential").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, i64::GIB);
        let height = ThumbHeight::of::<100>();
        let (whole, snapshot) = listed_at(&cache, &c, height, PAGE);
        assert_eq!(ids(&whole), vec![2, 3, 1], "file_ref order: 10, 20, 30");
        assert_eq!(ids(&whole), merge_oracle(&cache, &c, height, None), "the merge, with no checkpoint");
        for rows in [1, 2, 3] {
            assert_eq!(ids(&listed_at(&cache, &c, height, rows).0), ids(&whole), "a walk of {rows} rows per page");
        }
        // A thumbnail made for file 3 (current): the walk leaves it out, at any page size.
        assert!(cache.put_batch(&mut made(&whole, 100, |w| w.work.id == FileId::new(3), 10), Some(height)).unwrap());
        for rows in [1, 2, PAGE] {
            assert_eq!(ids(&listed_at(&cache, &c, height, rows).0), vec![2, 1], "the walk at {rows} rows per page");
        }
        // With a checkpoint: nothing changed, so nothing is owed; after a change, the changed file alone, at any page size,
        // as the merge lists it since the checkpoint.
        cache.checked(&snapshot, None).unwrap();
        state::change_mtime(&c, FileId::new(1), 6).unwrap();
        let since = snapshot.seq;
        assert_eq!(merge_oracle(&cache, &c, height, Some(since)), vec![1], "the merge since the checkpoint");
        for rows in [1, PAGE] {
            assert_eq!(ids(&listed_at(&cache, &c, height, rows).0), vec![1], "the changes at {rows} rows per page");
        }
    }

    /// A walk that stops resumes after the last item it made, not from its start: the files it made are not listed again,
    /// and the files it did not reach are. A walk that completes leaves nothing to resume.
    #[test]
    fn a_stopped_walk_resumes_where_it_stopped() {
        let dir = run_folder(SCRATCH, "pending-walk-resume").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, i64::GIB);
        let height = ThumbHeight::of::<100>();
        let shared = Shared::default();
        let ctl = Control::new();
        let mut pass = work(&cache, &c, height, &every_root(&c), &shared, &ctl, 1).unwrap();
        // One page of one row: file 2 (the first in place order), made; then the pass stops.
        let first = pass.feed.next_page(1).unwrap().unwrap();
        assert_eq!(ids(&first), vec![2]);
        assert!(cache.put_batch(&mut made(&first, 100, |_| true, 10), Some(height)).unwrap());
        let resume = pass.feed.resume();
        assert_eq!(resume.len(), 1, "the one volume resumes");
        let key = key_of(resume[0].1.0, resume[0].1.1);
        cache.save_walks(&pass.snapshot, &[(resume[0].0, key)]).unwrap();
        cache.flush();
        drop(pass);
        let (rest, rest_snapshot) = listed_at(&cache, &c, height, 1);
        assert_eq!(ids(&rest), vec![3, 1], "file 2 is not listed again");
        assert!(!rest_snapshot.since_checked, "a walk that did not finish is not a checkpoint");
    }

    /// An eviction deletes the height's walks along with its checkpoints, so the next pass walks each file once from the start.
    #[test]
    fn an_eviction_reset_walks_once() {
        let dir = run_folder(SCRATCH, "pending-evict-walks").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, 300);
        let height = ThumbHeight::of::<100>();
        // A pass makes the files, and completes its round: the checkpoint is at the height.
        let (pass, snapshot) = listed_at(&cache, &c, height, PAGE);
        assert!(cache.put_batch(&mut made(&pass, 100, |_| true, 95), Some(height)).unwrap());
        cache.checked(&snapshot, None).unwrap();
        // Another height's pass evicts from this one: its checkpoints (and any walk) are gone, so the next pass walks every
        // present file, once, from the start.
        assert!(cache.put_batch(&mut vec![thumb(1, 200, 5, 95)], Some(ThumbHeight::of::<200>())).unwrap());
        let shared = Shared::default();
        let ctl = Control::new();
        let mut once = work(&cache, &c, height, &every_root(&c), &shared, &ctl, PAGE).unwrap();
        assert!(!once.snapshot.since_checked, "the height is looked at whole");
        let walked = drain(&mut once.feed);
        assert_eq!(ids(&walked), merge_oracle(&cache, &c, height, None), "the walk after the eviction is the merge");
        assert_eq!(once.feed.rows_examined(), 3, "each present file is read once, from the start");
    }

    /// A stop after every page still advances: each resumed walk reads at least one new row, so the walk ends.
    #[test]
    fn a_stop_after_every_page_still_advances() {
        let dir = run_folder(SCRATCH, "pending-stop-every-page").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, i64::GIB);
        let height = ThumbHeight::of::<100>();
        let mut rounds = 0;
        let mut seen = Vec::new();
        loop {
            rounds += 1;
            assert!(rounds <= 10, "the walk does not end");
            let shared = Shared::default();
            let ctl = Control::new();
            let mut pass = work(&cache, &c, height, &every_root(&c), &shared, &ctl, 1).unwrap();
            let page = pass.feed.next_page(1).unwrap();
            let Some(page) = page else { break };
            seen.extend(ids(&page));
            if page.is_empty() {
                break;
            }
            let resume = pass.feed.resume();
            if let Some(&(volume, at)) = resume.first() {
                cache.save_walks(&pass.snapshot, &[(volume, key_of(at.0, at.1))]).unwrap();
            }
            cache.flush();
        }
        assert!(seen.len() <= 3, "{seen:?}");
    }

    /// The memo: a batch the cache rejected for want of room, in a state, is not decoded again in that state. The memo is
    /// matched by the batch's digest and the cache's state, so a changed cache (or another batch) is decoded again.
    #[test]
    fn a_memoized_rejection_is_matched_by_the_batch_and_the_state() {
        let dir = run_folder(SCRATCH, "pending-memo").unwrap();
        let c = catalog_of_four(&dir);
        let (cache, _quiet) = cache_of(&dir, &c, 300);
        let (items, _) = listed_at(&cache, &c, ThumbHeight::of::<100>(), PAGE);
        let digest = batch_digest(items.iter().map(|item| (item.work.id, item.work.seq)));
        assert!(!cache.full_memo_matches(digest).unwrap());
        cache.record_full(digest).unwrap();
        assert!(cache.full_memo_matches(digest).unwrap(), "the same batch in the same state");
        assert!(!cache.full_memo_matches(digest ^ 1).unwrap(), "another batch");
        cache.put(thumb(9, 300, 5, 10));
        cache.flush();
        assert!(!cache.full_memo_matches(digest).unwrap(), "the cache changed");
    }

    /// The sort record round-trips every field of an item, a video's poster time included.
    #[test]
    fn a_sort_record_decodes_to_what_was_encoded() {
        let item = Item {
            work: ThumbWork {
                id: FileId::new(7),
                folder_volume: 0xDEAD_BEEF_0000_0001,
                folder: Box::from(&b"photos"[..]),
                name: Box::from(&b"clip.mp4"[..]),
                source: Source { mtime: -3, turns: Turns::new(2), content_gen: 5 },
                size: 123_456,
                poster_ms: Some(1500),
                seq: 42,
            },
            volume: -9,
            place: 0xFFFF_FFFF_FFFF,
            page: None,
        };
        let back = decode(&encode(&item)).expect("it decodes");
        assert_eq!(back.work.id, item.work.id);
        assert_eq!(back.work.folder_volume, item.work.folder_volume);
        assert_eq!(back.work.folder, item.work.folder);
        assert_eq!(back.work.name, item.work.name);
        assert_eq!(back.work.source, item.work.source);
        assert_eq!((back.work.size, back.work.poster_ms, back.work.seq), (123_456, Some(1500), 42));
        assert_eq!((back.volume, back.place), (-9, 0xFFFF_FFFF_FFFF));
        assert!(decode(&encode(&item)[..10]).is_none(), "a truncated record does not decode");
    }

    /// A walk key orders as its (place, id) pair does, and reads back.
    #[test]
    fn a_walk_key_orders_as_its_place_and_id_do() {
        let pairs = [(i64::MIN, i64::MIN), (-1, 5), (0, 0), (0, 1), (1, -1), (1, 0), (i64::MAX, i64::MAX)];
        for window in pairs.windows(2) {
            let (a, b) = (key_of(window[0].0, window[0].1), key_of(window[1].0, window[1].1));
            assert!(a < b, "{window:?}");
        }
        for &(place, id) in &pairs {
            assert_eq!(key_parts(&key_of(place, id)), (place, id));
        }
    }
}
