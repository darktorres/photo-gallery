//! The inbox: what the app tells the user, kept in the catalog until they dismiss it. A service:
//! it holds the catalog's path, and its own connection on its own thread; it never reaches the `App`.
//!
//! Every producer posts a [`Notice`] ([`Inbox::post_notice`]), from any thread: the notice is logged there and then (so a
//! notice the inbox can't keep is still in the log), and queued for the writer. The writer keeps it as its lifecycle says
//! (`pg_catalog::inbox`), and after every change it reads the inbox and publishes what it lists ([`InboxEvent::Changed`]),
//! with a [`InboxEvent::Toast`] for each entry that is news (the toast rule, below). What another process changes (the
//! command line, the job's ledger writes) is found by the catalog's `data_version`, looked at every [`POLL`] and when
//! poked ([`Inbox::check_now`]). The window's marks and dismissals are queued the same way; it never reads the catalog for
//! the inbox.
//!
//! **The work log.** What is queued is one `Work`, under one lock with a condvar, shared by the handles and the writer:
//! a wake is never lost, and a close waits at most for the writer's 5 s drain. Every op takes a sequence number under that
//! lock, in the same critical section as its push, and the writer applies what it takes in that order, across every kind
//! of op (a thumbnail's failure reported before the user's Retry is written before it, so the Retry relists it). The lock
//! is held only to push or to swap, never across SQL. What `Work` holds:
//! - Events: a bounded queue ([`EVENTS`]); one it has no room for is counted, and a [`Notice::NoticesLost`] says how
//!   many after the next write that goes through.
//! - States' posts, replaces, clears and resolves (a [`Trigger`]: it clears every kept kind its resolver matches). A post
//!   folds into the latest waiting post of its key and carries its repeats forward (so the count never under-counts),
//!   unless a clear or a resolve waits after it; a replace or a clear removes every waiting op inside its scope; an identical
//!   waiting resolve is moot. 50 same-data posts between two drains are one upsert whose count rises by 50. Bounded by the
//!   keys and scopes waiting.
//! - Marks, dismissals and the Retry: at human rate, never dropped.
//! - The window's thumbnail reports, the latest per file.
//! - The flags: whether the inbox is viewed (the latest wins: the ledgers' counts are read only then), a poke, the stop.
//!
//! Whether a clear has work is decided by SQL on the writer: `clear_notices` (which is `replace_notices` with no notices)
//! reads `notices(kind, root)` first and takes no write lock when nothing is stored.
//!
//! A pass's failure ledger (`pg_catalog::ledger`) is an entry of its own, listed with the rows. The writer also keeps
//! the thumbnails' ledger for the thumbnails the window makes ([`Inbox::thumb_failed`], [`Inbox::thumb_made`]), and
//! carries out the user's Retry ([`Inbox::retry`]).
//!
//! ### The writer (`pg_app::Inbox`)
//!
//! `pg_app::Inbox` (`App::inbox`) is the one way in. `post` logs the notice on the caller's thread (a kept state posted
//! again within `LOG_AGAIN`, a minute, is not logged again) and queues it for the inbox's writer, a thread with its own
//! connection. The writer keeps it, then reads the inbox and publishes what it lists (`InboxEvent::Changed`) and a `Toast`
//! for each entry that is news. What another process changed (the command line, a pass's own connection) is found by the
//! catalog's `data_version`, every 30 s (`POLL`), when the window is activated, after each of the job's rounds, and
//! whenever a pass changes a ledger (`Inbox::check_now`). The window never reads the catalog for the inbox's listing.
//!
//! **Failures.** The writer's connection waits `BUSY_TIMEOUT` (100 ms, set by `Catalog::set_busy_timeout`; every other
//! connection waits 5 s) for a lock another process holds. Behind this process's own writes it waits its turn at the
//! catalog's write gate, and gives that wait up at the close's deadline (`pg_catalog::give_up_writes_at`). A write that is
//! still busy (`pg_catalog::Error::is_busy`, which walks the error's chain) is tried again, in order, until it goes
//! through: a scan's batch or an import's flush only delays it. Any other failure, `SQLITE_LOCKED` included (a conflict
//! inside the connection, which trying again on the same connection could loop on), is not tried again: a lost event, post or
//! replace counts toward `NoticesLost`. A dismissal or a Retry that fails is reported to the user (`Notice::InboxWriteFailed`)
//! and the inbox is read again, which undoes the window's optimistic change; a mark that fails is reported, and is not sent
//! again until a new event (no mark forces a read). None of these counts as lost. A clear or a resolve that fails counts
//! nothing: the notices it would have removed stay, so none is lost. `NoticesLost` is posted after the next write that
//! goes through, and counts lost notices only. The Retry is one writer command: it writes `Catalog::retry_failures`, then
//! wakes the job. The writer applies its ops through a small `Store` trait, so the tests inject
//! `SQLITE_BUSY` and `SQLITE_LOCKED`.
//!
//! **Shutdown.** `Inbox::close` sets the stop under the `Work` lock and wakes the writer, which goes on writing (and trying
//! a busy catalog again) what is queued until it is empty or `SHUTDOWN_DRAIN` (5 s) has passed since the call, then logs
//! what is left.
//!
//! **The user's writes are journaled.** A user's write (a mark, a dismissal, "Clear all", a Retry) is appended to the
//! journal (`journal`, a file in the app's home, not the catalog) by the caller, before the write is acknowledged: the
//! append is flushed to disk first, so the acknowledged write survives a shutdown that finds the catalog busy, and does
//! not depend on the catalog's lock. The writer applies it to the catalog and removes it from the journal once it is
//! written or refused. The writes still in the journal are replayed at the next start (`Writer::replay`). A write whose
//! append fails is kept in memory, written again with the next change, and the user is told it is not saved yet
//! (`Notice::InboxWriteFailed`).
//! `App::shutdown` is idempotent, and `impl Drop for App` calls it, so a front end that only drops the app still closes the
//! cache, the inbox and the catalogs in their order.
//!
//! **Counts only when viewed.** A ledger entry is listed from its cheap state (see `ledger.rs`). Its counts (the total, how many are
//! new, how many came since a dismissal) are read only while the inbox is open (`Inbox::set_viewing`); otherwise
//! `Entry.counts` is `None` and nothing renders a count. A row's count is its posts, always read.
//!
//! **The toast rule.** An event toasts when it is new. A state toasts when it becomes unread (new, or posted again with new
//! data after it was read or dismissed), or when its `rev` rises while it is unread, at most once per entry per
//! `LOG_AGAIN` (60 s): a run of failing files toasts once, and the entry shows the latest. A ledger toasts when it turns
//! unread. A transient notice is only logged and toasted. The startup's listing is the baseline and toasts nothing.
//!
//! **The decoder.** A stored row of a known kind whose payload doesn't read (a field it needs is missing) reads as
//! `Unknown` with the error, which the writer logs once per kind per process; a retired or unknown kind is expected and
//! not reported.
//!
//! The job posts through `pg_jobs::NoticeSink` (`post`, `replace`, `resolve`, `poke`), which the inbox implements; it lives in
//! `pg-jobs` so that the job (`pg_library::runner`) and the writer (`pg_writeback`) both post through it. Tests use
//! `pg_jobs_testkit::RecordingSink`. The command line passes a printing sink and prints the same words
//! (`pg_wording::notice_line`) for the notices it has. A rebuilt catalog's notice is `Rebuilt::notice`.

use crate::retry_wake::RetryWake;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pg_catalog::inbox::Mark;
use pg_catalog::ledger::Failure;
use pg_catalog::{Catalog, Role};
use pg_jobs::NoticeSink;
use pg_jobs::events::{Bus, Subscription};
use pg_model::ids::FileId;
use pg_model::inbox::{InboxEntry as Entry, InboxEntryId as EntryId, QueuedInboxWrite};
use pg_model::notice::{FilePass, InboxAction, Key, KeyBuf, Level, Lifecycle, Notice, Trigger};
use pg_model::num::count_u64;
use pg_platform::clock::unix_now;

use crate::error::{Error, Result};
use journal::Journal;

mod journal;

/// The journal's file name, in the app's home folder beside the preferences (the app passes it to [`Inbox::start`]).
pub(crate) const JOURNAL_FILE: &str = "inbox-journal.jsonl";

/// How many Events wait for the writer before one is counted as lost (a catalog locked for long by another process).
pub(crate) const EVENTS: usize = 1024;

/// How often the writer looks for what another process changed.
pub(crate) const POLL: Duration = Duration::from_secs(30);

/// How many entries the inbox lists, newest first.
pub(crate) const LISTED: usize = 200;

/// A kept notice posted again within this long is not logged again (an edit failing at every key); a state's new
/// revision is not toasted again within it either.
pub(crate) const LOG_AGAIN: Duration = Duration::from_secs(60);

/// How long a write of the inbox's waits for a lock another connection holds before it is tried again: the writer
/// looks for a stop between tries, so a close is seen within about this long.
pub(crate) const BUSY_TIMEOUT: Duration = Duration::from_millis(100);

/// The pause between two tries of a busy write (a close or new work ends it early).
const RETRY_PAUSE: Duration = Duration::from_millis(50);

/// How long the writer goes on writing what is queued after `Inbox::close`, while the catalog stays busy.
pub(crate) const SHUTDOWN_DRAIN: Duration = Duration::from_secs(5);

/// After this many busy tries in a row of one write (about 7 s) the writer logs that it is waiting.
const BUSY_WARN: u32 = 50;

/// What the inbox lists now: its entries, newest first, and how many are unread.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InboxListing {
    /// The entries listed, in order.
    pub entries: Vec<Entry>,
    /// How many of them are unread.
    pub unread: u64,
    /// The sequence of the last write this listing reflects (every write up to it is in the listing's state, or was
    /// refused). A write with a higher sequence is not reflected yet: a window's optimistic change for it stays until a
    /// listing says otherwise (`Inbox::dismiss` gives the sequence).
    pub through: u64,
}

/// What the inbox tells its subscribers.
#[derive(Clone, Debug)]
pub enum InboxEvent {
    /// The inbox changed: what it lists now.
    Changed(Arc<InboxListing>),
    /// A notice to show now: a new entry, one posted again that says something new, or a transient notice.
    Toast(Notice),
}

/// A kept state's change, waiting for the writer. Each supersedes the waiting ones it covers (`Work::state`).
enum StateOp {
    /// Post `notice` (kept under `key`), `repeats` times: the waiting posts of its key are folded in.
    Post { key: KeyBuf, notice: Notice, repeats: u64, at: i64 },
    /// The kept notices of `scope` are now `notices` (never empty: that is a `Clear`).
    Replace { scope: KeyBuf, notices: Vec<Notice>, at: i64 },
    /// The kept notices of `scope` no longer hold.
    Clear { scope: KeyBuf },
    /// The kept notices that `trigger` clears no longer hold, whatever their folder (`Catalog::resolve_notices`).
    Resolve(Trigger),
}

impl StateOp {
    /// Whether everything this op touches is inside `scope`, so a later replace or clear of `scope` makes it moot. A
    /// resolve touches kinds by their trigger, so it is never moot for a scope.
    fn within(&self, scope: &KeyBuf) -> bool {
        match self {
            StateOp::Post { key, .. } => covers(scope, key),
            StateOp::Replace { scope: inner, .. } | StateOp::Clear { scope: inner } => covers(scope, inner),
            StateOp::Resolve(_) => false,
        }
    }

    /// Whether this op may clear a waiting post of `key`: a clear or replace whose scope covers it, or any resolve.
    fn clears(&self, key: &KeyBuf) -> bool {
        match self {
            StateOp::Post { .. } => false,
            StateOp::Replace { scope, .. } | StateOp::Clear { scope } => covers(scope, key),
            StateOp::Resolve(_) => true,
        }
    }
}

/// Whether `scope` covers `key` (a key, or a narrower scope): the same kind and folder, and the same part unless the
/// scope names every part. The folders are compared as given, so two paths in one library folder are not found to
/// cover each other: such ops are then both applied, in order, which is what they would be anyway.
fn covers(scope: &KeyBuf, key: &KeyBuf) -> bool {
    scope.code == key.code && scope.root == key.root && (scope.part.is_none() || scope.part == key.part)
}

/// What the user does to the inbox: never dropped. Each is journaled (`QueuedInboxWrite`, `Inbox::journal_write`) before it
/// is acknowledged, so a write that the run ends before is written at the next start.
enum Mutation {
    /// Mark these entries read, as they were displayed (one mark, or "Mark all read").
    MarkRead(Vec<EntryId>),
    /// Dismiss these entries, as they were displayed (a dismissal).
    Dismiss(Vec<EntryId>, InboxAction),
    /// "Clear all": every entry the inbox lists goes, not only the ones displayed (`Catalog::dismiss_all_listed`).
    ClearAll,
    /// The user's Retry of a pass's failed files, then what follows it once written (the job woken).
    Retry(FilePass, Box<dyn FnOnce() + Send>),
}

impl Mutation {
    /// The write as the journal keeps it.
    fn queued(&self) -> QueuedInboxWrite {
        match self {
            Mutation::MarkRead(ids) => QueuedInboxWrite::Mark(ids.clone()),
            Mutation::Dismiss(ids, _) => QueuedInboxWrite::Dismiss(ids.clone()),
            Mutation::ClearAll => QueuedInboxWrite::ClearAll,
            Mutation::Retry(pass, _) => QueuedInboxWrite::Retry(*pass),
        }
    }

    /// The write a queued one is replayed as: a dismissal is reported as one. A replayed Retry has nothing to run after
    /// it: the writer notes it (`Shared::retry_replayed`), and the library's start wakes the job for it.
    fn replayed(write: QueuedInboxWrite) -> Mutation {
        match write {
            QueuedInboxWrite::Mark(ids) => Mutation::MarkRead(ids),
            QueuedInboxWrite::Dismiss(ids) => Mutation::Dismiss(ids, InboxAction::Dismiss),
            QueuedInboxWrite::ClearAll => Mutation::ClearAll,
            QueuedInboxWrite::Retry(pass) => Mutation::Retry(pass, Box::new(|| {})),
        }
    }

    /// The inbox action a failure of this write is reported as.
    fn action(&self) -> InboxAction {
        match self {
            Mutation::MarkRead(_) => InboxAction::Mark,
            Mutation::Dismiss(_, action) => *action,
            Mutation::ClearAll => InboxAction::ClearAll,
            Mutation::Retry(..) => InboxAction::Retry,
        }
    }
}

/// A thumbnail the window asked for: it couldn't be made, or it was. The default is only the placeholder that
/// `Work::thumb` stores for a new entry before it assigns the report.
#[derive(Default)]
enum Thumb {
    Failed(Failure),
    #[default]
    Made,
}

/// An op the writer took, in sequence order. A user's write carries its journal id (`Journal::append`).
enum Op {
    Event { notice: Notice, at: i64 },
    State(StateOp),
    Mutation(u64, Mutation),
    Thumb(FileId, Thumb),
}

/// What is queued for the writer, under one lock (see the module's header).
#[derive(Default)]
struct Work {
    /// The last sequence number given.
    next: u64,
    events: VecDeque<(u64, Notice, i64)>,
    /// Events the queue had no room for, since the writer last took it.
    overflow: u64,
    states: Vec<(u64, StateOp)>,
    /// The user's writes, each with its sequence and its journal id.
    mutations: Vec<(u64, u64, Mutation)>,
    /// The latest report per file.
    thumbs: BTreeMap<FileId, (u64, Thumb)>,
    /// Whether the inbox is viewed, when it was set since the writer last took it (the latest wins).
    viewing: Option<bool>,
    poke: bool,
    /// The inbox is closed: nothing more is queued, and the writer ends once it has written what is.
    stop: bool,
    /// The last sequence number the writer has applied, and read the inbox after: what `Inbox::idle` and a test
    /// wait on.
    done: u64,
}

/// What the writer takes from `Work` at once.
struct Batch {
    ops: Vec<Op>,
    overflow: u64,
    viewing: Option<bool>,
    stop: bool,
    /// The last sequence number given when it was taken.
    last: u64,
}

impl Work {
    fn seq(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// Queue an Event. 0 when it is queued; else the queue is full, and how many it had no room for since the writer
    /// last took it, this one included.
    fn event(&mut self, notice: Notice, at: i64) -> u64 {
        if self.events.len() >= EVENTS {
            self.overflow += 1;
            return self.overflow;
        }
        let seq = self.seq();
        self.events.push_back((seq, notice, at));
        0
    }

    /// Queue a state's op, superseding the waiting ones it covers.
    ///
    /// A post folds into the latest waiting post of its key only when nothing that clears the key waits after that post: a
    /// clear ends the post's state, so the post after it starts a new count. (A mark or a dismissal between two posts
    /// does not stop the fold: the count and the latest data come out the same either way.)
    fn state(&mut self, mut op: StateOp) {
        match &mut op {
            StateOp::Post { key, repeats, .. } => {
                let same =
                    self.states.iter().rposition(|(_, s)| matches!(s, StateOp::Post { key: k, .. } if *k == *key));
                if let Some(at) = same
                    && !self.states.get(at + 1..).into_iter().flatten().any(|(_, s)| s.clears(key))
                    && let (_, StateOp::Post { repeats: before, .. }) = self.states.remove(at)
                {
                    *repeats = repeats.saturating_add(before);
                }
            }
            StateOp::Replace { scope, .. } | StateOp::Clear { scope } => {
                let scope = &*scope;
                self.states.retain(|(_, s)| !s.within(scope));
            }
            StateOp::Resolve(trigger) => {
                // A waiting resolve of the same trigger is moot: this one clears whatever that one would, since a
                // notice posted between them is of a kind the trigger clears too.
                let trigger = *trigger;
                self.states.retain(|(_, s)| !matches!(s, StateOp::Resolve(t) if *t == trigger));
            }
        }
        let seq = self.seq();
        self.states.push((seq, op));
    }

    /// Queue a user's write, journaled as `journal`; its sequence.
    fn mutation(&mut self, journal: u64, mutation: Mutation) -> u64 {
        self.queue_mutation(journal, mutation);
        // `queue_mutation` gave the write the last sequence number.
        self.next
    }

    /// [`Work::mutation`] for a write whose sequence no one reads.
    fn queue_mutation(&mut self, journal: u64, mutation: Mutation) {
        let seq = self.seq();
        self.mutations.push((seq, journal, mutation));
    }

    fn thumb(&mut self, file: FileId, thumb: Thumb) {
        let seq = self.seq();
        *self.thumbs.entry(file).or_default() = (seq, thumb);
    }

    fn has_work(&self) -> bool {
        !self.events.is_empty()
            || !self.states.is_empty()
            || !self.mutations.is_empty()
            || !self.thumbs.is_empty()
            || self.overflow > 0
            || self.viewing.is_some()
            || self.poke
    }

    /// Everything queued, in sequence order, and the flags.
    fn take(&mut self) -> Batch {
        let mut ops: Vec<(u64, Op)> = Vec::new();
        ops.extend(self.events.drain(..).map(|(seq, notice, at)| (seq, Op::Event { notice, at })));
        ops.extend(self.states.drain(..).map(|(seq, op)| (seq, Op::State(op))));
        ops.extend(self.mutations.drain(..).map(|(seq, journal, m)| (seq, Op::Mutation(journal, m))));
        ops.extend(std::mem::take(&mut self.thumbs).into_iter().map(|(file, (seq, t))| (seq, Op::Thumb(file, t))));
        ops.sort_by_key(|(seq, _)| *seq);
        self.poke = false;
        Batch {
            ops: ops.into_iter().map(|(_, op)| op).collect(),
            overflow: std::mem::take(&mut self.overflow),
            viewing: self.viewing.take(),
            stop: self.stop,
            last: self.next,
        }
    }
}

/// What the handles and the writer share.
#[derive(Default)]
struct Shared {
    work: Mutex<Work>,
    /// The writer waits on it: every op queued, a poke and the close wake it.
    wake: Condvar,
    /// The writer has applied a batch and read the inbox after it (`Work::done`).
    applied: Condvar,
    /// Set when the writer replays a queued Retry at the start (`Writer::replay`); the library's start takes it and
    /// wakes the job, which makes the Retry's files.
    retry_replayed: Arc<RetryWake>,
    /// When the writer gives up what it can't write: given at the close, and read by a write already waiting.
    close_by: Arc<OnceLock<Instant>>,
}

impl Shared {
    fn work(&self) -> MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The close's deadline, [`SHUTDOWN_DRAIN`] after the first call.
    fn close_by(&self) -> Instant {
        *self.close_by.get_or_init(|| Instant::now() + SHUTDOWN_DRAIN)
    }
}

/// How a posted notice is kept.
enum Keeping {
    Toast,
    Nothing,
    State(KeyBuf),
    Event,
}

/// The app's notice inbox: posted notices, their kept state and the listing the window shows. Its writer thread opens
/// its own catalog connection (see `Inbox::start`).
pub struct Inbox {
    shared: Arc<Shared>,
    /// The user's writes until they are applied (`Inbox::journal_write`). Its lock is a leaf: nothing else is taken under it.
    journal: Arc<Mutex<Journal>>,
    events: Arc<Bus<InboxEvent>>,
    /// The subscription taken when the inbox started, for the first subscriber: the notices of the app's opening reach it.
    first: Mutex<Option<Subscription<InboxEvent>>>,
    listing: Arc<Mutex<Arc<InboxListing>>>,
    /// When each kept notice was last logged, by its key; only the keys logged within [`LOG_AGAIN`] are kept.
    logged: Mutex<BTreeMap<String, Instant>>,
    /// The thumbnails' ledger may hold files: a thumbnail the window makes is sent to clear its file only then.
    thumb_failures: Arc<AtomicBool>,
    writer: Mutex<Option<JoinHandle<()>>>,
}

/// The writer never outlives the inbox that started it: dropping the inbox closes it, as `Inbox::close` does (a second
/// close does nothing). So an early return from opening the app, after the writer has started, does not leave the writer
/// running on its own catalog connection.
impl Drop for Inbox {
    fn drop(&mut self) {
        self.close();
    }
}

impl Inbox {
    /// Start the inbox of the catalog at `catalog_path` (prepared), with the journal of the user's writes at
    /// `journal_path`: its writer opens its own connection, and replays what the journal holds. An error if the thread
    /// can't start, or the journal can't be read.
    pub(crate) fn start(catalog_path: PathBuf, journal_path: PathBuf) -> Result<Arc<Inbox>> {
        let journal = Journal::open(journal_path)
            .map_err(|e| Error::Failed(format!("the inbox's journal can't be read: {e}")))?;
        let journal = Arc::new(Mutex::new(journal));
        let shared = Arc::new(Shared::default());
        let events: Arc<Bus<InboxEvent>> = Arc::new(Bus::new(256));
        let first = Mutex::new(Some(events.subscribe()));
        let listing = Arc::new(Mutex::new(Arc::new(InboxListing::default())));
        let thumb_failures = Arc::new(AtomicBool::new(true));
        let writer =
            Writer::new(shared.clone(), journal.clone(), events.clone(), listing.clone(), thumb_failures.clone());
        let thread = std::thread::Builder::new()
            .name("inbox-writer".into())
            .spawn(move || writer.run(&catalog_path))
            .map_err(|e| Error::Failed(format!("can't start the inbox: {e}")))?;
        Ok(Arc::new(Inbox {
            shared,
            journal,
            events,
            first,
            listing,
            logged: Mutex::new(BTreeMap::new()),
            thumb_failures,
            writer: Mutex::new(Some(thread)),
        }))
    }

    /// The flag the writer sets when it replays a queued Retry at the start. The library takes it when it starts, and
    /// wakes the job for the Retry's files (`LibraryService::start`).
    pub(crate) fn retries_replayed(&self) -> Arc<RetryWake> {
        self.shared.retry_replayed.clone()
    }

    /// Queue work for the writer and wake it; `None` once the inbox is closed (the work is dropped: a post was only
    /// logged).
    ///
    /// Lock order: a caller may hold the library's writer slot (`Library::tend` posts write-stopped under it), so the
    /// order is writer slot → `Work`. Nothing else is locked while `Work` is held, and the inbox's writer never takes
    /// the slot.
    fn push<R>(&self, f: impl FnOnce(&mut Work) -> R) -> Option<R> {
        let mut work = self.shared.work();
        if work.stop {
            return None;
        }
        let result = f(&mut work);
        drop(work);
        self.shared.wake.notify_one();
        Some(result)
    }

    /// [`Inbox::push`] for work with no result to read: once the inbox is closed, the work is dropped as `push` drops it.
    fn queue(&self, f: impl FnOnce(&mut Work)) {
        let mut work = self.shared.work();
        if work.stop {
            return;
        }
        f(&mut work);
        // Unlocked before the wake, so the woken writer does not block on it.
        drop(work);
        self.shared.wake.notify_one();
    }

    /// Tell the user `notice`: it is logged now, and kept as its lifecycle says (a transient one is only toasted).
    pub fn post_notice(&self, notice: Notice) {
        self.log(&notice);
        let keeping = match notice.lifecycle() {
            Lifecycle::Transient => Keeping::Toast,
            // Built from the failure ledger when the inbox is read, never posted.
            Lifecycle::Ledger(_) => Keeping::Nothing,
            Lifecycle::State(key, _) => Keeping::State(key.to_buf()),
            Lifecycle::Event => Keeping::Event,
        };
        let at = unix_now();
        match keeping {
            Keeping::Toast => self.events.publish(InboxEvent::Toast(notice)),
            Keeping::Nothing => {}
            Keeping::State(key) => {
                self.queue(|w| w.state(StateOp::Post { key, notice, repeats: 1, at }));
            }
            Keeping::Event => {
                if self.push(|w| w.event(notice, at)) == Some(1) {
                    tracing::warn!("the inbox couldn't keep notices: its queue is full");
                }
            }
        }
    }

    /// The kept notices of `scope` are now `notices` (`pg_catalog::Catalog::replace_notices`); none is a clear.
    pub fn replace_kept(&self, scope: KeyBuf, notices: Vec<Notice>) {
        if notices.is_empty() {
            self.clear(scope);
            return;
        }
        for notice in &notices {
            self.log(notice);
        }
        let at = unix_now();
        self.queue(|w| w.state(StateOp::Replace { scope, notices, at }));
    }

    /// The kept notices `key` names no longer hold (a key with no part names every part). Whether any is stored is
    /// the writer's to find (one indexed read): a clear of what isn't there takes no write lock.
    pub fn clear(&self, key: KeyBuf) {
        self.queue(|w| w.state(StateOp::Clear { scope: key }));
    }

    /// The kept notices that `trigger` clears no longer hold (every kind whose resolver it matches, in every folder).
    /// Queued like any state op, so it is applied in order with the posts around it.
    pub fn clear_resolved_by(&self, trigger: Trigger) {
        self.queue(|w| w.state(StateOp::Resolve(trigger)));
    }

    /// Mark the entries `ids` read, as they were displayed (a row at its revision, a ledger up to its serial).
    pub fn mark_read(&self, ids: Vec<EntryId>) {
        if !ids.is_empty() {
            self.queue_write(Mutation::MarkRead(ids));
        }
    }

    /// Dismiss the entry `id`, as it was displayed. Its write's sequence (see [`InboxListing::through`]), 0 when none
    /// was queued.
    pub fn dismiss(&self, id: EntryId) -> u64 {
        self.dismiss_with(vec![id], InboxAction::Dismiss)
    }

    /// "Clear all": every entry the inbox lists goes, by the inbox's filter, not only the rows the window holds (the
    /// window's listing is at most `LISTED` of them). Its write's sequence.
    pub fn clear_all(&self) -> u64 {
        self.submit(Mutation::ClearAll)
    }

    fn dismiss_with(&self, ids: Vec<EntryId>, action: InboxAction) -> u64 {
        if ids.is_empty() {
            return 0;
        }
        self.submit(Mutation::Dismiss(ids, action))
    }

    /// Journal a user's write, then queue it for the writer; its sequence (0 once the inbox is closed: the write is
    /// journaled, so the next start writes it). The journal append is flushed before this returns, so the caller's
    /// acknowledgement means the write is on disk.
    fn submit(&self, mutation: Mutation) -> u64 {
        let journal = self.journal_write(mutation.queued(), mutation.action());
        self.push(|w| w.mutation(journal, mutation)).unwrap_or(0)
    }

    /// [`Inbox::submit`] for a write whose sequence no caller needs: journaled and queued the same way.
    fn queue_write(&self, mutation: Mutation) {
        let journal = self.journal_write(mutation.queued(), mutation.action());
        self.queue(|w| w.queue_mutation(journal, mutation));
    }

    /// Append `write` to the journal and flush it: its journal id. The append runs on the caller's thread, under the
    /// journal's own lock, not on the writer's: the writer can be held for as long as another connection keeps the
    /// catalog locked, and an acknowledgement must not wait on that. A failed append keeps the write in memory (the
    /// journal rewrites the file with the next write), is logged, and is reported to the user as `action` not saved.
    fn journal_write(&self, write: QueuedInboxWrite, action: InboxAction) -> u64 {
        let (id, result) = self.journal.lock().unwrap_or_else(PoisonError::into_inner).append(write);
        if let Err(e) = result {
            tracing::error!(
                "a user's inbox change couldn't be journaled, so it is kept in memory until the next write: {e}"
            );
            self.events.publish(InboxEvent::Toast(Notice::InboxWriteFailed { action }));
        }
        id
    }

    /// Try `pass`'s failed files again (`pg_catalog::Catalog::retry_failures`), one write of the writer's: the thumbnails'
    /// and the borders' rows go, and the import's failed files are marked pending. `then` runs once that is written (the
    /// job is woken to make them). When it fails the inbox is read again, so the entry is shown
    /// as it is.
    pub fn retry(&self, pass: FilePass, then: Box<dyn FnOnce() + Send>) {
        self.queue_write(Mutation::Retry(pass, then));
    }

    /// A thumbnail the window asked for couldn't be made: the thumbnails' ledger records it.
    pub fn thumb_failed(&self, failure: Failure) {
        self.thumb_failures.store(true, Ordering::Relaxed);
        self.queue(|w| w.thumb(failure.file_id, Thumb::Failed(failure)));
    }

    /// A thumbnail the window asked for was made: the file leaves the thumbnails' ledger, if it is there. Nothing is sent
    /// while the ledger is empty.
    pub fn thumb_made(&self, file_id: FileId) {
        if self.thumb_failures.load(Ordering::Relaxed) {
            self.queue(|w| w.thumb(file_id, Thumb::Made));
        }
    }

    /// The window shows the inbox now, or no longer: the ledgers' counts are read only while it does (the latest call
    /// wins). A change reads the inbox again.
    pub fn set_viewing(&self, viewing: bool) {
        self.queue(|w| w.viewing = Some(viewing));
    }

    /// Look for what another process changed now, not at the next `POLL` (the window was activated, a pass wrote its
    /// ledger). Pokes coalesce.
    pub fn check_now(&self) {
        self.queue(|w| w.poke = true);
    }

    /// What the inbox lists now (empty until the writer has read it).
    pub fn listing(&self) -> Arc<InboxListing> {
        self.listing.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// What the inbox tells, from now on; the first call gets it from when the inbox started, so the notices of the app's
    /// opening are toasted.
    pub fn subscribe(&self) -> Subscription<InboxEvent> {
        self.first.lock().unwrap_or_else(PoisonError::into_inner).take().unwrap_or_else(|| self.events.subscribe())
    }

    /// Write what is queued (trying a busy catalog for at most [`SHUTDOWN_DRAIN`]) and stop the writer; later posts are
    /// only logged. Called at shutdown, before the catalog's connections close. Idempotent.
    pub(crate) fn close(&self) {
        // Given before the stop, so the writer that sees the stop sees the deadline counted from this call.
        let by = self.shared.close_by();
        tracing::debug!(left = ?by.saturating_duration_since(Instant::now()), "the inbox closes");
        self.shared.work().stop = true;
        self.shared.wake.notify_one();
        if let Some(writer) = self.writer.lock().unwrap_or_else(PoisonError::into_inner).take()
            && writer.join().is_err()
        {
            tracing::error!("the inbox's writer panicked");
        }
    }

    /// Whether the writer has nothing left to do: nothing queued, and what it took is written and the inbox read after
    /// it. What the screenshot's settle check waits for (the inbox's marks and its listing are what it shows).
    pub fn idle(&self) -> bool {
        let work = self.shared.work();
        !work.has_work() && work.done >= work.next
    }

    /// Wait until the writer has applied everything queued before this call, and read the inbox after it if that was
    /// due; false after 20 s.
    #[cfg(test)]
    pub(crate) fn settle(&self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut work = self.shared.work();
        // A poke of its own, so there is a batch to wait for even when nothing is queued.
        let target = work.seq();
        work.poke = true;
        self.shared.wake.notify_one();
        while work.done < target {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let _idle = pg_span::idle();
            work = self.shared.applied.wait_timeout(work, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        true
    }

    /// Log `notice` as the developer reads it (its stored form); a kept one posted again soon after is not logged again.
    fn log(&self, notice: &Notice) {
        if let Lifecycle::State(key, _) = notice.lifecycle() {
            let key = format!("{key:?}");
            let mut logged = self.logged.lock().unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            if logged.get(&key).is_some_and(|at| now.duration_since(*at) < LOG_AGAIN) {
                return;
            }
            // A key not logged within LOG_AGAIN would be logged anyway: it goes, so the map holds the recent keys only.
            logged.retain(|_, at| now.duration_since(*at) < LOG_AGAIN);
            *logged.entry(key).or_insert(now) = now;
        }
        write_log(notice);
    }
}

/// The library's job and writer post into the inbox. Every call only queues (see `Inbox::push` for the lock order).
impl NoticeSink for Inbox {
    fn post(&self, notice: Notice) {
        self.post_notice(notice);
    }

    fn replace(&self, scope: KeyBuf, notices: Vec<Notice>) {
        self.replace_kept(scope, notices);
    }

    fn resolve(&self, trigger: Trigger) {
        self.clear_resolved_by(trigger);
    }

    fn poke(&self) {
        self.check_now();
    }
}

/// A notice's text in the log: its stored JSON form. The fallback (none, as the notice is plain data) is its Debug form
/// with the error, so every log line of a notice has the same shape.
pub(crate) fn log_line(notice: &Notice) -> String {
    serde_json::to_string(notice).unwrap_or_else(|e| format!("{notice:?} ({e})"))
}

/// Log `notice` in its stored form, at its level.
fn write_log(notice: &Notice) {
    log_notice(notice, &log_line(notice));
}

/// Log `text` about `notice`: one event at the notice's level, with the notice's source as its `source` field and `text`
/// (the notice's stored form, or that form with what the caller adds) as its `notice` field.
fn log_notice(notice: &Notice, text: &str) {
    let source = notice.source().key();
    match notice.level() {
        Level::Info => tracing::info!(source, notice = text, "inbox notice"),
        Level::Warning => tracing::warn!(source, notice = text, "inbox notice"),
        Level::Error => tracing::error!(source, notice = text, "inbox notice"),
    }
}

/// What the writer writes and reads through: the catalog, or a test's store that fails on purpose.
trait Store {
    /// Post `notice` `times` times: one upsert counting them all.
    fn post(&self, notice: &Notice, times: u64, at: i64) -> pg_catalog::Result<bool>;
    fn replace(&self, scope: &Key<'_>, notices: &[Notice], at: i64) -> pg_catalog::Result<bool>;
    fn clear(&self, scope: &Key<'_>) -> pg_catalog::Result<bool>;
    fn resolve(&self, trigger: Trigger) -> pg_catalog::Result<bool>;
    fn mark(&self, ids: &[EntryId], now: i64) -> pg_catalog::Result<bool>;
    fn dismiss(&self, ids: &[EntryId], now: i64) -> pg_catalog::Result<bool>;
    fn clear_listed(&self, now: i64) -> pg_catalog::Result<bool>;
    fn retry(&self, pass: FilePass) -> pg_catalog::Result<()>;
    fn thumbs_failed(&self, failures: &[Failure], now: i64) -> pg_catalog::Result<bool>;
    fn thumbs_made(&self, files: &[FileId]) -> pg_catalog::Result<bool>;
    fn marks(&self) -> pg_catalog::Result<Vec<Mark>>;
    fn entries(&self, viewing: bool) -> pg_catalog::Result<Vec<Entry>>;
    fn thumb_failures(&self) -> pg_catalog::Result<bool>;
    fn version(&self) -> pg_catalog::Result<i64>;
    fn prune(&self, now: i64) -> pg_catalog::Result<u64>;

    /// Whether `e` is worth trying again: another connection held the lock past the busy timeout.
    fn is_busy(&self, e: &pg_catalog::Error) -> bool {
        e.is_busy()
    }
}

/// The inbox's data version, read now. `None` when it can't be read, so the next poll reads the inbox again; the failed
/// read is counted (`inbox_version_unreadable`).
fn version_of(store: &impl Store) -> Option<i64> {
    match store.version() {
        Ok(version) => Some(version),
        Err(e) => {
            pg_platform::diag::failure("inbox_version_unreadable", &format!("{e:#}"));
            None
        }
    }
}

impl Store for Catalog {
    fn post(&self, notice: &Notice, times: u64, at: i64) -> pg_catalog::Result<bool> {
        self.post_notice_times(notice, times, at)
    }

    fn replace(&self, scope: &Key<'_>, notices: &[Notice], at: i64) -> pg_catalog::Result<bool> {
        self.replace_notices(scope, notices, at)
    }

    fn clear(&self, scope: &Key<'_>) -> pg_catalog::Result<bool> {
        self.clear_notices(scope)
    }

    fn resolve(&self, trigger: Trigger) -> pg_catalog::Result<bool> {
        self.resolve_notices(trigger)
    }

    fn mark(&self, ids: &[EntryId], now: i64) -> pg_catalog::Result<bool> {
        self.mark_read(ids, now)
    }

    fn dismiss(&self, ids: &[EntryId], now: i64) -> pg_catalog::Result<bool> {
        self.dismiss_all(ids, now)
    }

    fn clear_listed(&self, now: i64) -> pg_catalog::Result<bool> {
        self.dismiss_all_listed(now)
    }

    fn retry(&self, pass: FilePass) -> pg_catalog::Result<()> {
        self.retry_failures(pass)
    }

    fn thumbs_failed(&self, failures: &[Failure], now: i64) -> pg_catalog::Result<bool> {
        self.record_failures(FilePass::Thumbs, failures, now)
    }

    fn thumbs_made(&self, files: &[FileId]) -> pg_catalog::Result<bool> {
        self.clear_failures(FilePass::Thumbs, files)
    }

    fn marks(&self) -> pg_catalog::Result<Vec<Mark>> {
        self.inbox_marks()
    }

    fn entries(&self, viewing: bool) -> pg_catalog::Result<Vec<Entry>> {
        self.inbox_entries(LISTED, viewing)
    }

    fn thumb_failures(&self) -> pg_catalog::Result<bool> {
        self.any_failures(FilePass::Thumbs)
    }

    fn version(&self) -> pg_catalog::Result<i64> {
        self.data_version()
    }

    fn prune(&self, now: i64) -> pg_catalog::Result<u64> {
        self.prune_inbox(now)
    }
}

/// One write of the writer's: an op, or a run of thumbnail reports of one kind written together. The naming is by
/// grain: the inbox's methods and `Thumb` name one report (`thumb_failed`, `Thumb::Made`); a `Step` and the store's
/// methods name a run of them (`ThumbsFailed`, `thumbs_made`), since they take a batch.
enum Step {
    Event {
        notice: Notice,
        at: i64,
    },
    State(StateOp),
    /// A user's write, with its journal id.
    Mutation(u64, Mutation),
    ThumbsFailed(Vec<Failure>),
    ThumbsMade(Vec<FileId>),
}

impl Step {
    /// How many notices are lost when it can't be written. A mark, a dismissal, a Retry, a clear and a resolve are not
    /// notices: a clear or a resolve that fails leaves the notices it would have removed in place, so none is lost.
    fn notices(&self) -> u64 {
        match self {
            Step::Event { .. } => 1,
            Step::State(StateOp::Clear { .. } | StateOp::Resolve(_)) => 0,
            Step::State(StateOp::Post { repeats, .. }) => *repeats,
            Step::State(StateOp::Replace { notices, .. }) => count_u64(notices.len()).max(1),
            Step::ThumbsFailed(failures) => count_u64(failures.len()),
            Step::Mutation(..) | Step::ThumbsMade(_) => 0,
        }
    }

    /// The inbox action of a user's write (`None` for anything else).
    fn inbox_action(&self) -> Option<InboxAction> {
        match self {
            Step::Mutation(_, m) => Some(m.action()),
            _ => None,
        }
    }
}

/// The ops as the writer writes them, in their order: each thumbnail report joins the run of its kind just before it.
fn steps(ops: Vec<Op>) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::with_capacity(ops.len());
    for op in ops {
        match op {
            Op::Event { notice, at } => out.push(Step::Event { notice, at }),
            Op::State(op) => out.push(Step::State(op)),
            Op::Mutation(journal, m) => out.push(Step::Mutation(journal, m)),
            Op::Thumb(_, Thumb::Failed(failure)) => match out.last_mut() {
                Some(Step::ThumbsFailed(run)) => run.push(failure),
                _ => out.push(Step::ThumbsFailed(vec![failure])),
            },
            Op::Thumb(file, Thumb::Made) => match out.last_mut() {
                Some(Step::ThumbsMade(run)) => run.push(file),
                _ => out.push(Step::ThumbsMade(vec![file])),
            },
        }
    }
    out
}

/// Write `step`. It is one write each, so a try again after a busy catalog writes it once. Whether the inbox changed.
fn apply(store: &impl Store, step: &mut Step, now: i64) -> pg_catalog::Result<bool> {
    match step {
        Step::Event { notice, at } => store.post(notice, 1, *at),
        // One upsert for the folded posts: the count rises by all of them.
        Step::State(StateOp::Post { notice, repeats, at, .. }) => store.post(notice, *repeats, *at),
        Step::State(StateOp::Replace { scope, notices, at }) => store.replace(&scope.key(), notices, *at),
        Step::State(StateOp::Clear { scope }) => store.clear(&scope.key()),
        Step::State(StateOp::Resolve(trigger)) => store.resolve(*trigger),
        Step::Mutation(_, Mutation::MarkRead(ids)) => store.mark(ids, now),
        Step::Mutation(_, Mutation::Dismiss(ids, _)) => store.dismiss(ids, now),
        Step::Mutation(_, Mutation::ClearAll) => store.clear_listed(now),
        Step::Mutation(_, Mutation::Retry(pass, _)) => store.retry(*pass).map(|()| true),
        Step::ThumbsFailed(failures) => store.thumbs_failed(failures, now),
        Step::ThumbsMade(files) => store.thumbs_made(files),
    }
}

/// What follows a step once it is written: a Retry's `then`.
fn finish(step: Step) {
    if let Step::Mutation(_, Mutation::Retry(_, then)) = step {
        then();
    }
}

/// Why a step wasn't written.
enum Unwritten {
    /// It failed, not busy: it is not tried again.
    Failed(pg_catalog::Error),
    /// The catalog stayed busy until the shutdown's deadline.
    Abandoned,
}

/// What a batch's writes came to.
#[derive(Default)]
struct Drained {
    /// A write changed the inbox.
    changed: bool,
    /// A write went through.
    committed: bool,
    /// A write failed: the inbox is read again (it undoes the window's optimistic change).
    force: bool,
}

/// The writer's thread: what it publishes to, and what it remembers between reads.
struct Writer {
    shared: Arc<Shared>,
    /// The user's writes: each is removed from it once applied or refused.
    journal: Arc<Mutex<Journal>>,
    events: Arc<Bus<InboxEvent>>,
    listing: Arc<Mutex<Arc<InboxListing>>>,
    thumb_failures: Arc<AtomicBool>,
    /// What the last read found, by entry (`EntryId::entry`).
    seen: BTreeMap<EntryId, Mark>,
    /// When each entry was last toasted, within [`LOG_AGAIN`]: a state's new revision toasts at most once in it.
    toasted: BTreeMap<EntryId, Instant>,
    /// The kinds whose stored rows couldn't be read, already logged: once per kind per process.
    undecodable: BTreeSet<String>,
    /// Whether the inbox is viewed: the ledgers' counts are read only then.
    viewing: bool,
    /// Notices not kept since the last [`Notice::NoticesLost`].
    lost: u64,
    /// The catalog's `data_version` at the last read: it moves when another connection commits.
    version: Option<i64>,
}

impl Writer {
    fn new(
        shared: Arc<Shared>,
        journal: Arc<Mutex<Journal>>,
        events: Arc<Bus<InboxEvent>>,
        listing: Arc<Mutex<Arc<InboxListing>>>,
        thumb_failures: Arc<AtomicBool>,
    ) -> Writer {
        Writer {
            shared,
            journal,
            events,
            listing,
            thumb_failures,
            seen: BTreeMap::new(),
            toasted: BTreeMap::new(),
            undecodable: BTreeSet::new(),
            viewing: false,
            lost: 0,
            version: None,
        }
    }

    fn run(mut self, catalog_path: &Path) {
        let catalog = match Catalog::open_for(catalog_path, pg_platform::native::PATH_RULES, Role::Inbox, "app.inbox") {
            Ok(catalog) => catalog,
            Err(e) => {
                tracing::error!("the inbox can't open the catalog, so nothing is kept: {e:#}");
                // Nothing will take the work: later posts are only logged.
                self.shared.work().stop = true;
                return;
            }
        };
        if let Err(e) = catalog.set_busy_timeout(BUSY_TIMEOUT) {
            tracing::warn!("the inbox's busy timeout couldn't be set: {e:#}");
        }
        let _give_up = pg_catalog::give_up_writes_at(self.shared.close_by.clone());
        self.serve(&catalog);
    }

    /// Read the inbox (what it held when the app started is not news: listed, not toasted), then write what is queued
    /// until the inbox closes.
    fn serve(&mut self, store: &impl Store) {
        if let Err(e) = store.prune(unix_now()) {
            tracing::warn!("the inbox couldn't be pruned: {e:#}");
        }
        // Before the first read: the listing shows what the last run's queued writes leave.
        self.replay(store);
        // A read that failed leaves no version behind, so the next poll reads the inbox again.
        self.version = if self.refresh(store, false, 0) { version_of(store) } else { None };
        loop {
            let batch = self.next_batch();
            if !self.handle(store, batch) {
                return;
            }
        }
    }

    /// The next batch: once there is work, or the close, or after [`POLL`] (to look at `data_version`).
    fn next_batch(&self) -> Batch {
        let until = Instant::now() + POLL;
        let mut work = self.shared.work();
        while !work.has_work() && !work.stop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            // The writer waits for its next batch: idle, not stalled, until the work comes.
            let _idle = pg_span::idle_for("inbox_wait");
            work = self.shared.wake.wait_timeout(work, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        work.take()
    }

    /// Write `batch`, say what was lost, and read the inbox again when it may have changed. False once it was the last
    /// (the inbox closed).
    ///
    /// Each batch with something in it is a span (`inbox.batch`, debug, owning its transactions' tallies): its ops, the
    /// notices it had no room for, and whether it was the close. The poll's empty batches are not recorded.
    fn handle(&mut self, store: &impl Store, batch: Batch) -> bool {
        let span = if batch.ops.is_empty() && batch.overflow == 0 && !batch.stop {
            tracing::Span::none()
        } else {
            pg_span::pg_span!(
                tracing::Level::DEBUG,
                "inbox.batch",
                ops = u64::try_from(batch.ops.len()).unwrap_or(u64::MAX),
                overflow = batch.overflow,
                stop = batch.stop,
                tally_scope = true
            )
        };
        let _batch = span.enter();
        let mut deadline = batch.stop.then(|| self.shared.close_by());
        self.lost = self.lost.saturating_add(batch.overflow);
        let drained = self.drain(store, batch.ops, &mut deadline);
        let reported = self.report_lost(store, drained.committed);
        if batch.stop {
            self.done(batch.last);
            return false;
        }
        let viewed = batch.viewing.is_some_and(|v| v != self.viewing);
        if let Some(viewing) = batch.viewing {
            self.viewing = viewing;
        }
        // Read outside a transaction: it moves only when another connection has committed.
        let version = version_of(store);
        if drained.changed || drained.force || reported || viewed || version != self.version {
            // Recorded once the read has gone through: a failed read leaves none, and the next poll reads again.
            self.version = if self.refresh(store, true, batch.last) { version } else { None };
        }
        self.done(batch.last);
        true
    }

    /// Write the ops in their order.
    fn drain(&mut self, store: &impl Store, ops: Vec<Op>, deadline: &mut Option<Instant>) -> Drained {
        let mut out = Drained::default();
        let mut steps = steps(ops).into_iter();
        while let Some(mut step) = steps.next() {
            match self.write(store, &mut step, deadline) {
                Ok(changed) => {
                    out.committed = true;
                    out.changed |= changed;
                    finish(step);
                }
                Err(Unwritten::Failed(e)) => {
                    let action = step.inbox_action();
                    // A failed dismissal or Retry reads the inbox again, which undoes the window's optimistic change. A
                    // failed mark doesn't: it is not sent again until a new event brings its entry back.
                    out.force |= action != Some(InboxAction::Mark);
                    let notices = step.notices();
                    if notices > 0 {
                        self.lost = self.lost.saturating_add(notices);
                        tracing::warn!("the inbox couldn't keep {notices} notices: {e:#}");
                    } else {
                        tracing::warn!("the inbox couldn't be changed: {e:#}");
                    }
                    // The user is told what didn't save: the entry is still there.
                    if let Some(action) = action {
                        self.events.publish(InboxEvent::Toast(Notice::InboxWriteFailed { action }));
                    }
                }
                Err(Unwritten::Abandoned) => {
                    let rest: Vec<Step> = std::iter::once(step).chain(steps.by_ref()).collect();
                    let notices: u64 = rest.iter().map(Step::notices).sum();
                    let changes = rest.iter().filter(|s| matches!(s, Step::Mutation(..))).count();
                    tracing::warn!(
                        "the inbox closed with the catalog still busy: {notices} notices and {changes} of the \
                         user's changes weren't written (a change already journaled is written at the next start)"
                    );
                    break;
                }
            }
        }
        out
    }

    /// Write `step`, trying again while the catalog is busy (until the shutdown's deadline, once the inbox closes). A
    /// user's write is already journaled (its id is in the step), and is taken out of the journal once it is written
    /// or refused (`apply_journaled`).
    fn write(
        &self,
        store: &impl Store,
        step: &mut Step,
        deadline: &mut Option<Instant>,
    ) -> std::result::Result<bool, Unwritten> {
        let journal = match &*step {
            Step::Mutation(id, _) => Some(*id),
            _ => None,
        };
        match journal {
            Some(id) => self.apply_journaled(store, step, id, deadline),
            None => self.busy_retry(store, deadline, || apply(store, &mut *step, unix_now())),
        }
    }

    /// Write the user's write `step`, journaled as `id`, and take it out of the journal once it is written or refused. A
    /// write the run ends before stays journaled: the next start writes it (`replay`).
    fn apply_journaled(
        &self,
        store: &impl Store,
        step: &mut Step,
        id: u64,
        deadline: &mut Option<Instant>,
    ) -> std::result::Result<bool, Unwritten> {
        let written = self.busy_retry(store, deadline, || apply(store, &mut *step, unix_now()));
        if !matches!(written, Err(Unwritten::Abandoned)) {
            self.journal_applied(id);
        }
        written
    }

    /// Take the write `id` out of the journal: it is applied, or refused. A failure is logged: the write is then
    /// replayed at the next start, which is harmless for a mark or a dismissal.
    fn journal_applied(&self, id: u64) {
        let result = self.journal.lock().unwrap_or_else(PoisonError::into_inner).applied(id);
        if let Err(e) = result {
            tracing::warn!("a journaled inbox change couldn't leave the journal: {e}");
        }
    }

    /// Run `op` until it is not busy, trying again after a pause; `Abandoned` once the shutdown's deadline has passed.
    fn busy_retry<T>(
        &self,
        store: &impl Store,
        deadline: &mut Option<Instant>,
        mut op: impl FnMut() -> pg_catalog::Result<T>,
    ) -> std::result::Result<T, Unwritten> {
        let mut tries = 0u32;
        let began = Instant::now();
        loop {
            match op() {
                Ok(value) => {
                    // A write the catalog kept busy is said once it goes through (`inbox.busy_wait`): its tries and wait.
                    if tries > 0 {
                        tracing::debug!(
                            tries,
                            waited_ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX),
                            "inbox.busy_wait: a write waited for the busy catalog"
                        );
                    }
                    return Ok(value);
                }
                Err(e) if store.is_busy(&e) => {
                    tries = tries.saturating_add(1);
                    if tries == BUSY_WARN {
                        tracing::warn!("the catalog stays busy: the inbox waits for it ({e:#})");
                    }
                    if !self.pause(deadline) {
                        return Err(Unwritten::Abandoned);
                    }
                }
                Err(e) => return Err(Unwritten::Failed(e)),
            }
        }
    }

    /// Write the journaled writes the last run left, oldest first, before the first read. A replayed Retry sets
    /// `Shared::retry_replayed`, which the library's start takes to wake the job (the wake is not journaled).
    fn replay(&self, store: &impl Store) {
        let pending = self.journal.lock().unwrap_or_else(PoisonError::into_inner).pending();
        for (id, write) in pending {
            let retry = matches!(write, QueuedInboxWrite::Retry(_));
            let mut step = Step::Mutation(id, Mutation::replayed(write));
            match self.apply_journaled(store, &mut step, id, &mut None) {
                Ok(_) => {
                    if retry {
                        self.shared.retry_replayed.replayed();
                    }
                }
                Err(Unwritten::Failed(e)) => {
                    tracing::warn!("a journaled inbox change couldn't be written: {e:#}");
                }
                Err(Unwritten::Abandoned) => return,
            }
        }
    }

    /// Wait a little before a busy write is tried again: false once the shutdown's deadline has passed. The close sets
    /// the deadline and wakes the wait.
    fn pause(&self, deadline: &mut Option<Instant>) -> bool {
        let work = self.shared.work();
        if work.stop && deadline.is_none() {
            *deadline = Some(self.shared.close_by());
        }
        let wait = match *deadline {
            Some(at) => match at.checked_duration_since(Instant::now()) {
                Some(left) if !left.is_zero() => left.min(RETRY_PAUSE),
                _ => return false,
            },
            None => RETRY_PAUSE,
        };
        // Parked, not idle: the write waits for another connection to let the catalog go (`busy`).
        let _parked = pg_span::parked_for("busy");
        drop(self.shared.wake.wait_timeout(work, wait).unwrap_or_else(PoisonError::into_inner));
        true
    }

    /// After a write that went through, say how many notices weren't kept since the last time; whether it was said.
    fn report_lost(&mut self, store: &impl Store, committed: bool) -> bool {
        if self.lost == 0 || !committed {
            return false;
        }
        let notice = Notice::NoticesLost { count: self.lost };
        write_log(&notice);
        match store.post(&notice, 1, unix_now()) {
            Ok(_) => {
                self.lost = 0;
                true
            }
            Err(e) => {
                tracing::warn!("the inbox couldn't say what it lost: {e:#}");
                false
            }
        }
    }

    fn done(&self, last: u64) {
        self.shared.work().done = last;
        self.shared.applied.notify_all();
    }

    /// Read the inbox and publish what it lists, reflecting the writes up to `through` (`InboxListing::through`); with
    /// `toast`, each entry that is news is toasted (the toast rule, in the module's header). False when the read failed:
    /// nothing is published then.
    fn refresh(&mut self, store: &impl Store, toast: bool, through: u64) -> bool {
        // Each read of the inbox is a span (`inbox.refresh`, debug); the entries it read are said inside it.
        let span = pg_span::pg_span!(tracing::Level::DEBUG, "inbox.refresh", toast);
        let _refresh = span.enter();
        let read = store.marks().and_then(|marks| Ok((marks, store.entries(self.viewing)?)));
        if let Ok((_, entries)) = &read {
            tracing::debug!(entries = entries.len(), "inbox.refresh: the inbox was read");
        }
        let (marks, entries) = match read {
            Ok(read) => read,
            Err(e) => {
                tracing::warn!("the inbox couldn't be read: {e:#}");
                return false;
            }
        };
        for entry in &entries {
            if let (Some(error), Notice::Unknown { code }) = (&entry.decode_error, &entry.notice)
                && self.undecodable.insert(code.clone())
            {
                tracing::warn!("a stored {code} notice couldn't be read: {error}");
            }
        }
        let now = Instant::now();
        self.toasted.retain(|_, at| now.duration_since(*at) < LOG_AGAIN);
        let mut news = BTreeSet::new();
        for mark in marks.iter().filter(|m| !m.read) {
            let entry = mark.id.entry();
            let is_news = match self.seen.get(&entry) {
                // New, or unread again.
                None => true,
                Some(before) if before.read => true,
                // A state's new revision while it is unread, once per LOG_AGAIN.
                Some(before) => revised(before.id, mark.id) && !self.toasted.contains_key(&entry),
            };
            if is_news {
                news.extend([entry]);
            }
        }
        // The bell counts what the window can list and mark (the first `LISTED`, as the entries are); the rest are unlisted.
        let unread = count_u64(marks.iter().take(LISTED).filter(|m| !m.read).count());
        self.seen = marks.into_iter().map(|m| (m.id.entry(), m)).collect();
        match store.thumb_failures() {
            Ok(any) => self.thumb_failures.store(any, Ordering::Relaxed),
            Err(e) => tracing::warn!("the thumbnails' ledger couldn't be read: {e:#}"),
        }
        let listing = Arc::new(InboxListing { entries, unread, through });
        *self.listing.lock().unwrap_or_else(PoisonError::into_inner) = listing.clone();
        if toast {
            // The listing is newest first, and the window shows the last toast of a batch: the toasts go oldest first, so the
            // newest of a batch is the one shown.
            for entry in listing.entries.iter().rev().filter(|e| news.contains(&e.id.entry())) {
                *self.toasted.entry(entry.id.entry()).or_insert(now) = now;
                // A ledger's entry is never posted: it is logged when it is news.
                if let EntryId::Ledger { .. } = entry.id {
                    let text = log_line(&entry.notice);
                    let text = match entry.counts {
                        Some(counts) => format!("{text} ({} files)", counts.total),
                        None => text,
                    };
                    log_notice(&entry.notice, &text);
                }
                self.events.publish(InboxEvent::Toast(entry.notice.clone()));
            }
        }
        self.events.publish(InboxEvent::Changed(listing));
        true
    }
}

/// Whether a row's revision rose from `before` to `now` (a state that says something new).
fn revised(before: EntryId, now: EntryId) -> bool {
    matches!((before, now), (EntryId::Row { rev: was, .. }, EntryId::Row { rev: is, .. }) if is > was)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_catalog::fixture::{self, File};
    use pg_model::ids::FolderId;
    use pg_model::notice::{EditOp, LedgerKind, Part};
    use pg_model::turns::Turns;

    /// A prepared catalog in a test folder, and its path.
    fn catalog_in(name: &str) -> (PathBuf, PathBuf) {
        let (dir, layout) = crate::test_support::catalog_home(name);
        (layout.catalog_path(), dir)
    }

    fn open(path: &Path) -> Catalog {
        Catalog::open(path, pg_platform::native::PATH_RULES, Role::Inbox).unwrap()
    }

    fn inbox(name: &str) -> (Arc<Inbox>, PathBuf, PathBuf) {
        let (path, dir) = catalog_in(name);
        (Inbox::start(path.clone(), dir.join(JOURNAL_FILE)).unwrap(), path, dir)
    }

    /// The next listing the inbox publishes, and the toasts before it.
    fn next(sub: &Subscription<InboxEvent>) -> (Vec<Notice>, Arc<InboxListing>) {
        let mut toasts = Vec::new();
        loop {
            match sub.recv().expect("the inbox is open") {
                InboxEvent::Toast(notice) => toasts.push(notice),
                InboxEvent::Changed(listing) => return (toasts, listing),
            }
        }
    }

    fn failed(error: &str) -> Notice {
        Notice::EditFailed { op: EditOp::Rotate, error: error.into() }
    }

    fn event(i: u64) -> Notice {
        Notice::RescanFailed { error: format!("event {i}") }
    }

    fn total(entry: &Entry) -> Option<u64> {
        entry.counts.map(|c| c.total)
    }

    fn notices(listing: &InboxListing) -> Vec<Notice> {
        listing.entries.iter().map(|e| e.notice.clone()).collect()
    }

    /// A file the catalog at `path` holds, in a folder of the test's own, and its failure as the fixture made it.
    fn a_file(path: &Path, dir: &Path) -> Failure {
        let c = open(path);
        let folder = dir.to_str().unwrap();
        fixture::state::add_scan(&c, 1, folder).unwrap();
        fixture::state::add_folder(&c, 1, folder).unwrap();
        fixture::insert(&c, &[File::new(FileId::new(1), FolderId::new(1), "a.jpg", 10, 0)]).unwrap();
        Failure { file_id: FileId::new(1), mtime: 0, size: 10, turns: Turns::NONE, error: "x".into(), retry: false }
    }

    /// A writer on its own `Work`, as the inbox's thread has it, and a subscription to what it publishes. Its journal is
    /// one no write of these tests appends to (the writes are handed to it as ops, with the journal id 0, which the
    /// journal doesn't hold), so its path is never written.
    fn writer() -> (Writer, Subscription<InboxEvent>) {
        let events: Arc<Bus<InboxEvent>> = Arc::new(Bus::new(1024));
        let sub = events.subscribe();
        let journal = Journal::open(PathBuf::from("inbox-journal-unused.jsonl")).unwrap();
        let writer = Writer::new(
            Arc::new(Shared::default()),
            Arc::new(Mutex::new(journal)),
            events,
            Arc::new(Mutex::new(Arc::new(InboxListing::default()))),
            Arc::new(AtomicBool::new(true)),
        );
        (writer, sub)
    }

    fn toasts(sub: &Subscription<InboxEvent>) -> Vec<Notice> {
        sub.take()
            .items
            .into_iter()
            .filter_map(|e| match e {
                InboxEvent::Toast(n) => Some(n),
                InboxEvent::Changed(_) => None,
            })
            .collect()
    }

    fn batch(ops: Vec<Op>) -> Batch {
        Batch { ops, overflow: 0, viewing: None, stop: false, last: 0 }
    }

    fn post_op(notice: Notice) -> StateOp {
        let Lifecycle::State(key, _) = notice.lifecycle() else { panic!("a state") };
        StateOp::Post { key: key.to_buf(), notice, repeats: 1, at: unix_now() }
    }

    /// A fault a test's store raises.
    #[derive(Debug, PartialEq, Eq, thiserror::Error)]
    enum Injected {
        #[error("busy (injected)")]
        Busy,
        #[error("locked (injected)")]
        Locked,
    }

    /// The catalog, with faults raised by its writes, in order, and its writes counted.
    struct Faulty {
        catalog: Catalog,
        faults: Mutex<VecDeque<Injected>>,
        writes: Mutex<usize>,
    }

    impl Faulty {
        fn new(catalog: Catalog, faults: impl IntoIterator<Item = Injected>) -> Faulty {
            Faulty { catalog, faults: Mutex::new(faults.into_iter().collect()), writes: Mutex::new(0) }
        }

        fn write<T>(&self, f: impl FnOnce(&Catalog) -> pg_catalog::Result<T>) -> pg_catalog::Result<T> {
            *self.writes.lock().unwrap_or_else(PoisonError::into_inner) += 1;
            // The lock is taken for the pop alone: a write runs without it held.
            let next = self
                .faults
                .lock()
                .map_err(|_| pg_catalog::Error::Step {
                    what: "the fault queue".into(),
                    source: "an earlier panic left its lock poisoned".into(),
                })?
                .pop_front();
            match next {
                Some(fault) => Err(pg_catalog::Error::Step { what: fault.to_string(), source: Box::new(fault) }),
                None => f(&self.catalog),
            }
        }
    }

    impl Store for Faulty {
        fn post(&self, notice: &Notice, times: u64, at: i64) -> pg_catalog::Result<bool> {
            self.write(|c| c.post_notice_times(notice, times, at))
        }
        fn replace(&self, scope: &Key<'_>, notices: &[Notice], at: i64) -> pg_catalog::Result<bool> {
            self.write(|c| c.replace_notices(scope, notices, at))
        }
        fn clear(&self, scope: &Key<'_>) -> pg_catalog::Result<bool> {
            self.write(|c| c.clear_notices(scope))
        }
        fn resolve(&self, trigger: Trigger) -> pg_catalog::Result<bool> {
            self.write(|c| c.resolve_notices(trigger))
        }
        fn mark(&self, ids: &[EntryId], now: i64) -> pg_catalog::Result<bool> {
            self.write(|c| c.mark_read(ids, now))
        }
        fn dismiss(&self, ids: &[EntryId], now: i64) -> pg_catalog::Result<bool> {
            self.write(|c| c.dismiss_all(ids, now))
        }
        fn clear_listed(&self, now: i64) -> pg_catalog::Result<bool> {
            self.write(|c| c.dismiss_all_listed(now))
        }
        fn retry(&self, pass: FilePass) -> pg_catalog::Result<()> {
            self.write(|c| c.retry_failures(pass))
        }
        fn thumbs_failed(&self, failures: &[Failure], now: i64) -> pg_catalog::Result<bool> {
            self.write(|c| c.record_failures(FilePass::Thumbs, failures, now))
        }
        fn thumbs_made(&self, files: &[FileId]) -> pg_catalog::Result<bool> {
            self.write(|c| c.clear_failures(FilePass::Thumbs, files))
        }
        fn marks(&self) -> pg_catalog::Result<Vec<Mark>> {
            self.catalog.inbox_marks()
        }
        fn entries(&self, viewing: bool) -> pg_catalog::Result<Vec<Entry>> {
            self.catalog.inbox_entries(LISTED, viewing)
        }
        fn thumb_failures(&self) -> pg_catalog::Result<bool> {
            self.catalog.any_failures(FilePass::Thumbs)
        }
        fn version(&self) -> pg_catalog::Result<i64> {
            self.catalog.data_version()
        }
        fn prune(&self, now: i64) -> pg_catalog::Result<u64> {
            self.catalog.prune_inbox(now)
        }
        fn is_busy(&self, e: &pg_catalog::Error) -> bool {
            matches!(e, pg_catalog::Error::Step { source, .. } if source.downcast_ref::<Injected>() == Some(&Injected::Busy))
                || e.is_busy()
        }
    }

    // --- The work log, alone.

    // Every op takes one sequence, and the writer gets them in it across the kinds: a thumbnail's failure reported
    // before a Retry comes before it, whatever kind each is.
    #[test]
    fn the_ops_come_in_one_sequence_across_kinds() {
        let mut work = Work::default();
        let x =
            Failure { file_id: FileId::new(7), mtime: 0, size: 1, turns: Turns::NONE, error: "x".into(), retry: false };
        work.thumb(x.file_id, Thumb::Failed(x));
        assert_eq!(work.mutation(0, Mutation::Retry(FilePass::Thumbs, Box::new(|| {}))), 2);
        assert_eq!(work.event(event(1), 0), 0);
        work.state(post_op(failed("a")));
        let kinds: Vec<&str> = work
            .take()
            .ops
            .iter()
            .map(|op| match op {
                Op::Thumb(..) => "thumb",
                Op::Mutation(..) => "mutation",
                Op::Event { .. } => "event",
                Op::State(_) => "state",
            })
            .collect();
        assert_eq!(kinds, ["thumb", "mutation", "event", "state"]);
    }

    // A post then a clear of every part of its kind: only the clear is left. A clear then a post: both, in order.
    #[test]
    fn a_clear_supersedes_what_it_covers_and_nothing_after_it() {
        let mut work = Work::default();
        work.state(post_op(failed("a")));
        let all = Key::all("edit-failed", None).to_buf();
        work.state(StateOp::Replace { scope: all.clone(), notices: vec![failed("b")], at: 0 });
        work.state(StateOp::Clear { scope: all.clone() });
        // Another kind is not covered.
        work.state(post_op(Notice::PrefsNotSaved { path: "p".into(), error: "p".into() }));
        work.state(post_op(failed("c")));
        let ops = work.take().ops;
        let shape: Vec<String> = ops
            .iter()
            .map(|op| match op {
                Op::State(StateOp::Clear { scope }) => format!("clear {}", scope.code),
                Op::State(StateOp::Post { key, .. }) => format!("post {}", key.code),
                _ => "other".into(),
            })
            .collect();
        assert_eq!(shape, ["clear edit-failed", "post prefs-not-saved", "post edit-failed"]);
        // A clear of one part leaves the others, and a scope with every part covers a narrower one.
        let mut work = Work::default();
        let part = |op: EditOp| KeyBuf { code: "edit-failed", root: None, part: Some(Part::Code(op.key())) };
        work.state(StateOp::Post {
            key: part(EditOp::Rate),
            notice: Notice::EditFailed { op: EditOp::Rate, error: "r".into() },
            repeats: 1,
            at: 0,
        });
        work.state(StateOp::Clear { scope: part(EditOp::Rotate) });
        assert_eq!(work.states.len(), 2);
        work.state(StateOp::Clear { scope: all });
        assert_eq!(work.states.len(), 1);
    }

    // Posts of one key between two takes are one, the latest, with every repeat counted, whatever each said.
    #[test]
    fn posts_of_a_key_are_one_with_their_repeats_summed() {
        let mut work = Work::default();
        for error in ["a", "b", "c"] {
            work.state(post_op(failed(error)));
        }
        let ops = work.take().ops;
        let [Op::State(StateOp::Post { notice, repeats, .. })] = &ops[..] else { panic!("one post") };
        assert_eq!((notice, *repeats), (&failed("c"), 3));
    }

    // A full event queue counts what it has no room for, and a state op, a mutation, a thumbnail report and the stop
    // all still get through.
    #[test]
    fn a_full_event_queue_loses_events_only() {
        let mut work = Work::default();
        for i in 0..count_u64(EVENTS) {
            assert_eq!(work.event(event(i), 0), 0);
        }
        assert_eq!(work.event(event(9999), 0), 1);
        assert_eq!(work.event(event(9999), 0), 2);
        work.state(post_op(failed("a")));
        let seq = work.mutation(0, Mutation::MarkRead(vec![EntryId::Row { id: 1, uid: 1, rev: 0 }]));
        assert_eq!(seq, count_u64(EVENTS) + 2, "after the full queue's events and the state");
        work.thumb(FileId::new(1), Thumb::Made);
        work.stop = true;
        let batch = work.take();
        assert_eq!((batch.ops.len(), batch.overflow, batch.stop), (EVENTS + 3, 2, true));
        assert_eq!(work.take().overflow, 0, "counted once");
    }

    // Whether the inbox is viewed: the latest wins, and it is taken once.
    #[test]
    fn viewing_is_the_latest() {
        let mut work = Work { viewing: Some(true), ..Work::default() };
        work.viewing = Some(false);
        assert!(work.has_work());
        assert_eq!(work.take().viewing, Some(false));
        assert_eq!(work.take().viewing, None);
    }

    // A file's thumbnail reports are its latest only, and the runs of one kind are written together.
    #[test]
    fn a_files_thumbnail_reports_are_its_latest() {
        let mut work = Work::default();
        let fail = |id| Failure {
            file_id: FileId::new(id),
            mtime: 0,
            size: 1,
            turns: Turns::NONE,
            error: "x".into(),
            retry: false,
        };
        work.thumb(FileId::new(1), Thumb::Failed(fail(1)));
        work.thumb(FileId::new(2), Thumb::Failed(fail(2)));
        work.thumb(FileId::new(1), Thumb::Made);
        work.thumb(FileId::new(3), Thumb::Made);
        let steps = steps(work.take().ops);
        let shape: Vec<(char, usize)> = steps
            .iter()
            .map(|s| match s {
                Step::ThumbsFailed(f) => ('f', f.len()),
                Step::ThumbsMade(m) => ('m', m.len()),
                _ => ('?', 0),
            })
            .collect();
        assert_eq!(shape, [('f', 1), ('m', 2)]);
    }

    // --- The writer, through its store.

    // A thumbnail's failure then the user's Retry, in one batch: written in that order, so the Retry relists the file
    // and the ledger is empty after; the other way round, the failure stays.
    #[test]
    fn a_failure_then_a_retry_is_written_in_that_order() {
        let (path, dir) = catalog_in("inbox-sequence");
        let x = a_file(&path, &dir);
        let catalog = open(&path);
        let (mut writer, _sub) = writer();
        let woken = Arc::new(AtomicBool::new(false));
        let mut work = Work::default();
        work.thumb(x.file_id, Thumb::Failed(x.clone()));
        let then = woken.clone();
        let retry = Mutation::Retry(FilePass::Thumbs, Box::new(move || then.store(true, Ordering::Relaxed)));
        assert_eq!(work.mutation(0, retry), 2, "the failure is 1, the retry 2");
        assert!(writer.handle(&catalog, work.take()));
        assert!(catalog.recorded_failures(FilePass::Thumbs).unwrap().is_empty());
        assert!(woken.load(Ordering::Relaxed), "the job is woken once the Retry is written");
        assert_ne!(work.mutation(0, Mutation::Retry(FilePass::Thumbs, Box::new(|| {}))), 0, "queued");
        work.thumb(x.file_id, Thumb::Failed(x));
        assert!(writer.handle(&catalog, work.take()));
        assert_eq!(catalog.recorded_failures(FilePass::Thumbs).unwrap().len(), 1);
        drop(catalog);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A post folds into the waiting post of its key only when nothing clears the key after it: a resolve between two
    // posts of a key ends the first one's state, so the second starts a new count.
    #[test]
    fn a_post_does_not_fold_past_a_resolve_of_its_key() {
        let mut work = Work::default();
        work.state(post_op(failed("a")));
        work.state(StateOp::Resolve(Trigger::Op(pg_model::notice::Op::Listing)));
        work.state(post_op(failed("b")));
        let ops = work.take().ops;
        let [
            Op::State(StateOp::Post { notice: first, repeats: 1, .. }),
            Op::State(StateOp::Resolve(_)),
            Op::State(StateOp::Post { notice: second, repeats: 1, .. }),
        ] = &ops[..]
        else {
            panic!("the post, the resolve and the post, each counted once");
        };
        assert_eq!((first, second), (&failed("a"), &failed("b")));
    }

    // Posts after a resolve fold into the post that starts the new count: the later posts of a key count together.
    #[test]
    fn posts_after_a_resolve_of_their_key_fold_into_one_write() {
        let mut work = Work::default();
        work.state(post_op(failed("a")));
        work.state(StateOp::Resolve(Trigger::Op(pg_model::notice::Op::Listing)));
        work.state(post_op(failed("b")));
        work.state(post_op(failed("b")));
        work.state(post_op(failed("b")));
        let ops = work.take().ops;
        let [
            Op::State(StateOp::Post { repeats: 1, .. }),
            Op::State(StateOp::Resolve(_)),
            Op::State(StateOp::Post { notice: second, repeats: 3, .. }),
        ] = &ops[..]
        else {
            panic!("the first post, the resolve, and the later posts folded into one count of three");
        };
        assert_eq!(second, &failed("b"));
    }

    // A mark between two posts of a key does not stop the fold: the count and the latest data come out the same.
    #[test]
    fn a_mark_between_two_posts_does_not_stop_the_fold() {
        let mut work = Work::default();
        work.state(post_op(failed("a")));
        assert_ne!(work.mutation(0, Mutation::MarkRead(Vec::new())), 0, "queued");
        work.state(post_op(failed("b")));
        let ops = work.take().ops;
        let [Op::Mutation(..), Op::State(StateOp::Post { notice, repeats: 2, .. })] = &ops[..] else {
            panic!("the mark, then one post counting both");
        };
        assert_eq!(notice, &failed("b"));
    }

    // Resolves of one trigger wait as one: a notice posted between them is cleared by the later one all the same.
    #[test]
    fn a_waiting_resolve_of_the_same_trigger_is_one() {
        let mut work = Work::default();
        let round = Trigger::Op(pg_model::notice::Op::Round);
        work.state(StateOp::Resolve(round));
        work.state(post_op(failed("a")));
        work.state(StateOp::Resolve(round));
        assert_eq!(work.states.len(), 2);
    }

    // Folded posts are one row counted as many times as they were posted, holding the latest.
    #[test]
    fn folded_posts_count_every_repeat() {
        let (path, dir) = catalog_in("inbox-repeats");
        let catalog = open(&path);
        let (mut writer, _sub) = writer();
        let mut work = Work::default();
        for error in ["a", "b", "c"] {
            work.state(post_op(failed(error)));
        }
        assert!(writer.handle(&catalog, work.take()));
        let entries = catalog.inbox_entries(10, false).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!((entries[0].notice.clone(), total(&entries[0])), (failed("c"), Some(3)));
        drop(catalog);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // SQLITE_LOCKED (and any failure but busy) is not tried again: a lost notice is counted, and said once after the
    // next write that goes through; a batch whose writes all fail says nothing.
    #[test]
    fn locked_is_not_tried_again_and_lost_notices_are_said_after_the_next_commit() {
        let (path, dir) = catalog_in("inbox-locked");
        let store = Faulty::new(open(&path), [Injected::Locked, Injected::Locked]);
        let (mut writer, _sub) = writer();
        let lost = Batch { overflow: 3, ..batch(vec![Op::Event { notice: event(1), at: 1 }]) };
        assert!(writer.handle(&store, lost));
        assert_eq!(*store.writes.lock().unwrap(), 1, "not tried again");
        assert_eq!(writer.lost, 4, "the overflow and the failed event");
        assert!(writer.handle(&store, batch(vec![Op::Event { notice: event(2), at: 2 }])));
        assert_eq!(writer.lost, 5);
        assert!(store.catalog.inbox_entries(10, false).unwrap().is_empty(), "nothing went through: nothing said");
        assert!(writer.handle(&store, batch(vec![Op::Event { notice: event(3), at: 3 }])));
        assert_eq!(writer.lost, 0);
        let kept = notices(&writer.listing.lock().unwrap());
        assert_eq!(kept.iter().filter(|n| matches!(n, Notice::NoticesLost { count: 5 })).count(), 1, "{kept:?}");
        assert!(kept.contains(&event(3)));
        drop(store);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A busy write is tried again, in order, until it goes through.
    #[test]
    fn busy_is_tried_again_in_order() {
        let (path, dir) = catalog_in("inbox-busy-seam");
        let store = Faulty::new(open(&path), [Injected::Busy, Injected::Busy]);
        let (mut writer, _sub) = writer();
        let ops = vec![Op::Event { notice: event(1), at: 1 }, Op::Event { notice: event(2), at: 1 }];
        assert!(writer.handle(&store, batch(ops)));
        assert_eq!(*store.writes.lock().unwrap(), 4);
        assert_eq!(writer.lost, 0);
        assert_eq!(notices(&writer.listing.lock().unwrap()), [event(2), event(1)]);
        drop(store);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A dismissal that fails is logged, not counted as lost, and the inbox is read again (the window's optimistic
    // change is undone: the entry is listed again).
    #[test]
    fn a_failed_mutation_reads_the_inbox_again_and_is_not_lost() {
        let (path, dir) = catalog_in("inbox-mutation");
        let store = Faulty::new(open(&path), []);
        let (mut writer, sub) = writer();
        assert!(writer.handle(&store, batch(vec![Op::State(post_op(failed("a")))])));
        let id = writer.listing.lock().unwrap().entries[0].id;
        assert!(sub.take().items.iter().any(|e| matches!(e, InboxEvent::Changed(_))), "the post was published");
        store.faults.lock().unwrap().push_back(Injected::Locked);
        assert!(writer.handle(&store, batch(vec![Op::Mutation(0, Mutation::Dismiss(vec![id], InboxAction::Dismiss))])));
        assert_eq!(writer.lost, 0);
        let published: Vec<Arc<InboxListing>> = sub
            .take()
            .items
            .into_iter()
            .filter_map(|e| match e {
                InboxEvent::Changed(l) => Some(l),
                InboxEvent::Toast(_) => None,
            })
            .collect();
        assert_eq!(published.len(), 1, "read again");
        assert_eq!(notices(&published[0]), [failed("a")]);
        drop(store);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A failed Retry doesn't wake the job, and the inbox is read again.
    #[test]
    fn a_failed_retry_wakes_nothing() {
        let (path, dir) = catalog_in("inbox-retry-fails");
        let store = Faulty::new(open(&path), [Injected::Locked]);
        let (mut writer, sub) = writer();
        let woken = Arc::new(AtomicBool::new(false));
        let then = woken.clone();
        let retry = Mutation::Retry(FilePass::Thumbs, Box::new(move || then.store(true, Ordering::Relaxed)));
        assert!(writer.handle(&store, batch(vec![Op::Mutation(0, retry)])));
        assert!(!woken.load(Ordering::Relaxed));
        assert!(sub.take().items.iter().any(|e| matches!(e, InboxEvent::Changed(_))));
        drop(store);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A state toasts when it is new; its next revision while unread is news once per LOG_AGAIN (the first toast
    // counts); read and posted again with new data, it toasts again.
    #[test]
    fn a_states_new_revision_toasts_once_per_log_again() {
        let (path, dir) = catalog_in("inbox-rev");
        let catalog = open(&path);
        let (mut writer, sub) = writer();
        assert!(writer.refresh(&catalog, false, 0));
        let post = |w: &mut Writer, error: &str| w.handle(&catalog, batch(vec![Op::State(post_op(failed(error)))]));
        assert!(post(&mut writer, "a"));
        assert_eq!(toasts(&sub), [failed("a")]);
        assert!(post(&mut writer, "b"));
        assert!(toasts(&sub).is_empty(), "throttled: toasted within LOG_AGAIN");
        // As if LOG_AGAIN had passed.
        for at in writer.toasted.values_mut() {
            *at = Instant::now().checked_sub(LOG_AGAIN + Duration::from_secs(1)).unwrap();
        }
        assert!(post(&mut writer, "c"));
        assert_eq!(toasts(&sub), [failed("c")]);
        // The same again: not news.
        assert!(post(&mut writer, "c"));
        assert!(toasts(&sub).is_empty());
        // Read, then new data: unread again, which always toasts.
        let id = writer.listing.lock().unwrap().entries[0].id;
        assert!(writer.handle(&catalog, batch(vec![Op::Mutation(0, Mutation::MarkRead(vec![id]))])));
        assert!(post(&mut writer, "d"));
        assert_eq!(toasts(&sub), [failed("d")]);
        drop(catalog);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A stored row of a kind this build knows that won't read is said once per kind, however often the inbox is read; a
    // kind this build doesn't know is expected, and is not said.
    #[test]
    fn an_unreadable_row_is_said_once_per_kind() {
        let (path, dir) = catalog_in("inbox-undecodable");
        let catalog = open(&path);
        assert!(catalog.post_notice(&Notice::ListingFailed { error: "x".into() }, 0).unwrap());
        assert!(catalog.post_notice(&Notice::ReloadFailed { error: "x".into() }, 0).unwrap());
        assert_eq!(fixture::state::rewrite_notices(&catalog, "listing-failed", "listing-failed", "{}").unwrap(), 1);
        assert_eq!(fixture::state::rewrite_notices(&catalog, "reload-failed", "retired-kind", "{}").unwrap(), 1);
        let (mut writer, _sub) = writer();
        assert!(writer.refresh(&catalog, false, 0));
        assert_eq!(writer.undecodable, BTreeSet::from(["listing-failed".to_string()]));
        assert!(writer.refresh(&catalog, false, 0));
        assert_eq!(writer.undecodable.len(), 1, "a second read says nothing new");
        drop(catalog);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // --- The inbox, with its thread.

    // A post is kept and toasted once; the same again is counted and not toasted; a mark and a clear take it out of
    // the listing. The first subscriber has every listing from the start, the baseline untoasted.
    #[test]
    fn a_post_is_listed_and_toasted_once() {
        let (inbox, _, dir) = inbox("inbox-post");
        let sub = inbox.subscribe();
        let (toasts, listing) = next(&sub);
        assert!(toasts.is_empty() && listing.entries.is_empty());
        inbox.post_notice(failed("a"));
        let (toasts, listing) = next(&sub);
        assert_eq!(toasts, [failed("a")]);
        assert_eq!((listing.entries.len(), listing.unread), (1, 1));
        inbox.post_notice(failed("a"));
        let (toasts, listing) = next(&sub);
        assert!(toasts.is_empty());
        // A same-bytes refailure is not news and does not count again (E-060): the count stays at the first failure's.
        assert_eq!(total(&listing.entries[0]), Some(1));
        inbox.mark_read(vec![listing.entries[0].id]);
        assert_eq!(next(&sub).1.unread, 0);
        inbox.clear(Key::all("edit-failed", None).to_buf());
        assert!(next(&sub).1.entries.is_empty());
        // A transient notice is only toasted.
        inbox.post_notice(Notice::FileNoLongerInLibrary);
        assert!(matches!(sub.recv(), Some(InboxEvent::Toast(Notice::FileNoLongerInLibrary))));
        inbox.close();
        inbox.close();
        // After the close a post is only logged.
        inbox.post_notice(failed("b"));
        assert_eq!(inbox.listing().entries.len(), 0);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // What another connection writes is found by a poke, and toasted.
    #[test]
    fn another_connections_post_is_found_by_a_poke() {
        let (inbox, path, dir) = inbox("inbox-poke");
        let sub = inbox.subscribe();
        assert!(next(&sub).0.is_empty(), "nothing is news before the first post");
        let other = open(&path);
        assert!(other.post_notice(&failed("elsewhere"), unix_now()).unwrap());
        inbox.check_now();
        let (toasts, listing) = next(&sub);
        assert_eq!(toasts, [failed("elsewhere")]);
        assert_eq!(listing.unread, 1);
        drop(other);
        inbox.close();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // Another connection holding the write lock for a second (well past the writer's busy timeout): what was queued
    // meanwhile is written after it, in order.
    #[test]
    fn a_held_write_lock_delays_the_writes_in_order() {
        let (inbox, path, dir) = inbox("inbox-held");
        assert!(inbox.settle());
        let mut other = open(&path);
        let held = other.tx().unwrap();
        let started = Instant::now();
        inbox.post_notice(event(1));
        inbox.post_notice(failed("a"));
        inbox.post_notice(event(2));
        std::thread::sleep(Duration::from_secs(1));
        assert!(inbox.listing().entries.is_empty(), "nothing written while the lock is held");
        drop(held);
        assert!(inbox.settle());
        assert!(started.elapsed() >= Duration::from_secs(1));
        let listing = inbox.listing();
        assert_eq!(notices(&listing), [event(2), failed("a"), event(1)]);
        drop(other);
        inbox.close();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // The close wakes a writer trying a busy catalog again: once the lock is let go, what is queued is written and the
    // close returns, long before the shutdown's deadline; and it is in the catalog.
    #[test]
    fn the_close_wakes_a_retrying_writer_and_drains() {
        let (inbox, path, dir) = inbox("inbox-close");
        assert!(inbox.settle());
        let mut other = open(&path);
        let held = other.tx().unwrap();
        inbox.post_notice(failed("at the end"));
        std::thread::sleep(Duration::from_millis(300));
        let started = Instant::now();
        let closer = std::thread::spawn(move || inbox.close());
        std::thread::sleep(Duration::from_millis(300));
        drop(held);
        closer.join().unwrap();
        assert!(started.elapsed() < SHUTDOWN_DRAIN, "{:?}", started.elapsed());
        let kept = other.inbox_entries(10, false).unwrap();
        assert_eq!(kept.iter().map(|e| e.notice.clone()).collect::<Vec<_>>(), [failed("at the end")]);
        drop(other);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A catalog that stays busy past the shutdown's deadline: the close returns after it, and what is left is not
    // written (it is logged).
    #[test]
    fn the_close_gives_up_after_its_deadline() {
        let (inbox, path, dir) = inbox("inbox-deadline");
        assert!(inbox.settle());
        let mut other = open(&path);
        let held = other.tx().unwrap();
        inbox.post_notice(event(1));
        // Time for the writer to take the notice and wait for the write gate, which the held transaction has: the close
        // then finds a write already waiting. A writer slower than this is closed before it waits, which the bound covers
        // too.
        std::thread::sleep(Duration::from_millis(500));
        let started = Instant::now();
        inbox.close();
        let took = started.elapsed();
        assert!(took >= SHUTDOWN_DRAIN && took < SHUTDOWN_DRAIN + Duration::from_secs(3), "{took:?}");
        drop(held);
        assert!(other.inbox_entries(10, false).unwrap().is_empty());
        drop(other);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A notice is logged when it is posted, before anything is written (the catalog is locked meanwhile), and a state
    // posted again soon after is not logged again.
    #[test]
    fn a_notice_is_logged_before_it_is_written_and_throttled() {
        let (inbox, path, dir) = inbox("inbox-log");
        assert!(inbox.settle());
        let mut other = open(&path);
        let held = other.tx().unwrap();
        let unique = format!("logged once {}", std::process::id());
        let ((), records) = pg_testkit::capture(|| {
            inbox.post_notice(failed(&unique));
            inbox.post_notice(failed(&unique));
        });
        let logged = records.iter().filter(|r| r.field("notice").is_some_and(|n| n.contains(&unique))).count();
        assert_eq!(logged, 1);
        assert!(inbox.listing().entries.is_empty());
        drop(held);
        assert!(inbox.settle());
        drop(other);
        inbox.close();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // The notices posted before anyone subscribed reach the first subscriber, toasted; a later subscriber gets only
    // what comes after it.
    #[test]
    fn the_first_subscriber_gets_the_startup_notices() {
        let (inbox, _, dir) = inbox("inbox-first");
        inbox.post_notice(event(1));
        assert!(inbox.settle());
        let first = inbox.subscribe();
        let later = inbox.subscribe();
        let items = first.take().items;
        assert!(items.iter().any(|e| matches!(e, InboxEvent::Toast(n) if *n == event(1))));
        assert!(later.take().items.is_empty());
        inbox.close();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A subscriber that doesn't keep up loses the oldest events (counted), and the listing is there to read.
    #[test]
    fn a_lagged_subscriber_reads_the_listing() {
        let (inbox, _, dir) = inbox("inbox-lagged");
        let sub = inbox.subscribe();
        for i in 0..140 {
            inbox.post_notice(event(i));
            assert!(inbox.settle());
        }
        let taken = sub.take();
        assert!(taken.lagged > 0);
        let listing = inbox.listing();
        assert_eq!(listing.entries.first().map(|e| e.notice.clone()), Some(event(139)));
        assert!(matches!(taken.items.last(), Some(InboxEvent::Changed(l)) if **l == *listing));
        inbox.close();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A clear of what isn't stored takes no write lock: another connection sees no change.
    #[test]
    fn a_clear_of_nothing_writes_nothing() {
        let (inbox, path, dir) = inbox("inbox-clear-nothing");
        assert!(inbox.settle());
        let mut other = open(&path);
        let before = other.data_version().unwrap();
        // Another connection holds the write lock: a clear of nothing takes none, so it still goes through.
        let held = other.tx().unwrap();
        inbox.clear(Key::all("listing-failed", None).to_buf());
        inbox.clear(Key::all("edit-failed", None).to_buf());
        inbox.clear_resolved_by(Trigger::Op(pg_model::notice::Op::Listing));
        assert!(inbox.settle(), "a clear of nothing waited for the write lock another connection holds");
        drop(held);
        assert_eq!(other.data_version().unwrap(), before);
        drop(other);
        inbox.close();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A session save clears a failed read of the session, and a trigger clears only the kinds its resolver names:
    // another failure stays until its own success.
    #[test]
    fn a_trigger_clears_its_own_kinds_and_no_others() {
        use pg_model::notice::Op as ModelOp;
        let (inbox, _path, dir) = inbox("inbox-triggers");
        assert!(inbox.settle());
        inbox.post_notice(Notice::SessionNotRead { error: "read".into() });
        inbox.post_notice(failed("edit"));
        assert!(inbox.settle());
        assert_eq!(notices(&inbox.listing()).len(), 2);
        inbox.clear_resolved_by(Trigger::Save);
        inbox.clear_resolved_by(Trigger::Op(ModelOp::Session));
        assert!(inbox.settle());
        assert_eq!(notices(&inbox.listing()), [failed("edit")]);
        inbox.clear_resolved_by(Trigger::Op(ModelOp::Edit(EditOp::Rotate)));
        assert!(inbox.settle());
        assert!(notices(&inbox.listing()).is_empty());
        inbox.close();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // The ledgers' counts are read only while the inbox is viewed.
    #[test]
    fn a_closed_inbox_reads_no_counts() {
        let (inbox, path, dir) = inbox("inbox-viewing");
        let failure = a_file(&path, &dir);
        inbox.thumb_failed(failure);
        assert!(inbox.settle());
        let ledger = |inbox: &Inbox| {
            inbox
                .listing()
                .entries
                .iter()
                .find(|e| matches!(e.id, EntryId::Ledger { kind: LedgerKind::File(FilePass::Thumbs), .. }))
                .cloned()
                .expect("the thumbnails' entry")
        };
        assert_eq!(ledger(&inbox).counts, None);
        inbox.set_viewing(true);
        assert!(inbox.settle());
        assert_eq!(total(&ledger(&inbox)), Some(1));
        inbox.set_viewing(false);
        assert!(inbox.settle());
        assert_eq!(ledger(&inbox).counts, None);
        // A file made: it leaves the ledger.
        inbox.thumb_made(FileId::new(1));
        assert!(inbox.settle());
        assert!(inbox.listing().entries.is_empty());
        inbox.close();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A dismissal made while another connection holds the catalog past the shutdown's drain is in the journal when it is
    // acknowledged (the journal's file holds it before `dismiss` returns), is not written by the close, and the next start
    // replays it.
    #[test]
    fn a_dismissal_held_past_the_drain_is_replayed_at_the_next_start() {
        let (inbox, path, dir) = inbox("inbox-replay");
        inbox.post_notice(failed("a"));
        assert!(inbox.settle());
        let id = inbox.listing().entries[0].id;
        let mut other = open(&path);
        let held = other.tx().unwrap();
        assert_ne!(inbox.dismiss(id), 0, "journaled and queued");
        let journal = std::fs::read_to_string(dir.join(JOURNAL_FILE)).unwrap();
        assert_eq!(journal.lines().count(), 1, "{journal}");
        inbox.close();
        drop(held);
        drop(other);
        let inbox = Inbox::start(path, dir.join(JOURNAL_FILE)).unwrap();
        assert!(inbox.settle());
        assert!(inbox.listing().entries.is_empty(), "the dismissal is replayed");
        inbox.close();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // UI-245: a Retry journaled and not written by the close is replayed at the next start, and the replay sets the flag
    // the library takes to wake the job for the Retry's files.
    #[test]
    fn a_retry_held_past_the_drain_sets_the_wake_at_the_next_start() {
        let (inbox, path, dir) = inbox("inbox-retry-replay");
        assert!(inbox.settle());
        let mut other = open(&path);
        let held = other.tx().unwrap();
        inbox.retry(FilePass::Thumbs, Box::new(|| {}));
        inbox.close();
        drop(held);
        drop(other);
        let inbox = Inbox::start(path, dir.join(JOURNAL_FILE)).unwrap();
        assert!(inbox.settle());
        assert!(inbox.retries_replayed().owed(), "the replayed Retry is owed to the job until the library starts");
        inbox.close();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }
}
