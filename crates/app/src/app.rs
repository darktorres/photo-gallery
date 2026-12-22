//! The application: the composition root of the app's services. It opens them in dependency order and owns them, and it is
//! the one place that orders their shutdown: background work first ([`App::stop`]), then the thumbnail cache and what it
//! still tells, then the inbox, then the catalog connections with the keeper last ([`App::shutdown`]). The last connection to a catalog file deletes its WAL, so
//! the keeper is the one that must close last. A job the stop left running keeps the log in use, so then the connections
//! close without their merge, which could not finish. The front end holds one `App` for the process; nothing here is a
//! `static`.
//!
//! The services are reached through the accessors: [`App::inbox`], [`App::catalogs`], [`App::prefs`], [`App::images`],
//! [`App::reading`], [`App::point`], [`App::views`], [`App::edit`], [`App::thumbs`], [`App::library`] and [`App::yandex`].
//! Each service holds `Arc` handles to the services below it, never to the `App`.
//!
//! The reads the window starts from (the session's listing, the remembered file) are made as part of the app's open, on its
//! thread, and kept as [`StartReads`]; the saved views are read then too, and held by [`Views`].
//!
//! The library prints nothing (its crates deny printing); what happens that the user should hear about is a
//! [`pg_model::notice::Notice`] posted to the inbox, which the front end words and shows.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use pg_jobs::events::Bus;
use pg_platform::mounts::SystemReader;
use pg_thumbcache::{Effect, ThumbCache};

use crate::catalogs::Catalogs;
use crate::config::{Config, MountsSource};
use crate::edit::Edit;
use crate::error::{Error, Result};
use crate::images::Images;
use crate::inbox::{Inbox, JOURNAL_FILE};
use crate::library::LibraryService;
use crate::makers::Makers;
use crate::mount_watch::MountWatch;
use crate::point::Point;
use crate::prefs::PrefStore;
use crate::reader::Reading;
use crate::views::Views;
use crate::yandex::Yandex;
use pg_model::notice::{Notice, error_text};
use pg_model::progress::{PrepareWatch, Unwatched};
use pg_model::view::Listing;

/// What the window starts from, read by the app's open on its own thread: the session's
/// listing, and the file the last session remembered, found in the catalog now. A read that failed is held as its text,
/// for the window to say; it gives the window's default for that start, and nothing is written.
pub struct StartReads {
    /// Where the window was at the last save (the default listing when nothing was saved).
    pub session: std::result::Result<Listing, String>,
    /// The remembered file, if the catalog still has it (`None` when nothing is remembered, or the file is gone).
    pub last_file: std::result::Result<Option<pg_model::ids::FileId>, String>,
}

/// The app's services, opened by [`App::open`].
pub struct App {
    inbox: Arc<Inbox>,
    /// The threads that open the thumbnail cache and post its events ([`open_cache`]); they end when the cache closes, and
    /// are joined at shutdown.
    cache_threads: Mutex<Vec<JoinHandle<()>>>,
    /// The thumbnail cache, shared with the library's threads and closed at shutdown (`shutdown` closes it, and the
    /// last clone to go closes it too).
    thumbs: Arc<ThumbCache>,
    /// The drives: the mount watch, stopped first at shutdown (its workers read the catalog and post notices).
    mount_watch: Arc<MountWatch>,
    catalogs: Arc<Catalogs>,
    prefs: Arc<PrefStore>,
    images: Images,
    reading: Reading,
    /// The window's short catalog reads, on their own thread (`crate::point`). Stopped by [`App::stop`].
    point: Point,
    start_reads: StartReads,
    views: Views,
    edit: Edit,
    library: Arc<LibraryService>,
    yandex: Yandex,
    /// [`App::shutdown`] has run: a second one (the drop's) does nothing.
    shut: AtomicBool,
    /// [`App::stop`] left the library's job running past its wait: [`App::shutdown`] then closes the catalog connections
    /// without the merge that would wait on the job's own connections (IMPORT_FAILURES row B).
    job_left_running: AtomicBool,
    /// [`App::stop`] has run (set when it ends, whether or not the job was left running). [`App::shutdown`] runs it first
    /// when it has not: the lanes and services hold catalog connections until they stop.
    stop_ran: AtomicBool,
}

/// The log line for a caution about the catalog's folder (`pg_platform::dir::folder_caution`).
fn caution_text(folder: &std::path::Path, caution: pg_platform::dir::Caution) -> String {
    use pg_platform::dir::Caution;
    match caution {
        Caution::NetworkDrive => format!(
            "the catalog folder {} is on a network drive: SQLite's locks and write-ahead log are not reliable over one; keep \
             the catalog on a local drive",
            folder.display()
        ),
        Caution::FileSystem(kind) => format!(
            "the catalog folder {} is on a {} file system, which the scanner does not take for its file numbers: keep the \
             catalog on a local disk",
            folder.display(),
            kind.name()
        ),
        Caution::SyncFolder(name) => format!(
            "the catalog folder {} is under {name}: a sync client can lock or move its files while the catalog is open; keep \
             the catalog outside the synced folder",
            folder.display()
        ),
    }
}

/// One step of `App::open`, as a child span of `app.open` (its name is a literal per step, so each has its own call).
fn open_stage(name: &'static str) -> tracing::span::EnteredSpan {
    match name {
        "app.mounts" => pg_span::pg_span!(tracing::Level::INFO, "app.mounts").entered(),
        "app.catalog" => pg_span::pg_span!(tracing::Level::INFO, "app.catalog").entered(),
        "app.point" => pg_span::pg_span!(tracing::Level::INFO, "app.point").entered(),
        "app.inbox" => pg_span::pg_span!(tracing::Level::INFO, "app.inbox").entered(),
        "app.thumbs" => pg_span::pg_span!(tracing::Level::INFO, "app.thumbs").entered(),
        "app.prefs" => pg_span::pg_span!(tracing::Level::INFO, "app.prefs").entered(),
        "app.start_reads" => pg_span::pg_span!(tracing::Level::INFO, "app.start_reads").entered(),
        "app.reading" => pg_span::pg_span!(tracing::Level::INFO, "app.reading").entered(),
        _ => pg_span::pg_span!(tracing::Level::INFO, "app.step", step = name).entered(),
    }
}

impl App {
    /// Open (and migrate) the catalog and the preferences. The drives are read and the thumbnail cache is opened meanwhile,
    /// on their own threads: the app is handed out without waiting for either ([`MountWatch::known`] and
    /// [`ThumbCache::wait_opened`] wait for them). The library starts on first use ([`LibraryService::start`]).
    ///
    /// The open is an `app.open` span, with a child for each step that can wait on the catalog's drive (`app.mounts`, the
    /// watch's start; `app.catalog`; `app.point`; `app.inbox`; `app.prefs`; `app.start_reads`; `app.reading`), so a slow
    /// start says which step it was in. The first `mounts.read` and the cache's `app.thumbs` are spans of their own threads.
    pub fn open(config: Config) -> Result<App> {
        App::open_with(config, &Unwatched)
    }

    /// [`App::open`], for a front end that shows the open and can give it up: `watch` is told each step of a preparation
    /// that changes the catalog, and asked whether to stop. A stopped open is an error of its own ([`Error::is_stop`]).
    /// Once the catalog is ready the rest is quick, so it is asked once more there and not after.
    pub fn open_with(config: Config, watch: &dyn PrepareWatch) -> Result<App> {
        let _open = pg_span::pg_span!(tracing::Level::INFO, "app.open", tally_scope = true).entered();
        // The mounts' own threads (the listing, the identity reads, the events helper) are registered with the watchdog
        // and mark their waits through these hooks: `pg-platform` cannot call `pg-span`, which depends on it.
        pg_platform::mounts::set_thread_hooks(pg_platform::mounts::ThreadHooks {
            started: pg_span::tick,
            note: pg_span::note,
            idle: |reason| -> Box<dyn std::any::Any> { Box::new(pg_span::idle_for(reason)) },
        });
        let shown = config.layout.catalog_dir();
        config.layout.ensure_catalog_dir(false).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::FolderMissing(shown.to_path_buf()),
            _ => Error::Failed(format!("{}: {e}", shown.display())),
        })?;
        // A caution, not a refusal: the catalog opens on a network drive or in a sync folder, but its files are at risk there.
        if let Some(caution) = pg_platform::dir::folder_caution(shown, pg_env::process) {
            tracing::warn!("{}", caution_text(shown, caution));
        }
        // The catalog folder as SQLite opens it (an alias in the home for a folder it can't name).
        let layout = config.layout.for_sqlite().map_err(|e| Error::Failed(format!("{}: {e}", shown.display())))?;
        let catalog_path = layout.catalog_path();
        // Where the volumes are mounted: the one holder every part of the app opens the catalog's locations by, kept current by
        // the mount watch. The watch's worker reads the drives for the first time while the app goes on opening: a drive that
        // doesn't answer holds up nothing but what is on it. A test's holder has no source and no workers.
        let mounts_stage = open_stage("app.mounts");
        let (mount_watch, registration) = match config.mounts {
            MountsSource::System => MountWatch::start(pg_platform::mounts::system_source(), SystemReader::system()),
            MountsSource::Injected(parts) => MountWatch::start(parts.source, parts.reader),
            MountsSource::Fixed(mounts) => (MountWatch::fixed(mounts), None),
        };
        if let Some(e) = registration.filter(|e| e.kind() != std::io::ErrorKind::Unsupported) {
            tracing::warn!(error = %e, "the drives' device notifications are unavailable");
        }
        drop(mounts_stage);
        let mount_watch = Arc::new(mount_watch);
        let mounts = mount_watch.mounts().clone();
        let catalog_stage = open_stage("app.catalog");
        // Only a catalog of an older layout, whose full paths are placed by the drives, waits for them to be read, and says so.
        let keeper = pg_library::open_catalog(&layout, &*mount_watch, watch)?;
        if watch.stopped() {
            return Err(pg_catalog::Error::Cancelled.into());
        }
        let catalog_id = keeper.catalog_id()?;
        let rebuilt = keeper.rebuilt().cloned();
        let catalogs = Arc::new(Catalogs::new(catalog_path.clone(), keeper, mounts.clone()));
        drop(catalog_stage);
        let point = {
            let _point = open_stage("app.point");
            Point::start(catalog_path.clone(), mounts)?
        };
        // The journal of the user's inbox writes is in the home, beside the preferences: it does not depend on the catalog,
        // which may be locked or on a drive that is not connected.
        let inbox_stage = open_stage("app.inbox");
        let inbox = Inbox::start(catalog_path.clone(), config.layout.home().join(JOURNAL_FILE))?;
        mount_watch.attach(catalogs.clone(), inbox.clone());
        if let Some(r) = rebuilt {
            inbox.post_notice(r.notice());
        }
        drop(inbox_stage);
        // The cache is handed out before its file is open: `open_cache` opens it below, on a thread of its own.
        let thumbs = Arc::new(pg_library::thumbs_of(&layout));
        let prefs = {
            let _prefs = open_stage("app.prefs");
            Arc::new(PrefStore::open(config.layout.prefs().to_path_buf(), inbox.clone()))
        };
        thumbs.set_suspended(!prefs.get().thumb_cache);
        // The reads the window starts from, made here on a pooled connection: the saved views (held by `Views` from here on),
        // the session's listing, and the remembered file. They are handed over with the app, so the window waits for no read
        // of its own. A failure is kept as its text, for the window to say.
        let reads_stage = open_stage("app.start_reads");
        let saved = catalogs.with_catalog(pg_catalog::Catalog::views).map_err(|e| error_text(&e));
        let start_reads = StartReads {
            session: catalogs
                .with_catalog(|c| c.session_listing())
                .map(|listing| listing.unwrap_or_default())
                .map_err(|e| error_text(&e)),
            last_file: match prefs.get().last_file {
                Some(stamp) => catalogs.with_catalog(|c| c.find_by_stamp(stamp)).map_err(|e| error_text(&e)),
                None => Ok(None),
            },
        };
        drop(reads_stage);
        let makers = Arc::new(Makers::new());
        let reading = {
            let _reading = open_stage("app.reading");
            Reading::start(&catalog_path, catalogs.clone())?
        };
        let features = prefs.get().features();
        // The lanes keep what they learn of their drives beside the preferences (a run's own home for the driver), and
        // each change of a lane's reader count is a line in the log (the dev-mode log view).
        let mut start = config.start.clone();
        if start.runner.profiles.is_none() {
            let path = config.layout.home().join(crate::profiles::FILE);
            start.runner.profiles = Some(Arc::new(crate::profiles::JsonProfiles::open(path)));
        }
        if start.runner.on_tuning.is_none() {
            start.runner.on_tuning = Some(Arc::new(|line: &str| tracing::debug!(decision = line, "tuner decision")));
        }
        let library = Arc::new(LibraryService::new(
            catalog_path,
            catalogs.clone(),
            Arc::clone(&mount_watch),
            thumbs.clone(),
            inbox.clone(),
            inbox.retries_replayed(),
            features,
            start,
        ));
        // Each replacement of the drives' table wakes the running job's coordinator, which compares its lanes' stamps with the
        // table (`LibraryService::mounts_changed`). The watch holds the listener, which holds the service weakly.
        let service = Arc::downgrade(&library);
        mount_watch.add_listener(Arc::new(move || {
            if let Some(service) = service.upgrade() {
                service.mounts_changed();
            }
        }));
        let marks_dir = config.layout.marks_dir().to_path_buf();
        let yandex = Yandex::new(&config.yandex, prefs.clone(), makers.clone(), inbox.clone(), marks_dir);
        let images = Images::new(catalogs.clone(), makers, thumbs.clone(), inbox.clone());
        let cache_threads = open_cache(&thumbs, catalog_id, config.thumb_cap, &inbox, &library)?;
        Ok(App {
            inbox,
            cache_threads: Mutex::new(cache_threads),
            thumbs,
            mount_watch,
            images,
            views: Views::new(catalogs.clone(), saved),
            edit: Edit::new(catalogs.clone(), prefs.clone(), library.clone()),
            catalogs,
            prefs,
            reading,
            point,
            start_reads,
            library,
            yandex,
            shut: AtomicBool::new(false),
            job_left_running: AtomicBool::new(false),
            stop_ran: AtomicBool::new(false),
        })
    }

    /// What the app tells the user: post to it, read what it lists, and mark and dismiss its entries.
    pub fn inbox(&self) -> &Inbox {
        &self.inbox
    }
    /// The catalog connections, and a file's path as the system holds it.
    pub fn catalogs(&self) -> &Catalogs {
        &self.catalogs
    }

    /// The drives: the table every part of the app reads, the reads that refresh it, and its changes.
    pub fn mount_watch(&self) -> &Arc<MountWatch> {
        &self.mount_watch
    }

    /// The preferences: read them, and change them and save them.
    pub fn prefs(&self) -> &PrefStore {
        &self.prefs
    }

    /// The images the front end shows: thumbnails, placeholders, and the viewer's original.
    pub fn images(&self) -> &Images {
        &self.images
    }

    /// The thumbnail cache (the Library panel's setting turns it off and on).
    pub fn thumbs(&self) -> &ThumbCache {
        &self.thumbs
    }

    /// The catalog reads: the reader's session (the grid, the folder tree, the counts), and a file's details and entry.
    pub fn reading(&self) -> &Reading {
        &self.reading
    }

    /// The point lane: the window's short catalog reads, each answered on the lane's thread with its reply.
    pub fn point(&self) -> &Point {
        &self.point
    }

    /// What the window starts from, read when the app opened (see [`StartReads`]).
    pub fn start_reads(&self) -> &StartReads {
        &self.start_reads
    }

    /// Where the grid looks (the listing), and the saved views.
    pub fn views(&self) -> &Views {
        &self.views
    }

    /// What the user changes about a file: its rating and its border mark.
    pub fn edit(&self) -> &Edit {
        &self.edit
    }

    /// The library: its folders, and its job and writer, which start on first use.
    pub fn library(&self) -> &LibraryService {
        &self.library
    }

    /// The reverse image search on Yandex, and the saves of its results.
    pub fn yandex(&self) -> &Yandex {
        &self.yandex
    }

    /// Stop the background work: the Yandex search, the catalog reader, then the library's writer and job, then the point
    /// lane, which answers each request still waiting with an error. Waits for each to end (a Yandex search request only
    /// a while: it is left to end with the process; a download is cut short between its reads). After this nothing runs
    /// on its own, so the front end can drop what borrows the app and then [`App::shutdown`]. An error says the job was
    /// still running after its wait (its last changes are merged at the next open); the app keeps that too, and its
    /// shutdown closes the catalog connections accordingly.
    ///
    /// The calling thread waits here by design (the window's main thread, once its event loop has ended): it is parked
    /// for the watchdog (`app.stop`), so a main thread that no longer ticks is not reported, and its note names the step
    /// it waits on, in place of whatever it last said (a note from the start).
    pub fn stop(&self) -> Result<()> {
        let _parked = pg_span::parked_for("app.stop");
        pg_span::note("app.stop: the search and the catalog reader");
        if !self.yandex.stop() {
            tracing::warn!("a search, a save or a fetch was still running at the stop");
        }
        self.reading.stop();
        pg_span::note("app.stop: the library's writer and job");
        let stopped = self.library.stop();
        self.job_left_running.store(stopped.is_err(), Ordering::Release);
        pg_span::note("app.stop: the point lane");
        self.point.stop();
        pg_span::note("app.stop: stopped");
        self.stop_ran.store(true, Ordering::Release);
        stopped
    }

    /// Whether the library's job was left running by [`App::stop`] and is running still: a stop that timed out is asked
    /// again with no wait, since the job may have ended while the front end let go of the app.
    fn job_still_running(&self) -> bool {
        self.job_left_running.load(Ordering::Acquire) && !self.library.ended()
    }

    /// The end, after [`App::stop`] and once nothing borrows the app's images (so the front end may keep it in a `static`):
    /// the thumbnail cache writes what it holds and merges its WAL; then the catalog connections close, the keeper last,
    /// so the last connection to the file deletes its WAL. Afterwards the app has no connections; it must not be used.
    /// When [`App::stop`] has not run, this runs it first (its error is logged), so the background work and the lanes that
    /// hold catalog connections end before those connections close. Idempotent: the first call does it, and dropping the app
    /// calls it too.
    ///
    /// When [`App::stop`] left the library's job running (and it runs still), the catalog connections close without their
    /// merge: the job's own connections keep the log in use, so the merge could not finish and would only wait out the
    /// busy timeout on each connection (5.9 s at a close on 2026-12-09); the job's last changes are merged at the next
    /// open, as its stop said. Like the stop, the calling thread is parked meanwhile (`app.shutdown`), with its note
    /// naming the step.
    pub fn shutdown(&self) {
        if self.shut.swap(true, Ordering::AcqRel) {
            return;
        }
        if !self.stop_ran.load(Ordering::Acquire)
            && let Err(e) = self.stop()
        {
            tracing::warn!("{e}");
        }
        let _parked = pg_span::parked_for("app.shutdown");
        // The drives stop first: their workers write the catalog's names and post notices, so they end before the inbox and
        // the catalog connections close.
        pg_span::note("app.shutdown: the drives");
        self.mount_watch.stop();
        pg_span::note("app.shutdown: the thumbnail cache");
        self.thumbs.close();
        // The cache's last events are posted before the inbox writes what it has queued and stops. A cache still waiting for
        // its file's lock has given up (`ThumbCache::close`).
        let threads = std::mem::take(&mut *self.cache_threads.lock().unwrap_or_else(PoisonError::into_inner));
        for thread in threads {
            if thread.join().is_err() {
                tracing::error!("a thread of the thumbnail cache panicked");
            }
        }
        pg_span::note("app.shutdown: the inbox");
        self.inbox.close();
        pg_span::note("app.shutdown: the catalog connections");
        let job_running = self.job_still_running();
        let closed = self.catalogs.close(job_running);
        pg_span::note("app.shutdown: closed");
        if let Some(e) = closed {
            // The inbox has closed: the log is all that hears it.
            let notice = Notice::CatalogNotClosed { error: error_text(&e) };
            tracing::warn!(notice = %crate::inbox::log_line(&notice), "the catalog didn't close");
        }
    }
}

/// A front end that drops the app without [`App::stop`] or [`App::shutdown`] still ends the background work, then closes
/// the cache, the inbox and the catalogs in their order, so no service runs on a catalog that is already closed. (One
/// kept in a `static` is never dropped, and calls [`App::shutdown`] itself.)
impl Drop for App {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Opens the file of `thumbs` for the catalog `catalog_id` on a thread of its own (the `app.thumbs` span), so a cache that
/// another program has locked, or one to be made anew, keeps nothing waiting; `library` then runs the passes that waited for
/// it. A cache that can't be opened only means thumbnails aren't kept (a notice says why). Returns that thread and the one
/// that posts the cache's events. An error when a thread can't be started.
///
/// The old file of a cache made anew can be tens of gigabytes: it is deleted on a thread nobody joins, and one that a quit
/// cuts short is deleted by the next start.
fn open_cache(
    thumbs: &Arc<ThumbCache>,
    catalog_id: String,
    cap: Option<pg_model::cache::ThumbCap>,
    inbox: &Arc<Inbox>,
    library: &Arc<LibraryService>,
) -> Result<Vec<JoinHandle<()>>> {
    let events = Arc::new(Bus::new(64));
    let forwarder = forward_thumb_events(events.clone(), inbox.clone())?;
    let (thumbs, inbox, library) = (Arc::clone(thumbs), Arc::clone(inbox), Arc::downgrade(library));
    let opener = std::thread::Builder::new()
        .name("thumbs-open".into())
        .spawn(move || {
            let stage = open_stage("app.thumbs");
            let opened = pg_library::open_thumbs(&thumbs, &catalog_id, cap, events);
            drop(stage);
            if let Err(e) = &opened
                && !thumbs.is_closed()
            {
                inbox.post_notice(Notice::CacheDisabled { error: error_text(e) });
            }
            if let Some(library) = library.upgrade() {
                library.cache_opened();
            }
            let stale = if opened.is_ok() { thumbs.path().map(ThumbCache::stale_files) } else { None };
            if let Some(stale) = stale.filter(|stale| !stale.is_empty())
                && let Err(e) = std::thread::Builder::new()
                    .name("thumbs-stale".into())
                    .spawn(move || ThumbCache::remove_stale(&stale))
            {
                tracing::warn!(error = %e, "the thread that deletes an old thumbnail cache could not start");
            }
        })
        .map_err(|e| Error::Failed(format!("can't start the thread that opens the thumbnail cache: {e}")))?;
    Ok(vec![opener, forwarder])
}

/// Apply the thumbnail cache's events to the inbox, on a thread that ends when the cache's bus is dropped: a failure is
/// posted, and the first success after one clears it (`pg_thumbcache::Event::effect`). The writer thread owns that bus
/// and drops it when it returns; `App::shutdown` stops it by closing the cache. An error if the thread can't be started.
fn forward_thumb_events(events: Arc<Bus<pg_thumbcache::Event>>, inbox: Arc<Inbox>) -> Result<JoinHandle<()>> {
    let sub = events.subscribe();
    std::thread::Builder::new()
        .name("thumb-events".into())
        .spawn(move || {
            while let Some(event) = sub.recv() {
                match event.effect() {
                    Some(Effect::Post(notice)) => {
                        // The inbox logs every notice it posts, its technical account included (under the notice's source).
                        inbox.post_notice(notice);
                    }
                    Some(Effect::Resolve(trigger)) => inbox.clear_resolved_by(trigger),
                    None => {}
                }
            }
        })
        .map_err(|e| Error::Failed(format!("can't start the thumbnail event forwarder: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogs::path_of;
    #[cfg(windows)]
    use crate::mount_watch::NoNotifications;
    use pg_model::ids::FileId;

    // A catalog path becomes the exact system path, a name with no UTF-8 form included, in the form that reaches the
    // file exactly (the verbatim one on Windows).
    #[test]
    fn a_catalog_path_is_the_exact_system_path() {
        // A lone surrogate (WTF-8 on Windows; the same bytes are a non-UTF-8 name on Unix).
        let text: &[u8] = if cfg!(windows) { b"D:\\a\\x\xED\xA0\x80.jpg" } else { b"/a/x\xED\xA0\x80.jpg" };
        let path = pg_platform::native::PATH_RULES.parse_bytes(text).unwrap();
        assert_eq!(pg_platform::native::PATH_RULES.join(&path), text);
        let mounts = pg_catalog::fixture::test_mounts(pg_platform::native::PATH_RULES);
        let location = mounts.locate(&path).expect("the test's drive is mounted");
        let opened = path_of(&mounts, &location).unwrap();
        assert_eq!(opened, pg_platform::names::disk_path_of(text));
        let disk: &[u8] = if cfg!(windows) { b"\\\\?\\D:\\a\\x\xED\xA0\x80.jpg" } else { text };
        assert_eq!(pg_platform::names::canonical_of(&opened), disk);
        // A location whose volume is mounted nowhere has no path: it is offline, not opened relative to anything.
        let offline = pg_model::location::Location::new(0xDEAD, location.parts().to_vec());
        assert!(path_of(&mounts, &offline).is_err());
    }

    // The failure says why the path can't be had: an unread table is not "not connected", which the read would contradict.
    #[test]
    fn path_of_says_why_a_file_cannot_be_opened() {
        let mounts = pg_catalog::fixture::test_mounts(pg_platform::native::PATH_RULES);
        let path = pg_platform::native::PATH_RULES.parse_bytes(b"D:\\a\\b.jpg").unwrap();
        let location = mounts.locate(&path).expect("the test's drive is mounted");
        let unread = pg_platform::mounts::MountTable::unknown(pg_platform::native::PATH_RULES);
        let message = path_of(&unread, &location).unwrap_err().to_string();
        assert!(message.contains("not been read yet"), "{message}");
        assert!(!message.contains("isn't connected"), "{message}");
        let offline = pg_model::location::Location::new(0xDEAD, location.parts().to_vec());
        let message = path_of(&mounts, &offline).unwrap_err().to_string();
        assert!(message.contains("isn't connected"), "{message}");
    }

    // A file the catalog holds opens by its exact path, through the app's catalog connections: a folder and a name with
    // no UTF-8 form (a lone surrogate on Windows, a raw byte on Unix).
    #[test]
    fn a_file_of_the_catalog_opens_by_its_exact_path() {
        use pg_catalog::fixture::{self, File};
        use pg_model::ids::FolderId;
        let dir = pg_testkit::run_folder("scratch_app", "file-path").unwrap();
        // The fixture's drives: its `D:` (or `/`) is mounted where the folder's text says.
        let mounts = pg_platform::mounts::Mounts::fixed(fixture::test_mounts(pg_platform::native::PATH_RULES));
        let app = App::open(Config { mounts: MountsSource::Fixed(mounts), ..Config::in_home(&dir) }).unwrap();
        let folder = if cfg!(windows) { r"D:\a" } else { "/a" };
        let name: &'static [u8] = b"x\xED\xA0\x80.jpg";
        app.catalogs()
            .with_catalog(|c| {
                fixture::state::add_scan(c, 1, folder).unwrap();
                fixture::state::add_folder(c, 1, folder).unwrap();
                fixture::insert(c, &[File::named(FileId::new(1), FolderId::new(1), name, 10, 0)]).unwrap();
                Ok(())
            })
            .unwrap();
        let text: &[u8] = if cfg!(windows) { b"D:\\a\\x\xED\xA0\x80.jpg" } else { b"/a/x\xED\xA0\x80.jpg" };
        let (answer, replies) = std::sync::mpsc::channel();
        let by_id = answer.clone();
        app.point().file_path(FileId::new(1), move |r| by_id.send(r).unwrap());
        assert_eq!(replies.recv().unwrap().unwrap(), pg_platform::names::disk_path_of(text));
        app.point().file_path(FileId::new(2), move |r| answer.send(r).unwrap());
        assert!(matches!(replies.recv().unwrap(), Err(Error::UnknownFile(id)) if id == FileId::new(2)));
        app.shutdown();
        drop(app);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // The shutdown is idempotent, and the drop calls it: after either, nothing holds the app's files, so its folder can
    // be removed.
    #[test]
    fn the_shutdown_is_idempotent_and_the_drop_calls_it() {
        let dir = pg_testkit::run_folder("scratch_app", "shutdown-twice").unwrap();
        let app = App::open(Config::in_home(&dir)).unwrap();
        app.inbox().post_notice(Notice::FolderNotAdded { error: "kept at the shutdown".into() });
        app.stop().unwrap();
        app.shutdown();
        app.shutdown();
        drop(app);
        pg_testkit::remove_app_folder(&dir).unwrap();
        assert!(pg_testkit::only_scratch_left(&dir), "nothing of the app is left after the shutdown");
        // Dropped without a shutdown: the drop does it.
        let dir = pg_testkit::run_folder("scratch_app", "shutdown-by-drop").unwrap();
        let app = App::open(Config::in_home(&dir)).unwrap();
        app.stop().unwrap();
        drop(app);
        pg_testkit::remove_app_folder(&dir).unwrap();
        assert!(pg_testkit::only_scratch_left(&dir), "nothing of the app is left after the shutdown");
    }

    // The stop and the shutdown say what the calling thread is doing: the note it kept from the start (here one the test
    // sets, as the catalog's open leaves "the catalog is prepared") is replaced by each step's, and the thread is no
    // longer parked once each returns (it is parked while they wait, so a main thread that no longer ticks is not judged).
    #[test]
    fn the_stop_and_the_shutdown_replace_the_start_note_with_their_steps() {
        let dir = pg_testkit::run_folder("scratch_app", "stop-notes").unwrap();
        let app = App::open(Config::in_home(&dir)).unwrap();
        pg_span::note("setting the version marks");
        let pulse = pg_span::current().expect("the test thread has a pulse");
        app.stop().unwrap();
        assert_eq!(pulse.note().as_deref(), Some("app.stop: stopped"));
        assert!(!pulse.is_parked(), "the park ends with the stop");
        app.shutdown();
        assert_eq!(pulse.note().as_deref(), Some("app.shutdown: closed"));
        assert!(!pulse.is_parked(), "the park ends with the shutdown");
        drop(app);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A folder on a drive the table doesn't know yet is added once the drives are read again: the add waits for that read
    // (the ticket) and then locates the folder. Its drive comes into the listing only once the test asks, so the add's first
    // try (against the table as it was) is refused and the second is not.
    #[cfg(windows)]
    #[test]
    fn an_add_on_a_drive_the_table_lacks_waits_for_the_drives_to_be_read() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        use pg_platform::mounts::{Identify, Identity, Listed, Listing, MountPoint, Probe, ReadKey, SystemReader};

        use crate::config::MountParts;

        let dir = pg_testkit::run_folder("scratch_app", "add-waits-for-drives").unwrap();
        let folder = dir.join("photos");
        std::fs::create_dir_all(&folder).unwrap();
        let drive: String = dir.to_string_lossy().chars().take(2).collect();
        let present = Arc::new(AtomicBool::new(false));
        let listing: Listing = {
            let (present, drive) = (Arc::clone(&present), drive);
            Arc::new(move || {
                if !present.load(Ordering::SeqCst) {
                    return Ok(Vec::new());
                }
                let guid = r"\\?\Volume{77}\".to_string();
                Ok(vec![Listed {
                    guid_path: guid.clone(),
                    points: vec![MountPoint::whole(pg_model::rules::PathRules::Windows.parse(&drive).unwrap())],
                    key: ReadKey::volume_guid(&guid),
                    device: None,
                    fstype: String::new(),
                    preset: None,
                }])
            })
        };
        let identify: Identify = Arc::new(|_| {
            Ok(Probe::Identified(Identity { volume: 77, device: None, label: Some("Photos".to_string()) }))
        });
        let parts = MountParts { source: Box::new(NoNotifications), reader: SystemReader::new(listing, identify) };
        let app = App::open(Config { mounts: MountsSource::Injected(parts), ..Config::in_home(&dir) }).unwrap();

        // The first read is over, and found no drive. The drive is there now, but the table is only replaced by a read, which
        // the add asks for.
        let soon = std::time::Instant::now() + std::time::Duration::from_secs(10);
        assert!(app.mount_watch().known(Some(soon), &|| false).known(), "the first read finishes");
        present.store(true, Ordering::SeqCst);
        let added = app.library().add_folder(&folder).expect("the add waits for the read and locates the folder");
        assert_eq!(added.location.volume(), 77, "the folder is on the drive the read found");
        assert!(added.new);

        // The add made the volume's row, after the read that found the drive, and woke the records worker: it writes the
        // drive's name into the row (the label and the GUID path the drive gave), with no request for it (the wait panics
        // if it doesn't).
        pg_testkit::wait_until(
            std::time::Duration::from_secs(10),
            || "the drive's name in the records",
            || {
                app.catalogs()
                    .with_catalog(|c| c.volume_records())
                    .map(|rows| {
                        rows.iter().any(|r| r.serial == 77 && r.label == "Photos" && r.guid_path == r"\\?\Volume{77}\")
                    })
                    .unwrap_or(false)
            },
        );

        app.shutdown();
        drop(app);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A mounted volume whose catalog row does not exist yet owes nothing (no write, no timer), and its name is written once a
    // walk makes the row: the walk's end (`Change::Scanned` on the job's bus) wakes the records worker, with no request or
    // change of the drives in between.
    #[test]
    fn a_volume_with_no_row_is_named_once_a_walk_makes_its_row() {
        use pg_model::location::Location;
        use pg_platform::mounts::{Identify, Identity, Listed, Listing, MountPoint, Probe, ReadKey, SystemReader};

        use crate::config::MountParts;

        let dir = pg_testkit::run_folder("scratch_app", "records-retry").unwrap();
        let guid = r"\\?\Volume{77}\".to_string();
        let listing: Listing = {
            let guid = guid.clone();
            Arc::new(move || {
                Ok(vec![Listed {
                    guid_path: guid.clone(),
                    points: vec![MountPoint::whole(pg_model::rules::PathRules::Windows.parse("Z:").unwrap())],
                    key: ReadKey::volume_guid(&guid),
                    device: None,
                    fstype: String::new(),
                    preset: None,
                }])
            })
        };
        let identify: Identify = Arc::new(|_| {
            Ok(Probe::Identified(Identity { volume: 77, device: None, label: Some("Photos".to_string()) }))
        });
        let parts = MountParts {
            source: Box::new(crate::mount_watch::NoNotifications),
            reader: SystemReader::new(listing, identify),
        };
        let app = App::open(Config { mounts: MountsSource::Injected(parts), ..Config::in_home(&dir) }).unwrap();
        let named = |app: &App| {
            app.catalogs()
                .with_catalog(|c| c.volume_records())
                .map(|rows| rows.iter().any(|r| r.serial == 77 && r.label == "Photos" && r.guid_path == guid))
                .unwrap_or(false)
        };
        // The job's bus, as the library's start hands it to the thread that watches the walks (not started here: its lanes
        // would probe the test's drive).
        let job = pg_jobs::events::Bus::new(8);
        crate::library::watch_walks(&job, Arc::downgrade(app.mount_watch()));
        assert!(!named(&app), "the start's pass found no row, so nothing is written yet");
        // The row is made, as a walk's first folder on the volume makes it (`volume_id`), and the walk's end is announced.
        app.catalogs().with_catalog(|c| c.add_root(&Location::volume_root(77)).map(|_| ())).unwrap();
        job.publish(pg_model::job::Change::Scanned);
        pg_testkit::wait_until(
            std::time::Duration::from_secs(10),
            || "the volume's name in the records",
            || named(&app),
        );
        drop(job);
        app.shutdown();
        drop(app);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // Drives whose listing does not come hold up nothing: the app opens, its library starts, and the late listing makes the
    // drives known by itself. A shutdown while the listing never comes ends too.
    #[test]
    fn the_app_opens_while_the_drives_do_not_answer() {
        use std::time::{Duration, Instant};

        use pg_platform::mounts::{Identity, Listing, Probe, SystemReader};

        use crate::config::MountParts;

        // A read's deadline here is far past `LIMIT`, so an open or a shutdown that waited for the listing is over the
        // limit, and one that didn't is under it however busy the machine is.
        const DEADLINE: Duration = Duration::from_secs(600);
        const LIMIT: Duration = Duration::from_secs(60);

        for answers in [true, false] {
            let dir = pg_testkit::run_folder("scratch_app", "drives-late").unwrap();
            let (release, hold) = std::sync::mpsc::channel::<()>();
            let hold = Mutex::new(hold);
            let listing: Listing = Arc::new(move || {
                let held = hold.lock().unwrap();
                match held.recv() {
                    Ok(()) | Err(_) => {}
                }
                Ok(Vec::new())
            });
            let reader = SystemReader::new(
                listing,
                Arc::new(|_| Ok(Probe::Identified(Identity { volume: 77, device: None, label: None }))),
            )
            .with_deadline(DEADLINE);
            let parts = MountParts { source: Box::new(crate::mount_watch::NoNotifications), reader };
            let began = Instant::now();
            let app = App::open(Config { mounts: MountsSource::Injected(parts), ..Config::in_home(&dir) }).unwrap();
            let started = app.library().start().unwrap();
            assert!(std::ptr::eq(started, app.library().running().unwrap()), "start gives the running library");
            assert!(began.elapsed() < LIMIT, "the open waited: {:?}", began.elapsed());
            assert!(!app.library().mounts().table().known(), "the drives are not read yet");
            if answers {
                // The listings after this one answer at once: a closed channel does not block.
                drop(release);
                let soon = Instant::now() + Duration::from_secs(20);
                assert!(app.mount_watch().known(Some(soon), &|| false).known(), "the late listing is used");
                app.stop().unwrap();
                app.shutdown();
            } else {
                let began = Instant::now();
                app.stop().unwrap();
                app.shutdown();
                assert!(began.elapsed() < LIMIT, "the shutdown waited: {:?}", began.elapsed());
                drop(release);
            }
            drop(app);
            pg_testkit::remove_app_folder(&dir).unwrap();
        }
    }

    // A thumbnail cache another program has locked holds up nothing: the app opens without it, says nothing, and has it once
    // the lock is let go. An app closed while it still waits closes at once, and says nothing either.
    #[test]
    fn the_app_opens_while_the_thumbnail_cache_is_locked() {
        use std::time::{Duration, Instant};

        for lets_go in [true, false] {
            let dir = pg_testkit::run_folder("scratch_app", "cache-locked").unwrap();
            let config = Config::in_home(&dir);
            std::fs::create_dir_all(config.layout.catalog_dir()).unwrap();
            let lock = std::fs::File::create(pg_platform::file::beside(
                &config.layout.thumbs_path(),
                pg_platform::file::LOCK_SUFFIX,
            ))
            .unwrap();
            lock.lock().unwrap();
            let app = App::open(config).unwrap();
            let started = app.library().start().unwrap();
            assert!(std::ptr::eq(started, app.library().running().unwrap()), "start gives the running library");
            assert!(app.thumbs().is_opening(), "the app is open before its cache");
            assert!(!app.library().quiescent(), "the thumbnail pass is still owed");
            if lets_go {
                drop(lock);
                app.thumbs().wait_opened();
                assert!(app.thumbs().cap().unwrap() > 0, "the cache is open");
                // The pass the open released runs out first, so the stop has no job in progress to wait for.
                pg_testkit::wait_until(
                    Duration::from_secs(60),
                    || "the thumbnail pass to run",
                    || app.library().quiescent(),
                );
                app.stop().unwrap();
                app.shutdown();
            } else {
                let began = Instant::now();
                app.stop().unwrap();
                app.shutdown();
                assert!(began.elapsed() < Duration::from_secs(10), "the shutdown waited: {:?}", began.elapsed());
                drop(lock);
            }
            drop(app);
            pg_testkit::remove_app_folder(&dir).unwrap();
        }
    }

    // A borrow of the catalog that starts after the close is refused: it would open the catalog again, and the connection it
    // opened would never be closed. A borrower running across the close is the one that may still succeed.
    #[test]
    fn a_catalog_borrow_after_the_close_does_not_reopen_the_catalog() {
        let dir = pg_testkit::run_folder("scratch_app", "closed-catalog").unwrap();
        let app = App::open(Config::in_home(&dir)).unwrap();
        let catalogs = Arc::clone(&app.catalogs);
        let closed = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let reopened = Arc::new(AtomicBool::new(false));
        let borrower = {
            let (catalogs, closed, stop, reopened) =
                (Arc::clone(&catalogs), Arc::clone(&closed), Arc::clone(&stop), Arc::clone(&reopened));
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    // Read before the borrow: once the close has finished, a borrow must be refused.
                    let after_close = closed.load(Ordering::SeqCst);
                    let borrowed = catalogs.with_catalog(|c| c.volume_records()).is_ok();
                    if after_close && borrowed {
                        reopened.store(true, Ordering::SeqCst);
                    }
                }
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(100));
        app.shutdown();
        closed.store(true, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(100));
        stop.store(true, Ordering::SeqCst);
        borrower.join().unwrap();
        assert!(!reopened.load(Ordering::SeqCst), "a borrow after the close reopened the catalog");
        assert!(catalogs.with_catalog(|c| c.volume_records()).is_err(), "the closed catalog refuses a borrow");
        drop(catalogs);
        drop(app);
        pg_testkit::remove_app_folder(&dir).unwrap();
    }
}
