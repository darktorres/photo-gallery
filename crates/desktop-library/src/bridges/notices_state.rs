//! The state of the `Notices` QObject: the bridge's backing struct (the entries shown, the badge, the passes linked and
//! the toast).

use cxx_qt_lib::QString;
use pg_model::inbox::InboxEntry;

/// The state of the `Notices` QObject: the entries shown, the badge, the passes linked, the toast and the selection.
pub struct NoticesRust {
    /// How many entries are unread: the bell's badge (`unread`).
    pub unread: i32,
    /// The ledgers the inbox lists something about, a bit each (`passes`).
    pub passes: i32,
    /// The toast's words (a notice's title), empty when no toast is up.
    pub toast: QString,
    /// The toast's level: 0 info, 1 warning, 2 error (`toastLevel`).
    pub toast_level: i32,
    /// The entries shown, newest first, as the inbox last listed them (less those dismissed since), with the marks made
    /// here since.
    pub rows: Vec<InboxEntry>,
    /// `start` ran: the inbox is followed.
    pub started: bool,
    /// The inbox panel is open: the inbox reads the ledgers' counts (`Inbox::set_viewing`).
    pub viewing: bool,
    /// The panel is open and the window active: what is shown is read by the user, so it is marked read as it is shown.
    pub marking: bool,
    /// The selected entry's key (its `key` role), empty when no entry is selected. The selection is held by key, so it
    /// follows its entry as the rows move.
    pub selected_key: QString,
    /// The selected entry's details are open (the panel shows them).
    pub details_open: bool,
    /// The selected entry's row (-1 when none), as the panel reads it.
    pub selected_row: i32,
    /// The selected entry's body (its details), empty when none is selected.
    pub selected_text: QString,
    /// The selected entry's title (the details' header; empty for none).
    pub selected_title: QString,
    /// The selected entry's source, as the list shows it (empty for none).
    pub selected_source: QString,
    /// The selected entry's level (-1 for none).
    pub selected_level: i32,
    /// The selected entry's last posting, in Unix seconds (0 for none).
    pub selected_updated: f64,
    /// The selected entry's pass (a ledger's; -1 for a kept notice).
    pub selected_pass: i32,
    /// The selected ledger's newest failure as listed (0 for a kept notice).
    pub selected_serial: f64,
    /// The selected entry can be retried.
    pub selected_can_retry: bool,
    /// The selected entry's failed files can be listed.
    pub selected_can_show_files: bool,
    /// The (key, serial, count) of the failed-file list last asked for, so it is asked once per entry and change of it.
    pub requested: (QString, f64, f64),
    /// The selected ledger's rows in all (`selectedCount`): with the newest serial, what the failed-file list is of. A
    /// file cleared that is not the newest changes the count and not the serial.
    pub selected_count: f64,
    /// A ledger's Copy is reading its files (`copying`): the clipboard is written from the read, when it is delivered.
    pub copying: bool,
    /// The drives' registration: a change of the mount table re-renders the rows' titles and bodies, which name the drives.
    /// Made when the inbox is followed, and dropped with the object.
    pub drives: Option<pg_desktop_core::mount_events::Registration>,
}

impl Default for NoticesRust {
    fn default() -> Self {
        Self {
            unread: 0,
            passes: 0,
            toast: QString::default(),
            toast_level: 0,
            rows: Vec::new(),
            started: false,
            viewing: false,
            marking: false,
            selected_key: QString::default(),
            details_open: false,
            selected_row: -1,
            selected_text: QString::default(),
            selected_title: QString::default(),
            selected_source: QString::default(),
            selected_level: -1,
            selected_updated: 0.0,
            selected_pass: -1,
            selected_serial: 0.0,
            selected_can_retry: false,
            selected_can_show_files: false,
            requested: (QString::default(), 0.0, 0.0),
            selected_count: 0.0,
            copying: false,
            drives: None,
        }
    }
}
