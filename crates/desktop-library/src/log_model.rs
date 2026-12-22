//! The window's log view (dev mode, LogPanel.qml): a window of this run's log file, or of `--log-view`'s file, by byte offset.
//! The window holds at most `WINDOW_RECORDS` rows and `WINDOW_BYTES` bytes of the file; its rows are the file's records
//! (the level filter and the snapshot toggle drop some), oldest first, and each row is identified by its line's byte offset.
//!
//! A reader thread ("log view") serves the requests in order: the window replaced (the file's head, its tail, or the line at
//! a fraction of the file), the adjacent window before or after it (paging, which joins the rows without replacing them),
//! and the run files listed (and the older dead ones deleted). Each read is delivered to the Qt thread (`pump::deliver`).
//! While the window is at the file's end, the reader also reads the bytes the file gets every `POLL`, and sends their rows to
//! the change pump ("log changes"), which the window takes as the library's changes are taken (`pump::start`).
//!
//! The window's times are in the zone of the file's session record (`fields.utc_offset_min`), and UTC when it has none.
//! Records a `snapshot` (the watchdog's) are hidden unless the view shows them. The run selector lists the run files beside
//! this process's own run, newest first, and "delete older runs" deletes the dead ones older than it: never a live or unknown
//! run, and never its own.
//!
//! ## Dev mode and the log view
//!
//! Dev mode shows the log view's button in the status bar. **Ctrl+Shift+D** turns it on and off and saves it in the
//! preferences (`dev_mode`); `--dev=1` or `PG_DEV=1` turns it on for one run without saving it, and leaves the preferences
//! file as it was. **Ctrl+Shift+L** opens and closes the log view in dev mode, and **Ctrl+Shift+N** the inbox.
//!
//! The shortcuts are Qt `Shortcut`s (`GlobalShortcuts.qml`), which Qt matches before the focused item's keys, so they work
//! from the grid, the viewer and a text field. What a shortcut does is the controller's (`pg_client::controller`): while a
//! dialog or a menu is open, it is that panel's and the shortcut does nothing; the log view's key closes it when it is open,
//! and opens it otherwise (closing the inbox first, and the inbox's the log). Each modal panel reports its opening and
//! closing (`Shell.panelOpened`, `panelClosed`, by its `PanelKind.qml` code), so the controller knows which are open. The
//! open panels are an ordered set (`Panels.modals`): opening a kind already open moves it to the top, and closing removes it
//! wherever it is, so it holds each kind at most once.
//!
//! The log view (`LogPanel.qml`, over `LogModel`) shows the window. It follows the newest records while it is at the end, and
//! stops following when the user scrolls away. `--log-view=<file>` shows that file instead, and follows nothing (the `log`
//! screenshot).

use crate::bridges::log_model_bridge::qobject;
use crate::bridges::log_model_state::{
    ALL_LEVELS, Follow, How, JS_EXACT, LEVEL_INFO, Place, Request, Row, RunInfo, RunList, Span, View, WINDOW_BYTES,
    WINDOW_RECORDS,
};

use core::pin::Pin;
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pg_desktop_core::pump::{self, Pending};
use pg_desktop_core::rows::{qt_int, to_row};

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QStringList, QVariant};
use pg_log::pipeline::read;
use pg_model::bytes::ByteUnits;
use pg_platform::live::Liveness;
use serde_json::Value;

const ROLE_OFFSET: i32 = 256;
const ROLE_TIME: i32 = 257;
const ROLE_LEVEL: i32 = 258;
const ROLE_TARGET: i32 = 259;
const ROLE_MESSAGE: i32 = 260;
const ROLE_DETAIL: i32 = 261;

/// How often the file is looked at for the bytes appended to it, while the window follows its end.
const POLL: Duration = Duration::from_millis(500);

/// The most bytes read from the file at once while following it; the rest come on the next poll.
const FOLLOW_CHUNK: u64 = u64::MIB;

/// The warning for a reader thread that couldn't be spawned.
fn reader_didnt_start(e: &io::Error) {
    tracing::warn!("the log view's reader didn't start: {e:#}");
}

impl qobject::LogModel {
    /// The value of the record's `role` (the roles `role_names` names): its offset, time, level, target, message or detail.
    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Ok(row) = usize::try_from(index.row()) else {
            return QVariant::default();
        };
        let Some(record) = self.rows.get(row) else {
            return QVariant::default();
        };
        match role {
            ROLE_OFFSET => QVariant::from(&offset_real(record.offset)),
            ROLE_TIME => QVariant::from(&QString::from(&record.time)),
            ROLE_LEVEL => QVariant::from(&i32::from(record.level)),
            ROLE_TARGET => QVariant::from(&QString::from(&record.target)),
            ROLE_MESSAGE => QVariant::from(&QString::from(&record.message)),
            ROLE_DETAIL => QVariant::from(&QString::from(&record.detail)),
            _ => QVariant::default(),
        }
    }

    /// The names of the roles `data` answers, for QML.
    pub fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (ROLE_OFFSET, "offset"),
            (ROLE_TIME, "time"),
            (ROLE_LEVEL, "level"),
            (ROLE_TARGET, "target"),
            (ROLE_MESSAGE, "message"),
            (ROLE_DETAIL, "detail"),
        ] {
            roles.insert(role, QByteArray::from(name));
        }
        roles
    }

    /// How many rows the window holds.
    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        qt_int(self.rows.len())
    }

    /// Starts the reader thread, once. The window is read from the file's tail, and the run files are listed; the records
    /// the file gets from then on are followed while the window is at its end.
    pub fn start(mut self: Pin<&mut Self>) {
        if self.started {
            return;
        }
        self.as_mut().rust_mut().started = true;
        let own = pg_log::pipeline::path();
        let shown = pg_desktop_shared::command_line::log_view().map(Path::to_path_buf);
        let viewed = shown.clone().or_else(|| own.clone());
        let has_file = viewed.is_some();
        let (asks, asked) = mpsc::channel::<Request>();
        let (pump_tx, pump_rx) = mpsc::channel::<Follow>();
        let pumped = pump::start(
            "log changes",
            self.qt_thread(),
            move || pump_rx.recv().ok(),
            |pending: &mut Vec<Follow>, item: Follow| pending.push(item),
            |model, pending| model.follow_pending(pending),
        );
        if let Err(e) = pumped {
            tracing::warn!("the log view's pump didn't start: {e:#}");
        }
        let thread = self.qt_thread();
        let spawned = std::thread::Builder::new().name("log view".into()).spawn(move || reader(thread, asked, pump_tx));
        if let Err(e) = spawned {
            reader_didnt_start(&e);
            // Not started: the next open asks again (`start` returns at once while `started` is set).
            self.as_mut().rust_mut().started = false;
            return;
        }
        self.as_mut().rust_mut().own = own;
        self.as_mut().rust_mut().follow = shown.is_none();
        self.as_mut().rust_mut().viewed = viewed;
        self.as_mut().rust_mut().requests = Some(asks);
        if has_file {
            self.as_mut().read_from(Place::Tail);
        } else {
            // No file yet (the log is not attached): there is nothing to show, and nothing to follow.
            let span = Span {
                generation: self.generation,
                how: How::Replace,
                rows: Vec::new(),
                start: 0,
                end: 0,
                len: 0,
                zone: false,
                at_end: false,
            };
            self.as_mut().show_replaced(span);
        }
        self.request_runs(false);
    }

    /// The window's first records (the window replaced, at the top).
    pub fn show_head(self: Pin<&mut Self>) {
        self.read_from(Place::At(0));
    }

    /// The window's newest records (the window replaced, at the end), which the view then follows.
    pub fn show_tail(self: Pin<&mut Self>) {
        self.read_from(Place::Tail);
    }

    /// The window at a fraction (0 to 1) of the file's length: the scroll bar's thumb, dragged to it.
    pub fn show_fraction(self: Pin<&mut Self>, fraction: f64) {
        let anchor = anchor_at_fraction(fraction, self.file_len);
        self.read_from(Place::At(anchor));
    }

    /// The records before the window's first row, prepended. True when a read was asked for (none while one is out, or at
    /// the file's head).
    pub fn previous_window(self: Pin<&mut Self>) -> bool {
        if self.page_pending || self.win_start == 0 {
            return false;
        }
        let anchor = self.win_start;
        self.page(anchor, true)
    }

    /// The records after the window's last row, appended. True when a read was asked for (none while one is out, or at the
    /// file's end).
    pub fn next_window(self: Pin<&mut Self>) -> bool {
        if self.page_pending || self.win_end >= self.file_len {
            return false;
        }
        let anchor = self.win_end;
        self.page(anchor, false)
    }

    /// Selects the row at a byte offset. An offset with no row in the window clears the selection.
    pub fn select(mut self: Pin<&mut Self>, offset: f64) {
        let found = offset_of(offset).filter(|wanted| self.rows.iter().any(|row| row.offset == *wanted));
        self.as_mut().rust_mut().selected_offset = found.map_or(-1.0, pg_model::num::size);
        self.refresh_selection();
    }

    /// Clears the selection.
    pub fn unselect(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().selected_offset = -1.0;
        self.refresh_selection();
    }

    /// The byte offset of the row at `row` (-1 for a row past the list).
    pub fn offset_at(&self, row: i32) -> f64 {
        usize::try_from(row).ok().and_then(|at| self.rows.get(at)).map_or(-1.0, |record| offset_real(record.offset))
    }

    /// The levels shown: the mask's bits, one per level code. The window is read again with them.
    pub fn set_levels(mut self: Pin<&mut Self>, mask: i32) {
        let levels = u32::try_from(mask).unwrap_or(0) & ALL_LEVELS;
        self.as_mut().rust_mut().levels = levels;
        self.reread();
    }

    /// Whether the `snapshot` records are shown. The window is read again with it.
    pub fn set_show_snapshots(mut self: Pin<&mut Self>, show: bool) {
        self.as_mut().rust_mut().snapshots = show;
        self.reread();
    }

    /// The file name of the run at `index`, newest first (empty for an index past the list).
    pub fn run_name(&self, index: i32) -> QString {
        usize::try_from(index)
            .ok()
            .and_then(|at| self.runs.get(at))
            .map_or_else(QString::default, |run| QString::from(&run.name))
    }

    /// Whether the run at `index` is this process's own run.
    pub fn run_is_current(&self, index: i32) -> bool {
        usize::try_from(index).ok().and_then(|at| self.runs.get(at)).is_some_and(|run| run.current)
    }

    /// Opens the run at `index` in the run selector: its file is shown from its tail.
    pub fn open_run(mut self: Pin<&mut Self>, index: i32) {
        let name = usize::try_from(index).ok().and_then(|at| self.runs.get(at)).map(|run| run.name.clone());
        let dir = self.own.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        let (Some(name), Some(dir)) = (name, dir) else {
            return;
        };
        self.as_mut().rust_mut().viewed = Some(dir.join(name));
        self.as_mut().rust_mut().viewed_run = index;
        self.as_mut().viewed_run_changed();
        self.read_from(Place::Tail);
    }

    /// Deletes the older dead run files, then lists the runs again. Never a live or unknown run, nor this run.
    pub fn delete_older_runs(self: Pin<&mut Self>) {
        self.request_runs(true);
    }

    /// Replaces the session's directives (`pg_log::pipeline::set_filter`, the verbosity): the error's text, or empty when
    /// they took. Session only: the floor and the file's levels are the same.
    pub fn set_verbosity(&self, directives: &QString) -> QString {
        match apply_verbosity(&directives.to_string()) {
            Ok(()) => QString::default(),
            Err(error) => QString::from(&error),
        }
    }

    /// Reads the window from `place`, with the view's settings. A replacement bumps the generation, so a read still on its way
    /// for the old view is dropped when it comes back.
    fn read_from(mut self: Pin<&mut Self>, place: Place) {
        let Some(path) = self.viewed.clone() else {
            return;
        };
        let generation = self.generation.saturating_add(1);
        self.as_mut().rust_mut().generation = generation;
        self.as_mut().rust_mut().page_pending = false;
        let view = self.view();
        self.ask(Request::Replace { generation, path, place, view });
    }

    /// Reads the window again with the view's settings, from where it is: the tail when it is at the file's end.
    fn reread(self: Pin<&mut Self>) {
        let place = if self.win_end >= self.file_len { Place::Tail } else { Place::At(self.win_start) };
        self.read_from(place);
    }

    /// Asks for the adjacent window: before `anchor` when `backward`, else from it. True when it was asked for.
    fn page(mut self: Pin<&mut Self>, anchor: u64, backward: bool) -> bool {
        let Some(path) = self.viewed.clone() else {
            return false;
        };
        self.as_mut().rust_mut().page_pending = true;
        let view = self.view();
        let generation = self.generation;
        self.ask(Request::Page { generation, path, anchor, backward, view });
        true
    }

    /// Asks for the run files (and, with `delete`, the older dead ones deleted first).
    fn request_runs(&self, delete: bool) {
        self.ask(Request::Runs { own: self.own.clone(), delete });
    }

    /// A window read, delivered: it replaces the rows, or joins them before or after the rows held. A read of an older view
    /// is dropped.
    fn show(mut self: Pin<&mut Self>, span: Span) {
        if span.generation != self.generation {
            return;
        }
        let how = span.how;
        match how {
            How::Replace => self.show_replaced(span),
            How::Prepend => {
                self.as_mut().rust_mut().page_pending = false;
                self.prepend(span);
            }
            How::Append => {
                self.as_mut().rust_mut().page_pending = false;
                self.append(span.rows, span.end, span.len, true);
            }
        }
    }

    /// The window replaced by `span`: its rows, and its bounds. The view is at the end when the window is at the tail.
    fn show_replaced(mut self: Pin<&mut Self>, span: Span) {
        self.as_mut().begin_reset_model();
        self.as_mut().rust_mut().rows = VecDeque::from(span.rows);
        self.as_mut().rust_mut().win_start = span.start;
        self.as_mut().rust_mut().win_end = span.end;
        self.as_mut().rust_mut().file_len = span.len;
        self.as_mut().rust_mut().has_zone = span.zone;
        self.as_mut().end_reset_model();
        self.as_mut().has_zone_changed();
        self.as_mut().rust_mut().ready = true;
        self.as_mut().ready_changed();
        self.as_mut().publish_window();
        self.as_mut().refresh_selection();
        self.as_mut().window_replaced(span.at_end);
    }

    /// The window's earlier records join the rows before them. The view moves by the rows added (`rowsShifted`), and the rows
    /// past the bounds go from the end.
    fn prepend(mut self: Pin<&mut Self>, span: Span) {
        let root = QModelIndex::default();
        let added = span.rows.len();
        if added > 0 {
            self.as_mut().begin_insert_rows(&root, 0, qt_int(added - 1));
            let mut rows = VecDeque::from(span.rows);
            rows.append(&mut self.as_mut().rust_mut().rows);
            self.as_mut().rust_mut().rows = rows;
            self.as_mut().end_insert_rows();
        }
        self.as_mut().rust_mut().win_start = span.start;
        self.as_mut().rust_mut().file_len = span.len;
        let total = self.rows.len();
        let (dropped, new_end) = back_to_drop(&self.rows, span.start, self.win_end);
        if dropped > 0 {
            self.as_mut().begin_remove_rows(&root, qt_int(total - dropped), qt_int(total - 1));
            self.as_mut().rust_mut().rows.truncate(total - dropped);
            self.as_mut().end_remove_rows();
        }
        self.as_mut().rust_mut().win_end = new_end;
        self.as_mut().publish_window();
        self.as_mut().refresh_selection();
        self.as_mut().rows_shifted(qt_int(added));
    }

    /// The later records join the rows after them, and the rows past the bounds go from the front. A page moves the view by the
    /// rows that went (`rowsShifted`); a follow's rows leave the view where the user put it.
    fn append(mut self: Pin<&mut Self>, rows: Vec<Row>, end: u64, len: u64, page: bool) {
        let root = QModelIndex::default();
        let added = rows.len();
        let total = self.rows.len();
        if added > 0 {
            self.as_mut().begin_insert_rows(&root, qt_int(total), qt_int(total + added - 1));
            self.as_mut().rust_mut().rows.extend(rows);
            self.as_mut().end_insert_rows();
        }
        self.as_mut().rust_mut().win_end = end;
        self.as_mut().rust_mut().file_len = len;
        let dropped = front_to_drop(&self.rows, end);
        if dropped > 0 {
            self.as_mut().begin_remove_rows(&root, 0, qt_int(dropped - 1));
            // The rows are removed when the `Drain` is dropped: dropping it is the removal.
            drop(self.as_mut().rust_mut().rows.drain(..dropped));
            self.as_mut().end_remove_rows();
        }
        let start = self.rows.front().map_or(end, |record| record.offset);
        self.as_mut().rust_mut().win_start = start;
        self.as_mut().publish_window();
        self.as_mut().refresh_selection();
        if page {
            self.as_mut().rows_shifted(-qt_int(dropped));
        }
    }

    /// The records the reader followed, from the pump (on the Qt thread): each joins the window when it is the one that ends
    /// where the record was read from, and was read for this view.
    // The record's generation is compared with the view's, and its `from` with the window's end: each pair is what it names.
    #[expect(clippy::suspicious_operation_groupings, reason = "the two comparisons pair different fields on purpose")]
    fn follow_pending(mut self: Pin<&mut Self>, pending: Arc<Mutex<Pending<Vec<Follow>>>>) {
        for item in Pending::take(&pending) {
            if item.generation == self.generation && item.from == self.win_end {
                self.as_mut().append(item.rows, item.end, item.len, false);
            }
        }
    }

    /// The window's bounds and the file's length, as the QML reads them, with their changes told.
    fn publish_window(mut self: Pin<&mut Self>) {
        let start = pg_model::num::size(self.win_start);
        let end = pg_model::num::size(self.win_end);
        let len = pg_model::num::size(self.file_len);
        self.as_mut().rust_mut().window_start = start;
        self.as_mut().rust_mut().window_end = end;
        self.as_mut().rust_mut().file_length = len;
        self.as_mut().window_start_changed();
        self.as_mut().window_end_changed();
        self.as_mut().file_length_changed();
    }

    /// The selection as the panel reads it: its text, and its offset cleared when no row has it (its row is gone).
    fn refresh_selection(mut self: Pin<&mut Self>) {
        let text = offset_of(self.selected_offset)
            .and_then(|wanted| self.rows.iter().find(|record| record.offset == wanted))
            .map(text_of);
        let (offset, text) = match text {
            Some(text) => (self.selected_offset, text),
            None => (-1.0, String::new()),
        };
        self.as_mut().rust_mut().selected_offset = offset;
        self.as_mut().rust_mut().selected_text = QString::from(&text);
        self.as_mut().selected_offset_changed();
        self.as_mut().selected_text_changed();
    }

    /// The run selector's list, delivered: the runs, the viewed one's index, and what "delete older runs" would delete.
    fn show_runs(mut self: Pin<&mut Self>, list: RunList) {
        let viewed =
            self.viewed.as_ref().and_then(|path| path.file_name()).map(|name| name.to_string_lossy().into_owned());
        let viewed_index = list.runs.iter().position(|run| Some(run.name.as_str()) == viewed.as_deref());
        let current_index = list.runs.iter().position(|run| run.current);
        let names: QStringList = list.runs.iter().map(|run| QString::from(&run.name)).collect();
        let count = list.runs.len();
        self.as_mut().rust_mut().runs = list.runs;
        self.as_mut().rust_mut().run_names = names;
        self.as_mut().rust_mut().current_run = to_row(current_index);
        self.as_mut().rust_mut().run_count = qt_int(count);
        self.as_mut().rust_mut().viewed_run = to_row(viewed_index);
        self.as_mut().rust_mut().deletable_count = qt_int(list.deletable);
        self.as_mut().run_names_changed();
        self.as_mut().current_run_changed();
        self.as_mut().run_count_changed();
        self.as_mut().viewed_run_changed();
        self.as_mut().deletable_count_changed();
    }
}

/// The reader thread: serves its requests in order, each read and delivered to the Qt thread. While the window is at the file's
/// end it also reads the bytes the file gets every `POLL`, and sends their rows to the pump.
fn reader(thread: CxxQtThread<qobject::LogModel>, requests: mpsc::Receiver<Request>, pump_tx: mpsc::Sender<Follow>) {
    let mut following: Option<Following> = None;
    loop {
        match requests.recv_timeout(POLL) {
            Ok(Request::Replace { generation, path, place, view }) => {
                following = read_window(&thread, generation, &path, place, view);
            }
            Ok(Request::Page { generation, path, anchor, backward, view }) => {
                if backward {
                    page_back(&thread, generation, &path, anchor, view);
                } else {
                    following = page_forward(&thread, generation, &path, anchor, view);
                }
            }
            Ok(Request::Runs { own, delete }) => list_runs(&thread, own.as_deref(), delete),
            Err(RecvTimeoutError::Timeout) => {
                if !following.as_mut().is_none_or(|follow| poll(follow, &pump_tx)) {
                    following = None;
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// The state of following a file: the offset read to, and the view the records are read for.
struct Following {
    generation: u64,
    path: PathBuf,
    offset: u64,
    zone: Option<i64>,
    view: View,
}

/// Reads the window from `place` and delivers it. Returns the follow state of its end (when the view is at the file's end).
fn read_window(
    thread: &CxxQtThread<qobject::LogModel>,
    generation: u64,
    path: &Path,
    place: Place,
    view: View,
) -> Option<Following> {
    let zone = zone_of(path);
    let window = match place {
        Place::Tail => read::window_before(path, u64::MAX, WINDOW_RECORDS, WINDOW_BYTES),
        Place::At(anchor) => read::window_from(path, anchor, WINDOW_RECORDS, WINDOW_BYTES),
    };
    let span = span_of(window, generation, How::Replace, zone, view, place == Place::Tail);
    let following = following_of(path, generation, span.end, place == Place::Tail || at_file_end(&span), zone, view);
    deliver(thread, span);
    following
}

/// Reads the records before `anchor` and delivers them to be prepended.
fn page_back(thread: &CxxQtThread<qobject::LogModel>, generation: u64, path: &Path, anchor: u64, view: View) {
    let window = read::window_before(path, anchor, WINDOW_RECORDS, WINDOW_BYTES);
    deliver(thread, span_of(window, generation, How::Prepend, zone_of(path), view, false));
}

/// Reads the records from `anchor` and delivers them to be appended. Returns the follow state of the new end.
fn page_forward(
    thread: &CxxQtThread<qobject::LogModel>,
    generation: u64,
    path: &Path,
    anchor: u64,
    view: View,
) -> Option<Following> {
    let zone = zone_of(path);
    let window = read::window_from(path, anchor, WINDOW_RECORDS, WINDOW_BYTES);
    let span = span_of(window, generation, How::Append, zone, view, false);
    let following = following_of(path, generation, span.end, at_file_end(&span), zone, view);
    deliver(thread, span);
    following
}

/// Delivers a span to the Qt thread, where it is shown if its view is still the one on screen.
fn deliver(thread: &CxxQtThread<qobject::LogModel>, span: Span) {
    pump::deliver(thread, move |model| model.show(span));
}

/// The span of a window read, with its rows under `view`. A window that can't be read is an empty one, and the error is logged.
fn span_of(
    window: io::Result<read::Window>,
    generation: u64,
    how: How,
    zone: Option<i64>,
    view: View,
    at_end: bool,
) -> Span {
    let window = window.unwrap_or_else(|e| {
        tracing::warn!("the log view's file couldn't be read: {e:#}");
        read::Window { records: Vec::new(), start: 0, end: 0, len: 0 }
    });
    Span {
        generation,
        how,
        rows: rows_of(&window.records, zone, view),
        start: window.start,
        end: window.end,
        len: window.len,
        zone: zone.is_some(),
        at_end,
    }
}

/// Whether a window read is at the file's end: it reaches the file's last byte, or no complete line lies in it past its start
/// (the file ends in a line still being written, which the follow reads once it is whole).
fn at_file_end(span: &Span) -> bool {
    span.end >= span.len || span.start == span.end
}

/// The follow state of a view whose window ends at `end`: it follows from there when it is at the file's end, and the view
/// does follow.
fn following_of(
    path: &Path,
    generation: u64,
    end: u64,
    at_end: bool,
    zone: Option<i64>,
    view: View,
) -> Option<Following> {
    (view.follow && at_end).then(|| Following { generation, path: path.to_path_buf(), offset: end, zone, view })
}

/// Reads the bytes appended to the followed file since its offset, and sends their rows to the pump. False when the following
/// ends: the file is shorter than it was (replaced), or the pump is gone (the window is closing).
fn poll(follow: &mut Following, pump_tx: &mpsc::Sender<Follow>) -> bool {
    let (bytes, len) = match pg_platform::readers::read_range(&follow.path, follow.offset, FOLLOW_CHUNK) {
        Ok(read) => read,
        Err(e) => {
            pg_platform::diag::failure("log_follow_unreadable", &format!("{}: {e}", follow.path.display()));
            return true;
        }
    };
    if len < follow.offset {
        return false;
    }
    let (entries, end) = read::entries_of(&bytes, follow.offset, usize::MAX);
    if end == follow.offset {
        return true;
    }
    let rows = rows_of(&entries, follow.zone, follow.view);
    let from = follow.offset;
    follow.offset = end;
    pump_tx.send(Follow { generation: follow.generation, from, rows, end, len }).is_ok()
}

/// Lists the run files beside `own` and delivers the list. With `delete`, the older dead ones are deleted first.
fn list_runs(thread: &CxxQtThread<qobject::LogModel>, own: Option<&Path>, delete: bool) {
    let dir = own.and_then(Path::parent);
    let own_name = own.and_then(Path::file_name).map(|name| name.to_string_lossy().into_owned());
    let (mut runs, mut older) = scan_runs(dir, own_name.as_deref());
    if delete {
        let mut deleted = 0;
        if let Some(dir) = dir {
            for name in &older {
                if delete_run(dir, name) {
                    deleted += 1;
                }
            }
        }
        tracing::info!(deleted, "older dead run files deleted");
        (runs, older) = scan_runs(dir, own_name.as_deref());
    }
    let list = RunList { runs, deletable: older.len() };
    pump::deliver(thread, move |model| model.show_runs(list));
}

/// The zone the file's times are in: its session record's UTC offset, if it has one.
fn zone_of(path: &Path) -> Option<i64> {
    match read::session_offset_minutes(path) {
        Ok(zone) => zone,
        Err(e) => {
            pg_platform::diag::failure("log_zone_unreadable", &format!("{}: {e}", path.display()));
            None
        }
    }
}

/// The records of `entries` that the view shows, as rows.
fn rows_of(entries: &[read::Entry], zone: Option<i64>, view: View) -> Vec<Row> {
    entries.iter().filter_map(|entry| row_of(entry, zone, view)).collect()
}

/// A record as a row, if the view shows it: its level is among the view's levels, and it is not a snapshot the view hides.
/// A record whose offset a number can't name is not shown. A line that is not a record (an older build's, or a torn one)
/// shows its text, at the info level, with no target or time.
fn row_of(entry: &read::Entry, zone: Option<i64>, view: View) -> Option<Row> {
    let offset = entry.offset;
    if offset >= JS_EXACT {
        return None;
    }
    let value = &entry.value;
    let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    let Some(t) = value.get("t").and_then(Value::as_u64) else {
        if !level_shown(view.levels, LEVEL_INFO) {
            return None;
        }
        return Some(Row {
            offset,
            level: LEVEL_INFO,
            time: String::new(),
            target: String::new(),
            message: text("text"),
            detail: String::new(),
        });
    };
    let level = level_code(&text("level"));
    let snapshot = text("kind") == "snapshot";
    if !level_shown(view.levels, level) || (snapshot && !view.snapshots) {
        return None;
    }
    // A span's begin and end have no message: they show their kind.
    let message = {
        let msg = text("msg");
        if msg.is_empty() { text("kind") } else { msg }
    };
    let detail = value
        .get("fields")
        .and_then(Value::as_object)
        .map(|fields| {
            fields
                .iter()
                .map(|(name, field)| {
                    let shown = field.as_str().map_or_else(|| field.to_string(), str::to_string);
                    format!("{name}: {shown}")
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    Some(Row { offset, level, time: stamp(t, zone), target: text("target"), message, detail })
}

/// The level code of a record's level name: 0 error, 1 warn, 2 info, 3 debug, 4 trace. A name that is no level is info.
pub fn level_code(name: &str) -> u8 {
    match name {
        "error" => 0,
        "warn" => 1,
        "debug" => 3,
        "trace" => 4,
        _ => LEVEL_INFO,
    }
}

/// Whether the level `code` is in the mask (its bit is set).
pub fn level_shown(mask: u32, code: u8) -> bool {
    mask & (1 << u32::from(code)) != 0
}

/// A record's time `t` (ms since the Unix epoch) as `YYYY-MM-DD HH:MM:SS.mmm`, in the zone `zone` gives (its UTC offset in
/// minutes), or UTC when it gives none.
fn stamp(t: u64, zone: Option<i64>) -> String {
    const DAY_MS: i64 = 86_400_000;
    let offset_ms = zone.unwrap_or(0).saturating_mul(60_000);
    let local = i64::try_from(t).unwrap_or(i64::MAX).saturating_add(offset_ms);
    let (year, month, day) = pg_model::date::civil(local.div_euclid(DAY_MS));
    let in_day = local.rem_euclid(DAY_MS);
    let (hour, minute, second, millis) =
        (in_day / 3_600_000, in_day / 60_000 % 60, in_day / 1_000 % 60, in_day % 1_000);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{millis:03}")
}

/// A row's text as the panel shows the selected record: its message, with its detail below it when there is one.
fn text_of(row: &Row) -> String {
    if row.detail.is_empty() { row.message.clone() } else { format!("{}\n\n{}", row.message, row.detail) }
}

/// A byte offset as the number the QML holds: exact, as an offset is below 2^53.
pub fn offset_real(offset: u64) -> f64 {
    pg_model::num::size(offset)
}

/// The byte offset a number from the QML names, or `None` when it is not one below 2^53 (negative, not a number, or past the
/// range a number holds exactly).
pub fn offset_of(value: f64) -> Option<u64> {
    (0.0..pg_model::num::size(JS_EXACT)).contains(&value).then(|| pg_model::num::f64_to_u64(value))
}

/// The byte offset that a fraction (0 at the top, 1 at the end) of a file `len` bytes long is at: the file's last byte at most.
/// An empty file, or a fraction that is not a number, is at 0.
pub fn anchor_at_fraction(fraction: f64, len: u64) -> u64 {
    if len == 0 || !fraction.is_finite() {
        return 0;
    }
    pg_model::num::f64_to_u64(fraction.clamp(0.0, 1.0) * pg_model::num::size(len)).min(len - 1)
}

/// Whether `count` rows spanning `bytes` bytes are within the view's bounds.
fn within(count: usize, bytes: u64) -> bool {
    count <= WINDOW_RECORDS && bytes <= WINDOW_BYTES
}

/// How many of the oldest rows go, so the rows that stay (ending at `end`) are within the bounds.
pub fn front_to_drop(rows: &VecDeque<Row>, end: u64) -> usize {
    let mut dropped = 0;
    for record in rows {
        if within(rows.len() - dropped, end.saturating_sub(record.offset)) {
            break;
        }
        dropped += 1;
    }
    dropped
}

/// How many of the newest rows go, so the rows that stay (from `start`) are within the bounds, and the window's new end: the
/// offset of the oldest row that went (`end` when none did).
pub fn back_to_drop(rows: &VecDeque<Row>, start: u64, end: u64) -> (usize, u64) {
    let mut dropped = 0;
    let mut end = end;
    for record in rows.iter().rev() {
        if within(rows.len() - dropped, end.saturating_sub(start)) {
            break;
        }
        end = record.offset;
        dropped += 1;
    }
    (dropped, end)
}

/// A run file as the run selector sees it: its name, and what its sidecar says about its process.
pub struct RunState {
    /// The run file's name, `<start>-<pid>.log`.
    pub name: String,
    /// What the run's sidecar says about its process: live, dead, or unknown.
    pub liveness: Liveness,
}

/// The runs "delete older runs" deletes: those whose sidecar says `Dead` (the process has ended), and whose name sorts before
/// `own`, this process's run file (so they began before it). A `Live` or `Unknown` run is never among them, nor is `own`, nor
/// a run that began after it. With no own run, there are none.
pub fn older_dead_runs(runs: &[RunState], own: Option<&str>) -> Vec<String> {
    let Some(own) = own else {
        return Vec::new();
    };
    runs.iter()
        .filter(|run| run.liveness == Liveness::Dead && run.name.as_str() < own)
        .map(|run| run.name.clone())
        .collect()
}

/// The run files in `dir`, newest first, with `own` marked, and the names of the older dead runs (see [`older_dead_runs`]).
fn scan_runs(dir: Option<&Path>, own: Option<&str>) -> (Vec<RunInfo>, Vec<String>) {
    let Some(dir) = dir else {
        return (Vec::new(), Vec::new());
    };
    let names = match read::run_files(dir) {
        Ok(names) => names,
        Err(e) => {
            tracing::warn!("the run files couldn't be listed: {e:#}");
            Vec::new()
        }
    };
    let states: Vec<RunState> = names
        .iter()
        .map(|name| RunState {
            name: name.clone(),
            liveness: pg_platform::live::liveness(&dir.join(name).with_extension("live")),
        })
        .collect();
    let older = older_dead_runs(&states, own);
    let runs: Vec<RunInfo> =
        names.into_iter().map(|name| RunInfo { current: own == Some(name.as_str()), name }).collect();
    (runs, older)
}

/// Deletes a run file and its sidecar. True when the run file went.
fn delete_run(dir: &Path, name: &str) -> bool {
    let log = dir.join(name);
    if let Err(e) = fs::remove_file(&log) {
        pg_platform::diag::failure("run_file_not_deleted", &format!("{}: {e}", log.display()));
        return false;
    }
    // The sidecar is there only for a run that was live, so its absence is normal; any other failure is counted.
    if let Err(e) = fs::remove_file(log.with_extension("live"))
        && e.kind() != io::ErrorKind::NotFound
    {
        pg_platform::diag::failure("live_sidecar_not_deleted", &format!("{}: {e}", log.display()));
    }
    true
}

/// The session's verbosity: `pg_log::pipeline::set_filter` with the directives the log view sends (`""` for the floor alone,
/// `debug`, `trace`; see `LogPanel.qml`'s `verbosityDirectives`). The bridge's `setVerbosity` calls it. A test calls it too,
/// since the QObject is built on the C++ side and cannot be made from Rust.
pub fn apply_verbosity(directives: &str) -> Result<(), String> {
    pg_log::pipeline::set_filter(directives)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The view that shows everything (all levels, snapshots, and following).
    fn all() -> View {
        View { levels: ALL_LEVELS, snapshots: false, follow: true }
    }

    /// A row at `offset`, with no text.
    fn row(offset: u64) -> Row {
        Row {
            offset,
            level: LEVEL_INFO,
            time: String::new(),
            target: String::new(),
            message: String::new(),
            detail: String::new(),
        }
    }

    /// A record of `value` at byte `offset`, as the reader holds it.
    fn entry(offset: u64, value: Value) -> read::Entry {
        read::Entry { offset, value }
    }

    #[test]
    fn an_anchor_is_a_fraction_of_the_file_and_stays_in_it() {
        assert_eq!(anchor_at_fraction(0.0, 1000), 0);
        assert_eq!(anchor_at_fraction(0.5, 1000), 500);
        assert_eq!(anchor_at_fraction(1.0, 1000), 999, "the file's last byte is the furthest anchor");
        assert_eq!(anchor_at_fraction(2.0, 1000), 999);
        assert_eq!(anchor_at_fraction(-1.0, 1000), 0);
        assert_eq!(anchor_at_fraction(f64::NAN, 1000), 0);
        assert_eq!(anchor_at_fraction(0.5, 0), 0, "an empty file is at its start");
    }

    #[test]
    fn a_selection_is_named_only_below_two_to_the_53() {
        let last = JS_EXACT - 1;
        assert_eq!(offset_of(offset_real(last)), Some(last), "the largest exact offset round-trips");
        assert_eq!(offset_of(pg_model::num::size(JS_EXACT)), None, "2^53 is not named");
        assert_eq!(offset_of(-1.0), None);
        assert_eq!(offset_of(f64::NAN), None);
        assert_eq!(offset_of(12.0), Some(12));
    }

    #[test]
    fn a_record_at_an_offset_a_number_cannot_name_is_not_a_row() {
        let record = entry(JS_EXACT, json!({"t": 1u64, "level": "info", "msg": "m"}));
        assert!(row_of(&record, None, all()).is_none());
    }

    #[test]
    fn the_levels_are_five_codes_and_a_mask_shows_its_bits() {
        assert_eq!(["error", "warn", "info", "debug", "trace"].map(level_code), [0, 1, 2, 3, 4]);
        assert_eq!(level_code("notice"), LEVEL_INFO, "a name that is no level is info");
        let error_and_warn = 0b11;
        assert!(level_shown(error_and_warn, 0) && level_shown(error_and_warn, 1));
        assert!(!level_shown(error_and_warn, 3));
        assert!(level_shown(ALL_LEVELS, 4));
    }

    #[test]
    fn a_level_the_mask_leaves_out_is_not_a_row() {
        let debug = entry(0, json!({"t": 1u64, "level": "debug", "msg": "d"}));
        let no_debug = View { levels: ALL_LEVELS & !(1 << 3), ..all() };
        assert!(row_of(&debug, None, no_debug).is_none());
        assert!(row_of(&debug, None, all()).is_some());
    }

    #[test]
    fn a_snapshot_is_hidden_unless_the_view_shows_snapshots() {
        let snapshot = entry(0, json!({"t": 1u64, "kind": "snapshot", "level": "info", "msg": "s"}));
        assert!(row_of(&snapshot, None, all()).is_none());
        assert!(row_of(&snapshot, None, View { snapshots: true, ..all() }).is_some());
    }

    #[test]
    fn a_time_is_in_the_session_zone_and_utc_without_one() {
        assert_eq!(stamp(0, Some(60)), "1970-01-01 01:00:00.000");
        assert_eq!(stamp(0, None), "1970-01-01 00:00:00.000");
        assert_eq!(stamp(86_400_001, Some(-120)), "1970-01-01 22:00:00.001");
    }

    #[test]
    fn a_window_drops_its_oldest_rows_past_the_record_bound() {
        let count = WINDOW_RECORDS + 3;
        let rows: VecDeque<Row> = (0..count).map(|i| row(u64::try_from(i).unwrap_or(0))).collect();
        let end = u64::try_from(count).unwrap_or(0);
        assert_eq!(front_to_drop(&rows, end), 3, "three past the record bound");
        assert_eq!(front_to_drop(&VecDeque::new(), 10), 0);
    }

    #[test]
    fn a_window_drops_its_oldest_rows_past_the_byte_bound() {
        let step = WINDOW_BYTES / 2;
        let spread: VecDeque<Row> = [0, step, 2 * step].into_iter().map(row).collect();
        assert_eq!(front_to_drop(&spread, 3 * step), 1, "the span from the first row is 6 MiB; from the second, 4 MiB");
    }

    #[test]
    fn a_page_back_drops_the_newest_rows_past_the_bound_and_gives_the_new_end() {
        let step = WINDOW_BYTES / 2;
        let spread: VecDeque<Row> = [0, step, 2 * step].into_iter().map(row).collect();
        assert_eq!(
            back_to_drop(&spread, 0, 3 * step),
            (1, 2 * step),
            "the newest goes, and the window ends where it began"
        );
        assert_eq!(back_to_drop(&spread, 0, 2 * step), (0, 2 * step), "within the bytes, nothing goes");
    }

    fn state(name: &str, liveness: Liveness) -> RunState {
        RunState { name: name.to_string(), liveness }
    }

    #[test]
    fn delete_older_runs_deletes_only_dead_runs_older_than_this_one() {
        let runs = [
            state("20260103-000000-000-3.log", Liveness::Dead),
            state("20260102-000000-000-2.log", Liveness::Live),
            state("20260101-000000-000-1.log", Liveness::Unknown),
            state("20251231-000000-000-9.log", Liveness::Dead),
            state("20251230-000000-000-8.log", Liveness::Dead),
        ];
        let own = "20260102-000000-000-4.log";
        assert_eq!(older_dead_runs(&runs, Some(own)), ["20251231-000000-000-9.log", "20251230-000000-000-8.log"]);
        assert!(older_dead_runs(&runs, None).is_empty(), "with no own run, nothing is deleted");
    }

    #[test]
    fn this_run_is_never_deleted() {
        let own = "20260102-000000-000-4.log";
        let runs = [state(own, Liveness::Dead)];
        assert!(older_dead_runs(&runs, Some(own)).is_empty());
    }

    /// A session's verbosity change reaches the run file: a debug event is dropped under the floor, and written once the
    /// verbosity the log view sends (`debug`) is in force. One scenario in this process, since the pipeline's install is
    /// process-wide. The floor alone is set before the first event (`""`, which replaces `PG_LOG`'s directives), so the
    /// result does not depend on whether `PG_LOG` is set in the environment.
    #[test]
    fn a_session_verbosity_change_adds_the_debug_detail_to_the_run_file() {
        let home = pg_testkit::run_folder("pg_desktop_tests", "verbosity").unwrap();
        pg_log::pipeline::install("verbosity test", pg_log::pipeline::Attach::Now);
        pg_log::pipeline::attach(&home).unwrap();

        apply_verbosity("").expect("the floor alone takes");
        tracing::debug!(target: "pg_desktop", marker = "v1", "before the verbosity change");
        apply_verbosity("debug").expect("the directives the log view sends take");
        tracing::debug!(target: "pg_desktop", marker = "v2", "after the verbosity change");

        let run = pg_log::pipeline::path().expect("the run file exists once attached");
        pg_log::pipeline::shutdown();
        let records = pg_log::pipeline::read::parse_lines(&std::fs::read(&run).unwrap());
        let written = |marker: &str| records.iter().any(|r| r["kind"] == "event" && r["fields"]["marker"] == marker);

        assert!(!written("v1"), "under the floor a debug event is dropped");
        assert!(written("v2"), "after the verbosity change the debug event is written");
    }
}
