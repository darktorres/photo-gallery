//! The state of the `LogModel` QObject: the bridge's backing struct (the rows of the window, the selection, the run files),
//! and the values the reader thread and the Qt thread pass between them. The rules of the window are in `log_model`.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

use cxx_qt_lib::{QString, QStringList};
use pg_model::bytes::ByteUnits;

/// The most rows the view holds: the window's records, after the level and snapshot filters.
pub const WINDOW_RECORDS: usize = 5000;

/// The most bytes of the file the view holds: the window's bytes, from its start to its end.
pub const WINDOW_BYTES: u64 = 4 * u64::MIB;

/// The byte offsets a JavaScript number holds exactly: below 2^53. A record at or past it has no offset the QML can name, so
/// it is not shown.
pub const JS_EXACT: u64 = 1 << 53;

/// The bits of the level mask, all five levels on: bit `code` is level `code` (see `log_model::level_code`).
pub const ALL_LEVELS: u32 = 0b1_1111;

/// The level code of info, which a record with no level, or one that is not a level, has.
pub const LEVEL_INFO: u8 = 2;

/// What a window keeps of the file: the levels shown (the mask's bits), whether `snapshot` records are shown, and whether
/// the view follows the file's end as it is written (not for `--log-view`, which shows a file nothing writes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct View {
    /// The levels shown: bit `code` set for each level code shown.
    pub levels: u32,
    /// Whether the `snapshot` records are shown.
    pub snapshots: bool,
    /// Whether the view follows the file's end when it is at it.
    pub follow: bool,
}

/// One row of the view: a record as the panel shows it.
pub struct Row {
    /// The byte offset of the record's line in the file: the row's identity, which the selection is by.
    pub offset: u64,
    /// The record's level code: 0 error, 1 warn, 2 info, 3 debug, 4 trace.
    pub level: u8,
    /// The record's time, `YYYY-MM-DD HH:MM:SS.mmm`, in the session record's zone (UTC when it has none).
    pub time: String,
    /// The record's target (the module that logged it).
    pub target: String,
    /// The record's message.
    pub message: String,
    /// The record's fields, one per line (`name: value`); empty when it has none.
    pub detail: String,
}

/// A run file in the run selector: its file name, and whether it is this process's run.
pub struct RunInfo {
    /// The file's name, `<start>-<pid>.log`.
    pub name: String,
    /// Whether it is this process's own run file.
    pub current: bool,
}

/// The run selector's list (newest first), and how many older dead runs "delete older runs" would delete.
pub struct RunList {
    /// The run files, newest first.
    pub runs: Vec<RunInfo>,
    /// How many runs "delete older runs" would delete.
    pub deletable: usize,
}

/// Where a window is read from: the file's tail, or the line that holds a byte offset (0 is the file's head).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    /// The newest records of the file.
    Tail,
    /// The line that holds this byte offset.
    At(u64),
}

/// A request to the reader thread. They are served in order.
pub enum Request {
    /// The window replaced: read from `place`.
    Replace {
        /// The generation of the view the read is for: a read of an older one is dropped.
        generation: u64,
        /// The log file to read.
        path: PathBuf,
        /// Where the window is read from: the file's tail, or the line that holds a byte offset.
        place: Place,
        /// The view's settings (levels, snapshots, follow) the window is read with.
        view: View,
    },
    /// The adjacent window: the records before `anchor` (prepended) when `backward`, else those from `anchor` (appended).
    Page {
        /// The generation of the view the page is for: a page of an older one is dropped.
        generation: u64,
        /// The log file to read.
        path: PathBuf,
        /// The byte offset of the line the page is read from: the records before it, or those from it.
        anchor: u64,
        /// Whether the page is the records before `anchor` (true) or those from it (false).
        backward: bool,
        /// The view's settings the page is read with.
        view: View,
    },
    /// The run files beside `own` listed; the older dead ones are deleted first when `delete`.
    Runs {
        /// This process's own run file, which is never deleted (none when there is no own run).
        own: Option<PathBuf>,
        /// Whether the older dead run files are deleted before the list is read.
        delete: bool,
    },
}

/// How a window's rows join the rows the view holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum How {
    /// The window replaces the rows.
    Replace,
    /// The window's records come before the rows.
    Prepend,
    /// The window's records come after the rows.
    Append,
}

/// A window read: its rows, the bytes it covers, and the file's length when it was read.
pub struct Span {
    /// The generation of the view the read was asked for in: a read of an older one is dropped.
    pub generation: u64,
    /// How the rows join the view.
    pub how: How,
    /// The rows, oldest first.
    pub rows: Vec<Row>,
    /// The byte offset the window starts at.
    pub start: u64,
    /// The byte offset the window ends at.
    pub end: u64,
    /// The file's length when it was read.
    pub len: u64,
    /// Whether the window's times are in a session record's zone.
    pub zone: bool,
    /// Whether the view is at the file's end (a replaced window at the tail is shown from its end).
    pub at_end: bool,
}

/// The records appended to the followed file, read from `from` to `end` of a file `len` bytes long.
pub struct Follow {
    /// The generation of the view they were read for.
    pub generation: u64,
    /// The byte offset the records were read from: they join only a view that ends there.
    pub from: u64,
    /// The rows of the records, oldest first.
    pub rows: Vec<Row>,
    /// The byte offset just past the last whole line read.
    pub end: u64,
    /// The file's length when it was read.
    pub len: u64,
}

/// The state of the `LogModel` QObject: the rows of the window, where they are in the file, and the selection.
pub struct LogRust {
    /// The window has been read at least once: the view shows it (or that there is nothing to show).
    pub ready: bool,
    /// The window's rows, oldest first.
    pub rows: VecDeque<Row>,
    /// The byte range the rows cover (`win_start..win_end`), as the view tracks it: its start.
    pub win_start: u64,
    /// The byte range the rows cover: its end.
    pub win_end: u64,
    /// The file's length, as the view tracks it.
    pub file_len: u64,
    /// The window's start, as the QML reads it (a number, exact below 2^53: the scroll bar's thumb).
    pub window_start: f64,
    /// The window's end, as the QML reads it (a number, exact below 2^53).
    pub window_end: f64,
    /// The file's length, as the QML reads it (a number, exact below 2^53).
    pub file_length: f64,
    /// The selected row's offset (-1: none), as the QML reads it.
    pub selected_offset: f64,
    /// The selected row's text: its message, with its detail below it.
    pub selected_text: QString,
    /// Whether the viewed file's session record gives a zone for its times (else they are UTC).
    pub has_zone: bool,
    /// The run files listed (`runCount`).
    pub run_count: i32,
    /// The index of the viewed run (-1: none) (`viewedRun`).
    pub viewed_run: i32,
    /// The run selector's entries: each run's file name, newest first (`runNames`).
    pub run_names: QStringList,
    /// The index of this process's own run in `run_names` (-1: none) (`currentRun`).
    pub current_run: i32,
    /// How many runs "delete older runs" would delete (`deletableCount`).
    pub deletable_count: i32,
    /// `start` ran: the reader is started, once.
    pub started: bool,
    /// The run files listed, newest first.
    pub runs: Vec<RunInfo>,
    /// This process's own run file.
    pub own: Option<PathBuf>,
    /// The file the view shows (the same as `own`, unless a run was opened or `--log-view` names one).
    pub viewed: Option<PathBuf>,
    /// The levels shown, as the view's mask.
    pub levels: u32,
    /// Whether the `snapshot` records are shown.
    pub snapshots: bool,
    /// Whether the view follows the file's end.
    pub follow: bool,
    /// The generation of the view: a replacement bumps it, and a read of an older one is dropped.
    pub generation: u64,
    /// A paging read is out: a second one waits for it (the rows it adds are not known yet).
    pub page_pending: bool,
    /// The channel to the reader thread.
    pub requests: Option<Sender<Request>>,
}

impl Default for LogRust {
    fn default() -> Self {
        Self {
            ready: false,
            rows: VecDeque::new(),
            win_start: 0,
            win_end: 0,
            file_len: 0,
            window_start: 0.0,
            window_end: 0.0,
            file_length: 0.0,
            selected_offset: -1.0,
            selected_text: QString::default(),
            has_zone: false,
            run_count: 0,
            viewed_run: -1,
            run_names: QStringList::default(),
            current_run: -1,
            deletable_count: 0,
            started: false,
            runs: Vec::new(),
            own: None,
            viewed: None,
            levels: ALL_LEVELS,
            snapshots: false,
            follow: false,
            generation: 0,
            page_pending: false,
            requests: None,
        }
    }
}

impl LogRust {
    /// The view's settings, as a read of the file is asked with them.
    pub fn view(&self) -> View {
        View { levels: self.levels, snapshots: self.snapshots, follow: self.follow }
    }

    /// Sends a request to the reader thread. Nothing is sent before the reader runs, and a request after it has ended is dropped.
    pub fn ask(&self, request: Request) {
        if let Some(tx) = &self.requests
            && tx.send(request).is_err()
        {
            tracing::debug!("a log request after the reader ended is dropped");
        }
    }
}
