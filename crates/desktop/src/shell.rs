//! The window's shell: the one object the window reports its events to. Each event goes to the window's controller
//! (`controller.rs`, `pg_client::controller`), which decides what happens; the shell carries out the commands that come
//! back. The model's commands (the selection, the steps, ratings, turns, lists, border marks) go to the grid model on its
//! own lane (`gallery::post`); its signals are what GalleryPage.qml presents (the grid's scroll, the viewer, the list shown,
//! the layout); the session is saved here, and the properties it mirrors
//! (the folder, the sort, the panels, the sizes) are copied from the controller after each event. The one deadline timer
//! (`deadline.rs`) is armed to the controller's next pause.
//!
//! Re-entrance: a signal is emitted within the call that caused it, and so is a qproperty's notify. A QML handler of one
//! of these signals or notifies must not call the shell back synchronously; the signals that do call it are emitted
//! later (`later`), once the call has returned.
use crate::bridges::shell_state::ShellRust;

use crate::bridges::shell_bridge::qobject;

use core::pin::Pin;
use std::cell::{Cell, RefCell};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList};
use pg_client::controller::listing::Event as ListingEvent;
use pg_client::controller::panels;
use pg_client::controller::size;
use pg_client::controller::{Command, CurrentAct, Event};
use pg_client::keys::GridKey;
use pg_client::revision::{Revisions, Ticket};
use pg_client::sort::choice_index;
use pg_client::tree::RowKind;
use pg_model::ids::{FileId, FileStamp};
use pg_model::location::Location;
use pg_model::notice::{NothingKind, Notice, Op, ViewOp};
use pg_model::rating::Rating;
use pg_model::size::{Factor, GridWidth, RowHeight, Scale};
use pg_model::turns::Turns;
use pg_model::verdict::Verdict;
use pg_model::view::SavedView;
use pg_model::volume::VolumeState;

use crate::test_hooks::{self, Hook};
use pg_desktop_core::app;
use pg_desktop_core::mount_events::{Gate, Registration};
use pg_desktop_core::rows::{file_id_of, qt_int};
use pg_desktop_core::worker;
use pg_desktop_gallery::bridges::gallery_bridge::qobject::GalleryModel;
use pg_desktop_gallery::gallery;
use pg_desktop_library::{folders, library};
use pg_desktop_shared::command_line::{hooks, path};
use pg_desktop_shared::{controller, deadline, keymap};

impl Default for ShellRust {
    /// The controller's start, mirrored: the listing the window starts with, and the size's defaults (the window sets
    /// the size and the scale when it is made).
    fn default() -> ShellRust {
        let listing = controller::listing();
        let size = controller::with(|c| *c.grid_size());
        let panels = controller::with(|c| c.panels().clone());
        ShellRust {
            folder: QString::from(&pg_platform::native::PATH_RULES.display_merged(&listing.folder)),
            recursive: listing.recursive,
            folder_kind: folders::listing_kind(&listing.folder, listing.recursive),
            descending: listing.sort.descending,
            saved_views: view_names(),
            filters_open: panels.filters_open(),
            show_borders: panels.show_borders(),
            row_height: qt_int(size.row_height().get()),
            min_row_height: qt_int(RowHeight::MIN.get()),
            max_row_height: qt_int(RowHeight::MAX.get()),
            dev_mode: panels.dev_mode(),
            revealing: false,
            reveal_error: QString::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::Shell {
    /// Runs as the window is made. A window made again (live reload) starts with its viewer closed: the window that had it
    /// open is gone without saying so, and the controller's flag would keep the grid's keys off. The controller's commands
    /// for that are carried out like any event's (`dispatch`), not dropped.
    fn initialize(self: Pin<&mut Self>) {
        self.dispatch(Event::Panel(panels::Event::SetViewerOpen(false)));
    }
}

thread_local! {
    /// The listing's revisions, on the Qt thread. A listing change (`Shell::dispatch`) supersedes what was asked for, and a
    /// Reveal takes its ticket here as it is asked for. When its folder is delivered, a ticket that has been superseded
    /// means the user chose a listing since (a folder, a view, the failed imports), which replaces the Reveal, so it is
    /// dropped. A newer Reveal supersedes an older one the same way.
    static LISTING: RefCell<Revisions> = RefCell::new(Revisions::default());
    /// The saved views' revisions, on the Qt thread. A change to them (a save, a delete) is carried out on the worker, and
    /// the names it leaves are applied when they arrive, unless a later change was asked for since (`apply_saved_views`).
    static SAVED_VIEWS: RefCell<Revisions> = RefCell::new(Revisions::default());
    /// How many Reveals are asked for and not yet delivered: `revealing` is on while there is one (each has its folder
    /// read off the window's thread).
    static REVEALS_OPEN: Cell<u32> = const { Cell::new(0) };
    /// The notice behind `revealError`, kept so its words are said again from the drives as they are when they change
    /// (`reveal_reworded`). Empty while no Reveal error is shown.
    static REVEAL_NOTICE: RefCell<Option<Notice>> = const { RefCell::new(None) };
    /// The window's registration with the drive events, made at the first Reveal error (`follow_drives`).
    static REVEAL_DRIVES: RefCell<Option<Registration>> = const { RefCell::new(None) };
}

/// A size value the window sent that is not a valid one: logged and dropped, never applied.
fn refused(what: &str, value: f64) {
    tracing::warn!("{what} {value} isn't a valid value; ignored");
}

/// The verdict the window sent as a number: 0 is a clear (`Ok(None)`), 1 to 3 are the verdicts (reject, maybe, pick), and
/// another number is no verdict (`Err`, and nothing is set).
fn verdict_arg(code: i32) -> Result<Option<Verdict>, ()> {
    let code = u8::try_from(code).map_err(|_| ())?;
    if code == 0 { Ok(None) } else { Verdict::from_code(code).map(Some).ok_or(()) }
}

/// Find similar's gate for a photo whose volume is in `state` (`None`: the photo is not in the list, and is searched as it
/// was; its read says why). A photo on an offline or unavailable drive is refused with its notice, and `open` (the panel
/// opening and clearing its results) does not run. One whose drive isn't read yet is not refused: it isn't known to be away.
fn find_similar_gate<T>(state: Option<VolumeState>, open: impl FnOnce() -> T) -> Result<T, Notice> {
    match state {
        Some(VolumeState::Offline | VolumeState::Unavailable) => {
            Err(Notice::NothingToDo { what: NothingKind::SimilarOffline })
        }
        Some(VolumeState::Online | VolumeState::Unread) | None => Ok(open()),
    }
}

/// The words of a Reveal message (`revealError`) from the locations as `places` shows them now.
fn reveal_words(notice: &Notice, places: &pg_wording::Places) -> String {
    pg_wording::notice_line(notice, places)
}

/// The listing change a click on a tree row makes. Recursion is the listing's one toggle, so the first two rows set it:
/// "All" is the empty folder with its subfolders, "Drive roots" the empty folder without them (the drive roots' own
/// files). A folder keeps the recursion as it is.
fn row_event(kind: RowKind) -> ListingEvent {
    match kind {
        RowKind::All => ListingEvent::OpenAll,
        RowKind::DriveRoots => ListingEvent::OpenRoots,
        RowKind::Folder(folder) => ListingEvent::OpenFolder(folder),
    }
}

/// Saves a session listing: the one place a session is saved, so a test runs the same code the window does. The window
/// runs it on the worker (`execute`), and reports a failure as a notice there.
fn save_session(views: &pg_app::Views, listing: &pg_model::view::Listing) -> pg_app::Result<()> {
    views.save_listing(listing)
}

/// What a command persists, as the write it comes to: the one place a save is made, so a test runs the same code the window
/// does. The change the command asks for is made now (a preference's value holds for this run at once), and its write is
/// returned as a job for the worker, which runs it in the order asked. `None` for a command that persists nothing. A
/// session that can't be saved is said in `app`'s inbox. `SaveLastFile` is not here: its file's stamp is read on the point
/// lane (`remember_shown`).
pub(crate) fn persist<'a>(command: &Command, app: &'a pg_app::App) -> Option<Box<dyn FnOnce() + Send + 'a>> {
    match command {
        Command::SaveSession(listing) => {
            let listing = listing.clone();
            Some(Box::new(move || save_and_say(app.inbox(), || save_session(app.views(), &listing))))
        }
        // Dev mode the user turned on or off (a start's value is not saved).
        Command::SaveDevMode(on) => {
            let on = *on;
            Some(prefs_write(app, move |p| p.dev_mode = on))
        }
        // The borders the user toggled (a start's `--borders` is not saved).
        Command::SaveShowBorders(on) => {
            let on = *on;
            Some(prefs_write(app, move |p| p.show_borders = on))
        }
        // The row height, settled after a pause.
        Command::Size(size::Change::SaveRowHeight(row)) => {
            let row = *row;
            Some(prefs_write(app, move |p| p.row_height = row))
        }
        _ => None,
    }
}

/// A preference's change, made now, and its write as the job: a save that fails is the preferences' to report
/// (`PrefSave::write` posts it), and the value holds for this run either way.
fn prefs_write<'a>(app: &'a pg_app::App, change: impl FnOnce(&mut pg_app::Prefs)) -> Box<dyn FnOnce() + Send + 'a> {
    let save = app.prefs().change(change);
    Box::new(move || save.write())
}

/// Remembers `stamp` as the file the next start restores (`None`: none). The change holds for this run at once, and the write
/// is carried out on the worker, in the order asked.
fn remember(stamp: Option<FileStamp>) {
    let save = app::get().prefs().change(move |p| p.last_file = stamp);
    worker::run(move || save.write());
}

/// Remembers the file the window shows (`SaveLastFile`). Its stamp names it in a later run, and is read on the point lane:
/// a file the catalog no longer has is no file, so nothing is remembered for it. A read that fails is said, and what was
/// remembered is kept, since a failed read is not the file's absence.
fn remember_shown(shown: Option<FileId>) {
    let Some(file) = shown else { return remember(None) };
    app::get().point().stamp_of(file, |read| match read {
        Ok(stamp) => remember(stamp),
        Err(e) => app::post(Notice::SessionNotSaved { error: pg_model::notice::error_text(&e) }),
    });
}

/// The grid's action for a key press, or `None` when the grid leaves the key. While the viewer is open, its keys are
/// its own: the grid leaves them all.
fn grid_key_of(key: i32, modifiers: i32) -> Option<GridKey> {
    if controller::with(|c| c.panels().viewer_open()) {
        return None;
    }
    keymap::grid_key(key, modifiers, controller::with(|c| c.has_current()))
}

/// The first item of `file`, if the list shown has it by now. Read on the model's lane.
fn item_of_file(model: &mut Pin<&mut GalleryModel>, file: FileId) -> Option<i32> {
    let item = model.as_mut().look_for_file(file);
    model.is_item(item).then_some(item)
}

/// Selects `item`, and the window shows it. Carried out on the model's lane.
fn select_item(model: &mut Pin<&mut GalleryModel>, shell: &cxx_qt::CxxQtThread<qobject::Shell>, item: i32) {
    model.as_mut().set_current_item(item);
    pg_desktop_core::pump::deliver(shell, move |s| s.select_requested(item));
}

/// A session save's outcome in `inbox`: a failure is said, and a success clears what a failure kept (`say_outcome_in`).
fn save_and_say(inbox: &pg_app::Inbox, save: impl FnOnce() -> pg_app::Result<()>) {
    app::say_outcome_in(inbox, Op::Session, &save(), |e| Notice::SessionNotSaved {
        error: pg_model::notice::error_text(e),
    });
}

/// The outcome of the read `op` of the saved views: a failure is posted, and a success clears what its failure kept.
fn views_outcome<T, E: core::error::Error + 'static>(op: ViewOp, result: Result<T, E>) -> Option<T> {
    app::observe(Op::Views(op), result, |e| views_failed(op, e))
}

/// The notice that `op` on the saved views failed.
fn views_failed<E: core::error::Error + 'static>(op: ViewOp, e: &E) -> Notice {
    Notice::ViewsFailed { op, error: pg_model::notice::error_text(e) }
}

/// The names of the saved views, sorted, as the app holds them; None when they can't be listed (the failure is posted).
fn view_name_texts() -> Option<Vec<String>> {
    let views = views_outcome(ViewOp::List, app::get().views().all())?;
    Some(views.into_iter().map(|v| v.name).collect())
}

/// The names of the saved views (`saved_views`), sorted; None when they can't be listed (the failure is posted).
fn view_names_read() -> Option<QStringList> {
    Some(view_name_texts()?.iter().map(QString::from).collect())
}

/// The names of the saved views (`saved_views`), none when they can't be listed.
fn view_names() -> QStringList {
    view_names_read().unwrap_or_default()
}

impl qobject::Shell {
    /// The folder tree's read was applied (`FolderModel.loaded`, which the QML passes on first): `failed` is whether its read
    /// failed with no tree shown. The listed folder is kept as the tree spells it, when the tree shows it under another
    /// spelling (the controller remembers that). The start is told the tree is in, or that its read failed (`TreeFailed`).
    pub(crate) fn tree_loaded(mut self: Pin<&mut Self>, failed: bool) {
        let listing = controller::listing();
        if let Some(spelled) = folders::spelling_of(&listing.folder, listing.recursive) {
            self.as_mut().dispatch(Event::FolderSpelled(spelled));
        }
        tracing::debug!(failed, "the window has the folder tree");
        let event = if failed { Event::TreeFailed } else { Event::TreeLoaded };
        self.dispatch(event);
    }

    /// The list shown is the grid model's last applied (`gallery::APPLIED`, on this thread): its generation tells the
    /// controller which `OpenList` it is, so a reveal waits for its own.
    pub(crate) fn list_shown(self: Pin<&mut Self>, count: i32) {
        let count = usize::try_from(count).unwrap_or(0);
        self.dispatch(Event::ListShown { count, generation: gallery::applied() });
    }

    /// A part of the list is shown, `count` items so far, and more come (`list_shown` is the end).
    pub(crate) fn list_grew(self: Pin<&mut Self>, count: i32) {
        let Some(generation) = gallery::applied() else { return };
        self.dispatch(Event::ListGrew { count: usize::try_from(count).unwrap_or(0), generation });
    }

    /// The user scrolled the grid. The controller hears of it only while something waits that would move the view: the scroll
    /// reports each step.
    pub(crate) fn view_moved(self: Pin<&mut Self>) {
        if controller::with(|c| c.waits_to_move()) {
            self.dispatch(Event::ViewMoved);
        }
    }

    pub(crate) fn list_positioned(self: Pin<&mut Self>) {
        self.dispatch(Event::ListPositioned);
    }

    pub(crate) fn current_changed(self: Pin<&mut Self>, index: i32) {
        self.dispatch(Event::CurrentChanged(usize::try_from(index).ok()));
    }

    /// A grid key press, and whether the grid takes the key ([`grid_key_of`]). `auto_repeat` is the key's repeat (a key
    /// held down).
    pub(crate) fn key_pressed(self: Pin<&mut Self>, key: i32, modifiers: i32, auto_repeat: bool) -> bool {
        let Some(grid) = grid_key_of(key, modifiers) else { return false };
        self.press(grid, auto_repeat);
        true
    }

    /// Does what the grid's key `grid` asks for. An action that does not repeat (`GridKey::repeats`) does nothing with
    /// a key's repeat (`auto_repeat`).
    fn press(self: Pin<&mut Self>, grid: GridKey, auto_repeat: bool) {
        if auto_repeat && !grid.repeats() {
            return;
        }
        // Border detection off: B and N do nothing, and the window says why (the borders' popup).
        if pg_client::features::grid_refusal(grid, app::get().prefs().get().features()) {
            self.borders_refused();
            return;
        }
        self.dispatch(Event::Key(grid));
    }

    /// Whether border detection is on (the preferences'): the window's borders controls act only then.
    pub(crate) fn borders_on(&self) -> bool {
        app::get().prefs().get().detect_borders
    }

    /// The item the viewer's step by `d` from `from` lands on. The controller notes one that stays on the last photo of a list
    /// that still loads, and goes on when the next photo comes.
    pub(crate) fn viewer_step(self: Pin<&mut Self>, from: i32, d: i32) -> i32 {
        let from = usize::try_from(from).unwrap_or(0);
        let to = controller::with(|c| c.viewer_step(from, d));
        self.dispatch(Event::ViewerStep { from, by: d });
        qt_int(to)
    }

    /// The grid's width. A width of zero or less is a list with no width yet (the grid's margins can make one): no width,
    /// and not logged. A value that is not a number is refused.
    pub(crate) fn grid_resized(self: Pin<&mut Self>, width: f64) {
        if !width.is_finite() {
            refused("grid width", width);
            return;
        }
        self.dispatch(Event::GridResized(GridWidth::new(width)));
    }

    pub(crate) fn query_edited(self: Pin<&mut Self>) {
        self.dispatch(Event::QueryEdited);
    }

    pub(crate) fn size_chosen(self: Pin<&mut Self>, height: f64) {
        match RowHeight::from_finite(height) {
            Some(row) => self.dispatch(Event::Size(size::Event::Chosen(row))),
            None => refused("row height", height),
        }
    }

    pub(crate) fn size_stepped(self: Pin<&mut Self>, factor: f64) {
        match Factor::new(factor) {
            Some(factor) => self.dispatch(Event::Size(size::Event::Factor(factor))),
            None => refused("size factor", factor),
        }
    }

    pub(crate) fn set_scale(self: Pin<&mut Self>, scale: f64) {
        match Scale::new(scale) {
            Some(scale) => self.dispatch(Event::Size(size::Event::Scale(scale))),
            None => refused("scale", scale),
        }
    }

    pub(crate) fn toggle_filters(self: Pin<&mut Self>) {
        self.dispatch(Event::Panel(panels::Event::ToggleFilters));
    }

    pub(crate) fn toggle_borders(self: Pin<&mut Self>) {
        self.dispatch(Event::Panel(panels::Event::ToggleBorders));
    }

    pub(crate) fn set_viewer_open(self: Pin<&mut Self>, on: bool) {
        self.dispatch(Event::Panel(panels::Event::SetViewerOpen(on)));
    }

    pub(crate) fn global_action(self: Pin<&mut Self>, code: i32) {
        if let Some(global) = keymap::global_of(code) {
            self.dispatch(Event::Global(global));
        }
    }

    /// A shortcut that opens a panel with an expansion (`pass`, -1 for none): the pass goes with the open the shortcut
    /// asks for, and `panelOpenRequested` carries it only when the controller accepts that open. A refused open carries
    /// nothing on, so the pass is never left set for a later open.
    pub(crate) fn global_action_expanding(self: Pin<&mut Self>, code: i32, pass: i32) {
        if let Some(global) = keymap::global_of(code) {
            self.dispatch_expanding(Event::Global(global), (pass >= 0).then_some(pass));
        }
    }

    /// The window was made again (live reload): the controller is told that the panels the old window had open are gone,
    /// so they are not counted as open (`panels::Event::WindowReloaded`).
    /// The start is not made again for the new window (the controller's start is over, and `Started` is sent once), so the
    /// window's own library is started by QML on `libraryStartDue`: a `Library` is started per object, and only QML holds
    /// the new one.
    pub(crate) fn window_reloaded(mut self: Pin<&mut Self>) {
        self.as_mut().dispatch(Event::Panel(panels::Event::WindowReloaded));
        self.later(|shell| shell.library_start_due());
    }

    pub(crate) fn panel_opened(self: Pin<&mut Self>, kind: i32) {
        if let Some(kind) = keymap::panel_kind_of(kind) {
            self.dispatch(Event::Panel(panels::Event::PanelOpened(kind)));
        }
    }

    pub(crate) fn panel_closed(self: Pin<&mut Self>, kind: i32) {
        if let Some(kind) = keymap::panel_kind_of(kind) {
            self.dispatch(Event::Panel(panels::Event::PanelClosed(kind)));
        }
    }

    /// A modal panel opened or closed (the window reports each one): the shell mirrors which are open, for the shortcuts'
    /// rule.
    /// The window's layers changed (LayerStack, which the page reports): the keys held now are spent (the window's key filter,
    /// cpp/held_keys.cpp). Each layer's open and close comes here once, from the register.
    pub(crate) fn layers_changed(self: Pin<&mut Self>) {
        pg_desktop_shared::bridges::held_keys::ffi::held_keys_layer_changed();
    }

    pub(crate) fn set_panel_shown(mut self: Pin<&mut Self>, kind: i32, shown: bool) {
        if shown {
            self.as_mut().panel_opened(kind);
        } else {
            self.as_mut().panel_closed(kind);
        }
    }

    /// Whether the window has work still to show: the core's pauses, the inbox's writes (its marks and the listing
    /// after them), and the expanded ledger's list being read.
    pub(crate) fn pending(&self) -> bool {
        controller::with(|c| c.pending()) || !app::get().inbox().idle() || pg_desktop_library::failed_files::loading()
    }

    /// Shutdown: the queued commands run first, then the saves that wait run now; a pause that would only show the list
    /// does not. The selection the user last made is queued to the grid's lane (`Command::Select`), so the queue is
    /// drained before `Event::Flush` saves the shown file (`SaveLastFile` reads `gallery::shown_file`, which that
    /// queued command sets).
    pub(crate) fn flush(self: Pin<&mut Self>) {
        qobject::drain_posted_events();
        self.dispatch(Event::Flush);
    }

    /// `rating` is 0 to 5 stars (0 takes the rating away); out of that range, nothing is rated.
    pub(crate) fn rate(self: Pin<&mut Self>, item: i32, rating: i32) {
        let Some(stars) = u8::try_from(rating).ok().filter(|&n| n <= Rating::MAX) else { return };
        if let Some(item) = pg_desktop_core::rows::row_of(item) {
            self.dispatch(Event::Rate { item, rating: Rating::new(stars) });
        }
    }

    /// `turns` is the QML's signed count (1 clockwise, -1 counterclockwise): it is converted here, once, so the
    /// controller and the gallery carry [`Turns`].
    pub(crate) fn turn(self: Pin<&mut Self>, item: i32, turns: i32) {
        if let Ok(item) = usize::try_from(item) {
            self.dispatch(Event::Turn { item, turns: Turns::of(i64::from(turns)) });
        }
    }

    pub(crate) fn toggle_border_mark(self: Pin<&mut Self>, item: i32) {
        if let Ok(item) = usize::try_from(item) {
            self.dispatch(Event::ToggleBorderMark(item));
        }
    }

    /// The viewer's verdict set without moving on (a clear, `verdict` 0, and the lit button's). An item that is not in the
    /// list, or a verdict number that is not one, is nothing to set.
    pub(crate) fn set_verdict(self: Pin<&mut Self>, item: i32, verdict: i32) {
        if let (Some(item), Ok(verdict)) = (pg_desktop_core::rows::row_of(item), verdict_arg(verdict)) {
            self.dispatch(Event::SetVerdict { item, verdict });
        }
    }

    /// A verdict set in the viewer (a pick, a reject or a maybe), which moves on to the next picture; `verdict` is read
    /// as in `set_verdict`.
    pub(crate) fn set_verdict_in_viewer(self: Pin<&mut Self>, item: i32, verdict: i32) {
        if let (Some(item), Ok(verdict)) = (pg_desktop_core::rows::row_of(item), verdict_arg(verdict)) {
            self.dispatch(Event::SetVerdictInViewer { item, verdict });
        }
    }

    /// The viewer's fix mark toggled from the rating bar, which moves on to the next picture.
    pub(crate) fn toggle_fix_in_viewer(self: Pin<&mut Self>, item: i32) {
        if let Some(item) = pg_desktop_core::rows::row_of(item) {
            self.dispatch(Event::ToggleFixInViewer(item));
        }
    }

    /// Select the item at `index` (the window's test hooks, and the viewer closing on an item).
    pub(crate) fn select(self: Pin<&mut Self>, index: i32) {
        if let Ok(item) = usize::try_from(index) {
            self.dispatch(Event::Select(item));
        }
    }

    /// The viewer's "find similar": the catalog file's id, from the bridge's number.
    pub(crate) fn find_similar(self: Pin<&mut Self>, file_id: f64) {
        if let Some(file) = file_id_of(file_id) {
            self.dispatch(Event::FindSimilar(file));
        }
    }

    /// The command line's `--find-similar`.
    pub(crate) fn find_similar_from_command_line(self: Pin<&mut Self>) {
        self.dispatch(Event::FindSimilarCommandLine);
    }

    /// The test hooks that come once the first list is shown, in order (`test_hooks`).
    pub(crate) fn run_test_hooks(mut self: Pin<&mut Self>) {
        let steps = test_hooks::before_list(hooks(), path("find-similar").is_some());
        for step in steps {
            self.as_mut().run_test_hook(step);
        }
    }

    /// The test hooks that wait for the library job, run once it has started (`test_hooks`).
    pub(crate) fn run_library_hooks(mut self: Pin<&mut Self>) {
        let steps = test_hooks::after_library_start(path("add-folder").is_some(), path("save-crops").is_some());
        for step in steps {
            self.as_mut().run_test_hook(step);
        }
    }

    /// One hook: the shell's own (the selection, the grid's keys, the similar search) run here; the window performs the
    /// rest, as `testStep` (TestHooks.qml).
    fn run_test_hook(mut self: Pin<&mut Self>, step: Hook) {
        match step {
            Hook::Select(item) => self.as_mut().select(item),
            Hook::GridKey(key) => {
                if let Some(grid) = grid_key_of(key, 0) {
                    self.as_mut().press(grid, false);
                }
            }
            Hook::FindSimilar => self.as_mut().find_similar_from_command_line(),
            Hook::Window { kind, index, value, text } => {
                self.as_mut().test_step(kind.code(), index, value, QString::from(text.as_str()));
            }
        }
    }

    pub(crate) fn set_border_mark(self: Pin<&mut Self>, item: i32, marked: bool) {
        if let Ok(item) = usize::try_from(item) {
            self.dispatch(Event::SetBorderMark { item, marked });
        }
    }

    pub(crate) fn files_changed(self: Pin<&mut Self>) {
        self.dispatch(Event::FilesChanged);
    }

    pub(crate) fn reload_list(self: Pin<&mut Self>) {
        gallery::refresh_begun("reload");
        self.dispatch(Event::Reload);
    }

    /// The library was scanned: the folder tree is read again first (`foldersReloadRequested`), then the open folder's
    /// files. The order is the window's, as it was. The refresh is begun before the tree is asked for, so its span covers
    /// both reads.
    pub(crate) fn reload_all(mut self: Pin<&mut Self>) {
        gallery::refresh_begun("scanned");
        self.as_mut().folders_reload_requested();
        self.dispatch(Event::Reload);
    }

    /// The timer fired (the invokable above, queued from `deadline.cpp`): the pauses that are due run.
    pub(crate) fn timeout(self: Pin<&mut Self>) {
        self.dispatch(Event::Timeout);
    }

    pub(crate) fn open_folder_row(self: Pin<&mut Self>, row: i32) {
        self.dispatch(Event::Listing(Box::new(row_event(folders::row_kind(row)))));
    }

    pub(crate) fn set_recursive(self: Pin<&mut Self>, on: bool) {
        self.dispatch(Event::Listing(Box::new(ListingEvent::Recursive(on))));
    }

    pub(crate) fn toggle_descending(self: Pin<&mut Self>) {
        self.dispatch(Event::Listing(Box::new(ListingEvent::DescendingToggled)));
    }

    pub(crate) fn show_rejected(self: Pin<&mut Self>) {
        self.dispatch(Event::Listing(Box::new(ListingEvent::ShowRejected)));
    }

    pub(crate) fn sort_by(self: Pin<&mut Self>, index: i32) {
        if let Some(index) = pg_desktop_core::rows::row_of(index) {
            self.dispatch(Event::Listing(Box::new(ListingEvent::SortChoice(index))));
        }
    }

    pub(crate) fn sort_index(&self) -> i32 {
        pg_desktop_core::rows::to_row(Some(choice_index(controller::listing().sort.key)))
    }

    pub(crate) fn save_view(self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string().trim().to_string();
        if name.is_empty() {
            return;
        }
        let view = SavedView { name, listing: controller::listing() };
        self.change_views(ViewOp::Save, move |views| views.save(&view));
    }

    pub(crate) fn delete_view(self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        self.change_views(ViewOp::Delete, move |views| views.delete(&name));
    }

    /// A change to the saved views is carried out on the worker, in the order asked: the catalog's write, and the views the
    /// app holds with it. The menu's names are then given back to the Qt thread, and applied there unless a later change
    /// was asked for since. A failure is posted, and the names the menu had are kept (the views are as they were).
    fn change_views(
        self: Pin<&mut Self>,
        op: ViewOp,
        change: impl FnOnce(&pg_app::Views) -> pg_app::Result<()> + Send + 'static,
    ) {
        let shell = self.qt_thread();
        let ticket = SAVED_VIEWS.with(|views| views.borrow_mut().issue());
        worker::run(move || {
            app::say_outcome(Op::Views(op), &change(app::get().views()), |e| views_failed(op, e));
            if let Some(names) = view_name_texts() {
                pg_desktop_core::pump::deliver(&shell, move |shell| shell.apply_saved_views(ticket, names));
            }
        });
    }

    /// The names a change to the saved views left, applied to the Views menu, if no later change was asked for.
    fn apply_saved_views(mut self: Pin<&mut Self>, ticket: Ticket, names: Vec<String>) {
        if !SAVED_VIEWS.with(|views| views.borrow().is_latest(ticket)) {
            return;
        }
        self.as_mut().set_saved_views(names.iter().map(QString::from).collect());
    }

    /// Show the file `file_id` in its folder, nothing filtered (an inbox entry's Reveal). Its folder is read off the
    /// window's thread (`pg_app::Session::reveal_folder`); when it is delivered, the controller lists the folder and
    /// selects the file once its list is shown (`Command::Reveal`), and `revealShown` is emitted. A file the library
    /// no longer has is a toast instead; a newer Reveal supersedes this one, whose delivery is dropped.
    pub(crate) fn reveal(mut self: Pin<&mut Self>, file_id: f64) {
        // The bridge's number becomes a file's id here, once: everything after it is typed. Not a file id: nothing to show.
        let Some(file) = file_id_of(file_id) else { return };
        // A new Reveal replaces the last one's message: the panel shows what the Reveal it asked for said.
        self.as_mut().clear_reveal_error();
        REVEALS_OPEN.with(|open| open.set(open.get() + 1));
        self.as_mut().set_revealing(true);
        let shell = self.qt_thread();
        let ticket = LISTING.with(|listing| listing.borrow_mut().issue());
        app::session().reveal_folder(file, move |folder| {
            pg_desktop_core::pump::deliver(&shell, move |shell| shell.revealed(file, folder, ticket));
        });
    }

    /// A Reveal's folder, delivered on the Qt thread: listed, or a message inline in the panel when the file is no longer in
    /// the library or its folder can't be read. A Reveal the user has replaced with a listing since it was asked for
    /// (`ticket`, see `LISTING`) is dropped, but it is no longer waited for either way.
    fn revealed(mut self: Pin<&mut Self>, file: FileId, folder: pg_app::Result<Option<Location>>, ticket: Ticket) {
        REVEALS_OPEN.with(|open| open.set(open.get().saturating_sub(1)));
        let open = REVEALS_OPEN.with(Cell::get) > 0;
        self.as_mut().set_revealing(open);
        if !LISTING.with(|listing| listing.borrow().is_latest(ticket)) {
            return;
        }
        match folder {
            Ok(Some(folder)) => {
                // The tree shows a folder by its place, merged across the volumes that have it.
                let folder = pg_platform::native::PATH_RULES.merge(folder.place());
                self.as_mut().dispatch(Event::Reveal { file, folder });
                self.later(|shell| shell.reveal_shown());
            }
            Ok(None) => self.as_mut().reveal_failed(&Notice::FileNoLongerInLibrary),
            // The folder couldn't be read: the panel says so inline, as a failed listing does (the window doesn't move).
            Err(e) => {
                tracing::warn!("a file to reveal couldn't be read: {e:#}");
                self.as_mut().reveal_failed(&Notice::ListingFailed { error: pg_model::notice::error_text(&e) });
            }
        }
    }

    /// A Reveal that could not show its file: its message is `revealError`, shown inline in the panel that asked. A toast
    /// would sit under the open inbox's scrim, so it is not used for these. The notice is kept, so a drive that changes
    /// while the message shows is named as it is then (`reveal_reworded`).
    fn reveal_failed(mut self: Pin<&mut Self>, notice: &Notice) {
        REVEAL_NOTICE.with(|kept| *kept.borrow_mut() = Some(notice.clone()));
        self.as_mut().follow_drives();
        self.as_mut().reveal_reworded();
    }

    /// Takes the Reveal message away (a new Reveal or a folder's reveal starts).
    fn clear_reveal_error(self: Pin<&mut Self>) {
        REVEAL_NOTICE.with(|kept| *kept.borrow_mut() = None);
        self.set_reveal_error(QString::default());
    }

    /// Says the kept Reveal notice again, its drives as the table shows them now (`revealError`). Nothing is said while no
    /// Reveal error is kept.
    fn reveal_reworded(self: Pin<&mut Self>) {
        let words =
            REVEAL_NOTICE.with(|kept| kept.borrow().as_ref().map(|notice| reveal_words(notice, &app::places())));
        if let Some(words) = words {
            self.set_reveal_error(QString::from(&words));
        }
    }

    /// Registers the window's Reveal message with the drive events, once: a change of the drives queues `reveal_reworded`
    /// on the Qt thread, and the gate is cleared before the words are read (`mount_events`).
    fn follow_drives(self: Pin<&mut Self>) {
        if REVEAL_DRIVES.with(|drives| drives.borrow().is_some()) {
            return;
        }
        let shell = self.qt_thread();
        let gate = Gate::new();
        let run = gate.clone();
        let registration = app::mount_events().register(gate, move || {
            let run = run.clone();
            pg_desktop_core::pump::deliver(&shell, move |shell| {
                run.taken();
                shell.reveal_reworded();
            });
        });
        REVEAL_DRIVES.with(|drives| *drives.borrow_mut() = Some(registration));
    }

    /// Show the folder above the scans' failed folder at `row` of the expanded entry's list (`failed_files`), nothing
    /// filtered: the folder itself couldn't be read, so its parent is where it shows. Then `revealShown`.
    pub(crate) fn reveal_folder(mut self: Pin<&mut Self>, row: i32) {
        let Some(folder) = pg_desktop_core::rows::row_of(row).and_then(pg_desktop_library::failed_files::shown_folder)
        else {
            return;
        };
        self.as_mut().clear_reveal_error();
        // The library's folders are read on the point lane, to tell a library folder that was refused (a drive that can't
        // be walked) from one inside a folder. A newer listing or Reveal supersedes this one (`LISTING`).
        let ticket = LISTING.with(|listing| listing.borrow_mut().issue());
        let shell = self.qt_thread();
        app::get().point().roots(move |read| {
            pg_desktop_core::pump::deliver(&shell, move |shell| shell.reveal_above(ticket, folder, read));
        });
    }

    /// The library's folders have been read for a failed folder (`reveal_folder`). A library folder that was refused is the
    /// failed folder itself: its parent is not in the library, so there is nothing to show there, and the window says why.
    /// A read that failed reveals nothing either (the window says it could not read the library), since the folder's
    /// place in the library is then unknown; the parent is shown only for a folder inside one.
    fn reveal_above(
        mut self: Pin<&mut Self>,
        ticket: Ticket,
        folder: Location,
        read: pg_app::Result<Vec<pg_model::root::Root>>,
    ) {
        if !LISTING.with(|listing| listing.borrow().is_latest(ticket)) {
            return;
        }
        let roots = match read {
            Ok(roots) => roots,
            Err(e) => {
                tracing::warn!("the library's folders couldn't be read for a Reveal: {e:#}");
                self.as_mut().reveal_failed(&Notice::ListingFailed { error: pg_model::notice::error_text(&e) });
                return;
            }
        };
        let rules = pg_platform::native::PATH_RULES;
        if roots.iter().any(|root| rules.same_location(&root.location, &folder)) {
            self.as_mut().reveal_failed(&Notice::RevealRefusedRoot { folder });
            return;
        }
        let shown = folder.split_last().map_or(folder, |(parent, _)| parent);
        self.as_mut().dispatch(Event::Listing(Box::new(ListingEvent::Reveal(rules.merge(shown.place())))));
        self.later(|shell| shell.reveal_shown());
    }

    /// List the files the import failed on, in every folder (an inbox entry's "Show the failed files").
    pub(crate) fn show_failed_imports(self: Pin<&mut Self>) {
        self.dispatch(Event::Listing(Box::new(ListingEvent::FailedImports)));
    }

    /// Border detection was turned off: the listing is rid of what it gives (its border facets, the sort by border depth).
    pub(crate) fn borders_turned_off(self: Pin<&mut Self>) {
        self.dispatch(Event::Listing(Box::new(ListingEvent::BordersTurnedOff)));
    }

    pub(crate) fn apply_view(mut self: Pin<&mut Self>, name: &QString) -> bool {
        // A read that fails is posted (the views' outcome), as a save or a delete that fails is; a view that isn't there is
        // not a failure, and nothing changes.
        let Some(v) = views_outcome(ViewOp::Read, app::get().views().view(&name.to_string())).flatten() else {
            return false;
        };
        // A view that uses borders is not applied as a whole while border detection is off: nothing of it is shown.
        if !self.borders_on() && pg_client::features::uses_borders(&v.listing) {
            self.as_mut().options_refused();
            return false;
        }
        self.dispatch(Event::Listing(Box::new(ListingEvent::ViewApplied(v))));
        true
    }

    /// Report `event` to the controller, then carry out what it gives: the mirrored properties follow the listing, the
    /// one timer is set to the next pause, and each command runs in order.
    fn dispatch(self: Pin<&mut Self>, event: Event) {
        self.dispatch_expanding(event, None);
    }

    /// `dispatch`, for an event that carries an inbox expansion (`pass`): the pass goes with the commands, and only an
    /// `OpenPanel` for the inbox takes it.
    fn dispatch_expanding(mut self: Pin<&mut Self>, event: Event, pass: Option<i32>) {
        if matches!(event, Event::Listing(_)) {
            LISTING.with(|listing| listing.borrow_mut().supersede());
        }
        let commands = controller::update(event);
        self.as_mut().mirror();
        self.as_mut().rearm();
        for command in commands {
            self.as_mut().execute(command, pass);
        }
    }

    /// Copy the listing into the properties, notifying those that changed.
    fn mirror(mut self: Pin<&mut Self>) {
        let listing = controller::listing();
        let folder = QString::from(&pg_platform::native::PATH_RULES.display_merged(&listing.folder));
        if self.folder != folder {
            self.as_mut().rust_mut().folder = folder;
            self.as_mut().folder_changed();
        }
        if self.recursive != listing.recursive {
            self.as_mut().rust_mut().recursive = listing.recursive;
            self.as_mut().recursive_changed();
        }
        // The label follows the tree too (a tree read after a scan can add the drive roots' files): `dispatch` mirrors
        // on every event, the tree's arrival included.
        let folder_kind = folders::listing_kind(&listing.folder, listing.recursive);
        if self.folder_kind != folder_kind {
            self.as_mut().rust_mut().folder_kind = folder_kind;
            self.as_mut().folder_kind_changed();
        }
        if self.descending != listing.sort.descending {
            self.as_mut().rust_mut().descending = listing.sort.descending;
            self.as_mut().descending_changed();
        }
    }

    /// Carry out one of the controller's commands.
    fn execute(mut self: Pin<&mut Self>, command: Command, pass: Option<i32>) {
        // What the command persists is carried out on the worker, in the order asked. The file the window shows is read here,
        // on the window's thread, so a save at shutdown (`flush`, after its drain of the queued selection) sees the same file.
        let shown = if matches!(command, Command::SaveLastFile) { gallery::shown_file() } else { None };
        if let Some(job) = persist(&command, app::get()) {
            worker::run(job);
        }
        match command {
            // The selection is the model's, set on the model's lane. Select then asks the grid to show the item;
            // RestoreSelection only sets it (the grid is placed on the list when it is shown, `listShown`).
            Command::Select(i) => {
                let item = qt_int(i);
                gallery::post(move |model| {
                    if model.is_item(item) {
                        model.set_current_item(item);
                    }
                });
                self.as_mut().later(move |shell| shell.select_requested(item));
            }
            // The window opens its similar-search panel on the file, and the search starts there.
            // The photo's drive is checked on the model's lane first: a photo that is offline or unreadable is said, and the
            // panel neither opens nor clears its results. A photo not in the list is searched as before (its read says why).
            Command::FindSimilar(file) => {
                let file_id = pg_model::num::signed(file.get());
                let shell = self.qt_thread();
                gallery::post(move |model| {
                    let state = model.file_volume_state(file);
                    pg_desktop_core::pump::deliver(&shell, move |s| {
                        if let Err(notice) = find_similar_gate(state, || s.similar_requested(file_id)) {
                            app::post(notice);
                        }
                    });
                });
            }
            Command::FindSimilarCommandLine => {
                self.as_mut().later(|shell| shell.similar_command_line_requested());
            }
            // The file a reveal asked for, in the list now whole: selected and shown, or gone since.
            Command::Reveal(file) => {
                let shell = self.qt_thread();
                gallery::post(move |mut model| {
                    // A list that could not be read, or not to its end, is the failure the user was told (`ListingFailed`), not
                    // a file gone from the library. A file gone is the Reveal's message, inline in the panel that asked.
                    let whole = !model.listing_failed && !model.list_incomplete;
                    match item_of_file(&mut model, file) {
                        Some(item) => select_item(&mut model, &shell, item),
                        None if whole => {
                            pg_desktop_core::pump::deliver(&shell, |s| s.reveal_failed(&Notice::FileNoLongerInLibrary));
                        }
                        None => {}
                    }
                });
            }
            // The same in a list that still loads: a file that is not in it yet may still come.
            Command::RevealInPart(file) => {
                let shell = self.qt_thread();
                gallery::post(move |mut model| {
                    if let Some(item) = item_of_file(&mut model, file) {
                        select_item(&mut model, &shell, item);
                    }
                });
            }
            // The session's last file, selected if it is in the photos shown, and the window scrolls to it. The selection is set
            // on the model's lane, which runs after the window has placed the list: so the list is put at its top, and the
            // scroll to the selection follows, as a Reveal's does. Not once another photo is selected.
            Command::RestoreSelection(file) => {
                let shell = self.qt_thread();
                gallery::post(move |mut model| {
                    if model.current < 0
                        && let Some(item) = item_of_file(&mut model, file)
                    {
                        select_item(&mut model, &shell, item);
                    }
                });
            }
            Command::Started => {
                // The start left out what it was given for border detection: said first, once the window is up.
                let refused = controller::options_refused();
                self.as_mut().later(move |mut shell| {
                    if refused {
                        shell.as_mut().options_refused();
                    }
                    shell.started();
                });
            }
            // The neighbour is the grid's (its layout is the model's). It is found and set on the model's lane, so a
            // step queued behind this one starts from it; only the scroll goes back to the shell.
            Command::Step { dx, dy } => {
                let shell = self.qt_thread();
                gallery::post(move |mut model| {
                    let item = model.neighbor_of_selection(dx, dy);
                    if model.is_item(item) {
                        model.as_mut().set_current_item(item);
                        pg_desktop_core::pump::deliver(&shell, move |s| s.select_requested(item));
                    }
                });
            }
            Command::ShowViewer(i) => {
                let i = qt_int(i);
                self.as_mut().later(move |shell| shell.viewer_requested(i));
            }
            Command::OpenList { listing, keep, generation } => {
                gallery::post(move |model| model.open_listing(listing, keep, generation));
                self.as_mut().later(|shell| shell.listing_changed());
            }
            Command::Rate { item, rating } => {
                gallery::post(move |model| model.set_rating(item, rating));
            }
            Command::SetVerdict { item, verdict } => {
                gallery::post(move |model| model.set_verdict(item, verdict));
            }
            Command::ToggleFix(item) => {
                let item = qt_int(item);
                gallery::post(move |model| {
                    let marked = !model.item_fix_target(item);
                    model.set_fix(item, marked);
                });
            }
            Command::Turn { item, turns } => {
                let item = qt_int(item);
                gallery::post(move |model| model.rotate(item, turns));
            }
            Command::ToggleBorderMark(item) => {
                let item = qt_int(item);
                gallery::post(move |model| {
                    let marked = !model.border_mark_target(item);
                    model.set_border_marked(item, marked);
                });
            }
            Command::SetBorderMark { item, marked } => {
                let item = qt_int(item);
                gallery::post(move |model| model.set_border_marked(item, marked));
            }
            Command::RefreshTurned => gallery::post(|model| model.refresh_turned()),
            // Saved by `persist`, above (the session on the worker, and the file the window shows now).
            Command::SaveSession(_) => {}
            Command::SaveLastFile => remember_shown(shown),
            Command::Relayout { .. } => self.as_mut().later(|shell| shell.relayout_due()),
            Command::Panel(change) => self.as_mut().panel(change),
            Command::OpenPanel(kind) => {
                let kind = keymap::panel_kind_code(kind);
                // The inbox's expansion goes with the inbox's open only; any other open carries none (-1).
                let expand = match pass {
                    Some(pass) if kind == keymap::panel_kind_code(panels::PanelKind::Inbox) => pass,
                    _ => -1,
                };
                self.as_mut().later(move |shell| shell.panel_open_requested(kind, expand));
            }
            Command::ClosePanel(kind) => {
                let kind = keymap::panel_kind_code(kind);
                self.as_mut().later(move |shell| shell.panel_close_requested(kind));
            }
            Command::CloseViewer => self.as_mut().later(|shell| shell.viewer_close_requested()),
            // Saved by `persist`, above.
            Command::SaveDevMode(_) | Command::SaveShowBorders(_) => {}
            Command::Size(change) => self.as_mut().size(change),
            // A grid key's act on the grid's current item, carried out on the model's lane after the commands queued before
            // it: the item is the model's current then (a step queued before this one has moved the selection), as the
            // keyboard path has always had it.
            Command::OnCurrent(act) => {
                let shell = self.qt_thread();
                gallery::post(move |model| {
                    let item = model.current;
                    if !model.is_item(item) {
                        return;
                    }
                    match act {
                        CurrentAct::Rate(rating) => {
                            if let Ok(at) = usize::try_from(item) {
                                model.set_rating(at, rating);
                            }
                        }
                        CurrentAct::SetVerdict(verdict) => {
                            if let Ok(at) = usize::try_from(item) {
                                model.set_verdict(at, Some(verdict));
                            }
                        }
                        CurrentAct::ToggleFix => {
                            let marked = !model.item_fix_target(item);
                            model.set_fix(item, marked);
                        }
                        CurrentAct::Turn(turns) => model.rotate(item, turns),
                        CurrentAct::ToggleBorderMark => {
                            let marked = !model.border_mark_target(item);
                            model.set_border_marked(item, marked);
                        }
                        CurrentAct::ShowViewer => {
                            pg_desktop_core::pump::deliver(&shell, move |s| s.viewer_requested(item));
                        }
                    }
                });
            }
            // A window shortcut the controller refused (a modal panel is open, or the log view needs dev mode): logged, so
            // the refusal is on record; the window shows no notice for it.
            Command::GlobalRefused(global) => {
                tracing::warn!("{} refused: a modal panel is open, or the log view needs dev mode", global.sequence());
            }
        }
    }

    /// A panel's flag, mirrored (the viewer's flag is the controller's alone: `key_pressed` reads it).
    fn panel(mut self: Pin<&mut Self>, change: panels::Change) {
        match change {
            panels::Change::FiltersOpen(on) => {
                self.as_mut().rust_mut().filters_open = on;
                self.as_mut().filters_open_changed();
            }
            panels::Change::ShowBorders(on) => {
                self.as_mut().rust_mut().show_borders = on;
                self.as_mut().show_borders_changed();
            }
            panels::Change::ViewerOpen(_) => {}
            // The style is the window's setting, read from `Settings` (which saves a choice itself): nothing mirrored here.
            panels::Change::FilterStyle(_) => {}
            panels::Change::DevMode(on) => {
                self.as_mut().rust_mut().dev_mode = on;
                self.as_mut().dev_mode_changed();
            }
        }
    }

    /// A size's change: the row height is mirrored for the grid's layout, the thumbnail height goes to the grid model and the
    /// library (they make the thumbnail URLs and the thumbnails for it), and the saved row height goes to the preferences.
    fn size(mut self: Pin<&mut Self>, change: size::Change) {
        match change {
            size::Change::RowHeight(height) => {
                self.as_mut().rust_mut().row_height = qt_int(height.get());
                self.as_mut().row_height_changed();
            }
            size::Change::ThumbHeight(height) => {
                gallery::post(move |model| model.set_thumb_height(height));
                library::set_thumb_height(height);
            }
            // Saved by `persist`, above.
            size::Change::SaveRowHeight(_) => {}
        }
    }

    /// Emit a signal after this call. Its handler in GalleryPage.qml calls back into the shell (the list, the layout, the
    /// selection), which it cannot do inside the call that emitted the signal; so the emission waits for the event loop.
    /// Its `ui.dispatch` names the call of `later` (`#[track_caller]`), not this one.
    #[track_caller]
    fn later(self: Pin<&mut Self>, emit: impl FnOnce(Pin<&mut Self>) + Send + 'static) {
        pg_desktop_core::pump::deliver(&self.qt_thread(), emit);
    }

    /// Set the shell's timer to the next pause (or cancel it when none is pending). The timer is a child of this object,
    /// so its timeout queues `timeout` here.
    fn rearm(self: Pin<&mut Self>) {
        match controller::with(|c| c.next_deadline()) {
            Some(at) => deadline::arm(self, at.saturating_sub(deadline::now_ms())),
            None => deadline::disarm(self),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use pg_client::controller::listing;
    use pg_client::tree::Tree;
    use pg_model::query::{Query, Sort};
    use pg_model::rules::{Merged, PathRules};
    use pg_model::tree::TreeBuilder;
    use pg_model::view::Listing;

    use super::*;
    use pg_client::controller::{Controller, Start};
    use pg_client::keys::Global;

    /// The preferences file, `bytes`, holds each of `lines`: what a test's setup saved is in the file.
    fn assert_saved(bytes: &[u8], lines: &[&str]) {
        let text = std::str::from_utf8(bytes).unwrap();
        for line in lines {
            assert!(text.contains(line), "{line} is not saved: {text}");
        }
    }

    /// A started window shows its panels as the start has them, and saves nothing: the preferences file is, byte for byte,
    /// what it was. The user's own toggles afterwards are saved, so the check can fail.
    #[test]
    fn a_started_window_leaves_the_prefs_file_byte_identical() {
        let home = pg_testkit::run_folder("scratch_desktop", "seeded-start").unwrap();
        let config = pg_app::Config::in_home(&home);
        let prefs_path = config.layout.prefs().to_path_buf();
        let app = pg_app::App::open(config).unwrap();
        app.prefs()
            .change(|p| {
                p.dev_mode = false;
                p.show_borders = true;
            })
            .write();
        let before = std::fs::read(&prefs_path).unwrap();
        assert_saved(&before, &["\"dev_mode\": false", "\"show_borders\": true"]);
        // The commands as the shell carries them out: `persist` is what writes the preferences (its jobs run inline here).
        let run = |c: &mut Controller, event: Event| -> Vec<Command> {
            let commands = c.update(0, event);
            for command in &commands {
                if let Some(job) = persist(command, &app) {
                    job();
                }
            }
            commands
        };
        let row = RowHeight::new(200).expect("a row height in range");
        let start = Start {
            show_borders: true,
            dev_mode: true,
            filters_open: true,
            ..Start::new(Listing::default(), row, row)
        };
        let mut c = Controller::new(start);
        assert!(c.panels().show_borders() && c.panels().dev_mode() && c.panels().filters_open());
        let scaled = run(&mut c, Event::Size(size::Event::Scale(pg_model::size::Scale::new(1.0).expect("a scale"))));
        assert!(
            !scaled.iter().any(|c| matches!(c, Command::Size(size::Change::SaveRowHeight(_)))),
            "a start saves no row height: {scaled:?}"
        );
        assert_eq!(std::fs::read(&prefs_path).unwrap(), before, "a start saves nothing");
        let toggled = run(&mut c, Event::Panel(panels::Event::ToggleBorders));
        assert!(toggled.contains(&Command::SaveShowBorders(false)), "the border toggle is named to save: {toggled:?}");
        assert!(!app.prefs().get().show_borders, "the user's border toggle is saved");
        assert_ne!(std::fs::read(&prefs_path).unwrap(), before);
        let dev = run(&mut c, Event::Global(Global::DevMode));
        assert!(dev.contains(&Command::SaveDevMode(false)), "the user's dev switch is saved: {dev:?}");
        app.shutdown();
        pg_testkit::remove_app_folder(&home).unwrap();
    }

    /// A start with every start option set saves nothing: the preferences file and the session are as they were when the
    /// start is over. The user's own change after it is saved, so the check can fail.
    #[test]
    fn a_start_with_its_options_saves_nothing() {
        let home = pg_testkit::run_folder("scratch_desktop", "start-options").unwrap();
        let config = pg_app::Config::in_home(&home);
        let prefs_path = config.layout.prefs().to_path_buf();
        let app = pg_app::App::open(config).unwrap();
        app.prefs()
            .change(|p| {
                p.show_borders = false;
                p.dev_mode = false;
            })
            .write();
        let session = Listing { query: Query { name: "session".into(), ..Query::default() }, ..Listing::default() };
        app.views().save_listing(&session).unwrap();
        let prefs_before = std::fs::read(&prefs_path).unwrap();
        assert_saved(&prefs_before, &["\"dev_mode\": false", "\"show_borders\": false"]);
        let session_before = app.views().listing().unwrap();
        let options = pg_desktop_shared::command_line::StartOptions {
            query: Some(Query { name: "option".into(), ..Query::default() }),
            sort: Some(Sort { key: pg_model::query::SortKey::Size, descending: true }),
            apply_view: None,
            size: Some(RowHeight::new(120).expect("a row height in range")),
            filters_open: Some(true),
            show_borders: Some(true),
            dev_mode: Some(true),
            filter_style: None,
        };
        let start = pg_desktop_shared::controller::start_state(
            &app.prefs().get(),
            &options,
            app.views().listing().unwrap(),
            None,
        );
        let mut c = Controller::new(start);
        // The commands as the shell carries them out: each persisting command's job (`persist`), run inline.
        let mut carried = Vec::new();
        // The persisting commands run as the window runs them, their jobs inline here (on the worker there).
        let carry = |command: &Command| {
            if let Some(job) = persist(command, &app) {
                job();
            }
        };
        let start_events = [
            (0, Event::Size(size::Event::Scale(pg_model::size::Scale::new(1.0).expect("a scale")))),
            (1, Event::TreeLoaded),
            (2, Event::ListShown { count: 10, generation: None }),
            (3, Event::ListPositioned),
        ];
        for (now, event) in start_events {
            for command in c.update(now, event) {
                carry(&command);
                carried.push(command);
            }
        }
        assert!(carried.contains(&Command::Started), "{carried:?}");
        assert_eq!(std::fs::read(&prefs_path).unwrap(), prefs_before, "the start saves no preference");
        assert_eq!(app.views().listing().unwrap(), session_before, "the start saves no session");
        for command in c.update(4, Event::Panel(panels::Event::ToggleBorders)) {
            carry(&command);
        }
        assert!(!app.prefs().get().show_borders, "the user's border toggle is saved");
        app.shutdown();
        pg_testkit::remove_app_folder(&home).unwrap();
    }

    /// A row height the user settles on is saved by `persist` (the controller's `SaveRowHeight`, after its pause), and
    /// one that is only shown (a start's `--size`) is not: the controller never names it to save.
    #[test]
    fn a_settled_row_height_is_saved_and_a_start_size_is_not() {
        let home = pg_testkit::run_folder("scratch_desktop", "settled-row").unwrap();
        let config = pg_app::Config::in_home(&home);
        let app = pg_app::App::open(config).unwrap();
        let saved = RowHeight::new(220).expect("a row height in range");
        let size = RowHeight::new(120).expect("a row height in range");
        let mut c = Controller::new(Start::new(Listing::default(), size, saved));
        let started = c.update(0, Event::Size(size::Event::Scale(pg_model::size::Scale::new(1.0).expect("a scale"))));
        assert!(
            !started.iter().any(|c| matches!(c, Command::Size(size::Change::SaveRowHeight(_)))),
            "a start size is not named to save: {started:?}"
        );
        let mut saves = Vec::new();
        for command in c.update(1, Event::Timeout).into_iter().chain(c.update(2, Event::Flush)) {
            if let Some(job) = persist(&command, &app) {
                job();
            }
            saves.push(command);
        }
        assert_eq!(app.prefs().get().row_height, saved, "the start size is not saved: {saves:?}");
        let user = c.update(3, Event::Size(size::Event::Chosen(RowHeight::new(300).expect("a row height in range"))));
        assert!(
            user.contains(&Command::Size(size::Change::RowHeight(RowHeight::new(300).expect("a row height in range"))))
        );
        for command in c.update(400, Event::Timeout) {
            if let Some(job) = persist(&command, &app) {
                job();
            }
        }
        assert_eq!(app.prefs().get().row_height, RowHeight::new(300).expect("a row height in range"));
        app.shutdown();
        pg_testkit::remove_app_folder(&home).unwrap();
    }

    /// A session save that fails is said in the app's own inbox (`save_and_say`, which a session's job runs), as the window
    /// says it: the notice is `SessionNotSaved`, and the inbox lists it.
    #[test]
    fn a_failed_session_save_posts_session_not_saved_into_the_apps_inbox() {
        let home = pg_testkit::run_folder("scratch_desktop", "session-not-saved").unwrap();
        let app = pg_app::App::open(pg_app::Config::in_home(&home)).unwrap();
        save_and_say(app.inbox(), || Err(pg_app::Error::Original("the session can't be written".to_string())));
        pg_testkit::wait_until(
            std::time::Duration::from_secs(10),
            || "the inbox to list the session's failure",
            || {
                app.inbox()
                    .listing()
                    .entries
                    .iter()
                    .any(|e| matches!(e.notice, pg_model::notice::Notice::SessionNotSaved { .. }))
            },
        );
        app.shutdown();
        pg_testkit::remove_app_folder(&home).unwrap();
    }

    /// A folder on `D:` (volume 1) as the catalog holds it.
    fn on_d(text: &str) -> pg_model::location::Location {
        pg_model::location::Location::new(1, PathRules::Windows.parse(text).unwrap().parts)
    }

    /// A tree with files directly in `D:\` and in the folder `D:\p`: rows "All", "Drive roots", `p`.
    fn tree() -> Tree {
        let rules = PathRules::Windows;
        let mut builder = TreeBuilder::with_capacity(rules, 2, 0, 0);
        builder.add(1, &on_d(r"D:\"), 2).unwrap();
        builder.add(2, &on_d(r"D:\p"), 3).unwrap();
        let mut tree = Tree::new(rules);
        tree.replace(builder.build());
        tree
    }

    /// The listing a click on `row` leaves, from a recursive listing of the folder `q`.
    fn clicked(tree: &Tree, row: i32) -> (ListingEvent, Listing) {
        let event = row_event(folders::row_kind_of(tree, row));
        let folder = Merged::from(vec![pg_model::name::Name::from("q")]);
        let mut shown = Listing { folder, recursive: true, sort: Sort::default(), query: Query::default() };
        let commands = listing::update(&mut shown, event.clone());
        assert!(commands.contains(&listing::Command::OpenList), "a click lists what it opens: {commands:?}");
        (event, shown)
    }

    /// A click on "Drive roots" opens the drive roots' own files (`OpenRoots`: the folder `""` without subfolders),
    /// not the empty folder with recursion left on, which would list every file.
    #[test]
    fn the_drive_roots_row_opens_the_roots_without_subfolders() {
        let tree = tree();
        assert_eq!(folders::row_kind_of(&tree, 1), RowKind::DriveRoots);
        let (event, shown) = clicked(&tree, 1);
        assert_eq!(event, ListingEvent::OpenRoots);
        assert_ne!(event, ListingEvent::OpenFolder(Merged::default()));
        assert!(shown.folder.is_empty() && !shown.recursive);
    }

    /// The label kind of the listed folder: the empty folder is "Drive roots" only without subfolders and with
    /// root files (the tree's rule), so a listing of `("", false)` with no root files is "All folders", as the tree's
    /// highlighted row is; a folder is a folder.
    #[test]
    fn the_label_of_the_empty_folder_follows_the_tree_rule() {
        let all = Merged::default();
        let p = Merged::from(vec![pg_model::name::Name::from("p")]);
        let with_roots = tree();
        assert_eq!(folders::listing_kind_of(&with_roots, &all, true), folders::KIND_ALL);
        assert_eq!(folders::listing_kind_of(&with_roots, &all, false), folders::KIND_DRIVE_ROOTS);
        assert_eq!(folders::listing_kind_of(&with_roots, &p, false), folders::KIND_FOLDER);
        assert_eq!(folders::listing_kind_of(&with_roots, &p, true), folders::KIND_FOLDER);

        let rules = PathRules::Windows;
        let mut builder = TreeBuilder::with_capacity(rules, 1, 0, 0);
        builder.add(2, &on_d(r"D:\p"), 3).unwrap();
        let mut without_roots = Tree::new(rules);
        without_roots.replace(builder.build());
        // No file in the drive roots: the empty non-recursive folder reads "Drive roots", and has no row (UI-055).
        assert_eq!(folders::listing_kind_of(&without_roots, &all, false), folders::KIND_DRIVE_ROOTS);
        assert_eq!(without_roots.row_of(&all, false), None);
        // A folder the tree lacks is still a folder: its name is the label.
        let nope = Merged::from(vec![pg_model::name::Name::from("nope")]);
        assert_eq!(folders::listing_kind_of(&without_roots, &nope, false), folders::KIND_FOLDER);
    }

    /// "All" (and a row the tree doesn't have) opens every folder with its subfolders; a folder's row opens that
    /// folder, recursion as it was.
    #[test]
    fn the_all_row_opens_every_folder_and_a_folder_row_its_folder() {
        let tree = tree();
        for row in [0, -1, 99] {
            let (event, shown) = clicked(&tree, row);
            assert_eq!(event, ListingEvent::OpenAll, "row {row}");
            assert!(shown.folder.is_empty() && shown.recursive, "row {row}");
        }
        let p = Merged::from(vec![pg_model::name::Name::from("p")]);
        let (event, shown) = clicked(&tree, 2);
        assert_eq!(event, ListingEvent::OpenFolder(p.clone()));
        assert_eq!((shown.folder, shown.recursive), (p, true));
    }

    /// A Reveal message names its drive as the table shows it when the words are made: the serial while the drive has no
    /// name, the name once the table has one. The same notice gives new words when the table changes (`reveal_reworded`
    /// says them again on each drive change).
    #[test]
    fn a_reveal_message_names_its_drive_as_the_table_shows_it_now() {
        use pg_platform::mounts::{MountTable, Mounts};
        let rules = PathRules::Windows;
        let (mounts, writer) = Mounts::with_writer(MountTable::empty(rules));
        let places = pg_wording::Places::new(mounts);
        let folder = Location::new(81, vec![pg_model::name::Name::from("photos")]);
        let notice = Notice::RevealRefusedRoot { folder };
        let before = reveal_words(&notice, &places);
        assert!(!before.contains("Photos"), "no name yet: {before}");
        let named =
            MountTable::empty(rules).with_overlay(&BTreeSet::new(), &BTreeMap::from([(81, "Photos".to_string())]));
        let replaced = writer.set(named);
        assert!(replaced.differs, "a name added to the table is a change");
        let after = reveal_words(&notice, &places);
        assert!(after.contains("Photos") && after != before, "the drive is named now: {after}");
    }

    /// Find similar on a photo whose drive is offline or unavailable is refused with its notice, and the panel's opening
    /// does not run; a photo on a connected drive, or one not in the list, is searched as before.
    #[test]
    fn find_similar_on_an_offline_or_unavailable_photo_opens_nothing() {
        for state in [VolumeState::Offline, VolumeState::Unavailable] {
            let opened = Cell::new(false);
            let refused = find_similar_gate(Some(state), || opened.set(true));
            assert!(!opened.get(), "{state:?}: the panel is neither opened nor cleared");
            assert!(matches!(refused, Err(Notice::NothingToDo { what: NothingKind::SimilarOffline })), "{state:?}");
        }
        for state in [Some(VolumeState::Online), Some(VolumeState::Unread), None] {
            let opened = Cell::new(false);
            assert!(find_similar_gate(state, || opened.set(true)).is_ok(), "{state:?}");
            assert!(opened.get(), "{state:?}: searched");
        }
    }
}
