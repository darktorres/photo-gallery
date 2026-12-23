//! The write side: the writer's queue and its loop, and every change the cache makes to its file: stores, touches,
//! forgets, the checks it is asked for, the day's check of the totals (in chunks, between the ops), and eviction.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, VecDeque};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use pg_dbfile::{WriteHolder, any_rows, expect_rows};
use pg_jobs::events::Bus;
use pg_jobs::service::{Service, Waker, Woke};
use pg_model::bytes::ByteUnits;
use pg_model::containers::{OptionExt as _, SetExt as _};
use pg_model::ids::FileId;
use pg_model::meter::{Gauge, Share};
use pg_model::num::count_u64;
use pg_model::size::ThumbHeight;
use pg_span::Class as Step;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

/// The ops queued for every cache's writer in this process, not yet taken: the `thumbcache.queue` gauge. One sum for
/// the process (a process has one cache open, two at most while it changes its home); each queue holds its share of it.
static QUEUED: Gauge = Gauge::new();

/// The ops queued for the writers now (the `thumbcache.queue` gauge's reader).
pub(crate) fn queued() -> u64 {
    QUEUED.get()
}

/// The writer's steps, each a tally of its span (`thumbcache.writer`, the resident span its service runs in, the writer
/// thread's scope for its life). An op is
/// one exclusive step of the writer's thread (`thumbcache.op.<op>`), named as the statement the thread is in
/// (`thumbcache.<op>`); a store's transaction, eviction and commit are nested steps of its op.
const OP_PUT: Step = Step::step("thumbcache.op.put");
/// The on-demand thumbnails stored together (`PutOne`s in a row).
const OP_PUT_ONES: Step = Step::step("thumbcache.op.put_ones");
/// A touch recorded (no write: the touches are written by a flush).
const OP_TOUCH: Step = Step::step("thumbcache.op.touch");
/// A retag of a file's thumbnails.
const OP_RETAG: Step = Step::step("thumbcache.op.retag");
/// A file's thumbnails forgotten.
const OP_FORGET: Step = Step::step("thumbcache.op.forget");
/// Many files' thumbnails forgotten, in chunks.
const OP_FORGET_MANY: Step = Step::step("thumbcache.op.forget_many");
/// One height's thumbnail of a file forgotten.
const OP_FORGET_HEIGHT: Step = Step::step("thumbcache.op.forget_height");
/// A pass's checkpoint stored.
const OP_CHECKED: Step = Step::step("thumbcache.op.checked");
/// A pass's walks stored.
const OP_WALKS: Step = Step::step("thumbcache.op.walks");
/// A rejected batch's memo stored.
const OP_RECORD_FULL: Step = Step::step("thumbcache.op.record_full");
/// One bounded pass of shrinking.
const OP_SHRINK: Step = Step::step("thumbcache.op.shrink");
/// A flush of the touches a caller waits for.
const OP_FLUSH: Step = Step::step("thumbcache.op.flush");
/// The touches written when they fall due, between the ops.
const TOUCHES: Step = Step::step("thumbcache.touches");
/// One chunk of the day's check of the totals (`maintenance::heal_chunk`), between the ops.
const HEAL_CHUNK: Step = Step::step("thumbcache.heal_chunk");
/// A store's transaction up to its commit: the replaced entries dropped, the totals read, eviction, the inserts. Items:
/// the thumbnails.
const PUT_TX: Step = Step::nested("thumbcache.put.tx");
/// An eviction inside a store's transaction. Items: the bytes freed.
const EVICT: Step = Step::nested("thumbcache.evict");
/// A store's commit (an eviction slice's commit included).
const PUT_COMMIT: Step = Step::nested("thumbcache.put.commit");
/// One chunk of a forget of many files, its own transaction. Items: the files.
const FORGET_CHUNK_STEP: Step = Step::nested("thumbcache.forget_chunk");

/// The step and the statement name of an op.
fn op_step(op: &Op) -> (Step, &'static str) {
    match op {
        Op::Put { .. } => (OP_PUT, "thumbcache.put"),
        Op::PutOne(_) => (OP_PUT_ONES, "thumbcache.put_ones"),
        Op::Touch(_) => (OP_TOUCH, "thumbcache.touch"),
        Op::Retag { .. } => (OP_RETAG, "thumbcache.retag"),
        Op::Forget { .. } => (OP_FORGET, "thumbcache.forget"),
        Op::ForgetMany { .. } => (OP_FORGET_MANY, "thumbcache.forget_many"),
        Op::ForgetHeight { .. } => (OP_FORGET_HEIGHT, "thumbcache.forget_height"),
        Op::Checked { .. } => (OP_CHECKED, "thumbcache.checked"),
        Op::Walks { .. } => (OP_WALKS, "thumbcache.walks"),
        Op::RecordFull { .. } => (OP_RECORD_FULL, "thumbcache.record_full"),
        Op::Shrink(_) => (OP_SHRINK, "thumbcache.shrink"),
        Op::Flush(_) => (OP_FLUSH, "thumbcache.flush"),
    }
}

use crate::config::TOUCH_FLUSH;
use crate::maintenance::{Drift, HealStep, heal_chunk, shrink};
use crate::reader::{self, ReaderPool};
use crate::schema::{damage_in, record_damage};
use crate::types::{Event, FORMAT_JPEG, Made, Snapshot, Thumb, WalkKey};

/// Eviction frees this much more than it must (1% of the cap, at most this), so a full cache doesn't evict on
/// every batch.
const EVICT_SLACK_MAX: i64 = 64 * i64::MIB;

/// How many thumbnails made on demand (`Op::PutOne`) one transaction stores. A grid that fills with misses queues one
/// op each: a transaction (and its commit) per thumbnail was the writer's overhead.
pub(crate) const PUT_ONES_MAX: usize = 32;

/// The payload bytes of the thumbnails made on demand that the queue may hold. Past it the oldest are dropped: a thumbnail
/// still shown is made again when it is next needed (`ThumbCache::put` is a best-effort store), so a writer that stalls
/// costs work, not memory. (A deviation from the plan's bound only in that a drop is not an error: nothing is reported.)
pub(crate) const PUT_ONE_BYTES_MAX: usize = 32 * usize::MIB;

/// Entries deleted per step of an eviction (`evict`): one step's victims are held together in RAM, and a step is one bounded
/// run of deletes.
const EVICT_STEP_VICTIMS: usize = 1024;

/// No transaction evicts much more than this: a cache far over its cap (the cap lowered) is brought down in slices,
/// each its own transaction, so the file is never locked for long (another process waits `pg_dbfile::BUSY_TIMEOUT` at most).
pub(crate) const EVICT_SLICE: i64 = if cfg!(test) { 1000 } else { 256 * i64::MIB };

pub(crate) struct Store {
    /// The cache file's read connections, shared by every reader (`ReaderPool`).
    pub(crate) readers: ReaderPool,
    pub(crate) inbox: Arc<Inbox>,
    pub(crate) writer: Service,
    /// The shared hold on the file (`pg_dbfile::Live`), for as long as the cache is open. `ThumbCache::close` lets it go (taken
    /// then), so a cache still referenced by a service that outlives the app's shutdown doesn't keep the file held.
    pub(crate) live: std::sync::Mutex<Option<pg_dbfile::Live>>,
}

/// The writer's queue: the ops not yet done, in order, and whether more are taken. The writer is woken after each push.
pub(crate) struct Inbox {
    state: Mutex<Queue>,
}

struct Queue {
    ops: VecDeque<Op>,
    /// This queue's part of the process's gauge ([`QUEUED`]): as many as `ops` holds, after each change of it.
    queued: Share<'static>,
    /// The payload bytes of the `PutOne`s queued (kept to `PUT_ONE_BYTES_MAX`).
    put_one_bytes: usize,
    /// False once the cache is closed or its writer has ended: nothing more is queued.
    open: bool,
}

impl Queue {
    /// Brings the gauge in line with the ops held now.
    fn count(&self) {
        self.queued.set(count_u64(self.ops.len()));
    }

    /// Takes the front op. A `PutOne` leaves the byte count with it.
    fn pop(&mut self) -> Option<Op> {
        let op = self.ops.pop_front()?;
        self.count();
        if let Op::PutOne(thumb) = &op {
            self.put_one_bytes = self.put_one_bytes.saturating_sub(thumb.data.len());
        }
        Some(op)
    }

    /// Drops the oldest `PutOne`s while their payloads are over `PUT_ONE_BYTES_MAX`. Other ops are never dropped.
    fn shed_put_ones(&mut self) {
        while self.put_one_bytes > PUT_ONE_BYTES_MAX {
            let Some(at) = self.ops.iter().position(|op| matches!(op, Op::PutOne(_))) else { break };
            if let Some(Op::PutOne(thumb)) = self.ops.remove(at) {
                self.put_one_bytes = self.put_one_bytes.saturating_sub(thumb.data.len());
            }
            tracing::debug!("thumbcache.put_one_shed");
        }
    }
}

impl Inbox {
    pub(crate) fn new() -> Inbox {
        let queue = Queue { ops: VecDeque::new(), queued: QUEUED.share(0), put_one_bytes: 0, open: true };
        Inbox { state: Mutex::new(queue) }
    }

    /// Queues `op`; false, queuing nothing, once the queue is closed. Queuing thumbnails made on demand may drop the oldest of
    /// them (see `PUT_ONE_BYTES_MAX`).
    pub(crate) fn push(&self, op: Op) -> bool {
        let mut queue = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !queue.open {
            return false;
        }
        if let Op::PutOne(thumb) = &op {
            queue.put_one_bytes += thumb.data.len();
        }
        queue.ops.push_back(op);
        queue.shed_put_ones();
        queue.count();
        true
    }

    fn next(&self) -> Option<Op> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).pop()
    }

    /// Pops the `PutOne`s at the front of the queue, up to `max`: the batch the writer stores in one transaction.
    fn next_puts(&self, max: usize) -> Vec<Thumb> {
        let mut queue = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = Vec::new();
        while out.len() < max && matches!(queue.ops.front(), Some(Op::PutOne(_))) {
            if let Some(Op::PutOne(thumb)) = queue.pop() {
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
        queue.count();
        queue.put_one_bytes = 0;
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
        old: Made,
        new: Made,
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
    /// A pass's walks of volumes at a height stopped at these keys (`(volume, key)`): the next pass resumes from each. Written
    /// only while the height's evictions are still `evictions`, the count the pass read, as a checkpoint is (`WALK`).
    Walks {
        height: ThumbHeight,
        seq: i64,
        evictions: i64,
        walks: Vec<(i64, WalkKey)>,
        reply: Sender<Result<()>>,
    },
    /// A batch the cache rejected for want of room, all of whose thumbnails were made, is memoized (its digest) under the
    /// cache's state as it is now (`reader::memo_text`): the next pass with the same batch and state stops without decoding.
    RecordFull {
        digest: u64,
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
            // The entry may have been evicted or forgotten since it was shown: no row to touch is a normal outcome.
            any_rows(touch.execute([id])?);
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
        let _named = pg_span::in_statement("thumbcache.touches");
        let written =
            conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(Error::from).and_then(|tx| {
                let _holder = WriteHolder::begin(&tx);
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
/// and empty. With `heal_due` (the open found the day's check of the totals due) the check runs between the ops, from
/// the walk's position: one chunk before each, and in the idle time until it is done (`maintenance::heal_chunk`). Then
/// the touches are flushed and the WAL merged. The ops done are the items of the thread's span (`thumbcache.writer`),
/// counted as each is done, so a snapshot shows them while the cache is open.
pub(crate) fn write_loop(mut conn: Connection, heal_due: bool, inbox: &Inbox, events: &Bus<Event>, waker: &Waker<'_>) {
    // However the loop ends, the queue closes: no caller is left waiting for an answer that won't come.
    let _closing = Closing(inbox);
    let live = pg_span::live(&tracing::Span::current());
    let mut touches = Touches::default();
    let mut failing = Failing::default();
    // Whether the day's check is running. While it runs the loop does not wait for ops: its chunks are the work then.
    let mut healing = heal_due;
    loop {
        // Before the queue is read, so a check that is due makes a step even when the cache is closed at once.
        if healing {
            heal_step(&mut conn, &mut healing, events);
            // The loop does not wait while the check runs, so the touches are flushed when they fall due here.
            if touches.due() == Some(Duration::ZERO) {
                let mut step = pg_span::tally_timer(TOUCHES);
                step.items(count_u64(touches.ids.len()));
                failing.touches(touches.flush(&mut conn), events);
            }
        }
        // Read before the queue: `close` closes the queue before it quits, so a quit seen here means nothing more
        // will be queued, and an empty queue after it is the end.
        let quitting = waker.quitting();
        match inbox.next() {
            // The thumbnails made on demand queued behind this one are stored with it, in one transaction.
            Some(Op::PutOne(thumb)) => {
                let mut thumbs = vec![thumb];
                thumbs.extend(inbox.next_puts(PUT_ONES_MAX - 1));
                let stored_together = count_u64(thumbs.len());
                let mut step = pg_span::tally_timer(OP_PUT_ONES);
                step.items(stored_together);
                let _named = pg_span::in_statement("thumbcache.put_ones");
                put_ones(&mut conn, &thumbs, &mut touches, &mut failing, events);
                live.items(stored_together);
            }
            Some(op) => {
                apply(op, &mut conn, &mut touches, &mut failing, events);
                live.items(1);
            }
            None if quitting => break,
            // The check's next chunk is the work when the queue is empty (above); the loop does not wait.
            None if healing => {}
            None => {
                if waker.wait_for(touches.due(), "thumbcache.ops") == Woke::Idle {
                    let mut step = pg_span::tally_timer(TOUCHES);
                    step.items(count_u64(touches.ids.len()));
                    failing.touches(touches.flush(&mut conn), events);
                }
            }
        }
    }
    failing.touches(touches.flush(&mut conn), events);
    // The writer's last act: the WAL merged into the file, so the file is whole even if the process ends before the
    // readers close (the last connection to close deletes the WAL, and a reader may still be open). A merge that a reader
    // kept from finishing is told as one that failed.
    match pg_dbfile::checkpoint(&conn, pg_dbfile::CheckpointMode::Truncate) {
        Ok(done) => {
            tracing::info!(
                caller = "thumbcache.close",
                busy = done.busy,
                log_frames = done.log_frames,
                ckpt_frames = done.ckpt_frames,
                wal_bytes_before = done.wal_bytes_before,
                wal_bytes_after = done.wal_bytes_after,
                ms = u64::try_from(done.time.as_millis()).unwrap_or(u64::MAX),
                "thumbcache.checkpoint"
            );
            if done.busy {
                tracing::trace!("thumbcache.wal_busy");
                events.publish(Event::WalNotMerged { error: "a reader kept the log from being merged".to_string() });
            }
        }
        Err(e) => {
            pg_platform::diag::failure("wal_not_merged", &format!("{e:#}"));
            events.publish(Event::WalNotMerged { error: format!("{e:#}") });
        }
    }
}

/// One chunk of the day's check (`maintenance::heal_chunk`), between two ops. The check's last step publishes what the totals
/// were off by, if they were. A failure ends the check for this run: the walk's position is kept, so the next open resumes
/// it, and the failure is a diagnostic (the walk met damage, or the file could not be written). Damage the walk met (in the
/// entries' pages, which an open does not read) is recorded in the file ([`record_damage`]), so the next open moves the
/// file aside and makes it anew; the file is not moved aside here, since it is open. Any other failure is retried at the
/// next open, as it was.
fn heal_step(conn: &mut Connection, healing: &mut bool, events: &Bus<Event>) {
    let _step = pg_span::tally_timer(HEAL_CHUNK);
    let _named = pg_span::in_statement("thumbcache.heal_chunk");
    let chunk = {
        let _holder = WriteHolder::begin(conn);
        heal_chunk(conn)
    };
    match chunk {
        Ok(HealStep::Chunk { fixed: false }) => {}
        Ok(HealStep::Chunk { fixed: true }) => tracing::warn!("thumbcache.chunk_fixed"),
        Ok(HealStep::Done(drift)) => {
            *healing = false;
            if let Some(Drift { kept, actual }) = drift {
                events.publish(Event::TotalsFixed { kept, actual });
            }
        }
        Err(e) => {
            *healing = false;
            if let Some(why) = damage_in(&e)
                && let Err(recording) = record_damage(conn, &why.detail)
            {
                pg_platform::diag::failure("damage_not_recorded", &format!("{recording:#}"));
            }
            pg_platform::diag::failure("heal_failed", &format!("{e:#}"));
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
    // The op is one step of the writer's thread, and the statement it is in, whatever it writes.
    let (step, name) = op_step(&op);
    let _step = pg_span::tally_timer(step);
    let _named = pg_span::in_statement(name);
    // The ops that write in one statement (or one short transaction of their own) hold the file's write lock for their
    // whole step; a store and a forget of many name it per transaction (`put`, `forget_many_entries`).
    let _holder = matches!(
        op,
        Op::Retag { .. }
            | Op::Forget { .. }
            | Op::ForgetHeight { .. }
            | Op::Checked { .. }
            | Op::Walks { .. }
            | Op::RecordFull { .. }
            | Op::Shrink(_)
    )
    .then(|| WriteHolder::begin(conn));
    match op {
        Op::Touch(id) => {
            touches.ids.put(id);
            touches.since.keep_first(Instant::now());
        }
        Op::Put { thumbs, keep_height, reply } => {
            let stored = put(conn, &thumbs, keep_height, touches, failing, events);
            if matches!(stored, Ok(true)) {
                failing.stored(events);
            }
            answered(reply.send((stored, thumbs)));
        }
        Op::PutOne(thumb) => put_ones(conn, std::slice::from_ref(&thumb), touches, failing, events),
        Op::Retag { file_id, old, new, reply } => {
            let done = conn
                .execute(
                    "UPDATE entries SET mtime = ?4, content_gen = ?5 WHERE file_id = ?1 AND mtime = ?2 AND content_gen = ?3",
                    params![file_id.get(), old.mtime, old.content_gen, new.mtime, new.content_gen],
                )
                // Zero rows: the entries changed since the retag was asked for, so none matched (normal).
                .map(any_rows)
                .map_err(Error::from);
            answered(reply.send(done));
        }
        Op::Forget { file_id, reply } => {
            let done = conn
                .execute("DELETE FROM entries WHERE file_id = ?1", params![file_id.get()])
                .map(any_rows)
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
                    let values = params![snapshot.height.get(), volume, through, snapshot.evictions];
                    conn.execute(CHECKPOINT, values).map(any_rows)
                })
                .map_err(Error::from);
            answered(reply.send(done));
        }
        Op::Walks { height, seq, evictions, walks, reply } => {
            let done = walks
                .iter()
                .try_for_each(|(volume, after)| {
                    let values = params![height.get(), volume, seq, after.as_slice(), evictions];
                    conn.execute(WALK, values).map(any_rows)
                })
                .map_err(Error::from);
            answered(reply.send(done));
        }
        Op::RecordFull { digest, reply } => {
            let done = record_full(conn, digest);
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
    // one is begun and read again). Each transaction names the writer as the file's write-lock holder while it is open.
    let mut tx_step = pg_span::tally_timer(PUT_TX);
    tx_step.items(count_u64(thumbs.len()));
    let mut tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut holder = WriteHolder::begin(&tx);
    loop {
        let (total, cap_bytes) = total_and_cap(&tx)?;
        let excess = total + incoming - cap_bytes;
        if excess <= EVICT_SLICE {
            break;
        }
        write_touches(&tx, touches, failing, events)?;
        // A slice is freed even when this batch can't fit in the end: a cache far over its cap comes down. `must` is 1, so
        // nothing is walked only when the other heights hold nothing.
        let freed = evict_step(&tx, EVICT_SLICE, 1, keep_height)?;
        {
            let _commit = pg_span::tally_timer(PUT_COMMIT);
            tx.commit()?;
        }
        drop(holder);
        touches.clear();
        failing.touches(Ok(()), events);
        if freed == 0 {
            return Ok(false);
        }
        tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        holder = WriteHolder::begin(&tx);
    }
    {
        let mut replaced = tx.prepare_cached("DELETE FROM entries WHERE file_id = ?1 AND height = ?2")?;
        for t in thumbs {
            // Zero rows is a thumbnail not stored before (the normal case).
            any_rows(replaced.execute(params![t.file_id.get(), t.height.get()])?);
        }
    }
    let (total, cap_bytes) = total_and_cap(&tx)?;
    let excess = total + incoming - cap_bytes;
    let mut touched = false;
    if excess > 0 {
        // What was shown lately must count before choosing what to evict.
        write_touches(&tx, touches, failing, events)?;
        touched = true;
        // `must` is the excess: when the other heights hold less than that, nothing is walked and there is no room.
        if evict_step(&tx, excess + (cap_bytes / 100).min(EVICT_SLACK_MAX), excess, keep_height)? < excess {
            // No room: store nothing (the replaced and evicted entries come back), but write the touches. If that
            // fails they stay queued for the next flush, which reports it.
            drop(tx);
            drop(holder);
            tracing::debug!(batch = pg_model::num::count_u64(thumbs.len()), "thumbcache.put.no_room");
            failing.touches(touches.flush(conn), events);
            return Ok(false);
        }
    }
    {
        // RETURNING, not last_insert_rowid(): when the batch holds one (file, height) twice the upsert updates, and
        // last_insert_rowid() is then another row's id.
        let mut entry = tx.prepare_cached(
            "INSERT INTO entries(file_id, height, mtime, rotation, content_gen, format, bytes, last_used)
             VALUES (?1, ?2, ?3, ?4, ?7, ?5, ?6, unixepoch())
             ON CONFLICT(file_id, height) DO UPDATE SET mtime = excluded.mtime, rotation = excluded.rotation,
                 content_gen = excluded.content_gen, format = excluded.format, bytes = excluded.bytes,
                 last_used = excluded.last_used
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
                    i64::try_from(jpeg.len()).unwrap_or(i64::MAX),
                    source.content_gen
                ],
                |r| r.get(0),
            )?;
            expect_rows(data.execute(params![id, jpeg])?, 1, format_args!("the JPEG of entry {id}"))?;
            tracing::trace!(file = file_id.get(), height = height.get(), outcome = "stored", "thumbcache.put");
        }
    }
    {
        let _commit = pg_span::tally_timer(PUT_COMMIT);
        tx.commit()?;
    }
    drop(holder);
    if touched {
        touches.clear();
        failing.touches(Ok(()), events);
    }
    Ok(true)
}

/// [`evict`] as a step of its own (`thumbcache.evict`), its items the bytes it freed.
fn evict_step(tx: &Transaction, target: i64, must: i64, keep_height: Option<ThumbHeight>) -> Result<i64> {
    let mut step = pg_span::tally_timer(EVICT);
    let freed = evict(tx, target, must, keep_height)?;
    step.items(u64::try_from(freed).unwrap_or(0));
    if freed > 0 {
        tracing::debug!(freed, target, keep = keep_height.map(|h| h.get()), "thumbcache.evict");
    }
    Ok(freed)
}

fn total_and_cap(conn: &Connection) -> Result<(i64, i64)> {
    Ok(conn.query_row("SELECT t.bytes, l.cap FROM totals t, limits l", [], |r| Ok((r.get(0)?, r.get(1)?)))?)
}

/// A volume's checkpoint at a height (`?1`, `?2`) is `?3`, stored only while the height's evictions are still those the
/// pass read (`?4`): an eviction meanwhile means the pass's work is no longer its own to checkpoint. It completes the
/// volume's round, so its walk (if one stopped) is cleared.
const CHECKPOINT: &str = "INSERT INTO checkpoints(height, volume, seq)
     SELECT ?1, ?2, ?3 WHERE IFNULL((SELECT evictions FROM checked WHERE height = ?1), 0) = ?4
     ON CONFLICT(height, volume) DO UPDATE SET seq = excluded.seq, walk = NULL";

/// A volume's walk at a height (`?1`, `?2`) stopped at the key `?4`, and the walk started at `?3` (kept when the row exists:
/// the change number a walk started at is the one its round checkpoints at). Stored only while the height's evictions are
/// still `?5`, as a checkpoint is.
const WALK: &str = "INSERT INTO checkpoints(height, volume, seq, walk)
     SELECT ?1, ?2, ?3, ?4 WHERE IFNULL((SELECT evictions FROM checked WHERE height = ?1), 0) = ?5
     ON CONFLICT(height, volume) DO UPDATE SET walk = excluded.walk";

/// The memo of a rejected batch (`meta.full_memo`): the digest and the cache's state it was rejected in, written under the
/// state now.
fn record_full(conn: &Connection, digest: u64) -> Result<()> {
    let state = reader::cache_state(conn)?;
    let stored = conn.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES ('full_memo', ?1)",
        [reader::memo_text(state, digest)],
    )?;
    Ok(expect_rows(stored, 1, "the memo of a rejected batch")?)
}

/// A height (`?1`) counts an eviction, so a pass that read its work before doesn't store its watermark (what an eviction
/// does to each height it took from, with [`FORGET_CHECKPOINTS`]).
const FORGET_COUNT: &str = "INSERT INTO checked(height, evictions) VALUES (?1, 1)
     ON CONFLICT(height) DO UPDATE SET evictions = evictions + 1";

/// A height (`?1`) forgets how far each of its volumes was checked: its checkpoints go, so the next pass looks whole.
const FORGET_CHECKPOINTS: &str = "DELETE FROM checkpoints WHERE height = ?1";

/// Where an entry is in the eviction order: least recently used first, then height, bytes and id. The fields are in that
/// order, so the derived `Ord` is the order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Victim {
    last_used: i64,
    height: i64,
    bytes: i64,
    id: i64,
}

/// A height's least recently used entry (`?1`): the height's first key on `entries_height_lru`.
const FIRST_VICTIM: &str =
    "SELECT id, bytes, last_used FROM entries WHERE height = ?1 ORDER BY last_used, bytes, id LIMIT 1";

/// The entry of height `?1` after the victim whose (last_used, bytes, id) are `?2`, `?3`, `?4`: the next key on
/// `entries_height_lru`, which is how each height's candidate moves on through the merge.
const NEXT_VICTIM: &str = "SELECT id, bytes, last_used FROM entries WHERE height = ?1
     AND (last_used, bytes, id) > (?2, ?3, ?4) ORDER BY last_used, bytes, id LIMIT 1";

/// A row of [`FIRST_VICTIM`] or [`NEXT_VICTIM`] as the victim of `height`.
fn victim(r: &rusqlite::Row<'_>, height: i64) -> rusqlite::Result<Victim> {
    Ok(Victim { last_used: r.get(2)?, height, bytes: r.get(1)?, id: r.get(0)? })
}

fn first_victim(tx: &Transaction, height: i64) -> Result<Option<Victim>> {
    let mut stmt = tx.prepare_cached(FIRST_VICTIM)?;
    Ok(stmt.query_row([height], |r| victim(r, height)).optional()?)
}

fn next_victim(tx: &Transaction, after: Victim) -> Result<Option<Victim>> {
    let mut stmt = tx.prepare_cached(NEXT_VICTIM)?;
    let next =
        stmt.query_row(params![after.height, after.last_used, after.bytes, after.id], |r| victim(r, after.height));
    Ok(next.optional()?)
}

/// Deletes the least recently used entries, sparing `keep_height`, until `target` bytes are freed or none is left; returns
/// the bytes freed. Nothing is walked when the other heights hold fewer than `must` bytes between them (`height_totals`):
/// then `must` can't be freed, and the caller has no room either way.
///
/// Otherwise the entries are taken in one K-way merge over the other heights, in the order of [`Victim`]: a heap holds
/// each height's next candidate, so a victim costs one indexed lookup, and the heap is one entry per height (a bounded
/// number, never the entries). A step deletes at most [`EVICT_STEP_VICTIMS`]. The heights evicted from forget how far they
/// were checked (`checked`), and count the eviction, so a pass that read its work before doesn't store its watermark.
fn evict(tx: &Transaction, target: i64, must: i64, keep_height: Option<ThumbHeight>) -> Result<i64> {
    let keep = keep_height.map_or(-1, |h| i64::from(h.get()));
    let others: i64 =
        tx.query_row("SELECT coalesce(sum(bytes), 0) FROM height_totals WHERE height != ?1", [keep], |r| r.get(0))?;
    if others < must {
        return Ok(0);
    }
    let heights: Vec<i64> = tx
        .prepare_cached("SELECT height FROM height_totals WHERE height != ?1 ORDER BY height")?
        .query_map([keep], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    let mut candidates = BinaryHeap::with_capacity(heights.len());
    for height in heights {
        if let Some(first) = first_victim(tx, height)? {
            candidates.push(Reverse(first));
        }
    }
    let mut freed = 0;
    let mut victims = Vec::with_capacity(EVICT_STEP_VICTIMS);
    let mut evicted_heights = BTreeSet::new();
    loop {
        victims.clear();
        while victims.len() < EVICT_STEP_VICTIMS && freed < target {
            let Some(Reverse(next)) = candidates.pop() else { break };
            // The height's following entry is its candidate now. Deleting the victim below doesn't touch it: it sorts after.
            if let Some(after) = next_victim(tx, next)? {
                candidates.push(Reverse(after));
            }
            freed += next.bytes;
            victims.push(next);
        }
        if victims.is_empty() {
            break;
        }
        let mut delete = tx.prepare_cached("DELETE FROM entries WHERE id = ?1")?;
        for v in &victims {
            // The victim was read in this transaction, so its delete must take that row: the bytes counted as freed
            // are only freed then.
            expect_rows(delete.execute([v.id])?, 1, format_args!("entry {}, chosen for eviction", v.id))?;
            evicted_heights.put(v.height);
        }
    }
    let mut forget = tx.prepare_cached(FORGET_COUNT)?;
    let mut unchecked = tx.prepare_cached(FORGET_CHECKPOINTS)?;
    for height in evicted_heights {
        expect_rows(forget.execute([height])?, 1, format_args!("the evictions counted at height {height}"))?;
        // A height with no checkpoints has none to forget: zero rows is normal.
        any_rows(unchecked.execute([height])?);
    }
    Ok(freed)
}

/// The eviction the old query made (`ORDER BY last_used`), with its order made total (`last_used`, `height`, `bytes`, `id`),
/// for `target` bytes: the entries `evict` must delete, and the kept height spared as `evict` spares it. The oracle the tests
/// hold `evict` to.
#[cfg(test)]
fn evict_oracle(tx: &Transaction, target: i64, keep_height: Option<ThumbHeight>) -> Result<Vec<i64>> {
    let keep = keep_height.map_or(-1, |h| i64::from(h.get()));
    let mut lru =
        tx.prepare("SELECT id, bytes FROM entries WHERE height != ?1 ORDER BY last_used, height, bytes, id")?;
    let mut rows = lru.query([keep])?;
    let mut freed = 0;
    let mut out = Vec::new();
    while freed < target {
        let Some(r) = rows.next()? else { break };
        out.push(r.get::<_, i64>(0)?);
        freed += r.get::<_, i64>(1)?;
    }
    Ok(out)
}

/// Files per transaction of [`Op::ForgetMany`]: a file's thumbnails are a few JPEGs, so a chunk is a short write.
pub(crate) const FORGET_CHUNK: usize = 256;

/// The thumbnails of `file_ids` dropped, in transactions of [`FORGET_CHUNK`] files (`entries_removed` keeps the totals).
fn forget_many_entries(conn: &mut Connection, file_ids: &[FileId]) -> Result<()> {
    for chunk in file_ids.chunks(FORGET_CHUNK) {
        let mut step = pg_span::tally_timer(FORGET_CHUNK_STEP);
        step.items(count_u64(chunk.len()));
        let tx = conn.transaction()?;
        let _holder = WriteHolder::begin(&tx);
        {
            let mut delete = tx.prepare_cached("DELETE FROM entries WHERE file_id = ?1")?;
            for id in chunk {
                // A file with no thumbnails has no entry to delete: zero rows is normal.
                any_rows(delete.execute(params![id.get()])?);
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
    // Either delete may find nothing (never stored, or evicted already): zero rows is normal.
    any_rows(
        tx.execute("DELETE FROM entries WHERE file_id = ?1 AND height = ?2", params![file_id.get(), height.get()])?,
    );
    let counted = tx.execute(FORGET_COUNT, [height.get()])?;
    expect_rows(counted, 1, format_args!("the evictions counted at height {height}"))?;
    any_rows(tx.execute(FORGET_CHECKPOINTS, [height.get()])?);
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::mpsc::channel;

    use super::*;
    use crate::maintenance::assert_exact;
    use crate::schema::SCHEMA;
    use crate::types::Source;
    use pg_model::turns::Turns;

    /// A new cache file's layout, in memory: the schema the cache makes, with its triggers.
    fn memory() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn
    }

    /// The cache's entries, `n` of them, from a fixed walk: ids spread over several chunks, four heights, and last-used times
    /// and sizes that tie often. The kept height (16) holds the least recently used entries of all.
    fn seeded(n: i64) -> Connection {
        let mut conn = memory();
        let mut rng = pg_testrng::Rng::new(0xC0FF_EE00_0000_0001);
        let tx = conn.transaction().unwrap();
        for i in 0..n {
            let height = [16, 32, 64, 128][usize::try_from(rng.next_u64() % 4).unwrap()];
            let age = i64::try_from(rng.next_u64() % 40).unwrap();
            let last_used = if height == 16 { age } else { 100 + age };
            let bytes = 100 + i64::try_from(rng.next_u64() % 5).unwrap();
            let id = i * 40_000 + 1;
            assert_eq!(
                tx.execute(
                    "INSERT INTO entries(id, file_id, height, mtime, rotation, content_gen, format, bytes, last_used)
                     VALUES (?1, ?1, ?2, 1, 0, 1, 'jpeg', ?3, ?4)",
                    params![id, height, bytes, last_used],
                )
                .unwrap(),
                1
            );
        }
        tx.commit().unwrap();
        conn
    }

    fn ids(conn: &Connection) -> BTreeSet<i64> {
        let mut stmt = conn.prepare("SELECT id FROM entries").unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
    }

    fn count_at(conn: &Connection, height: i64) -> i64 {
        conn.query_row("SELECT count(*) FROM entries WHERE height = ?1", [height], |r| r.get(0)).unwrap()
    }

    /// `evict` deletes exactly the entries the oracle names, to the byte, with the kept height spared, over several targets
    /// (each past one step's worth of victims), and the counters stay exact after each.
    #[test]
    fn evict_takes_what_the_oracle_takes() {
        let cases = [(Some(16), 150_000_i64), (None, 200_000), (Some(64), i64::MAX / 4)];
        for (keep, target) in cases {
            let keep = keep.map(|h| ThumbHeight::new(h).unwrap());
            let keep_height = keep.map_or(-1, |h| i64::from(h.get()));
            let mut conn = seeded(3_000);
            let before = ids(&conn);
            let others: i64 = conn
                .query_row("SELECT coalesce(sum(bytes), 0) FROM entries WHERE height != ?1", [keep_height], |r| {
                    r.get(0)
                })
                .unwrap();
            let expected: BTreeSet<i64> = {
                // A transaction that is dropped, not committed, rolls back: the oracle changes nothing.
                let tx = conn.transaction().unwrap();
                evict_oracle(&tx, target, keep).unwrap().into_iter().collect()
            };
            assert!(expected.len() > EVICT_STEP_VICTIMS, "the case takes more than one step: {}", expected.len());
            let tx = conn.transaction().unwrap();
            let freed = evict(&tx, target, 0, keep).unwrap();
            tx.commit().unwrap();
            let deleted: BTreeSet<i64> = before.difference(&ids(&conn)).copied().collect();
            assert_eq!(deleted, expected, "keep {keep:?}, target {target}");
            // The last victim may take it past the target; short of the target only when the others run out.
            assert!(freed >= target.min(others) && freed <= others, "freed {freed} of {others}, target {target}");
            assert_exact(&conn);
        }
    }

    /// The kept height is spared even when it holds the least recently used entries and nothing else is there to free: the
    /// others are taken, and no more.
    #[test]
    fn the_kept_height_is_spared_even_when_it_is_the_oldest() {
        let mut conn = seeded(500);
        let kept = count_at(&conn, 16);
        assert!(kept > 0, "the kept height has entries");
        let others: i64 =
            conn.query_row("SELECT coalesce(sum(bytes), 0) FROM entries WHERE height != 16", [], |r| r.get(0)).unwrap();
        let tx = conn.transaction().unwrap();
        let freed = evict(&tx, i64::MAX / 4, 0, Some(ThumbHeight::new(16).unwrap())).unwrap();
        tx.commit().unwrap();
        assert_eq!(freed, others, "the bytes freed are the other heights' bytes");
        assert_eq!(count_at(&conn, 16), kept, "the kept height is untouched");
        assert_eq!(count_at(&conn, 32) + count_at(&conn, 64) + count_at(&conn, 128), 0, "the others are taken");
        assert_exact(&conn);
    }

    /// With fewer bytes in the other heights than `must`, nothing is walked: nothing is deleted and nothing is freed. With the
    /// others' bytes as `must`, the walk runs.
    #[test]
    fn eviction_is_not_walked_when_the_others_cannot_free_enough() {
        let mut conn = seeded(300);
        let keep = Some(ThumbHeight::new(16).unwrap());
        let others: i64 =
            conn.query_row("SELECT coalesce(sum(bytes), 0) FROM entries WHERE height != 16", [], |r| r.get(0)).unwrap();
        let before = ids(&conn);
        let tx = conn.transaction().unwrap();
        assert_eq!(evict(&tx, 1, others + 1, keep).unwrap(), 0);
        tx.commit().unwrap();
        assert_eq!(ids(&conn), before, "nothing was deleted");
        let tx = conn.transaction().unwrap();
        assert!(evict(&tx, 1, others, keep).unwrap() > 0, "the others can make the room: the walk runs");
        tx.commit().unwrap();
        assert!(ids(&conn).len() < before.len());
    }

    /// The merge's lookups are served by the indexes it is written for: the height's entries in file-id order, and the
    /// height's least recently used entries (`entries_height_lru`).
    #[test]
    fn the_eviction_lookups_use_the_height_indexes() {
        use pg_catalog::fixture::plan::{Plan, steps_of};
        let conn = memory();
        // The catalog's plan guard (`Plan::of`), which binds NULL to each parameter: a plan does not depend on the values.
        let plan = |sql: &str| -> Vec<String> { steps_of(&Plan::of(&conn, sql).unwrap()) };
        let first = plan(FIRST_VICTIM);
        assert!(first.iter().any(|d| d.contains("INDEX entries_height_lru (")), "{first:?}");
        let next = plan(NEXT_VICTIM);
        assert!(next.iter().any(|d| d.contains("INDEX entries_height_lru (")), "{next:?}");
        let merged = plan(crate::ENTRIES_OF_HEIGHT);
        assert!(merged.iter().any(|d| d.contains("INDEX entries_height (")), "{merged:?}");
    }

    /// The queue holds at most `PUT_ONE_BYTES_MAX` of thumbnails made on demand: the oldest go first, and no other op is
    /// dropped. With 40 MiB pushed in 1 MiB thumbnails, the newest 32 are kept.
    #[test]
    fn the_queued_puts_are_capped_and_the_oldest_go_first() {
        let inbox = Inbox::new();
        assert!(inbox.push(Op::Touch(7)));
        for i in 0..40 {
            assert!(inbox.push(Op::PutOne(thumb_of(i, usize::MIB))));
        }
        let mut ops = Vec::new();
        while let Some(op) = inbox.next() {
            ops.push(op);
        }
        let kept: Vec<i64> = ops
            .iter()
            .filter_map(|op| match op {
                Op::PutOne(thumb) => Some(thumb.file_id.get()),
                _ => None,
            })
            .collect();
        assert_eq!(kept, (8..40).collect::<Vec<_>>(), "the oldest eight are dropped");
        assert!(ops.iter().any(|op| matches!(op, Op::Touch(7))), "the other ops are kept");
    }

    /// The writer's span counts each op as it is done, while the writer runs: thumbnails stored together are each one.
    #[test]
    fn the_writers_span_counts_the_ops_done() {
        let dir = pg_testkit::run_folder("scratch_thumbcache", "writer-items").unwrap();
        let path = dir.join("thumbs.sqlite");
        let version = pg_model::versions::THUMBS_VERSION;
        let opened = crate::schema::open_writer(&path, "test-catalog", None, version, &|| true).unwrap();
        // The span has counters only under a subscriber, which the capture installs.
        let (items, _) = pg_testkit::capture(|| {
            let inbox = Arc::new(Inbox::new());
            for file in 0..3 {
                assert!(inbox.push(Op::PutOne(thumb_of(file, 10))));
            }
            assert!(inbox.push(Op::Touch(1)));
            let (reply, answer) = channel();
            assert!(inbox.push(Op::Flush(reply)));
            let span = pg_span::resident!("thumbcache.writer");
            let live = pg_span::live(&span);
            let body = inbox.clone();
            let writer = Service::start("thumbnail cache", span, move |waker| {
                write_loop(opened.conn, opened.heal_due, &body, &Bus::new(8), waker);
            })
            .unwrap();
            answer.recv().unwrap();
            // The flush answers from inside its step, just before it is counted.
            pg_testkit::wait_until(
                Duration::from_secs(10),
                || "the five ops to be counted",
                || live.snapshot().unwrap().items >= 5,
            );
            assert!(writer.is_running(), "the count shows before the writer ends");
            inbox.close();
            writer.stop();
            live.snapshot().unwrap().items
        });
        assert_eq!(items, 5);
        drop(opened.live);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A queue's part of the process's gauge is the ops it holds: through pushes, a shed, pops, and the writer's end,
    /// which drops what is left. (The part is read, not the gauge: the other tests' queues are in the sum.)
    #[test]
    fn a_queues_part_of_the_gauge_is_the_ops_it_holds() {
        let inbox = Inbox::new();
        let counted = || {
            let queue = inbox.state.lock().unwrap();
            (queue.queued.held(), count_u64(queue.ops.len()))
        };
        assert!(inbox.push(Op::Touch(1)));
        // The second of these is over the bytes the queue may hold, so the first is shed.
        assert!(inbox.push(Op::PutOne(thumb_of(1, PUT_ONE_BYTES_MAX))));
        assert!(inbox.push(Op::PutOne(thumb_of(2, 1))));
        assert_eq!(counted(), (2, 2));
        assert!(matches!(inbox.next(), Some(Op::Touch(1))));
        assert_eq!(counted(), (1, 1));
        assert!(inbox.push(Op::Touch(2)));
        drop(Closing(&inbox));
        assert_eq!(counted(), (0, 0));
        assert!(!inbox.push(Op::Touch(3)), "the queue is closed");
        assert_eq!(counted(), (0, 0));
    }

    fn thumb_of(file: i64, bytes: usize) -> Thumb {
        Thumb {
            file_id: FileId::new(file),
            height: ThumbHeight::of::<100>(),
            source: Source { mtime: 1, turns: Turns::new(0), content_gen: 1 },
            data: vec![0; bytes],
        }
    }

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
