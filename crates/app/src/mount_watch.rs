//! The mount watch: the app's one holder of where the volumes are mounted, and the one place that reads them.
//!
//! A source of device events (`MountSource`) tells the watch what changed; the mounts worker reads the system's table
//! (`SystemReader`), overlays the catalog's records on it, and replaces the holder's table (`MountsWriter`). A read is asked
//! for by the start, by an event, by a ticket (`request_read`), by an unready volume's retry, or by a late answer; events
//! that arrive together are read once. The first read is the worker's too, so the app opens without waiting for the drives:
//! until it has finished the table is an unknown one (`MountTable::known`), and a part that can't do without it waits
//! ([`MountWatch::known`]). The records worker loads the catalog's volume rows and writes the names the drives carry into them (`name_volume`).
//!
//! Each part waits on its own service, so a catalog write (which can wait on SQLite's lock for seconds) never holds up a
//! read of the drives, and a hung identity read holds up only its own volume.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use pg_catalog::VolumeRecord;
use pg_jobs::events::{Bus, Subscription};
use pg_jobs::service::{Service, Waker, Woke};
use pg_model::containers::QueueExt as _;
use pg_model::notice::{MountsFault, Notice, Op, Trigger};
use pg_model::num::count_u64;
use pg_model::volume::VolumeState;
use pg_platform::backoff::Backoff;
use pg_platform::mounts::{
    Event, MountSource, MountTable, Mounts, MountsWriter, ReadError, ReadKey, Sink, Status, SystemReader, Watching,
};

use crate::catalogs::Catalogs;
use crate::inbox::Inbox;

/// The shortest time between two reads while events are pending: a burst of device events (a VHD attach is several in
/// ten seconds) is one read, and the events in the gap are taken by the next.
pub(crate) const MIN_READ_GAP: Duration = Duration::from_millis(250);

/// How long `stop` waits for each worker to end. A worker's iteration can make two reads (what came late, then a fresh
/// listing), each bounded by its deadline (5 s).
pub(crate) const MOUNT_STOP_WAIT: Duration = Duration::from_secs(11);

/// How long the catalog's preparation waits for the drives to be read, when an old layout needs them: past the first read's
/// deadline and the retries after it, so a drive that takes long to wake is waited for, and a listing that never returns
/// is not.
const DRIVES_WAIT: Duration = Duration::from_secs(30);

/// How often a ticket's waiter checks that the worker is still running, between the completions it is woken by.
const WAIT_SLICE: Duration = Duration::from_millis(100);

/// The results a ticket keeps: the last this many completions. A waiter reads its result within this many reads of it.
const KEPT: usize = 64;

/// What a read is for, as the events and requests raised it. The bits are OR-ed together.
/// `RELIST`: list the table again (and read the keys named). `REBUILD`: read from the kept listing (a late listing, or a
/// late identity answer, is in it). `REMERGE`: apply the records' overlay to the kept table, without reading anything. Keys
/// with no reason are volumes to identify again from the kept listing (their retry is due).
const RELIST: u8 = 1;
const REBUILD: u8 = 2;
const REMERGE: u8 = 4;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the mounts worker has been asked to do, until it takes it: the keys the events named, the reasons, and how many
/// tickets have been asked for. The count and the bits change under one lock, so a read that takes the bits covers every
/// ticket the count includes: a request is counted and its reason set in one step, and the worker takes both in one step.
#[derive(Default)]
pub(crate) struct Hint {
    state: Mutex<HintState>,
    /// The worker's service, which a wake goes to; the attach replaces an earlier one.
    svc: Mutex<Option<Weak<Service>>>,
}

#[derive(Default)]
struct HintState {
    identify: BTreeSet<ReadKey>,
    reasons: u8,
    requested: u64,
}

impl Hint {
    /// A source's event: its key (when it has one) is read again, and the table is listed again.
    /// Each event is a debug record (`mounts.event`: its kind and whether it named a volume), so a burst of device events
    /// can be told from the read it caused.
    pub(crate) fn note(&self, event: Event) {
        tracing::debug!(kind = ?event.kind, keyed = event.key.is_some(), "mounts.event");
        {
            let mut state = lock(&self.state);
            state.identify.extend(event.key);
            state.reasons |= RELIST;
        }
        self.wake("event");
    }

    /// A late listing or identity answer: the table is read from the kept listing.
    pub(crate) fn note_late(&self) {
        tracing::debug!(kind = "late", "mounts.event");
        lock(&self.state).reasons |= REBUILD;
        self.wake("late");
    }

    /// The records changed: the overlay is applied to the kept table again.
    pub(crate) fn note_records(&self) {
        lock(&self.state).reasons |= REMERGE;
        self.wake("records");
    }

    /// The table is read again, for a caller that waits for nothing: no ticket is counted.
    fn note_refresh(&self) {
        tracing::debug!(kind = "refresh", "mounts.event");
        lock(&self.state).reasons |= RELIST;
        self.wake("refresh");
    }

    /// A ticket: the table is read again, and the ticket is returned with its number (1 for the first request).
    pub(crate) fn ask(&self) -> u64 {
        let number = {
            let mut state = lock(&self.state);
            state.reasons |= RELIST;
            state.requested += 1;
            state.requested
        };
        tracing::debug!(kind = "ticket", ticket = number, "mounts.event");
        self.wake("ticket");
        number
    }

    /// Takes what is pending for the next read: the tickets asked for so far, the keys, and the reasons. Both are cleared.
    fn take(&self) -> (u64, BTreeSet<ReadKey>, u8) {
        let mut state = lock(&self.state);
        let identify = std::mem::take(&mut state.identify);
        let reasons = std::mem::take(&mut state.reasons);
        (state.requested, identify, reasons)
    }

    /// Puts back what a read that failed was given, so the next read does it again.
    fn merge_back(&self, identify: BTreeSet<ReadKey>, reasons: u8) {
        let mut state = lock(&self.state);
        state.identify.extend(identify);
        state.reasons |= reasons;
    }

    /// A retry after a failed read is due: the table is listed again.
    fn retry(&self) {
        lock(&self.state).reasons |= RELIST;
        self.wake("retry");
    }

    /// The first read is owed, with nothing to wake yet: the worker makes it as it starts.
    fn owe_first(&self) {
        lock(&self.state).reasons |= RELIST;
    }

    /// The retry of the unready volumes `keys` is due: they are identified again. By the worker, for its next read.
    fn due(&self, keys: BTreeSet<ReadKey>) {
        lock(&self.state).identify.extend(keys);
    }

    /// Whether a read is pending.
    fn pending(&self) -> bool {
        let state = lock(&self.state);
        state.reasons != 0 || !state.identify.is_empty()
    }

    fn attach(&self, svc: &Arc<Service>) {
        *lock(&self.svc) = Some(Arc::downgrade(svc));
    }

    /// Wakes the mounts worker; `by` names the cause.
    fn wake(&self, by: &'static str) {
        if let Some(svc) = upgraded(&self.svc) {
            svc.wake_by(by);
        }
    }
}

/// The service a slot holds, if it is still running.
fn upgraded(slot: &Mutex<Option<Weak<Service>>>) -> Option<Arc<Service>> {
    lock(slot).as_ref().and_then(Weak::upgrade)
}

/// The reasons of a read, as the log names them (`mounts.read`'s `reasons`).
fn reason_names(reasons: u8) -> String {
    if reasons == 0 {
        return "retry".to_string();
    }
    let names: Vec<&str> = [(RELIST, "relist"), (REBUILD, "rebuild"), (REMERGE, "remerge")]
        .into_iter()
        .filter(|(bit, _)| reasons & bit != 0)
        .map(|(_, name)| name)
        .collect();
    names.join("+")
}

/// The span of one read of the drives (`mounts.read`, info): its `reasons`, the `keys` it identifies again, and the
/// `ticket` it covers; [`record_table`] and the caller add what it found (`mounts`, `unready`, `refused`, `visible`,
/// `read_failed`). Its time is the span's own. The `mounts.list` and `mounts.identify` records of the reader's threads
/// say which part was slow.
fn read_span(reasons: u8, keys: usize, ticket: u64) -> tracing::Span {
    pg_span::pg_span!(
        tracing::Level::INFO,
        "mounts.read",
        reasons = %reason_names(reasons),
        keys,
        ticket,
        mounts = tracing::field::Empty,
        unready = tracing::field::Empty,
        refused = tracing::field::Empty,
        visible = tracing::field::Empty,
        read_failed = tracing::field::Empty
    )
}

/// Puts what a read found on its span (see [`read_span`]).
fn record_table(span: &tracing::Span, table: &MountTable) {
    pg_span::set_field(span, "mounts", count_u64(table.mounts().len()));
    pg_span::set_field(span, "unready", count_u64(table.unready().len()));
    pg_span::set_field(span, "refused", count_u64(table.refusals().len()));
}

/// A ticket for a read: it completes when a read that began after the ticket was asked for has finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket(u64);

/// How a ticket ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// A read after the request finished and the table was replaced with it.
    Read,
    /// The read after the request failed: the table is as it was.
    Failed,
    /// The deadline passed before the read finished.
    Timeout,
    /// The watch has stopped (or its worker ended), so no read will finish.
    Stopped,
}

#[derive(Default)]
struct Done {
    /// The number of the last ticket a finished read covered.
    completed: u64,
    /// The last results: each completion's last ticket and whether its read succeeded.
    kept: VecDeque<(u64, bool)>,
    stopped: bool,
}

#[derive(Default)]
struct Tickets {
    done: Mutex<Done>,
    changed: Condvar,
}

impl Tickets {
    /// The reads up to `upto` finished, with `read` whether they succeeded.
    fn complete(&self, upto: u64, read: bool) {
        {
            let mut done = lock(&self.done);
            done.completed = done.completed.max(upto);
            done.kept.push_last((upto, read), KEPT);
        }
        self.changed.notify_all();
    }

    fn stop(&self) {
        lock(&self.done).stopped = true;
        self.changed.notify_all();
    }

    /// The result of ticket `number`: the completion that covers it, or `Read` when it is older than the kept results (a
    /// read has finished since, so the table is at least that new). `None` while it is not covered yet.
    fn outcome(done: &Done, number: u64) -> Option<Wait> {
        if let Some(&(_, read)) = done.kept.iter().find(|(upto, _)| *upto >= number) {
            return Some(if read { Wait::Read } else { Wait::Failed });
        }
        (number <= done.completed).then_some(Wait::Read)
    }

    /// Waits for `ticket` until `deadline`. `alive` tells whether the worker is still running.
    ///
    /// The waiter is parked meanwhile (`mounts_ticket`: it waits for the mounts worker by design), and the wait is a
    /// `mounts.ticket_wait` record at its end (debug; info when it timed out or the watch stopped): the ticket, how it
    /// ended, and how long it took.
    fn wait(&self, ticket: Ticket, deadline: Instant, alive: impl Fn() -> bool) -> Wait {
        let began = Instant::now();
        let outcome = {
            let _parked = pg_span::parked_for("mounts_ticket");
            self.wait_parked(ticket, deadline, alive)
        };
        let waited_ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
        match outcome {
            Wait::Read | Wait::Failed => {
                tracing::debug!(ticket = ticket.0, outcome = ?outcome, waited_ms, "mounts.ticket_wait");
            }
            Wait::Timeout | Wait::Stopped => {
                tracing::info!(ticket = ticket.0, outcome = ?outcome, waited_ms, "mounts.ticket_wait");
            }
        }
        outcome
    }

    /// Waits until `done` holds, which a read can make so: no longer than `deadline`, than the worker runs (`alive`) or than
    /// `stopped` allows.
    fn wait_until(
        &self,
        done: impl Fn() -> bool,
        deadline: Option<Instant>,
        alive: impl Fn() -> bool,
        stopped: &dyn Fn() -> bool,
    ) {
        let _parked = pg_span::parked_for("mounts_known");
        let mut state = lock(&self.done);
        while !done() && !state.stopped && alive() && !stopped() {
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return;
            }
            state = self.changed.wait_timeout(state, WAIT_SLICE).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// [`Tickets::wait`]'s wait, with the thread's mark held by the caller.
    fn wait_parked(&self, ticket: Ticket, deadline: Instant, alive: impl Fn() -> bool) -> Wait {
        let mut done = lock(&self.done);
        loop {
            if let Some(outcome) = Self::outcome(&done, ticket.0) {
                return outcome;
            }
            if done.stopped || !alive() {
                return Wait::Stopped;
            }
            let now = Instant::now();
            if now >= deadline {
                return Wait::Timeout;
            }
            done = self
                .changed
                .wait_timeout(done, (deadline - now).min(WAIT_SLICE))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// The catalog's volume rows, as the records worker loaded them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VolumeRecords {
    rows: Vec<VolumeRecord>,
}

impl VolumeRecords {
    /// The records of `rows`.
    pub fn new(rows: Vec<VolumeRecord>) -> VolumeRecords {
        VolumeRecords { rows }
    }

    /// Every row, in id order.
    pub fn rows(&self) -> &[VolumeRecord] {
        &self.rows
    }

    /// The serial of the volume row `id`, when the records hold it.
    pub fn serial_of_id(&self, id: i64) -> Option<u64> {
        self.rows.iter().find(|r| r.id == id).map(|r| r.serial)
    }

    /// The row of the volume `serial`, when the records hold it.
    pub fn by_serial(&self, serial: u64) -> Option<&VolumeRecord> {
        self.rows.iter().find(|r| r.serial == serial)
    }

    /// The serial of the volume whose GUID path is `guid` (ignoring case, as a read key does). `None` for an empty GUID.
    pub fn serial_of_guid(&self, guid: &str) -> Option<u64> {
        if guid.is_empty() {
            return None;
        }
        self.rows.iter().find(|r| r.guid_path.eq_ignore_ascii_case(guid)).map(|r| r.serial)
    }
}

/// What the records and the table say about each volume: its records' overlay on `raw`. A volume a read could not identify
/// (unready) whose GUID a record names is unavailable; a record's label names its volume when it is offline. Two records
/// with one label are told apart by their serial's last four hex digits (`Photos 1A2B`), so the names never read "Photos,
/// Photos"; the table's name is the one every consumer shows.
fn overlay(raw: &MountTable, records: &VolumeRecords) -> MountTable {
    let unavailable: BTreeSet<u64> =
        raw.unready().iter().filter_map(|u| records.serial_of_guid(&u.guid_path)).collect();
    let labelled: Vec<&VolumeRecord> = records.rows().iter().filter(|r| !r.label.is_empty()).collect();
    let mut sharing: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &labelled {
        *sharing.entry(r.label.as_str()).or_default() += 1;
    }
    let names: BTreeMap<u64, String> = labelled
        .iter()
        .map(|r| {
            let name = if sharing.get(r.label.as_str()).is_some_and(|&n| n > 1) {
                format!("{} {:04X}", r.label, r.serial & 0xFFFF)
            } else {
                r.label.clone()
            };
            (r.serial, name)
        })
        .collect();
    raw.with_overlay(&unavailable, &names)
}

/// The table and the records, as one answer.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// The mount table now.
    pub table: Arc<MountTable>,
    /// The catalog's volume rows now.
    pub records: Arc<VolumeRecords>,
}

/// Each volume's state and, for one that is not online, its name (the drive, or the serial while none is known): the
/// grid's legend, indexed by the catalog's volume id (`volumes.id`). Built from one snapshot, so it is pure. While the table
/// is unknown (before the first read) every volume the records hold is unread, with no name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Legend {
    states: Vec<VolumeState>,
    names: Vec<Option<String>>,
}

impl Legend {
    /// The legend of `snapshot`: one entry per id up to the largest the records hold (volume ids are row numbers, so the
    /// list is as long as the volumes ever made).
    pub fn of(snapshot: &Snapshot) -> Legend {
        let known = snapshot.table.known();
        let rows = snapshot.records.rows();
        let len = rows.iter().filter_map(|r| usize::try_from(r.id).ok()).max().map_or(0, |max| max + 1);
        let mut states = vec![VolumeState::Online; len];
        let mut names = vec![None; len];
        for row in rows {
            let Ok(index) = usize::try_from(row.id) else { continue };
            let (Some(slot), Some(name)) = (states.get_mut(index), names.get_mut(index)) else { continue };
            if !known {
                *slot = VolumeState::Unread;
                continue;
            }
            let state = match snapshot.table.status_of(row.serial) {
                Status::Online => VolumeState::Online,
                Status::Offline => VolumeState::Offline,
                Status::Unavailable => VolumeState::Unavailable,
            };
            *slot = state;
            if state != VolumeState::Online {
                *name = Some(snapshot.table.volume_name(row.serial));
            }
        }
        Legend { states, names }
    }

    /// The state of volume `id`: online when the legend does not hold it (an id the records lack reads so).
    pub fn state(&self, id: i64) -> VolumeState {
        usize::try_from(id).ok().and_then(|i| self.states.get(i)).copied().unwrap_or_default()
    }

    /// The name of volume `id` while it is not online, `None` for an online one.
    pub fn name(&self, id: i64) -> Option<&str> {
        usize::try_from(id).ok().and_then(|i| self.names.get(i)).and_then(|n| n.as_deref())
    }

    /// The states, by id (the grid's list).
    pub fn states(&self) -> &[VolumeState] {
        &self.states
    }

    /// The names, by id (`None` for an online volume).
    pub fn names(&self) -> &[Option<String>] {
        &self.names
    }
}

type Listener = Arc<dyn Fn() + Send + Sync>;

/// A notice the watch has to post, kept until the inbox exists (a read can finish before the app attaches the watch).
enum Note {
    Post(Notice),
    Resolve(Trigger),
}

/// State the workers and the holder share.
struct Shared {
    hint: Arc<Hint>,
    tickets: Tickets,
    mounts: Arc<Mounts>,
    records: Mutex<Arc<VolumeRecords>>,
    bus: Mutex<Option<Arc<Bus<()>>>>,
    listeners: Mutex<Vec<Listener>>,
    /// Set by `stop`: no read or write begins after it.
    stopping: AtomicBool,
    /// Ends a rate-limit wait early (set by `stop`).
    gap_cut: Mutex<bool>,
    gap_signal: Condvar,
    /// The source's registration, when it failed: the devices are not notifying (`Watching::degraded` covers a partial one).
    registration_failed: AtomicBool,
    watch: Mutex<Option<Box<dyn Watching>>>,
    /// The source, kept so a registration that failed can be tried again (`None` for a fixed holder).
    source: Mutex<Option<Box<dyn MountSource>>>,
    /// The sink the source reports through: the hint's.
    sink: Sink,
    catalogs: Mutex<Option<Arc<Catalogs>>>,
    inbox: Mutex<Option<Arc<Inbox>>>,
    /// Notices kept until the inbox exists.
    pending: Mutex<Vec<Note>>,
    /// The records worker, woken when the table changes (a new volume may need its name written).
    records_svc: Mutex<Option<Weak<Service>>>,
}

impl Shared {
    fn note(&self, note: Note) {
        let inbox = lock(&self.inbox).clone();
        match inbox {
            Some(inbox) => apply_note(&inbox, note),
            None => lock(&self.pending).push(note),
        }
    }

    fn devices_down(&self) -> bool {
        self.registration_failed.load(Ordering::SeqCst) || lock(&self.watch).as_ref().is_some_and(|w| w.degraded())
    }

    /// Registers with the source again, after its registration failed. The watching is kept, unless `stop` has begun, in
    /// which case it is stopped here, so nothing is left registered after the stop.
    fn register(&self) -> io::Result<()> {
        let mut watching = {
            let source = lock(&self.source);
            let Some(source) = source.as_ref() else { return Err(io::Error::from(io::ErrorKind::Unsupported)) };
            source.watch(Arc::clone(&self.sink))?
        };
        let mut slot = lock(&self.watch);
        if self.stopping.load(Ordering::SeqCst) {
            watching.stop()?;
        } else {
            *slot = Some(watching);
        }
        Ok(())
    }

    /// The table was replaced visibly: the listeners are called (they only enqueue), the bus is published, and the records
    /// are checked for names the table now has. Said (`mounts.publish`, info): the table's mounts, unready and refused
    /// points now, its generation, and the listeners told.
    fn publish(&self) {
        let table = self.mounts.table();
        let listeners: Vec<Listener> = lock(&self.listeners).clone();
        tracing::info!(
            mounts = table.mounts().len(),
            unready = table.unready().len(),
            refused = table.refusals().len(),
            known = table.known(),
            generation = self.mounts.generation(),
            listeners = listeners.len(),
            "mounts.publish: the mount table changed"
        );
        for listener in listeners {
            listener();
        }
        let bus = lock(&self.bus).clone();
        if let Some(bus) = bus {
            bus.publish(());
        }
        if let Some(svc) = upgraded(&self.records_svc) {
            svc.wake_by("published");
        }
    }
}

fn apply_note(inbox: &Inbox, note: Note) {
    match note {
        Note::Post(notice) => inbox.post_notice(notice),
        Note::Resolve(trigger) => inbox.clear_resolved_by(trigger),
    }
}

/// The mounts worker's state: the table it read last, and how its failures are going.
struct MountWorker {
    shared: Arc<Shared>,
    reader: SystemReader,
    writer: MountsWriter,
    /// The table as the reader gave it (before the records' overlay).
    raw: MountTable,
    failures: u32,
    failing: bool,
    /// The failed registrations in a row (the source is registered again on the backoff, while `registration_failed`).
    registrations: u32,
    retry_at: Option<Instant>,
    backoff: Backoff,
    last_start: Option<Instant>,
    /// The late-answer hook the reader calls (it holds the hook weakly, so the worker keeps it alive).
    _late: Arc<dyn Fn() + Send + Sync>,
}

impl MountWorker {
    fn run(mut self, waker: &Waker) {
        loop {
            // The next retry: of a read or a registration that failed, or of a volume that is unready.
            let next = [self.retry_at, self.reader.next_due()].into_iter().flatten().min();
            let idle = next.map(|at| at.saturating_duration_since(Instant::now()));
            match waker.wait_for(idle, if next.is_some() { "retry" } else { "wake" }) {
                Woke::Quit => break,
                Woke::Work => {}
                Woke::Idle => self.retries_due(Instant::now()),
            }
            if waker.quitting() || self.shared.stopping.load(Ordering::SeqCst) {
                break;
            }
            self.iterate();
        }
    }

    /// Asks for the retries that are due at `now`: the listing again after a failure, and the unready volumes' identities.
    fn retries_due(&mut self, now: Instant) {
        if self.retry_at.is_some_and(|at| at <= now) {
            self.retry_at = None;
            self.shared.hint.retry();
        }
        let due = self.reader.due(now);
        if !due.is_empty() {
            tracing::debug!(kind = "unready", volumes = due.len(), "mounts.event");
            self.shared.hint.due(due);
        }
    }

    /// One read: the pending events and tickets, taken together, then the table replaced with what it gives.
    fn iterate(&mut self) {
        self.pace();
        if self.shared.stopping.load(Ordering::SeqCst) {
            return;
        }
        self.last_start = Some(Instant::now());
        if self.shared.registration_failed.load(Ordering::SeqCst) {
            self.register();
        }
        let (requested, identify, reasons) = self.shared.hint.take();
        if identify.is_empty() && reasons == 0 {
            // Nothing pending: every ticket asked for before this take was covered by a read that finished.
            self.shared.tickets.complete(requested, true);
            return;
        }
        let relist = reasons & RELIST != 0;
        let rebuild = reasons & REBUILD != 0;
        if !relist && !rebuild && identify.is_empty() {
            // Only the records changed: the overlay is applied to the table kept, and nothing is read.
            let visible = self.apply();
            self.shared.tickets.complete(requested, true);
            if visible {
                self.shared.publish();
            }
            return;
        }
        // The read is a `mounts.read` span: why it was made, the keys it identifies, the ticket it covers, and what it found.
        let span = read_span(reasons, identify.len(), requested);
        let _read = span.enter();
        // What came late is used before the drives are listed again: that listing may be late too, and the table would then
        // never have an answer. A late listing that failed says nothing here, as the fresh one is what counts.
        if rebuild
            && relist
            && let Ok(raw) = self.reader.read(&BTreeSet::new(), false)
        {
            self.raw = raw;
            if self.apply() {
                self.shared.publish();
            }
        }
        let read = self.reader.read(&identify, relist);
        if let Ok(raw) = &read {
            record_table(&span, raw);
        }
        match read {
            Ok(raw) => {
                self.raw = raw;
                // A volume's retry from the kept listing says nothing about a listing that failed. Nor does a rebuild from
                // it while a later listing has failed or is still awaited (a late identity asks for one): only a listing
                // that is current ends a failure.
                if (relist || rebuild) && self.reader.listing_is_current() {
                    self.failures = 0;
                    // A registration still failing keeps its retry: this read does not cancel it.
                    if !self.shared.registration_failed.load(Ordering::SeqCst) {
                        self.retry_at = None;
                    }
                    // The failure is over: its notice is cleared (a success with the devices notifying clears it too).
                    if std::mem::replace(&mut self.failing, false) && !self.shared.devices_down() {
                        self.shared.note(Note::Resolve(Trigger::Op(Op::Mounts)));
                    }
                }
                let visible = self.apply();
                pg_span::set_field(&span, "visible", visible);
                self.shared.tickets.complete(requested, true);
                if visible {
                    self.shared.publish();
                }
            }
            Err(e) => {
                pg_span::set_field(&span, "read_failed", true);
                self.failures = self.failures.saturating_add(1);
                // What the read was given is still owed. A listing that still runs wakes this worker when it answers, so
                // nothing is tried before that: its own answer is the one this read asked for, and one that began before
                // this read is followed by a listing of its own. Any other failure is tried again after the backoff.
                let own = matches!(e, ReadError::Late);
                let running = own || matches!(e, ReadError::Busy);
                self.shared.hint.merge_back(identify, if own { 0 } else { RELIST });
                if !running {
                    self.retry_at = Some(Instant::now() + self.backoff.delay(self.failures - 1));
                }
                // The records may have changed meanwhile: the kept table has them all the same.
                if self.apply() {
                    self.shared.publish();
                }
                tracing::warn!(error = %e, failures = self.failures, "the drives could not be read");
                // The notice is queued before the tickets are completed, so a waiter that sees the failure sees the notice too.
                if !self.failing {
                    self.failing = true;
                    self.shared.note(Note::Post(Notice::MountsUnreadable { fault: MountsFault::ReadFailed }));
                }
                self.shared.tickets.complete(requested, false);
            }
        }
    }

    /// Registers the source again after a failure. A success clears the devices notice (unless a read is failing), and
    /// lists the drives, which may have changed while nothing watched them. A failure waits the backoff; the wait's end
    /// wakes the worker, which tries again.
    fn register(&mut self) {
        if self.shared.stopping.load(Ordering::SeqCst) {
            return;
        }
        match self.shared.register() {
            Ok(()) => {
                self.registrations = 0;
                self.shared.registration_failed.store(false, Ordering::SeqCst);
                self.shared.hint.retry();
                if !self.failing && !self.shared.devices_down() {
                    self.shared.note(Note::Resolve(Trigger::Op(Op::Mounts)));
                }
            }
            Err(e) => {
                self.registrations = self.registrations.saturating_add(1);
                let due = Instant::now() + self.backoff.delay(self.registrations);
                self.retry_at = Some(self.retry_at.map_or(due, |at| at.min(due)));
                tracing::warn!(error = %e, registrations = self.registrations, "the devices could not be registered");
            }
        }
    }

    /// Replaces the holder's table with the kept table under the records' overlay. Whether anything a consumer reads
    /// changed.
    fn apply(&self) -> bool {
        let records = lock(&self.shared.records).clone();
        let table = overlay(&self.raw, &records);
        self.writer.set(table).visible
    }

    /// Waits out the rest of the gap since the last read, when events are pending. `stop` ends the wait. The worker is
    /// marked idle meanwhile (`pace`): it waits by design, so a burst of events is one read.
    fn pace(&self) {
        let Some(last) = self.last_start else { return };
        if !self.shared.hint.pending() {
            return;
        }
        let next = last + MIN_READ_GAP;
        let _idle = pg_span::idle_for("pace");
        let mut cut = lock(&self.shared.gap_cut);
        while !*cut {
            let Some(left) = next.checked_duration_since(Instant::now()) else { break };
            cut = self.shared.gap_signal.wait_timeout(cut, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

/// The records worker's loop: each wake loads the catalog's volume rows, and writes the names the mounted volumes carry
/// into the rows that differ.
fn records_run(shared: &Shared, waker: &Waker) {
    let backoff = Backoff::default();
    // The work a pass owed (rows it could not read, a name whose write failed) waits on this timer, so a later pass makes it;
    // each wait is twice the last, as the mounts worker's retries are. A volume with no row is not owed (`names_due`): the
    // wake when a row may have been made brings its pass.
    let mut owed: Option<Instant> = None;
    let mut failures = 0;
    loop {
        let idle = owed.map(|at| at.saturating_duration_since(Instant::now()));
        let woke = waker.wait_for(idle, if owed.is_some() { "owed" } else { "wake" });
        if woke == Woke::Quit {
            return;
        }
        if waker.quitting() || shared.stopping.load(Ordering::SeqCst) {
            return;
        }
        let Some(catalogs) = lock(&shared.catalogs).clone() else { continue };
        // Each pass is a span (`mounts.records`; a pass runs on a change of the table or the records, or when the owed
        // writes' timer is due) that owns its transactions' tallies; each name written is a `mounts.name` record.
        let by = match woke {
            Woke::Idle => "owed",
            _ => waker.woken_by().unwrap_or(pg_jobs::service::UNSPECIFIED),
        };
        let _pass =
            pg_span::pg_span!(tracing::Level::INFO, "mounts.records", woken_by = by, failures, tally_scope = true)
                .entered();
        if records_pass(shared, &catalogs) {
            owed = None;
            failures = 0;
        } else {
            failures += 1;
            owed = Some(Instant::now() + backoff.delay(failures));
        }
    }
}

/// One pass of the records worker: loads the catalog's volume rows (publishing them when they changed), and writes the names
/// the mounted volumes carry into their rows. `true` when nothing is owed, that is every name due was written (a mounted
/// volume with no row has nothing due, and takes no write).
fn records_pass(shared: &Shared, catalogs: &Catalogs) -> bool {
    let rows = match catalogs.with_catalog(|c| c.volume_records()) {
        Ok(rows) => rows,
        Err(e) => {
            // Owed: the retry reads them again.
            tracing::warn!(error = %e, "the volume records could not be read");
            return false;
        }
    };
    let fresh = VolumeRecords::new(rows);
    let changed = {
        let mut current = lock(&shared.records);
        if **current == fresh {
            false
        } else {
            *current = Arc::new(fresh.clone());
            true
        }
    };
    if changed {
        shared.hint.note_records();
        shared.publish();
    }
    let table = shared.mounts.table();
    let (wrote, owed) = name_pass(catalogs, &table, &fresh);
    if wrote {
        // The names changed the rows: they are loaded again at once, and the next pass finds nothing to change.
        if let Some(svc) = upgraded(&shared.records_svc) {
            svc.wake_by("names_written");
        }
    }
    !owed
}

/// A name the records worker writes into a volume's row: the volume's serial, its label (`None` when the drive gave none),
/// and its GUID path (empty when not known).
type Naming<'t> = (u64, Option<&'t str>, &'t str);

/// The names due: each mounted volume whose catalog row differs from what the drive carries (its label, which is empty
/// when it could not be read, and its GUID path, which is empty when not known). A volume the catalog has no row for is
/// not due and not owed: its write would change nothing, yet take the write lock each time (VOLUME_OFFLINE 4.10: 98 write
/// transactions in 14 minutes for 5 such volumes, retried on the backoff). Its name is written by the pass that follows
/// the row's making: a folder's add and a walk that changed the catalog wake the records worker
/// ([`MountWatch::volume_rows_changed`]).
fn names_due<'t>(table: &'t MountTable, records: &VolumeRecords) -> Vec<Naming<'t>> {
    let mut due = Vec::new();
    for mount in table.mounts() {
        let Some(record) = records.by_serial(mount.volume) else { continue };
        let label: Option<&str> = (!mount.label.is_empty()).then_some(mount.label.as_str());
        let guid = mount.guid_path.as_str();
        let label_differs = label.is_some_and(|l| record.label != l);
        let guid_differs = !guid.is_empty() && record.guid_path != guid;
        if label_differs || guid_differs {
            due.push((mount.volume, label, guid));
        }
    }
    due
}

/// Writes the names due ([`names_due`]). Returns whether a row changed, and whether a name is owed: a write that failed
/// (`BUSY` among them), which a later pass makes, on the worker's backoff. A write that changed no row owes nothing: the
/// row was there when loaded and rows are not deleted, so another writer named it between the load and the write.
fn name_pass(catalogs: &Catalogs, table: &MountTable, records: &VolumeRecords) -> (bool, bool) {
    let mut wrote = false;
    let mut owed = false;
    for (volume, label, guid) in names_due(table, records) {
        match catalogs.with_catalog(|c| c.name_volume(volume, label, guid)) {
            Ok(changed) => {
                tracing::info!(
                    volume,
                    label = label.unwrap_or_default(),
                    guid,
                    rows = changed,
                    "mounts.name: a volume's name was written to its row"
                );
                wrote |= changed > 0;
            }
            Err(e) => {
                owed = true;
                tracing::warn!(error = %e, "a volume's name could not be written");
            }
        }
    }
    (wrote, owed)
}

/// The mount watch: the holder of the drives, its workers, and what they report. See the module docs.
pub struct MountWatch {
    shared: Arc<Shared>,
    mounts_svc: Mutex<Option<Arc<Service>>>,
    records_svc: Mutex<Option<Arc<Service>>>,
    /// Whether this watch has workers (`false` for a fixed holder, which nothing replaces).
    live: bool,
}

impl MountWatch {
    /// The watch of a source and the reader of its volumes: the source registered, and the mounts worker started, which
    /// makes the first read. The holder starts with an unknown table, so nothing here waits for a drive. The failures of the
    /// start are kept as notices and posted by [`MountWatch::attach`], once the inbox exists. The source's registration
    /// error is returned for the log;
    /// an [`io::ErrorKind::Unsupported`] one (a source with no notifications at all) posts nothing.
    pub fn start(source: Box<dyn MountSource>, reader: SystemReader) -> (MountWatch, Option<io::Error>) {
        let hint = Arc::new(Hint::default());
        let sink_hint = Arc::clone(&hint);
        let sink: Sink = Arc::new(move |event| sink_hint.note(event));
        let (source_watch, registration) = match source.watch(Arc::clone(&sink)) {
            Ok(watch) => (Some(watch), None),
            Err(e) => (None, Some(e)),
        };
        // A late answer has the table read from the kept listing. The reader holds the hook weakly, so the worker keeps it; it
        // is registered before the first read, which can be late too.
        let late: Arc<dyn Fn() + Send + Sync> = {
            let hint = Arc::clone(&hint);
            Arc::new(move || hint.note_late())
        };
        reader.on_late(Arc::downgrade(&late));
        hint.owe_first();
        let mut pending = Vec::new();
        let raw = MountTable::unknown(pg_platform::native::PATH_RULES);
        // An unsupported source has no notifications at all, which is the stub's state and not a failure to show.
        let devices_failed = registration.as_ref().is_some_and(|e| e.kind() != io::ErrorKind::Unsupported);
        if devices_failed {
            pending.push(Note::Post(Notice::MountsUnreadable { fault: MountsFault::DevicesUnavailable }));
        }
        let (mounts, writer) = Mounts::with_writer(raw.clone());
        let shared = Arc::new(Shared {
            hint: Arc::clone(&hint),
            tickets: Tickets::default(),
            mounts: Arc::clone(&mounts),
            records: Mutex::new(Arc::new(VolumeRecords::default())),
            bus: Mutex::new(Some(Arc::new(Bus::new(16)))),
            listeners: Mutex::new(Vec::new()),
            stopping: AtomicBool::new(false),
            gap_cut: Mutex::new(false),
            gap_signal: Condvar::new(),
            registration_failed: AtomicBool::new(devices_failed),
            watch: Mutex::new(source_watch),
            source: Mutex::new(Some(source)),
            sink,
            catalogs: Mutex::new(None),
            inbox: Mutex::new(None),
            pending: Mutex::new(pending),
            records_svc: Mutex::new(None),
        });
        let worker = MountWorker {
            shared: Arc::clone(&shared),
            reader,
            writer,
            raw,
            failures: 0,
            failing: false,
            registrations: 0,
            // A registration that failed is tried again after the first backoff step.
            retry_at: devices_failed.then(|| Instant::now() + Backoff::default().delay(1)),
            backoff: Backoff::default(),
            last_start: None,
            _late: late,
        };
        let mut watch = MountWatch { shared, mounts_svc: Mutex::new(None), records_svc: Mutex::new(None), live: true };
        match Service::start("mounts", pg_span::resident!("service.mounts"), move |waker| worker.run(waker)) {
            Ok(svc) => {
                let svc = Arc::new(svc);
                hint.attach(&svc);
                // A new service's first wait returns at once; this wake also covers an event that arrived before the
                // handle was set.
                svc.wake_by(pg_jobs::service::START);
                *lock(&watch.mounts_svc) = Some(svc);
            }
            Err(e) => {
                // Nothing will read the drives, so it is said as a read that failed.
                tracing::error!(error = %e, "the mounts worker could not start");
                watch.shared.note(Note::Post(Notice::MountsUnreadable { fault: MountsFault::ReadFailed }));
                watch.shared.tickets.stop();
                watch.live = false;
            }
        }
        (watch, registration)
    }

    /// The watch of a fixed holder: nothing replaces its table, no worker runs, and a read is never waited for (its
    /// tickets report [`Wait::Stopped`]).
    pub fn fixed(mounts: Arc<Mounts>) -> MountWatch {
        let shared = Arc::new(Shared {
            hint: Arc::new(Hint::default()),
            tickets: Tickets::default(),
            mounts,
            records: Mutex::new(Arc::new(VolumeRecords::default())),
            bus: Mutex::new(None),
            listeners: Mutex::new(Vec::new()),
            stopping: AtomicBool::new(false),
            gap_cut: Mutex::new(false),
            gap_signal: Condvar::new(),
            registration_failed: AtomicBool::new(false),
            watch: Mutex::new(None),
            source: Mutex::new(None),
            sink: Arc::new(|_event: Event| {}),
            catalogs: Mutex::new(None),
            inbox: Mutex::new(None),
            pending: Mutex::new(Vec::new()),
            records_svc: Mutex::new(None),
        });
        shared.tickets.stop();
        MountWatch { shared, mounts_svc: Mutex::new(None), records_svc: Mutex::new(None), live: false }
    }

    /// Binds the catalog and the inbox the records worker and the notices need, starts the records worker, and posts the
    /// notices the start kept (a failed first read; a failed registration unless it is unsupported).
    pub fn attach(&self, catalogs: Arc<Catalogs>, inbox: Arc<Inbox>) {
        *lock(&self.shared.catalogs) = Some(catalogs);
        *lock(&self.shared.inbox) = Some(Arc::clone(&inbox));
        let pending = std::mem::take(&mut *lock(&self.shared.pending));
        for note in pending {
            apply_note(&inbox, note);
        }
        if !self.live {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let span = pg_span::resident!("service.mount_records");
        match Service::start("mount-records", span, move |waker| records_run(&shared, waker)) {
            Ok(svc) => {
                let svc = Arc::new(svc);
                *lock(&self.shared.records_svc) = Some(Arc::downgrade(&svc));
                svc.wake_by(pg_jobs::service::START);
                *lock(&self.records_svc) = Some(svc);
            }
            Err(e) => tracing::error!(error = %e, "the volume records worker could not start"),
        }
    }

    /// The holder of the drives: the table every part of the app reads.
    pub fn mounts(&self) -> &Arc<Mounts> {
        &self.shared.mounts
    }

    /// The table and the records now.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot { table: self.shared.mounts.table(), records: lock(&self.shared.records).clone() }
    }

    /// The serial of the volume row `id`. An id the records don't hold asks for a reload of them (once, not until it is
    /// found), and gives `None`.
    pub fn serial_of(&self, id: i64) -> Option<u64> {
        let found = lock(&self.shared.records).serial_of_id(id);
        if found.is_none() {
            self.request_records();
        }
        found
    }

    /// Asks the records worker to load the volume rows again.
    pub fn request_records(&self) {
        self.wake_records("records_asked");
    }

    /// A volume's row may have been made: a folder was added (its root's volume), or a walk changed the catalog (a mount
    /// below a library folder is walked onto its own volume). The records worker loads the rows again and writes the names
    /// of the mounted volumes that now have one; a volume with no row is not retried on a timer (`names_due`), so this
    /// wake is what names it.
    pub fn volume_rows_changed(&self) {
        self.wake_records("volume_rows");
    }

    fn wake_records(&self, by: &'static str) {
        if let Some(svc) = lock(&self.records_svc).as_ref() {
            svc.wake_by(by);
        }
    }

    /// Asks for the drives to be read again, and returns the ticket that completes when that read has finished.
    pub fn request_read(&self) -> Ticket {
        Ticket(self.shared.hint.ask())
    }

    /// Asks for the drives to be read again, for a caller that does not wait for the read: a change it finds is
    /// announced as any other is ([`MountWatch::subscribe`]).
    pub fn refresh(&self) {
        self.shared.hint.note_refresh();
    }

    /// Waits for `ticket` until `deadline`.
    pub fn wait_for(&self, ticket: Ticket, deadline: Instant) -> Wait {
        self.shared.tickets.wait(ticket, deadline, || self.alive())
    }

    /// The table once the drives have been read, waited for until `deadline` (`None`: for as long as the watch runs), or
    /// until `stopped` says to give up. An unknown table when no read has succeeded by then, and at once when none will (a
    /// fixed holder, or a watch that has stopped).
    pub fn known(&self, deadline: Option<Instant>, stopped: &dyn Fn() -> bool) -> Arc<MountTable> {
        self.wait_known(deadline, stopped);
        self.mounts().table()
    }

    /// [`MountWatch::known`] for a caller that reads the table afterwards itself: it waits the same way, and gives
    /// nothing back.
    pub fn wait_known(&self, deadline: Option<Instant>, stopped: &dyn Fn() -> bool) {
        let mounts = self.mounts();
        self.shared.tickets.wait_until(|| mounts.table().known(), deadline, || self.alive(), stopped);
    }

    /// Whether the mounts worker is running.
    fn alive(&self) -> bool {
        lock(&self.mounts_svc).as_ref().is_some_and(|svc| svc.is_running())
    }

    /// Whether the devices notify this watch of their changes (not a stub, and not a registration that failed).
    pub fn devices_notify(&self) -> bool {
        self.live && !self.shared.devices_down() && lock(&self.shared.watch).is_some()
    }

    /// Calls `listener` after each visible replacement of the table. A listener is called on the worker's thread and must
    /// only hand the work on.
    pub fn add_listener(&self, listener: Listener) {
        lock(&self.shared.listeners).push(listener);
    }

    /// A subscription to each visible replacement of the table (one event per replacement). `None` after `stop`.
    pub fn subscribe(&self) -> Option<Subscription<()>> {
        lock(&self.shared.bus).as_ref().map(|bus| bus.subscribe())
    }

    /// Ends the watch: the source stops reporting, the workers end (within `MOUNT_STOP_WAIT` each), and the bus is
    /// dropped. Idempotent, and callable from the app's shutdown, from `Drop` and from an error path.
    pub fn stop(&self) {
        if self.shared.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        self.shared.tickets.stop();
        {
            let mut cut = lock(&self.shared.gap_cut);
            *cut = true;
            self.shared.gap_signal.notify_all();
        }
        if let Some(watch) = lock(&self.shared.watch).as_mut()
            && let Err(e) = watch.stop()
        {
            tracing::error!(error = %e, "the mounts source did not stop cleanly");
        }
        for slot in [&self.mounts_svc, &self.records_svc] {
            let svc = lock(slot).take();
            if let Some(svc) = svc
                && !svc.stop_within(MOUNT_STOP_WAIT)
            {
                tracing::error!("a mount worker did not end within its stop wait");
            }
        }
        *lock(&self.shared.bus) = None;
    }
}

/// The drives as the catalog's preparation asks for them: waited for only when an old layout's folders must be placed.
impl pg_catalog::DriveSource for MountWatch {
    fn now(&self) -> Arc<MountTable> {
        self.mounts().table()
    }

    fn wait(&self, stopped: &dyn Fn() -> bool) -> Arc<MountTable> {
        self.known(Some(Instant::now() + DRIVES_WAIT), stopped)
    }
}

impl Drop for MountWatch {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The source of a system with no device notifications (step 7 gives the platforms theirs): its registration is
/// `Unsupported`, which posts nothing, and the drives are read when asked for.
pub struct NoNotifications;

impl MountSource for NoNotifications {
    fn watch(&self, _sink: Sink) -> io::Result<Box<dyn Watching>> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, AtomicUsize};

    use pg_model::meter::Counter;
    use pg_platform::mounts::{EventKind, Held, Holds, Listed};

    use super::*;

    fn key(n: u8) -> ReadKey {
        ReadKey::volume_guid(&format!(r"\\?\Volume{{{n}}}\"))
    }

    fn event(n: Option<u8>) -> Event {
        Event { kind: pg_platform::mounts::EventKind::Arrival, key: n.map(key) }
    }

    #[test]
    fn a_hint_unions_its_keys_and_sets_the_reason_of_each_event() {
        let hint = Hint::default();
        hint.note(event(Some(1)));
        hint.note(event(Some(1)));
        hint.note(event(None));
        let (requested, keys, reasons) = hint.take();
        assert_eq!((requested, keys.len(), reasons), (0, 1, RELIST), "one key, one reason, no ticket asked");
        assert_eq!(hint.take(), (0, BTreeSet::new(), 0), "the take clears it");
    }

    #[test]
    fn a_failed_read_merges_back_what_it_was_given() {
        let hint = Hint::default();
        hint.note(event(Some(2)));
        let (_, keys, reasons) = hint.take();
        hint.note(event(Some(3)));
        hint.merge_back(keys, reasons);
        let (_, keys, reasons) = hint.take();
        assert_eq!(keys, BTreeSet::from([key(2), key(3)]), "the old key and the new one are both owed");
        assert_eq!(reasons, RELIST);
    }

    #[test]
    fn a_request_is_counted_and_its_reason_taken_together() {
        let hint = Hint::default();
        assert_eq!(hint.ask(), 1);
        assert_eq!(hint.ask(), 2);
        let (requested, _, reasons) = hint.take();
        assert_eq!((requested, reasons), (2, RELIST), "both tickets are covered by the take that takes the reason");
        assert_eq!(hint.ask(), 3, "a request after the take is the next ticket");
        assert_eq!(hint.take().0, 3);
    }

    #[test]
    fn a_ticket_reports_the_completion_that_covers_it() {
        let tickets = Tickets::default();
        tickets.complete(2, true);
        tickets.complete(3, false);
        let done = lock(&tickets.done);
        assert_eq!(Tickets::outcome(&done, 1), Some(Wait::Read));
        assert_eq!(Tickets::outcome(&done, 2), Some(Wait::Read));
        assert_eq!(Tickets::outcome(&done, 3), Some(Wait::Failed), "the failed read covers ticket 3");
        assert_eq!(Tickets::outcome(&done, 4), None, "not covered yet");
    }

    #[test]
    fn a_stopped_watch_reports_stopped_for_a_ticket_it_never_completes() {
        let tickets = Tickets::default();
        tickets.stop();
        let ticket = Ticket(1);
        assert_eq!(tickets.wait(ticket, Instant::now() + Duration::from_secs(5), || true), Wait::Stopped);
    }

    #[test]
    fn a_wait_ends_at_its_deadline_with_nothing_done() {
        let tickets = Tickets::default();
        let started = Instant::now();
        let out = tickets.wait(Ticket(1), started + Duration::from_millis(150), || true);
        assert_eq!(out, Wait::Timeout);
        assert!(started.elapsed() >= Duration::from_millis(150));
    }

    #[test]
    fn a_fixed_watch_never_waits_for_a_read() {
        let mounts = Mounts::fixed(MountTable::empty(pg_platform::native::PATH_RULES));
        let watch = MountWatch::fixed(mounts);
        let ticket = watch.request_read();
        assert_eq!(watch.wait_for(ticket, Instant::now() + Duration::from_secs(5)), Wait::Stopped);
        assert!(watch.subscribe().is_none(), "no bus after its stop");
    }

    #[test]
    fn the_overlay_names_an_offline_volume_and_marks_an_unready_one_unavailable() {
        let rules = pg_platform::native::PATH_RULES;
        let row = |id, serial, label: &str, guid: &str| VolumeRecord {
            id,
            serial,
            label: label.to_string(),
            guid_path: guid.to_string(),
        };
        let records = VolumeRecords::new(vec![row(1, 7, "Photos", r"\\?\Volume{a}\"), row(2, 9, "", "")]);
        let raw = MountTable::empty(rules).with_unready(vec![pg_platform::mounts::Unready {
            guid_path: r"\\?\VOLUME{A}\".to_string(),
            points: Vec::new(),
        }]);
        let table = overlay(&raw, &records);
        assert_eq!(table.status_of(7), pg_platform::mounts::Status::Unavailable, "the unready GUID is the record's");
        assert_eq!(table.volume_name(7), "Photos", "the record's label names it");
        assert_eq!(records.serial_of_id(2), Some(9));
        assert_eq!(records.serial_of_guid(""), None, "an empty GUID names no volume");
    }

    #[test]
    fn two_records_with_one_label_are_told_apart_by_their_serials() {
        let rules = pg_platform::native::PATH_RULES;
        let row =
            |id, serial, label: &str| VolumeRecord { id, serial, label: label.to_string(), guid_path: String::new() };
        // Serials 7 and 0x1234_5678 share a label: each name ends in its serial's last four hex digits.
        let records = VolumeRecords::new(vec![row(1, 7, "Photos"), row(2, 0x1234_5678, "Photos"), row(3, 9, "Backup")]);
        let table = overlay(&MountTable::empty(rules), &records);
        assert_eq!(table.volume_name(7), "Photos 0007");
        assert_eq!(table.volume_name(0x1234_5678), "Photos 5678");
        assert_eq!(table.volume_name(9), "Backup", "a label that is alone keeps its name");
    }

    // A mounted volume the catalog has no row for has no name due, so the pass takes no write for it and owes nothing; a
    // row that differs from the drive is due, and one that matches it (or a drive that gave nothing) is not.
    #[test]
    fn a_mounted_volume_with_no_row_has_no_name_due_and_a_row_that_differs_has() {
        let rules = pg_platform::native::PATH_RULES;
        // Each mount at its own point (a mount with none is not mounted): `Q:`.. on Windows, `/q`.. elsewhere.
        let mount = |volume: u64, label: &str, guid: &str| {
            let letter = char::from(b'p' + u8::try_from(volume).unwrap());
            let at = if cfg!(windows) { format!("{letter}:") } else { format!("/{letter}") };
            pg_platform::mounts::Mount {
                volume,
                label: label.to_string(),
                guid_path: guid.to_string(),
                points: vec![pg_platform::mounts::MountPoint::whole(rules.parse(&at).unwrap())],
            }
        };
        let row = |id, serial, label: &str, guid: &str| VolumeRecord {
            id,
            serial,
            label: label.to_string(),
            guid_path: guid.to_string(),
        };
        let table = MountTable::new(
            rules,
            vec![
                mount(5, "No row", r"\\?\Volume{5}\"),
                mount(7, "Photos", r"\\?\Volume{7}\"),
                mount(8, "Same", r"\\?\Volume{8}\"),
                mount(9, "", ""),
            ],
        );
        let records = VolumeRecords::new(vec![
            row(1, 7, "Old", r"\\?\Volume{7}\"),
            row(2, 8, "Same", r"\\?\Volume{8}\"),
            row(3, 9, "Kept", r"\\?\Volume{9}\"),
        ]);
        let due = names_due(&table, &records);
        assert_eq!(due, vec![(7, Some("Photos"), r"\\?\Volume{7}\")], "only the row that differs is due");
        assert!(
            names_due(&table, &VolumeRecords::default()).is_empty(),
            "with no rows at all nothing is due, so nothing is written or owed"
        );
    }

    /// A source whose sink the test holds: the test reports events through it.
    struct Fake {
        sink: Arc<Mutex<Option<Sink>>>,
        registration: Option<io::ErrorKind>,
    }

    impl MountSource for Fake {
        fn watch(&self, sink: Sink) -> io::Result<Box<dyn Watching>> {
            match self.registration {
                Some(kind) => Err(io::Error::from(kind)),
                None => {
                    *lock(&self.sink) = Some(sink);
                    Ok(Box::new(FakeWatch))
                }
            }
        }
    }

    struct FakeWatch;

    impl Watching for FakeWatch {
        fn stop(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn degraded(&self) -> bool {
            false
        }
    }

    fn guid_of(n: u64) -> String {
        format!(r"\\?\Volume{{{n}}}\")
    }

    fn listed_volume(n: u64) -> Listed {
        Listed {
            guid_path: guid_of(n),
            points: vec![pg_platform::mounts::MountPoint::whole(
                pg_model::rules::PathRules::Windows
                    .parse(&format!(r"{}:", char::from(b'C' + u8::try_from(n).unwrap())))
                    .unwrap(),
            )],
            key: ReadKey::volume_guid(&guid_of(n)),
            device: None,
            fstype: String::new(),
            preset: None,
        }
    }

    /// A reader of volumes `1..=count`, counting its listings and failing while `fail` is set.
    fn reader_of(count: u64, listings: Arc<Counter>, fail: Arc<AtomicBool>) -> SystemReader {
        let listing: pg_platform::mounts::Listing = Arc::new(move || {
            listings.add(1);
            if fail.load(Ordering::SeqCst) {
                return Err(io::Error::other("the drive list is unreadable"));
            }
            Ok((1..=count).map(listed_volume).collect())
        });
        let identify: pg_platform::mounts::Identify = Arc::new(|l: &Listed| {
            let volume: u64 =
                l.guid_path.trim_start_matches(r"\\?\Volume{").trim_end_matches("}\\").parse().unwrap_or(0);
            Ok(pg_platform::mounts::Probe::Identified(pg_platform::mounts::Identity {
                volume,
                device: None,
                label: Some(format!("v{volume}")),
            }))
        });
        SystemReader::new(listing, identify).with_deadline(BACKSTOP)
    }

    fn report(sink: &Arc<Mutex<Option<Sink>>>, kind: EventKind) {
        let sink = lock(sink).clone().expect("the source is registered");
        sink(Event { kind, key: None });
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }

    /// A started watch whose first read has finished.
    fn started(source: Box<dyn MountSource>, reader: SystemReader) -> MountWatch {
        let (watch, _) = MountWatch::start(source, reader);
        assert!(watch.known(Some(soon()), &|| false).known(), "the first read finishes");
        watch
    }

    /// What every volume of the tests is: its number, taken from its GUID path.
    fn identity_of(l: &Listed) -> pg_platform::mounts::Probe {
        let volume = l.guid_path.trim_start_matches(r"\\?\Volume{").trim_end_matches("}\\").parse().unwrap_or(0);
        pg_platform::mounts::Probe::Identified(pg_platform::mounts::Identity { volume, device: None, label: None })
    }

    /// A read's deadline where no test means a read to expire by the clock.
    const BACKSTOP: Duration = Duration::from_secs(60);

    /// A reader whose reads expire once everything they wait for is held in `holds`.
    fn held_reader(
        listing: pg_platform::mounts::Listing,
        identify: pg_platform::mounts::Identify,
        holds: &Arc<Holds>,
    ) -> SystemReader {
        SystemReader::new(listing, identify).with_deadline(BACKSTOP).with_expiry(holds.expiry())
    }

    fn said_unreadable(watch: &MountWatch) -> bool {
        lock(&watch.shared.pending)
            .iter()
            .any(|n| matches!(n, Note::Post(Notice::MountsUnreadable { fault: MountsFault::ReadFailed })))
    }

    fn cleared(watch: &MountWatch) -> bool {
        lock(&watch.shared.pending).iter().any(|n| matches!(n, Note::Resolve(Trigger::Op(Op::Mounts))))
    }

    // A listing that does not come in time holds up nothing: the watch starts, the table stays unknown past the read's
    // deadline, and the late listing brings its volume online by itself, with no event and no request.
    #[test]
    fn a_late_listing_brings_its_drives_online() {
        let holds = Arc::new(Holds::default());
        let held = Arc::clone(&holds);
        let listing: pg_platform::mounts::Listing = Arc::new(move || {
            held.hold(Held::Listing);
            Ok(vec![listed_volume(1)])
        });
        let reader = held_reader(listing, Arc::new(|l: &Listed| Ok(identity_of(l))), &holds);
        let (watch, _) = MountWatch::start(Box::new(NoNotifications), reader);
        pg_testkit::wait_until(Duration::from_secs(60), || "the late read to be said", || said_unreadable(&watch));
        assert!(!watch.mounts().table().known(), "not read yet");
        holds.release(Held::Listing);
        let table = watch.known(Some(soon()), &|| false);
        assert_eq!(table.status_of(1), Status::Online);
        pg_testkit::wait_until(Duration::from_secs(60), || "the notice to be cleared", || cleared(&watch));
        watch.stop();
    }

    // A late identity rebuilds the table from the listing kept while a later listing hangs. That rebuild is not a
    // recovery: the warning stays until a listing is read.
    #[test]
    fn a_rebuild_does_not_clear_the_warning_while_a_listing_hangs() {
        let holds = Arc::new(Holds::default());
        let held = Arc::clone(&holds);
        let listings = AtomicUsize::new(0);
        let listing: pg_platform::mounts::Listing = Arc::new(move || {
            if listings.fetch_add(1, Ordering::SeqCst) == 1 {
                held.hold(Held::Listing);
                return Err(io::Error::other("the drive list is unreadable"));
            }
            Ok(vec![listed_volume(1)])
        });
        let held = Arc::clone(&holds);
        let volume = Held::Identity(listed_volume(1).key);
        let asked = volume.clone();
        let identify: pg_platform::mounts::Identify = Arc::new(move |l: &Listed| {
            held.hold(asked.clone());
            Ok(identity_of(l))
        });
        let watch = started(Box::new(NoNotifications), held_reader(listing, identify, &holds));
        assert_eq!(watch.wait_for(watch.request_read(), soon()), Wait::Failed);
        assert!(said_unreadable(&watch));
        holds.release(volume);
        pg_testkit::wait_until(
            Duration::from_secs(60),
            || "the volume to come online",
            || watch.mounts().table().status_of(1) == Status::Online,
        );
        assert!(!cleared(&watch), "the drives are still not listed");
        holds.release(Held::Listing);
        pg_testkit::wait_until(
            Duration::from_secs(60),
            || "a listing to succeed",
            || watch.wait_for(watch.request_read(), soon()) == Wait::Read,
        );
        assert!(cleared(&watch));
        watch.stop();
    }

    // An identity that does not come in time leaves its volume unready in a table that is known, and brings it online when it
    // comes.
    #[test]
    fn a_late_identity_brings_its_drive_online() {
        let holds = Arc::new(Holds::default());
        let held = Arc::clone(&holds);
        let volume = Held::Identity(listed_volume(1).key);
        let asked = volume.clone();
        let identify: pg_platform::mounts::Identify = Arc::new(move |l: &Listed| {
            held.hold(asked.clone());
            Ok(identity_of(l))
        });
        let reader = held_reader(Arc::new(|| Ok(vec![listed_volume(1)])), identify, &holds);
        let watch = started(Box::new(NoNotifications), reader);
        assert_eq!(watch.mounts().table().unready().len(), 1);
        holds.release(volume);
        pg_testkit::wait_until(
            Duration::from_secs(10),
            || "the volume to come online",
            || watch.mounts().table().status_of(1) == Status::Online,
        );
        watch.stop();
    }

    // A wait for the drives ends when it is given up, and a watch that has stopped is not waited for.
    #[test]
    fn a_wait_for_the_drives_can_be_given_up() {
        let holds = Arc::new(Holds::default());
        let held = Arc::clone(&holds);
        let listing: pg_platform::mounts::Listing = Arc::new(move || {
            held.hold(Held::Listing);
            Ok(Vec::new())
        });
        let reader = held_reader(listing, Arc::new(|l: &Listed| Ok(identity_of(l))), &holds);
        let (watch, _) = MountWatch::start(Box::new(NoNotifications), reader);
        let began = Instant::now();
        let asked = AtomicUsize::new(0);
        let table = watch.known(None, &|| asked.fetch_add(1, Ordering::SeqCst) > 1);
        assert!(!table.known());
        watch.stop();
        assert!(!watch.known(None, &|| false).known());
        assert!(began.elapsed() < BACKSTOP, "neither waited for the read's deadline");
        holds.release(Held::Listing);
    }

    #[test]
    fn a_started_watch_reads_once_and_a_ticket_is_answered_by_a_read_after_it() {
        let slot = Arc::new(Mutex::new(None));
        let listings = Arc::new(Counter::new());
        let fail = Arc::new(AtomicBool::new(false));
        let reader = reader_of(2, Arc::clone(&listings), fail);
        let (watch, registration) = MountWatch::start(Box::new(Fake { sink: slot, registration: None }), reader);
        assert!(registration.is_none());
        assert_eq!(watch.known(Some(soon()), &|| false).mounts().len(), 2, "the worker's first read");
        assert_eq!(listings.get(), 1, "the start's one read");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(listings.get(), 1, "nothing asks for a read, so none is made");
        let ticket = watch.request_read();
        assert_eq!(watch.wait_for(ticket, soon()), Wait::Read);
        assert_eq!(listings.get(), 2, "the ticket made one read");
        watch.stop();
    }

    #[test]
    fn a_burst_of_events_is_one_or_two_reads_and_the_last_event_is_read() {
        let slot = Arc::new(Mutex::new(None));
        let listings = Arc::new(Counter::new());
        let reader = reader_of(1, Arc::clone(&listings), Arc::new(AtomicBool::new(false)));
        let watch = started(Box::new(Fake { sink: Arc::clone(&slot), registration: None }), reader);
        let before = listings.get();
        for _ in 0..5 {
            report(&slot, EventKind::Arrival);
        }
        let ticket = watch.request_read();
        assert_eq!(watch.wait_for(ticket, soon()), Wait::Read);
        std::thread::sleep(Duration::from_millis(400));
        let reads = listings.get() - before;
        assert!((1..=3).contains(&reads), "a burst is read once or twice (the gap), not per event: {reads}");
        watch.stop();
    }

    #[test]
    fn a_failed_read_gives_the_ticket_failed_and_keeps_one_notice_until_a_read_succeeds() {
        let slot = Arc::new(Mutex::new(None));
        let listings = Arc::new(Counter::new());
        let fail = Arc::new(AtomicBool::new(false));
        let reader = reader_of(1, Arc::clone(&listings), Arc::clone(&fail));
        let watch = started(Box::new(Fake { sink: slot, registration: None }), reader);
        fail.store(true, Ordering::SeqCst);
        let ticket = watch.request_read();
        assert_eq!(watch.wait_for(ticket, soon()), Wait::Failed);
        let kept = lock(&watch.shared.pending).len();
        assert_eq!(kept, 1, "the failure is posted once");
        let ticket = watch.request_read();
        assert_eq!(watch.wait_for(ticket, soon()), Wait::Failed);
        assert_eq!(lock(&watch.shared.pending).len(), 1, "a second failure of the same streak posts nothing more");
        fail.store(false, Ordering::SeqCst);
        // The retry after the backoff (or the next request) reads the drives: the table is replaced and the notice cleared.
        let ticket = watch.request_read();
        assert_eq!(watch.wait_for(ticket, soon()), Wait::Read);
        assert!(
            lock(&watch.shared.pending).iter().any(|n| matches!(n, Note::Resolve(Trigger::Op(Op::Mounts)))),
            "the next success clears it"
        );
        watch.stop();
    }

    fn mounted_at(volume: u64, drive: &str) -> pg_platform::mounts::Mount {
        pg_platform::mounts::Mount {
            volume,
            label: String::new(),
            guid_path: String::new(),
            points: vec![pg_platform::mounts::MountPoint::whole(
                pg_model::rules::PathRules::Windows.parse(drive).unwrap(),
            )],
        }
    }

    fn record(id: i64, serial: u64, label: &str) -> VolumeRecord {
        VolumeRecord { id, serial, label: label.to_string(), guid_path: String::new() }
    }

    #[test]
    fn the_legend_says_each_volume_by_its_mount_its_records_and_its_read() {
        let rules = pg_model::rules::PathRules::Windows;
        let records =
            Arc::new(VolumeRecords::new(vec![record(1, 7, "Photos"), record(2, 9, "Backup"), record(4, 11, "Locked")]));
        let names: BTreeMap<u64, String> = std::iter::once((9, "Backup".to_string())).collect();
        let unavailable: BTreeSet<u64> = std::iter::once(11).collect();
        let table = MountTable::new(rules, vec![mounted_at(7, "D:")]).with_overlay(&unavailable, &names);
        let legend = Legend::of(&Snapshot { table: Arc::new(table), records });
        assert_eq!(legend.state(1), VolumeState::Online);
        assert_eq!(legend.state(2), VolumeState::Offline);
        assert_eq!(legend.name(2), Some("Backup"));
        assert_eq!(legend.name(1), None, "an online volume has no name in the legend");
        assert_eq!(legend.state(4), VolumeState::Unavailable);
        assert_eq!(legend.state(3), VolumeState::Online, "an id the records lack reads online");
        assert_eq!(legend.states().len(), 5, "one entry per id up to the largest");
    }

    #[test]
    fn an_unknown_table_gives_an_unread_legend_and_a_replug_changes_the_next_one() {
        let rules = pg_model::rules::PathRules::Windows;
        let records = Arc::new(VolumeRecords::new(vec![record(1, 7, "Photos"), record(2, 9, "Backup")]));
        let unknown =
            Legend::of(&Snapshot { table: Arc::new(MountTable::unknown(rules)), records: Arc::clone(&records) });
        assert_eq!(unknown.state(2), VolumeState::Unread, "before the first read nothing is known of a volume");
        assert_eq!(unknown.name(2), None);
        assert_eq!(unknown.state(0), VolumeState::Online, "an id the records lack reads online");

        let away = Arc::new(MountTable::new(rules, vec![mounted_at(7, "D:")]));
        let back = Arc::new(MountTable::new(rules, vec![mounted_at(7, "D:"), mounted_at(9, "E:")]));
        let before = Legend::of(&Snapshot { table: away, records: Arc::clone(&records) });
        let after = Legend::of(&Snapshot { table: back, records: Arc::clone(&records) });
        assert_eq!(before.state(2), VolumeState::Offline);
        assert_eq!(after.state(2), VolumeState::Online, "the drive came back: the next legend says so");
        assert_ne!(before, after);
    }

    #[test]
    fn an_unsupported_source_posts_nothing_and_a_failed_registration_is_said() {
        let reader = reader_of(0, Arc::new(Counter::new()), Arc::new(AtomicBool::new(false)));
        let (stub, registration) = MountWatch::start(Box::new(NoNotifications), reader);
        assert_eq!(registration.map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
        assert!(lock(&stub.shared.pending).is_empty(), "an unsupported source is not a failure to show");
        assert!(!stub.devices_notify());
        stub.stop();

        let reader = reader_of(0, Arc::new(Counter::new()), Arc::new(AtomicBool::new(false)));
        let failing = Fake { sink: Arc::new(Mutex::new(None)), registration: Some(io::ErrorKind::PermissionDenied) };
        let (watch, registration) = MountWatch::start(Box::new(failing), reader);
        assert_eq!(registration.map(|e| e.kind()), Some(io::ErrorKind::PermissionDenied));
        assert!(
            matches!(
                lock(&watch.shared.pending).first(),
                Some(Note::Post(Notice::MountsUnreadable { fault: MountsFault::DevicesUnavailable }))
            ),
            "a failed registration is posted as the devices being unavailable"
        );
        assert!(!watch.devices_notify());
        watch.stop();
    }

    #[test]
    fn stop_is_idempotent_ends_the_subscriptions_and_releases_a_waiting_ticket() {
        let slot = Arc::new(Mutex::new(None));
        let reader = reader_of(1, Arc::new(Counter::new()), Arc::new(AtomicBool::new(false)));
        let (watch, _) = MountWatch::start(Box::new(Fake { sink: slot, registration: None }), reader);
        assert!(watch.subscribe().is_some(), "a running watch has a bus");
        let started = Instant::now();
        watch.stop();
        watch.stop();
        assert!(started.elapsed() < MOUNT_STOP_WAIT, "stop ends the workers within the stop wait");
        assert!(watch.subscribe().is_none(), "no subscription after stop");
        let ticket = watch.request_read();
        assert_eq!(watch.wait_for(ticket, soon()), Wait::Stopped);
    }

    #[test]
    fn a_hung_identity_read_does_not_hold_up_the_stop() {
        let slot = Arc::new(Mutex::new(None));
        let (release, held) = pg_testkit::gate();
        let listing: pg_platform::mounts::Listing = Arc::new(|| Ok(vec![listed_volume(1)]));
        let identify: pg_platform::mounts::Identify = Arc::new(move |_: &Listed| {
            // The identity read hangs until the test lets it go, which it does only after the stop.
            held.wait();
            Ok(pg_platform::mounts::Probe::Identified(pg_platform::mounts::Identity {
                volume: 1,
                device: None,
                label: None,
            }))
        });
        let reader = SystemReader::new(listing, identify).with_deadline(Duration::from_millis(100));
        let (watch, _) = MountWatch::start(Box::new(Fake { sink: slot, registration: None }), reader);
        release.reached(1);
        let started = Instant::now();
        watch.stop();
        assert!(started.elapsed() < MOUNT_STOP_WAIT, "a hung read ends at its deadline, not the stop's");
        release.open();
    }

    /// A source whose first registration fails and whose later ones succeed; it counts the registrations asked for.
    struct Retrying {
        sink: Arc<Mutex<Option<Sink>>>,
        asked: Arc<AtomicUsize>,
    }

    impl MountSource for Retrying {
        fn watch(&self, sink: Sink) -> io::Result<Box<dyn Watching>> {
            if self.asked.fetch_add(1, Ordering::SeqCst) == 0 {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            *lock(&self.sink) = Some(sink);
            Ok(Box::new(FakeWatch))
        }
    }

    #[test]
    fn a_registration_that_fails_then_succeeds_clears_the_devices_notice() {
        let sink = Arc::new(Mutex::new(None));
        let asked = Arc::new(AtomicUsize::new(0));
        let source = Retrying { sink: Arc::clone(&sink), asked: Arc::clone(&asked) };
        let reader = reader_of(1, Arc::new(Counter::new()), Arc::new(AtomicBool::new(false)));
        let (watch, registration) = MountWatch::start(Box::new(source), reader);
        assert_eq!(registration.map(|e| e.kind()), Some(io::ErrorKind::PermissionDenied));
        assert!(!watch.devices_notify());
        assert!(
            lock(&watch.shared.pending)
                .iter()
                .any(|n| matches!(n, Note::Post(Notice::MountsUnreadable { fault: MountsFault::DevicesUnavailable }))),
            "the failed registration is posted"
        );
        // The next read registers again (the retry is due on the backoff, and a read does not wait for it).
        let ticket = watch.request_read();
        assert_eq!(watch.wait_for(ticket, soon()), Wait::Read);
        assert_eq!(asked.load(Ordering::SeqCst), 2, "the read tried the registration again, and it succeeded");
        assert!(watch.devices_notify(), "the devices notify once the registration has succeeded");
        assert!(
            lock(&watch.shared.pending).iter().any(|n| matches!(n, Note::Resolve(Trigger::Op(Op::Mounts)))),
            "the success clears the devices notice"
        );
        // The events of the source it registered reach the watch.
        report(&sink, EventKind::Arrival);
        watch.stop();
    }

    /// A reader of volumes `1..=count`, where `count` is read at each listing, so a test changes the table by changing it.
    fn counting_reader(count: Arc<AtomicU64>) -> SystemReader {
        let listing: pg_platform::mounts::Listing =
            Arc::new(move || Ok((1..=count.load(Ordering::SeqCst)).map(listed_volume).collect()));
        let identify: pg_platform::mounts::Identify = Arc::new(|l: &Listed| {
            let volume: u64 =
                l.guid_path.trim_start_matches(r"\\?\Volume{").trim_end_matches("}\\").parse().unwrap_or(0);
            Ok(pg_platform::mounts::Probe::Identified(pg_platform::mounts::Identity {
                volume,
                device: None,
                label: Some(format!("v{volume}")),
            }))
        });
        SystemReader::new(listing, identify).with_deadline(BACKSTOP)
    }

    #[test]
    fn a_listener_that_calls_back_into_the_watch_does_not_deadlock() {
        let count = Arc::new(AtomicU64::new(1));
        let watch = started(Box::new(NoNotifications), counting_reader(Arc::clone(&count)));
        // The listener holds the watch weakly, as the app's does, so it can call the watch's methods on the worker's thread.
        let watch = Arc::new(watch);
        let calls = Arc::new(Counter::new());
        let back = Arc::downgrade(&watch);
        let counted = Arc::clone(&calls);
        // What each call of the listener answered: the legend, the serial, the ticket of its nested read, and whether it
        // subscribed.
        type Answer = (Legend, Option<u64>, Ticket, bool);
        let answers: Arc<Mutex<Vec<Answer>>> = Arc::default();
        let answered = Arc::clone(&answers);
        watch.add_listener(Arc::new(move || {
            if let Some(watch) = back.upgrade() {
                let snapshot = watch.snapshot();
                let answer: Answer =
                    (Legend::of(&snapshot), watch.serial_of(1), watch.request_read(), watch.subscribe().is_some());
                answered.lock().unwrap().push(answer);
            }
            counted.add(1);
        }));
        // A second volume: the table changes, so the listener is called on the worker's thread.
        count.store(2, Ordering::SeqCst);
        let ticket = watch.request_read();
        assert_eq!(watch.wait_for(ticket, soon()), Wait::Read);
        pg_testkit::wait_until(Duration::from_secs(10), || "the listener to return", || calls.get() > 0);
        // The nested read the listener asked for is answered, and its subscription was made (the watch is not stopped).
        let answer = answers.lock().unwrap()[0].clone();
        assert!(answer.3, "a running watch subscribes");
        assert_eq!(watch.wait_for(answer.2, soon()), Wait::Read);
        watch.stop();
    }
}
