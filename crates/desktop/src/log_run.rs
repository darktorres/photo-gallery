//! The log of a run of the window: installed first ([`begin`]), attached to the data folder once the folder is there
//! ([`attach`], [`attach_meanwhile`]), and ended when the run returns ([`LogRun`]).

use std::convert::Infallible;
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use pg_log::pipeline::Attach;

/// Ends the log's run when `run` returns, on any path. It is declared first in `run`, so it is dropped last: after the
/// window, the engine and `app::shutdown`, so the session's end is the last record written.
pub(crate) struct LogRun(());

/// Installs the log's subscriber, which holds what is logged until the run's file can be made ([`attach`]). Its watchdog
/// thread starts here.
pub(crate) fn begin() -> LogRun {
    pg_log::pipeline::install(&format!("gallery {}", env!("CARGO_PKG_VERSION")), Attach::Now);
    LogRun(())
}

impl Drop for LogRun {
    fn drop(&mut self) {
        // A log with no file yet gets one more try, and not for long: without it the warnings go to the fallback file.
        if let Some(attached) = attach_meanwhile()
            && attached.recv_timeout(LOG_WAIT) == Err(RecvTimeoutError::Timeout)
        {
            tracing::warn!("the log's file was not made within {LOG_WAIT:?}; it goes to the fallback");
        }
        pg_log::pipeline::shutdown();
    }
}

/// How long the end of a run waits for a log that has no file yet.
const LOG_WAIT: Duration = Duration::from_secs(2);

/// Attaches the log to the data folder, if the folder exists now (the pipeline's `attach` says no until it does: a first run
/// makes it as the app opens). Idempotent. Not on the GUI thread, as the folder's drive can be slow to answer: the opening
/// calls it once the app is open (or is not), and [`attach_meanwhile`] at the start and the end.
pub(crate) fn attach() {
    if let Some(home) = pg_desktop_core::log_place::home() {
        attach_to(home);
    }
}

/// [`attach`] to the data folder `home`.
fn attach_to(home: &Path) {
    // A folder that is still missing is tried again by the next call: that is routine, so it is logged at debug only.
    if let Err(e) = pg_log::pipeline::attach(home) {
        tracing::debug!("the log is not attached yet: {e}");
    }
}

/// [`attach`] on a thread of its own: the receiver is disconnected when it is over, and nothing is ever sent on it.
/// `None` when the data folder isn't known, or no thread can be started. What is logged meanwhile waits in memory.
pub(crate) fn attach_meanwhile() -> Option<mpsc::Receiver<Infallible>> {
    let home = pg_desktop_core::log_place::home()?;
    let (attaching, attached) = mpsc::channel();
    let started = std::thread::Builder::new().name("log-attach".into()).spawn(move || {
        attach_to(home);
        // The end is told by the sender's drop, which needs nobody to be waiting for it.
        drop(attaching);
    });
    started.ok().map(|_| attached)
}
