//! Grid thumbnails: made after the import by a background task, and on demand, at whatever height the
//! grid uses right now. The height is a runtime value, never a stored setting: the cache is keyed by
//! (file, height), so changing it only means new entries, and old heights age out.
//!
//! The cache is a separate SQLite file (one packed file instead of millions of loose ones), capped in bytes. The
//! cap is kept in the file, so every process that writes it (the app, `pg-driver run`) keeps it to the same one;
//! `open` changes it when asked. The background task fills it up to the cap and may evict other heights to make
//! room for the current one; on-demand requests evict the least recently used entries of any height.
//!
//! The layout keeps every scan off the pixels: the entries (a few dozen bytes each) and the
//! JPEGs are separate tables, so the entries pack densely while the JPEGs stay in their own pages, and the totals
//! (the whole cache, each height, and each chunk of 65,536 ids) are kept by triggers, so nothing ever sums the entries.
//! Opening reads the totals, not the entries, and costs the same at any size. The totals are checked against the entries
//! at most once a day (`HEAL_INTERVAL`): an open that finds the check due queues it, and the writer runs it in chunks
//! between its ops (`maintenance::heal_chunk`). The totals are right for every connection and process that writes the
//! file (the app, `pg-driver run`).
//!
//! Reads take no lock: each thread reads through its own connection (WAL readers never wait for the writer).
//! Writes go through one writer per cache (a `Service`), in IMMEDIATE transactions: an on-demand thumbnail is handed
//! to it and shown at once, whatever the write does. What fails there has no caller to return to: it is published as
//! an [`Event`] on the bus the cache was opened with.
//!
//! The background task doesn't look at every file each round. The catalog numbers its changes (`files.seq`), and
//! a pass that went through every file at a height stores how far it looked (`checked`): the next pass at that
//! height reads only the files changed since. Evicting entries at a height forgets that, and so does a cache
//! started over: the next pass looks at every file again. A cache belongs to one catalog (`meta.catalog_id`, the
//! catalog's): opened for another one (rebuilt, so its file ids mean other files), it starts over.

#![forbid(unsafe_code)]

mod config;
mod error;
mod maintenance;
mod reader;
mod schema;
mod types;
mod writer;

/// Where the tests of the crates that fill the cache ask it to refuse its stores (the `fault` feature): the cache's
/// file gets a trigger that aborts every thumbnail write, as a full disk or a locked file would.
#[cfg(feature = "fault")]
pub mod fault;

pub use error::{Error, Result};

pub use config::{MAX_DEFAULT_CAP_BYTES, default_cap_bytes};
pub use maintenance::Drift;
pub use types::{
    CacheState, Effect, EntryRow, Event, FORMAT_JPEG, Made, Marks, Snapshot, Source, Thumb, ThumbWork, Usage, Walk,
    WalkKey,
};

use std::path::{Path, PathBuf};

use pg_model::cache::ThumbCap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant};

use pg_jobs::events::Bus;
use pg_jobs::service::Service;
use pg_model::ids::FileId;
use pg_model::size::ThumbHeight;
use pg_span::Class as Step;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::config::TOUCH_AGE;
use crate::error::is_value;
use crate::reader::ReaderPool;
use crate::schema::{OpenedWriter, hold_shared, open_writer};
use crate::writer::{Inbox, Op, Store, write_loop};

#[cfg(test)]
use crate::maintenance::SHRINK_ABOVE_PAGES;
#[cfg(test)]
use crate::schema::APPLICATION_ID;
#[cfg(test)]
use pg_model::turns::Turns;
use pg_platform::clock::unix_now;

/// The thumbnail cache. Without a file (it couldn't be opened, `disabled`), nothing is kept: thumbnails are made
/// every time they are shown. Suspended (the user turned the cache off), it keeps nothing new and serves nothing
/// either, but the file stays open and consistent: its rows still follow files (`retag`, `forget`), and turning it
/// back on serves what it held.
///
/// A cache may be handed out before its file is open ([`ThumbCache::opening`], then [`ThumbCache::fill`] on another
/// thread). Until then it serves and keeps nothing, as a disabled one, and [`ThumbCache::is_opening`] says so: work that
/// would be wasted without the file (a thumbnail pass) waits for it. What the rows miss meanwhile is harmless: an entry
/// made from another content is never served (its source differs), and an entry of a deleted file is dropped by the sweep
/// that its owner makes once the file is open.
pub struct ThumbCache {
    /// The open file. Unset while it is being opened; `None` when there is none.
    store: OnceLock<Option<Store>>,
    /// The cache file's path, as `open` was given it (`None` when disabled): [`ThumbCache::path`].
    path: Option<PathBuf>,
    /// When the cache was made: what a read waits for an opening file from ([`OPENING_WAIT`]).
    made_at: Instant,
    /// Woken when the file is open, or is not going to be (`store` is set), and at a close.
    settled: (Mutex<()>, Condvar),
    /// [`ThumbCache::close`] was called.
    closed: AtomicBool,
    suspended: AtomicBool,
    /// The bus the cache's events go to (the reads' events here; the writer's on its own thread). `None` when disabled,
    /// and taken by [`ThumbCache::close`]: a cache that is closed holds no bus, so the bus's subscribers see it end.
    events: Mutex<Option<Arc<Bus<Event>>>>,
    /// Whether the last read ([`ThumbCache::show_nearest_into`]) failed: its failure is told once, and the next good read
    /// says it is over.
    read_failing: AtomicBool,
}

/// How long after the cache was made a read on demand still waits for its file to be open. Opening a good file takes a few
/// milliseconds, and making the first screen's thumbnails from the originals takes far longer; a file that is not open by
/// then is held up, and the thumbnails are made.
const OPENING_WAIT: Duration = Duration::from_secs(1);

/// The part of the nearest-thumbnail query that picks the entry, which `get_nearest_into` and `nearest_height` share (each
/// selects its own columns): the file's entries made from the source, with their JPEG (`EXISTS`: an entry without its
/// JPEG is no entry), the one whose height is the smallest at least `?2`, else the largest below it.
macro_rules! nearest_from {
    () => {
        "FROM entries e WHERE e.file_id = ?1 AND e.mtime = ?3 AND e.rotation = ?4 AND e.content_gen = ?5
         AND EXISTS (SELECT 1 FROM data WHERE id = e.id)
         ORDER BY e.height < ?2, abs(e.height - ?2), e.height LIMIT 1"
    };
}

/// The height an entry is stored at, as `read` from its row: `None` for a value that is no height (one the column's type
/// can't give, or one out of the schema's CHECK), which is the row's failure and not the read's (section 10, D8). Any
/// other error is the read's.
fn stored_height(read: rusqlite::Result<u32>) -> rusqlite::Result<Option<ThumbHeight>> {
    match read {
        Ok(height) => Ok(ThumbHeight::new(height)),
        Err(e) if is_value(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// A caller's wait on the writer's answer to a store (`ThumbCache::put_batch`): a nested step of the caller's thread, one
/// class per op, so a pass's time shows how long it waited on the cache and for what. Items: none (the count is the calls).
const WAIT_PUT: Step = Step::nested("thumbcache.call.wait.put");
/// A wait on a retag.
const WAIT_RETAG: Step = Step::nested("thumbcache.call.wait.retag");
/// A wait on a file's thumbnails forgotten.
const WAIT_FORGET: Step = Step::nested("thumbcache.call.wait.forget");
/// A wait on many files' thumbnails forgotten.
const WAIT_FORGET_MANY: Step = Step::nested("thumbcache.call.wait.forget_many");
/// A wait on one height's thumbnail forgotten.
const WAIT_FORGET_HEIGHT: Step = Step::nested("thumbcache.call.wait.forget_height");
/// A wait on a rejected batch's memo stored.
const WAIT_RECORD_FULL: Step = Step::nested("thumbcache.call.wait.record_full");
/// A wait on a pass's walks stored.
const WAIT_WALKS: Step = Step::nested("thumbcache.call.wait.walks");
/// A wait on a pass's checkpoint stored.
const WAIT_CHECKED: Step = Step::nested("thumbcache.call.wait.checked");
/// A wait on a pass of shrinking.
const WAIT_SHRINK: Step = Step::nested("thumbcache.call.wait.shrink");
/// A wait on a flush of what was handed to the writer.
const WAIT_FLUSH: Step = Step::nested("thumbcache.call.wait.flush");

/// A height's entries in file-id order, for the thumbs pass's merge (`with_entries`): served by `entries_height`.
const ENTRIES_OF_HEIGHT: &str =
    "SELECT file_id, mtime, rotation, content_gen FROM entries WHERE height = ?1 ORDER BY file_id";

impl ThumbCache {
    /// Open (or create) the cache in the catalog folder `dir` for the catalog `catalog_id` (`Catalog::catalog_id`)
    /// and start its writer. A cache of another catalog is made anew (its cap kept): the old file is moved aside and deleted
    /// once the new one is open ([`ThumbCache::remove_stale`]). One another process has open can't be, and fails (as does
    /// a writer thread that can't be spawned). With `cap_bytes`, that is the
    /// cache's cap from now on, for every process (one far over it comes down at the next write); without, the cap
    /// stays as it is ([`default_cap_bytes`] for a new cache). The totals are checked against the entries once a day
    /// (`HEAL_INTERVAL`): an open that finds the check due queues it, and the writer runs it in chunks between its other
    /// work, so the open itself reads no entries. A fix is published on `events` when the writer makes it (an
    /// [`Event::TotalsFixed`]): subscribe first. A file SQLite finds damaged, or that is not a database at all, is moved
    /// aside to `thumbs.sqlite.bad` and made anew (an [`Event::StartedOver`] says so): damage in the file's header or
    /// layout is found here. Damage in the entries' pages is found by the check, which stops for this run and records
    /// the damage in the file (`meta.damaged`): the file is open, so it is not moved aside by the check, but the next
    /// open reads the record and moves the file aside as it does damage found at an open. Any other failure of the check
    /// is tried again at the next open. No check reads a JPEG's bytes: a thumbnail that doesn't decode is found by the
    /// reader.
    /// `thumbs_version` is the thumbnailer's (`pg_model::versions::THUMBS_VERSION`): a file whose mark is
    /// another forgets how far each height was checked, so the next passes look at every file again.
    pub fn open(
        path: &Path,
        catalog_id: &str,
        cap: Option<ThumbCap>,
        thumbs_version: i64,
        events: Arc<Bus<Event>>,
    ) -> Result<ThumbCache> {
        let cache = ThumbCache::opening(path);
        cache.fill(catalog_id, cap, thumbs_version, events)?;
        ThumbCache::remove_stale(&ThumbCache::stale_files(path));
        Ok(cache)
    }

    /// The cache of the file at `path`, which is not open yet: [`ThumbCache::fill`] opens it.
    pub fn opening(path: &Path) -> ThumbCache {
        ThumbCache {
            store: OnceLock::new(),
            path: Some(path.to_path_buf()),
            made_at: Instant::now(),
            settled: (Mutex::new(()), Condvar::new()),
            closed: AtomicBool::new(false),
            suspended: AtomicBool::new(false),
            events: Mutex::new(None),
            read_failing: AtomicBool::new(false),
        }
    }

    /// Opens the file of a cache made by [`ThumbCache::opening`], as [`ThumbCache::open`] does, and serves it from then on.
    /// It waits for another process that holds the file's lock, however long that takes; a close ends the wait. A failure
    /// leaves the cache as a disabled one. The file a start over moved aside is the caller's to delete, when it likes
    /// ([`ThumbCache::remove_stale`]). Called once; a cache whose file is settled is refused.
    pub fn fill(
        &self,
        catalog_id: &str,
        cap: Option<ThumbCap>,
        thumbs_version: i64,
        events: Arc<Bus<Event>>,
    ) -> Result<()> {
        let path = match &self.path {
            Some(path) if self.is_opening() => path,
            _ => return Err(Error::invalid("thumbnail cache already opened")),
        };
        let opened = self.open_store(path, catalog_id, cap, thumbs_version, events);
        let (store, result) = match opened {
            Ok((store, heal_due)) => (Some(store), Ok(heal_due)),
            Err(e) => (None, Err(e)),
        };
        let unused = self.store.set(store).is_err();
        {
            let _settled = self.settled.0.lock().unwrap_or_else(PoisonError::into_inner);
            self.settled.1.notify_all();
        }
        let heal_due = result?;
        if unused {
            // Two fills at once: the first one's file is served.
            return Err(Error::invalid("thumbnail cache already opened"));
        }
        // What the cache runs with, once per open (C14): its cap and totals as the file has them, and its limits.
        let cap_now = self.cap().unwrap_or(-1);
        let (bytes, entries) = self.totals().unwrap_or((-1, -1));
        tracing::info!(
            cap_bytes = cap_now,
            bytes,
            entries,
            heal_due,
            thumbs_version,
            evict_slice = writer::EVICT_SLICE,
            forget_chunk = pg_model::num::count_u64(writer::FORGET_CHUNK),
            put_ones_max = pg_model::num::count_u64(writer::PUT_ONES_MAX),
            put_one_bytes_max = pg_model::num::count_u64(writer::PUT_ONE_BYTES_MAX),
            touch_age_s = TOUCH_AGE.as_secs(),
            heal_interval_s = config::HEAL_INTERVAL.as_secs(),
            "thumbcache.config"
        );
        // A close that came while the file was being opened found nothing to close: it is closed here.
        if self.closed.load(Ordering::SeqCst) {
            self.close();
        }
        Ok(())
    }

    /// The files a start over moved aside, beside the cache at `path`: this run's, and an earlier run's that ended before its
    /// own were deleted. For [`ThumbCache::remove_stale`].
    pub fn stale_files(path: &Path) -> Vec<PathBuf> {
        pg_dbfile::aside_files(path, schema::STALE_MARK).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "thumbcache.stale_unlisted: old cache files are looked for at the next open");
            Vec::new()
        })
    }

    /// Deletes `files` ([`ThumbCache::stale_files`]). It can take long, as such a file can be tens of gigabytes. One that
    /// can't be deleted is logged, and tried again at the next open.
    pub fn remove_stale(files: &[PathBuf]) {
        for file in files {
            match std::fs::remove_file(file) {
                Ok(()) => tracing::info!(file = %file.display(), "thumbcache.stale_removed"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => tracing::warn!(file = %file.display(), error = %e, "thumbcache.stale_kept"),
            }
        }
    }

    /// The file's writer and its readers, for [`ThumbCache::fill`], and whether the day's check is due.
    fn open_store(
        &self,
        path: &Path,
        catalog_id: &str,
        cap: Option<ThumbCap>,
        thumbs_version: i64,
        events: Arc<Bus<Event>>,
    ) -> Result<(Store, bool)> {
        let OpenedWriter { conn, started_over, heal_due, live } =
            open_writer(path, catalog_id, cap.map(ThumbCap::bytes), thumbs_version, &|| {
                !self.closed.load(Ordering::SeqCst)
            })?;
        if let Some((why, old)) = started_over {
            events.publish(Event::StartedOver { reason: why.reason, path: old, detail: why.detail });
        }
        let inbox = Arc::new(Inbox::new());
        if heal_due && !inbox.push(Op::HealIfDue) {
            // The queue was made just above and nothing has closed it: a refusal here is a broken invariant. The writer
            // runs the check between its ops, from the first one on.
            return Err(Error::invalid("the thumbnail cache's queue was closed before its writer started"));
        }
        let body = inbox.clone();
        let read_events = events.clone();
        // The writer's span, for its life: the scope of its steps (`thumbcache.op.*`, its transactions, its heal chunks), so
        // a snapshot shows what the writer is doing and how its time went, whichever pass is waiting on it.
        let span = pg_span::resident!("thumbcache.writer");
        let writer = Service::start("thumbnail cache", span, move |waker| write_loop(conn, &body, &events, waker))
            .map_err(|e| Error::step("start the thumbnail cache writer", e))?;
        // The ops waiting for the writers, read by the watchdog at each snapshot: a queue that grows is a writer that falls
        // behind its callers. Registered once for the process (the first registration of a name stays).
        pg_span::gauge("thumbcache.queue", writer::queued);
        *self.events.lock().unwrap_or_else(PoisonError::into_inner) = Some(read_events);
        Ok((Store { readers: ReaderPool::new(path), inbox, writer, live: Mutex::new(Some(live)) }, heal_due))
    }

    /// The open file, when there is one now.
    fn store(&self) -> Option<&Store> {
        self.store.get()?.as_ref()
    }

    /// Whether the file is still being opened: it serves and keeps nothing yet, and will (or the open will fail).
    pub fn is_opening(&self) -> bool {
        self.store.get().is_none()
    }

    /// Whether the cache was closed ([`ThumbCache::close`]): an open that fails then is no failure to tell.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Waits until the file is open or is not going to be, or the cache is closed: for a caller that has nothing to do
    /// without it (a run of the command line).
    pub fn wait_opened(&self) {
        self.wait_opened_until(None);
    }

    /// [`ThumbCache::wait_opened`], until `deadline` at the latest.
    fn wait_opened_until(&self, deadline: Option<Instant>) {
        if !self.is_opening() {
            return;
        }
        let _idle = pg_span::idle_for("thumbnail cache");
        let mut held = self.settled.0.lock().unwrap_or_else(PoisonError::into_inner);
        while self.is_opening() && !self.closed.load(Ordering::SeqCst) {
            held = match deadline.map(|at| at.saturating_duration_since(Instant::now())) {
                Some(Duration::ZERO) => return,
                Some(left) => self.settled.1.wait_timeout(held, left).unwrap_or_else(PoisonError::into_inner).0,
                None => self.settled.1.wait(held).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }

    /// A cache that keeps nothing, for when the file can't be opened: a cache must never keep the app from
    /// starting.
    pub fn disabled() -> ThumbCache {
        ThumbCache {
            store: OnceLock::from(None),
            path: None,
            made_at: Instant::now(),
            settled: (Mutex::new(()), Condvar::new()),
            closed: AtomicBool::new(false),
            suspended: AtomicBool::new(false),
            events: Mutex::new(None),
            read_failing: AtomicBool::new(false),
        }
    }

    /// Turn the cache off (`true`) or back on (`false`), live. While suspended, reads find nothing and writes store
    /// nothing; see the type's documentation.
    pub fn set_suspended(&self, suspended: bool) {
        self.suspended.store(suspended, Ordering::SeqCst);
    }

    /// Whether the cache is turned off (see [`ThumbCache::set_suspended`]). Not whether it could be opened.
    pub fn suspended(&self) -> bool {
        self.suspended.load(Ordering::SeqCst)
    }

    /// The cache file's path, as [`ThumbCache::open`] was given it; `None` for a disabled cache. The path is all it gives:
    /// a reader of the file's size (a gauge) reads the file system, not the cache, so it takes no lock of the cache's.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn send(&self, op: Op) -> Result<()> {
        let store = self.store().ok_or_else(|| Error::invalid("thumbnail cache not open"))?;
        if !store.inbox.push(op) {
            return Err(Error::invalid("thumbnail cache closed"));
        }
        store.writer.wake_by("thumbcache.op");
        Ok(())
    }

    /// Hands the writer the op `op` makes around its reply channel, and waits for the answer. The wait is the caller's
    /// thread waiting on another (marked idle, reason `thumbnail cache`, so the watchdog does not take it for a stall),
    /// and a nested step of the caller's (`wait`, one class per op: `thumbcache.call.wait.<op>`), so a pass shows how
    /// long it waited on the cache and for which ops.
    fn call<T>(&self, wait: Step, op: impl FnOnce(mpsc::Sender<T>) -> Op) -> Result<T> {
        let (reply, answer) = mpsc::channel();
        self.send(op(reply))?;
        let _wait = pg_span::tally_timer(wait);
        let _idle = pg_span::idle_for("thumbnail cache");
        answer.recv().map_err(|_| Error::invalid("thumbnail cache writer stopped"))
    }

    /// The cached thumbnail closest to `height` that was made from the file as it is now (`source`): the smallest
    /// one at least that high, else the largest below it. Its bytes are read into `jpeg` (replacing what it held),
    /// a buffer the caller keeps from one thumbnail to the next; returns its height.
    pub fn get_nearest_into(
        &self,
        file_id: FileId,
        height: ThumbHeight,
        source: Source,
        jpeg: &mut Vec<u8>,
    ) -> Result<Option<ThumbHeight>> {
        if self.suspended() {
            return Ok(None);
        }
        let Some(store) = self.store() else { return Ok(None) };
        let found = store.readers.with(|conn| {
            Ok(conn
                .prepare_cached(concat!(
                    "SELECT e.id, e.height, e.last_used, (SELECT jpeg FROM data WHERE id = e.id) ",
                    nearest_from!()
                ))?
                .query_row(
                    params![file_id.get(), height.get(), source.mtime, source.turns.get(), source.content_gen],
                    |r| {
                        // The row's height apart from its other values: a row that doesn't read is forgotten at it.
                        let mut entry = || -> rusqlite::Result<Option<(i64, i64)>> {
                            // An entry without its JPEG (another process deleting it now) is a miss.
                            let Some(bytes) = r.get_ref(3)?.as_blob_or_null()? else { return Ok(None) };
                            jpeg.clear();
                            jpeg.extend_from_slice(bytes);
                            Ok(Some((r.get(0)?, r.get(2)?)))
                        };
                        Ok((stored_height(r.get(1))?, entry()))
                    },
                )
                .optional()?)
        })?;
        let Some((at, entry)) = found else {
            tracing::trace!(file = file_id.get(), height = height.get(), outcome = "miss", "thumbcache.get");
            return Ok(None);
        };
        let (h, id, last_used) = match (at, entry) {
            (_, Err(e)) if !is_value(&e) => return Err(e.into()),
            (Some(h), Ok(Some((id, last_used)))) => (h, id, last_used),
            (Some(_), Ok(None)) => {
                tracing::trace!(file = file_id.get(), height = height.get(), outcome = "miss", "thumbcache.get");
                return Ok(None);
            }
            (at, _) => {
                tracing::trace!(file = file_id.get(), height = height.get(), outcome = "bad_row", "thumbcache.get");
                self.forget_bad_row(file_id, at);
                return Ok(None);
            }
        };
        // Best-effort: a cache closing doesn't fail the read.
        if last_used < unix_now() - i64::try_from(TOUCH_AGE.as_secs()).unwrap_or(i64::MAX)
            && let Err(e) = self.send(Op::Touch(id))
        {
            tracing::trace!(file = file_id.get(), error = %e, "thumbcache.touch_dropped");
        }
        tracing::trace!(file = file_id.get(), height = h.get(), outcome = "hit", "thumbcache.get");
        Ok(Some(h))
    }

    /// The height [`ThumbCache::get_nearest_into`] would return for the same request, read without the thumbnail's bytes and
    /// without a touch: the placeholders' classifier asks this, and the worker that reads the bytes calls
    /// `get_nearest_into`. Both run the same query (`nearest_from!`), so they agree; a height that doesn't read is a miss
    /// here as it is there.
    pub fn nearest_height(&self, file_id: FileId, height: ThumbHeight, source: Source) -> Result<Option<ThumbHeight>> {
        if self.suspended() {
            return Ok(None);
        }
        let Some(store) = self.store() else { return Ok(None) };
        let found = store.readers.with(|conn| {
            Ok(conn
                .prepare_cached(concat!("SELECT e.height ", nearest_from!()))?
                .query_row(
                    params![file_id.get(), height.get(), source.mtime, source.turns.get(), source.content_gen],
                    |r| stored_height(r.get(0)),
                )
                .optional()?)
        })?;
        match found {
            None => Ok(None),
            Some(Some(h)) => Ok(Some(h)),
            Some(None) => {
                self.forget_bad_row(file_id, None);
                Ok(None)
            }
        }
    }

    /// Drops the entry of `file_id` a read found with a value its column can't hold: the row's failure, not the cache's
    /// (section 10, D8), so the read is a miss. The entry goes with how far its height was checked
    /// ([`ThumbCache::forget_height`]), so the next thumbs pass at that height makes it again: forgotten alone, the file
    /// would be behind the height's checkpoint, and no pass would list it. `at` is the entry's height; an entry whose
    /// height is the value that doesn't read (`None`: a CHECK refuses one, so only a damaged file holds it) is at no height
    /// a pass checks, and goes with the file's other entries, which a grid that shows the file makes again. Best effort,
    /// as a touch is: an entry that can't be dropped now is a miss again at the next read.
    fn forget_bad_row(&self, file_id: FileId, at: Option<ThumbHeight>) {
        let forgotten = match at {
            Some(height) => self.forget_height(file_id, height),
            None => self.forget(file_id),
        };
        if let Err(e) = forgotten {
            pg_platform::diag::failure("forget_dropped", &e.to_string());
        }
    }

    /// The cached thumbnail nearest `height` for an on-demand read (what a grid or viewer shows while the file's own
    /// thumbnail is not at hand): [`ThumbCache::get_nearest_into`], where a read that fails is a miss, so the caller shows
    /// the file itself. The first failure is published as [`Event::NotRead`] and the next good read as [`Event::Read`]:
    /// one notice for a run of failures, whichever way the reads go. A read made while the file is being opened waits for it,
    /// for `OPENING_WAIT` from when the cache was made.
    pub fn show_nearest_into(
        &self,
        file_id: FileId,
        height: ThumbHeight,
        source: Source,
        jpeg: &mut Vec<u8>,
    ) -> Option<ThumbHeight> {
        if !self.suspended() {
            self.wait_opened_until(Some(self.made_at + OPENING_WAIT));
        }
        match self.get_nearest_into(file_id, height, source, jpeg) {
            Ok(found) => {
                if self.read_failing.swap(false, Ordering::SeqCst) {
                    self.publish(Event::Read);
                }
                found
            }
            Err(e) => {
                if !self.read_failing.swap(true, Ordering::SeqCst) {
                    tracing::warn!(class = "read", error = %e, "thumbcache.read_failed");
                    self.publish(Event::NotRead { error: format!("{e:#}") });
                }
                None
            }
        }
    }

    fn publish(&self, event: Event) {
        let events = self.events.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(events) = events {
            events.publish(event);
        }
    }

    /// [`ThumbCache::get_nearest_into`] into a new buffer: its height and bytes.
    #[cfg(test)]
    pub fn get_nearest(
        &self,
        file_id: FileId,
        height: ThumbHeight,
        source: Source,
    ) -> Result<Option<(ThumbHeight, Vec<u8>)>> {
        let mut jpeg = Vec::new();
        Ok(self.get_nearest_into(file_id, height, source, &mut jpeg)?.map(|h| (h, jpeg)))
    }

    /// Store a thumbnail made on demand, in the background, evicting the least recently used entries of any
    /// height if needed. A failure is published as an [`Event::NotStored`]: the thumbnail was shown anyway. Nothing
    /// is stored while the cache is suspended.
    pub fn put(&self, thumb: Thumb) {
        if self.store().is_none() || self.suspended() {
            return;
        }
        if let Err(e) = self.send(Op::PutOne(thumb)) {
            pg_platform::diag::failure("put_not_queued", &e.to_string());
        }
    }

    /// Store `thumbs` in one transaction, waiting for it. With `keep_height`, eviction spares that height (the
    /// background task filling the cache for the current grid); returns false, storing nothing, once it can't make
    /// room. A disabled or suspended cache stores nothing either (false: the task stops). The batch comes back as it
    /// went, so that its `Vec` and its thumbnails' buffers are reused rather than made anew for the next one.
    pub fn put_batch(&self, thumbs: &mut Vec<Thumb>, keep_height: Option<ThumbHeight>) -> Result<bool> {
        if self.store().is_none() || self.suspended() {
            return Ok(false);
        }
        let (stored, back) =
            self.call(WAIT_PUT, |reply| Op::Put { thumbs: std::mem::take(thumbs), keep_height, reply })?;
        *thumbs = back;
        stored
    }

    /// The file was rewritten without changing its pixels (a rating written into it): its thumbnails still
    /// show it, so they follow it from the mtime and content generation they were made at (`old`) to the new ones
    /// (`new`). Waits for it.
    pub fn retag(&self, file_id: FileId, old: Made, new: Made) -> Result<()> {
        if self.store().is_none() {
            return Ok(());
        }
        self.call(WAIT_RETAG, |reply| Op::Retag { file_id, old, new, reply })?
    }

    /// Drop the thumbnails of a file whose content was replaced under its id (the catalog's pairing says which). Waits.
    pub fn forget(&self, file_id: FileId) -> Result<()> {
        if self.store().is_none() {
            return Ok(());
        }
        self.call(WAIT_FORGET, |reply| Op::Forget { file_id, reply })?
    }

    /// Drops the thumbnails of `file_ids` (a removed folder's files), in short writes of a few hundred files each, so no
    /// other write waits for the whole batch. Waits.
    pub fn forget_many(&self, file_ids: &[FileId]) -> Result<()> {
        if self.store().is_none() || file_ids.is_empty() {
            return Ok(());
        }
        self.call(WAIT_FORGET_MANY, |reply| Op::ForgetMany { file_ids: file_ids.to_vec(), reply })?
    }

    /// Drop the thumbnail of `file_id` at `height`, for one that doesn't decode, and forget how far that height was
    /// checked (as an eviction does): the next pass at that height looks at every file again, and makes it anew from
    /// the original. Waits.
    pub fn forget_height(&self, file_id: FileId, height: ThumbHeight) -> Result<()> {
        if self.store().is_none() {
            return Ok(());
        }
        self.call(WAIT_FORGET_HEIGHT, |reply| Op::ForgetHeight { file_id, height, reply })?
    }

    /// What the cache file at `path` holds and may hold, read without opening it for writing (nothing created, nothing
    /// deleted); none if there is no cache file.
    pub fn read_usage(path: &Path) -> Result<Option<Usage>> {
        // A check that fails is an error, not "no cache file" (which would report no usage for a cache that is there).
        if !path.try_exists()? {
            return Ok(None);
        }
        // Held shared for the read: a start over elsewhere waits for it, as it waits for the cache's own connections.
        let _live = hold_shared(path)?;
        // Read-write, as the other connections are: a read-only one can't merge the WAL when it closes last, and
        // would leave the WAL and its index behind.
        pg_dbfile::configure_sqlite();
        let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        pg_dbfile::install_progress(&mut conn, None)?;
        conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)?;
        Ok(Some(conn.query_row("SELECT t.bytes, t.count, l.cap FROM totals t, limits l", [], |r| {
            Ok(Usage { bytes: r.get(0)?, count: r.get(1)?, cap: r.get(2)? })
        })?))
    }

    /// The cap, as the file has it now (another process may have changed it).
    pub fn cap(&self) -> Result<i64> {
        let Some(store) = self.store() else { return Ok(0) };
        store.readers.with(|conn| Ok(conn.query_row("SELECT cap FROM limits", [], |r| r.get(0))?))
    }

    /// Bytes and entries in the cache.
    pub fn totals(&self) -> Result<(i64, i64)> {
        let Some(store) = self.store() else { return Ok((0, 0)) };
        store
            .readers
            .with(|conn| Ok(conn.query_row("SELECT bytes, count FROM totals", [], |r| Ok((r.get(0)?, r.get(1)?)))?))
    }

    /// The marks the thumbs pass's work starts from (section 10, D10, step 2), on the cache's own connection: the change
    /// number every one of `volumes` was checked up to at `height` (`since`: none when one has no checkpoint, or there is no
    /// volume), the height's evictions, and the walks of those volumes that stopped before they finished. Nothing is read
    /// from the catalog.
    pub fn pending_marks(&self, height: ThumbHeight, volumes: &[i64]) -> Result<Marks> {
        let Some(store) = self.store() else { return Ok(Marks { since: None, evictions: 0, walks: Vec::new() }) };
        store.readers.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let evictions: i64 = tx
                .query_row("SELECT evictions FROM checked WHERE height = ?1", [height.get()], |r| r.get(0))
                .optional()?
                .unwrap_or(0);
            let since = reader::checkpoint_since(&tx, i64::from(height.get()), volumes)?;
            let walks = reader::walks_of(&tx, i64::from(height.get()), volumes)?;
            tx.commit()?;
            Ok(Marks { since, evictions, walks })
        })
    }

    /// The entries at `height` of the files `ids`, probed one by one (each an index probe of `entries_height`), in the order
    /// given: a current entry as [`EntryRow::Current`], an entry whose stored values don't read as [`EntryRow::Bad`] (a
    /// miss for its file), and `None` for no entry. A walk's page is probed with this.
    pub fn entries_at(&self, height: ThumbHeight, ids: &[FileId]) -> Result<Vec<Option<EntryRow>>> {
        let Some(store) = self.store() else { return Ok(vec![None; ids.len()]) };
        store.readers.with(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT mtime, rotation, content_gen FROM entries WHERE height = ?1 AND file_id = ?2",
            )?;
            let mut out = Vec::with_capacity(ids.len());
            for &file_id in ids {
                let row = stmt
                    .query_row(params![height.get(), file_id.get()], |r| {
                        Ok((r.get::<_, i64>(0), r.get::<_, i64>(1), r.get::<_, i64>(2)))
                    })
                    .optional()?;
                out.push(row.map(|(mtime, rotation, content_gen)| match (mtime, rotation, content_gen) {
                    (Ok(mtime), Ok(rotation), Ok(content_gen)) => {
                        EntryRow::Current { file_id, mtime, rotation, content_gen }
                    }
                    _ => {
                        tracing::trace!(file = file_id.get(), "thumbcache.entry_row_bad");
                        EntryRow::Bad { file_id }
                    }
                }));
            }
            Ok(out)
        })
    }

    /// Whether the memo of a batch rejected for want of room (`record_full`) is `digest`'s, and the cache's state is the one
    /// it was made in: then the batch would be rejected again, and is not to be decoded. Reads only.
    pub fn full_memo_matches(&self, digest: u64) -> Result<bool> {
        let Some(store) = self.store() else { return Ok(false) };
        store.readers.with(|conn| {
            let stored: Option<String> =
                conn.query_row("SELECT value FROM meta WHERE key = 'full_memo'", [], |r| r.get(0)).optional()?;
            let state = reader::cache_state(conn)?;
            Ok(stored.as_deref() == Some(reader::memo_text(state, digest).as_str()))
        })
    }

    /// Memoizes a batch the cache rejected for want of room, all of whose thumbnails were made, under the cache's state now
    /// (`digest`: see [`ThumbCache::full_memo_matches`]). Waits for it.
    pub fn record_full(&self, digest: u64) -> Result<()> {
        if self.store().is_none() {
            return Ok(());
        }
        self.call(WAIT_RECORD_FULL, |reply| Op::RecordFull { digest, reply })?
    }

    /// Stores where the walks of `volumes` at the snapshot's height stopped (`walks`, each volume's key read up to), for the
    /// next pass to resume from. Stored only while no eviction happened since the snapshot was read (as a checkpoint is),
    /// and a walk that has no row yet starts at the snapshot's change number. Waits for it.
    pub fn save_walks(&self, snapshot: &Snapshot, walks: &[(i64, WalkKey)]) -> Result<()> {
        if self.store().is_none() || walks.is_empty() {
            return Ok(());
        }
        self.call(WAIT_WALKS, |reply| Op::Walks {
            height: snapshot.height,
            seq: snapshot.seq,
            evictions: snapshot.evictions,
            walks: walks.to_vec(),
            reply,
        })?
    }

    /// Runs `f` over the entries at `height`, in file-id order (section 10, D10): `f` pulls them one at a time from the
    /// stream it is given, on the cache's own connection, so the thumbs pass merges them with the catalog's candidates
    /// without holding either whole. A row whose values a column can't hold is [`EntryRow::Bad`] (a miss for that file,
    /// D8); any other error is the stream's, and ends it.
    pub fn with_entries<R>(
        &self,
        height: ThumbHeight,
        f: impl FnOnce(&mut dyn FnMut() -> Result<Option<EntryRow>>) -> R,
    ) -> Result<R> {
        let Some(store) = self.store() else { return Ok(f(&mut || Ok(None))) };
        store.readers.with(|conn| {
            let mut stmt = conn.prepare_cached(ENTRIES_OF_HEIGHT)?;
            let mut rows = stmt.query([height.get()])?;
            let mut next = || -> Result<Option<EntryRow>> {
                let Some(r) = rows.next()? else { return Ok(None) };
                let file_id = FileId::new(r.get(0)?);
                Ok(Some(match (r.get::<_, i64>(1), r.get::<_, i64>(2), r.get::<_, i64>(3)) {
                    (Ok(mtime), Ok(rotation), Ok(content_gen)) => {
                        EntryRow::Current { file_id, mtime, rotation, content_gen }
                    }
                    _ => {
                        tracing::trace!(file = file_id.get(), "thumbcache.entry_row_bad");
                        EntryRow::Bad { file_id }
                    }
                }))
            };
            Ok(f(&mut next))
        })
    }

    /// Runs `f` over the files the cache has entries of, up to `upto`, in file-id order, each once (section 10, D11): the
    /// cache's side of the sweep's merge with the catalog's file ids.
    pub fn with_entry_ids<R>(
        &self,
        upto: i64,
        f: impl FnOnce(&mut dyn FnMut() -> Result<Option<FileId>>) -> R,
    ) -> Result<R> {
        let Some(store) = self.store() else { return Ok(f(&mut || Ok(None))) };
        store.readers.with(|conn| {
            let mut stmt =
                conn.prepare_cached("SELECT DISTINCT file_id FROM entries WHERE file_id <= ?1 ORDER BY file_id")?;
            let mut rows = stmt.query([upto])?;
            let mut next = || -> Result<Option<FileId>> {
                let Some(r) = rows.next()? else { return Ok(None) };
                Ok(Some(FileId::new(r.get(0)?)))
            };
            Ok(f(&mut next))
        })
    }

    /// A pass went through all the work `pg-thumbs`' pending work (`pending::work`) gave it: files changed after its
    /// snapshot are the next pass's work. `first_failed`, the smallest `seq` among the files it couldn't thumbnail (a
    /// file changed or gone, a drive offline), keeps those in it. Not stored if entries of that height were evicted
    /// meanwhile (they may be among the files counted as done). Waits for it.
    pub fn checked(&self, snapshot: &Snapshot, first_failed: Option<i64>) -> Result<()> {
        if self.store().is_none() {
            return Ok(());
        }
        let through = first_failed.map_or(snapshot.seq, |seq| snapshot.seq.min(seq - 1));
        self.call(WAIT_CHECKED, |reply| Op::Checked { snapshot: snapshot.clone(), through, reply })?
    }

    /// Give back free pages to the file system, a bounded amount (the task does this at idle).
    pub fn shrink(&self) -> Result<()> {
        if self.store().is_none() {
            return Ok(());
        }
        // The free pages left after the pass: information, logged (a pass that frees nothing is the routine case).
        self.call(WAIT_SHRINK, Op::Shrink)?.map(|free| tracing::debug!(free, "thumbcache.shrink"))
    }

    /// Give back every free page above the cache's slack, in as many bounded passes as that takes: a removal's forgotten
    /// thumbnails can be most of the file, more than one pass returns. Each pass is one step of the writer, so its other
    /// work goes between them. Stops when a pass gives nothing back.
    pub fn shrink_all(&self) -> Result<()> {
        if self.store().is_none() {
            return Ok(());
        }
        let mut before = i64::MAX;
        loop {
            let free = self.call(WAIT_SHRINK, Op::Shrink)??;
            if free <= maintenance::SHRINK_ABOVE_PAGES || free >= before {
                return Ok(());
            }
            before = free;
        }
    }

    /// Wait until everything handed to the writer so far is written (touches included).
    pub fn flush(&self) {
        let (reply, done) = mpsc::channel();
        match self.send(Op::Flush(reply)) {
            Ok(()) => {
                let answered = {
                    let _wait = pg_span::tally_timer(WAIT_FLUSH);
                    let _idle = pg_span::idle_for("thumbnail cache");
                    done.recv()
                };
                if answered.is_err() {
                    pg_platform::diag::failure("flush_unanswered", "the writer stopped before it answered a flush");
                }
            }
            Err(e) => tracing::trace!(error = %e, "thumbcache.flush_skipped"),
        }
    }

    /// Write what is waiting and stop the writer; later writes are dropped and reads keep working. Idempotent.
    /// The read connections close too, on any thread: a read in progress finishes first, then the writer stops (so its
    /// checkpoint does not race a read), then the idle connections close, and the last one to close merges the WAL. A
    /// read after this one opens a connection of its own, which closes when it returns.
    ///
    /// A cache still being opened ([`ThumbCache::fill`]) is given up: a wait for the file's lock ends, and a file opened all
    /// the same is closed by the one that opened it.
    pub fn close(&self) {
        // Before the store is looked at: `fill` sets the store first and then looks at this, so one of the two closes it.
        self.closed.store(true, Ordering::SeqCst);
        {
            let _settled = self.settled.0.lock().unwrap_or_else(PoisonError::into_inner);
            self.settled.1.notify_all();
        }
        if let Some(store) = self.store() {
            store.readers.shut();
            store.inbox.close();
            store.writer.stop();
            store.readers.drain();
            // The file's shared hold goes with the close, once the writer and the readers have stopped. Whoever still holds
            // this cache (a service that outlives the app's shutdown) keeps the file's data, not its hold: the app's files
            // can be removed after the shutdown. Taken once: a second close finds none.
            let hold = store.live.lock().unwrap_or_else(PoisonError::into_inner).take();
            drop(hold);
        }
        // The writer's hold on the bus went when it returned; this one goes now, so the bus has no holder left and its
        // subscribers (the app's event forwarder, which `App::shutdown` joins) see it end.
        // Dropping the taken bus is the effect this line is for.
        drop(self.events.lock().unwrap_or_else(|e| e.into_inner()).take());
    }
}

impl Drop for ThumbCache {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {

    /// The cache's file in the folder `dir`, as the layout names it (`pg_library::layout::Layout::thumbs_path`).
    fn cache_path(dir: &Path) -> PathBuf {
        dir.join("thumbs.sqlite")
    }

    use super::*;
    use pg_model::bytes::ByteUnits;
    use pg_model::notice::StartOverReason;

    use crate::maintenance::heal_all;
    use pg_jobs_testkit::Quiet;
    use pg_testkit::run_folder;

    /// Where this module's tests write (`PG_TEST_DIR` when it is set).
    const SCRATCH: &str = "scratch_thumbcache";

    /// A read on another thread (which has ended by the time the cache closes) leaves its connection in the cache, not
    /// in that thread: closing the cache here merges the WAL and leaves no file. (The thread-local readers this replaced
    /// kept the connection in the thread that read, so it stayed open until that thread ended, and the WAL with it.)
    #[test]
    fn a_read_on_another_thread_closes_with_the_cache() {
        let dir = run_folder(SCRATCH, "close-wal-thread").unwrap();
        let cache = open(&dir, i64::MIB);
        cache.put(thumb(3, 100, 5, 30));
        cache.flush();
        let read = std::thread::scope(|s| s.spawn(|| cache.totals()).join().unwrap());
        assert_eq!(read.unwrap(), (30, 1));
        cache.close();
        assert!(!dir.join("thumbs.sqlite-wal").exists(), "the WAL is left");
        assert!(!dir.join("thumbs.sqlite-shm").exists(), "the index is left");
        assert_eq!(totals_and_sum(&dir).0, (30, 1));
    }

    /// Closing the cache leaves no WAL or index file: the writer merges the WAL, and the cache's read connection closes
    /// with it, so the last connection deletes the files. A reader in progress keeps them until it returns.
    #[test]
    fn close_merges_the_wal_and_leaves_no_files() {
        let dir = run_folder(SCRATCH, "close-wal").unwrap();
        let cache = open(&dir, i64::MIB);
        cache.put(thumb(3, 100, 5, 30));
        cache.flush();
        assert_eq!(cache.totals().unwrap(), (30, 1));
        cache.close();
        assert!(!dir.join("thumbs.sqlite-wal").exists(), "the WAL is left");
        assert!(!dir.join("thumbs.sqlite-shm").exists(), "the index is left");
        assert_eq!(totals_and_sum(&dir).0, (30, 1));
    }

    /// A merge a reader keeps from finishing is published when the cache closes (the writer's last act).
    #[test]
    fn a_merge_a_reader_keeps_from_finishing_is_published_on_close() {
        let dir = run_folder(SCRATCH, "close-busy-wal").unwrap();
        let bus = Arc::new(Bus::new(64));
        let events = bus.subscribe();
        let cache =
            ThumbCache::open(&cache_path(&dir), CATALOG_ID, None, pg_model::versions::THUMBS_VERSION, bus).unwrap();
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        // Another connection holds a read snapshot, so the log can't be merged into the file.
        let reader = Connection::open(cache_path(&dir)).unwrap();
        reader.execute_batch("BEGIN; SELECT count(*) FROM entries").unwrap();
        cache.close();
        let taken = events.take().items;
        assert!(taken.iter().any(|e| matches!(e, Event::WalNotMerged { .. })), "{taken:?}");
        reader.execute_batch("COMMIT").unwrap();
        drop(reader);
        drop(cache);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Touches that a trigger refuses are one `TouchesNotWritten` at the flush, and one `TouchesWritten` at the first
    /// flush that goes through after the trigger is dropped.
    #[test]
    fn a_refused_touch_flush_is_one_event_and_its_recovery_one_more() {
        let dir = run_folder(SCRATCH, "touch-flush-events").unwrap();
        let bus = Arc::new(Bus::new(64));
        let events = bus.subscribe();
        let cache =
            ThumbCache::open(&cache_path(&dir), CATALOG_ID, None, pg_model::versions::THUMBS_VERSION, bus).unwrap();
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        // A hit queues a touch only for an entry last used long ago (set before the trigger refuses its writes).
        Connection::open(cache_path(&dir)).unwrap().execute_batch("UPDATE entries SET last_used = 0").unwrap();
        let refuse = "CREATE TRIGGER refuse_touches BEFORE UPDATE OF last_used ON entries BEGIN SELECT RAISE(ABORT, 'refused'); END;";
        Connection::open(cache_path(&dir)).unwrap().execute_batch(refuse).unwrap();
        let touched = || {
            events
                .take()
                .items
                .into_iter()
                .filter(|e| matches!(e, Event::TouchesNotWritten { .. } | Event::TouchesWritten))
                .collect::<Vec<_>>()
        };
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_some());
        cache.flush();
        assert_eq!(touched().len(), 1, "one refusal, one event");
        Connection::open(cache_path(&dir)).unwrap().execute_batch("DROP TRIGGER refuse_touches").unwrap();
        cache.flush();
        assert_eq!(touched(), vec![Event::TouchesWritten]);
        cache.close();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Touches a put meets while it makes room are reported as a flush's are, and the put fails with them: the touches
    /// stay queued, and the first flush that goes through is their recovery.
    #[test]
    fn a_put_whose_touches_are_refused_fails_and_reports_them() {
        let dir = run_folder(SCRATCH, "put-touch-events").unwrap();
        let bus = Arc::new(Bus::new(64));
        let events = bus.subscribe();
        let cap = ThumbCap::from_bytes(100).expect("a cap");
        let cache = ThumbCache::open(&cache_path(&dir), CATALOG_ID, Some(cap), pg_model::versions::THUMBS_VERSION, bus)
            .unwrap();
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        // A hit queues a touch only for an entry last used long ago.
        Connection::open(cache_path(&dir)).unwrap().execute_batch("UPDATE entries SET last_used = 0").unwrap();
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_some());
        let refuse = "CREATE TRIGGER refuse_touches BEFORE UPDATE OF last_used ON entries BEGIN SELECT RAISE(ABORT, 'refused'); END;";
        Connection::open(cache_path(&dir)).unwrap().execute_batch(refuse).unwrap();
        // Over the cap: making room for this batch writes the queued touch first, and that write is refused.
        assert!(cache.put_batch(&mut vec![thumb(2, 100, 5, 200)], None).is_err());
        let taken = events.take().items;
        assert!(taken.iter().any(|e| matches!(e, Event::TouchesNotWritten { .. })), "{taken:?}");
        Connection::open(cache_path(&dir)).unwrap().execute_batch("DROP TRIGGER refuse_touches").unwrap();
        cache.flush();
        assert!(events.take().items.iter().any(|e| matches!(e, Event::TouchesWritten)));
        cache.close();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn thumb(file_id: i64, height: u32, mtime: i64, bytes: usize) -> Thumb {
        Thumb {
            file_id: FileId::new(file_id),
            height: ThumbHeight::new(height).expect("a height the cache holds"),
            source: src(mtime),
            data: vec![file_id.to_le_bytes()[0]; bytes],
        }
    }

    /// The catalog the test caches belong to.
    const CATALOG_ID: &str = "test-catalog";

    /// A cache for a test, with its events watched: an event the test doesn't expect fails it. The cache is declared
    /// before the watch, so it closes first.
    struct Opened {
        cache: ThumbCache,
        _events: Quiet<Event>,
    }

    impl std::ops::Deref for Opened {
        type Target = ThumbCache;
        fn deref(&self) -> &ThumbCache {
            &self.cache
        }
    }

    fn open_quiet(dir: &Path, catalog_id: &str, cap_bytes: Option<i64>) -> Opened {
        let (events, watch) = Quiet::bus();
        let cap = cap_bytes.map(|bytes| ThumbCap::from_bytes(bytes).expect("a cap"));
        let cache =
            ThumbCache::open(&cache_path(dir), catalog_id, cap, pg_model::versions::THUMBS_VERSION, events).unwrap();
        Opened { cache, _events: watch }
    }

    /// Opens a cache that starts over: returns it with the reason, the path and the detail of the one event the open
    /// publishes.
    fn open_started_over(
        dir: &Path,
        catalog_id: &str,
        cap_bytes: Option<i64>,
    ) -> (ThumbCache, StartOverReason, PathBuf, String) {
        let bus = Arc::new(Bus::new(8));
        let events = bus.subscribe();
        let cap = cap_bytes.map(|bytes| ThumbCap::from_bytes(bytes).expect("a cap"));
        let cache =
            ThumbCache::open(&cache_path(dir), catalog_id, cap, pg_model::versions::THUMBS_VERSION, bus).unwrap();
        let mut taken = events.take().items.into_iter();
        let first = taken.next();
        assert!(taken.next().is_none(), "one event expected");
        match first {
            Some(Event::StartedOver { reason, path, detail }) => (cache, reason, path, detail),
            other => panic!("a start-over expected, got {other:?}"),
        }
    }

    fn open(dir: &Path, cap_bytes: i64) -> Opened {
        open_quiet(dir, CATALOG_ID, Some(cap_bytes))
    }

    /// The source of a file at `mtime`, unturned, never written by the app (its first content generation).
    fn src(mtime: i64) -> Source {
        src_at(mtime, 1)
    }

    /// The source of a file at `mtime` and content generation `content_gen`, unturned.
    fn src_at(mtime: i64, content_gen: i64) -> Source {
        Source { mtime, turns: Turns::new(0), content_gen }
    }

    /// A file's mtime and content generation, as a retag moves thumbnails between them.
    fn made(mtime: i64, content_gen: i64) -> Made {
        Made { mtime, content_gen }
    }

    /// The totals as a second connection sees them, and the entries' actual sum.
    fn totals_and_sum(dir: &Path) -> ((i64, i64), (i64, i64)) {
        let c = Connection::open(cache_path(dir)).unwrap();
        let kept = c.query_row("SELECT bytes, count FROM totals", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let actual =
            c.query_row("SELECT coalesce(sum(bytes), 0), count(*) FROM entries", [], |r| Ok((r.get(0)?, r.get(1)?)));
        let orphans: i64 = c
            .query_row("SELECT count(*) FROM data WHERE id NOT IN (SELECT id FROM entries)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(orphans, 0, "JPEGs without an entry");
        (kept, actual.unwrap())
    }

    /// A memo of a rejected batch matches only in the cache's state it was recorded in. A walk's key is stored only while the
    /// height's evictions are the ones the snapshot read, and is read back as the walk's key.
    #[test]
    fn a_memo_matches_its_state_and_a_walk_is_kept_only_while_evictions_agree() {
        let dir = run_folder(SCRATCH, "memo-walk").unwrap();
        let cache = open(&dir, i64::GIB);
        let height = ThumbHeight::of::<100>();
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        cache.record_full(7).unwrap();
        assert!(cache.full_memo_matches(7).unwrap());
        assert!(!cache.full_memo_matches(8).unwrap(), "another batch");
        cache.put(thumb(2, 100, 5, 10));
        cache.flush();
        assert!(!cache.full_memo_matches(7).unwrap(), "the cache changed");
        let marks = cache.pending_marks(height, &[1]).unwrap();
        assert_eq!((marks.since, marks.walks.len()), (None, 0), "no walk yet");
        let snapshot = Snapshot { height, seq: 5, evictions: marks.evictions, since_checked: false, volumes: vec![1] };
        let key = [9u8; 16];
        cache.save_walks(&snapshot, &[(1, key)]).unwrap();
        let walks = cache.pending_marks(height, &[1]).unwrap().walks;
        assert_eq!(walks, vec![Walk { volume: 1, seq: 5, after: key }], "the walk is kept");
        let stale = Snapshot { evictions: marks.evictions + 1, ..snapshot.clone() };
        cache.save_walks(&stale, &[(1, [1u8; 16])]).unwrap();
        assert_eq!(
            cache.pending_marks(height, &[1]).unwrap().walks[0].after,
            key,
            "an evicted-under walk is not stored"
        );
        cache.checked(&snapshot, None).unwrap();
        assert!(cache.pending_marks(height, &[1]).unwrap().walks.is_empty(), "a completed round clears the walk");
    }

    #[test]
    fn nearest_height_and_staleness() {
        let dir = run_folder(SCRATCH, "nearest").unwrap();
        let cache = open(&dir, i64::GIB);
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10), thumb(1, 300, 5, 30)], None).unwrap());
        // The smallest at least as high, else the largest below.
        assert_eq!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<200>(), src(5)).unwrap().unwrap().0,
            ThumbHeight::of::<300>()
        );
        assert_eq!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<90>(), src(5)).unwrap().unwrap().0,
            ThumbHeight::of::<100>()
        );
        assert_eq!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<400>(), src(5)).unwrap().unwrap().0,
            ThumbHeight::of::<300>()
        );
        // Made from another version of the file, or another rotation: a miss.
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(6)).unwrap().is_none());
        assert!(
            cache
                .get_nearest(FileId::new(1), ThumbHeight::of::<100>(), Source { turns: Turns::new(1), ..src(5) })
                .unwrap()
                .is_none()
        );
        // Or another content generation at the same mtime (a rewrite within the mtime's tick).
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src_at(5, 2)).unwrap().is_none());
        assert!(cache.get_nearest(FileId::new(2), ThumbHeight::of::<100>(), src(5)).unwrap().is_none());
        // An entry whose JPEG is gone (another process deleting it right now) is not chosen: the nearest entry that has
        // its JPEG is, so `nearest_height` and the read agree (both run `nearest_from!`).
        let c = Connection::open(cache_path(&dir)).unwrap();
        assert_eq!(
            c.execute("DELETE FROM data WHERE id = (SELECT id FROM entries WHERE height = 100)", []).unwrap(),
            1
        );
        assert_eq!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<90>(), src(5)).unwrap().unwrap().0,
            ThumbHeight::of::<300>()
        );
        assert_eq!(
            cache.nearest_height(FileId::new(1), ThumbHeight::of::<90>(), src(5)).unwrap(),
            Some(ThumbHeight::of::<300>())
        );
        assert_eq!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<300>(), src(5)).unwrap().unwrap().0,
            ThumbHeight::of::<300>()
        );
    }

    /// A row with a value its column can't hold is that row's failure, not the cache's (section 10, D8): the read is a miss,
    /// the entry goes with how far its height was checked (so the next pass at that height makes it again), and the file's
    /// other heights, their checkpoints and the other files stay.
    #[test]
    fn a_row_that_doesnt_read_is_a_miss_and_its_height_is_looked_at_again() {
        let (low, high) = (ThumbHeight::of::<100>(), ThumbHeight::of::<300>());
        for (name, spoil) in [
            (
                "jpeg",
                "UPDATE data SET jpeg = 'text' WHERE id = (SELECT id FROM entries WHERE file_id = 1 AND height = 100)",
            ),
            ("last-used", "UPDATE entries SET last_used = 'text' WHERE file_id = 1 AND height = 100"),
        ] {
            let dir = run_folder(SCRATCH, &format!("bad-row-{name}")).unwrap();
            let cache = open(&dir, i64::GIB);
            let mut batch = vec![thumb(1, 100, 5, 10), thumb(1, 300, 5, 30), thumb(2, 100, 5, 10)];
            assert!(cache.put_batch(&mut batch, None).unwrap());
            for height in [low, high] {
                let evictions = cache.pending_marks(height, &[1]).unwrap().evictions;
                let snapshot = Snapshot { height, seq: 5, evictions, since_checked: false, volumes: vec![1] };
                cache.checked(&snapshot, None).unwrap();
            }
            assert_eq!(Connection::open(cache_path(&dir)).unwrap().execute(spoil, []).unwrap(), 1, "{name}");

            assert!(cache.get_nearest(FileId::new(1), low, src(5)).unwrap().is_none(), "{name}: a miss, not an error");
            assert_eq!(cache.entries_at(low, &[FileId::new(1)]).unwrap(), vec![None], "{name}: the entry is gone");
            assert_eq!(cache.pending_marks(low, &[1]).unwrap().since, None, "{name}: its height is looked at whole");
            assert_eq!(cache.pending_marks(high, &[1]).unwrap().since, Some(5), "{name}: the other height is not");
            // The next read is served by the file's other height, and the other file's entry is as it was.
            assert_eq!(cache.get_nearest(FileId::new(1), low, src(5)).unwrap().unwrap().0, high, "{name}");
            assert_eq!(cache.get_nearest(FileId::new(2), low, src(5)).unwrap().unwrap().0, low, "{name}");
            let (kept, actual) = totals_and_sum(&dir);
            assert_eq!(kept, actual, "{name}: the totals follow");
        }
    }

    /// The same for a row whose height is the value that doesn't read (a CHECK refuses one, so only a damaged file holds
    /// it): both readers call it a miss and forget the file's entries, and the cache goes on.
    #[test]
    fn a_height_that_doesnt_read_is_a_miss_to_both_readers() {
        type Reads = fn(&ThumbCache) -> bool;
        let readers: [(&str, Reads); 2] = [
            ("get", |cache| cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_some()),
            ("height", |cache| {
                cache.nearest_height(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_some()
            }),
        ];
        for (name, reads) in readers {
            let dir = run_folder(SCRATCH, &format!("bad-height-{name}")).unwrap();
            let cache = open(&dir, i64::GIB);
            assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10), thumb(2, 100, 5, 10)], None).unwrap());
            let c = Connection::open(cache_path(&dir)).unwrap();
            c.execute_batch(
                "PRAGMA ignore_check_constraints = ON; UPDATE entries SET height = 5000 WHERE file_id = 1;",
            )
            .unwrap();
            assert!(!reads(&cache), "{name}: a miss");
            let left: i64 = c.query_row("SELECT count(*) FROM entries WHERE file_id = 1", [], |r| r.get(0)).unwrap();
            assert_eq!(left, 0, "{name}: the row is dropped");
            assert!(
                cache.get_nearest(FileId::new(2), ThumbHeight::of::<100>(), src(5)).unwrap().is_some(),
                "{name}: the other file's entry is served"
            );
        }
    }

    /// A read that fails for the cache's own reason is an error, not a miss: nothing is forgotten for it (section 10, D8).
    #[test]
    fn a_cache_that_doesnt_read_is_an_error_and_forgets_nothing() {
        let dir = run_folder(SCRATCH, "read-error").unwrap();
        let cache = open(&dir, i64::GIB);
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        let c = Connection::open(cache_path(&dir)).unwrap();
        c.execute_batch("ALTER TABLE data RENAME TO data_away").unwrap();
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).is_err());
        assert!(cache.nearest_height(FileId::new(1), ThumbHeight::of::<100>(), src(5)).is_err());
        c.execute_batch("ALTER TABLE data_away RENAME TO data").unwrap();
        assert!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_some(),
            "the entry is still there"
        );
    }

    /// A cache handed out before its file is open serves and keeps nothing, and refuses no call; once another process lets the
    /// file's lock go it is open, and a waiting caller goes on. A close while it waits ends the open with an error.
    #[test]
    fn a_cache_is_handed_out_before_its_file_is_open() {
        let dir = run_folder(SCRATCH, "opening").unwrap();
        let path = cache_path(&dir);
        let version = pg_model::versions::THUMBS_VERSION;
        let lock = pg_dbfile::Lock::take(&path).unwrap();
        let cache = Arc::new(ThumbCache::opening(&path));
        let (events, _watch) = Quiet::bus();
        let opener = {
            let cache = Arc::clone(&cache);
            std::thread::spawn(move || cache.fill(CATALOG_ID, None, version, events))
        };
        assert!(cache.is_opening());
        assert!(!cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        cache.put(thumb(1, 100, 5, 10));
        cache.forget(FileId::new(1)).unwrap();
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_none());
        drop(lock);
        cache.wait_opened();
        opener.join().unwrap().unwrap();
        assert!(!cache.is_opening());
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_some());
        let (events, _again) = Quiet::bus();
        assert!(cache.fill(CATALOG_ID, None, version, events).is_err(), "it is open already");
        cache.close();

        let lock = pg_dbfile::Lock::take(&path).unwrap();
        let closed = Arc::new(ThumbCache::opening(&path));
        let (events, _closed) = Quiet::bus();
        let opener = {
            let cache = Arc::clone(&closed);
            std::thread::spawn(move || cache.fill(CATALOG_ID, None, version, events))
        };
        closed.close();
        closed.wait_opened();
        assert!(opener.join().unwrap().is_err(), "the wait was given up, with the lock still held");
        drop(lock);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file of another catalog is moved aside, not deleted, before the new one is made; the caller then deletes it, and one
    /// an earlier run left.
    #[test]
    fn a_stale_cache_is_moved_aside_and_deleted_later() {
        let dir = run_folder(SCRATCH, "stale-aside").unwrap();
        let path = cache_path(&dir);
        let first = open(&dir, i64::GIB);
        assert!(first.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        drop(first);
        std::fs::write(dir.join("thumbs.sqlite.stale"), b"an earlier run's").unwrap();
        let bus = Arc::new(Bus::new(8));
        let cache = ThumbCache::opening(&path);
        cache.fill("another-catalog", None, pg_model::versions::THUMBS_VERSION, bus).unwrap();
        assert_eq!(cache.totals().unwrap(), (0, 0), "made anew");
        assert_eq!(cache.cap().unwrap(), i64::GIB, "with the cap it had");
        let mut stale = ThumbCache::stale_files(&path);
        stale.sort();
        assert_eq!(stale, [dir.join("thumbs.sqlite.stale"), dir.join("thumbs.sqlite.stale.1")]);
        ThumbCache::remove_stale(&stale);
        assert!(ThumbCache::stale_files(&path).is_empty());
        cache.close();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A batch comes back as it went, its thumbnails' buffers with it, for the next batch; one put alone is stored
    /// as a batch of one is. A hit is read into the caller's buffer, replacing what it held.
    #[test]
    fn batches_come_back_and_hits_are_read_into_the_callers_buffer() {
        let dir = run_folder(SCRATCH, "back").unwrap();
        let cache = open(&dir, i64::GIB);
        let mut batch = vec![thumb(1, 100, 5, 10), thumb(2, 100, 5, 20)];
        assert!(cache.put_batch(&mut batch, None).unwrap());
        assert_eq!(
            batch.iter().map(|t| (t.file_id, t.data.len())).collect::<Vec<_>>(),
            [(FileId::new(1), 10), (FileId::new(2), 20)]
        );
        cache.put(thumb(3, 100, 5, 30));
        cache.flush();
        let mut jpeg = vec![9; 100];
        assert_eq!(
            cache.get_nearest_into(FileId::new(3), ThumbHeight::of::<100>(), src(5), &mut jpeg).unwrap(),
            Some(ThumbHeight::of::<100>())
        );
        assert_eq!(jpeg, vec![3u8; 30]);
        // A miss leaves it as it was.
        assert_eq!(cache.get_nearest_into(FileId::new(4), ThumbHeight::of::<100>(), src(5), &mut jpeg).unwrap(), None);
        assert_eq!(jpeg, vec![3u8; 30]);
        assert_eq!(cache.totals().unwrap(), (60, 3));
    }

    /// Suspended, the cache serves and stores nothing, but its rows still follow files (`retag`, `forget`), and turning
    /// it back on serves what it held.
    #[test]
    fn suspended_serves_and_keeps_nothing_until_it_is_back_on() {
        let dir = run_folder(SCRATCH, "suspended").unwrap();
        let cache = open(&dir, i64::GIB);
        assert!(!cache.suspended());
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10), thumb(2, 100, 5, 20)], None).unwrap());
        cache.set_suspended(true);
        assert!(cache.suspended());
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_none());
        assert!(!cache.put_batch(&mut vec![thumb(3, 100, 5, 30)], None).unwrap());
        cache.put(thumb(4, 100, 5, 40));
        cache.flush();
        assert_eq!(cache.totals().unwrap(), (30, 2));
        cache.retag(FileId::new(1), made(5, 1), made(6, 2)).unwrap();
        cache.forget(FileId::new(2)).unwrap();
        assert_eq!(cache.totals().unwrap(), (10, 1));
        cache.set_suspended(false);
        assert!(!cache.suspended());
        assert_eq!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src_at(6, 2)).unwrap().unwrap().0,
            ThumbHeight::of::<100>()
        );
    }

    #[test]
    fn replacing_keeps_each_jpeg_with_its_file() {
        let dir = run_folder(SCRATCH, "replace").unwrap();
        let cache = open(&dir, i64::GIB);
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        assert!(cache.put_batch(&mut vec![thumb(2, 100, 5, 20)], None).unwrap());
        // Re-put file 1 after file 2 was inserted: an upsert that updates. With last_insert_rowid() this put file 1's
        // JPEG under file 2.
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 6, 15)], None).unwrap());
        assert_eq!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(6)).unwrap().unwrap().1,
            vec![1u8; 15]
        );
        assert_eq!(
            cache.get_nearest(FileId::new(2), ThumbHeight::of::<100>(), src(5)).unwrap().unwrap().1,
            vec![2u8; 20]
        );
        assert_eq!(cache.totals().unwrap(), (35, 2));
        let (kept, actual) = totals_and_sum(&dir);
        assert_eq!(kept, actual);
    }

    #[test]
    fn the_cache_stays_under_its_cap_by_evicting() {
        let dir = run_folder(SCRATCH, "evict").unwrap();
        // Room for 10 thumbnails of 100 bytes (the slack is 1% of the cap: 10 bytes).
        let cache = open(&dir, 1000);
        for i in 0..10 {
            assert!(cache.put_batch(&mut vec![thumb(i, 50, 1, 100)], Some(ThumbHeight::of::<50>())).unwrap());
        }
        // The task can't evict its own height: full.
        assert!(!cache.put_batch(&mut vec![thumb(10, 50, 1, 100)], Some(ThumbHeight::of::<50>())).unwrap());
        assert_eq!(cache.totals().unwrap(), (1000, 10));
        // At another height it may evict the 50 px ones, the least recently used first.
        let c = Connection::open(cache_path(&dir)).unwrap();
        c.execute_batch("UPDATE entries SET last_used = last_used - 100 + file_id").unwrap();
        assert!(cache.put_batch(&mut vec![thumb(20, 80, 1, 150)], Some(ThumbHeight::of::<80>())).unwrap());
        assert!(cache.get_nearest(FileId::new(0), ThumbHeight::of::<50>(), src(1)).unwrap().is_none());
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<50>(), src(1)).unwrap().is_none());
        assert!(cache.get_nearest(FileId::new(2), ThumbHeight::of::<50>(), src(1)).unwrap().is_some());
        // On demand, any height goes; a batch bigger than the cap stores nothing.
        cache.put(thumb(21, 80, 1, 100));
        cache.flush();
        assert!(cache.get_nearest(FileId::new(21), ThumbHeight::of::<80>(), src(1)).unwrap().is_some());
        assert!(!cache.put_batch(&mut vec![thumb(30, 80, 1, 2000)], None).unwrap());
        let (kept, actual) = totals_and_sum(&dir);
        assert_eq!(kept, actual);
        assert!(kept.0 <= 1000);
        // Each height's totals, and each chunk's, are the recount after the replacements and the evictions above.
        cache.flush();
        assert_recounted(&dir);
    }

    #[test]
    fn far_over_a_lowered_cap_comes_down() {
        let dir = run_folder(SCRATCH, "lowered").unwrap();
        let cache = open(&dir, i64::GIB);
        assert!(cache.put_batch(&mut (0..40).map(|i| thumb(i, 50, 1, 100)).collect(), None).unwrap());
        drop(cache);
        // 4000 bytes against a cap of 500: brought down in slices (1000 bytes in tests), then the put.
        let cache = open(&dir, 500);
        cache.put(thumb(100, 80, 1, 100));
        cache.flush();
        assert!(cache.get_nearest(FileId::new(100), ThumbHeight::of::<80>(), src(1)).unwrap().is_some());
        let (kept, actual) = totals_and_sum(&dir);
        assert_eq!(kept, actual);
        assert!(kept.0 <= 500, "{kept:?}");
        // The task's own height is spared: nothing else to evict, so no room.
        assert!(!cache.put_batch(&mut vec![thumb(200, 80, 1, 2000)], Some(ThumbHeight::of::<80>())).unwrap());
    }

    #[test]
    fn one_cap_for_every_writer() {
        let dir = run_folder(SCRATCH, "cap").unwrap();
        assert_eq!(ThumbCache::read_usage(&cache_path(&dir)).unwrap(), None);
        let first = open_quiet(&dir, CATALOG_ID, None);
        assert_eq!(first.cap().unwrap(), default_cap_bytes(&dir), "a new cache");
        assert!(first.put_batch(&mut (0..10).map(|i| thumb(i, 50, 1, 100)).collect(), None).unwrap());
        // Another process sets a lower cap: the first one keeps to it at its next write.
        let second = open(&dir, 500);
        assert_eq!(first.cap().unwrap(), 500);
        assert!(first.put_batch(&mut vec![thumb(20, 80, 1, 100)], Some(ThumbHeight::of::<80>())).unwrap());
        assert!(first.totals().unwrap().0 <= 500);
        // Opened without one, the cap stays.
        drop(second);
        drop(open_quiet(&dir, CATALOG_ID, None));
        let usage = ThumbCache::read_usage(&cache_path(&dir)).unwrap().unwrap();
        assert_eq!((usage.cap, usage.bytes, usage.count), (500, first.totals().unwrap().0, first.totals().unwrap().1));
    }

    #[test]
    fn shrink_gives_pages_back() {
        let dir = run_folder(SCRATCH, "shrink").unwrap();
        let cache = open(&dir, i64::GIB);
        assert!(cache.put_batch(&mut (0..200).map(|i| thumb(i, 50, 1, 8000)).collect(), None).unwrap());
        let c = Connection::open(cache_path(&dir)).unwrap();
        c.execute_batch("DELETE FROM entries").unwrap();
        let free = || -> i64 { c.query_row("PRAGMA freelist_count", [], |r| r.get(0)).unwrap() };
        let before = free();
        assert!(before > 300, "{before}");
        cache.shrink().unwrap();
        assert!(free() <= SHRINK_ABOVE_PAGES, "{before} -> {}", free());
        // The whole of it, in passes until none gives more back: the same floor, and the call ends.
        assert!(cache.put_batch(&mut (0..200).map(|i| thumb(i, 50, 1, 8000)).collect(), None).unwrap());
        c.execute_batch("DELETE FROM entries").unwrap();
        cache.shrink_all().unwrap();
        assert!(free() <= SHRINK_ABOVE_PAGES, "shrink_all: {}", free());
    }

    #[test]
    fn touches_are_written_together() {
        let dir = run_folder(SCRATCH, "touch").unwrap();
        let cache = open(&dir, i64::GIB);
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        let c = Connection::open(cache_path(&dir)).unwrap();
        let last_used = || -> i64 { c.query_row("SELECT last_used FROM entries", [], |r| r.get(0)).unwrap() };
        // Shown an hour ago or more: touched (when the writer flushes); recently: left alone.
        c.execute_batch("UPDATE entries SET last_used = 1000").unwrap();
        assert_eq!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().unwrap().0,
            ThumbHeight::of::<100>()
        );
        assert_eq!(last_used(), 1000, "a touch waits for the flush");
        cache.flush();
        let touched = last_used();
        assert!(touched > unix_now() - 5);
        assert_eq!(c.execute("UPDATE entries SET last_used = ?1", [touched - 10]).unwrap(), 1);
        assert_eq!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().unwrap().0,
            ThumbHeight::of::<100>()
        );
        cache.flush();
        assert_eq!(last_used(), touched - 10);
        // Closing writes what's waiting.
        c.execute_batch("UPDATE entries SET last_used = 1000").unwrap();
        assert_eq!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().unwrap().0,
            ThumbHeight::of::<100>()
        );
        cache.close();
        assert!(last_used() > 1000);
    }

    #[test]
    fn retag_follows_the_file() {
        let dir = run_folder(SCRATCH, "retag").unwrap();
        let cache = open(&dir, i64::GIB);
        let mut batch = vec![thumb(1, 100, 5, 10), thumb(1, 200, 5, 10), thumb(2, 100, 5, 10)];
        assert!(cache.put_batch(&mut batch, None).unwrap());
        cache.retag(FileId::new(1), made(5, 1), made(9, 2)).unwrap();
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src_at(9, 2)).unwrap().is_some());
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<200>(), src_at(9, 2)).unwrap().is_some());
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(9)).unwrap().is_none());
        assert!(cache.get_nearest(FileId::new(2), ThumbHeight::of::<100>(), src(5)).unwrap().is_some());
        // Only from the mtime and the content generation it had.
        cache.retag(FileId::new(2), made(4, 1), made(9, 2)).unwrap();
        cache.retag(FileId::new(2), made(5, 3), made(9, 4)).unwrap();
        assert!(cache.get_nearest(FileId::new(2), ThumbHeight::of::<100>(), src(5)).unwrap().is_some());
    }

    #[test]
    fn reopened_it_keeps_what_it_held() {
        let dir = run_folder(SCRATCH, "reopen").unwrap();
        let cache = open(&dir, i64::GIB);
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        drop(cache);
        let cache = open(&dir, i64::GIB);
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_some());
        assert_eq!(cache.totals().unwrap(), (10, 1));
    }

    /// Opens the cache at `dir`, which must be refused: the error, and the file's bytes are left as they were.
    fn refused(dir: &Path) -> String {
        let bus = Arc::new(Bus::new(4));
        let open = ThumbCache::open(
            &cache_path(dir),
            CATALOG_ID,
            ThumbCap::from_bytes(i64::GIB),
            pg_model::versions::THUMBS_VERSION,
            bus,
        );
        open.err().map(|e| e.to_string()).unwrap_or_default()
    }

    /// A cache of a later layout is refused and left alone (plan D9): it is not started over.
    #[test]
    fn a_newer_layout_is_left_alone() {
        let dir = run_folder(SCRATCH, "newer-layout").unwrap();
        drop(open_quiet(&dir, CATALOG_ID, None));
        // A layout version a later build wrote (this build's is 1): a foreign value, named as a fixture.
        const FOREIGN_USER_STAMP: i64 = 7;
        Connection::open(cache_path(&dir))
            .unwrap()
            .execute_batch(&format!("PRAGMA user_version = {FOREIGN_USER_STAMP};"))
            .unwrap();
        let why = refused(&dir);
        assert!(why.contains("made by a later build"), "{why}");
        assert_eq!(pg_dbfile::user_version(&Connection::open(cache_path(&dir)).unwrap()).unwrap(), FOREIGN_USER_STAMP);
    }

    /// A cache of an earlier layout starts over, with its totals reset and its cap kept.
    #[test]
    fn another_layout_version_starts_over() {
        let dir = run_folder(SCRATCH, "layout").unwrap();
        drop(open_quiet(&dir, CATALOG_ID, Some(12345)));
        // A layout version an earlier build wrote: a foreign value, named as a fixture.
        const FOREIGN_USER_STAMP: i64 = 0;
        Connection::open(cache_path(&dir))
            .unwrap()
            .execute_batch(&format!("PRAGMA user_version = {FOREIGN_USER_STAMP};"))
            .unwrap();
        let (cache, reason, _, why) = open_started_over(&dir, CATALOG_ID, None);
        assert!(why.contains(&format!("layout version {FOREIGN_USER_STAMP}")), "{why}");
        assert_eq!(
            (reason, cache.totals().unwrap(), cache.cap().unwrap()),
            (StartOverReason::OtherBuild, (0, 0), 12345)
        );
    }

    /// Thumbnail pixels of a later build's are refused and left alone.
    #[test]
    fn a_newer_thumbnail_output_is_left_alone() {
        let dir = run_folder(SCRATCH, "newer-output").unwrap();
        drop(open_quiet(&dir, CATALOG_ID, None));
        let later = pg_model::versions::THUMB_OUTPUT_VERSION + 1;
        assert_eq!(
            Connection::open(cache_path(&dir))
                .unwrap()
                .execute("UPDATE meta SET value = ?1 WHERE key = 'thumb_output_version'", [later])
                .unwrap(),
            1
        );
        let why = refused(&dir);
        assert!(why.contains("made by a later build"), "{why}");
    }

    /// Thumbnail pixels of an earlier build's start the cache over: the pixels are not this build's.
    #[test]
    fn an_earlier_thumbnail_output_starts_over() {
        let dir = run_folder(SCRATCH, "earlier-output").unwrap();
        drop(open_quiet(&dir, CATALOG_ID, Some(12345)));
        assert_eq!(
            Connection::open(cache_path(&dir))
                .unwrap()
                .execute("UPDATE meta SET value = ?1 WHERE key = 'thumb_output_version'", [EARLIER_OUTPUT_STAMP])
                .unwrap(),
            1
        );
        // An output version an earlier build wrote: a foreign value, named as a fixture.
        const EARLIER_OUTPUT_STAMP: i64 = 0;
        let (cache, reason, _, why) = open_started_over(&dir, CATALOG_ID, None);
        assert!(why.contains(&format!("thumbnail output version {EARLIER_OUTPUT_STAMP}")), "{why}");
        assert_eq!(
            (reason, cache.totals().unwrap(), cache.cap().unwrap()),
            (StartOverReason::OtherBuild, (0, 0), 12345)
        );
    }

    #[test]
    fn a_new_cache_has_its_application_id_and_incremental_auto_vacuum() {
        let dir = run_folder(SCRATCH, "fresh-file").unwrap();
        drop(open_quiet(&dir, CATALOG_ID, None));
        let conn = Connection::open(cache_path(&dir)).unwrap();
        assert_eq!(pg_dbfile::application_id(&conn).unwrap(), APPLICATION_ID);
        assert_eq!(conn.query_row("PRAGMA auto_vacuum", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
        drop(conn);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_edited_table_starts_over_with_its_cap_kept() {
        let dir = run_folder(SCRATCH, "edited-cache").unwrap();
        drop(open_quiet(&dir, CATALOG_ID, Some(12345)));
        Connection::open(cache_path(&dir))
            .unwrap()
            .execute_batch("ALTER TABLE entries ADD COLUMN extra INTEGER;")
            .unwrap();
        let (cache, reason, path, why) = open_started_over(&dir, CATALOG_ID, None);
        assert!(why.contains("entries"), "{why}");
        assert_eq!((reason, path), (StartOverReason::OtherBuild, dir.join("thumbs.sqlite.stale")));
        assert_eq!((cache.totals().unwrap(), cache.cap().unwrap()), ((0, 0), 12345));
        drop(cache);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file with this cache's tables but another application id is not ours to delete: it is refused, as it is.
    #[test]
    fn another_applications_file_is_refused_and_left_alone() {
        let dir = run_folder(SCRATCH, "app-id-cache").unwrap();
        drop(open_quiet(&dir, CATALOG_ID, Some(999)));
        Connection::open(cache_path(&dir)).unwrap().pragma_update(None, "application_id", 9).unwrap();
        let e = ThumbCache::open(
            &cache_path(&dir),
            CATALOG_ID,
            None,
            pg_model::versions::THUMBS_VERSION,
            Arc::new(Bus::new(1)),
        )
        .err()
        .expect("refused");
        assert!(format!("{e:#}").contains("left alone"), "{e:#}");
        assert_eq!(pg_dbfile::application_id(&Connection::open(cache_path(&dir)).unwrap()).unwrap(), 9);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An earlier build's cache, with this cache's tables and no application id (0), is not ours to delete: only the
    /// cache's own id makes a file ours. It is refused and its bytes are unchanged.
    #[test]
    fn a_cache_with_no_application_id_is_refused_and_left_as_it_was() {
        let dir = run_folder(SCRATCH, "id-zero-cache").unwrap();
        drop(open_quiet(&dir, CATALOG_ID, Some(999)));
        Connection::open(cache_path(&dir)).unwrap().pragma_update(None, "application_id", 0).unwrap();
        let before = std::fs::read(cache_path(&dir)).unwrap();
        let e = ThumbCache::open(
            &cache_path(&dir),
            CATALOG_ID,
            None,
            pg_model::versions::THUMBS_VERSION,
            Arc::new(Bus::new(1)),
        )
        .err()
        .expect("refused");
        assert!(format!("{e:#}").contains("application id 0"), "{e:#}");
        assert_eq!(std::fs::read(cache_path(&dir)).unwrap(), before, "the file is untouched");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A database that is not a cache (tables of its own, no cache's application id) is refused and left as it was.
    #[test]
    fn a_database_that_is_not_a_cache_is_refused_and_left_as_it_was() {
        let dir = run_folder(SCRATCH, "foreign-db").unwrap();
        Connection::open(cache_path(&dir)).unwrap().execute_batch("CREATE TABLE notes(text TEXT);").unwrap();
        let before = std::fs::read(cache_path(&dir)).unwrap();
        let e = ThumbCache::open(
            &cache_path(&dir),
            CATALOG_ID,
            None,
            pg_model::versions::THUMBS_VERSION,
            Arc::new(Bus::new(1)),
        )
        .err()
        .expect("refused");
        assert!(format!("{e:#}").contains("left alone"), "{e:#}");
        assert_eq!(std::fs::read(cache_path(&dir)).unwrap(), before);
        assert!(!bad_path(&dir).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Where a damaged cache in `dir` is moved aside to.
    fn bad_path(dir: &Path) -> PathBuf {
        dir.join("thumbs.sqlite.bad")
    }

    /// Opens the cache in `dir`, whose file holds `damaged`: it is moved aside to `.bad` whole, a new cache takes the
    /// name, and the one event says why and where the old file went: the reason and the detail.
    fn opens_over_damage(dir: &Path, damaged: &[u8]) -> (StartOverReason, String) {
        let (cache, reason, path, why) = open_started_over(dir, CATALOG_ID, None);
        assert!(why.contains("thumbs.sqlite.bad"), "{why}");
        assert_eq!(path, bad_path(dir), "the event names where the old file went");
        assert!(matches!(reason, StartOverReason::Damaged | StartOverReason::NotADatabase), "{reason:?}");
        assert_eq!(std::fs::read(bad_path(dir)).unwrap(), damaged, "the old bytes are kept");
        assert_eq!(cache.totals().unwrap(), (0, 0));
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_some());
        drop(cache);
        (reason, why)
    }

    /// A file that is not a database at all is moved aside and made anew: the cache holds derived data only.
    #[test]
    fn a_file_that_is_not_a_database_is_moved_aside() {
        let dir = run_folder(SCRATCH, "foreign-cache").unwrap();
        std::fs::write(cache_path(&dir), vec![b'x'; 8192]).unwrap();
        let (reason, why) = opens_over_damage(&dir, &[b'x'; 8192]);
        assert!(why.contains("not a database"), "{why}");
        assert_eq!(reason, StartOverReason::NotADatabase);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A cache of 400 entries (twenty batches of twenty), closed (its WAL merged), with the day's check of its totals due
    /// at the next open: its bytes, its page size, and the pages of `entries` below its root (`pages_below`).
    fn closed_cache_due_a_check(dir: &Path) -> (Vec<u8>, usize, Vec<usize>) {
        let cache = open_quiet(dir, CATALOG_ID, None);
        for i in 0..20 {
            let mut batch: Vec<Thumb> = (0..20).map(|j| thumb(i * 20 + j, 100, 5, 2000)).collect();
            assert!(cache.put_batch(&mut batch, None).unwrap());
        }
        drop(cache);
        let conn = Connection::open(cache_path(dir)).unwrap();
        conn.execute_batch("UPDATE meta SET value = 0 WHERE key = 'healed'").unwrap();
        let page: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0)).unwrap();
        drop(conn);
        assert!(!dir.join("thumbs.sqlite-wal").exists(), "the WAL is merged");
        let conn = Connection::open(cache_path(dir)).unwrap();
        let root: i64 = conn
            .query_row("SELECT rootpage FROM sqlite_schema WHERE type = 'table' AND name = 'entries'", [], |r| r.get(0))
            .unwrap();
        drop(conn);
        let bytes = std::fs::read(cache_path(dir)).unwrap();
        let page = usize::try_from(page).unwrap();
        let below = pages_below(&bytes, page, u32::try_from(root).unwrap());
        (bytes, page, below)
    }

    /// The pages of the b-tree of `root` below its root, in the file `bytes` of `page`-byte pages, from the file's pointer
    /// map (page 2: five bytes a page from page 3, the page's type and its parent; a b-tree page below a root is type 5).
    /// Only the table's own pages are named: the schema (`sqlite_schema`, whose pages an open reads, and which can be
    /// more than the first pages) and the other roots are not among them.
    fn pages_below(bytes: &[u8], page: usize, root: u32) -> Vec<usize> {
        let count = bytes.len() / page;
        assert!(count <= 2 + page / 5, "one pointer-map page covers {} pages; the file has {count}", page / 5);
        let entry = |n: usize| -> (u8, u32) {
            let at = page + (n - 3) * 5;
            (bytes[at], u32::from_be_bytes([bytes[at + 1], bytes[at + 2], bytes[at + 3], bytes[at + 4]]))
        };
        let mut found: Vec<usize> = Vec::new();
        let mut parents = vec![root];
        while let Some(parent) = parents.pop() {
            for n in 3..=count {
                let (kind, of) = entry(n);
                if kind == 5 && of == parent && !found.contains(&n) {
                    found.push(n);
                    parents.push(u32::try_from(n).unwrap());
                }
            }
        }
        found.sort_unstable();
        found
    }

    /// Damages the pages `pages` (1-based numbers, `page` bytes each) of the file `bytes`: each is filled with 0xEE, a page
    /// type no b-tree page has.
    fn damage_pages(bytes: &mut [u8], page: usize, pages: &[usize]) {
        assert!(!pages.is_empty(), "the entries have pages below their root");
        for &n in pages {
            bytes[(n - 1) * page..n * page].fill(0xEE);
        }
    }

    /// A real cache whose body is garbage after its header: moved aside and made anew.
    #[test]
    fn a_cache_with_a_garbage_body_is_moved_aside() {
        let dir = run_folder(SCRATCH, "garbage-body").unwrap();
        let (mut bytes, _, _) = closed_cache_due_a_check(&dir);
        for (i, b) in bytes.iter_mut().enumerate().skip(100) {
            *b = u8::try_from(i % 251).unwrap() ^ 0xA5;
        }
        std::fs::write(cache_path(&dir), &bytes).unwrap();
        assert!(matches!(opens_over_damage(&dir, &bytes).0, StartOverReason::Damaged | StartOverReason::NotADatabase));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A real cache cut to half its pages (a disk full, a copy cut short). Its header names more pages than the file holds,
    /// and SQLite refuses such a file at its first read (malformed), so the open finds it damaged and moves it aside: the
    /// check never runs on it. (The check's own finds are damage in the entries' pages of a whole file, above.)
    #[test]
    fn a_truncated_cache_is_found_at_the_open_and_moved_aside() {
        let dir = run_folder(SCRATCH, "truncated").unwrap();
        let (bytes, page, _) = closed_cache_due_a_check(&dir);
        let cut = &bytes[..bytes.len() / page / 2 * page];
        std::fs::write(cache_path(&dir), cut).unwrap();
        assert!(matches!(opens_over_damage(&dir, cut).0, StartOverReason::Damaged | StartOverReason::NotADatabase));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Damage among the entries, past the pages an open reads, is found by the check, not by the open: the open succeeds
    /// and the check records the damage (the file stays where it is, and the check is not recorded as done). The next
    /// open moves the file aside and makes a new one, as it does damage found at an open.
    #[test]
    fn damage_found_by_the_check_is_moved_aside_at_the_next_open() {
        let dir = run_folder(SCRATCH, "heal-damage").unwrap();
        let (mut bytes, page, below) = closed_cache_due_a_check(&dir);
        damage_pages(&mut bytes, page, &below);
        std::fs::write(cache_path(&dir), &bytes).unwrap();
        assert_found_by_the_check_then_moved_aside(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The same damage on an open that passes a cap: the cap is written at that open (it does not wait for the check), so
    /// the damaged file holds it; the next open moves the file aside and takes the cap it is given.
    #[test]
    fn damage_found_by_the_check_on_an_open_with_a_cap_is_moved_aside_at_the_next_open() {
        let dir = run_folder(SCRATCH, "heal-damage-cap").unwrap();
        let (mut bytes, page, below) = closed_cache_due_a_check(&dir);
        damage_pages(&mut bytes, page, &below);
        std::fs::write(cache_path(&dir), &bytes).unwrap();
        let cache = open_quiet(&dir, CATALOG_ID, Some(12345));
        assert_eq!(cache.cap().unwrap(), 12345);
        wait_for_recorded_damage(&dir);
        drop(cache);
        assert!(!bad_path(&dir).exists(), "the open file is not moved aside");
        assert_eq!(healed_marks(&dir), 0, "the check did not finish, so it is not recorded");
        let (cache, reason, path, _) = open_started_over(&dir, CATALOG_ID, Some(54321));
        assert_eq!((reason, path), (StartOverReason::Damaged, bad_path(&dir)));
        assert_eq!(cache.cap().unwrap(), 54321, "the new file takes the cap it is given");
        drop(cache);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Opens the damaged cache in `dir` (quietly: no event is expected), lets its check run until it records the damage, and
    /// closes it. The check's walk runs between the writer's ops and stops at the damage, so this waits for the record
    /// (`meta.damaged`) rather than for a flush, which does not wait for the walk. Then it checks that the file was not moved
    /// aside and the check was not recorded as done, and that the next open moves the file aside (the reason is
    /// `Damaged`, and the old bytes, with the record, are kept).
    fn assert_found_by_the_check_then_moved_aside(dir: &Path) {
        let cache = open_quiet(dir, CATALOG_ID, None);
        wait_for_recorded_damage(dir);
        drop(cache);
        assert!(!bad_path(dir).exists(), "the open file is not moved aside");
        assert_eq!(healed_marks(dir), 0, "the check did not finish, so it is not recorded");
        let damaged = std::fs::read(cache_path(dir)).unwrap();
        let (cache, reason, path, why) = open_started_over(dir, CATALOG_ID, None);
        assert_eq!((reason, path), (StartOverReason::Damaged, bad_path(dir)));
        assert!(why.contains("found damage"), "{why}");
        assert_eq!(std::fs::read(bad_path(dir)).unwrap(), damaged, "the old bytes, with the record, are kept");
        assert_eq!(cache.totals().unwrap(), (0, 0));
        drop(cache);
    }

    /// Waits (up to ten seconds) until the check in the cache in `dir` has recorded damage (`meta.damaged`), read through
    /// a second connection; fails if it never does.
    fn wait_for_recorded_damage(dir: &Path) {
        for _ in 0..1000 {
            let recorded: i64 = Connection::open(cache_path(dir))
                .unwrap()
                .query_row("SELECT count(*) FROM meta WHERE key = 'damaged'", [], |r| r.get(0))
                .unwrap();
            if recorded == 1 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the check recorded no damage in {}", dir.display());
    }

    /// Whether the check is recorded as done in the cache in `dir` (1), or not (0): `meta.healed` holds the second it was
    /// done, so a row a test put back to 0 is not done.
    fn healed_marks(dir: &Path) -> i64 {
        Connection::open(cache_path(dir))
            .unwrap()
            .query_row("SELECT count(*) FROM meta WHERE key = 'healed' AND value > 0", [], |r| r.get(0))
            .unwrap()
    }

    /// A damaged cache that another program has open is not moved: the open fails, and the file stays as it was.
    #[test]
    fn a_damaged_cache_another_program_holds_is_not_moved() {
        let dir = run_folder(SCRATCH, "damaged-held").unwrap();
        std::fs::write(cache_path(&dir), vec![b'x'; 8192]).unwrap();
        let held = pg_dbfile::Live::shared(&cache_path(&dir)).unwrap().unwrap();
        let e = ThumbCache::open(
            &cache_path(&dir),
            CATALOG_ID,
            None,
            pg_model::versions::THUMBS_VERSION,
            Arc::new(Bus::new(1)),
        )
        .err()
        .expect("refused");
        assert!(format!("{e:#}").contains("another program has it open"), "{e:#}");
        assert_eq!(std::fs::read(cache_path(&dir)).unwrap(), vec![b'x'; 8192]);
        assert!(!bad_path(&dir).exists());
        drop(held);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn two_writers_share_one_file() {
        let dir = run_folder(SCRATCH, "two").unwrap();
        let a = open(&dir, i64::GIB);
        let b = open(&dir, i64::GIB);
        std::thread::scope(|s| {
            // Both writers run at once: every handle is made before any is joined.
            let writers = [(&a, 0), (&b, 1000)].map(|(cache, base)| {
                s.spawn(move || {
                    for i in 0..200 {
                        assert!(
                            cache
                                .put_batch(
                                    &mut vec![thumb(base + i, 100, 1, 10 + usize::try_from(i % 7).unwrap())],
                                    None
                                )
                                .unwrap()
                        );
                    }
                })
            });
            for writer in writers {
                writer.join().unwrap();
            }
        });
        let (kept, actual) = totals_and_sum(&dir);
        assert_eq!(kept, actual);
        assert_eq!(kept.1, 400);
    }

    #[test]
    fn totals_survive_any_sequence() {
        let dir = run_folder(SCRATCH, "sequence").unwrap();
        let cache = open(&dir, 5_000);
        // A fixed pseudo-random walk over puts (new and replacing), on-demand puts, evictions and retags.
        let mut rng = pg_testrng::Rng::new(0x9E37_79B9_7F4A_7C15);
        let mut next = |n: u64| rng.next_u64() % n;
        // The batches stored: a batch the cache refuses for want of room is stored nothing, which the walk allows.
        let mut stored = 0usize;
        for _ in 0..600 {
            let (file, height, size) = (
                i64::try_from(next(60)).unwrap(),
                [64, 128, 256][usize::try_from(next(3)).unwrap()],
                20 + usize::try_from(next(400)).unwrap(),
            );
            match next(4) {
                0 => {
                    stored += usize::from(
                        cache
                            .put_batch(&mut vec![thumb(file, height, 1, size), thumb(file + 1, height, 1, size)], None)
                            .unwrap(),
                    );
                }
                1 => {
                    stored += usize::from(
                        cache
                            .put_batch(
                                &mut vec![thumb(file, height, 1, size)],
                                Some(ThumbHeight::new(height).expect("a height the cache holds")),
                            )
                            .unwrap(),
                    );
                }
                2 => cache.put(thumb(file, height, 1, size)),
                _ => cache.retag(FileId::new(file), made(1, 1), made(1, 1)).unwrap(),
            }
        }
        cache.flush();
        let (kept, actual) = totals_and_sum(&dir);
        assert_eq!(kept, actual);
        assert!(stored > 0, "the walk stored a batch");
        assert!(kept.0 <= 5_000);
        // The height totals and the chunk totals are the recount too, after every kind of write in the walk.
        assert_recounted(&dir);
    }

    /// Opening a cache of a million entries reads its totals, not its entries: the open returns in well under 10 ms, and the
    /// check (due) runs afterwards on the writer. Ignored by default, since it builds a million-entry file and times the open:
    /// run it on its own, in a release build (`cargo test -p pg-thumbcache --release -- --ignored open_returns_quickly`).
    #[test]
    #[ignore = "builds a 1M-entry cache and times the open: run on its own, in release, with --ignored"]
    fn open_returns_quickly_on_a_big_cache() {
        let dir = run_folder(SCRATCH, "big-open").unwrap();
        drop(open(&dir, 1_000 * i64::GIB));
        {
            let file = Connection::open(cache_path(&dir)).unwrap();
            file.execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000000)
                 INSERT INTO entries(id, file_id, height, mtime, rotation, content_gen, format, bytes, last_used)
                 SELECT i, i, 100, 1, 0, 1, 'jpeg', 100, 0 FROM n;",
            )
            .unwrap();
            file.execute_batch("UPDATE meta SET value = 0 WHERE key = 'healed'").unwrap();
        }
        let started = std::time::Instant::now();
        let cache = open_quiet(&dir, CATALOG_ID, None);
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_millis(10), "the open took {took:?}");
        wait_healed(&dir);
        drop(cache);
        assert_recounted(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A cache of an earlier layout starts over with its cap kept. Here the layout is the same at the same version, except that
    /// its entries' eviction index had another name and key, so its schema differs from this build's and it is started over.
    #[test]
    fn a_cache_of_the_previous_layout_starts_over() {
        let dir = run_folder(SCRATCH, "previous-layout").unwrap();
        drop(open_quiet(&dir, CATALOG_ID, Some(4321)));
        Connection::open(cache_path(&dir))
            .unwrap()
            .execute_batch(
                "DROP INDEX entries_height_lru; CREATE INDEX entries_lru ON entries(last_used, height, bytes);",
            )
            .unwrap();
        let (cache, reason, _, why) = open_started_over(&dir, CATALOG_ID, None);
        assert!(why.contains("entries_height_lru"), "{why}");
        assert_eq!((reason, cache.cap().unwrap()), (StartOverReason::OtherBuild, 4321));
        drop(cache);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Waits (ten seconds at most) until the cache's day check is recorded as done (`meta.healed`). A check queued at open
    /// runs on the writer, so a test that changes the totals waits for it first.
    fn wait_healed(dir: &Path) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if healed_marks(dir) == 1 {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "the check never finished");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The cache's counters are each the recount of its entries (`maintenance::assert_exact`), as a second connection sees them.
    fn assert_recounted(dir: &Path) {
        crate::maintenance::assert_exact(&Connection::open(cache_path(dir)).unwrap());
    }

    #[test]
    fn heal_fixes_drifted_totals() {
        let dir = run_folder(SCRATCH, "heal").unwrap();
        let cache = open(&dir, i64::GIB);
        wait_healed(&dir);
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10), thumb(2, 100, 5, 20)], None).unwrap());
        let mut file = Connection::open(cache_path(&dir)).unwrap();
        file.execute_batch("UPDATE totals SET bytes = 999, count = 7").unwrap();
        assert_eq!(heal_all(&mut file).unwrap(), Some(Drift { kept: (999, 7), actual: (30, 2) }));
        assert_eq!(cache.totals().unwrap(), (30, 2));
        assert_eq!(heal_all(&mut file).unwrap(), None);
        assert_recounted(&dir);
    }

    /// The check is exact while other writers change the cache: the totals and one chunk's row are set wrong, the check is due,
    /// and a second instance of the file puts thumbnails while the check walks the chunks. When the check is done, every
    /// counter is the recount, and the check's fix was published by a writer.
    #[test]
    fn the_check_is_exact_under_puts_from_another_instance() {
        let dir = run_folder(SCRATCH, "heal-concurrent").unwrap();
        drop(open(&dir, i64::GIB));
        wait_healed(&dir);
        {
            // Entries in four chunks (ids 1, 70,000, 140,000 and 200,000 are chunks 0 to 3), by the triggers.
            let file = Connection::open(cache_path(&dir)).unwrap();
            file.execute_batch(
                "INSERT INTO entries(id, file_id, height, mtime, rotation, content_gen, format, bytes, last_used) VALUES
                    (1, 1, 100, 5, 0, 1, 'jpeg', 10, 0), (70000, 2, 100, 5, 0, 1, 'jpeg', 20, 0),
                    (140000, 3, 200, 5, 0, 1, 'jpeg', 30, 0), (200000, 4, 200, 5, 0, 1, 'jpeg', 40, 0);
                 UPDATE totals SET bytes = 999, count = 7;
                 UPDATE chunk_heights SET count = 9 WHERE chunk = 1;
                 UPDATE meta SET value = 0 WHERE key = 'healed';",
            )
            .unwrap();
        }
        let bus = Arc::new(Bus::new(64));
        let events = bus.subscribe();
        let check =
            ThumbCache::open(&cache_path(&dir), CATALOG_ID, None, pg_model::versions::THUMBS_VERSION, bus.clone())
                .unwrap();
        let puts =
            ThumbCache::open(&cache_path(&dir), CATALOG_ID, None, pg_model::versions::THUMBS_VERSION, bus).unwrap();
        std::thread::scope(|s| {
            s.spawn(|| {
                for i in 0..200 {
                    assert!(puts.put_batch(&mut vec![thumb(1000 + i, 100, 5, 10)], None).unwrap());
                }
            })
            .join()
            .unwrap();
        });
        wait_healed(&dir);
        drop(check);
        drop(puts);
        assert_recounted(&dir);
        let taken = events.take().items;
        assert!(taken.iter().any(|e| matches!(e, Event::TotalsFixed { .. })), "{taken:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_closed_cache_takes_no_more_writes_and_still_reads() {
        let dir = run_folder(SCRATCH, "closed").unwrap();
        let cache = open(&dir, i64::MIB);
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        cache.close();
        let refused = cache.put_batch(&mut vec![thumb(2, 100, 5, 20)], None).unwrap_err();
        assert!(refused.to_string().contains("closed"), "{refused:#}");
        assert_eq!(cache.totals().unwrap(), (10, 1));
    }

    /// A closed cache lets go of its file's shared hold at once, even while it is still referenced (a service that outlives
    /// the app's shutdown keeps the cache): an exclusive hold on the file succeeds, so the file can be removed.
    #[test]
    fn a_closed_cache_lets_go_of_its_file_while_it_is_still_referenced() {
        let dir = run_folder(SCRATCH, "closed-hold").unwrap();
        let cache = open(&dir, i64::MIB);
        assert!(pg_dbfile::Live::exclusive(&cache_path(&dir)).unwrap().is_none(), "an open cache holds its file");
        cache.close();
        assert!(pg_dbfile::Live::exclusive(&cache_path(&dir)).unwrap().is_some(), "a closed cache holds nothing");
        // Closing again is a no-op: the hold is taken once.
        cache.close();
        drop(cache);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A check queued by an open publishes its fix from the writer, when the writer makes it: not before `open` returns.
    #[test]
    fn a_check_queued_at_open_publishes_the_fix_it_makes() {
        let dir = run_folder(SCRATCH, "fix-event").unwrap();
        drop(open(&dir, i64::GIB));
        wait_healed(&dir);
        // A day on (the last check is put back a day), so this open queues a check, which fixes the totals.
        let file = Connection::open(cache_path(&dir)).unwrap();
        file.execute_batch("UPDATE totals SET bytes = 999, count = 7").unwrap();
        file.execute_batch("UPDATE meta SET value = 0 WHERE key = 'healed'").unwrap();
        let bus = Arc::new(Bus::new(4));
        let events = bus.subscribe();
        let cache = ThumbCache::open(
            &cache_path(&dir),
            CATALOG_ID,
            ThumbCap::from_bytes(i64::GIB),
            pg_model::versions::THUMBS_VERSION,
            bus,
        )
        .unwrap();
        let mut seen = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !seen.iter().any(|e| matches!(e, Event::TotalsFixed { .. })) && std::time::Instant::now() < deadline {
            seen.extend(events.take().items);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(seen, vec![Event::TotalsFixed { kept: (999, 7), actual: (0, 0) }]);
        drop(cache);
        assert_recounted(&dir);
    }

    #[test]
    fn the_totals_are_checked_at_most_once_a_day() {
        let dir = run_folder(SCRATCH, "heal-daily").unwrap();
        drop(open(&dir, i64::GIB));
        wait_healed(&dir);
        Connection::open(cache_path(&dir)).unwrap().execute_batch("UPDATE totals SET bytes = 999, count = 7").unwrap();
        // Within the day of the last check, an open doesn't queue one: the drift stays until the next day's open.
        let bus = Arc::new(Bus::new(4));
        let events = bus.subscribe();
        let cache = ThumbCache::open(
            &cache_path(&dir),
            CATALOG_ID,
            ThumbCap::from_bytes(i64::GIB),
            pg_model::versions::THUMBS_VERSION,
            bus,
        )
        .unwrap();
        // Flushed: the writer has taken everything the open queued, and that was nothing.
        cache.flush();
        assert!(events.take().items.is_empty());
        drop(cache);
        let file = Connection::open(cache_path(&dir)).unwrap();
        assert_eq!(file.query_row("SELECT count FROM totals", [], |r| r.get::<_, i64>(0)).unwrap(), 7);
    }

    /// On Windows, a cache in a folder whose name has no UTF-8 form is made, and opened again, through the alias its
    /// caller opens it by (`pg_platform::sqlite::openable_folder`): the file is in the folder itself.
    #[cfg(windows)]
    #[test]
    fn a_cache_in_a_folder_without_a_utf8_name_is_opened_through_an_alias() {
        let dir = run_folder(SCRATCH, "odd-folder").unwrap();
        let folder = dir.join(pg_platform::names::os_name(&pg_model::name::Name::from_raw(b"cache\xED\xA0\x80")));
        std::fs::create_dir_all(&folder).unwrap();
        let alias = pg_platform::sqlite::openable_folder(&folder, &dir.join("aliases")).unwrap();
        assert_ne!(alias, folder, "SQLite can't name the folder: it is opened through an alias");
        drop(open(&alias, i64::GIB));
        assert!(cache_path(&folder).exists(), "the cache file is in the folder");
        drop(open(&alias, i64::GIB));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The cache's side of the sweep (section 10, D11): the files it has entries of, each once, in id order, up to the
    /// bound it is given. The merge with the catalog's ids is the library's (`pg_library::removals::sweep_orphans`).
    #[test]
    fn the_entry_ids_stream_each_file_once_in_order_up_to_the_bound() {
        let dir = run_folder(SCRATCH, "sweep").unwrap();
        let cache = open(&dir, i64::GIB);
        // Entries for three files, written out of id order: the stream is in id order all the same.
        let mut batch: Vec<Thumb> = [3, 1, 2].into_iter().map(|id| thumb(id, 100, 5, 95)).collect();
        assert!(cache.put_batch(&mut batch, Some(ThumbHeight::of::<100>())).unwrap());
        let gone = FileId::new(2);
        let entries = || -> i64 {
            rusqlite::Connection::open(cache_path(&dir))
                .unwrap()
                .query_row("SELECT count(*) FROM entries", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(entries(), 3, "one entry for each file");
        let streamed = |upto: i64| -> Vec<i64> {
            cache
                .with_entry_ids(upto, |next| {
                    let mut out = Vec::new();
                    while let Some(id) = next().unwrap() {
                        out.push(id.get());
                    }
                    out
                })
                .unwrap()
        };
        assert_eq!(streamed(i64::MAX), [1, 2, 3], "every file once, in order");
        assert_eq!(streamed(gone.get() - 1), [1], "up to the bound, and no further");
        cache.forget_many(&[gone]).unwrap();
        assert_eq!(entries(), 2, "a forgotten file's entry goes");
    }

    /// The usage of a cache another process holds for a start over is not read (the read waits for the hold, and gives
    /// up): a read holds the cache shared while it reads, as the cache's own connections do.
    #[test]
    fn read_usage_is_refused_while_a_start_over_holds_the_cache() {
        let dir = run_folder(SCRATCH, "usage-held").unwrap();
        drop(open(&dir, i64::GIB));
        let held = pg_dbfile::Live::exclusive(&cache_path(&dir)).unwrap().expect("free");
        assert!(ThumbCache::read_usage(&cache_path(&dir)).is_err(), "held for a start over: not read");
        drop(held);
        assert!(ThumbCache::read_usage(&cache_path(&dir)).unwrap().is_some(), "read once free");
    }

    /// A cache file whose check fails is not "no cache file": the read is an error, and no usage is reported for it.
    #[test]
    fn read_usage_of_a_file_that_cannot_be_checked_is_an_error() {
        let dir = run_folder(SCRATCH, "usage-unchecked").unwrap();
        // A NUL is a name the OS refuses: its check fails (not NotFound), so the file is not absent.
        assert!(
            ThumbCache::read_usage(&dir.join("thumbs\0cache")).is_err(),
            "a file that can't be checked is no usage"
        );
    }

    #[test]
    fn a_cache_of_another_catalog_starts_over() {
        let dir = run_folder(SCRATCH, "other-catalog").unwrap();
        let cache = open(&dir, 12345);
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        drop(cache);
        let (reopened, reason, path, why) = open_started_over(&dir, "rebuilt", None);
        assert!(why.contains("another catalog"), "{why}");
        assert_eq!((reason, path), (StartOverReason::OtherCatalog, dir.join("thumbs.sqlite.stale")));
        assert!(
            reopened.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_none(),
            "file 1 is another file now"
        );
        assert_eq!((reopened.totals().unwrap(), reopened.cap().unwrap()), ((0, 0), 12345));
        // Open elsewhere: it can't be deleted, so it isn't used.
        let e = ThumbCache::open(
            &cache_path(&dir),
            CATALOG_ID,
            None,
            pg_model::versions::THUMBS_VERSION,
            Arc::new(Bus::new(1)),
        )
        .err()
        .expect("refused");
        assert!(format!("{e:#}").contains("another catalog"), "{e:#}");
    }

    #[test]
    fn a_cache_of_an_earlier_layout_starts_over() {
        let dir = run_folder(SCRATCH, "earlier-layout").unwrap();
        // Before the catalog id and the watermarks: no `meta`, no `checked`.
        let old = Connection::open(dir.join("thumbs.sqlite")).unwrap();
        old.execute_batch(
            "CREATE TABLE entries(file_id INTEGER, height INTEGER); INSERT INTO entries VALUES (1, 100);
             CREATE TABLE limits(id INTEGER PRIMARY KEY, cap INTEGER NOT NULL); INSERT INTO limits VALUES (1, 777);
             PRAGMA user_version = 1;",
        )
        .unwrap();
        // Ours, of an earlier layout: the file carries this cache's application id (without it, the file is another
        // program's, and is left alone).
        old.pragma_update(None, "application_id", APPLICATION_ID).unwrap();
        drop(old);
        let (cache, reason, _, why) = open_started_over(&dir, CATALOG_ID, None);
        assert!(why.contains("entries"), "{why}");
        assert_eq!(reason, StartOverReason::OtherBuild);
        assert_eq!((cache.totals().unwrap(), cache.cap().unwrap()), ((0, 0), 777), "empty, its cap kept");
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_some());
    }

    /// An earlier layout whose `limits` has no `cap` column is started over with the default cap: there is no cap to
    /// keep, and reading the missing one is not an error (that would keep the cache from opening at all).
    #[test]
    fn an_earlier_limits_without_a_cap_starts_over_with_the_default() {
        let dir = run_folder(SCRATCH, "earlier-limits").unwrap();
        let old = Connection::open(dir.join("thumbs.sqlite")).unwrap();
        old.execute_batch(
            "CREATE TABLE entries(file_id INTEGER, height INTEGER);
             CREATE TABLE limits(id INTEGER PRIMARY KEY); INSERT INTO limits VALUES (1);
             PRAGMA user_version = 1;",
        )
        .unwrap();
        old.pragma_update(None, "application_id", APPLICATION_ID).unwrap();
        drop(old);
        let (cache, reason, _, _) = open_started_over(&dir, CATALOG_ID, None);
        assert_eq!(reason, StartOverReason::OtherBuild);
        assert_eq!((cache.totals().unwrap(), cache.cap().unwrap()), ((0, 0), default_cap_bytes(&dir)));
        drop(cache);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn disabled_keeps_nothing() {
        let cache = ThumbCache::disabled();
        cache.put(thumb(1, 100, 5, 10));
        assert!(!cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap());
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_none());
        assert_eq!(cache.totals().unwrap(), (0, 0));
        cache.flush();
        cache.close();
    }
}
