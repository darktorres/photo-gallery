//! A thread that does work when it is woken: the app's background job, the file writer. The body runs on the thread
//! and asks its [`Waker`] for the next wake (work to do, or the idle time passed, or a quit). `wake` and `stop` are
//! called from elsewhere, and the thread ends when its body returns.
//!
//! A wake carries a tag that names who asked for it ([`Service::wake_by`], [`Notifier::wake_by`]): the body reads the tag
//! of the wake its wait took ([`Waker::woken_by`]), so the log says what started each unit of work (a lane's `lane.wait`
//! names it as `woken_by`). Wakes that arrive together are one wake: the first tag is kept and the rest are counted.
//!
//! The thread runs in a span of its own, which the caller declares with `pg_span::resident!`: a root span, for the
//! service's life. It does not adopt the span its caller is in, which would keep that span (a step of the app's open, a
//! round) open for as long as the service lives and make it look stalled whenever the service waits for work.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The tag of a wake whose caller named none ([`Service::wake`], [`Notifier::wake`]).
pub const UNSPECIFIED: &str = "unspecified";

/// The tag of the wake a service starts with: its body's first wait returns at once.
pub const START: &str = "start";

/// The wakes asked for and not yet taken by the body's wait, and the ones its last wait took.
struct Wakes {
    /// Whether a wake is pending (set by `wake_by`, cleared by the body's wait).
    pending: bool,
    /// The tag of the first pending wake.
    by: &'static str,
    /// The pending wakes, the first included (wakes that arrive together are one).
    count: u32,
    /// What the body's last wait took: the first tag and the count. `None` when it took no wake (the idle time passed).
    taken: Option<(&'static str, u32)>,
    /// Whether the body is in its wait now. Set and cleared under the lock the wakes are taken under, so a wake is never
    /// seen as neither pending nor being worked on.
    waiting: bool,
}

impl Wakes {
    /// Asks for a wake tagged `by`: the first pending tag stays, and the count goes up.
    fn ask(&mut self, by: &'static str) {
        if !self.pending {
            self.pending = true;
            self.by = by;
            self.count = 0;
        }
        self.count = self.count.saturating_add(1);
    }

    /// Takes the pending wake, if there is one: `true` when there was. What it took is kept in `taken`.
    fn take(&mut self) -> bool {
        let pending = std::mem::take(&mut self.pending);
        self.taken = pending.then_some((self.by, self.count));
        self.count = 0;
        pending
    }
}

struct Shared {
    /// Set by `wake`, cleared by the body's wait.
    woken: Mutex<Wakes>,
    ready: Condvar,
    quit: AtomicBool,
    /// Set when the body has returned (or panicked), and signalled, so a bounded stop can wait for it.
    exited: Mutex<bool>,
    exited_signal: Condvar,
}

impl Shared {
    fn wakes(&self) -> MutexGuard<'_, Wakes> {
        self.woken.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks the body for a wake tagged `by`, and signals its wait.
    fn wake_by(&self, by: &'static str) {
        self.wakes().ask(by);
        self.ready.notify_one();
    }
}

/// Marks the thread as exited when the body's frame is left, by a return or by a panic.
struct Exit(Arc<Shared>);

impl Drop for Exit {
    fn drop(&mut self) {
        *self.0.exited.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.0.exited_signal.notify_all();
    }
}

/// Why the body's wait returned.
#[derive(Debug, PartialEq, Eq)]
pub enum Woke {
    /// Something was asked for since the last wait.
    Work,
    /// The idle time passed with nothing asked for (only with a timeout).
    Idle,
    /// The service is stopping: the body returns.
    Quit,
}

/// The body's side of the wake-up.
pub struct Waker<'a> {
    shared: &'a Arc<Shared>,
}

/// A handle that wakes the body from anywhere: clonable, and sent to other threads (a probe that answers wakes the
/// writer). The body takes one from its [`Waker`]; a wake through it is the same as [`Service::wake`].
#[derive(Clone)]
pub struct Notifier {
    shared: Arc<Shared>,
}

impl Notifier {
    /// Asks the body for a wake: its wait returns [`Woke::Work`] (or at once, if it is not waiting). The wake's tag is
    /// [`UNSPECIFIED`]; a caller that can name itself uses [`Notifier::wake_by`].
    pub fn wake(&self) {
        self.wake_by(UNSPECIFIED);
    }

    /// [`Notifier::wake`], tagged `by`: the body's wait reads the tag ([`Waker::woken_by`]).
    pub fn wake_by(&self, by: &'static str) {
        self.shared.wake_by(by);
    }
}

impl Waker<'_> {
    /// A handle that wakes this body from another thread.
    pub fn notifier(&self) -> Notifier {
        Notifier { shared: Arc::clone(self.shared) }
    }

    /// Wait for work, the quit, or, with `idle`, that long. Work asked for before the wait returns at once. The thread is
    /// marked idle with the reason "wake" while it waits; [`Waker::wait_for`] names another.
    pub fn wait(&self, idle: Option<Duration>) -> Woke {
        self.wait_for(idle, "wake")
    }

    /// [`Waker::wait`], with the thread marked idle for `reason` while it waits (`pg_span::idle_for`): what the snapshot
    /// says the thread is waiting for (a lane's `idle`, `busy_retry` or `backoff`).
    pub fn wait_for(&self, idle: Option<Duration>, reason: &'static str) -> Woke {
        // The deadline is kept across the condvar's returns: a return with no wake (a spurious one) waits again, so an idle
        // wait ends at the wake, the quit, or the time, and never early.
        let deadline = idle.map(|timeout| Instant::now() + timeout);
        let mut woken = self.shared.wakes();
        woken.waiting = true;
        while !woken.pending && !self.quitting() {
            let _idle = pg_span::idle_for(reason);
            woken = match deadline {
                None => self.shared.ready.wait(woken).unwrap_or_else(PoisonError::into_inner),
                Some(deadline) => {
                    let Some(left) = deadline.checked_duration_since(Instant::now()) else { break };
                    self.shared.ready.wait_timeout(woken, left).unwrap_or_else(PoisonError::into_inner).0
                }
            };
        }
        woken.waiting = false;
        if self.quitting() {
            woken.taken = None;
            return Woke::Quit;
        }
        if woken.take() { Woke::Work } else { Woke::Idle }
    }

    /// The tag of the wake the last wait took (the first, when several came together), or `None` when it took none (the
    /// idle time passed, or the service is quitting).
    pub fn woken_by(&self) -> Option<&'static str> {
        self.shared.wakes().taken.map(|(by, _)| by)
    }

    /// How many wakes the last wait took together (0 when it took none).
    pub fn wakes(&self) -> u32 {
        self.shared.wakes().taken.map_or(0, |(_, count)| count)
    }

    /// Whether the service is stopping (checked between units of work, so a body can end early).
    pub fn quitting(&self) -> bool {
        self.shared.quit.load(Ordering::SeqCst)
    }
}

/// A thread that runs a body, woken by its waker and stopped when the service is stopped or dropped.
pub struct Service {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Service {
    /// Start the thread `name`, running `body` inside `span` (the service's resident span, `pg_span::resident!`), which
    /// the thread holds entered until the body returns. An error if the thread can't be spawned (the body is not run).
    pub fn start(
        name: &str,
        span: tracing::Span,
        body: impl FnOnce(&Waker) + Send + 'static,
    ) -> std::io::Result<Service> {
        // Woken from the start: the body's first wait returns at once, so a new service does its first pass.
        let shared = Arc::new(Shared {
            woken: Mutex::new(Wakes { pending: true, by: START, count: 1, taken: None, waiting: false }),
            ready: Condvar::new(),
            quit: AtomicBool::new(false),
            exited: Mutex::new(false),
            exited_signal: Condvar::new(),
        });
        let job = shared.clone();
        let thread = std::thread::Builder::new().name(name.into()).spawn(move || {
            let _resident = span.entered();
            let _exit = Exit(job.clone());
            body(&Waker { shared: &job });
        })?;
        Ok(Service { shared, thread: Mutex::new(Some(thread)) })
    }

    /// Ask the body for a wake: it returns from its wait with [`Woke::Work`]. The wake's tag is [`UNSPECIFIED`]; a caller
    /// that can name itself uses [`Service::wake_by`].
    pub fn wake(&self) {
        self.wake_by(UNSPECIFIED);
    }

    /// [`Service::wake`], tagged `by` (a static name of the caller: `route`, `stamp`, `park`): the body's wait reads it
    /// ([`Waker::woken_by`]), so the log says what started the body's next unit of work.
    pub fn wake_by(&self, by: &'static str) {
        self.shared.wake_by(by);
    }

    /// Whether the body is still running: `false` once it has returned, or ended by a panic it didn't catch (a
    /// writer whose own loop panicked), so that whoever waits for its work can stop waiting.
    pub fn is_running(&self) -> bool {
        !*self.shared.exited.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the body waits with nothing asked of it: every wake so far was taken, and the work it started has ended.
    /// `false` before the body's first wait, and from a wake until the body is back in its wait.
    pub fn is_idle(&self) -> bool {
        let woken = self.shared.wakes();
        woken.waiting && !woken.pending
    }

    /// Ask the body to return at its next wait (or as soon as it checks [`Waker::quitting`]).
    pub fn quit(&self) {
        // Under the lock, so a body between its check and its wait can't miss it.
        let _woken = self.shared.wakes();
        self.shared.quit.store(true, Ordering::SeqCst);
        self.shared.ready.notify_all();
    }

    /// Quit, and wait for the thread to end, for at most `timeout`. `false` if it is still running then: the thread is
    /// detached (its handle is given up), so [`Service::stop`] and the drop do not wait for it, and it ends with the
    /// process. A later bounded stop still waits on the exit signal. Idempotent.
    pub fn stop_within(&self, timeout: Duration) -> bool {
        self.quit();
        let exited = self.shared.exited.lock().unwrap_or_else(PoisonError::into_inner);
        let (exited, _) = self
            .shared
            .exited_signal
            .wait_timeout_while(exited, timeout, |done| !*done)
            .unwrap_or_else(PoisonError::into_inner);
        let finished = *exited;
        drop(exited);
        let handle = self.thread.lock().unwrap_or_else(PoisonError::into_inner).take();
        if finished {
            if let Some(thread) = handle {
                logged_join(thread);
            }
        } else {
            drop(handle);
        }
        finished
    }

    /// Quit, and wait for the thread to end. Idempotent; dropping the service does it too. A service whose bounded stop
    /// ([`Service::stop_within`]) timed out is detached, and is not waited for.
    pub fn stop(&self) {
        self.quit();
        let thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(thread) = thread {
            logged_join(thread);
        }
    }
}

/// Waits for a body's thread to end. A body that panicked is logged here: `stop`, `stop_within` and the drop return
/// nothing a caller could act on, and the panic is the body's own failure, not the stopper's.
fn logged_join(thread: JoinHandle<()>) {
    if let Err(payload) = thread.join() {
        tracing::error!(panic = crate::panics::message(&*payload), "service.body_panicked");
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// Waits for the test's release of the body: a message, or the sender dropped, which releases it as well. The body
    /// goes on either way, so both results are the same to it.
    fn released(rx: &mpsc::Receiver<()>) {
        rx.recv().unwrap_or(());
    }

    #[test]
    fn the_body_runs_for_each_wake_and_returns_on_quit() {
        // One entry per run of the body: the body's thread is the only writer, and the test reads the count.
        let runs = Arc::new(Mutex::new(Vec::new()));
        let counted = runs.clone();
        let service = Service::start("test", pg_span::resident!("service.test"), move |waker| {
            while waker.wait(None) == Woke::Work {
                counted.lock().unwrap().push(());
            }
        })
        .unwrap();
        // The first wait returns at once (started woken); the others wait for a wake.
        pg_testkit::wait_until(Duration::from_secs(5), || "the body ran once", || !runs.lock().unwrap().is_empty());
        service.wake();
        service.wake();
        assert!(service.stop_within(Duration::from_secs(5)));
        assert!(!runs.lock().unwrap().is_empty());
    }

    /// A service is idle only once its body is back in its wait: not from a wake on, however long the work it starts takes.
    #[test]
    fn a_service_is_idle_only_while_its_body_waits_with_no_wake_pending() {
        let (begun_tx, begun_rx) = mpsc::channel();
        let (end_tx, end_rx) = mpsc::channel::<()>();
        let service = Service::start("test", pg_span::resident!("service.test"), move |waker| {
            while waker.wait(None) == Woke::Work {
                begun_tx.send(()).expect("the test holds the receiver until it has stopped the body");
                released(&end_rx);
            }
        })
        .unwrap();
        let wait = Duration::from_secs(5);
        begun_rx.recv_timeout(wait).unwrap();
        assert!(!service.is_idle(), "the body works on the start's wake");
        service.wake();
        end_tx.send(()).unwrap();
        // The wake asked for during the work is taken next, so the body is not idle between the two.
        begun_rx.recv_timeout(wait).unwrap();
        assert!(!service.is_idle(), "the body works on the second wake");
        end_tx.send(()).unwrap();
        pg_testkit::wait_until(wait, || "the body to wait again", || service.is_idle());
        service.wake();
        assert!(!service.is_idle(), "a wake ends the idle time at once, taken or not");
        begun_rx.recv_timeout(wait).unwrap();
        drop(end_tx);
        assert!(service.stop_within(wait));
    }

    /// A notifier wakes the body's wait from another thread, as a probe that answers does; and a wake through it is
    /// the same as the service's own.
    #[test]
    fn a_notifier_wakes_the_body_from_another_thread() {
        let (notifier_tx, notifier_rx) = mpsc::channel();
        let (woke_tx, woke_rx) = mpsc::channel();
        let service = Service::start("test", pg_span::resident!("service.test"), move |waker| {
            notifier_tx.send(waker.notifier()).expect("the test waits for the notifier");
            // The first wait returns for the start's own wake; the second is the one the notifier makes.
            assert_eq!(waker.wait(Some(Duration::from_secs(5))), Woke::Work, "the start's own wake");
            woke_tx.send(waker.wait(Some(Duration::from_secs(5)))).expect("the test waits for the second wake");
        })
        .unwrap();
        let notifier = notifier_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let other = notifier;
        let waker = std::thread::spawn(move || other.wake());
        // The second wait returns as Work from the notifier's wake, not as Idle after the five seconds.
        let woke = woke_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(woke, Woke::Work);
        waker.join().unwrap();
        drop(service);
    }

    /// The body reads who woke it: the start's own wake first, then the first tag of the wakes that came together, with
    /// their count; an idle return took no wake.
    #[test]
    fn the_body_reads_the_tag_and_the_count_of_the_wake_it_took() {
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let (seen_tx, seen_rx) = mpsc::channel();
        let service = Service::start("test", pg_span::resident!("service.test"), move |waker| {
            let first = waker.wait(None);
            seen_tx.send((first, waker.woken_by(), waker.wakes())).expect("the test reads each wake");
            // The test wakes twice while the body waits for its go, so the next wait takes both at once.
            released(&go_rx);
            let second = waker.wait_for(None, "test");
            seen_tx.send((second, waker.woken_by(), waker.wakes())).expect("the test reads each wake");
            let third = waker.wait(Some(Duration::from_millis(5)));
            seen_tx.send((third, waker.woken_by(), waker.wakes())).expect("the test reads each wake");
        })
        .unwrap();
        let five = Duration::from_secs(5);
        assert_eq!(seen_rx.recv_timeout(five).unwrap(), (Woke::Work, Some(START), 1));
        service.wake_by("first");
        service.wake();
        go_tx.send(()).unwrap();
        assert_eq!(seen_rx.recv_timeout(five).unwrap(), (Woke::Work, Some("first"), 2));
        assert_eq!(seen_rx.recv_timeout(five).unwrap(), (Woke::Idle, None, 0));
        service.stop();
    }

    #[test]
    fn an_idle_wait_times_out_without_work() {
        let (tx, rx) = mpsc::channel();
        let service = Service::start("test", pg_span::resident!("service.test"), move |waker| {
            let first = waker.wait(Some(Duration::from_millis(5)));
            let second = waker.wait(Some(Duration::from_millis(5)));
            tx.send((first, second)).expect("the test waits for both waits");
        })
        .unwrap();
        // Started woken: the first wait is Work, the second, with nothing asked for, is Idle.
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), (Woke::Work, Woke::Idle));
        service.stop();
    }

    #[test]
    fn a_body_that_is_stuck_is_left_running_past_a_bounded_stop() {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let service = Service::start("test", pg_span::resident!("service.test"), move |_| {
            released(&release_rx);
        })
        .unwrap();
        assert!(!service.stop_within(Duration::from_millis(20)));
        release_tx.send(()).unwrap();
        // Released right before the second stop: the stop waits for the body to return, within its bound.
        assert!(service.stop_within(Duration::from_secs(5)));
    }

    /// A stuck body whose bounded stop timed out is detached: dropping the service returns at once, not when the body
    /// returns. The body is released afterwards, so its thread ends.
    #[test]
    fn dropping_a_service_whose_bounded_stop_timed_out_does_not_wait_for_the_stuck_body() {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let service = Service::start("test", pg_span::resident!("service.test"), move |_| {
            released(&release_rx);
        })
        .unwrap();
        assert!(!service.stop_within(Duration::from_millis(20)));
        let (dropped_tx, dropped_rx) = mpsc::channel();
        let dropper = std::thread::spawn(move || {
            drop(service);
            dropped_tx.send(()).unwrap();
        });
        let returned = dropped_rx.recv_timeout(Duration::from_secs(5));
        // Released whether or not the drop returned, so a failure does not leave the body blocked.
        release_tx.send(()).unwrap();
        assert!(returned.is_ok(), "the drop waited for a body that was stuck");
        dropper.join().expect("the drop ended");
    }

    #[test]
    fn a_panicking_body_counts_as_exited() {
        let service = Service::start("test", pg_span::resident!("service.test"), |_| panic!("the body fails")).unwrap();
        assert!(service.stop_within(Duration::from_secs(5)));
        assert!(!service.is_running());
    }

    #[test]
    fn a_body_is_running_until_it_returns() {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let service = Service::start("test", pg_span::resident!("service.test"), move |_| {
            released(&release_rx);
        })
        .unwrap();
        assert!(service.is_running());
        release_tx.send(()).unwrap();
        let start = std::time::Instant::now();
        while service.is_running() {
            assert!(start.elapsed() < Duration::from_secs(5), "the body didn't end");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
