//! The reader of the system's volumes. A volume's identity is read once per volume instance and cached under its
//! [`ReadKey`]. A read takes the listing (a fresh one, or the last one kept) and identifies only what it must: a cache miss,
//! the keys an event named, or an unready entry whose backoff came due ([`SystemReader::due`]). Identity reads run on
//! detached threads, one outstanding per key, so one hung mount does not hold up the others. One deadline covers the whole
//! read, its listing and its identities. A read that outlives it is answered without that volume (or fails, when the listing
//! is what is late), and the late answer is kept: it is written to the cache, or becomes the last listing, and wakes the
//! hooks registered with [`SystemReader::on_late`]. A read from the kept listing then has it.
//!
//! Each answer has one owner: the read that waits for it takes it, or (once the read has stopped taking answers) the
//! hooks are called. The two are one step under the read's [`Handoff`] lock, so an answer is never both, or neither.
//!
//! Detached threads cannot be scoped (a scope joins its threads, and a hung one would hold the read): they are `'static`
//! closures, and what they write is shared through an `Arc<ReaderShared>`.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use pg_model::rules::Path as RulePath;

use crate::backoff::Backoff;

use super::label::display_label;
use super::points::{Identity, Listed, Probe, Refusal};
use super::source::ReadKey;
use super::table::{Mount, MountTable, Unready};

/// The identity read of one listed mount. It runs on a detached thread, so it may block (a hung mount).
pub type Identify = Arc<dyn Fn(&Listed) -> io::Result<Probe> + Send + Sync>;

/// The system's mounts, as they are listed now.
pub type Listing = Arc<dyn Fn() -> io::Result<Vec<Listed>> + Send + Sync>;

/// What a read waits for when it asks its [`Expiry`] how long to go on.
#[derive(Clone, Copy, Debug)]
pub enum Waiting<'a> {
    /// The listing of the mounts.
    Listing,
    /// The identity reads of these keys.
    Identities(&'a BTreeSet<ReadKey>),
}

/// Whether a read goes on waiting: given the read's deadline and what it waits for, how long to wait for the next answer
/// before asking again, or `None` to stop. A reader reads the clock (`time_left`); a test decides by what it holds.
pub type Expiry = Arc<dyn Fn(Instant, Waiting<'_>) -> Option<Duration> + Send + Sync>;

/// The time left until `until`, `None` once it has passed.
fn time_left(until: Instant) -> Option<Duration> {
    let left = until.saturating_duration_since(Instant::now());
    (!left.is_zero()).then_some(left)
}

/// Why a read gave no table.
#[derive(Debug)]
pub enum ReadError {
    /// The listing did not answer in time. The hooks are called when it does.
    Late,
    /// An earlier listing still runs, past its own read. The hooks are called when it answers.
    Busy,
    /// The mounts could not be listed (a late listing's failure is told by one read, and by that one only).
    Failed(io::Error),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Late => f.write_str("the mounts were not listed in time"),
            ReadError::Busy => f.write_str("a listing of the mounts is still running"),
            ReadError::Failed(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<ReadError> for io::Error {
    fn from(error: ReadError) -> io::Error {
        match error {
            ReadError::Late => io::Error::new(io::ErrorKind::TimedOut, error),
            ReadError::Busy => io::Error::new(io::ErrorKind::WouldBlock, error),
            ReadError::Failed(e) => e,
        }
    }
}

/// How long a read waits, for its listing and its identities together. An answer after it is kept (see the module docs).
pub const DEADLINE: Duration = Duration::from_secs(5);

/// When a volume whose identity could not be read is tried again: after 5 s, then twice as long each time, up to 15
/// minutes. A drive that comes, or takes a medium, is an event of its own, so this is for one that was slow to be ready;
/// a locked drive or an empty card reader stays unready, and is not worth asking every minute.
const UNREADY_RETRY: Backoff = Backoff::new(Duration::from_secs(5), Duration::from_secs(15 * 60));

/// The most detached threads alive at once (identity reads and listings). A volume over it is unready for that read.
pub const CEILING: usize = 32;

/// One cached answer for a volume instance.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    /// Identified: its serial and device, and the label.
    Ready(Identity),
    /// Listed, but with no identity of its own (a [`Probe::NoIdentity`]).
    Refused,
    /// Not a volume (a [`Probe::Skipped`]).
    Skipped,
    /// The identity read failed, or has not been answered: its mounts are unready until a read of the key succeeds.
    Unready,
}

/// The listings of the mounts: the one running, and what the ended ones left.
#[derive(Default)]
struct Listings {
    /// A listing runs: at most one.
    running: bool,
    /// The latest listing that was read.
    kept: Option<Arc<[Listed]>>,
    /// Whether the latest listing to end failed: the kept one is then older than what the system has.
    failed: bool,
    /// Why a late listing failed, until a read is told, or a newer listing ends. The read its hook asks for must not pass
    /// for one of a fresh listing.
    untold: Option<io::Error>,
}

/// The sending end of one read's answers, until the read stops taking them.
struct Handoff<T>(Mutex<Option<Sender<T>>>);

impl<T> Handoff<T> {
    /// A read's handoff, and where its answers arrive.
    fn open() -> (Arc<Handoff<T>>, Receiver<T>) {
        let (tx, rx) = mpsc::channel();
        (Arc::new(Handoff(Mutex::new(Some(tx)))), rx)
    }

    /// Gives `answer` to the read; `false` when the read takes no more, and the answer is late.
    fn offer(&self, answer: T) -> bool {
        lock(&self.0).as_ref().is_some_and(|tx| tx.send(answer).is_ok())
    }

    /// Ends the taking. What was offered before is still to be received; what comes after is late.
    fn close(&self) {
        drop(lock(&self.0).take());
    }
}

/// State the reader's threads share with the reader. Every lock is taken in this order where two are held: `inflight`,
/// then `redo`; `listings`, then a listing's handoff.
#[derive(Default)]
struct ReaderShared {
    cache: Mutex<BTreeMap<ReadKey, Entry>>,
    /// Bumped on each eviction: a read that started before it does not write its answer (the volume may have changed).
    epoch: AtomicU64,
    /// The keys with an identity read outstanding. Eviction does not clear it: a hung read holds its key until it returns.
    inflight: Mutex<BTreeSet<ReadKey>>,
    /// The keys asked for while their read was outstanding: that read runs again when it returns.
    redo: Mutex<BTreeSet<ReadKey>>,
    /// The failures of unready keys: how many in a row, and when the next retry is due.
    retries: Mutex<BTreeMap<ReadKey, (u32, Instant)>>,
    /// Detached threads alive now (identity reads and listings), against [`CEILING`].
    outstanding: AtomicUsize,
    listings: Mutex<Listings>,
    /// The hooks a late answer calls.
    wake: Mutex<Vec<Weak<dyn Fn() + Send + Sync>>>,
}

impl ReaderShared {
    /// Claims one of the `ceiling` slots for a detached thread, or `false` when all of them are taken.
    fn claim(&self, ceiling: usize) -> bool {
        let mut taken = self.outstanding.load(Ordering::SeqCst);
        loop {
            if taken >= ceiling {
                return false;
            }
            match self.outstanding.compare_exchange_weak(taken, taken + 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return true,
                Err(now) => taken = now,
            }
        }
    }

    /// Gives back a slot that [`ReaderShared::claim`] took. Each release pairs with a claim, so the count before it is
    /// at least one.
    fn release(&self) {
        let before = self.outstanding.fetch_sub(1, Ordering::SeqCst);
        debug_assert!(before > 0, "a slot is released only after it was claimed");
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The reader of the system's volumes (see the module docs). Cheap to clone: the clones share the cache.
#[derive(Clone)]
pub struct SystemReader {
    listing: Listing,
    identify: Identify,
    deadline: Duration,
    expiry: Expiry,
    ceiling: usize,
    shared: Arc<ReaderShared>,
}

impl SystemReader {
    /// A reader over `listing` and `identify`, with the default deadline and ceiling.
    pub fn new(listing: Listing, identify: Identify) -> SystemReader {
        SystemReader {
            listing,
            identify,
            deadline: DEADLINE,
            expiry: Arc::new(|until: Instant, _: Waiting<'_>| time_left(until)),
            ceiling: CEILING,
            shared: Arc::new(ReaderShared::default()),
        }
    }

    /// The same reader with `deadline` for each wait (the clones keep their own cache: build the reader once, then clone).
    #[must_use]
    pub fn with_deadline(mut self, deadline: Duration) -> SystemReader {
        self.deadline = deadline;
        self
    }

    /// The same reader with `expiry` deciding how long each read waits, in place of the clock.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn with_expiry(mut self, expiry: Expiry) -> SystemReader {
        self.expiry = expiry;
        self
    }

    /// The same reader with `ceiling` detached threads at most.
    #[must_use]
    pub fn with_ceiling(mut self, ceiling: usize) -> SystemReader {
        self.ceiling = ceiling;
        self
    }

    /// Registers `hook` to be called when a listing or an identity answer comes after its read returned: a read of the
    /// kept listing is due then. The hook is held weakly: a hook that is dropped is forgotten.
    pub fn on_late(&self, hook: Weak<dyn Fn() + Send + Sync>) {
        lock(&self.shared.wake).push(hook);
    }

    /// Whether the latest listing to end succeeded and none runs now: a read of the kept listing then reads the mounts as
    /// the system last gave them. Otherwise that listing is older than a failure, or than one still awaited.
    pub fn listing_is_current(&self) -> bool {
        let listings = lock(&self.shared.listings);
        !listings.running && !listings.failed
    }

    /// The unready keys whose retry is due at `now`: a read that names them identifies them again. Each is put off by its
    /// next delay, so it is due once, however long its read then takes.
    pub fn due(&self, now: Instant) -> BTreeSet<ReadKey> {
        lock(&self.shared.retries)
            .iter_mut()
            .filter_map(|(key, (failures, at))| {
                (*at <= now).then(|| {
                    *at = now + UNREADY_RETRY.delay(failures.saturating_add(1));
                    key.clone()
                })
            })
            .collect()
    }

    /// When the next of those retries is due; `None` while no volume is unready.
    pub fn next_due(&self) -> Option<Instant> {
        lock(&self.shared.retries).values().map(|(_, at)| *at).min()
    }

    /// The table of the system's volumes now. With `relist`, the listing is read again; without it, the last listing is
    /// used (a late one among them), and it is an error when there is none. The identities of `identify` (the keys an event
    /// named, or whose retry is due) are read again, and a volume not yet in the cache is read too. A volume whose read is
    /// late, or fails, is unready in this table.
    ///
    /// A listing that is late is a [`ReadError::Late`], and one refused because an earlier one still runs a
    /// [`ReadError::Busy`]: either way the hooks are called when the one that runs has answered.
    pub fn read(&self, identify: &BTreeSet<ReadKey>, relist: bool) -> Result<MountTable, ReadError> {
        let until = Instant::now() + self.deadline;
        let listing = if relist { self.list(until)? } else { self.last()? };
        let (handoff, rx) = Handoff::<(ReadKey, Entry)>::open();
        let epoch = self.shared.epoch.load(Ordering::SeqCst);
        let cache = lock(&self.shared.cache).clone();
        let mut settled: BTreeMap<ReadKey, Entry> = BTreeMap::new();
        let mut waiting: BTreeSet<ReadKey> = BTreeSet::new();
        for listed in listing.iter().filter(|l| l.preset.is_none()) {
            let key = &listed.key;
            let cached = cache.get(key).cloned();
            let named = identify.contains(key);
            if !named && cached.is_some() {
                settled.extend([(key.clone(), cached.unwrap_or(Entry::Unready))]);
                continue;
            }
            // A key listed twice is one read, started above.
            if waiting.contains(key) {
                continue;
            }
            // A read from the kept listing asks for what was never asked (a late listing's volumes). One that is being
            // read is left to its answer: that answer wakes the hooks, whose read this may be.
            match self.start(listed, epoch, named || relist, &handoff) {
                Start::Spawned => {
                    waiting.extend([key.clone()]);
                }
                Start::Busy => {
                    // Its read is outstanding: the cached answer serves this read, and the read runs again when it returns.
                    settled.extend([(key.clone(), cached.unwrap_or(Entry::Unready))]);
                }
                Start::Full => {
                    // Not asked for want of a thread: tried again on the backoff, as a failed one is.
                    owe_retry(&self.shared, key);
                    settled.extend([(key.clone(), Entry::Unready)]);
                }
                Start::Failed => {
                    settled.extend([(key.clone(), Entry::Unready)]);
                }
            }
        }
        while !waiting.is_empty() {
            let Some(left) = (self.expiry)(until, Waiting::Identities(&waiting)) else { break };
            match rx.recv_timeout(left) {
                Ok((key, entry)) => {
                    if waiting.remove(&key) {
                        settled.extend([(key, entry)]);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        // An answer offered after this is late: it wakes the hooks. Those offered before are taken here.
        handoff.close();
        drain(&rx, &mut waiting, &mut settled);
        // The volumes whose identity did not come in time are unready in this table, and said (`mounts.unready`): their
        // answers, when they come, are `mounts.late` records and rebuild the table.
        if !waiting.is_empty() {
            let volumes: Vec<String> = listing.iter().filter(|l| waiting.contains(&l.key)).map(shown).collect();
            tracing::info!(
                late = waiting.len(),
                volumes = ?volumes,
                deadline_ms = super::threads::millis(self.deadline),
                "mounts.unready: identity reads ran past the read's deadline; their volumes are unready until they answer"
            );
        }
        for key in waiting {
            settled.extend([(key, Entry::Unready)]);
        }
        // What the listing lacks is forgotten, whichever read brought the listing (a late one is first used by a read of the
        // kept listing).
        let listed_keys: BTreeSet<&ReadKey> = listing.iter().map(|l| &l.key).collect();
        let mut shared_cache = lock(&self.shared.cache);
        let before = shared_cache.len();
        shared_cache.retain(|key, _| listed_keys.contains(key));
        lock(&self.shared.retries).retain(|key, _| listed_keys.contains(key));
        if shared_cache.len() != before {
            // A volume left: the reads in flight for the table before it are not written when they return. Only a read
            // bumps the epoch, and it does so under the cache lock, so this load and store cannot interleave with
            // another.
            let next = self.shared.epoch.load(Ordering::SeqCst) + 1;
            self.shared.epoch.store(next, Ordering::SeqCst);
        }
        drop(shared_cache);
        Ok(self.table(&listing, &settled))
    }

    /// Builds the table of `listing` from the answers of this read.
    fn table(&self, listing: &[Listed], settled: &BTreeMap<ReadKey, Entry>) -> MountTable {
        let rules = crate::native::PATH_RULES;
        let mut mounts: Vec<(Option<u64>, Mount)> = Vec::new();
        let mut refused: Vec<(RulePath, Refusal)> = Vec::new();
        let mut unready: Vec<Unready> = Vec::new();
        for listed in listing {
            let at: Vec<RulePath> = listed.points.iter().map(|p| p.at.clone()).collect();
            if let Some(reason) = &listed.preset {
                refused.extend(at.into_iter().map(|p| (p, *reason)));
                continue;
            }
            match settled.get(&listed.key).cloned().unwrap_or(Entry::Unready) {
                Entry::Ready(identity) => mounts.push((
                    identity.device,
                    Mount {
                        volume: identity.volume,
                        label: identity.label.as_deref().map(display_label).unwrap_or_default(),
                        guid_path: listed.guid_path.clone(),
                        points: listed.points.clone(),
                    },
                )),
                Entry::Refused => refused.extend(at.into_iter().map(|p| (p, Refusal::NoIdentity))),
                Entry::Skipped => {}
                Entry::Unready => unready.push(Unready { guid_path: listed.guid_path.clone(), points: at }),
            }
        }
        // Two devices with one identity (a clone of a disk) are refused, both of them, so the table does not depend on
        // the order the system lists them in. The mounts of one device (a bind mount) are one volume, merged by the table.
        let mut kept = Vec::new();
        for (device, mount) in &mounts {
            let shared = mounts.iter().any(|(other, m)| m.volume == mount.volume && other != device);
            if shared {
                tracing::trace!(volume = mount.volume, "mounts.shared_identity");
                refused.extend(mount.points.iter().map(|p| (p.at.clone(), Refusal::Shared)));
            } else {
                kept.push(mount.clone());
            }
        }
        MountTable::new(rules, kept).with_refused(refused).with_unready(unready)
    }

    /// The listing, read now on a detached thread, waited for `until`. At most one listing is outstanding.
    fn list(&self, until: Instant) -> Result<Arc<[Listed]>, ReadError> {
        {
            let mut listings = lock(&self.shared.listings);
            if listings.running {
                return Err(ReadError::Busy);
            }
            if !self.shared.claim(self.ceiling) {
                let full = io::Error::new(io::ErrorKind::ResourceBusy, "too many reads are still running");
                return Err(ReadError::Failed(full));
            }
            listings.running = true;
        }
        let (handoff, rx) = Handoff::open();
        let listing = Arc::clone(&self.listing);
        let shared = Arc::clone(&self.shared);
        let answers = Arc::clone(&handoff);
        let spawned = thread::Builder::new().name("mounts-listing".into()).spawn(move || {
            super::threads::thread_started("listing the mounts");
            let mut run = ListingRun { shared, handoff: answers, began: Instant::now(), ended: false };
            run.end(listing().map(Arc::<[Listed]>::from));
        });
        if spawned.is_err() {
            lock(&self.shared.listings).running = false;
            self.shared.release();
            return Err(ReadError::Failed(io::Error::other("the listing thread could not start")));
        }
        while let Some(left) = (self.expiry)(until, Waiting::Listing) {
            match rx.recv_timeout(left) {
                Ok(answer) => return answer.map_err(ReadError::Failed),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        // Late: the thread keeps its listing when it returns, and wakes the hooks. An answer offered just now is taken here.
        handoff.close();
        match rx.try_recv() {
            Ok(answer) => answer.map_err(ReadError::Failed),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => Err(ReadError::Late),
        }
    }

    /// The last listing read; an error when none has been read, or once when the late one failed.
    fn last(&self) -> Result<Arc<[Listed]>, ReadError> {
        let mut listings = lock(&self.shared.listings);
        if let Some(e) = listings.untold.take() {
            return Err(ReadError::Failed(e));
        }
        listings.kept.clone().ok_or_else(|| {
            ReadError::Failed(io::Error::new(io::ErrorKind::NotFound, "no listing of the mounts has been read"))
        })
    }

    /// Starts the identity read of `listed` on a detached thread, unless one is outstanding for its key (then, with
    /// `again`, the key is asked for again when that read returns), or the ceiling is reached.
    fn start(&self, listed: &Listed, epoch: u64, again: bool, handoff: &Arc<Handoff<(ReadKey, Entry)>>) -> Start {
        {
            let mut inflight = lock(&self.shared.inflight);
            if !inflight.insert(listed.key.clone()) {
                if again {
                    lock(&self.shared.redo).extend([listed.key.clone()]);
                }
                return Start::Busy;
            }
        }
        if !self.shared.claim(self.ceiling) {
            // The key just inserted is taken back. The set holds one key per live thread, so the scan is over at most the
            // ceiling.
            lock(&self.shared.inflight).retain(|key| *key != listed.key);
            tracing::trace!("mounts.over_ceiling");
            return Start::Full;
        }
        let shared = Arc::clone(&self.shared);
        let identify = Arc::clone(&self.identify);
        let listed = listed.clone();
        let handoff = Arc::clone(handoff);
        let key = listed.key.clone();
        let spawned = thread::Builder::new().name("mounts-identify".into()).spawn(move || {
            let volume = shown(&listed);
            super::threads::thread_started(&format!("identifying {volume}"));
            let mut slot = IdentitySlot { shared: Arc::clone(&shared), key: listed.key.clone(), panicking: true };
            let mut epoch = epoch;
            // Only the first answer is the starting read's. A later round is one a later read asked for (`redo`): that read
            // did not wait, so its answer goes to the hooks.
            let mut first = true;
            loop {
                let began = Instant::now();
                let answer = identify(&listed);
                let ms = super::threads::millis(began.elapsed());
                let entry = match answer {
                    Ok(Probe::Identified(identity)) => Entry::Ready(identity),
                    Ok(Probe::NoIdentity) => Entry::Refused,
                    Ok(Probe::Skipped) => Entry::Skipped,
                    Err(_) => Entry::Unready,
                };
                // Recorded before it is offered, so the read or the hook that gets it finds it in the cache.
                if shared.epoch.load(Ordering::SeqCst) == epoch {
                    record(&shared, &listed.key, &entry);
                } else {
                    // Not written, so the key is asked again (a key the listing lacks by then is forgotten instead).
                    owe_retry(&shared, &listed.key);
                }
                let outcome = entry.name();
                let late = !(first && handoff.offer((listed.key.clone(), entry)));
                // Each identity read is a record (debug; info when it is slow or late): the volume, how it ended, its time.
                if late || began.elapsed() >= SLOW_IDENTIFY {
                    tracing::info!(volume = %volume, outcome, ms, late, "mounts.identify");
                } else {
                    tracing::debug!(volume = %volume, outcome, ms, late, "mounts.identify");
                }
                if late {
                    tracing::info!(
                        kind = "identity",
                        volume = %volume,
                        outcome,
                        ms,
                        "mounts.late: an identity answered with no read waiting for it; the table is rebuilt with it"
                    );
                    call_hooks(&shared);
                }
                if !finish_or_again(&shared, &listed.key) {
                    break;
                }
                first = false;
                epoch = shared.epoch.load(Ordering::SeqCst);
            }
            slot.panicking = false;
        });
        match spawned {
            Ok(_) => Start::Spawned,
            Err(_) => {
                self.shared.release();
                lock(&self.shared.inflight).retain(|inflight| *inflight != key);
                record(&self.shared, &key, &Entry::Unready);
                Start::Failed
            }
        }
    }
}

/// An identity read this slow is an info record (`mounts.identify`), not a debug one.
const SLOW_IDENTIFY: Duration = Duration::from_secs(1);

/// A listed volume as the log names it: its GUID path (Windows), else its first mount point (Linux).
fn shown(listed: &Listed) -> String {
    if !listed.guid_path.is_empty() {
        return listed.guid_path.clone();
    }
    listed.points.first().map_or_else(|| "(no mount point)".to_string(), |point| format!("{:?}", point.at))
}

impl Entry {
    /// The answer's kind in the log (`mounts.identify`'s `outcome`).
    fn name(&self) -> &'static str {
        match self {
            Entry::Ready(_) => "identified",
            Entry::Refused => "no_identity",
            Entry::Skipped => "skipped",
            Entry::Unready => "unready",
        }
    }
}

/// How a read started an identity read for a key.
enum Start {
    /// The read runs on its own thread: wait for its answer.
    Spawned,
    /// A read of the key is outstanding: it runs again when that one returns.
    Busy,
    /// The ceiling of threads is reached: the volume is unready for this read.
    Full,
    /// The thread could not start: the volume is unready.
    Failed,
}

/// Takes whatever answers arrived on `rx` without waiting, and records them as settled.
fn drain(rx: &Receiver<(ReadKey, Entry)>, waiting: &mut BTreeSet<ReadKey>, settled: &mut BTreeMap<ReadKey, Entry>) {
    while let Ok((key, entry)) = rx.try_recv() {
        if waiting.remove(&key) {
            settled.extend([(key, entry)]);
        }
    }
}

/// Writes an answer to the cache, and keeps the retry count of an unready key. The retry counts are the unready keys
/// only, one per volume that failed, so forgetting a key is a scan of a few entries.
fn record(shared: &ReaderShared, key: &ReadKey, entry: &Entry) {
    lock(&shared.cache).extend([(key.clone(), entry.clone())]);
    match entry {
        Entry::Unready => owe_retry(shared, key),
        _ => {
            lock(&shared.retries).retain(|kept, _| kept != key);
        }
    }
}

/// Owes `key` another identity read, after the backoff of its failures so far and this one.
fn owe_retry(shared: &ReaderShared, key: &ReadKey) {
    let mut retries = lock(&shared.retries);
    let failures = retries.get(key).map_or(0, |(failures, _)| *failures).saturating_add(1);
    retries.extend([(key.clone(), (failures, Instant::now() + UNREADY_RETRY.delay(failures)))]);
}

/// Ends the identity read of `key`: `true` when a read asked for it meanwhile (the caller runs it again), else the key is no
/// longer in flight. The check and the removal are one step under both locks, so no request is lost. The in-flight set
/// holds at most one key per detached thread (see [`CEILING`]), so forgetting a key is a scan of at most that many.
fn finish_or_again(shared: &ReaderShared, key: &ReadKey) -> bool {
    let mut inflight = lock(&shared.inflight);
    if lock(&shared.redo).remove(key) {
        return true;
    }
    inflight.retain(|flying| flying != key);
    false
}

/// Calls the live late-answer hooks, and forgets the dropped ones.
fn call_hooks(shared: &ReaderShared) {
    let hooks: Vec<Arc<dyn Fn() + Send + Sync>> = {
        let mut wake = lock(&shared.wake);
        wake.retain(|weak| weak.strong_count() > 0);
        wake.iter().filter_map(Weak::upgrade).collect()
    };
    for hook in hooks {
        hook();
    }
}

/// One listing on its thread. Ending it keeps what it read, frees the listing and gives the answer its one owner; a
/// listing that unwinds (a panic) ends as a failed one, so its read, or the hooks, hear of it.
struct ListingRun {
    shared: Arc<ReaderShared>,
    handoff: Arc<Handoff<io::Result<Arc<[Listed]>>>>,
    began: Instant,
    ended: bool,
}

impl ListingRun {
    fn end(&mut self, listed: io::Result<Arc<[Listed]>>) {
        self.ended = true;
        let ms = super::threads::millis(self.began.elapsed());
        match &listed {
            Ok(list) => tracing::debug!(mounts = list.len(), ms, "mounts.list"),
            Err(e) => tracing::debug!(error = %e, ms, "mounts.list: the listing failed"),
        }
        let why = listed.as_ref().err().map(|e| io::Error::new(e.kind(), e.to_string()));
        let failed = why.is_some();
        let late = {
            // One step under the lock: a read that takes the answer finds the listing free and its state written.
            let mut listings = lock(&self.shared.listings);
            listings.running = false;
            listings.failed = failed;
            if let Ok(list) = &listed {
                listings.kept = Some(Arc::clone(list));
            }
            // The slot is free before the answer goes: the read that takes it starts its identity reads at once.
            self.shared.release();
            let late = !self.handoff.offer(listed);
            // A failure nobody took is told by the next read of the kept listing; anything newer replaces it.
            listings.untold = why.filter(|_| late);
            late
        };
        if late {
            tracing::info!(
                kind = "listing",
                ms,
                failed,
                "mounts.late: the mounts' listing answered after its read's deadline"
            );
            call_hooks(&self.shared);
        }
    }
}

impl Drop for ListingRun {
    fn drop(&mut self) {
        if !self.ended {
            self.end(Err(io::Error::other("the listing of the mounts panicked")));
        }
    }
}

/// Releases an identity read's key and slot when its thread unwinds (a panic in the read): the key is then unready, so it
/// is tried again at its retry.
struct IdentitySlot {
    shared: Arc<ReaderShared>,
    key: ReadKey,
    panicking: bool,
}

impl Drop for IdentitySlot {
    fn drop(&mut self) {
        if self.panicking {
            record(&self.shared, &self.key, &Entry::Unready);
            lock(&self.shared.inflight).retain(|flying| *flying != self.key);
        }
        self.shared.release();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use pg_model::rules::PathRules;

    use super::super::{Held, Holds, MountPoint};
    use super::*;
    use crate::testing::Calls;

    /// A Windows path of the test's text.
    fn rule(text: &str) -> RulePath {
        PathRules::Windows.parse(text).expect("a path")
    }

    /// A listed mount of volume `n` at `at`, keyed by its GUID path.
    fn listed(n: u64, at: &str) -> Listed {
        Listed {
            guid_path: format!(r"\\?\Volume{{{n}}}\"),
            points: vec![MountPoint::whole(rule(at))],
            key: ReadKey::volume_guid(&format!(r"\\?\Volume{{{n}}}\")),
            device: None,
            fstype: String::new(),
            preset: None,
        }
    }

    /// The volume number a test listing was made with (`listed`).
    fn volume_of(l: &Listed) -> u64 {
        l.guid_path.trim_start_matches(r"\\?\Volume{").trim_end_matches("}\\").parse().unwrap_or(0)
    }

    fn identity(n: u64) -> Probe {
        Probe::Identified(Identity { volume: n, device: Some(n), label: Some(format!("v{n}")) })
    }

    fn keys(listing: &[Listed]) -> BTreeSet<ReadKey> {
        listing.iter().map(|l| l.key.clone()).collect()
    }

    fn reader(
        listing: impl Fn() -> io::Result<Vec<Listed>> + Send + Sync + 'static,
        identify: impl Fn(&Listed) -> io::Result<Probe> + Send + Sync + 'static,
    ) -> SystemReader {
        // The deadline is a backstop only: a test that needs a read to expire holds something and gives the reader
        // [`Holds::expiry`], so no test's outcome depends on how fast the machine is.
        SystemReader::new(Arc::new(listing), Arc::new(identify)).with_deadline(BACKSTOP)
    }

    /// How long anything here may take before the test is taken to have hung.
    const BACKSTOP: Duration = Duration::from_secs(60);

    /// A hook counting its calls, registered on `r`, which holds it weakly: keep the hook alive.
    fn counted_hook(r: &SystemReader) -> (Arc<Calls>, Arc<dyn Fn() + Send + Sync>) {
        let calls = Arc::new(Calls::default());
        let counted = calls.clone();
        let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            counted.bump();
        });
        r.on_late(Arc::downgrade(&hook));
        (calls, hook)
    }

    fn key(n: u64) -> Held {
        Held::Identity(listed(n, "C:").key)
    }

    /// Waits until no detached thread is left.
    fn wait_for_threads(r: &SystemReader) {
        wait_for(|| r.shared.outstanding.load(Ordering::SeqCst) == 0);
    }

    fn volumes(table: &MountTable) -> Vec<u64> {
        table.mounts().iter().map(|m| m.volume).collect()
    }

    #[test]
    fn a_read_identifies_each_volume_once_and_an_unchanged_one_is_not_read_again() {
        let calls = Arc::new(Calls::default());
        let counted = calls.clone();
        let listing = vec![listed(1, "C:"), listed(2, "D:")];
        let listing2 = listing;
        let r = reader(
            move || Ok(listing2.clone()),
            move |l| {
                counted.bump();
                Ok(identity(volume_of(l)))
            },
        );
        let first = r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(calls.get(), 2, "both are cache misses");
        assert_eq!(volumes(&first).len(), 2);
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the second read is served");
        assert_eq!(calls.get(), 2, "an unchanged volume is not re-identified");
    }

    #[test]
    fn an_event_on_one_volume_re_identifies_only_that_volume() {
        let calls = Arc::new(Mutex::new(Vec::<u64>::new()));
        let seen = calls.clone();
        let listing = vec![listed(1, "C:"), listed(2, "D:")];
        let l2 = listing.clone();
        let r = reader(
            move || Ok(l2.clone()),
            move |l| {
                seen.lock().unwrap().push(u64::try_from(l.points[0].at.parts.len()).unwrap_or(u64::MAX));
                Ok(identity(1))
            },
        );
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the first read is served");
        calls.lock().unwrap().clear();
        let only_second: BTreeSet<ReadKey> = std::iter::once(listing[1].key.clone()).collect();
        assert!(r.read(&only_second, true).is_ok(), "the read of the named volume is served");
        assert_eq!(calls.lock().unwrap().len(), 1, "one volume named, one read");
    }

    #[test]
    fn one_hung_mount_does_not_hold_up_the_others() {
        let holds = Arc::new(Holds::default());
        let h = holds.clone();
        let listing = vec![listed(1, "C:"), listed(2, "D:")];
        let l = listing;
        let r = reader(
            move || Ok(l.clone()),
            move |l| {
                if l.key == listed(2, "D:").key {
                    h.hold(key(2));
                }
                Ok(identity(volume_of(l)))
            },
        )
        .with_expiry(holds.expiry());
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(volumes(&table), [1], "the volume that answered is in the table");
        assert!(table.mount_of(2).is_none(), "the hung one is left out");
        holds.release(key(2));
    }

    #[test]
    fn reads_of_different_volumes_run_in_parallel() {
        let barrier = Arc::new(Barrier::new(3));
        let leaders = Arc::new(Calls::default());
        let listing = vec![listed(1, "A:"), listed(2, "B:"), listed(3, "C:")];
        let l = listing;
        let gate = barrier;
        let counted = leaders.clone();
        let listing_fn: Listing = Arc::new(move || Ok(l.clone()));
        let identify_fn: Identify = Arc::new(move |l: &Listed| {
            // The wait is the rendezvous the test checks: of the three that wait on the barrier, one is its leader.
            if gate.wait().is_leader() {
                counted.bump();
            }
            Ok(identity(volume_of(l)))
        });
        let r = SystemReader::new(listing_fn, identify_fn).with_deadline(BACKSTOP);
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(table.mounts().len(), 3, "the three waited at the barrier together: they ran in parallel");
        assert_eq!(leaders.get(), 1, "the barrier has exactly one leader among its three waiters");
    }

    #[test]
    fn a_volume_read_twice_while_its_read_is_outstanding_is_read_again_once_it_returns() {
        let holds = Arc::new(Holds::default());
        let calls = Arc::new(Calls::default());
        let listing = vec![listed(1, "C:")];
        let l = listing.clone();
        let (h, c) = (holds.clone(), calls.clone());
        let r = reader(
            move || Ok(l.clone()),
            move |_| {
                if c.bump_and_get() == 1 {
                    h.hold(key(1));
                }
                Ok(identity(1))
            },
        )
        .with_expiry(holds.expiry());
        let (late, _hook) = counted_hook(&r);
        let named: BTreeSet<ReadKey> = keys(&listing);
        let first = r.read(&named, true).unwrap();
        assert_eq!(first.unready().len(), 1, "the hung read leaves its volume unready in this table");
        // The first read is hung: a second request for the key is asked for again, not started a second time.
        let second = r.read(&named, true).unwrap();
        assert_eq!(second.unready().len(), 1, "a read that finds the key outstanding is unready too");
        assert_eq!(calls.get(), 1, "one outstanding read per key");
        holds.release(key(1));
        wait_for_threads(&r);
        assert_eq!(calls.get(), 2, "the dirty mark re-ran the read once");
        assert_eq!(late.get(), 2, "neither answer had a read waiting: each calls the hooks");
    }

    #[test]
    fn eviction_never_clears_the_in_flight_set_so_a_returning_volume_is_one_thread() {
        let holds = Arc::new(Holds::default());
        let calls = Arc::new(Calls::default());
        let with = vec![listed(1, "C:")];
        let without: Vec<Listed> = Vec::new();
        let (h, c) = (holds.clone(), calls.clone());
        let current = Arc::new(Mutex::new(with.clone()));
        let cur = current.clone();
        let r = reader(
            move || Ok(cur.lock().unwrap().clone()),
            move |_| {
                c.bump();
                h.hold(key(1));
                Ok(identity(1))
            },
        )
        .with_expiry(holds.expiry());
        let first = r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(first.unready().len(), 1, "the hung volume is unready");
        *current.lock().unwrap() = without;
        let evicted = r.read(&BTreeSet::new(), true).unwrap();
        assert!(evicted.mounts().is_empty() && evicted.unready().is_empty(), "the listing without it evicts it");
        *current.lock().unwrap() = with.clone();
        let back = r.read(&keys(&with), true).unwrap();
        assert_eq!(back.unready().len(), 1, "the returning volume waits for its read that is still outstanding");
        assert_eq!(calls.get(), 1, "the hung read is the only thread for its key");
        holds.release(key(1));
    }

    #[test]
    fn an_unready_entry_is_not_identified_on_a_relist_but_its_backoff_retries_it() {
        let calls = Arc::new(Calls::default());
        let c = calls.clone();
        let listing = vec![listed(1, "C:")];
        let l = listing.clone();
        let r = reader(
            move || Ok(l.clone()),
            move |_| {
                c.bump();
                Err(io::Error::other("the name is bad"))
            },
        );
        let before = Instant::now();
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert!(table.mount_of(1).is_none(), "a failed identity is unready, not a failed read");
        assert_eq!(table.unready().len(), 1);
        assert_eq!(calls.get(), 1);
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the relist is served");
        assert_eq!(calls.get(), 1, "a relist makes no identify call for an unready entry");
        // Asked at a time before the failure, so a slow run cannot make the retry due.
        assert!(r.due(before).is_empty(), "the first retry is not due yet");
        let due = r.due(Instant::now() + Duration::from_secs(6));
        assert_eq!(due, keys(&listing), "its backoff came due");
        assert!(r.read(&due, true).is_ok(), "the retry is served");
        assert_eq!(calls.get(), 2, "the backoff's retry identifies it");
    }

    #[test]
    fn a_resume_or_an_unmapped_event_identifies_nothing_that_is_cached() {
        let calls = Arc::new(Calls::default());
        let c = calls.clone();
        let listing = vec![listed(1, "C:"), listed(2, "D:")];
        let l = listing;
        let r = reader(
            move || Ok(l.clone()),
            move |l| {
                c.bump();
                Ok(identity(volume_of(l)))
            },
        );
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the first read is served");
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the second read is served");
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn an_entry_the_listing_lacks_is_evicted_so_a_returning_volume_is_identified_again() {
        let calls = Arc::new(Calls::default());
        let c = calls.clone();
        let current = Arc::new(Mutex::new(vec![listed(1, "C:")]));
        let cur = current.clone();
        let r = reader(
            move || Ok(cur.lock().unwrap().clone()),
            move |_| {
                c.bump();
                Ok(identity(1))
            },
        );
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the first read is served");
        *current.lock().unwrap() = Vec::new();
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the read without the volume is served");
        *current.lock().unwrap() = vec![listed(1, "C:")];
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the read with the volume again is served");
        assert_eq!(calls.get(), 2, "the returning volume is a miss");
    }

    #[test]
    fn a_late_answer_calls_the_hook_and_the_next_read_has_it() {
        let holds = Arc::new(Holds::default());
        let h = holds.clone();
        let listing = vec![listed(1, "C:")];
        let l = listing;
        let r = reader(
            move || Ok(l.clone()),
            move |_| {
                h.hold(key(1));
                Ok(identity(1))
            },
        )
        .with_expiry(holds.expiry());
        let (fired, hook) = counted_hook(&r);
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert!(table.mount_of(1).is_none(), "late: not in this table");
        holds.release(key(1));
        wait_for(|| fired.get() == 1);
        let next = r.read(&BTreeSet::new(), false).unwrap();
        assert!(next.mount_of(1).is_some(), "the late answer is in the cache for the next table");
        drop(hook);
    }

    #[test]
    fn a_hung_listing_is_bounded_and_at_most_one_is_outstanding() {
        let holds = Arc::new(Holds::default());
        let h = holds.clone();
        let r = reader(
            move || {
                h.hold(Held::Listing);
                Ok(Vec::new())
            },
            |_| Ok(identity(1)),
        )
        .with_expiry(holds.expiry());
        assert!(matches!(r.read(&BTreeSet::new(), true), Err(ReadError::Late)));
        let busy = r.read(&BTreeSet::new(), true);
        assert!(matches!(busy, Err(ReadError::Busy)), "a second listing is not started while one hangs: {busy:?}");
        holds.release(Held::Listing);
    }

    /// The reader's own clock ends the wait for a hung listing.
    #[test]
    fn a_hung_listing_ends_at_the_deadline() {
        let holds = Arc::new(Holds::default());
        let h = holds.clone();
        let r = reader(
            move || {
                h.hold(Held::Listing);
                Ok(Vec::new())
            },
            |_| Ok(identity(1)),
        )
        .with_deadline(Duration::from_millis(50));
        assert!(matches!(r.read(&BTreeSet::new(), true), Err(ReadError::Late)));
        holds.release(Held::Listing);
    }

    /// A listing that answers after its read's deadline is used by the read its hook asks for, and the volumes it lists are
    /// identified then: they were never asked before.
    #[test]
    fn a_late_listing_is_read_from_and_its_volumes_are_identified() {
        let holds = Arc::new(Holds::default());
        let h = holds.clone();
        let r = reader(
            move || {
                h.hold(Held::Listing);
                Ok(vec![listed(1, "C:"), listed(2, "D:")])
            },
            |l| Ok(identity(volume_of(l))),
        )
        .with_expiry(holds.expiry());
        let (late, _hook) = counted_hook(&r);
        assert!(matches!(r.read(&BTreeSet::new(), true), Err(ReadError::Late)));
        holds.release(Held::Listing);
        wait_for(|| late.get() == 1);
        assert!(r.listing_is_current(), "the late listing is the newest there is");
        let table = r.read(&BTreeSet::new(), false).unwrap();
        assert_eq!(volumes(&table), [1, 2], "the late listing's volumes are identified");
    }

    /// A reader whose first listing lists volume 1, whose second is held and then fails, and whose later ones succeed.
    fn failing_second_listing(holds: &Arc<Holds>) -> SystemReader {
        let calls = Arc::new(Calls::default());
        let h = holds.clone();
        reader(
            move || {
                if calls.bump_and_get() == 2 {
                    h.hold(Held::Listing);
                    return Err(io::Error::other("the drive list is unreadable"));
                }
                Ok(vec![listed(1, "C:")])
            },
            |l| Ok(identity(volume_of(l))),
        )
        .with_expiry(holds.expiry())
    }

    /// A late listing that failed fails the read its hook asks for, once: the older listing that is kept is not taken for a
    /// fresh one.
    #[test]
    fn a_late_listing_that_failed_is_not_passed_off_as_the_kept_one() {
        let holds = Arc::new(Holds::default());
        let r = failing_second_listing(&holds);
        let (late, _hook) = counted_hook(&r);
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the first read is served");
        assert!(matches!(r.read(&BTreeSet::new(), true), Err(ReadError::Late)));
        holds.release(Held::Listing);
        wait_for(|| late.get() == 1);
        assert!(!r.listing_is_current(), "the kept listing is older than the failure");
        assert!(matches!(r.read(&BTreeSet::new(), false), Err(ReadError::Failed(_))), "the late failure is told");
        assert_eq!(volumes(&r.read(&BTreeSet::new(), false).unwrap()), [1], "once: the kept listing serves the next");
    }

    #[test]
    fn a_newer_listing_replaces_a_failure_no_read_was_told() {
        let holds = Arc::new(Holds::default());
        let r = failing_second_listing(&holds);
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the first read is served");
        assert!(matches!(r.read(&BTreeSet::new(), true), Err(ReadError::Late)));
        holds.release(Held::Listing);
        wait_for_threads(&r);
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "a newer listing succeeds");
        assert!(r.read(&BTreeSet::new(), false).is_ok(), "the older failure is not told after it");
    }

    #[test]
    fn a_listing_that_answers_as_its_read_gives_up_is_the_reads_alone() {
        let holds = Arc::new(Holds::default());
        let mut r = failing_second_listing(&holds);
        let (told, _hook) = counted_hook(&r);
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the first read is served");
        // The read gives up just after the listing has answered.
        let (h, shared) = (holds, r.shared.clone());
        r = r.with_expiry(Arc::new(move |_: Instant, waiting: Waiting<'_>| {
            if !h.holds_all(waiting) {
                return Some(Duration::from_millis(1));
            }
            h.release(Held::Listing);
            wait_for(|| !lock(&shared.listings).running);
            None
        }));
        let read = r.read(&BTreeSet::new(), true);
        assert!(matches!(read, Err(ReadError::Failed(_))), "the read takes the answer: {read:?}");
        wait_for_threads(&r);
        assert_eq!(told.get(), 0, "so no hook is called");
        assert!(r.read(&BTreeSet::new(), false).is_ok(), "and no later read is told it again");
    }

    #[test]
    fn an_identity_that_answers_as_its_read_gives_up_is_the_reads_alone() {
        let holds = Arc::new(Holds::default());
        let h = holds.clone();
        let mut r = reader(
            || Ok(vec![listed(1, "C:")]),
            move |_| {
                h.hold(key(1));
                Ok(identity(1))
            },
        );
        let (told, _hook) = counted_hook(&r);
        let (h, shared) = (holds, r.shared.clone());
        r = r.with_expiry(Arc::new(move |_: Instant, waiting: Waiting<'_>| {
            if !h.holds_all(waiting) {
                return Some(Duration::from_millis(1));
            }
            h.release(key(1));
            wait_for(|| lock(&shared.inflight).is_empty());
            None
        }));
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(volumes(&table), [1], "the read takes the answer");
        wait_for_threads(&r);
        assert_eq!(told.get(), 0, "so no hook is called");
    }

    #[test]
    fn answers_in_time_call_no_hook() {
        let r = reader(|| Ok(vec![listed(1, "C:"), listed(2, "D:")]), |l| Ok(identity(volume_of(l))));
        let (told, _hook) = counted_hook(&r);
        assert!(r.read(&BTreeSet::new(), true).is_ok(), "the read is served");
        wait_for_threads(&r);
        assert_eq!(told.get(), 0);
    }

    #[test]
    fn a_listing_that_panics_fails_its_read() {
        let r = reader(|| panic!("the listing panics"), |_| Ok(identity(1)));
        let read = r.read(&BTreeSet::new(), true);
        assert!(matches!(read, Err(ReadError::Failed(_))), "{read:?}");
        assert!(!r.listing_is_current());
    }

    #[test]
    fn a_late_listing_that_panics_calls_the_hook() {
        let holds = Arc::new(Holds::default());
        let h = holds.clone();
        let r = reader(
            move || {
                h.hold(Held::Listing);
                panic!("the listing panics")
            },
            |_| Ok(identity(1)),
        )
        .with_expiry(holds.expiry());
        let (late, _hook) = counted_hook(&r);
        assert!(matches!(r.read(&BTreeSet::new(), true), Err(ReadError::Late)));
        holds.release(Held::Listing);
        wait_for(|| late.get() == 1);
        assert!(matches!(r.read(&BTreeSet::new(), false), Err(ReadError::Failed(_))));
    }

    /// A read has one deadline: what the listing leaves of it is what the identities get.
    #[test]
    fn one_deadline_covers_the_listing_and_the_identities() {
        let holds = Arc::new(Holds::default());
        let h = holds.clone();
        let asked = Arc::new(Mutex::new(Vec::<(Instant, bool)>::new()));
        let (seen, decide) = (asked.clone(), holds.expiry());
        let r = reader(
            || Ok(vec![listed(1, "C:")]),
            move |_| {
                h.hold(key(1));
                Ok(identity(1))
            },
        )
        .with_expiry(Arc::new(move |until: Instant, waiting: Waiting<'_>| {
            seen.lock().unwrap().push((until, matches!(waiting, Waiting::Listing)));
            decide(until, waiting)
        }));
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(table.unready().len(), 1);
        holds.release(key(1));
        let asked = asked.lock().unwrap();
        assert!(asked.iter().any(|(_, listing)| *listing), "the listing's wait asked");
        assert!(asked.iter().any(|(_, listing)| !*listing), "the identities' wait asked");
        assert!(asked.iter().all(|(until, _)| *until == asked[0].0), "both of the one deadline");
    }

    #[test]
    fn a_volume_over_the_ceiling_is_unready_for_that_read() {
        let listing = vec![listed(1, "A:"), listed(2, "B:"), listed(3, "C:")];
        let listing_keys = listing.clone();
        let l = listing;
        let holds = Arc::new(Holds::default());
        let h = holds.clone();
        let r = reader(
            move || Ok(l.clone()),
            move |l| {
                h.hold(Held::Identity(l.key.clone()));
                Ok(identity(1))
            },
        )
        .with_ceiling(2)
        .with_expiry(holds.expiry());
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert!(table.mounts().is_empty(), "two hang, and the third is over the ceiling: nothing is in the table");
        assert_eq!(table.unready().len(), 3);
        let later = Instant::now() + Duration::from_secs(6);
        assert_eq!(r.due(later).len(), 1, "the one not asked is owed a retry");
        assert!(r.due(later).is_empty(), "it is due once");
        assert!(r.next_due().is_some_and(|at| at > later), "and then again after its next delay");
        for listed in &listing_keys {
            holds.release(Held::Identity(listed.key.clone()));
        }
    }

    #[test]
    fn a_mount_listed_with_a_preset_refusal_is_refused_without_an_identity_read() {
        let mut auto = listed(9, "/auto");
        auto.preset = Some(Refusal::Automount);
        let listing = vec![auto];
        let r = reader(move || Ok(listing.clone()), |_| panic!("an automount is never read"));
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert!(table.mounts().is_empty());
        assert_eq!(table.refusals().len(), 1, "refused, not left out");
    }

    #[test]
    fn a_name_error_of_one_volume_does_not_fail_the_read() {
        let listing = vec![listed(1, "C:"), listed(2, "D:")];
        let l = listing;
        let r = reader(
            move || Ok(l.clone()),
            |l| {
                if l.key == listed(2, "D:").key { Err(io::Error::other("bad name")) } else { Ok(identity(1)) }
            },
        );
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(volumes(&table), [1]);
        assert_eq!(table.unready().len(), 1);
    }

    #[test]
    fn an_unrelisted_read_uses_the_last_listing_and_opens_nothing() {
        let r = reader(|| Ok(vec![listed(1, "C:")]), |_| panic!("a read without a relist opens nothing"));
        assert!(r.read(&BTreeSet::new(), false).is_err(), "no listing has been read yet");
    }

    /// Polls `done` until it holds: the detached threads finish on their own.
    fn wait_for(done: impl Fn() -> bool) {
        let until = Instant::now() + BACKSTOP;
        while !done() && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(done(), "the detached read did not finish");
    }
}
