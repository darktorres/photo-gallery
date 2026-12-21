//! The window's one `pg_app::App`, held for the process, and how the window tells the user what happened: it posts a
//! notice to the app's inbox ([`post`]), and says when one no longer holds ([`observe`]). The inbox logs each notice;
//! the `Notices` object shows them.
//!
//! The order of shutdown is in `lib.rs` (`run`): [`stop`] (the reader, the library), then the engine goes (the image
//! providers), then [`shutdown`] (the thumbnail cache, the inbox, then the catalog connections, the keeper last).

use std::sync::OnceLock;

use pg_app::App;
use pg_model::notice::{Notice, Op, Trigger};

static APP: OnceLock<App> = OnceLock::new();

/// Keep `app`, which an opening opened ([`crate::opening`]), for the process: [`get`] gives it from now on. Once, on the GUI
/// thread, before the page that reads it is made. A second app is let go, and logged: the first is the one in use.
pub fn hold(app: App) {
    if let Err(second) = APP.set(app) {
        tracing::error!("the app was opened twice; the second one is closed");
        drop(second);
    }
}

/// Whether the app is open: [`get`] gives it.
pub fn is_open() -> bool {
    APP.get().is_some()
}

/// Tell the user `notice`: the inbox keeps it (and logs it) as its kind says.
pub fn post(notice: Notice) {
    get().inbox().post_notice(notice);
}

/// The outcome of the operation `op`: a failure is posted (`failure` words it, for the error), and a success is the
/// operation's trigger, which clears the notice its failure kept. Both are the same `op`, so a failure can't be posted
/// without a clear for it. The value on success, `None` on a failure.
pub fn observe<T, E>(op: Op, result: Result<T, E>, failure: impl FnOnce(&E) -> Notice) -> Option<T> {
    observe_in(get().inbox(), op, result, failure)
}

/// As [`observe`], but a failure is handed back as well: for a caller whose own state shows the failure too (a listing
/// in error), and still needs the error.
pub fn observe_result<T, E>(op: Op, result: Result<T, E>, failure: impl FnOnce(&E) -> Notice) -> Result<T, E> {
    observe_result_in(get().inbox(), op, result, failure)
}

/// [`observe`] with the inbox given: a job that carries its app with it (`shell::persist`) says its outcome in that app's
/// inbox, which is the window's own in the window and a test's own in a test.
pub fn observe_in<T, E>(
    inbox: &pg_app::Inbox,
    op: Op,
    result: Result<T, E>,
    failure: impl FnOnce(&E) -> Notice,
) -> Option<T> {
    observe_result_in(inbox, op, result, failure).ok()
}

/// [`observe_result`] with the inbox given (see [`observe_in`]).
pub fn observe_result_in<T, E>(
    inbox: &pg_app::Inbox,
    op: Op,
    result: Result<T, E>,
    failure: impl FnOnce(&E) -> Notice,
) -> Result<T, E> {
    match result {
        Ok(value) => {
            inbox.clear_resolved_by(Trigger::Op(op));
            Ok(value)
        }
        Err(e) => {
            inbox.post_notice(failure(&e));
            Err(e)
        }
    }
}

/// The app. Only once it is open ([`hold`]).
pub fn get() -> &'static App {
    #[expect(
        clippy::expect_used,
        reason = "the window's page, whose objects are the ones that call this, is made once the app is open (Main.qml)"
    )]
    let app: &'static App = APP.get().expect("the app is not open yet");
    app
}

/// How the window's words show a location: the app's mount table, as it is when they are rendered. One for the process,
/// so two messages made from it compare equal (`Places` compares by the table it shows by). Only once the app is open.
pub fn places() -> pg_wording::Places {
    static PLACES: OnceLock<pg_wording::Places> = OnceLock::new();
    PLACES.get_or_init(|| pg_wording::Places::new(get().catalogs().mounts().clone())).clone()
}

/// The drive events the window's models register with (`mount_events`): one thread, started at the first use, that takes the
/// mount watch's changes. A watch already stopped gives events that never run, and so does a thread that can't start (the
/// failure is logged): the models then show the table they rendered when they registered.
pub fn mount_events() -> &'static crate::mount_events::MountEvents {
    static EVENTS: OnceLock<crate::mount_events::MountEvents> = OnceLock::new();
    EVENTS.get_or_init(|| {
        let Some(changes) = get().mount_watch().subscribe() else { return crate::mount_events::MountEvents::default() };
        match crate::mount_events::MountEvents::start(move || changes.recv()) {
            Ok(events) => events,
            Err(e) => {
                tracing::error!(error = %e, "the drive events thread could not start");
                crate::mount_events::MountEvents::default()
            }
        }
    })
}

/// The reader's session, which the window's catalog reads go through (`App::reading`, then `session`).
pub fn session() -> pg_app::Session {
    get().reading().session()
}

/// Stop the background work and say what it couldn't stop. Call after the event loop. The app keeps the outcome too: a
/// job left running makes [`shutdown`] close the catalog connections without the merge it would wait for in vain
/// (`App::shutdown`). The main thread is parked while it waits here (`App::stop`).
pub fn stop() {
    if let Some(app) = APP.get()
        && let Err(e) = app.stop()
    {
        tracing::warn!("{e:#}");
    }
}

/// The app's end, after [`stop`] and once the image providers are gone.
pub fn shutdown() {
    if let Some(app) = APP.get() {
        app.shutdown();
    }
}
