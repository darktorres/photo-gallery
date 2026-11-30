//! The write side: the writer's queue and its loop, and every change the cache makes to its file: stores, touches,
//! forgets, the checks it is asked for, and eviction.

use std::collections::{BTreeSet, VecDeque};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use pg_jobs::events::Bus;
use pg_jobs::service::{Service, Waker, Woke};
use pg_model::ids::FileId;
use pg_model::size::ThumbHeight;
use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use crate::config::TOUCH_FLUSH;
use crate::maintenance::shrink;
use crate::reader::ReaderPool;
use crate::types::{Event, FORMAT_JPEG, Snapshot, Thumb};

/// Eviction frees this much more than it must (1% of the cap, at most this), so a full cache doesn't evict on
/// every batch.
const EVICT_SLACK_MAX: i64 = 64 << 20;

/// How many thumbnails made on demand (`Op::PutOne`) one transaction stores. A grid that fills with misses queues one
/// op each: a transaction (and its commit) per thumbnail was the writer's overhead.
const PUT_ONES_MAX: usize = 32;

/// No transaction evicts much more than this: a cache far over its cap (the cap lowered) is brought down in slices,
/// each its own transaction, so the file is never locked for long (another process waits `pg_dbfile::BUSY_TIMEOUT` at most).
const EVICT_SLICE: i64 = if cfg!(test) { 1000 } else { 256 << 20 };

pub(crate) struct Store {
    /// The cache file's read connections, shared by every reader (`ReaderPool`).
    pub(crate) readers: ReaderPool,
    pub(crate) inbox: Arc<Inbox>,
    pub(crate) writer: Service,
    /// The shared hold on the file (`pg_dbfile::Live`), for as long as the cache is open.
    pub(crate) _live: pg_dbfile::Live,
}

/// The writer's queue: the ops not yet done, in order, and whether more are taken. The writer is woken after each push.
pub(crate) struct Inbox {
    state: Mutex<Queue>,
}

struct Queue {
    ops: VecDeque<Op>,
    /// False once the cache is closed or its writer has ended: nothing more is queued.
    open: bool,
}

impl Inbox {
    pub(crate) fn new() -> Inbox {
        Inbox { state: Mutex::new(Queue { ops: VecDeque::new(), open: true }) }
    }

    /// Queues `op`; false, queuing nothing, once the queue is closed.
    pub(crate) fn push(&self, op: Op) -> bool {
        let mut queue = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !queue.open {
            return false;
        }
        queue.ops.push_back(op);
        true
    }

    fn next(&self) -> Option<Op> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).ops.pop_front()
    }

    /// Pops the `PutOne`s at the front of the queue, up to `max`: the batch the writer stores in one transaction.
    fn next_puts(&self, max: usize) -> Vec<Thumb> {
        let mut queue = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = Vec::new();
        while out.len() < max && matches!(queue.ops.front(), Some(Op::PutOne(_))) {
            if let Some(Op::PutOne(thumb)) = queue.ops.pop_front() {
                out.push(thumb);
            }
        }
        out
    }

    /// Stops taking ops; those queued are still done.
    pub(crate) fn close(&self) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).open = false;
    }
}

/// Closes the queue when the writer's body is left, by a return or a panic. What is still queued is dropped: a caller
/// waiting for an answer to one of those gets none (its `recv` fails).
struct Closing<'a>(&'a Inbox);

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        let mut queue = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        queue.open = false;
        let dropped = queue.ops.len();
        queue.ops.clear();
        drop(queue);
        if dropped > 0 {
            pg_platform::diag::failure("queued_ops_dropped", &format!("{dropped} operations never ran"));
        }
    }
}

/// The writer's work, in order.
pub(crate) enum Op {
    /// A batch, given back with the answer: its buffers are the caller's to reuse.
    Put {
        thumbs: Vec<Thumb>,
        keep_height: Option<ThumbHeight>,
        reply: Sender<(Result<bool>, Vec<Thumb>)>,
    },
    /// One made on demand, stored in the background.
    PutOne(Thumb),
    /// An entry was shown (its id).
    Touch(i64),
    Retag {
        file_id: FileId,
        old_mtime: i64,
        new_mtime: i64,
        reply: Sender<Result<()>>,
    },
    /// The file's thumbnails are dropped: its content was replaced.
    Forget {
        file_id: FileId,
        reply: Sender<Result<()>>,
    },
    /// The thumbnails of many files are dropped (a removal's, or a sweep's orphans), in short transactions of
    /// [`FORGET_CHUNK`] files, so the writer is never held for a whole removal.
    ForgetMany {
        file_ids: Vec<FileId>,
        reply: Sender<Result<()>>,
    },
    /// One height's thumbnail of the file is dropped, and that height's watermark with it.
    ForgetHeight {
        file_id: FileId,
        height: ThumbHeight,
        reply: Sender<Result<()>>,
    },
    /// A pass read from `snapshot` went through all of its work: every file is checked up to `through`.
    Checked {
        snapshot: Snapshot,
        through: i64,
        reply: Sender<Result<()>>,
    },
    /// One bounded pass of shrinking; answers the free pages left (`maintenance::shrink`).
    Shrink(Sender<Result<i64>>),
    /// Write what's waiting (touches), then answer.
    Flush(Sender<()>),
}

/// Entries shown, waiting to have their `last_used` written.
#[derive(Default)]
struct Touches {
    ids: BTreeSet<i64>,
    since: Option<Instant>,
}

impl Touches {
    fn due(&self) -> Option<Duration> {
        self.since.map(|t| TOUCH_FLUSH.saturating_sub(t.elapsed()))
    }

    /// Write them in `tx`; they stay queued until `clear` (after the commit).
    fn write(&self, tx: &Transaction) -> Result<()> {
        let mut touch = tx.prepare_cached("UPDATE entries SET last_used = unixepoch() WHERE id = ?1")?;
        for id in &self.ids {
            touch.execute([id])?;
        }
        Ok(())
    }

    fn clear(&mut self) {
        self.ids.clear();
        self.since = None;
    }

    /// Write them in their own transaction. Best-effort: on failure (the file busy, the disk full) they stay
    /// queued, for another try a `TOUCH_FLUSH` later.
    fn flush(&mut self, conn: &mut Connection) -> Result<()> {
        if self.ids.is_empty() {
            return Ok(());
        }
        let written =
            conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(Error::from).and_then(|tx| {
                self.write(&tx)?;
                Ok(tx.commit()?)
            });
        match &written {
            Ok(()) => self.clear(),
            Err(_) => self.since = Some(Instant::now()),
        }
        written
    }
}

/// What the writer failed at and hasn't done since: the first success after a failure is an event too, so the kept
/// notice of the failure goes (`Event::TouchesWritten`, `Event::Stored`). The counts are the failures of the run that
/// has not yet ended: the log warns at the 1st, 10th, 100th... of a run, and the run's end says how many there were.
#[derive(Default)]
struct Failing {
    /// The touches' writes that failed since they last went through (`Event::TouchesNotWritten`).
    touch_fails: u64,
    /// The thumbnails that couldn't be stored since one last was (`Event::NotStored`).
    store_fails: u64,
}

/// Whether a run's `n`th failure is one the log writes: the 1st, 10th, 100th...
fn is_a_mark(n: u64) -> bool {
    n.checked_ilog10().is_some_and(|exp| 10u64.pow(exp) == n)
}

impl Failing {
    /// A write of the touches went through, or failed.
    fn touches(&mut self, written: Result<()>, events: &Bus<Event>) {
        match written {
            Ok(()) => {
                let fails = std::mem::take(&mut self.touch_fails);
                if fails > 0 {
                    tracing::info!(class = "touches", count = fails, "thumbcache.recovered");
                    events.publish(Event::TouchesWritten);
                }
            }
            Err(e) => {
                self.touch_fails += 1;
                let count = self.touch_fails;
                if is_a_mark(count) {
                    tracing::warn!(class = "touches", count, error = %e, "thumbcache.touches_failed");
                } else {
                    tracing::trace!(class = "touches", count, error = %e, "thumbcache.touches_failed");
                }
                events.publish(Event::TouchesNotWritten { error: format!("{e:#}") });
            }
        }
    }

    /// A thumbnail was stored: the first after a failure ends it.
    fn stored(&mut self, events: &Bus<Event>) {
        let fails = std::mem::take(&mut self.store_fails);
        if fails > 0 {
            tracing::info!(class = "store", count = fails, "thumbcache.recovered");
            events.publish(Event::Stored);
        }
    }

    /// An on-demand thumbnail couldn't be stored.
    fn not_stored(&mut self, error: &Error, events: &Bus<Event>) {
        self.store_fails += 1;
        if is_a_mark(self.store_fails) {
            tracing::warn!(class = "store", count = self.store_fails, error = %error, "thumbcache.store_failed");
        } else {
            tracing::trace!(class = "store", count = self.store_fails, error = %error, "thumbcache.store_failed");
        }
        events.publish(Event::NotStored { error: format!("{error:#}") });
    }
}

/// The writer's body: each queued op in order, and the touches flushed when they are due, until the queue is closed
/// and empty. Then the touches are flushed and the WAL merged.
pub(crate) fn write_loop(mut conn: Connection, inbox: &Inbox, events: &Bus<Event>, waker: &Waker<'_>) {
    // However the loop ends, the queue closes: no caller is left waiting for an answer that won't come.
    let _closing = Closing(inbox);
    let mut touches = Touches::default();
    let mut failing = Failing::default();
    loop {
        // Read before the queue: `close` closes the queue before it quits, so a quit seen here means nothing more
        // will be queued, and an empty queue after it is the end.
        let quitting = waker.quitting();
        match inbox.next() {
            // The thumbnails made on demand queued behind this one are stored with it, in one transaction.
            Some(Op::PutOne(thumb)) => {
                let mut thumbs = vec![thumb];
                thumbs.extend(inbox.next_puts(PUT_ONES_MAX - 1));
                put_ones(&mut conn, &thumbs, &mut touches, &mut failing, events);
            }
            Some(op) => apply(op, &mut conn, &mut touches, &mut failing, events),
            None if quitting => break,
            None => {
                if waker.wait(touches.due()) == Woke::Idle {
                    failing.touches(touches.flush(&mut conn), events);
                }
            }
        }
    }
    failing.touches(touches.flush(&mut conn), events);
    // The writer's last act: the WAL merged into the file, so the file is whole even if the process ends before the
    // readers close (the last connection to close deletes the WAL, and a reader may still be open). A merge that a reader
    // kept from finishing is told as one that failed.
    match pg_dbfile::merge_wal(&conn) {
        Ok(pg_dbfile::Merge::Complete) => {}
        Ok(pg_dbfile::Merge::Busy) => {
            tracing::trace!("thumbcache.wal_busy");
            events.publish(Event::WalNotMerged { error: "a reader kept the log from being merged".to_string() });
        }
        Err(e) => {
            pg_platform::diag::failure("wal_not_merged", &format!("{e:#}"));
            events.publish(Event::WalNotMerged { error: format!("{e:#}") });
        }
    }
}

/// Answers a caller waiting on `reply`. A caller that has gone is traced: the op ran either way.
fn answered<T>(sent: std::result::Result<(), std::sync::mpsc::SendError<T>>) {
    if sent.is_err() {
        tracing::trace!("thumbcache.reply_dropped");
    }
}

/// Writes the touches in `tx`, inside a put's transaction. A write that fails is told as a flush's is
/// (`Event::TouchesNotWritten`), so the failure is an event whether the touches went through a put or a flush; the put
/// then fails with it, and the touches stay queued for the next flush.
fn write_touches(tx: &Transaction, touches: &Touches, failing: &mut Failing, events: &Bus<Event>) -> Result<()> {
    let written = touches.write(tx);
    if let Err(e) = &written {
        failing.touches(Err(Error::invalid(format!("{e:#}"))), events);
    }
    written
}

/// Does one op of the writer's queue.
fn apply(op: Op, conn: &mut Connection, touches: &mut Touches, failing: &mut Failing, events: &Bus<Event>) {
    match op {
        Op::Touch(id) => {
            touches.ids.insert(id);
            touches.since.get_or_insert_with(Instant::now);
        }
        Op::Put { thumbs, keep_height, reply } => {
            let stored = put(conn, &thumbs, keep_height, touches, failing, events);
            if matches!(stored, Ok(true)) {
                failing.stored(events);
            }
            answered(reply.send((stored, thumbs)));
        }
        Op::PutOne(thumb) => put_ones(conn, std::slice::from_ref(&thumb), touches, failing, events),
        Op::Retag { file_id, old_mtime, new_mtime, reply } => {
            let done = conn
                .execute(
                    "UPDATE entries SET mtime = ?3 WHERE file_id = ?1 AND mtime = ?2",
                    params![file_id.get(), old_mtime, new_mtime],
                )
                .map(drop)
                .map_err(Error::from);
            answered(reply.send(done));
        }
        Op::Forget { file_id, reply } => {
            let done = conn
                .execute("DELETE FROM entries WHERE file_id = ?1", params![file_id.get()])
                .map(drop)
                .map_err(Error::from);
            answered(reply.send(done));
        }
        Op::ForgetMany { file_ids, reply } => {
            let done = forget_many_entries(conn, &file_ids);
            answered(reply.send(done));
        }
        Op::ForgetHeight { file_id, height, reply } => {
            let done = forget_height_entry(conn, file_id, height);
            answered(reply.send(done));
        }
        Op::Checked { snapshot, through, reply } => {
            // Each of the pass's volumes gets its checkpoint; evicted meanwhile (the counter moved on): none is stored.
            let done = snapshot
                .volumes
                .iter()
                .try_for_each(|&volume| {
                    conn.execute(CHECKPOINT, params![snapshot.height.get(), volume, through, snapshot.evictions])
                        .map(drop)
                })
                .map_err(Error::from);
            answered(reply.send(done));
        }
        Op::Shrink(reply) => {
            answered(reply.send(shrink(conn)));
        }
        Op::Flush(reply) => {
            failing.touches(touches.flush(conn), events);
            answered(reply.send(()));
        }
    }
}

/// Store one thumbnail made on demand, or several together (`PutOne`s in a row): as one batch when they fit, and each
/// alone when they don't, since a single one may still have room. A failure is one notice for the batch.
fn put_ones(
    conn: &mut Connection,
    thumbs: &[Thumb],
    touches: &mut Touches,
    failing: &mut Failing,
    events: &Bus<Event>,
) {
    match put(conn, thumbs, None, touches, failing, events) {
        // Stored, or no room for it (a full cache is no failure to store).
        Ok(true) => failing.stored(events),
        Ok(false) if thumbs.len() > 1 => {
            for thumb in thumbs {
                put_ones(conn, std::slice::from_ref(thumb), touches, failing, events);
            }
        }
        Ok(false) => {}
        Err(e) => failing.not_stored(&e, events),
    }
}

/// Store `thumbs` in one IMMEDIATE transaction: drop the entries they replace, read the total and the cap, evict
/// what's needed, then write. Reading and writing in one write transaction is what keeps two writers (the app and
/// `pg-driver run`) from both seeing room for their batch, and from failing with SQLITE_BUSY_SNAPSHOT. Dropping
/// the replaced entries first keeps eviction from counting them twice (replaced, then evicted). Every write of the
/// touches is told to `failing` (as a flush's is): the ones this put commits, and the flush it makes when it finds no room.
fn put(
    conn: &mut Connection,
    thumbs: &[Thumb],
    keep_height: Option<ThumbHeight>,
    touches: &mut Touches,
    failing: &mut Failing,
    events: &Bus<Event>,
) -> Result<bool> {
    let incoming: i64 = thumbs.iter().map(|t| i64::try_from(t.data.len()).unwrap_or(i64::MAX)).sum();
    // The cap is read inside the write transaction, the one the batch is written in, so the check and the write see the
    // same cache. Far over the cap: down to a slice of it first, a slice per transaction (each commits, and the next
    // one is begun and read again).
    let mut tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    loop {
        let (total, cap_bytes) = total_and_cap(&tx)?;
        if total + incoming - cap_bytes <= EVICT_SLICE {
            break;
        }
        write_touches(&tx, touches, failing, events)?;
        let freed = evict(&tx, EVICT_SLICE, keep_height)?;
        tx.commit()?;
        touches.clear();
        failing.touches(Ok(()), events);
        if freed == 0 {
            return Ok(false);
        }
        tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    }
    {
        let mut replaced = tx.prepare_cached("DELETE FROM entries WHERE file_id = ?1 AND height = ?2")?;
        for t in thumbs {
            replaced.execute(params![t.file_id.get(), t.height.get()])?;
        }
    }
    let (total, cap_bytes) = total_and_cap(&tx)?;
    let excess = total + incoming - cap_bytes;
    let mut touched = false;
    if excess > 0 {
        // What was shown lately must count before choosing what to evict.
        write_touches(&tx, touches, failing, events)?;
        touched = true;
        if evict(&tx, excess + (cap_bytes / 100).min(EVICT_SLACK_MAX), keep_height)? < excess {
            // No room: store nothing (the replaced and evicted entries come back), but write the touches. If that
            // fails they stay queued for the next flush, which reports it.
            drop(tx);
            tracing::debug!(batch = pg_model::num::count_u64(thumbs.len()), "thumbcache.put.no_room");
            failing.touches(touches.flush(conn), events);
            return Ok(false);
        }
    }
    {
        // RETURNING, not last_insert_rowid(): when the batch holds one (file, height) twice the upsert updates, and
        // last_insert_rowid() is then another row's id.
        let mut entry = tx.prepare_cached(
            "INSERT INTO entries(file_id, height, mtime, rotation, format, bytes, last_used)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, unixepoch())
             ON CONFLICT(file_id, height) DO UPDATE SET mtime = excluded.mtime, rotation = excluded.rotation,
                 format = excluded.format, bytes = excluded.bytes, last_used = excluded.last_used
             RETURNING id",
        )?;
        let mut data = tx.prepare_cached(
            "INSERT INTO data(id, jpeg) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET jpeg = excluded.jpeg",
        )?;
        for Thumb { file_id, height, source, data: jpeg } in thumbs {
            let id: i64 = entry.query_row(
                params![
                    file_id.get(),
                    height.get(),
                    source.mtime,
                    source.turns.get(),
                    FORMAT_JPEG,
                    i64::try_from(jpeg.len()).unwrap_or(i64::MAX)
                ],
                |r| r.get(0),
            )?;
            data.execute(params![id, jpeg])?;
            tracing::trace!(file = file_id.get(), height = height.get(), outcome = "stored", "thumbcache.put");
        }
    }
    tx.commit()?;
    if touched {
        touches.clear();
        failing.touches(Ok(()), events);
    }
    Ok(true)
}

fn total_and_cap(conn: &Connection) -> Result<(i64, i64)> {
    Ok(conn.query_row("SELECT t.bytes, l.cap FROM totals t, limits l", [], |r| Ok((r.get(0)?, r.get(1)?)))?)
}

/// A volume's checkpoint at a height (`?1`, `?2`) is `?3`, stored only while the height's evictions are still those the
/// pass read (`?4`): an eviction meanwhile means the pass's work is no longer its own to checkpoint.
const CHECKPOINT: &str = "INSERT INTO checkpoints(height, volume, seq)
     SELECT ?1, ?2, ?3 WHERE IFNULL((SELECT evictions FROM checked WHERE height = ?1), 0) = ?4
     ON CONFLICT(height, volume) DO UPDATE SET seq = excluded.seq";

/// A height (`?1`) counts an eviction, so a pass that read its work before doesn't store its watermark (what an eviction
/// does to each height it took from, with [`FORGET_CHECKPOINTS`]).
const FORGET_COUNT: &str = "INSERT INTO checked(height, evictions) VALUES (?1, 1)
     ON CONFLICT(height) DO UPDATE SET evictions = evictions + 1";

/// A height (`?1`) forgets how far each of its volumes was checked: its checkpoints go, so the next pass looks whole.
const FORGET_CHECKPOINTS: &str = "DELETE FROM checkpoints WHERE height = ?1";

/// Delete the least recently used entries, sparing `keep_height`, until `target` bytes are freed or none is left;
/// returns the bytes freed. The heights evicted from forget how far they were checked (`checked`), and count the
/// eviction, so a pass that read its work before it doesn't store its watermark.
fn evict(tx: &Transaction, target: i64, keep_height: Option<ThumbHeight>) -> Result<i64> {
    let mut victims = Vec::new();
    let mut heights = BTreeSet::new();
    let mut freed = 0;
    {
        let mut lru =
            tx.prepare_cached("SELECT id, bytes, height FROM entries WHERE height != ?1 ORDER BY last_used")?;
        let mut rows = lru.query([keep_height.map_or(-1, |h| i64::from(h.get()))])?;
        while freed < target {
            let Some(r) = rows.next()? else { break };
            victims.push(r.get::<_, i64>(0)?);
            freed += r.get::<_, i64>(1)?;
            heights.insert(r.get::<_, i64>(2)?);
        }
    }
    let mut delete = tx.prepare_cached("DELETE FROM entries WHERE id = ?1")?;
    for id in victims {
        delete.execute([id])?;
    }
    let mut forget = tx.prepare_cached(FORGET_COUNT)?;
    let mut unchecked = tx.prepare_cached(FORGET_CHECKPOINTS)?;
    for height in heights {
        forget.execute([height])?;
        unchecked.execute([height])?;
    }
    Ok(freed)
}

/// Files per transaction of [`Op::ForgetMany`]: a file's thumbnails are a few JPEGs, so a chunk is a short write.
pub(crate) const FORGET_CHUNK: usize = 256;

/// The thumbnails of `file_ids` dropped, in transactions of [`FORGET_CHUNK`] files (`entries_removed` keeps the totals).
fn forget_many_entries(conn: &mut Connection, file_ids: &[FileId]) -> Result<()> {
    for chunk in file_ids.chunks(FORGET_CHUNK) {
        let tx = conn.transaction()?;
        {
            let mut delete = tx.prepare_cached("DELETE FROM entries WHERE file_id = ?1")?;
            for id in chunk {
                delete.execute(params![id.get()])?;
            }
        }
        tx.commit()?;
    }
    Ok(())
}

/// Drop the entry of `file_id` at `height`, and that height's watermark (`checked`), as an eviction does
/// ([`crate::ThumbCache::forget_height`]). The entry's JPEG goes with it (the trigger on `entries`).
fn forget_height_entry(conn: &mut Connection, file_id: FileId, height: ThumbHeight) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM entries WHERE file_id = ?1 AND height = ?2", params![file_id.get(), height.get()])?;
    tx.execute(FORGET_COUNT, [height.get()])?;
    tx.execute(FORGET_CHECKPOINTS, [height.get()])?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    /// A failure and the success after it: each kind's failure is ended by its own success event, once.
    #[test]
    fn a_failure_then_a_success_emits_the_event_that_ends_it() {
        let events = Bus::new(8);
        let sub = events.subscribe();
        let mut failing = Failing::default();
        failing.touches(Err(Error::invalid("busy")), &events);
        failing.touches(Ok(()), &events);
        failing.not_stored(&Error::invalid("disk full"), &events);
        failing.stored(&events);
        assert_eq!(
            sub.take().items,
            vec![
                Event::TouchesNotWritten { error: "busy".into() },
                Event::TouchesWritten,
                Event::NotStored { error: "disk full".into() },
                Event::Stored,
            ]
        );
        // Nothing is failing now: a success says nothing.
        failing.touches(Ok(()), &events);
        failing.stored(&events);
        assert!(sub.take().items.is_empty());
    }

    /// Through the writer's ops: a flush of the touches that can't be written (no `entries` table yet) is the failure,
    /// and the next flush that goes through is its success.
    #[test]
    fn a_touch_flush_that_fails_then_succeeds_emits_both() {
        let events = Bus::new(8);
        let sub = events.subscribe();
        let mut conn = Connection::open_in_memory().unwrap();
        let (mut touches, mut failing) = (Touches::default(), Failing::default());
        let flush = |conn: &mut Connection, touches: &mut Touches, failing: &mut Failing| {
            let (reply, answer) = channel();
            apply(Op::Flush(reply), conn, touches, failing, &events);
            answer.recv().unwrap();
        };
        apply(Op::Touch(1), &mut conn, &mut touches, &mut failing, &events);
        flush(&mut conn, &mut touches, &mut failing);
        conn.execute_batch("CREATE TABLE entries(id INTEGER PRIMARY KEY, last_used INTEGER);").unwrap();
        flush(&mut conn, &mut touches, &mut failing);
        let items = sub.take().items;
        assert_eq!(items.len(), 2, "{items:?}");
        assert!(matches!(items[0], Event::TouchesNotWritten { .. }), "{items:?}");
        assert_eq!(items[1], Event::TouchesWritten);
    }
}
