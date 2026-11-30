//! The state of the `LogModel` QObject: the bridge's backing struct (the rows of the window, the selection, the run files),
//! and the values the reader thread and the Qt thread pass between them. The rules of the window are in `log_model`.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

use cxx_qt_lib::{QString, QStringList};

/// The most rows the view holds: the window's records, after the level and snapshot filters.
pub(crate) const WINDOW_RECORDS: usize = 5000;

/// The most bytes of the file the view holds: the window's bytes, from its start to its end.
pub(crate) const WINDOW_BYTES: u64 = 4 * 1024 * 1024;

/// The byte offsets a JavaScript number holds exactly: below 2^53. A record at or past it has no offset the QML can name, so
/// it is not shown.
pub(crate) const JS_EXACT: u64 = 1 << 53;

/// The bits of the level mask, all five levels on: bit `code` is level `code` (see `log_model::level_code`).
pub(crate) const ALL_LEVELS: u32 = 0b1_1111;

/// The level code of info, which a record with no level, or one that is not a level, has.
pub(crate) const LEVEL_INFO: u8 = 2;

/// What a window keeps of the file: the levels shown (the mask's bits), whether `snapshot` records are shown, and whether
/// the view follows the file's end as it is written (not for `--log-view`, which shows a file nothing writes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct View {
    /// The levels shown: bit `code` set for each level code shown.
    pub(crate) levels: u32,
    /// Whether the `snapshot` records are shown.
    pub(crate) snapshots: bool,
    /// Whether the view follows the file's end when it is at it.
    pub(crate) follow: bool,
}

/// One row of the view: a record as the panel shows it.
pub(crate) struct Row {
    /// The byte offset of the record's line in the file: the row's identity, which the selection is by.
    pub(crate) offset: u64,
    /// The record's level code: 0 error, 1 warn, 2 info, 3 debug, 4 trace.
    pub(crate) level: u8,
    /// The record's time, `YYYY-MM-DD HH:MM:SS.mmm`, in the session record's zone (UTC when it has none).
    pub(crate) time: String,
    /// The record's target (the module that logged it).
    pub(crate) target: String,
    /// The record's message.
    pub(crate) message: String,
    /// The record's fields, one per line (`name: value`); empty when it has none.
    pub(crate) detail: String,
}

/// A run file in the run selector: its file name, and whether it is this process's run.
pub(crate) struct RunInfo {
    /// The file's name, `<start>-<pid>.log`.
    pub(crate) name: String,
    /// Whether it is this process's own run file.
    pub(crate) current: bool,
}

/// The run selector's list (newest first), and how many older dead runs "delete older runs" would delete.
pub(crate) struct RunList {
    /// The run files, newest first.
    pub(crate) runs: Vec<RunInfo>,
    /// How many runs "delete older runs" would delete.
    pub(crate) deletable: usize,
}

/// Where a window is read from: the file's tail, or the line that holds a byte offset (0 is the file's head).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Place {
    /// The newest records of the file.
    Tail,
    /// The line that holds this byte offset.
    At(u64),
}

/// A request to the reader thread. They are served in order.
pub(crate) enum Request {
    /// The window replaced: read from `place`.
    Replace { generation: u64, path: PathBuf, place: Place, view: View },
    /// The adjacent window: the records before `anchor` (prepended) when `backward`, else those from `anchor` (appended).
    Page { generation: u64, path: PathBuf, anchor: u64, backward: bool, view: View },
    /// The run files beside `own` listed; the older dead ones are deleted first when `delete`.
    Runs { own: Option<PathBuf>, delete: bool },
}

/// How a window's rows join the rows the view holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum How {
    /// The window replaces the rows.
    Replace,
    /// The window's records come before the rows.
    Prepend,
    /// The window's records come after the rows.
    Append,
}

/// A window read: its rows, the bytes it covers, and the file's length when it was read.
pub(crate) struct Span {
    /// The generation of the view the read was asked for in: a read of an older one is dropped.
    pub(crate) generation: u64,
    /// How the rows join the view.
    pub(crate) how: How,
    /// The rows, oldest first.
    pub(crate) rows: Vec<Row>,
    /// The byte offset the window starts at.
    pub(crate) start: u64,
    /// The byte offset the window ends at.
    pub(crate) end: u64,
    /// The file's length when it was read.
    pub(crate) len: u64,
    /// Whether the window's times are in a session record's zone.
    pub(crate) zone: bool,
    /// Whether the view is at the file's end (a replaced window at the tail is shown from its end).
    pub(crate) at_end: bool,
}

/// The records appended to the followed file, read from `from` to `end` of a file `len` bytes long.
pub(crate) struct Follow {
    /// The generation of the view they were read for.
    pub(crate) generation: u64,
    /// The byte offset the records were read from: they join only a view that ends there.
    pub(crate) from: u64,
    /// The rows of the records, oldest first.
    pub(crate) rows: Vec<Row>,
    /// The byte offset just past the last whole line read.
    pub(crate) end: u64,
    /// The file's length when it was read.
    pub(crate) len: u64,
}

/// The state of the `LogModel` QObject: the rows of the window, where they are in the file, and the selection.
pub struct LogRust {
    /// The window has been read at least once: the view shows it (or that there is nothing to show).
    pub(crate) ready: bool,
    /// The window's rows, oldest first.
    pub(crate) rows: VecDeque<Row>,
    /// The byte range the rows cover (`win_start..win_end`) and the file's length, as the view tracks them.
    pub(crate) win_start: u64,
    pub(crate) win_end: u64,
    pub(crate) file_len: u64,
    /// The window's start and end, and the file's length, as the QML reads them (numbers, exact below 2^53).
    pub(crate) window_start: f64,
    pub(crate) window_end: f64,
    pub(crate) file_length: f64,
    /// The selected row's offset (-1: none), and the selected row's text: its message, with its detail below it.
    pub(crate) selected_offset: f64,
    pub(crate) selected_text: QString,
    /// Whether the viewed file's session record gives a zone for its times (else they are UTC).
    pub(crate) has_zone: bool,
    /// The run files listed, and the index of the viewed one (-1: none), and how many "delete older runs" would delete.
    pub(crate) run_count: i32,
    pub(crate) viewed_run: i32,
    /// The run selector's entries: each run's file name, newest first, and the index of this process's own run (-1: none).
    pub(crate) run_names: QStringList,
    pub(crate) current_run: i32,
    pub(crate) deletable_count: i32,
    /// `start` ran: the reader is started, once.
    pub(crate) started: bool,
    /// The run files listed, newest first.
    pub(crate) runs: Vec<RunInfo>,
    /// This process's own run file, and the file the view shows (the same, unless a run was opened or `--log-view` names one).
    pub(crate) own: Option<PathBuf>,
    pub(crate) viewed: Option<PathBuf>,
    /// The view's settings: the levels shown, whether snapshots are, and whether the view follows the file's end.
    pub(crate) levels: u32,
    pub(crate) snapshots: bool,
    pub(crate) follow: bool,
    /// The generation of the view: a replacement bumps it, and a read of an older one is dropped.
    pub(crate) generation: u64,
    /// A paging read is out: a second one waits for it (the rows it adds are not known yet).
    pub(crate) page_pending: bool,
    /// The channel to the reader thread.
    pub(crate) requests: Option<Sender<Request>>,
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
    pub(crate) fn view(&self) -> View {
        View { levels: self.levels, snapshots: self.snapshots, follow: self.follow }
    }

    /// Sends a request to the reader thread. Nothing is sent before the reader runs, and a request after it has ended is dropped.
    pub(crate) fn ask(&self, request: Request) {
        if let Some(tx) = &self.requests {
            let _ = tx.send(request);
        }
    }
}
