//! The library (the folders the user added) and the background work that keeps the catalog and the files in step: the
//! job that scans, imports, makes thumbnails and saves cropped copies, and the writer that puts ratings and turns into
//! the files. Both run in `pg_app` (`App::library`), which announces what changed on one bus. A thread here subscribes
//! to that bus and hands the changes to the Qt thread in passes: one pass is queued at a time, and it handles what came
//! in meanwhile, each kind once. The Qt thread reads the new state and updates the properties and emits `scanned`,
//! `imported` and `filesChanged`. QML doesn't poll.

use crate::bridges::library_bridge::qobject;

use core::pin::Pin;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use std::path::Path;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList};
use pg_client::revision::Ticket;
use pg_model::addition::Added;
use pg_model::ids::RootId;
use pg_model::job::{Cause, Change};
use pg_model::location::Location;
use pg_model::notice::Notice;
use pg_model::progress::PassPhase;
use pg_model::removal::Begun;
use pg_model::size::ThumbHeight;
use pg_model::write::WriteError;
use pg_wording::Message;

use pg_desktop_core::app;
use pg_desktop_core::pump::Pending;
use pg_desktop_shared::bridges::picker_state::Purpose;
use pg_desktop_shared::picker;

/// Whether the window has seen a lane of the job yet (the startup stage `pg_stage_first_lane` is then reached). Read on
/// the Qt thread's progress passes, so the lanes are counted only until the first one shows.
static FIRST_LANE_SEEN: AtomicBool = AtomicBool::new(false);

/// The library, once `start` has started it: what the change pump, the folder operations and the lane rows read.
pub fn running() -> Option<&'static pg_app::Library> {
    app::get().library().running()
}

/// The grid's thumbnail height, as the shell reports it on each change. The service holds it from before the job starts,
/// so the job makes the thumbnails at it whenever it runs.
pub fn set_thumb_height(height: ThumbHeight) {
    app::get().library().set_thumb_height(height);
}

/// What the pending changes come to: each kind is handled once per pass, however many came in. The rounds are counted.
#[derive(Default)]
struct Changes {
    progress: bool,
    writes: bool,
    turned: bool,
    scanned: bool,
    imported: bool,
    rounds: u32,
}

impl Changes {
    /// Whether any change is pending: a pass with none says nothing.
    fn any(&self) -> bool {
        self.progress || self.writes || self.turned || self.scanned || self.imported || self.rounds > 0
    }

    fn add(&mut self, change: Change) {
        match change {
            Change::Progress => self.progress = true,
            Change::Writes => self.writes = true,
            Change::Turned => self.turned = true,
            Change::Scanned => self.scanned = true,
            Change::Imported => self.imported = true,
            Change::Round => self.rounds += 1,
        }
    }
}

/// Why a job failed on a file: the error's text, or the words for a panic the job caught on it.
fn cause_text(cause: &Cause) -> String {
    match cause {
        Cause::Error(error) => pg_wording::render(&Message::FailureDetail { error: error.clone() }),
        Cause::Panicked(message) => pg_wording::render(&Message::FilePanicked { message: message.clone() }),
    }
}

/// Why a folder's path couldn't be added, in the client's words.
fn path_words(e: &pg_platform::names::NormalizeError) -> String {
    use pg_platform::names::{NormalizeError, shown};
    match e {
        NormalizeError::Unreadable { path, error } => {
            pg_wording::render(&Message::PathUnreadable { path: shown(path), error: error.to_string() })
        }
        NormalizeError::NotAPath { path } => pg_wording::render(&Message::NotAPath { path: shown(path) }),
    }
}

impl qobject::Library {
    /// The drives' names follow the mount table: from the first read of the folders on, a change reads the folders and the
    /// removals again (`drives_changed`, on the Qt thread). Made once; a second call is a no-op.
    fn follow_drives(mut self: Pin<&mut Self>) {
        if self.as_mut().rust_mut().drives.is_some() {
            return;
        }
        let model = self.qt_thread();
        let gate = pg_desktop_core::mount_events::Gate::new();
        let run = gate.clone();
        let registration = app::mount_events().register(gate, move || {
            let run = run.clone();
            pg_desktop_core::pump::deliver(&model, move |window| {
                run.taken();
                window.drives_changed();
            });
        });
        self.as_mut().rust_mut().drives = Some(registration);
    }

    /// The mount table changed: the folders and the removals are read again, so their texts name the drives as they are now.
    fn drives_changed(mut self: Pin<&mut Self>) {
        self.as_mut().load_removals();
        self.as_mut().load_roots();
    }

    /// The library's folders are read again, on the point lane; the list is set when the read arrives, unless a newer read
    /// was asked for since (`roots_read`).
    fn load_roots(mut self: Pin<&mut Self>) {
        self.as_mut().follow_drives();
        let ticket = self.as_mut().rust_mut().root_reads.issue();
        let window = self.qt_thread();
        app::get().point().roots(move |read| {
            pg_desktop_core::pump::deliver(&window, move |window| window.roots_read(ticket, read));
        });
    }

    /// The library's folders, as the catalog has them, read. When they can't be read, the inbox says why and the list stays
    /// as it was: a read that failed is not taken for an empty library (the grid's "no folders" text, the panel's "no
    /// folders yet", and the row numbers a removal is asked by all follow the list).
    fn roots_read(mut self: Pin<&mut Self>, ticket: Ticket, read: pg_app::Result<Vec<pg_model::root::Root>>) {
        if !self.rust().root_reads.is_latest(ticket) {
            return;
        }
        let roots = match read {
            Ok(roots) => roots,
            Err(e) => {
                app::post(Notice::FoldersUnreadable { error: pg_model::notice::error_text(&e) });
                self.as_mut().load_removals();
                return;
            }
        };
        let places = app::places();
        let texts: QStringList = roots.iter().map(|r| QString::from(&places.show(&r.location))).collect();
        self.as_mut().rust_mut().root_ids = roots.iter().map(|r| r.id).collect();
        self.as_mut().rust_mut().root_paths = roots.iter().map(|r| r.location.clone()).collect();
        self.as_mut().load_removals();
        self.set_roots(texts);
    }

    /// The removals not finished are asked for on the point lane; the answer lands in `removals_read`.
    fn load_removals(mut self: Pin<&mut Self>) {
        let ticket = self.as_mut().rust_mut().removal_reads.issue();
        let window = self.qt_thread();
        app::get().point().removals(move |read| {
            pg_desktop_core::pump::deliver(&window, move |window| window.removals_read(ticket, read));
        });
    }

    /// The removals not finished, listed under the folders: each with its state (kept for an unfinished write, or still
    /// removing). When they can't be read, the inbox says why and the list stays as it was; a read that arrives after a
    /// newer one is dropped.
    fn removals_read(mut self: Pin<&mut Self>, ticket: Ticket, read: pg_app::Result<Vec<(Location, u64)>>) {
        if !self.rust().removal_reads.is_latest(ticket) {
            return;
        }
        let pending = match read {
            Ok(pending) => pending,
            Err(e) => {
                app::post(Notice::FoldersUnreadable { error: pg_model::notice::error_text(&e) });
                return;
            }
        };
        let places = app::places();
        let folders = |kept: bool| -> QStringList {
            pending
                .iter()
                .filter(|(_, deferred)| (*deferred > 0) == kept)
                .map(|(path, _)| QString::from(&places.show(path)))
                .collect()
        };
        // The exact paths of the kept removals, row for row with their texts: Discard is asked for by row.
        let kept_paths: Vec<_> =
            pending.iter().filter(|(_, deferred)| *deferred > 0).map(|(path, _)| path.clone()).collect();
        let kept = folders(true);
        let removing = folders(false);
        self.as_mut().rust_mut().kept_removal_paths = kept_paths;
        self.as_mut().set_kept_removals(kept);
        self.set_removing_removals(removing);
    }

    /// The Discard button, after the window asks: names the kept removal at `row` of `keptRemovals` (the dialog's text, `""`
    /// for none) and keeps its exact path for `confirmDiscard`. The removal is found by that path in the catalog's pending
    /// removals: the list's text is lossy, and a list read before a change is never acted on by its position alone.
    pub fn ask_discard(mut self: Pin<&mut Self>, row: i32) -> QString {
        let path = usize::try_from(row).ok().and_then(|index| self.rust().kept_removal_paths.get(index)).cloned();
        let text = path.as_ref().map_or_else(QString::default, |path| QString::from(&app::places().show(path)));
        self.as_mut().rust_mut().asked_discard = path;
        text
    }

    /// The dialog's "Discard changes": gives up the removal `askDiscard` named, if the window still has it.
    pub fn confirm_discard(mut self: Pin<&mut Self>) {
        let Some(shown) = self.as_mut().rust_mut().asked_discard.take() else { return };
        self.as_mut().discard_shown(shown);
    }

    /// Gives up the kept removal with the exact path `shown`, if it still waits for unfinished writes. The removals are
    /// read on the point lane first; the discard is then made on the window's thread, as before.
    fn discard_shown(self: Pin<&mut Self>, shown: Location) {
        let window = self.qt_thread();
        app::get().point().removals(move |read| {
            pg_desktop_core::pump::deliver(&window, move |window| window.discard_checked(shown, read));
        });
    }

    /// `discard_shown`, once the removals are read: discards `shown` if the read still has it.
    fn discard_checked(mut self: Pin<&mut Self>, shown: Location, read: pg_app::Result<Vec<(Location, u64)>>) {
        let pending = match read {
            Ok(pending) => pending,
            Err(e) => {
                app::post(Notice::DiscardFailed { error: pg_model::notice::error_text(&e) });
                return;
            }
        };
        let library = app::get().library();
        if !pending.iter().any(|(path, _)| *path == shown) {
            // It is gone since the list was read (the job finished it, or it was discarded): nothing is discarded.
            self.as_mut().load_removals();
            return;
        }
        // The list is read again either way: a discard can fail after the catalog has dropped the removal.
        let result = library.discard_removal(&shown);
        self.as_mut().load_roots();
        if let Err(e) = result {
            app::post(Notice::DiscardFailed { error: pg_model::notice::error_text(&e) });
        }
    }

    /// Starts the library for this window's object: the library itself is started once per process, so a window made
    /// again (live reload) finds it running, and still lists its folders and takes its changes (`app::Library::start`
    /// returns the one running). The library's start (its catalog's open) runs off the window's thread; the window takes
    /// its changes when it is ready (`library_started`).
    pub fn start(mut self: Pin<&mut Self>) {
        if self.started {
            return;
        }
        self.as_mut().load_roots();
        let window = self.qt_thread();
        pg_desktop_core::worker::run(move || {
            let started = app::get().library().start().map(|_| ());
            pg_desktop_core::pump::deliver(&window, move |window| window.library_started(started));
        });
    }

    /// The library's start, as the worker made it: a failure is said, and the window takes the library's changes.
    fn library_started(mut self: Pin<&mut Self>, started: pg_app::Result<()>) {
        if let Err(e) = started {
            // Nothing is scanned, imported or written: the inbox says so, not only the log.
            app::post(Notice::LibraryUnavailable { error: pg_model::notice::error_text(&e) });
            return;
        }
        if self.started {
            return;
        }
        let library = match app::get().library().start() {
            Ok(library) => library,
            Err(e) => {
                app::post(Notice::LibraryUnavailable { error: pg_model::notice::error_text(&e) });
                return;
            }
        };
        self.as_mut().rust_mut().started = true;
        pg_trace::pg_stage_library_started();
        // Subscribed before the pump starts, so no change is missed between the start and the first one it handles.
        let changes = library.changes().subscribe();
        // Without its thread the window isn't told the library's changes; the log says why.
        let pump = pg_desktop_core::pump::start(
            "lib-changes",
            self.qt_thread(),
            move || changes.recv(),
            Changes::add,
            |library, pending| library.on_pass(&pending),
        );
        if let Err(e) = pump {
            tracing::warn!("the change pump didn't start: {e:#}");
            // The window would show nothing of the background's changes: the inbox says so, not only the log.
            app::post(Notice::ChangesUnseen { error: pg_model::notice::error_text(&e) });
        }
        // The state as it is now, for what was announced before the pump.
        self.as_mut().refresh_progress_and_poke();
        self.as_mut().refresh_writes();
    }

    /// One pass on the Qt thread: the changes that came in since the last one, each kind handled once, in this order.
    fn on_pass(mut self: Pin<&mut Self>, pending: &Mutex<Pending<Changes>>) {
        let taken = Pending::take(pending);
        if taken.any() {
            // What the window re-reads for these changes (the grid, the tree, the counts): the record says which.
            tracing::debug!(
                progress = taken.progress,
                writes = taken.writes,
                turned = taken.turned,
                scanned = taken.scanned,
                imported = taken.imported,
                rounds = taken.rounds,
                "the window takes the library's changes"
            );
        }
        if taken.progress {
            self.as_mut().refresh_progress_and_poke();
        }
        if taken.writes {
            self.as_mut().refresh_writes();
        }
        if taken.turned {
            // A turned file's analysis is stale: the job re-analyzes it, and the views reload it.
            if let Some(library) = running() {
                library.wake_turned();
            }
            self.as_mut().files_changed();
        }
        if taken.scanned {
            // The scan asked for has ended: the window need not wait for it any more.
            self.as_mut().set_scan_pending(false);
            // A folder can have left the library since the list was read (a removal finished by the job, or from a command).
            self.as_mut().load_roots();
            self.as_mut().scanned();
        }
        if taken.imported {
            self.as_mut().imported();
        }
        // The job's rounds, counted as stages for measuring. A round's passes write on their own
        // connections: the inbox looks for what they changed.
        for _ in 0..taken.rounds {
            pg_trace::pg_stage_round_done();
        }
        if taken.rounds > 0 {
            app::get().inbox().check_now();
        }
    }

    /// `refresh_progress`, and the inbox poked when a pass has failed files: the inbox's "N failed" link follows the pass, so
    /// it is poked here, not left to the inbox's poll (30 s) or to the job's next round.
    fn refresh_progress_and_poke(self: Pin<&mut Self>) {
        if self.refresh_progress() > 0 {
            app::get().inbox().check_now();
        }
    }

    /// The job's busy state, then the lane rows are told (`progressed`), which read the job's rows themselves. Returns the
    /// pass's failed count (0 when no job runs), which `refresh_progress_and_poke` pokes the inbox on.
    fn refresh_progress(mut self: Pin<&mut Self>) -> u64 {
        let Some(library) = running() else { return 0 };
        // The first lane the window sees is a startup stage (`pg_stage_first_lane`): looked for until it is seen, then not.
        if !FIRST_LANE_SEEN.load(Ordering::Relaxed) && !library.lane_lines().lanes.is_empty() {
            FIRST_LANE_SEEN.store(true, Ordering::Relaxed);
            pg_trace::pg_stage_first_lane();
        }
        let p = &library.status().progress;
        // The job has shown itself: a scan asked for is no longer waited for on its account (`scanPending`).
        if p.phase != PassPhase::Idle {
            self.as_mut().set_scan_pending(false);
        }
        self.as_mut().set_busy(p.phase != PassPhase::Idle);
        self.as_mut().progressed();
        p.failed
    }

    /// The writer's queue and its latest failure, on the status line: display only. The inbox hears of the writer from
    /// the writer and the library themselves (`write-failed` and `write-dropped` from the writer as its status changes,
    /// `write-stopped` where its restarts run out), never from here.
    fn refresh_writes(mut self: Pin<&mut Self>) {
        let Some(library) = running() else { return };
        let s = library.status().writes;
        let error = s.error.as_ref().map(|e| match e {
            WriteError::Failed(cause) | WriteError::CopyIncomplete { cause, .. } => cause_text(cause),
        });
        let writes = pg_wording::write_status(s.queued, error.as_deref());
        if self.writes.to_string() != writes {
            self.as_mut().set_writes(QString::from(&writes));
        }
        self.as_mut().set_write_failed(s.error.is_some());
    }

    /// The Add folder button, after the picker chose: adds the folder the picker holds for `AddFolder`, if one was chosen.
    pub fn add_picked(mut self: Pin<&mut Self>) {
        if let Some(path) = picker::take(Purpose::AddFolder) {
            self.as_mut().add_path(&path);
        }
    }

    /// Add the folder at `path` (exact). The add runs on its own thread: it may wait for the drives to be read again
    /// (`LibraryService::add_folder`), and the window's thread does not wait on them. The outcome is said on the window's
    /// thread (`folder_added`).
    fn add_path(self: Pin<&mut Self>, path: &Path) {
        let window = self.qt_thread();
        let path = path.to_path_buf();
        let spawned = std::thread::Builder::new().name("add folder".into()).spawn(move || {
            let outcome = app::get().library().add_folder(&path);
            pg_desktop_core::pump::deliver(&window, move |window| window.folder_added(outcome));
        });
        if let Err(e) = spawned {
            app::post(Notice::FolderNotAdded { error: pg_model::notice::error_text(&e) });
        }
    }

    /// The window was activated: the drives are read again when the system gives the app no device notifications, so a
    /// drive that came while the window was away is seen. Asked for, not waited for: the window's thread does not wait on a
    /// read.
    pub fn refresh_drives(self: Pin<&mut Self>) {
        let watch = app::get().mount_watch();
        if !watch.devices_notify() {
            // The read's ticket is the watch's to log (`mounts.event`); the window waits for nothing, so it is not kept.
            let ticket = watch.request_read();
            tracing::debug!(?ticket, "the drives were asked to be read again");
        }
    }

    /// The outcome of an add, said on the window's thread: a folder already there is rescanned (the app scans it either way),
    /// and why a folder wasn't added is said.
    fn folder_added(mut self: Pin<&mut Self>, outcome: pg_app::Result<Added>) {
        match outcome {
            Ok(added) => {
                // A folder already in the library is rescanned (the app scans it either way): a scan is asked for while the
                // library runs.
                if running().is_some() {
                    self.as_mut().set_scan_pending(true);
                }
                if !added.new {
                    app::post(Notice::FolderAlreadyAdded { folder: added.folder });
                }
                self.as_mut().load_roots();
            }
            Err(pg_app::Error::FolderRefused { folder, reason }) => app::post(Notice::FolderRefused { folder, reason }),
            Err(pg_app::Error::FolderPath(e)) => app::post(Notice::FolderNotAdded { error: path_words(&e) }),
            Err(e) => app::post(Notice::FolderNotAdded { error: pg_model::notice::error_text(&e) }),
        }
    }

    /// The Remove button, after the window asks: names the library folder at `row` of `roots` (the dialog's text, `""` for
    /// none) and keeps its id and exact path for `confirmRemove`, which removes it. The row is not kept: the folder is what
    /// the removal is for, and `begin_removal` refuses a folder that changed since it was read.
    pub fn ask_remove(mut self: Pin<&mut Self>, row: i32) -> QString {
        let folder = usize::try_from(row).ok().and_then(|index| {
            let id = self.rust().root_ids.get(index).copied()?;
            let path = self.rust().root_paths.get(index).cloned()?;
            Some((id, path))
        });
        let text = folder.as_ref().map_or_else(QString::default, |(_, path)| QString::from(&app::places().show(path)));
        self.as_mut().rust_mut().asked_removal = folder;
        text
    }

    /// The dialog's "Remove": removes the folder `askRemove` named, if the window still has it.
    pub fn confirm_remove(mut self: Pin<&mut Self>) {
        let Some((id, path)) = self.as_mut().rust_mut().asked_removal.take() else { return };
        self.as_mut().remove_folder_at(id, &path);
    }

    /// Removes the library folder `id` (its exact `path`, as the catalog has it).
    fn remove_folder_at(mut self: Pin<&mut Self>, id: RootId, path: &Location) {
        match app::get().library().remove_folder(id, path) {
            // Gone from the list at once. The grid and the tree stop showing the folder's files when the removal job hides
            // them: its `Change::Scanned` is answered by the pump, which reads the grid and the tree again (`scanned`, which
            // QML answers with `reloadAll`). Without a running job there is no pump to hear it, so the window reads them
            // here: the removal then ran to its end at the start (`LibraryService::remove_folder`). A pending removal keeps
            // its previous refresh.
            Ok(Begun::Started { .. }) => {
                self.as_mut().load_roots();
                if running().is_none() {
                    self.scanned();
                }
            }
            Ok(Begun::Pending(_)) => {
                self.as_mut().load_roots();
                self.scanned();
            }
            // The list changed since it was shown: nothing was removed, and the list is read again.
            Ok(Begun::Changed | Begun::NotFound) => {
                self.as_mut().load_roots();
                app::post(Notice::FolderNotRemoved { error: pg_wording::render(&Message::FolderListChanged) });
            }
            // A failure can come after the removal was begun (the catalog's marker is set): the list is read again.
            Err(e) => {
                self.as_mut().load_roots();
                app::post(Notice::FolderNotRemoved { error: pg_model::notice::error_text(&e) });
            }
        }
    }

    /// Scans every library folder again. The folders are read on the point lane; recording the scans is a write, so it and
    /// the scan run on the worker. A folders' read that fails is said, and nothing is scanned.
    pub fn rescan(self: Pin<&mut Self>) {
        let window = self.qt_thread();
        app::get().point().roots(move |read| {
            let roots = match read {
                Ok(roots) => roots,
                Err(e) => return app::post(Notice::RescanFailed { error: pg_model::notice::error_text(&e) }),
            };
            let folders: Vec<Location> = roots.into_iter().map(|root| root.location).collect();
            pg_desktop_core::worker::run(move || match app::get().library().scan_roots(folders) {
                // The job has been asked to scan: the window waits for it from here (`scanPending`).
                Ok(()) => pg_desktop_core::pump::deliver(&window, |window| window.set_scan_pending(true)),
                Err(e) => app::post(Notice::RescanFailed { error: pg_model::notice::error_text(&e) }),
            });
        });
    }

    /// Scans the library folder at `row` of the list (as the window showed it) again. The folder is found in a fresh read on
    /// the point lane by its id and exact path: when it is not there as shown, nothing is scanned, the list is read again,
    /// and that is said. The scan itself runs on the worker, as `rescan` does.
    pub fn rescan_root(self: Pin<&mut Self>, row: i32) {
        let folder = usize::try_from(row).ok().and_then(|index| {
            let id = self.rust().root_ids.get(index).copied()?;
            let path = self.rust().root_paths.get(index).cloned()?;
            Some((id, path))
        });
        let Some((id, path)) = folder else { return };
        let window = self.qt_thread();
        app::get().point().roots(move |read| {
            let roots = match read {
                Ok(roots) => roots,
                Err(e) => return app::post(Notice::RescanFailed { error: pg_model::notice::error_text(&e) }),
            };
            if !roots.iter().any(|root| root.id == id && root.location == path) {
                app::post(Notice::RescanFailed { error: pg_wording::render(&Message::FolderListChangedRescan) });
                return pg_desktop_core::pump::deliver(&window, |window| window.load_roots());
            }
            pg_desktop_core::worker::run(move || match app::get().library().scan_roots(vec![path]) {
                // The job has been asked to scan: the window waits for it from here (`scanPending`).
                Ok(()) => pg_desktop_core::pump::deliver(&window, |window| window.set_scan_pending(true)),
                Err(e) => app::post(Notice::RescanFailed { error: pg_model::notice::error_text(&e) }),
            });
        });
    }

    /// Pauses (`paused`) or resumes the lane numbered `number`, as its row showed it: a command, not a toggle, so a click on
    /// a row that has since changed sets the state the user asked for. The crop's -1 and a lane that has retired do nothing.
    pub fn set_lane_paused(mut self: Pin<&mut Self>, number: i32, paused: bool) {
        let Some(library) = running() else { return };
        if let Ok(number) = usize::try_from(number)
            && !library.set_lane_paused(number, paused)
        {
            tracing::trace!(number, "library: no lane of that number is running: nothing paused");
        }
        self.as_mut().refresh_progress_and_poke();
    }
}
