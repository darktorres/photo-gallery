//! The Windows watch engine: a helper thread that keeps the device registrations equal to the listed volume links, and
//! reports what the registrations hear. It is generic over [`Registrar`], which is the system (`windows.rs`) or a fake in
//! tests, so the reconcile, the retries, the terminal failures and the stop run on every platform.
//!
//! The system's callbacks never block and never allocate: a hit sets a bit under a key the helper inserted before it
//! registered (the callback only ORs into an entry that exists), and the helper turns the bits into events outside any
//! callback. A registration is undone on the stopping thread, so `stop` never waits for the helper, which may be stuck in a
//! registration.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::mem;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::backoff::Backoff;

use super::types::{Event, EventKind, ReadKey, Sink, Watching};
use super::windows_facts::{self as facts, Reconciled};

/// A change a registration heard, as a bit: a mount, a dismount, a name change (a label or a mount point) and an encryption
/// state change. The order is the order events are reported in.
pub(super) const MOUNT: u8 = 1;
/// See [`MOUNT`].
pub(super) const DISMOUNT: u8 = 2;
/// See [`MOUNT`].
pub(super) const NAME_CHANGE: u8 = 4;
/// See [`MOUNT`].
pub(super) const FVE: u8 = 8;

/// A hit on a link's registration: `(link key, bits)`. Called on the system's thread, so it must not block or allocate.
pub(super) type Hit = Arc<dyn Fn(&str, u8) + Send + Sync>;
/// Wakes the helper to relist (an arrival or a removal of an interface, or a resume). Called on the system's thread.
pub(super) type Wake = Arc<dyn Fn() + Send + Sync>;

/// The system's side of the engine. Its calls may be made from the helper thread or from the stopping thread, never from
/// inside a callback of its own.
pub(super) trait Registrar: Send + Sync + 'static {
    /// One link's registration, undone by [`Registrar::unregister`].
    type Link: Send + 'static;
    /// The interface notification and the resume notification, held until the watch stops.
    type Arrivals: Send + 'static;

    /// Starts the arrival and removal notification, which calls `wake` on every change (and on a resume).
    fn arrivals(&self, wake: Wake) -> io::Result<Self::Arrivals>;
    /// Ends the arrivals (on the stopping thread).
    fn end_arrivals(&self, arrivals: Self::Arrivals);
    /// The volume links present now.
    fn present(&self) -> io::Result<Vec<String>>;
    /// Registers `link` for its changes, which `hit` reports. An error carries the OS code when it has one.
    fn register(&self, link: &str, hit: Hit) -> io::Result<Self::Link>;
    /// Undoes a registration.
    fn unregister(&self, link: Self::Link);
    /// The volume of a link now, when the system maps it (the mount manager makes its `Volume{GUID}` name after the arrival).
    fn key_of(&self, link: &str) -> Option<ReadKey>;
}

/// A registered link: its spelling as listed, and its registration.
struct Linked<L> {
    link: String,
    handle: L,
}

/// Everything the helper and the callbacks share, under one lock. Every map here is keyed by a volume link, so each holds
/// at most the volumes the system lists (a handful): the removals by key below are `retain`s over those, which cost what a
/// keyed `remove` would for so few entries, and which need no result to be dropped.
struct State<L> {
    /// Set by [`Watch::stop`]: no registration is made after it.
    stopped: bool,
    /// Set by a wake, a retry that is due, or the start: the next pass relists.
    relist: bool,
    /// The earliest retry scheduled (a failed listing, a failed registration, or a keyless arrival).
    retry_at: Option<Instant>,
    /// Failed listings in a row (the backoff's count).
    listing_failures: u32,
    /// The hits waiting, by link key. A key is present while its link is registered or being registered.
    pending: BTreeMap<String, u8>,
    /// The registered links, by key.
    links: BTreeMap<String, Linked<L>>,
    /// Failed registrations in a row, by key (the backoff's count).
    failures: BTreeMap<String, u32>,
    /// Links the system refuses for the caller's rights: not retried until they are gone from the listing.
    denied: BTreeSet<String>,
    /// Arrivals with no volume key yet, and how many looks have been made, by key.
    keyless: BTreeMap<String, u32>,
}

impl<L> State<L> {
    fn new() -> State<L> {
        State {
            stopped: false,
            relist: false,
            retry_at: None,
            listing_failures: 0,
            pending: BTreeMap::new(),
            links: BTreeMap::new(),
            failures: BTreeMap::new(),
            denied: BTreeSet::new(),
            keyless: BTreeMap::new(),
        }
    }

    /// Schedules a retry at `at`, or keeps the earlier one already set.
    fn schedule(&mut self, at: Instant) {
        self.retry_at = Some(self.retry_at.map_or(at, |old| old.min(at)));
    }
}

/// The state and its condition variable.
struct Shared<L> {
    state: Mutex<State<L>>,
    wake: Condvar,
}

fn lock<L>(shared: &Shared<L>) -> MutexGuard<'_, State<L>> {
    shared.state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits on the condition for at most `until` (or without a limit). The helper is marked idle meanwhile (`mount_events`):
/// it waits for the system's notifications by design.
fn sleep<'a, L>(cv: &Condvar, guard: MutexGuard<'a, State<L>>, until: Option<Duration>) -> MutexGuard<'a, State<L>> {
    let _idle = crate::mounts::threads::idle_for("mount_events");
    match until {
        Some(limit) => cv.wait_timeout(guard, limit).unwrap_or_else(PoisonError::into_inner).0,
        None => cv.wait(guard).unwrap_or_else(PoisonError::into_inner),
    }
}

/// The events of a set of hit bits, in their order.
fn kinds(mask: u8) -> impl Iterator<Item = EventKind> {
    [
        (MOUNT, EventKind::Mount),
        (DISMOUNT, EventKind::Dismount),
        (NAME_CHANGE, EventKind::NameChange),
        (FVE, EventKind::Fve),
    ]
    .into_iter()
    .filter(move |(bit, _)| mask & bit != 0)
    .map(|(_, kind)| kind)
}

/// The hit a registration gets: it sets its bits under its key, if the key is still pending.
fn make_hit<L: Send + 'static>(shared: &Arc<Shared<L>>) -> Hit {
    let shared = Arc::clone(shared);
    Arc::new(move |key: &str, mask: u8| {
        let mut st = lock(&shared);
        if let Some(bits) = st.pending.get_mut(key) {
            *bits |= mask;
            drop(st);
            shared.wake.notify_one();
        }
    })
}

/// The wake a notification makes: the next pass relists.
fn make_wake<L: Send + 'static>(shared: &Arc<Shared<L>>) -> Wake {
    let shared = Arc::clone(shared);
    Arc::new(move || {
        lock(&shared).relist = true;
        shared.wake.notify_one();
    })
}

/// Makes the registrations equal to the listed links, reporting each arrival and removal, and retries what failed.
fn reconcile<R: Registrar>(shared: &Shared<R::Link>, reg: &R, sink: &Sink, hit: &Hit, backoff: Backoff) {
    let now = Instant::now();
    let listed = match reg.present() {
        Ok(listed) => {
            lock(shared).listing_failures = 0;
            listed
        }
        Err(_) => {
            let mut st = lock(shared);
            st.listing_failures += 1;
            let delay = backoff.delay(st.listing_failures);
            st.schedule(now + delay);
            return;
        }
    };
    let listed_keys: BTreeSet<String> = listed.iter().map(|link| facts::link_key(link)).collect();
    let registered: BTreeSet<String> = lock(shared).links.keys().cloned().collect();
    let Reconciled { register, unregister } = facts::reconcile(&registered, &listed);

    {
        let mut st = lock(shared);
        st.denied.retain(|key| listed_keys.contains(key));
    }
    for key in unregister {
        let gone = {
            let mut st = lock(shared);
            st.pending.retain(|kept, _| kept != &key);
            st.keyless.retain(|kept, _| kept != &key);
            st.failures.retain(|kept, _| kept != &key);
            st.links.remove(&key)
        };
        if let Some(linked) = gone {
            let known = reg.key_of(&linked.link);
            reg.unregister(linked.handle);
            sink(Event { kind: EventKind::Removal, key: known });
        }
    }

    for link in register {
        let key = facts::link_key(&link);
        {
            let mut st = lock(shared);
            if st.stopped {
                return;
            }
            if st.denied.contains(&key) {
                continue;
            }
            st.pending.extend([(key.clone(), 0)]);
        }
        match reg.register(&link, Arc::clone(hit)) {
            Ok(handle) => {
                let known = reg.key_of(&link);
                let mut st = lock(shared);
                if st.stopped {
                    drop(st);
                    reg.unregister(handle);
                    return;
                }
                st.failures.retain(|kept, _| kept != &key);
                if known.is_none() {
                    st.keyless.extend([(key.clone(), 0)]);
                }
                let displaced = st.links.insert(key, Linked { link, handle });
                drop(st);
                // The key was not registered when this one was made, so nothing is displaced. If a registration was
                // there after all, it is undone here rather than leaked when its entry is replaced.
                if let Some(old) = displaced {
                    reg.unregister(old.handle);
                }
                sink(Event { kind: EventKind::Arrival, key: known });
            }
            Err(error) => {
                let mut st = lock(shared);
                st.pending.retain(|kept, _| kept != &key);
                if facts::is_terminal(error.raw_os_error()) {
                    st.denied.extend([key]);
                } else {
                    let failures = st.failures.entry(key).or_insert(0);
                    *failures += 1;
                    let delay = backoff.delay(*failures);
                    st.schedule(now + delay);
                }
            }
        }
    }

    // An arrival whose key the system has not made yet is looked for again, a bounded number of times.
    let keyless: Vec<(String, u32)> = lock(shared).keyless.iter().map(|(key, &looks)| (key.clone(), looks)).collect();
    for (key, looks) in keyless {
        let link = lock(shared).links.get(&key).map(|linked| linked.link.clone());
        let Some(link) = link else {
            lock(shared).keyless.retain(|kept, _| kept != &key);
            continue;
        };
        if let Some(known) = reg.key_of(&link) {
            lock(shared).keyless.retain(|kept, _| kept != &key);
            sink(Event { kind: EventKind::Arrival, key: Some(known) });
        } else if facts::keyless_retry_due(looks) {
            let mut st = lock(shared);
            st.keyless.extend([(key, looks + 1)]);
            let delay = backoff.delay(looks + 1);
            st.schedule(now + delay);
        } else {
            lock(shared).keyless.retain(|kept, _| kept != &key);
        }
    }
}

/// The helper: waits for a wake, a hit or a due retry, then relists and reports the hits.
fn helper<R: Registrar>(shared: Arc<Shared<R::Link>>, reg: Arc<R>, sink: Sink, hit: Hit, backoff: Backoff) {
    loop {
        let (relist, hits) = {
            let mut st = lock(&shared);
            loop {
                if st.stopped {
                    return;
                }
                if st.retry_at.is_some_and(|at| at <= Instant::now()) {
                    st.retry_at = None;
                    st.relist = true;
                }
                if st.relist || st.pending.values().any(|&bits| bits != 0) {
                    break;
                }
                let until = st.retry_at.map(|at| at.saturating_duration_since(Instant::now()));
                st = sleep(&shared.wake, st, until);
            }
            let relist = mem::take(&mut st.relist);
            let mut hits = Vec::new();
            for (key, bits) in st.pending.iter_mut() {
                if *bits != 0 {
                    hits.push((key.clone(), mem::take(bits)));
                }
            }
            (relist, hits)
        };
        if relist {
            let began = Instant::now();
            reconcile(&shared, &*reg, &sink, &hit, backoff);
            let (links, retry) = {
                let st = lock(&shared);
                (st.links.len(), st.retry_at.is_some())
            };
            tracing::debug!(
                links,
                retry,
                ms = crate::mounts::threads::millis(began.elapsed()),
                "mounts.reconcile: the device notifications' registrations were matched to the volumes"
            );
        }
        for (key, bits) in hits {
            let link = lock(&shared).links.get(&key).map(|linked| linked.link.clone());
            let Some(link) = link else { continue };
            let known = reg.key_of(&link);
            for kind in kinds(bits) {
                sink(Event { kind, key: known.clone() });
            }
        }
    }
}

/// A running watch over a registrar: stopped by [`Watching::stop`], or by dropping it.
pub(super) struct Watch<R: Registrar> {
    shared: Arc<Shared<R::Link>>,
    reg: Arc<R>,
    arrivals: Option<R::Arrivals>,
    helper: Option<JoinHandle<()>>,
}

/// Starts a watch: the arrivals first (so nothing that happens after the listing is missed), then the helper, which relists
/// at once. An error when the arrivals cannot be started (nothing is left running).
pub(super) fn start<R: Registrar>(registrar: R, sink: Sink, backoff: Backoff) -> io::Result<Box<dyn Watching>> {
    let shared = Arc::new(Shared { state: Mutex::new(State::new()), wake: Condvar::new() });
    let reg = Arc::new(registrar);
    let arrivals = reg.arrivals(make_wake(&shared))?;
    let hit = make_hit(&shared);
    lock(&shared).relist = true;
    let helper_shared = Arc::clone(&shared);
    let helper_reg = Arc::clone(&reg);
    let spawned = std::thread::Builder::new().name("mount-events".into()).spawn(move || {
        crate::mounts::threads::thread_started("watching the device notifications");
        helper(helper_shared, helper_reg, sink, hit, backoff);
    });
    match spawned {
        Ok(helper) => Ok(Box::new(Watch { shared, reg, arrivals: Some(arrivals), helper: Some(helper) })),
        Err(error) => {
            reg.end_arrivals(arrivals);
            Err(error)
        }
    }
}

impl<R: Registrar> Watch<R> {
    /// Marks the watch stopped and takes its registrations, or `None` when it was stopped already. The lock is taken
    /// and released here, so the registrations are undone outside it (see [`Watch::end`]).
    fn begin_stop(&mut self) -> Option<BTreeMap<String, Linked<R::Link>>> {
        let mut st = lock(&self.shared);
        if st.stopped {
            return None;
        }
        st.stopped = true;
        Some(mem::take(&mut st.links))
    }

    /// Undoes the registrations [`Watch::begin_stop`] took, and ends the arrivals and the helper.
    fn end(&mut self, links: BTreeMap<String, Linked<R::Link>>) {
        self.shared.wake.notify_all();
        // Undone here, on this thread, and not by the helper: the helper may be stuck in a registration.
        for (_, linked) in links {
            self.reg.unregister(linked.handle);
        }
        if let Some(arrivals) = self.arrivals.take() {
            self.reg.end_arrivals(arrivals);
        }
        // The helper is detached: it sees `stopped` and returns, when it is next free.
        drop(self.helper.take());
    }
}

impl<R: Registrar> Watching for Watch<R> {
    fn stop(&mut self) -> io::Result<()> {
        // A stop after the watch has ended does nothing. Nothing here can fail: the registrations are undone on this
        // thread, and the helper is detached rather than joined, so there is no thread whose panic a stop would report.
        if let Some(links) = self.begin_stop() {
            self.end(links);
        }
        Ok(())
    }

    fn degraded(&self) -> bool {
        let st = lock(&self.shared);
        st.listing_failures > 0 || !st.denied.is_empty() || !st.failures.is_empty()
    }
}

impl<R: Registrar> Drop for Watch<R> {
    fn drop(&mut self) {
        // Nothing is left to tell when a drop finds the watch stopped already, so the stop is made only when it is not.
        if let Some(links) = self.begin_stop() {
            self.end(links);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::testing::Calls;

    /// What the fake system holds.
    #[derive(Default)]
    struct World {
        listed: Vec<String>,
        listing_fails: bool,
        denied: Vec<String>,
        keys: BTreeMap<String, ReadKey>,
        hits: Vec<(String, Hit)>,
        registered: Vec<String>,
        unregistered: Vec<String>,
        wake: Option<Wake>,
        present_calls: usize,
        register_calls: BTreeMap<String, usize>,
        fail_once: BTreeMap<String, i32>,
    }

    #[derive(Clone)]
    struct Fake(Arc<Mutex<World>>);

    fn world(f: impl FnOnce(&mut World)) -> Arc<Mutex<World>> {
        let mut w = World::default();
        f(&mut w);
        Arc::new(Mutex::new(w))
    }

    impl Registrar for Fake {
        type Link = String;
        type Arrivals = ();

        fn arrivals(&self, wake: Wake) -> io::Result<()> {
            self.0.lock().map_err(|_| io::Error::other("the fake's lock is poisoned"))?.wake = Some(wake);
            Ok(())
        }

        fn end_arrivals(&self, _: ()) {}

        fn present(&self) -> io::Result<Vec<String>> {
            let mut w = self.0.lock().map_err(|_| io::Error::other("the fake's lock is poisoned"))?;
            w.present_calls += 1;
            if w.listing_fails {
                return Err(io::Error::other("the listing failed"));
            }
            Ok(w.listed.clone())
        }

        fn register(&self, link: &str, hit: Hit) -> io::Result<String> {
            let mut w = self.0.lock().map_err(|_| io::Error::other("the fake's lock is poisoned"))?;
            *w.register_calls.entry(link.to_string()).or_insert(0) += 1;
            if let Some(code) = w.fail_once.remove(link) {
                return Err(io::Error::from_raw_os_error(code));
            }
            if w.denied.iter().any(|d| d.eq_ignore_ascii_case(link)) {
                return Err(io::Error::from_raw_os_error(5));
            }
            w.hits.push((link.to_string(), hit));
            w.registered.push(link.to_string());
            Ok(link.to_string())
        }

        fn unregister(&self, link: String) {
            self.0.lock().unwrap().unregistered.push(link);
        }

        fn key_of(&self, link: &str) -> Option<ReadKey> {
            self.0.lock().unwrap().keys.get(link).cloned()
        }
    }

    fn events() -> (Sink, Arc<Mutex<Vec<Event>>>) {
        let out = Arc::new(Mutex::new(Vec::new()));
        let sink_out = Arc::clone(&out);
        (Arc::new(move |event| sink_out.lock().unwrap().push(event)), out)
    }

    /// Polls until `cond` holds, for at most five seconds.
    fn wait_for(cond: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cond() {
            assert!(Instant::now() < deadline, "the condition did not hold in time");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn quick() -> Backoff {
        Backoff::new(Duration::from_millis(1), Duration::from_millis(2))
    }

    fn wake_it(world: &Arc<Mutex<World>>) {
        let wake = world.lock().unwrap().wake.clone().expect("the arrivals were started");
        wake();
    }

    #[test]
    fn the_listed_links_are_registered_at_start_and_each_arrival_is_reported() {
        let world = world(|w| w.listed = vec![r"\\?\Vol#1".into(), r"\\?\Vol#2".into()]);
        let (sink, out) = events();
        let mut watch = start(Fake(Arc::clone(&world)), sink, quick()).unwrap();
        wait_for(|| out.lock().unwrap().len() == 2);
        assert_eq!(world.lock().unwrap().registered.len(), 2);
        assert!(out.lock().unwrap().iter().all(|e| e.kind == EventKind::Arrival));
        watch.stop().expect("the watch stops");
        watch.stop().expect("stopping twice is not a second stop, and not an error");
    }

    #[test]
    fn a_new_link_is_registered_and_a_gone_one_is_unregistered_after_a_wake() {
        let world = world(|w| w.listed = vec![r"\\?\Vol#1".into()]);
        let (sink, out) = events();
        let mut watch = start(Fake(Arc::clone(&world)), sink, quick()).unwrap();
        wait_for(|| out.lock().unwrap().len() == 1);
        {
            let mut w = world.lock().unwrap();
            w.listed = vec![r"\\?\VOL#2".into()];
        }
        wake_it(&world);
        wait_for(|| world.lock().unwrap().unregistered.len() == 1);
        assert_eq!(
            world.lock().unwrap().unregistered,
            vec![r"\\?\Vol#1".to_string()],
            "the spelling it was registered under"
        );
        assert!(out.lock().unwrap().iter().any(|e| e.kind == EventKind::Removal));
        watch.stop().expect("the watch stops");
    }

    #[test]
    fn a_hit_reports_its_kinds_under_the_links_volume() {
        let world = world(|w| {
            w.listed = vec![r"\\?\Vol#1".into()];
            w.keys.extend([(r"\\?\Vol#1".into(), ReadKey::volume_guid(r"\\?\Volume{1}\"))]);
        });
        let (sink, out) = events();
        let mut watch = start(Fake(Arc::clone(&world)), sink, quick()).unwrap();
        wait_for(|| out.lock().unwrap().len() == 1);
        let hit = world.lock().unwrap().hits[0].1.clone();
        hit(&facts::link_key(r"\\?\Vol#1"), MOUNT | NAME_CHANGE);
        wait_for(|| out.lock().unwrap().len() == 3);
        let got = out.lock().unwrap().clone();
        assert_eq!(got[1].kind, EventKind::Mount);
        assert_eq!(got[2].kind, EventKind::NameChange);
        assert_eq!(got[1].key, Some(ReadKey::volume_guid(r"\\?\Volume{1}\")));
        watch.stop().expect("the watch stops");
    }

    #[test]
    fn a_hit_on_a_link_that_is_gone_is_dropped() {
        let world = world(|w| w.listed = vec![r"\\?\Vol#1".into()]);
        let (sink, out) = events();
        let mut watch = start(Fake(Arc::clone(&world)), sink, quick()).unwrap();
        wait_for(|| out.lock().unwrap().len() == 1);
        let hit = world.lock().unwrap().hits[0].1.clone();
        hit("\\\\?\\vol#9", MOUNT);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(out.lock().unwrap().len(), 1, "no key is pending for it");
        watch.stop().expect("the watch stops");
    }

    #[test]
    fn a_failed_registration_is_retried_and_a_good_one_clears_the_degradation() {
        let world = world(|w| {
            w.listed = vec![r"\\?\Vol#1".into()];
            w.fail_once.extend([(r"\\?\Vol#1".into(), 2)]);
        });
        let (sink, out) = events();
        let mut watch = start(Fake(Arc::clone(&world)), sink, quick()).unwrap();
        wait_for(|| out.lock().unwrap().len() == 1);
        assert_eq!(world.lock().unwrap().register_calls[r"\\?\Vol#1"], 2, "the first try failed, the retry registered");
        assert!(!watch.degraded(), "the failure is cleared by the retry");
        watch.stop().expect("the watch stops");
    }

    #[test]
    fn an_access_denied_link_is_not_retried_and_the_watch_is_degraded() {
        let world = world(|w| {
            w.listed = vec![r"\\?\Vol#1".into()];
            w.denied = vec![r"\\?\Vol#1".into()];
        });
        let (sink, _out) = events();
        let mut watch = start(Fake(Arc::clone(&world)), sink, quick()).unwrap();
        wait_for(|| world.lock().unwrap().register_calls.get(r"\\?\Vol#1").is_some_and(|&n| n >= 1));
        wake_it(&world);
        wake_it(&world);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(world.lock().unwrap().register_calls[r"\\?\Vol#1"], 1, "denied: never tried again");
        assert!(watch.degraded());
        watch.stop().expect("the watch stops");
    }

    #[test]
    fn a_failed_listing_is_retried_by_the_backoff() {
        let world = world(|w| w.listing_fails = true);
        let (sink, _out) = events();
        let mut watch = start(Fake(Arc::clone(&world)), sink, quick()).unwrap();
        wait_for(|| world.lock().unwrap().present_calls >= 3);
        assert!(watch.degraded());
        world.lock().unwrap().listing_fails = false;
        wait_for(|| !watch.degraded());
        watch.stop().expect("the watch stops");
    }

    #[test]
    fn an_arrival_with_no_key_is_looked_for_at_most_six_times_more() {
        let world = world(|w| w.listed = vec![r"\\?\Vol#1".into()]);
        let (sink, out) = events();
        let mut watch = start(Fake(Arc::clone(&world)), sink, quick()).unwrap();
        wait_for(|| out.lock().unwrap().len() == 1);
        let looks = 1 + usize::try_from(facts::KEYLESS_ATTEMPTS).unwrap();
        wait_for(|| world.lock().unwrap().present_calls == looks);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(world.lock().unwrap().present_calls, looks, "the looks stop after the sixth");
        assert_eq!(out.lock().unwrap().len(), 1, "no key came, so no later arrival");
        watch.stop().expect("the watch stops");
    }

    #[test]
    fn a_key_that_comes_late_is_reported_as_an_arrival_with_it() {
        let world = world(|w| w.listed = vec![r"\\?\Vol#1".into()]);
        let (sink, out) = events();
        let mut watch = start(Fake(Arc::clone(&world)), sink, quick()).unwrap();
        wait_for(|| out.lock().unwrap().len() == 1);
        world.lock().unwrap().keys.extend([(r"\\?\Vol#1".into(), ReadKey::volume_guid(r"\\?\Volume{7}\"))]);
        wait_for(|| out.lock().unwrap().len() == 2);
        assert_eq!(out.lock().unwrap()[1].key, Some(ReadKey::volume_guid(r"\\?\Volume{7}\")));
        watch.stop().expect("the watch stops");
    }

    #[test]
    fn stop_unregisters_on_the_stopping_thread_and_no_registration_is_made_after_it() {
        let world = world(|w| w.listed = vec![r"\\?\Vol#1".into(), r"\\?\Vol#2".into()]);
        let (sink, out) = events();
        let mut watch = start(Fake(Arc::clone(&world)), sink, quick()).unwrap();
        wait_for(|| out.lock().unwrap().len() == 2);
        watch.stop().expect("the watch stops");
        assert_eq!(world.lock().unwrap().unregistered.len(), 2, "every link is undone by the stop");
        wake_it(&world);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(world.lock().unwrap().registered.len(), 2, "a wake after the stop registers nothing");
    }

    #[test]
    fn a_failing_arrivals_start_is_an_error_and_starts_nothing() {
        struct NoArrivals(Arc<Calls>);
        impl Registrar for NoArrivals {
            type Link = ();
            type Arrivals = ();
            fn arrivals(&self, _: Wake) -> io::Result<()> {
                Err(io::Error::from(io::ErrorKind::Unsupported))
            }
            fn end_arrivals(&self, _: ()) {}
            fn present(&self) -> io::Result<Vec<String>> {
                self.0.bump();
                Ok(Vec::new())
            }
            fn register(&self, _: &str, _: Hit) -> io::Result<()> {
                Ok(())
            }
            fn unregister(&self, _: ()) {}
            fn key_of(&self, _: &str) -> Option<ReadKey> {
                None
            }
        }
        let calls = Arc::new(Calls::default());
        let (sink, _out) = events();
        let result = start(NoArrivals(Arc::clone(&calls)), sink, quick());
        assert_eq!(result.err().map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
        std::thread::sleep(Duration::from_millis(10));
        assert_eq!(calls.get(), 0, "no helper ran");
    }
}
