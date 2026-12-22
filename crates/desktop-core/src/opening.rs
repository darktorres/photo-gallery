//! The app's open on a thread of its own, so the window is there while it runs (STARTUP_PLAN, Phase 4): how far it is, a way
//! to stop it, and how it ended. The window asks how far it is as often as it draws it ([`Opening::progress`]), and is told
//! once when it is over ([`Opening::on_end`]). What is opened is the caller's (`A`: the window's `pg_app::App`, a test's own).

use std::any::Any;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use pg_model::progress::{PreparePhase, PrepareUnit, PrepareWatch};

use crate::panic_log;

/// What an opening is doing now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The quick steps: the catalog's folder, its connections, the preferences. Every opening begins here.
    Services,
    /// The app's last run has its catalog still, as it has not ended yet.
    LastRun,
    /// A step of the catalog's preparation.
    Preparing(PreparePhase),
}

/// How far an opening is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    /// The step it is in.
    pub step: Step,
    /// What the step has done and has to do, when it can tell.
    pub count: Option<(u64, u64, PrepareUnit)>,
}

/// Why an opening gave no app.
#[derive(Debug, PartialEq, Eq)]
pub enum Unopened {
    /// It was stopped ([`Opening::stop`]).
    Stopped,
    /// Another window of the app has this catalog open, and it was brought to the front.
    ShownElsewhere,
    /// It failed.
    Failed {
        /// Why, in the words the window shows.
        why: String,
        /// The catalog's folder, when it is there to be looked at. The opening looks for it, as its drive can be slow to
        /// answer and the window's thread must not wait for one.
        folder: Option<PathBuf>,
    },
}

/// The end of an opening: what it opened, or why it didn't.
pub type Outcome<A> = Result<A, Unopened>;

/// The state the opening's thread and the window share.
struct Shared<A> {
    stop: AtomicBool,
    state: Mutex<State<A>>,
    /// Signalled once the opening is over.
    ended: Condvar,
}

struct State<A> {
    progress: Progress,
    /// Whether the opening is over: its outcome is here, or was taken.
    over: bool,
    outcome: Option<Outcome<A>>,
    /// Who is told of the end.
    tell: Option<Box<dyn FnOnce() + Send>>,
}

impl<A> Shared<A> {
    /// The state. A panic on the other side leaves it as it was, which is what is shown then.
    fn state(&self) -> MutexGuard<'_, State<A>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The opening is over, and `outcome` is how it ended: the one that waits for it is told.
    fn end(&self, outcome: Outcome<A>) {
        let tell = {
            let mut state = self.state();
            state.over = true;
            state.outcome = Some(outcome);
            state.tell.take()
        };
        self.ended.notify_all();
        // Told with the state free: it may ask for the outcome at once.
        if let Some(tell) = tell {
            tell();
        }
    }
}

/// What the opening's work says its steps to, and asks whether to stop.
pub struct Watch<A>(Arc<Shared<A>>);

impl<A> Watch<A> {
    /// The opening has entered `step`.
    pub fn step(&self, step: Step) {
        self.0.state().progress = Progress { step, count: None };
    }
}

impl<A: Send> PrepareWatch for Watch<A> {
    fn phase(&self, phase: PreparePhase) {
        self.step(Step::Preparing(phase));
    }

    fn count(&self, done: u64, total: u64, unit: PrepareUnit) {
        self.0.state().progress.count = Some((done, total, unit));
    }

    fn stopped(&self) -> bool {
        self.0.stop.load(Ordering::Relaxed)
    }
}

/// An opening in progress, or over.
pub struct Opening<A> {
    shared: Arc<Shared<A>>,
    began: Instant,
}

impl<A: Send + 'static> Opening<A> {
    /// Starts `open` on its own thread. A panic in it is a failure of the opening (its record is in the log, and no box is
    /// shown), and so is a thread that can't be made. An app that is opened after the stop was asked for is let go there, on
    /// its own thread, and the opening ends as stopped.
    pub fn start(open: impl FnOnce(&Watch<A>) -> Outcome<A> + Send + 'static) -> Opening<A> {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            state: Mutex::new(State {
                progress: Progress { step: Step::Services, count: None },
                over: false,
                outcome: None,
                tell: None,
            }),
            ended: Condvar::new(),
        });
        let watch = Watch(Arc::clone(&shared));
        let started = std::thread::Builder::new().name("app-open".into()).spawn(move || {
            let outcome = panic_log::recovered(|| match open(&watch) {
                Ok(opened) if watch.stopped() => {
                    drop(opened);
                    Err(Unopened::Stopped)
                }
                outcome => outcome,
            });
            let failed = |why| Err(Unopened::Failed { why, folder: None });
            watch.0.end(outcome.unwrap_or_else(|panic| failed(panicked(&*panic))));
        });
        if let Err(e) = started {
            shared.end(Err(Unopened::Failed { why: e.to_string(), folder: None }));
        }
        Opening { shared, began: Instant::now() }
    }

    /// How far it is. Once it is over, how far it was.
    pub fn progress(&self) -> Progress {
        self.shared.state().progress
    }

    /// How long ago it began.
    pub fn elapsed(&self) -> Duration {
        self.began.elapsed()
    }

    /// Asks it to stop. It ends at its next safe point, which a few of its steps have only at their end.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }

    /// Calls `tell` once the opening is over, on its thread; at once, here, when it is over already. A later call takes the
    /// place of an earlier one that was not told yet (a window made again).
    pub fn on_end(&self, tell: impl FnOnce() + Send + 'static) {
        {
            let mut state = self.shared.state();
            if !state.over {
                state.tell = Some(Box::new(tell));
                return;
            }
        }
        tell();
    }

    /// Whether it is over.
    pub fn over(&self) -> bool {
        self.shared.state().over
    }

    /// How it ended, once: `None` while it runs, and when it was taken before.
    pub fn take(&self) -> Option<Outcome<A>> {
        self.shared.state().outcome.take()
    }
}

/// What a panicked opening says: the panic's message, and where the log with the rest is.
fn panicked(panic: &(dyn Any + Send)) -> String {
    let message = panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message");
    pg_wording::internal_error(message, &crate::log_place::log_location(), None)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// Waits for the opening's end, as the window does: by being told.
    fn ended<A: Send + 'static>(opening: &Opening<A>) -> Outcome<A> {
        let (told, ends) = mpsc::channel();
        // The one message ends the wait, and the wait is still on when it comes (`ends` is held until the end is read).
        opening.on_end(move || told.send(()).expect("the wait for the end is still on"));
        let heard = ends.recv_timeout(Duration::from_secs(30));
        check_ended(opening, &heard);
        opening.take().expect("an outcome")
    }

    /// The end was told, and the opening is over by then.
    fn check_ended<A: Send + 'static>(opening: &Opening<A>, heard: &Result<(), mpsc::RecvTimeoutError>) {
        assert!(heard.is_ok(), "the end is told, not {heard:?}");
        assert!(opening.over());
    }

    #[test]
    fn an_opening_says_its_steps_and_gives_what_it_opened_once() {
        let (go, gate) = mpsc::channel::<()>();
        let (at, reached) = mpsc::channel();
        let opening = Opening::start(move |watch| {
            watch.phase(PreparePhase::Backup);
            watch.count(3, 10, PrepareUnit::Bytes);
            at.send(()).unwrap();
            gate.recv().unwrap();
            Ok(7)
        });
        reached.recv().unwrap();
        let backup = Step::Preparing(PreparePhase::Backup);
        assert_eq!(opening.progress(), Progress { step: backup, count: Some((3, 10, PrepareUnit::Bytes)) });
        assert!(!opening.over() && opening.take().is_none(), "it runs still");
        go.send(()).unwrap();
        assert_eq!(ended(&opening), Ok(7));
        assert!(opening.take().is_none(), "the outcome is given once");
    }

    /// A new step drops the count of the one before, which would show the new one as far as the old.
    #[test]
    fn a_step_begins_without_a_count() {
        let opening = Opening::start(|watch| {
            watch.phase(PreparePhase::Carry);
            watch.count(9, 10, PrepareUnit::Rows);
            watch.phase(PreparePhase::Swap);
            Ok(())
        });
        ended(&opening).unwrap();
        assert_eq!(opening.progress(), Progress { step: Step::Preparing(PreparePhase::Swap), count: None });
    }

    #[test]
    fn a_stop_ends_the_opening() {
        let opening = Opening::<()>::start(|watch| {
            while !watch.stopped() {
                std::thread::yield_now();
            }
            Err(Unopened::Stopped)
        });
        opening.stop();
        assert_eq!(ended(&opening), Err(Unopened::Stopped));
    }

    /// What is opened too late to be wanted is let go, and the opening ends as stopped, not as opened.
    #[test]
    fn an_app_opened_after_the_stop_is_let_go() {
        struct App(mpsc::Sender<()>);
        impl Drop for App {
            fn drop(&mut self) {
                self.0.send(()).unwrap();
            }
        }
        let (gone, let_go) = mpsc::channel();
        let (go, gate) = mpsc::channel::<()>();
        let opening = Opening::start(move |_| {
            gate.recv().unwrap();
            Ok(App(gone))
        });
        opening.stop();
        go.send(()).unwrap();
        assert!(matches!(ended(&opening), Err(Unopened::Stopped)));
        assert!(let_go.try_recv().is_ok(), "the app was dropped");
    }

    #[test]
    fn a_panic_is_a_failure_that_names_it() {
        let opening = Opening::<()>::start(|_| panic!("the open broke"));
        let Err(Unopened::Failed { why, .. }) = ended(&opening) else { panic!("not a failure") };
        assert!(why.contains("the open broke"), "{why}");
    }
}
