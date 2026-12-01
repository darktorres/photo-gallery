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
//! are one row kept by triggers, so nothing ever sums the entries. Opening reads the totals, not the entries: they
//! are checked against the entries at most once a day (`HEAL_INTERVAL`, a scan of the entries' sizes), so opening
//! costs the same at any size except on that day's first open. The totals are right for every connection and
//! process that writes the file (the app, `pg-driver run`).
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
pub use types::{Effect, EntryRow, Event, FORMAT_JPEG, Pending, Snapshot, Source, Thumb, ThumbWork, Usage};

use std::path::{Path, PathBuf};

use pg_model::cache::ThumbCap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use pg_jobs::events::Bus;
use pg_jobs::service::Service;
use pg_model::ids::FileId;
use pg_model::size::ThumbHeight;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::config::TOUCH_AGE;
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
pub struct ThumbCache {
    store: Option<Store>,
    /// The cache file's path, as `open` was given it (`None` when disabled): [`ThumbCache::path`].
    path: Option<PathBuf>,
    suspended: AtomicBool,
    /// The bus the cache's events go to (the reads' events here; the writer's on its own thread). `None` when disabled,
    /// and taken by [`ThumbCache::close`]: a cache that is closed holds no bus, so the bus's subscribers see it end.
    events: Mutex<Option<Arc<Bus<Event>>>>,
    /// Whether the last read ([`ThumbCache::show_nearest_into`]) failed: its failure is told once, and the next good read
    /// says it is over.
    read_failing: AtomicBool,
}

/// The part of the nearest-thumbnail query that picks the entry, which `get_nearest_into` and `nearest_height` share (each
/// selects its own columns): the file's entries made from the source, with their JPEG (`EXISTS`: an entry without its
/// JPEG is no entry), the one whose height is the smallest at least `?2`, else the largest below it.
macro_rules! nearest_from {
    () => {
        "FROM entries e WHERE e.file_id = ?1 AND e.mtime = ?3 AND e.rotation = ?4
         AND EXISTS (SELECT 1 FROM data WHERE id = e.id)
         ORDER BY e.height < ?2, abs(e.height - ?2) LIMIT 1"
    };
}

impl ThumbCache {
    /// Open (or create) the cache in the catalog folder `dir` for the catalog `catalog_id` (`Catalog::catalog_id`)
    /// and start its writer. A cache of another catalog is deleted and made anew (its cap kept); one another process
    /// has open can't be, and fails (as does a writer thread that can't be spawned). With `cap_bytes`, that is the
    /// cache's cap from now on, for every process (one far over it comes down at the next write); without, the cap
    /// stays as it is ([`default_cap_bytes`] for a new cache). The totals are checked against the entries once here
    /// (`heal`, if the last check was `HEAL_INTERVAL` ago or more), a fix published on `events` before this returns:
    /// subscribe first. A file SQLite finds damaged, or that is not a database at all, is moved aside to
    /// `thumbs.sqlite.bad` and made anew (an [`Event::StartedOver`] says so): damage in the file's header or layout is
    /// found here; damage SQLite finds in the entries' pages only at the day's check of the totals, so up to a day
    /// late. No check reads a JPEG's bytes: a thumbnail that doesn't decode is found by the reader.
    /// `thumbs_version` is the thumbnailer's (`pg_model::versions::THUMBS_VERSION`): a file whose mark is
    /// another forgets how far each height was checked, so the next passes look at every file again.
    pub fn open(
        path: &Path,
        catalog_id: &str,
        cap: Option<ThumbCap>,
        thumbs_version: i64,
        events: Arc<Bus<Event>>,
    ) -> Result<ThumbCache> {
        let OpenedWriter { conn, started_over, drift, live } =
            open_writer(path, catalog_id, cap.map(ThumbCap::bytes), thumbs_version)?;
        if let Some((why, old)) = started_over {
            events.publish(Event::StartedOver { reason: why.reason, path: old, detail: why.detail });
        }
        if let Some(Drift { kept, actual }) = drift {
            events.publish(Event::TotalsFixed { kept, actual });
        }
        let inbox = Arc::new(Inbox::new());
        let body = inbox.clone();
        let read_events = events.clone();
        let writer = Service::start("thumbnail cache", move |waker| write_loop(conn, &body, &events, waker))
            .map_err(|e| Error::step("start the thumbnail cache writer", e))?;
        Ok(ThumbCache {
            store: Some(Store { readers: ReaderPool::new(path), inbox, writer, _live: live }),
            path: Some(path.to_path_buf()),
            suspended: AtomicBool::new(false),
            events: Mutex::new(Some(read_events)),
            read_failing: AtomicBool::new(false),
        })
    }

    /// A cache that keeps nothing, for when the file can't be opened: a cache must never keep the app from
    /// starting.
    pub fn disabled() -> ThumbCache {
        ThumbCache {
            store: None,
            path: None,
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
        let store = self.store.as_ref().ok_or_else(|| Error::invalid("thumbnail cache not open"))?;
        if !store.inbox.push(op) {
            return Err(Error::invalid("thumbnail cache closed"));
        }
        store.writer.wake();
        Ok(())
    }

    /// Hands the writer the op `op` makes around its reply channel, and waits for the answer.
    fn call<T>(&self, op: impl FnOnce(mpsc::Sender<T>) -> Op) -> Result<T> {
        let (reply, answer) = mpsc::channel();
        self.send(op(reply))?;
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
        let Some(store) = &self.store else { return Ok(None) };
        let found = store.readers.with(|conn| {
            Ok(conn
                .prepare_cached(concat!(
                    "SELECT e.id, e.height, e.last_used, (SELECT jpeg FROM data WHERE id = e.id) ",
                    nearest_from!()
                ))?
                .query_row(params![file_id.get(), height.get(), source.mtime, source.turns.get()], |r| {
                    // An entry without its JPEG (another process deleting it now) is a miss.
                    let Some(bytes) = r.get_ref(3)?.as_blob_or_null()? else { return Ok(None) };
                    jpeg.clear();
                    jpeg.extend_from_slice(bytes);
                    Ok(Some((r.get::<_, i64>(0)?, r.get::<_, u32>(1)?, r.get::<_, i64>(2)?)))
                })
                .optional()?
                .flatten())
        });
        // A row whose values its columns can't hold is that row's, not the cache's (section 10, D8): a miss, and the file's
        // entries are forgotten (best effort, as a touch is), so the next thumbs pass makes them again. Any other error is
        // the cache's.
        let found = match found {
            Ok(found) => found,
            Err(e) if e.is_value() => {
                if let Err(forget) = self.forget(file_id) {
                    pg_platform::diag::failure("forget_dropped", &forget.to_string());
                }
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let Some((id, h, last_used)) = found else {
            tracing::trace!(file = file_id.get(), height = height.get(), outcome = "miss", "thumbcache.get");
            return Ok(None);
        };
        // The schema holds heights in 16..=2048 (a CHECK), so a stored one out of them is a bad row: a miss, as above.
        let Some(h) = ThumbHeight::new(h) else {
            tracing::trace!(file = file_id.get(), height = height.get(), outcome = "bad_row", "thumbcache.get");
            if let Err(forget) = self.forget(file_id) {
                pg_platform::diag::failure("forget_dropped", &forget.to_string());
            }
            return Ok(None);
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
    /// `get_nearest_into`. Both run the same query (`nearest_from!`), so they agree.
    pub fn nearest_height(&self, file_id: FileId, height: ThumbHeight, source: Source) -> Result<Option<ThumbHeight>> {
        if self.suspended() {
            return Ok(None);
        }
        let Some(store) = &self.store else { return Ok(None) };
        let found: Option<u32> = store.readers.with(|conn| {
            Ok(conn
                .prepare_cached(concat!("SELECT e.height ", nearest_from!()))?
                .query_row(params![file_id.get(), height.get(), source.mtime, source.turns.get()], |r| r.get(0))
                .optional()?)
        })?;
        Ok(found.and_then(ThumbHeight::new))
    }

    /// The cached thumbnail nearest `height` for an on-demand read (what a grid or viewer shows while the file's own
    /// thumbnail is not at hand): [`ThumbCache::get_nearest_into`], where a read that fails is a miss, so the caller shows
    /// the file itself. The first failure is published as [`Event::NotRead`] and the next good read as [`Event::Read`]:
    /// one notice for a run of failures, whichever way the reads go.
    pub fn show_nearest_into(
        &self,
        file_id: FileId,
        height: ThumbHeight,
        source: Source,
        jpeg: &mut Vec<u8>,
    ) -> Option<ThumbHeight> {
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
        if self.store.is_none() || self.suspended() {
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
        if self.store.is_none() || self.suspended() {
            return Ok(false);
        }
        let (stored, back) = self.call(|reply| Op::Put { thumbs: std::mem::take(thumbs), keep_height, reply })?;
        *thumbs = back;
        stored
    }

    /// The file was rewritten without changing its pixels (a rating written into it): its thumbnails still
    /// show it, so they follow it to the new mtime. Waits for it.
    pub fn retag(&self, file_id: FileId, old_mtime: i64, new_mtime: i64) -> Result<()> {
        if self.store.is_none() {
            return Ok(());
        }
        self.call(|reply| Op::Retag { file_id, old_mtime, new_mtime, reply })?
    }

    /// Drop the thumbnails of a file whose content was replaced under its id (the catalog's pairing says which). Waits.
    pub fn forget(&self, file_id: FileId) -> Result<()> {
        if self.store.is_none() {
            return Ok(());
        }
        self.call(|reply| Op::Forget { file_id, reply })?
    }

    /// Drops the thumbnails of `file_ids` (a removed folder's files), in short writes of a few hundred files each, so no
    /// other write waits for the whole batch. Waits.
    pub fn forget_many(&self, file_ids: &[FileId]) -> Result<()> {
        if self.store.is_none() || file_ids.is_empty() {
            return Ok(());
        }
        self.call(|reply| Op::ForgetMany { file_ids: file_ids.to_vec(), reply })?
    }

    /// Drop the thumbnail of `file_id` at `height`, for one that doesn't decode, and forget how far that height was
    /// checked (as an eviction does): the next pass at that height looks at every file again, and makes it anew from
    /// the original. Waits.
    pub fn forget_height(&self, file_id: FileId, height: ThumbHeight) -> Result<()> {
        if self.store.is_none() {
            return Ok(());
        }
        self.call(|reply| Op::ForgetHeight { file_id, height, reply })?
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
        let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        pg_dbfile::install_progress(&mut conn, None)?;
        conn.busy_timeout(pg_dbfile::BUSY_TIMEOUT)?;
        Ok(Some(conn.query_row("SELECT t.bytes, t.count, l.cap FROM totals t, limits l", [], |r| {
            Ok(Usage { bytes: r.get(0)?, count: r.get(1)?, cap: r.get(2)? })
        })?))
    }

    /// The cap, as the file has it now (another process may have changed it).
    pub fn cap(&self) -> Result<i64> {
        let Some(store) = &self.store else { return Ok(0) };
        store.readers.with(|conn| Ok(conn.query_row("SELECT cap FROM limits", [], |r| r.get(0))?))
    }

    /// Bytes and entries in the cache.
    pub fn totals(&self) -> Result<(i64, i64)> {
        let Some(store) = &self.store else { return Ok((0, 0)) };
        store
            .readers
            .with(|conn| Ok(conn.query_row("SELECT bytes, count FROM totals", [], |r| Ok((r.get(0)?, r.get(1)?)))?))
    }

    /// The marks the thumbs pass's work starts from (section 10, D10, step 2), on the cache's own connection: the change
    /// number every one of `volumes` was checked up to at `height` (none when one has no checkpoint, or there is no
    /// volume), and the height's evictions. Nothing is read from the catalog.
    pub fn pending_marks(&self, height: ThumbHeight, volumes: &[i64]) -> Result<(Option<i64>, i64)> {
        let Some(store) = &self.store else { return Ok((None, 0)) };
        store.readers.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let evictions: i64 = tx
                .query_row("SELECT evictions FROM checked WHERE height = ?1", [height.get()], |r| r.get(0))
                .optional()?
                .unwrap_or(0);
            let since = reader::checkpoint_since(&tx, i64::from(height.get()), volumes)?;
            tx.commit()?;
            Ok((since, evictions))
        })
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
        let Some(store) = &self.store else { return Ok(f(&mut || Ok(None))) };
        store.readers.with(|conn| {
            let mut stmt =
                conn.prepare_cached("SELECT file_id, mtime, rotation FROM entries WHERE height = ?1 ORDER BY file_id")?;
            let mut rows = stmt.query([height.get()])?;
            let mut next = || -> Result<Option<EntryRow>> {
                let Some(r) = rows.next()? else { return Ok(None) };
                let file_id = FileId::new(r.get(0)?);
                Ok(Some(match (r.get::<_, i64>(1), r.get::<_, i64>(2)) {
                    (Ok(mtime), Ok(rotation)) => EntryRow::Current { file_id, mtime, rotation },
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
        let Some(store) = &self.store else { return Ok(f(&mut || Ok(None))) };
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
        if self.store.is_none() {
            return Ok(());
        }
        let through = first_failed.map_or(snapshot.seq, |seq| snapshot.seq.min(seq - 1));
        self.call(|reply| Op::Checked { snapshot: snapshot.clone(), through, reply })?
    }

    /// Give back free pages to the file system, a bounded amount (the task does this at idle).
    pub fn shrink(&self) -> Result<()> {
        if self.store.is_none() {
            return Ok(());
        }
        self.call(Op::Shrink)?.map(drop)
    }

    /// Give back every free page above the cache's slack, in as many bounded passes as that takes: a removal's forgotten
    /// thumbnails can be most of the file, more than one pass returns. Each pass is one step of the writer, so its other
    /// work goes between them. Stops when a pass gives nothing back.
    pub fn shrink_all(&self) -> Result<()> {
        if self.store.is_none() {
            return Ok(());
        }
        let mut before = i64::MAX;
        loop {
            let free = self.call(Op::Shrink)??;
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
                if done.recv().is_err() {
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
    pub fn close(&self) {
        if let Some(store) = &self.store {
            store.readers.shut();
            store.inbox.close();
            store.writer.stop();
            store.readers.drain();
        }
        // The writer's hold on the bus went when it returned; this one goes now, so the bus has no holder left and its
        // subscribers (the app's event forwarder, which `App::shutdown` joins) see it end.
        self.events.lock().unwrap_or_else(|e| e.into_inner()).take();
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
    use pg_model::notice::StartOverReason;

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
        let cache = open(&dir, 1 << 20);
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
        let cache = open(&dir, 1 << 20);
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
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap();
        // Another connection holds a read snapshot, so the log can't be merged into the file.
        let reader = Connection::open(cache_path(&dir)).unwrap();
        reader.execute_batch("BEGIN; SELECT count(*) FROM entries").unwrap();
        cache.close();
        let taken = events.take().items;
        assert!(taken.iter().any(|e| matches!(e, Event::WalNotMerged { .. })), "{taken:?}");
        reader.execute_batch("COMMIT").unwrap();
        drop(reader);
        drop(cache);
        let _ = std::fs::remove_dir_all(&dir);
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
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap();
        // A hit queues a touch only for an entry last used long ago (set before the trigger refuses its writes).
        Connection::open(cache_path(&dir)).unwrap().execute("UPDATE entries SET last_used = 0", []).unwrap();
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
        let _ = std::fs::remove_dir_all(&dir);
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
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap();
        // A hit queues a touch only for an entry last used long ago.
        Connection::open(cache_path(&dir)).unwrap().execute("UPDATE entries SET last_used = 0", []).unwrap();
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
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn thumb(file_id: i64, height: u32, mtime: i64, bytes: usize) -> Thumb {
        Thumb {
            file_id: FileId::new(file_id),
            height: ThumbHeight::new(height).expect("a height the cache holds"),
            source: Source { mtime, turns: Turns::new(0) },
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

    fn src(mtime: i64) -> Source {
        Source { mtime, turns: Turns::new(0) }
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

    #[test]
    fn nearest_height_and_staleness() {
        let dir = run_folder(SCRATCH, "nearest").unwrap();
        let cache = open(&dir, 1 << 30);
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
                .get_nearest(FileId::new(1), ThumbHeight::of::<100>(), Source { mtime: 5, turns: Turns::new(1) })
                .unwrap()
                .is_none()
        );
        assert!(cache.get_nearest(FileId::new(2), ThumbHeight::of::<100>(), src(5)).unwrap().is_none());
        // An entry whose JPEG is gone (another process deleting it right now) is not chosen: the nearest entry that has
        // its JPEG is, so `nearest_height` and the read agree (both run `nearest_from!`).
        let c = Connection::open(cache_path(&dir)).unwrap();
        c.execute("DELETE FROM data WHERE id = (SELECT id FROM entries WHERE height = 100)", []).unwrap();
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

    /// A batch comes back as it went, its thumbnails' buffers with it, for the next batch; one put alone is stored
    /// as a batch of one is. A hit is read into the caller's buffer, replacing what it held.
    #[test]
    fn batches_come_back_and_hits_are_read_into_the_callers_buffer() {
        let dir = run_folder(SCRATCH, "back").unwrap();
        let cache = open(&dir, 1 << 30);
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
        let cache = open(&dir, 1 << 30);
        assert!(!cache.suspended());
        assert!(cache.put_batch(&mut vec![thumb(1, 100, 5, 10), thumb(2, 100, 5, 20)], None).unwrap());
        cache.set_suspended(true);
        assert!(cache.suspended());
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_none());
        assert!(!cache.put_batch(&mut vec![thumb(3, 100, 5, 30)], None).unwrap());
        cache.put(thumb(4, 100, 5, 40));
        cache.flush();
        assert_eq!(cache.totals().unwrap(), (30, 2));
        cache.retag(FileId::new(1), 5, 6).unwrap();
        cache.forget(FileId::new(2)).unwrap();
        assert_eq!(cache.totals().unwrap(), (10, 1));
        cache.set_suspended(false);
        assert!(!cache.suspended());
        assert_eq!(
            cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(6)).unwrap().unwrap().0,
            ThumbHeight::of::<100>()
        );
    }

    #[test]
    fn replacing_keeps_each_jpeg_with_its_file() {
        let dir = run_folder(SCRATCH, "replace").unwrap();
        let cache = open(&dir, 1 << 30);
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap();
        cache.put_batch(&mut vec![thumb(2, 100, 5, 20)], None).unwrap();
        // Re-put file 1 after file 2 was inserted: an upsert that updates. With last_insert_rowid() this put file 1's
        // JPEG under file 2.
        cache.put_batch(&mut vec![thumb(1, 100, 6, 15)], None).unwrap();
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
        c.execute("UPDATE entries SET last_used = last_used - 100 + file_id", []).unwrap();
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
    }

    #[test]
    fn far_over_a_lowered_cap_comes_down() {
        let dir = run_folder(SCRATCH, "lowered").unwrap();
        let cache = open(&dir, 1 << 30);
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
        let cache = open(&dir, 1 << 30);
        assert!(cache.put_batch(&mut (0..200).map(|i| thumb(i, 50, 1, 8000)).collect(), None).unwrap());
        let c = Connection::open(cache_path(&dir)).unwrap();
        c.execute("DELETE FROM entries", []).unwrap();
        let free = || -> i64 { c.query_row("PRAGMA freelist_count", [], |r| r.get(0)).unwrap() };
        let before = free();
        assert!(before > 300, "{before}");
        cache.shrink().unwrap();
        assert!(free() <= SHRINK_ABOVE_PAGES, "{before} -> {}", free());
        // The whole of it, in passes until none gives more back: the same floor, and the call ends.
        assert!(cache.put_batch(&mut (0..200).map(|i| thumb(i, 50, 1, 8000)).collect(), None).unwrap());
        c.execute("DELETE FROM entries", []).unwrap();
        cache.shrink_all().unwrap();
        assert!(free() <= SHRINK_ABOVE_PAGES, "shrink_all: {}", free());
    }

    #[test]
    fn touches_are_written_together() {
        let dir = run_folder(SCRATCH, "touch").unwrap();
        let cache = open(&dir, 1 << 30);
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap();
        let c = Connection::open(cache_path(&dir)).unwrap();
        let last_used = || -> i64 { c.query_row("SELECT last_used FROM entries", [], |r| r.get(0)).unwrap() };
        // Shown an hour ago or more: touched (when the writer flushes); recently: left alone.
        c.execute("UPDATE entries SET last_used = 1000", []).unwrap();
        cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().unwrap();
        assert_eq!(last_used(), 1000, "a touch waits for the flush");
        cache.flush();
        let touched = last_used();
        assert!(touched > unix_now() - 5);
        c.execute("UPDATE entries SET last_used = ?1", [touched - 10]).unwrap();
        cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().unwrap();
        cache.flush();
        assert_eq!(last_used(), touched - 10);
        // Closing writes what's waiting.
        c.execute("UPDATE entries SET last_used = 1000", []).unwrap();
        cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().unwrap();
        cache.close();
        assert!(last_used() > 1000);
    }

    #[test]
    fn retag_follows_the_file() {
        let dir = run_folder(SCRATCH, "retag").unwrap();
        let cache = open(&dir, 1 << 30);
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10), thumb(1, 200, 5, 10), thumb(2, 100, 5, 10)], None).unwrap();
        cache.retag(FileId::new(1), 5, 9).unwrap();
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(9)).unwrap().is_some());
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<200>(), src(9)).unwrap().is_some());
        assert!(cache.get_nearest(FileId::new(2), ThumbHeight::of::<100>(), src(5)).unwrap().is_some());
        // Only from the mtime it had.
        cache.retag(FileId::new(2), 4, 9).unwrap();
        assert!(cache.get_nearest(FileId::new(2), ThumbHeight::of::<100>(), src(5)).unwrap().is_some());
    }

    #[test]
    fn reopened_it_keeps_what_it_held() {
        let dir = run_folder(SCRATCH, "reopen").unwrap();
        let cache = open(&dir, 1 << 30);
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap();
        drop(cache);
        let cache = open(&dir, 1 << 30);
        assert!(cache.get_nearest(FileId::new(1), ThumbHeight::of::<100>(), src(5)).unwrap().is_some());
        assert_eq!(cache.totals().unwrap(), (10, 1));
    }

    /// Opens the cache at `dir`, which must be refused: the error, and the file's bytes are left as they were.
    fn refused(dir: &Path) -> String {
        let bus = Arc::new(Bus::new(4));
        let open = ThumbCache::open(
            &cache_path(dir),
            CATALOG_ID,
            ThumbCap::from_bytes(1 << 30),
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
        Connection::open(cache_path(&dir))
            .unwrap()
            .execute("UPDATE meta SET value = ?1 WHERE key = 'thumb_output_version'", [later])
            .unwrap();
        let why = refused(&dir);
        assert!(why.contains("made by a later build"), "{why}");
    }

    /// Thumbnail pixels of an earlier build's start the cache over: the pixels are not this build's.
    #[test]
    fn an_earlier_thumbnail_output_starts_over() {
        let dir = run_folder(SCRATCH, "earlier-output").unwrap();
        drop(open_quiet(&dir, CATALOG_ID, Some(12345)));
        Connection::open(cache_path(&dir))
            .unwrap()
            .execute("UPDATE meta SET value = ?1 WHERE key = 'thumb_output_version'", [EARLIER_OUTPUT_STAMP])
            .unwrap();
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
        let _ = std::fs::remove_dir_all(&dir);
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
        assert_eq!((reason, path), (StartOverReason::OtherBuild, cache_path(&dir)));
        assert_eq!((cache.totals().unwrap(), cache.cap().unwrap()), ((0, 0), 12345));
        drop(cache);
        let _ = std::fs::remove_dir_all(&dir);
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
        let _ = std::fs::remove_dir_all(&dir);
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
        let _ = std::fs::remove_dir_all(&dir);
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
        let _ = std::fs::remove_dir_all(&dir);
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
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap();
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
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A cache of 400 entries (twenty batches of twenty), closed (its WAL merged), with the day's check of its totals due
    /// at the next open: its bytes and page size.
    fn closed_cache_due_a_check(dir: &Path) -> (Vec<u8>, usize) {
        let cache = open_quiet(dir, CATALOG_ID, None);
        for i in 0..20 {
            let mut batch: Vec<Thumb> = (0..20).map(|j| thumb(i * 20 + j, 100, 5, 2000)).collect();
            assert!(cache.put_batch(&mut batch, None).unwrap());
        }
        drop(cache);
        let conn = Connection::open(cache_path(dir)).unwrap();
        conn.execute("UPDATE meta SET value = 0 WHERE key = 'healed'", []).unwrap();
        let page: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0)).unwrap();
        drop(conn);
        assert!(!dir.join("thumbs.sqlite-wal").exists(), "the WAL is merged");
        (std::fs::read(cache_path(dir)).unwrap(), usize::try_from(page).unwrap())
    }

    /// A real cache whose body is garbage after its header: moved aside and made anew.
    #[test]
    fn a_cache_with_a_garbage_body_is_moved_aside() {
        let dir = run_folder(SCRATCH, "garbage-body").unwrap();
        let (mut bytes, _) = closed_cache_due_a_check(&dir);
        for (i, b) in bytes.iter_mut().enumerate().skip(100) {
            *b = u8::try_from(i % 251).unwrap() ^ 0xA5;
        }
        std::fs::write(cache_path(&dir), &bytes).unwrap();
        opens_over_damage(&dir, &bytes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A real cache cut to half its pages (a disk full, a copy cut short): moved aside and made anew.
    #[test]
    fn a_truncated_cache_is_moved_aside() {
        let dir = run_folder(SCRATCH, "truncated").unwrap();
        let (bytes, page) = closed_cache_due_a_check(&dir);
        let cut = &bytes[..bytes.len() / page / 2 * page];
        std::fs::write(cache_path(&dir), cut).unwrap();
        opens_over_damage(&dir, cut);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Damage among the entries, past the pages the open reads, is found by the day's check of the totals
    /// (`meta.healed` put back, or the open doesn't check): that takes the same path, under the same lock.
    #[test]
    fn damage_found_by_the_days_check_is_moved_aside() {
        let dir = run_folder(SCRATCH, "heal-damage").unwrap();
        let (mut bytes, page) = closed_cache_due_a_check(&dir);
        // The first pages hold the header, the schema and the tables' roots (the open reads those); the entries' leaves
        // and the JPEGs are past them.
        let keep = 16 * page;
        assert!(bytes.len() > 4 * keep, "the cache is too small to damage past its roots: {} bytes", bytes.len());
        for b in &mut bytes[keep..] {
            *b = 0xEE;
        }
        std::fs::write(cache_path(&dir), &bytes).unwrap();
        let (reason, why) = opens_over_damage(&dir, &bytes);
        assert!(why.contains("damaged"), "{why}");
        assert_eq!(reason, StartOverReason::Damaged);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same damage found on an open that passes a cap: the cap is written only after the day's check, so the
    /// damaged file is moved aside with the bytes it had.
    #[test]
    fn damage_found_on_an_open_with_a_cap_is_moved_aside_whole() {
        let dir = run_folder(SCRATCH, "heal-damage-cap").unwrap();
        let (mut bytes, page) = closed_cache_due_a_check(&dir);
        let keep = 16 * page;
        assert!(bytes.len() > 4 * keep, "the cache is too small to damage past its roots: {} bytes", bytes.len());
        for b in &mut bytes[keep..] {
            *b = 0xEE;
        }
        std::fs::write(cache_path(&dir), &bytes).unwrap();
        let (cache, reason, path, why) = open_started_over(&dir, CATALOG_ID, Some(12345));
        assert!(why.contains("damaged"), "{why}");
        assert_eq!((reason, path), (StartOverReason::Damaged, bad_path(&dir)));
        assert_eq!(std::fs::read(bad_path(&dir)).unwrap(), bytes, "the old bytes are kept");
        assert_eq!(cache.cap().unwrap(), 12345);
        drop(cache);
        let _ = std::fs::remove_dir_all(&dir);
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
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_writers_share_one_file() {
        let dir = run_folder(SCRATCH, "two").unwrap();
        let a = open(&dir, 1 << 30);
        let b = open(&dir, 1 << 30);
        std::thread::scope(|s| {
            for (cache, base) in [(&a, 0), (&b, 1000)] {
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
                });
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
        for _ in 0..600 {
            let (file, height, size) = (
                i64::try_from(next(60)).unwrap(),
                [64, 128, 256][usize::try_from(next(3)).unwrap()],
                20 + usize::try_from(next(400)).unwrap(),
            );
            match next(4) {
                0 => {
                    cache
                        .put_batch(&mut vec![thumb(file, height, 1, size), thumb(file + 1, height, 1, size)], None)
                        .unwrap();
                }
                1 => {
                    cache
                        .put_batch(
                            &mut vec![thumb(file, height, 1, size)],
                            Some(ThumbHeight::new(height).expect("a height the cache holds")),
                        )
                        .unwrap();
                }
                2 => cache.put(thumb(file, height, 1, size)),
                _ => cache.retag(FileId::new(file), 1, 1).unwrap(),
            }
        }
        cache.flush();
        let (kept, actual) = totals_and_sum(&dir);
        assert_eq!(kept, actual);
        assert!(kept.0 <= 5_000);
    }

    #[test]
    fn heal_fixes_drifted_totals() {
        let dir = run_folder(SCRATCH, "heal").unwrap();
        let cache = open(&dir, 1 << 30);
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10), thumb(2, 100, 5, 20)], None).unwrap();
        let mut file = Connection::open(cache_path(&dir)).unwrap();
        file.execute("UPDATE totals SET bytes = 999, count = 7", []).unwrap();
        assert_eq!(crate::maintenance::heal(&mut file).unwrap(), Some(Drift { kept: (999, 7), actual: (30, 2) }));
        assert_eq!(cache.totals().unwrap(), (30, 2));
        assert_eq!(crate::maintenance::heal(&mut file).unwrap(), None);
    }

    #[test]
    fn a_closed_cache_takes_no_more_writes_and_still_reads() {
        let dir = run_folder(SCRATCH, "closed").unwrap();
        let cache = open(&dir, 1 << 20);
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap();
        cache.close();
        let refused = cache.put_batch(&mut vec![thumb(2, 100, 5, 20)], None).unwrap_err();
        assert!(refused.to_string().contains("closed"), "{refused:#}");
        assert_eq!(cache.totals().unwrap(), (10, 1));
    }

    #[test]
    fn a_fix_made_at_open_is_published_before_open_returns() {
        let dir = run_folder(SCRATCH, "fix-event").unwrap();
        drop(open(&dir, 1 << 30));
        // A day on (the last check is put back a day), so this open checks the totals.
        let file = Connection::open(cache_path(&dir)).unwrap();
        file.execute("UPDATE totals SET bytes = 999, count = 7", []).unwrap();
        file.execute("UPDATE meta SET value = 0 WHERE key = 'healed'", []).unwrap();
        let bus = Arc::new(Bus::new(4));
        let events = bus.subscribe();
        let cache = ThumbCache::open(
            &cache_path(&dir),
            CATALOG_ID,
            ThumbCap::from_bytes(1 << 30),
            pg_model::versions::THUMBS_VERSION,
            bus,
        )
        .unwrap();
        assert_eq!(events.take().items, vec![Event::TotalsFixed { kept: (999, 7), actual: (0, 0) }]);
        drop(cache);
    }

    #[test]
    fn the_totals_are_checked_at_most_once_a_day() {
        let dir = run_folder(SCRATCH, "heal-daily").unwrap();
        drop(open(&dir, 1 << 30));
        Connection::open(cache_path(&dir)).unwrap().execute("UPDATE totals SET bytes = 999, count = 7", []).unwrap();
        // Within the day of the last check, an open doesn't check: the drift stays until the next day's open.
        let bus = Arc::new(Bus::new(4));
        let events = bus.subscribe();
        drop(
            ThumbCache::open(
                &cache_path(&dir),
                CATALOG_ID,
                ThumbCap::from_bytes(1 << 30),
                pg_model::versions::THUMBS_VERSION,
                bus,
            )
            .unwrap(),
        );
        assert!(events.take().items.is_empty());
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
        drop(open(&alias, 1 << 30));
        assert!(cache_path(&folder).exists(), "the cache file is in the folder");
        drop(open(&alias, 1 << 30));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The cache's side of the sweep (section 10, D11): the files it has entries of, each once, in id order, up to the
    /// bound it is given. The merge with the catalog's ids is the library's (`pg_library::removals::sweep_orphans`).
    #[test]
    fn the_entry_ids_stream_each_file_once_in_order_up_to_the_bound() {
        let dir = run_folder(SCRATCH, "sweep").unwrap();
        let cache = open(&dir, 1 << 30);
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
        drop(open(&dir, 1 << 30));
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
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap();
        drop(cache);
        let (reopened, reason, path, why) = open_started_over(&dir, "rebuilt", None);
        assert!(why.contains("another catalog"), "{why}");
        assert_eq!((reason, path), (StartOverReason::OtherCatalog, cache_path(&dir)));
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
        cache.put_batch(&mut vec![thumb(1, 100, 5, 10)], None).unwrap();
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
        let _ = std::fs::remove_dir_all(&dir);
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
