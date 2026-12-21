//! The reader of the system's volumes. A volume's identity is read once per volume instance and cached under its
//! [`ReadKey`]. A read takes the listing (a fresh one, or the last one kept) and identifies only what it must: a cache miss,
//! the keys an event named, or an unready entry whose backoff came due ([`SystemReader::due`]). Identity reads run on
//! detached threads, one outstanding per key, so one hung mount does not hold up the others. One deadline covers the whole
//! read, its listing and its identities. A read that outlives it is answered without that volume (or fails, when the listing
//! is what is late), and the late answer is kept: it is written to the cache, or becomes the last listing, and wakes the
//! hooks registered with [`SystemReader::on_late`]. A read from the kept listing then has it.
//!
//! Detached threads cannot be scoped (a scope joins its threads, and a hung one would hold the read): they are `'static`
//! closures, and what they write is shared through an `Arc<ReaderShared>`.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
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

/// State the reader's threads share with the reader. Every lock is taken in this order where two are held: `inflight`,
/// then `redo`.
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
    /// Whether a listing is outstanding: at most one.
    listing_busy: AtomicBool,
    /// The latest listing that was read.
    last: Mutex<Option<Arc<[Listed]>>>,
    /// Why a late listing failed, for the read its hook asks for: that read must not pass for one of a fresh listing.
    late_error: Mutex<Option<io::Error>>,
    /// The hooks a late answer calls.
    wake: Mutex<Vec<Weak<dyn Fn() + Send + Sync>>>,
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

    /// Whether a listing is running now. One that outlived its read calls the hooks when it answers.
    pub fn is_listing(&self) -> bool {
        self.shared.listing_busy.load(Ordering::SeqCst)
    }

    /// The unready keys whose retry is due at `now`: a read that names them identifies them again. Each is put off by its
    /// next delay, so it is due once, however long its read then takes.
    pub fn due(&self, now: Instant) -> BTreeSet<ReadKey> {
        let mut due = BTreeSet::new();
        for (key, (failures, at)) in lock(&self.shared.retries).iter_mut() {
            if *at <= now {
                *at = now + UNREADY_RETRY.delay(failures.saturating_add(1));
                due.insert(key.clone());
            }
        }
        due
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
    /// A listing that is late is an [`io::ErrorKind::TimedOut`] error, and one refused because an earlier one still runs an
    /// [`io::ErrorKind::WouldBlock`] error: either way the hooks are called when the one that runs has answered.
    pub fn read(&self, identify: &BTreeSet<ReadKey>, relist: bool) -> io::Result<MountTable> {
        let until = Instant::now() + self.deadline;
        let listing = if relist { self.list(until)? } else { self.last()? };
        let round = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<(ReadKey, Entry)>();
        let epoch = self.shared.epoch.load(Ordering::SeqCst);
        let cache = lock(&self.shared.cache).clone();
        let mut settled: BTreeMap<ReadKey, Entry> = BTreeMap::new();
        let mut waiting: BTreeSet<ReadKey> = BTreeSet::new();
        for listed in listing.iter().filter(|l| l.preset.is_none()) {
            let key = &listed.key;
            let cached = cache.get(key).cloned();
            let named = identify.contains(key);
            if !named && cached.is_some() {
                settled.insert(key.clone(), cached.unwrap_or(Entry::Unready));
                continue;
            }
            // A read from the kept listing asks for what was never asked (a late listing's volumes). One that is being
            // read is left to its answer: that answer wakes the hooks, whose read this may be.
            match self.start(listed, epoch, named || relist, &round, &tx) {
                Start::Spawned => {
                    waiting.insert(key.clone());
                }
                Start::Busy => {
                    // Its read is outstanding: the cached answer serves this read, and the read runs again when it returns.
                    settled.insert(key.clone(), cached.unwrap_or(Entry::Unready));
                }
                Start::Full => {
                    // Not asked for want of a thread: tried again on the backoff, as a failed one is.
                    owe_retry(&self.shared, key);
                    settled.insert(key.clone(), Entry::Unready);
                }
                Start::Failed => {
                    settled.insert(key.clone(), Entry::Unready);
                }
            }
        }
        while !waiting.is_empty() {
            let left = until.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok((key, entry)) => {
                    if waiting.remove(&key) {
                        settled.insert(key, entry);
                    }
                }
                Err(_) => break,
            }
        }
        // An answer that lands after this point is late: it wakes the hooks itself. Setting the flag first, then taking
        // what arrived before it, leaves no answer neither path sees.
        round.store(true, Ordering::SeqCst);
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
            settled.insert(key, Entry::Unready);
        }
        // What the listing lacks is forgotten, whichever read brought the listing (a late one is first used by a read of the
        // kept listing).
        let listed_keys: BTreeSet<&ReadKey> = listing.iter().map(|l| &l.key).collect();
        let mut shared_cache = lock(&self.shared.cache);
        let before = shared_cache.len();
        shared_cache.retain(|key, _| listed_keys.contains(key));
        lock(&self.shared.retries).retain(|key, _| listed_keys.contains(key));
        if shared_cache.len() != before {
            // A volume left: the reads in flight for the table before it are not written when they return.
            self.shared.epoch.fetch_add(1, Ordering::SeqCst);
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
    fn list(&self, until: Instant) -> io::Result<Arc<[Listed]>> {
        if self.shared.listing_busy.swap(true, Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "a listing of the mounts is still running"));
        }
        if self.shared.outstanding.fetch_add(1, Ordering::SeqCst) >= self.ceiling {
            self.shared.outstanding.fetch_sub(1, Ordering::SeqCst);
            self.shared.listing_busy.store(false, Ordering::SeqCst);
            return Err(io::Error::new(io::ErrorKind::ResourceBusy, "too many reads are still running"));
        }
        let (tx, rx) = mpsc::channel::<io::Result<Arc<[Listed]>>>();
        let listing = Arc::clone(&self.listing);
        let shared = Arc::clone(&self.shared);
        let round = Arc::new(AtomicBool::new(false));
        let late = Arc::clone(&round);
        let spawned = thread::Builder::new().name("mounts-listing".into()).spawn(move || {
            super::threads::thread_started("listing the mounts");
            let slot = ListingSlot(Arc::clone(&shared));
            let began = Instant::now();
            let listed = listing().map(Arc::<[Listed]>::from);
            let ms = super::threads::millis(began.elapsed());
            match &listed {
                Ok(list) => tracing::debug!(mounts = list.len(), ms, "mounts.list"),
                Err(e) => tracing::debug!(error = %e, ms, "mounts.list: the listing failed"),
            }
            let failed = match &listed {
                Ok(list) => {
                    *lock(&shared.last) = Some(Arc::clone(list));
                    None
                }
                Err(e) => Some(io::Error::new(e.kind(), e.to_string())),
            };
            // The slot is released before the answer goes, so a read that takes the answer may list again at once.
            drop(slot);
            let _ = tx.send(listed);
            // Checked after the send, as the identity reads check theirs: a read that set the flag and then took what had
            // arrived sees either this answer, or this check sees its flag.
            if late.load(Ordering::SeqCst) {
                tracing::info!(
                    kind = "listing",
                    ms,
                    failed = failed.is_some(),
                    "mounts.late: the mounts' listing answered after its read's deadline"
                );
                *lock(&shared.late_error) = failed;
                call_hooks(&shared);
            }
        });
        if spawned.is_err() {
            self.shared.outstanding.fetch_sub(1, Ordering::SeqCst);
            self.shared.listing_busy.store(false, Ordering::SeqCst);
            return Err(io::Error::other("the listing thread could not start"));
        }
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(answer) => answer,
            Err(_) => {
                // Late: the thread stores its listing when it returns, and wakes the hooks. An answer that landed just now
                // is taken here.
                round.store(true, Ordering::SeqCst);
                match rx.try_recv() {
                    Ok(answer) => answer,
                    Err(TryRecvError::Empty | TryRecvError::Disconnected) => {
                        Err(io::Error::new(io::ErrorKind::TimedOut, "the mounts were not listed in time"))
                    }
                }
            }
        }
    }

    /// The last listing read; an error when none has been read, or once when the late one failed.
    fn last(&self) -> io::Result<Arc<[Listed]>> {
        if let Some(e) = lock(&self.shared.late_error).take() {
            return Err(e);
        }
        lock(&self.shared.last)
            .clone()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no listing of the mounts has been read"))
    }

    /// Starts the identity read of `listed` on a detached thread, unless one is outstanding for its key (then, with
    /// `again`, the key is asked for again when that read returns), or the ceiling is reached.
    fn start(
        &self,
        listed: &Listed,
        epoch: u64,
        again: bool,
        round: &Arc<AtomicBool>,
        tx: &Sender<(ReadKey, Entry)>,
    ) -> Start {
        {
            let mut inflight = lock(&self.shared.inflight);
            if inflight.contains(&listed.key) {
                if again {
                    lock(&self.shared.redo).insert(listed.key.clone());
                }
                return Start::Busy;
            }
            inflight.insert(listed.key.clone());
        }
        if self.shared.outstanding.fetch_add(1, Ordering::SeqCst) >= self.ceiling {
            self.shared.outstanding.fetch_sub(1, Ordering::SeqCst);
            lock(&self.shared.inflight).remove(&listed.key);
            tracing::trace!("mounts.over_ceiling");
            return Start::Full;
        }
        let shared = Arc::clone(&self.shared);
        let identify = Arc::clone(&self.identify);
        let listed = listed.clone();
        let round = Arc::clone(round);
        let tx = tx.clone();
        let key = listed.key.clone();
        let spawned = thread::Builder::new().name("mounts-identify".into()).spawn(move || {
            let volume = shown(&listed);
            super::threads::thread_started(&format!("identifying {volume}"));
            let mut slot = IdentitySlot { shared: Arc::clone(&shared), key: listed.key.clone(), panicking: true };
            let mut epoch = epoch;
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
                let late = round.load(Ordering::SeqCst);
                // Each identity read is a record (debug; info when it is slow or late): the volume, how it ended, its time.
                let outcome = entry.name();
                if late || began.elapsed() >= SLOW_IDENTIFY {
                    tracing::info!(volume = %volume, outcome, ms, late, "mounts.identify");
                } else {
                    tracing::debug!(volume = %volume, outcome, ms, late, "mounts.identify");
                }
                if shared.epoch.load(Ordering::SeqCst) == epoch {
                    record(&shared, &listed.key, &entry);
                } else {
                    // Not written, so the key is asked again (a key the listing lacks by then is forgotten instead).
                    owe_retry(&shared, &listed.key);
                }
                // The send fails only when the read has gone; its answer is in the cache already.
                let _ = tx.send((listed.key.clone(), entry));
                // Checked after the send: the read sets its flag before it takes what arrived, so either the read takes this
                // answer, or this check sees the flag and the hooks are called.
                if round.load(Ordering::SeqCst) {
                    tracing::info!(
                        kind = "identity",
                        volume = %volume,
                        outcome,
                        ms,
                        "mounts.late: an identity answered after its read's deadline; the table is rebuilt with it"
                    );
                    call_hooks(&shared);
                }
                if !finish_or_again(&shared, &listed.key) {
                    break;
                }
                epoch = shared.epoch.load(Ordering::SeqCst);
            }
            slot.panicking = false;
        });
        match spawned {
            Ok(_) => Start::Spawned,
            Err(_) => {
                self.shared.outstanding.fetch_sub(1, Ordering::SeqCst);
                lock(&self.shared.inflight).remove(&key);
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
            settled.insert(key, entry);
        }
    }
}

/// Writes an answer to the cache, and keeps the retry count of an unready key.
fn record(shared: &ReaderShared, key: &ReadKey, entry: &Entry) {
    lock(&shared.cache).insert(key.clone(), entry.clone());
    match entry {
        Entry::Unready => owe_retry(shared, key),
        _ => {
            lock(&shared.retries).remove(key);
        }
    }
}

/// Owes `key` another identity read, after the backoff of its failures so far and this one.
fn owe_retry(shared: &ReaderShared, key: &ReadKey) {
    let mut retries = lock(&shared.retries);
    let failures = retries.get(key).map_or(0, |(failures, _)| *failures).saturating_add(1);
    retries.insert(key.clone(), (failures, Instant::now() + UNREADY_RETRY.delay(failures)));
}

/// Ends the identity read of `key`: `true` when a read asked for it meanwhile (the caller runs it again), else the key is no
/// longer in flight. The check and the removal are one step under both locks, so no request is lost.
fn finish_or_again(shared: &ReaderShared, key: &ReadKey) -> bool {
    let mut inflight = lock(&shared.inflight);
    if lock(&shared.redo).remove(key) {
        return true;
    }
    inflight.remove(key);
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

/// Releases a listing's slot when its thread returns, or unwinds.
struct ListingSlot(Arc<ReaderShared>);

impl Drop for ListingSlot {
    fn drop(&mut self) {
        self.0.listing_busy.store(false, Ordering::SeqCst);
        self.0.outstanding.fetch_sub(1, Ordering::SeqCst);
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
            lock(&self.shared.inflight).remove(&self.key);
        }
        self.shared.outstanding.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Barrier, mpsc};

    use pg_model::rules::PathRules;

    use super::super::MountPoint;
    use super::*;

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
        SystemReader::new(Arc::new(listing), Arc::new(identify)).with_deadline(Duration::from_millis(300))
    }

    fn volumes(table: &MountTable) -> Vec<u64> {
        table.mounts().iter().map(|m| m.volume).collect()
    }

    #[test]
    fn a_read_identifies_each_volume_once_and_an_unchanged_one_is_not_read_again() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let listing = vec![listed(1, "C:"), listed(2, "D:")];
        let listing2 = listing.clone();
        let r = reader(
            move || Ok(listing2.clone()),
            move |l| {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(identity(volume_of(l)))
            },
        );
        let first = r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2, "both are cache misses");
        assert_eq!(volumes(&first).len(), 2);
        r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2, "an unchanged volume is not re-identified");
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
        r.read(&BTreeSet::new(), true).unwrap();
        calls.lock().unwrap().clear();
        let only_second: BTreeSet<ReadKey> = std::iter::once(listing[1].key.clone()).collect();
        r.read(&only_second, true).unwrap();
        assert_eq!(calls.lock().unwrap().len(), 1, "one volume named, one read");
    }

    #[test]
    fn one_hung_mount_does_not_hold_up_the_others() {
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let listing = vec![listed(1, "C:"), listed(2, "D:")];
        let l = listing.clone();
        let r = reader(
            move || Ok(l.clone()),
            move |l| {
                if l.key == listed(2, "D:").key {
                    let _ = lock_gate(&gate).recv();
                }
                Ok(identity(1))
            },
        );
        let started = Instant::now();
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(volumes(&table), [1], "the volume that answered is in the table");
        assert!(table.mount_of(2).is_none(), "the hung one is left out");
        assert!(started.elapsed() < Duration::from_secs(2), "the read waited for its deadline, not for the hang");
        let _ = release.send(());
    }

    fn lock_gate(gate: &Mutex<Receiver<()>>) -> std::sync::MutexGuard<'_, Receiver<()>> {
        lock(gate)
    }

    #[test]
    fn reads_of_different_volumes_run_in_parallel() {
        let barrier = Arc::new(Barrier::new(3));
        let listing = vec![listed(1, "A:"), listed(2, "B:"), listed(3, "C:")];
        let l = listing.clone();
        let gate = barrier.clone();
        let listing_fn: Listing = Arc::new(move || Ok(l.clone()));
        let identify_fn: Identify = Arc::new(move |l: &Listed| {
            gate.wait();
            Ok(identity(volume_of(l)))
        });
        let r = SystemReader::new(listing_fn, identify_fn).with_deadline(Duration::from_secs(5));
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(table.mounts().len(), 3, "the three waited at the barrier together: they ran in parallel");
    }

    #[test]
    fn a_volume_read_twice_while_its_read_is_outstanding_is_read_again_once_it_returns() {
        let (release, gate) = mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let calls = Arc::new(AtomicUsize::new(0));
        let listing = vec![listed(1, "C:")];
        let l = listing.clone();
        let (g, c) = (gate.clone(), calls.clone());
        let r = reader(
            move || Ok(l.clone()),
            move |_| {
                if c.fetch_add(1, Ordering::SeqCst) == 0 {
                    let _ = lock_gate(&g).recv();
                }
                Ok(identity(1))
            },
        );
        let key: BTreeSet<ReadKey> = keys(&listing);
        let _ = r.read(&key, true).unwrap();
        // The first read is hung: a second request for the key is asked for again, not started a second time.
        let _ = r.read(&key, true).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "one outstanding read per key");
        release.send(()).unwrap();
        wait_for(|| calls.load(Ordering::SeqCst) == 2 && lock(&r.shared.inflight).is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 2, "the dirty mark re-ran the read once");
    }

    #[test]
    fn eviction_never_clears_the_in_flight_set_so_a_returning_volume_is_one_thread() {
        let (release, gate) = mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let calls = Arc::new(AtomicUsize::new(0));
        let with = vec![listed(1, "C:")];
        let without: Vec<Listed> = Vec::new();
        let (g, c) = (gate.clone(), calls.clone());
        let current = Arc::new(Mutex::new(with.clone()));
        let cur = current.clone();
        let r = reader(
            move || Ok(cur.lock().unwrap().clone()),
            move |_| {
                c.fetch_add(1, Ordering::SeqCst);
                let _ = lock_gate(&g).recv();
                Ok(identity(1))
            },
        );
        let _ = r.read(&BTreeSet::new(), true).unwrap();
        *current.lock().unwrap() = without;
        let _ = r.read(&BTreeSet::new(), true).unwrap();
        *current.lock().unwrap() = with.clone();
        let _ = r.read(&keys(&with), true).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "the hung read is the only thread for its key");
        let _ = release.send(());
    }

    #[test]
    fn an_unready_entry_is_not_identified_on_a_relist_but_its_backoff_retries_it() {
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let listing = vec![listed(1, "C:")];
        let l = listing.clone();
        let r = reader(
            move || Ok(l.clone()),
            move |_| {
                c.fetch_add(1, Ordering::SeqCst);
                Err(io::Error::other("the name is bad"))
            },
        );
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert!(table.mount_of(1).is_none(), "a failed identity is unready, not a failed read");
        assert_eq!(table.unready().len(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "a relist makes no identify call for an unready entry");
        assert!(r.due(Instant::now()).is_empty(), "the first retry is not due yet");
        let due = r.due(Instant::now() + Duration::from_secs(6));
        assert_eq!(due, keys(&listing), "its backoff came due");
        r.read(&due, true).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2, "the backoff's retry identifies it");
    }

    #[test]
    fn a_resume_or_an_unmapped_event_identifies_nothing_that_is_cached() {
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let listing = vec![listed(1, "C:"), listed(2, "D:")];
        let l = listing.clone();
        let r = reader(
            move || Ok(l.clone()),
            move |l| {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(identity(volume_of(l)))
            },
        );
        r.read(&BTreeSet::new(), true).unwrap();
        r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn an_entry_the_listing_lacks_is_evicted_so_a_returning_volume_is_identified_again() {
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let current = Arc::new(Mutex::new(vec![listed(1, "C:")]));
        let cur = current.clone();
        let r = reader(
            move || Ok(cur.lock().unwrap().clone()),
            move |_| {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(identity(1))
            },
        );
        r.read(&BTreeSet::new(), true).unwrap();
        *current.lock().unwrap() = Vec::new();
        r.read(&BTreeSet::new(), true).unwrap();
        *current.lock().unwrap() = vec![listed(1, "C:")];
        r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2, "the returning volume is a miss");
    }

    #[test]
    fn a_late_answer_calls_the_hook_and_the_next_read_has_it() {
        let (release, gate) = mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let listing = vec![listed(1, "C:")];
        let l = listing.clone();
        let g = gate.clone();
        let r = reader(
            move || Ok(l.clone()),
            move |_| {
                let _ = lock_gate(&g).recv();
                Ok(identity(1))
            },
        );
        let fired = Arc::new(AtomicUsize::new(0));
        let hook_count = fired.clone();
        let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            hook_count.fetch_add(1, Ordering::SeqCst);
        });
        r.on_late(Arc::downgrade(&hook));
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert!(table.mount_of(1).is_none(), "late: not in this table");
        release.send(()).unwrap();
        wait_for(|| fired.load(Ordering::SeqCst) == 1);
        let next = r.read(&BTreeSet::new(), false).unwrap();
        assert!(next.mount_of(1).is_some(), "the late answer is in the cache for the next table");
        drop(hook);
    }

    #[test]
    fn a_hung_listing_is_bounded_and_at_most_one_is_outstanding() {
        let (release, gate) = mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let g = gate.clone();
        let r = reader(
            move || {
                let _ = lock_gate(&g).recv();
                Ok(Vec::new())
            },
            |_| Ok(identity(1)),
        );
        let started = Instant::now();
        let err = r.read(&BTreeSet::new(), true).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(2));
        let busy = r.read(&BTreeSet::new(), true).unwrap_err();
        assert_eq!(busy.kind(), io::ErrorKind::WouldBlock, "a second listing is not started while one hangs");
        release.send(()).unwrap();
    }

    /// A listing that answers after its read's deadline is used by the read its hook asks for, and the volumes it lists are
    /// identified then: they were never asked before.
    #[test]
    fn a_late_listing_is_read_from_and_its_volumes_are_identified() {
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let r = reader(
            move || {
                let _ = lock_gate(&gate).recv();
                Ok(vec![listed(1, "C:"), listed(2, "D:")])
            },
            |l| Ok(identity(volume_of(l))),
        );
        let late = Arc::new(AtomicUsize::new(0));
        let counted = late.clone();
        let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        r.on_late(Arc::downgrade(&hook));
        assert_eq!(r.read(&BTreeSet::new(), true).unwrap_err().kind(), io::ErrorKind::TimedOut);
        release.send(()).unwrap();
        wait_for(|| late.load(Ordering::SeqCst) == 1);
        let table = r.read(&BTreeSet::new(), false).unwrap();
        assert_eq!(volumes(&table), [1, 2], "the late listing's volumes are identified");
        drop(release);
    }

    /// A late listing that failed fails the read its hook asks for, once: the older listing that is kept is not taken for a
    /// fresh one.
    #[test]
    fn a_late_listing_that_failed_is_not_passed_off_as_the_kept_one() {
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let r = reader(
            move || {
                if c.fetch_add(1, Ordering::SeqCst) == 0 {
                    return Ok(vec![listed(1, "C:")]);
                }
                let _ = lock_gate(&gate).recv();
                Err(io::Error::other("the drive list is unreadable"))
            },
            |l| Ok(identity(volume_of(l))),
        );
        let late = Arc::new(AtomicUsize::new(0));
        let counted = late.clone();
        let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        r.on_late(Arc::downgrade(&hook));
        r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(r.read(&BTreeSet::new(), true).unwrap_err().kind(), io::ErrorKind::TimedOut);
        release.send(()).unwrap();
        wait_for(|| late.load(Ordering::SeqCst) == 1);
        assert!(r.read(&BTreeSet::new(), false).is_err(), "the late failure is told");
        assert_eq!(volumes(&r.read(&BTreeSet::new(), false).unwrap()), [1], "once: the kept listing serves the next");
    }

    /// The listing and the identities share one deadline: a slow listing leaves the identities what is left of it.
    #[test]
    fn one_deadline_covers_the_listing_and_the_identities() {
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let r = reader(
            || {
                thread::sleep(Duration::from_millis(200));
                Ok(vec![listed(1, "C:")])
            },
            move |_| {
                let _ = lock_gate(&gate).recv();
                Ok(identity(1))
            },
        )
        .with_deadline(Duration::from_millis(600));
        let started = Instant::now();
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert_eq!(table.unready().len(), 1);
        assert!(started.elapsed() < Duration::from_millis(780), "not a deadline each: {:?}", started.elapsed());
        drop(release);
    }

    #[test]
    fn a_volume_over_the_ceiling_is_unready_for_that_read() {
        let listing = vec![listed(1, "A:"), listed(2, "B:"), listed(3, "C:")];
        let l = listing.clone();
        let (release, gate) = mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let g = gate.clone();
        let r = reader(
            move || Ok(l.clone()),
            move |_| {
                let _ = lock_gate(&g).recv();
                Ok(identity(1))
            },
        )
        .with_ceiling(2);
        let table = r.read(&BTreeSet::new(), true).unwrap();
        assert!(table.mounts().is_empty(), "two hang, and the third is over the ceiling: nothing is in the table");
        assert_eq!(table.unready().len(), 3);
        let later = Instant::now() + Duration::from_secs(6);
        assert_eq!(r.due(later).len(), 1, "the one not asked is owed a retry");
        assert!(r.due(later).is_empty(), "it is due once");
        assert!(r.next_due().is_some_and(|at| at > later), "and then again after its next delay");
        for _ in 0..3 {
            let _ = release.send(());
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
        let l = listing.clone();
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

    /// Polls `done` until it holds or a few seconds pass: the detached threads finish on their own.
    fn wait_for(done: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(5);
        while !done() && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(done(), "the detached read did not finish");
    }
}
