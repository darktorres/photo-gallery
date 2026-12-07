//! A thread that does work when it is woken: the app's background job, the file writer. The body runs on the thread
//! and asks its [`Waker`] for the next wake (work to do, or the idle time passed, or a quit). `wake` and `stop` are
//! called from elsewhere, and the thread ends when its body returns.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

struct Shared {
    /// Set by `wake`, cleared by the body's wait.
    woken: Mutex<bool>,
    ready: Condvar,
    quit: AtomicBool,
    /// Set when the body has returned (or panicked), and signalled, so a bounded stop can wait for it.
    exited: Mutex<bool>,
    exited_signal: Condvar,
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
    /// Asks the body for a wake: its wait returns [`Woke::Work`] (or at once, if it is not waiting).
    pub fn wake(&self) {
        *self.shared.woken.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.shared.ready.notify_one();
    }
}

impl Waker<'_> {
    /// A handle that wakes this body from another thread.
    pub fn notifier(&self) -> Notifier {
        Notifier { shared: Arc::clone(self.shared) }
    }

    /// Wait for work, the quit, or, with `idle`, that long. Work asked for before the wait returns at once.
    pub fn wait(&self, idle: Option<Duration>) -> Woke {
        // The deadline is kept across the condvar's returns: a return with no wake (a spurious one) waits again, so an idle
        // wait ends at the wake, the quit, or the time, and never early.
        let deadline = idle.map(|timeout| Instant::now() + timeout);
        let mut woken = self.shared.woken.lock().unwrap_or_else(PoisonError::into_inner);
        while !*woken && !self.quitting() {
            let _idle = pg_span::idle();
            woken = match deadline {
                None => self.shared.ready.wait(woken).unwrap_or_else(PoisonError::into_inner),
                Some(deadline) => {
                    let Some(left) = deadline.checked_duration_since(Instant::now()) else { break };
                    self.shared.ready.wait_timeout(woken, left).unwrap_or_else(PoisonError::into_inner).0
                }
            };
        }
        if self.quitting() {
            return Woke::Quit;
        }
        if std::mem::take(&mut *woken) { Woke::Work } else { Woke::Idle }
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
    /// Start the thread, running `body`. An error if the thread can't be spawned (the body is not run).
    pub fn start(name: &str, body: impl FnOnce(&Waker) + Send + 'static) -> std::io::Result<Service> {
        // Woken from the start: the body's first wait returns at once, so a new service does its first pass.
        let shared = Arc::new(Shared {
            woken: Mutex::new(true),
            ready: Condvar::new(),
            quit: AtomicBool::new(false),
            exited: Mutex::new(false),
            exited_signal: Condvar::new(),
        });
        let job = shared.clone();
        let span = tracing::Span::current();
        let thread = std::thread::Builder::new().name(name.into()).spawn(move || {
            pg_span::adopt(&span);
            let _exit = Exit(job.clone());
            body(&Waker { shared: &job });
        })?;
        Ok(Service { shared, thread: Mutex::new(Some(thread)) })
    }

    /// Ask the body for a wake: it returns from its wait with [`Woke::Work`].
    pub fn wake(&self) {
        *self.shared.woken.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.shared.ready.notify_one();
    }

    /// Whether the body is still running: `false` once it has returned, or ended by a panic it didn't catch (a
    /// writer whose own loop panicked), so that whoever waits for its work can stop waiting.
    pub fn is_running(&self) -> bool {
        !*self.shared.exited.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ask the body to return at its next wait (or as soon as it checks [`Waker::quitting`]).
    pub fn quit(&self) {
        // Under the lock, so a body between its check and its wait can't miss it.
        let _woken = self.shared.woken.lock().unwrap_or_else(PoisonError::into_inner);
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
                let _ = thread.join();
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
        if let Some(thread) = self.thread.lock().unwrap_or_else(PoisonError::into_inner).take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn the_body_runs_for_each_wake_and_returns_on_quit() {
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        let service = Service::start("test", move |waker| {
            while waker.wait(None) == Woke::Work {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        })
        .unwrap();
        // The first wait returns at once (started woken); the others wait for a wake.
        pg_testkit::wait_until(Duration::from_secs(5), || "the body ran once", || runs.load(Ordering::SeqCst) >= 1);
        service.wake();
        service.wake();
        assert!(service.stop_within(Duration::from_secs(5)));
        assert!(runs.load(Ordering::SeqCst) >= 1);
    }

    /// A notifier wakes the body's wait from another thread, as a probe that answers does; and a wake through it is
    /// the same as the service's own.
    #[test]
    fn a_notifier_wakes_the_body_from_another_thread() {
        let (notifier_tx, notifier_rx) = mpsc::channel();
        let (woke_tx, woke_rx) = mpsc::channel();
        let service = Service::start("test", move |waker| {
            let _ = notifier_tx.send(waker.notifier());
            // The first wait returns for the start's own wake; the second is the one the notifier makes.
            let _first = waker.wait(Some(Duration::from_secs(5)));
            let _ = woke_tx.send(waker.wait(Some(Duration::from_secs(5))));
        })
        .unwrap();
        let notifier = notifier_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let other = notifier.clone();
        std::thread::spawn(move || other.wake());
        // The second wait returns as Work from the notifier's wake, not as Idle after the five seconds.
        let woke = woke_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(woke, Woke::Work);
        drop(service);
    }

    #[test]
    fn an_idle_wait_times_out_without_work() {
        let (tx, rx) = mpsc::channel();
        let service = Service::start("test", move |waker| {
            let first = waker.wait(Some(Duration::from_millis(5)));
            let second = waker.wait(Some(Duration::from_millis(5)));
            let _ = tx.send((first, second));
        })
        .unwrap();
        // Started woken: the first wait is Work, the second, with nothing asked for, is Idle.
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), (Woke::Work, Woke::Idle));
        service.stop();
    }

    #[test]
    fn a_body_that_is_stuck_is_left_running_past_a_bounded_stop() {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let service = Service::start("test", move |_| {
            let _ = release_rx.recv();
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
        let service = Service::start("test", move |_| {
            let _ = release_rx.recv();
        })
        .unwrap();
        assert!(!service.stop_within(Duration::from_millis(20)));
        let (dropped_tx, dropped_rx) = mpsc::channel();
        let dropper = std::thread::spawn(move || {
            drop(service);
            dropped_tx.send(()).ok();
        });
        let returned = dropped_rx.recv_timeout(Duration::from_secs(5));
        // Released whether or not the drop returned, so a failure does not leave the body blocked.
        release_tx.send(()).ok();
        assert!(returned.is_ok(), "the drop waited for a body that was stuck");
        dropper.join().expect("the drop ended");
    }

    #[test]
    fn a_panicking_body_counts_as_exited() {
        let service = Service::start("test", |_| panic!("the body fails")).unwrap();
        assert!(service.stop_within(Duration::from_secs(5)));
        assert!(!service.is_running());
    }

    #[test]
    fn a_body_is_running_until_it_returns() {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let service = Service::start("test", move |_| {
            let _ = release_rx.recv();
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
