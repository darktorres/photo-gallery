//! The app's open as the window sees it (STARTUP_PLAN, Phase 4). [`begin`] starts it on its own thread, before Qt does
//! ([`Opening`]), and the `Startup` object, which Main.qml makes first, follows it: how far it is ([`Startup::refresh`],
//! asked while the window shows it), then how it ended. An open app is held for the process (`app::hold`), and the window makes
//! its page; a failure is shown in the window, which can try again; a window closed meanwhile stops the opening.
//!
//! The opening is the process's, not the object's: a window made again (live reload) follows the one in progress.
//!
//! [`Startup::refresh`]: qobject::Startup::refresh

use core::pin::Pin;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cxx_qt::Threading;
use cxx_qt_lib::QString;
use pg_app::{App, Config};
use pg_desktop_core::opening::{Opening, Outcome, Progress, Step, Unopened, Watch};
use pg_desktop_core::{app, pump, rows};
use pg_desktop_shared::command_line::{self, OpeningPose};
use pg_desktop_shared::instance::{self, Waited};
use pg_desktop_shared::settings::file_url;
use pg_model::progress::{PreparePhase, PrepareUnit, PrepareWatch};

use crate::bridges::startup_bridge::qobject;
use crate::bridges::startup_state::StartupRust;
use crate::{catalog_refusal, log_run};

/// The opening in progress, or the last one.
static OPENING: Mutex<Option<Arc<Opening<App>>>> = Mutex::new(None);

/// The time a screen held for a look at it shows (`--opening`), in seconds: the same in every screenshot.
const POSED_ELAPSED: i32 = 75;

/// The app's settings for this run, from the environment and the command line. An error when there is no folder to keep the
/// data in.
pub(crate) fn config() -> Result<Config, String> {
    let mut config = Config::from_env()?;
    // Sets the thumbnail cache's cap, kept in the cache (the app's Library panel sets it too); unset, it stays.
    // A GUI program has no stderr to show a bad value on, so the reason goes to the log.
    config.thumb_cap = pg_env::read(pg_env::Var::ThumbCapGib).and_then(|text| {
        let text = text.to_string_lossy().into_owned();
        let cap = pg_model::cache::ThumbCap::parse_gib(&text);
        if cap.is_none() {
            tracing::warn!(
                "PG_THUMB_CAP_GIB: {text} isn't a number of GiB above zero; the thumbnail cache keeps its cap"
            );
        }
        cap
    });
    config.yandex = command_line::yandex_source();
    Ok(config)
}

/// Whether this run takes part in the one window per catalog: a screenshot run is a test's, on a catalog of its own, and a held
/// screen of the opening opens nothing.
pub(crate) fn is_instance() -> bool {
    command_line::path("screenshot").is_none() && command_line::hooks().opening.is_none()
}

/// Starts opening the app with `config`, on its own thread. The one `Startup` object follows it.
pub(crate) fn begin(config: Config) {
    let opening = Arc::new(Opening::start(move |watch| match command_line::hooks().opening {
        Some(pose) => hold(pose, &config, watch),
        None => open(config, watch),
    }));
    *OPENING.lock().unwrap_or_else(PoisonError::into_inner) = Some(opening);
}

/// The opening in progress or the last one.
fn opening() -> Option<Arc<Opening<App>>> {
    OPENING.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// What the opening has found out about another run on the same catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Other {
    /// Nothing yet: the catalog's folder has not answered.
    Unknown,
    /// No other run has the catalog, or the one that had it doesn't show its window.
    Absent,
    /// Another run has it, and is being asked to show its window.
    Asked,
    /// Another run has it, and showed its window.
    Shown,
}

/// What the opening's thread and the window's tell each other before the window is made.
struct Meeting {
    other: Other,
    /// The Qt application is made: another run can be asked to show its window, which needs it.
    application: bool,
}

static MEETING: Mutex<Meeting> = Mutex::new(Meeting { other: Other::Unknown, application: false });
static MET: Condvar = Condvar::new();

fn meeting() -> MutexGuard<'static, Meeting> {
    MEETING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How long the window is held back for the catalog's folder to say whether another run has it, and for that run to answer.
/// A folder on this computer's own disk answers in a millisecond or so. One that takes longer is left to the window, which
/// says that the library is being opened; another run found after that still ends this one.
const FOLDER_WAIT: Duration = Duration::from_millis(500);
const OTHER_WAIT: Duration = Duration::from_millis(1500);

/// The opening has found out `other`.
fn found(other: Other) {
    meeting().other = other;
    MET.notify_all();
}

/// Waits until the Qt application is made ([`shown_elsewhere`] says so).
fn await_application() {
    let mut meeting = meeting();
    while !meeting.application {
        meeting = MET.wait(meeting).unwrap_or_else(PoisonError::into_inner);
    }
}

/// The Qt application is made: whether another run has the catalog and showed its window, so that this one has nothing to do.
/// Waits a moment for that ([`FOLDER_WAIT`], [`OTHER_WAIT`]), so a second start ends without a window of its own. On the
/// GUI thread, once, after [`begin`].
pub(crate) fn shown_elsewhere() -> bool {
    meeting().application = true;
    MET.notify_all();
    is_instance() && shown_within(FOLDER_WAIT, OTHER_WAIT)
}

/// [`shown_elsewhere`]'s wait: `folder` for the folder to answer, and `other` more for the run that has it.
fn shown_within(folder: Duration, other: Duration) -> bool {
    let began = Instant::now();
    let mut meeting = meeting();
    loop {
        let limit = match meeting.other {
            Other::Shown => return true,
            Other::Absent => return false,
            Other::Unknown => folder,
            Other::Asked => folder + other,
        };
        let left = limit.saturating_sub(began.elapsed());
        if left.is_zero() {
            return false;
        }
        meeting = MET.wait_timeout(meeting, left).unwrap_or_else(PoisonError::into_inner).0;
    }
}

/// The process is ending: an opening still in progress is told to stop and not waited for (each of its steps can be cut
/// short at any point), and an app nobody took is let go.
pub(crate) fn end() {
    if let Some(opening) = opening() {
        opening.stop();
        drop(opening.take());
    }
}

/// The opening's work: the catalog is claimed for this window, waiting for a run that is closing, then the app opens. Every
/// look at the catalog's folder is made here, so one on a drive that is slow to answer holds up no window.
fn open(config: Config, watch: &Watch<App>) -> Outcome<App> {
    let folder = config.layout.catalog_dir().to_path_buf();
    if is_instance() {
        let waiting = || {
            watch.step(Step::LastRun);
            found(Other::Asked);
            await_application();
        };
        match instance::wait(&folder, || watch.stopped(), waiting, || found(Other::Absent)) {
            Waited::Held => {
                found(Other::Absent);
                watch.step(Step::Services);
            }
            Waited::Shown => {
                found(Other::Shown);
                return Err(Unopened::ShownElsewhere);
            }
            Waited::Stopped => return Err(Unopened::Stopped),
        }
    }
    let opened = App::open_with(config, watch);
    // The folder the open made, if this run was the first: the log attaches to it now.
    log_run::attach();
    match opened {
        Ok(app) => {
            pg_trace::pg_stage_init_done();
            Ok(app)
        }
        Err(e) if e.is_stop() => Err(Unopened::Stopped),
        Err(e) => {
            let message = catalog_refusal::message(&e)
                .unwrap_or_else(|| pg_wording::Message::CatalogUnopened { error: pg_model::error::chain(&e) });
            Err(failed(&message, &folder))
        }
    }
}

/// An opening of the catalog in `folder` that failed, as `message` says.
fn failed(message: &pg_wording::Message, folder: &Path) -> Unopened {
    Unopened::Failed { why: pg_wording::render(message), folder: folder.is_dir().then(|| folder.to_path_buf()) }
}

/// Holds a screen of the opening until the window closes, with nothing opened (`--opening`).
fn hold(pose: OpeningPose, config: &Config, watch: &Watch<App>) -> Outcome<App> {
    match pose {
        OpeningPose::Preparing => {
            watch.phase(PreparePhase::Carry);
            watch.count(34, 100, PrepareUnit::Rows);
            while !watch.stopped() {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(Unopened::Stopped)
        }
        OpeningPose::Failed => {
            let path = r"X:\PhotoGallery\catalog".to_string();
            Err(failed(&pg_wording::Message::CatalogFolderMissing { path }, config.layout.catalog_dir()))
        }
    }
}

/// A step of the opening, in words.
fn step_words(step: Step) -> String {
    match step {
        Step::Services => pg_wording::render(&pg_wording::Message::Opening),
        Step::LastRun => pg_wording::render(&pg_wording::Message::LastSession),
        Step::Preparing(phase) => pg_wording::prepare_step(phase),
    }
}

/// How far a step is: its count in words, and its share from 0 to 1 (-1 when it can't tell).
fn how_far(progress: &Progress) -> (String, f64) {
    match progress.count {
        Some((done, total, unit)) if total > 0 => {
            let share = pg_model::num::size(done.min(total)) / pg_model::num::size(total);
            (pg_wording::prepare_count(done, total, unit), share)
        }
        _ => (String::new(), -1.0),
    }
}

impl Default for StartupRust {
    /// An app that is open already is a window made again (live reload): its page is made with it.
    fn default() -> StartupRust {
        StartupRust {
            opened: app::is_open(),
            failed: false,
            reason: QString::default(),
            closing: false,
            step: QString::default(),
            count: QString::default(),
            fraction: -1.0,
            elapsed: 0,
            folder_url: QString::default(),
            posed: command_line::hooks().opening.is_some(),
        }
    }
}

impl cxx_qt::Initialize for qobject::Startup {
    /// Follows the opening in progress. One that is over already is taken here, so the window is made with its page: a quick
    /// start shows nothing before it.
    fn initialize(mut self: Pin<&mut Self>) {
        if *self.opened() {
            return;
        }
        let Some(opening) = opening() else { return };
        if opening.over() {
            self.as_mut().ended();
        } else {
            self.follow(&opening);
        }
    }
}

impl qobject::Startup {
    /// Has the end of `opening` told to this object.
    fn follow(self: Pin<&mut Self>, opening: &Opening<App>) {
        let thread = self.qt_thread();
        opening.on_end(move || pump::deliver(&thread, |startup| startup.ended()));
    }

    /// The opening is over: the app is held and the window makes its page, or the window says why there is none. One that was
    /// stopped, or whose catalog another window has, ends the application.
    fn ended(mut self: Pin<&mut Self>) {
        let Some(opening) = opening() else { return };
        // Taken once: an end told twice (a window made again as it came) has nothing more to say.
        let Some(outcome) = opening.take() else { return };
        let closing = *self.closing();
        match outcome {
            // It opened as the window was closed: let go here, as its thread would have.
            Ok(app) if closing => {
                drop(app);
                self.finish(0);
            }
            Ok(opened) => {
                app::hold(opened);
                instance::serve();
                self.set_opened(true);
            }
            Err(Unopened::Stopped | Unopened::ShownElsewhere) => self.finish(0),
            Err(Unopened::Failed { why, folder }) => {
                tracing::error!("{why}");
                // Printed too, for a run that has a console. One that can't take the line has the window.
                if let Err(e) = writeln!(std::io::stderr(), "{why}") {
                    tracing::debug!("the console took no error line: {e}");
                }
                // A screenshot of the app has nobody to read the screen: it fails at once, unless the screen is its subject.
                if closing || (command_line::path("screenshot").is_some() && !self.posed()) {
                    return self.finish(1);
                }
                let url = folder.as_deref().and_then(file_url);
                self.as_mut().set_folder_url(QString::from(&url.unwrap_or_default()));
                self.as_mut().set_reason(QString::from(&why));
                self.set_failed(true);
            }
        }
    }

    /// Ends the application, once this call is over: it can be the object's own constructor, before QML listens.
    fn finish(self: Pin<&mut Self>, status: i32) {
        pump::deliver(&self.qt_thread(), move |startup| startup.over(status));
    }

    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        // A second start of the app can show this window from now on, if this run has the catalog (it may have waited for it).
        instance::serve();
        let Some(opening) = opening() else { return };
        let progress = opening.progress();
        let (count, fraction) = how_far(&progress);
        let seconds = usize::try_from(opening.elapsed().as_secs()).unwrap_or(usize::MAX);
        let elapsed = if *self.posed() { POSED_ELAPSED } else { rows::qt_int(seconds) };
        self.as_mut().set_step(QString::from(&step_words(progress.step)));
        self.as_mut().set_count(QString::from(&count));
        self.as_mut().set_fraction(fraction);
        self.set_elapsed(elapsed);
    }

    pub(crate) fn try_again(mut self: Pin<&mut Self>) {
        if !*self.failed() {
            return;
        }
        match config() {
            Ok(config) => {
                begin(config);
                self.as_mut().set_failed(false);
                self.as_mut().refresh();
                if let Some(opening) = opening() {
                    self.follow(&opening);
                }
            }
            Err(why) => self.set_reason(QString::from(&why)),
        }
    }

    pub(crate) fn close(mut self: Pin<&mut Self>) {
        if *self.closing() {
            return;
        }
        self.as_mut().set_closing(true);
        instance::close();
        if let Some(opening) = opening() {
            opening.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_says_how_far_it_is_when_it_can_tell() {
        let at = |count| how_far(&Progress { step: Step::Preparing(PreparePhase::Carry), count });
        assert_eq!(at(None), (String::new(), -1.0));
        assert_eq!(at(Some((0, 0, PrepareUnit::Rows))), (String::new(), -1.0), "nothing to count is no share");
        assert_eq!(at(Some((1, 4, PrepareUnit::Rows))), ("25%".to_string(), 0.25));
        assert_eq!(at(Some((9, 4, PrepareUnit::Parts))), ("4 of 4".to_string(), 1.0), "never past the whole");
    }

    /// The window is held back for another run only as long as the answers take: no longer than the limits, not at all once
    /// the other run is known to be absent or shown.
    #[test]
    fn the_window_waits_a_moment_for_another_run() {
        let (short, long) = (Duration::from_millis(50), Duration::from_secs(60));
        let began = Instant::now();
        assert!(!shown_within(short, long), "a folder that doesn't answer");
        found(Other::Asked);
        assert!(!shown_within(Duration::ZERO, short), "another run that doesn't answer");
        found(Other::Absent);
        assert!(!shown_within(long, long));
        found(Other::Asked);
        let answer = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(50));
            found(Other::Shown);
        });
        assert!(shown_within(long, long), "the answer ends the wait");
        answer.join().unwrap();
        assert!(began.elapsed() < Duration::from_secs(30), "{:?}", began.elapsed());
        found(Other::Unknown);
    }

    #[test]
    fn each_step_of_the_opening_has_words() {
        for step in [Step::Services, Step::LastRun, Step::Preparing(PreparePhase::Wait)] {
            let words = step_words(step);
            assert!(!words.is_empty() && !words.starts_with("msg-"), "{step:?}: {words}");
        }
    }
}
