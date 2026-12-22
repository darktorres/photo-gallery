//! The window's inbox (InboxPanel.qml, the bell and the toast): what `pg_app::Inbox` lists, newest first, worded by
//! `pg_wording`. `start` subscribes to the inbox; a thread hands what it publishes to the Qt thread in passes, one
//! queued at a time, as the library's changes are (`library.rs`): the latest listing, and the toasts that came with it.
//!
//! A new listing is applied as the changes from the rows shown (`list_diff`, keyed by each entry's identity,
//! `EntryId::entry`): rows removed, inserted and moved, and the rows whose entry changed in place told so. So the panel
//! keeps its selection and the details it has open when a notice comes in. The window never reads the catalog for the
//! inbox on its thread: Copy reads a ledger's files through the window's reader (`pg_app::Session::copy_details`), and
//! copies when the read is delivered.
//!
//! A mark or a dismissal changes the rows here at once and is queued for the inbox's writer, whose next listing
//! confirms it; it names the entries as they were displayed (a row at its revision, a ledger up to its newest serial),
//! never one the window wasn't given. While the panel is open the inbox reads the ledgers' counts
//! (`Inbox::set_viewing`); while it is open and the window active, what is shown is marked read, a new listing's entries
//! too.
//!
//! ## The window
//!
//! `Notices` (`src/notices.rs`): the status bar's Inbox button shows the unread count and opens the inbox; the newest toast
//! is in the status bar (an info goes after 6 s, a warning stays until it is replaced or the inbox opens). The inbox
//! (`InboxPanel.qml`) lists the entries, newest first. The list is keyed by entry and updated by a diff of each listing
//! (`list_diff.rs`), so a new notice keeps the selection and the open details, and it is driven from the keyboard. Opening the inbox marks read the entries it displays, and entries arriving while it is open and
//! the window active are marked when they are shown. A row's details have Copy (to the clipboard) and Dismiss; Clear all
//! dismisses the entries displayed. **Ctrl+Shift+N** opens and closes it. `--inbox=1` opens it for the screenshots, and
//! `--inbox-expand=<ledger>` opens a ledger's entry, by the ledger's code.
//!
//! **The status bar's link.** The job line says "N failed" as a link only while the inbox lists that ledger (a
//! `passes` property with a change signal, a bit per ledger with a listed entry); otherwise it is plain text, an
//! unreadable file's row alone included (it names no ledger to open). A click opens the inbox expanded at that entry, and an entry that appears later expands when it does. A
//! pass that writes or clears ledger rows calls `Control::ledger_changed`, whose hook the runner sets to the inbox's poke
//! (the thumbnails' and the borders' passes after each write or clear that changed rows, the import after every batch,
//! since its rows move by trigger, and the scan); pokes coalesce in `Work`. The thumbnails' pass flushes at least every
//! 2 s, so the entry follows a failing file within about 2 s.
//!
//! **The inbox's own reads leave the GUI thread.** A ledger entry's list (its newest files, or its folders, with the
//! counts read together), what Copy adds to an entry's words, and the folder a Reveal opens are read by the window's
//! `Reader` (the app's private `reader` module; kinds `FailedFiles`, `CopyDetails` and `RevealFolder`), which keeps only the newest
//! request of each kind per session and cancels a stale one; each kind is its own, so none cancels another. Each caller
//! asks, then goes on when its read is delivered: the list shows "loading", Copy copies, Reveal lists the folder or toasts
//! `FileNoLongerInLibrary`. These reads are the user's, so waiting behind a listing that is running is acceptable. The rule: what the notifications added or use reads nothing on the GUI thread. The rest of the window's catalog work on that thread is left for a separate change.
//!
//! **Reveal waits for its own listing.** The controller stamps each `Command::OpenList` with a generation from one
//! counter of its own; the grid carries it (through `GalleryModel::open_listing` and `Grid::arrive`, never through QML),
//! and `Shell::list_shown` reports the generation shown. A reveal is consumed only by its own listing's `ListShown`, and
//! navigating away drops it.
//!
//! ## Where the window tells
//!
//! Every report of the window, and what it is: the notice it posts (the inbox logs it, its target the notice's source),
//! or a log record when it stays a diagnostic. A state is cleared by its resolver (the table in `notice/resolver_table.golden`).
//!
//! | Site | Target, level | What | Recorded as |
//! | --- | --- | --- | --- |
//! | `lib.rs` `run` | `session`, info | The run's start: the build and the data folder | log |
//! | `lib.rs` `run` | `config`, warning | `PG_THUMB_CAP_GIB` didn't parse | log |
//! | `panic_log.rs` hook | `panic`, error | A panic, with its backtrace | log (the box, for a fatal one) |
//! | `app.rs` `stop` | `app`, warning | The background work didn't stop | log |
//! | `controller.rs` `Core` (3) | `record`, warning | `PG_RECORD` couldn't be written | log |
//! | `pg_app` `yandex::Yandex::new` (from `--yandex-fixture`) | `yandex`, info | A recording answers the searches | log |
//! | `pg_app` `App::stop` | `yandex`, warning | A search, a save or a fetch still ran at the stop | log |
//! | `bridges/gallery_state.rs` `read_details` | `gallery`, warning | A file's row couldn't be read | `RowReadFailed` |
//! | `gallery/model.rs` `reloaded` (the point lane's `entries`) | `gallery`, warning | A file's row couldn't be read again | `ReloadFailed` |
//! | `gallery/model.rs` `open_listing` | `gallery`, warning | The list couldn't be read | `ListingFailed` |
//! | `gallery/edits.rs` `rotate`, `set_rating`, `set_border_marked` (and the verdict and fix-mark edits) | `edit`, warning | An edit couldn't be saved | `EditFailed` |
//! | `filters.rs` `count_facets` | `filters`, warning | The filter bar's counts couldn't be read | `FacetsFailed` |
//! | `folders.rs` `reload` | `folders`, warning | The folder tree couldn't be read | `TreeFailed` |
//! | `shell.rs` `view_names`, `save_view`, `delete_view` | `views`, warning | The saved views couldn't be listed, saved, deleted | `ViewsFailed` |
//! | `shell.rs` `execute` (`SaveSession`) | `session`, warning | The session couldn't be saved | `SessionNotSaved` |
//! | `picker.rs` `pick` | `picker`, warning | The folder dialog failed (the call, the start folder) | `PickerFailed` |
//! | `picker.rs` `report_unlisted` | `picker`, warning | The app's folder dialog couldn't list a folder | `PickerFailed` |
//! | `library.rs` `load_roots` | `library`, warning | The library's folders couldn't be read | `FoldersUnreadable` |
//! | `library.rs` `start` | `library`, error | The background work didn't start | `LibraryUnavailable` |
//! | `library.rs` the change pump's start | `library`, error | The window can't see the library's changes | `ChangesUnseen` |
//! | `library.rs` `start` | `library`, warning | The change pump didn't start | log |
//! | `providers.rs` (3) | `providers`, warning | An image request failed, or wasn't one | log (a thumbnail that doesn't decode is also recorded in the ledger, by `pg_app::Images`) |
//! | `animation.rs` `restart` | `animation`, warning | An animation couldn't be read | log |
//! | `video_source.rs` `play`, `video_player.rs` `play_path` | `video`, warning | A video couldn't be opened | log |
//! | `yandex.rs` (3) | `yandex`, warning | A search's file, the pump, a thread | log (the panel says it) |
//! | `log_model.rs` `start` | `log`, warning | The log view's reader didn't start | log |
//!
//! The writer's failures (`write-failed`, `write-stopped`) and a dropped edit (`write-dropped`, an event: a lost edit is a
//! fact, not a condition) are posted by `pg_writeback` and `pg_app::Library`; the window's `refresh_writes` only shows the writer's status.

use crate::bridges::notices_bridge::qobject;
use pg_desktop_core::rows::qt_int;

use core::pin::Pin;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use pg_desktop_core::pump::Pending;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QVariant};
use pg_app::{FailedItems, InboxEvent, InboxListing};
use pg_model::inbox::{InboxEntry, InboxEntryId};
use pg_model::notice::{Action, LedgerKind, Level, Notice};
use pg_wording::{Message, Places};

use pg_desktop_core::app;
use pg_desktop_core::ledgers::{kind_code, kind_of};
use pg_desktop_core::list_diff::{self, Op};

thread_local! {
    /// Each ledger's acknowledgement mark as the user last saw it (the Qt thread's): while the inbox is closed, the
    /// latest listing's; while it is open, the one it opened with (a ledger that appears meanwhile keeps its first).
    /// Its list and its Copy say what was new then, whatever marking it read does meanwhile.
    static SEEN_AT_OPEN: RefCell<BTreeMap<LedgerKind, i64>> = const { RefCell::new(BTreeMap::new()) };
    /// The number of the latest copy asked for (kept notice or ledger). A ledger's copy writes the clipboard only if no
    /// copy was asked for after it: its read can finish after a later copy. Read and written on the Qt thread.
    static COPY_SEQ: Cell<u64> = const { Cell::new(0) };
    /// The entries the window dismissed at once, by identity, with the sequence of the dismissal's write until a listing
    /// reflects it (`hide_dismissed`).
    static DISMISSED: RefCell<BTreeMap<InboxEntryId, u64>> = const { RefCell::new(BTreeMap::new()) };
    /// The notice the toast on the screen is about, if it is one of the inbox's (`None` for a toast the window makes
    /// itself). The toast is derived from it: it goes when the notice is read or dismissed.
    static TOAST_NOTICE: RefCell<Option<Notice>> = const { RefCell::new(None) };
}

/// Whether the toast on the screen is `notice`'s (see `TOAST_NOTICE`).
fn is_toast_of(notice: &Notice) -> bool {
    TOAST_NOTICE.with_borrow(|toast| toast.as_ref() == Some(notice))
}

/// Remember that the window dismissed `ids` at once, as the write `seq` (0: nothing was queued, so nothing is kept).
fn remember_dismissed(ids: &[InboxEntryId], seq: u64) {
    if seq == 0 {
        return;
    }
    DISMISSED.with_borrow_mut(|dismissed| {
        for id in ids {
            *dismissed.entry(id.entry()).or_default() = seq;
        }
    });
}

/// The listing as the window shows it. An entry the window dismissed at once stays out of a listing that predates its
/// write (`InboxListing::through` below its sequence), and the unread count it had is taken back with it; a listing that
/// reflects the write retires the record.
fn hide_dismissed(listing: &InboxListing) -> InboxListing {
    DISMISSED.with_borrow_mut(|dismissed| {
        dismissed.retain(|_, seq| *seq > listing.through);
        let mut unread = listing.unread;
        let entries = listing
            .entries
            .iter()
            .filter(|entry| {
                let hidden = dismissed.contains_key(&entry.id.entry());
                if hidden && !entry.read {
                    unread = unread.saturating_sub(1);
                }
                !hidden
            })
            .cloned()
            .collect();
        InboxListing { entries, unread, through: listing.through }
    })
}

/// `kind`'s mark as the user last saw it, if it was listed (`None`: the acknowledgement as it is now).
pub fn seen_at_open(kind: LedgerKind) -> Option<i64> {
    SEEN_AT_OPEN.with_borrow(|kept| kept.get(&kind).copied())
}

/// Keep the ledgers' marks of `rows`: all of them (`fresh`, the inbox closed), or only the ledgers not kept yet.
fn keep_seen(rows: &[InboxEntry], fresh: bool) {
    SEEN_AT_OPEN.with_borrow_mut(|kept| {
        if fresh {
            kept.clear();
        }
        // A ledger keeps its first mark: the rows' marks are built in reverse, so the first row of a ledger is the one
        // `collect` keeps, and the marks kept before take precedence over them (`append` overwrites with its argument).
        let mut marks: BTreeMap<LedgerKind, i64> =
            rows.iter().rev().filter_map(|e| Some((ledger_kind(e.id)?, e.seen_to?))).collect();
        marks.append(kept);
        *kept = marks;
    });
}

const ROLE_TITLE: i32 = 256;
const ROLE_BODY: i32 = 257;
const ROLE_SOURCE: i32 = 258;
const ROLE_LEVEL: i32 = 259;
const ROLE_UPDATED: i32 = 260;
const ROLE_COUNT: i32 = 261;
const ROLE_READ: i32 = 262;
const ROLE_PASS: i32 = 263;
const ROLE_CAN_RETRY: i32 = 264;
const ROLE_CAN_SHOW_FILES: i32 = 265;
const ROLE_KEY: i32 = 266;
const ROLE_SINCE_DISMISSED: i32 = 267;
const ROLE_SERIAL: i32 = 268;

/// The most failed files (or folders) Copy puts on the clipboard for a ledger's entry.
const COPIED_FILES: usize = 1000;

/// How many times the inbox view's follower is started before the window says it has none.
const FOLLOWER_STARTS: u32 = 3;

/// The ledger the entry is, if it is one.
fn ledger_kind(id: InboxEntryId) -> Option<LedgerKind> {
    match id {
        InboxEntryId::Ledger { kind, .. } => Some(kind),
        InboxEntryId::Row { .. } => None,
    }
}

/// The entry's key in QML (the `key` role, `rowOfKey`): its identity whatever revision it was listed at
/// (`EntryId::entry`), as text: `row:<id>:<uid>` for a kept notice, `ledger:<code>` for a ledger.
fn key_of(id: InboxEntryId) -> String {
    match id.entry() {
        InboxEntryId::Row { id, uid, .. } => format!("row:{id}:{uid}"),
        InboxEntryId::Ledger { kind, .. } => ledger_key(kind),
    }
}

/// The key of `kind`'s entry ([`key_of`]).
fn ledger_key(kind: LedgerKind) -> String {
    format!("ledger:{}", kind.key())
}

/// The ledgers the inbox lists, as `Notices.passes`' bits (bit [`kind_code`]). A pass's unreadable files (an
/// `UnreadableFiles` row) name no ledger, so they set no bit: the status bar's link would open nothing.
/// The row selected after the one at `row` is dismissed, with `left` rows left: the row that takes its place, or the last
/// one (none when no row is left).
fn row_after_dismiss(row: i32, left: usize) -> Option<i32> {
    let last = i32::try_from(left.checked_sub(1)?).ok()?;
    Some(row.min(last))
}

fn passes_of(entries: &[InboxEntry]) -> i32 {
    entries
        .iter()
        .filter_map(|entry| match entry.id {
            InboxEntryId::Ledger { kind, .. } => Some(kind),
            InboxEntryId::Row { .. } => None,
        })
        .filter_map(|kind| u32::try_from(kind_code(Some(kind))).ok())
        .fold(0, |bits, bit| bits | 1_i32.checked_shl(bit).unwrap_or(0))
}

/// What Copy puts on the clipboard: the notice on one line, then for a ledger what its read gave, one a line: its files,
/// or its folders under the library folder that holds them. `read` is the items read with how many the ledger holds in
/// all; a read that holds fewer ends with the "newest N of M" line (`Notice::CopyTruncated`). The notice lines are plain
/// (`notice_line_plain`): the clipboard gets no bidi isolate characters around a path.
fn copy_words(notice: &Notice, places: &Places, read: Option<(&FailedItems, u64)>) -> String {
    let mut words = pg_wording::notice_line_plain(notice, places);
    let Some((items, total)) = read else { return words };
    match items {
        FailedItems::Files(files) => {
            for file in files {
                words.push('\n');
                let path = places.show(&file.location);
                words.push_str(&pg_wording::render(&Message::FailedFileLine { path, error: file.error.clone() }));
            }
        }
        FailedItems::Folders(folders) => {
            let mut root = None;
            for folder in folders {
                if root != Some(folder.root) {
                    root = Some(folder.root);
                    words.push('\n');
                    let root = places.show(&folder.root_location);
                    words.push_str(&pg_wording::render(&Message::FailedFolderGroup { root }));
                }
                words.push_str("\n  ");
                words.push_str(&pg_wording::render(&Message::FailedFolderLine {
                    path: places.show(&folder.location),
                    why: pg_wording::render(&Message::FailedFolderReason { reason: folder.failure.key().to_string() }),
                    error: folder.error.clone(),
                }));
            }
        }
    }
    let shown = pg_model::num::count_u64(items.len());
    if shown < total {
        words.push('\n');
        words.push_str(&pg_wording::notice_line_plain(&Notice::CopyTruncated { shown, total }, places));
    }
    words
}

/// What the inbox published that the Qt thread hasn't shown (gathered into `pump::Pending`).
#[derive(Default)]
struct InboxChanges {
    listing: Option<Arc<InboxListing>>,
    toasts: Vec<Notice>,
}

impl qobject::Notices {
    /// The value of the entry at `index`'s `role` (the roles `role_names` names), as the panel reads it.
    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(entry) = usize::try_from(index.row()).ok().and_then(|row| self.rows.get(row)) else {
            return QVariant::default();
        };
        let places = pg_desktop_core::app::places();
        let notice = &entry.notice;
        match role {
            ROLE_TITLE => QVariant::from(&QString::from(&pg_wording::render(&Message::NoticeTitle {
                notice: notice.clone(),
                places,
                plain: false,
            }))),
            ROLE_BODY => QVariant::from(&QString::from(&pg_wording::render(&Message::NoticeBody {
                notice: notice.clone(),
                places,
                plain: false,
            }))),
            ROLE_SOURCE => {
                QVariant::from(&QString::from(&pg_wording::render(&Message::SourceLabel { source: notice.source() })))
            }
            ROLE_LEVEL => QVariant::from(&notice.level().code()),
            // Unix seconds, as a number QML makes a `Date` of.
            ROLE_UPDATED => QVariant::from(&pg_model::num::signed(entry.updated)),
            // How many times a kept notice was posted, how many files a ledger holds; -1 when not counted (a ledger's
            // counts are read only while the inbox is viewed), which shows nothing.
            ROLE_COUNT => QVariant::from(&entry.counts.map_or(-1, |c| qt_int(c.total))),
            ROLE_READ => QVariant::from(&entry.read),
            // A ledger's entry lists its files (or folders) when it is opened (`FailedFiles.show`).
            ROLE_PASS => QVariant::from(&kind_code(ledger_kind(entry.id))),
            ROLE_CAN_RETRY => QVariant::from(&notice.actions().contains(&Action::Retry)),
            ROLE_CAN_SHOW_FILES => QVariant::from(&notice.actions().contains(&Action::ShowFailedFiles)),
            ROLE_KEY => QVariant::from(&QString::from(&key_of(entry.id))),
            // A ledger back after a dismissal: how many came since ("3 since you dismissed it"); empty otherwise.
            ROLE_SINCE_DISMISSED => {
                let since = match (entry.id, entry.counts) {
                    // Nothing says none: a ledger entry with no failure since its dismissal has no line.
                    (InboxEntryId::Ledger { .. }, Some(counts)) if counts.since_dismissed > 0 => {
                        let count = usize::try_from(counts.since_dismissed).unwrap_or(usize::MAX);
                        pg_wording::render(&Message::LedgerSinceDismissed { count })
                    }
                    _ => String::new(),
                };
                QVariant::from(&QString::from(&since))
            }
            // A ledger's newest failure as listed (0 for a kept notice): the expanded list is read again when it moves.
            ROLE_SERIAL => QVariant::from(&match entry.id {
                InboxEntryId::Ledger { seen, .. } => pg_model::num::signed(seen),
                InboxEntryId::Row { .. } => 0.0,
            }),
            _ => QVariant::default(),
        }
    }

    /// The names of the roles `data` answers, for QML.
    pub fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (ROLE_TITLE, "title"),
            (ROLE_BODY, "body"),
            (ROLE_SOURCE, "source"),
            (ROLE_LEVEL, "level"),
            (ROLE_UPDATED, "updated"),
            (ROLE_COUNT, "count"),
            (ROLE_READ, "read"),
            (ROLE_PASS, "pass"),
            (ROLE_CAN_RETRY, "canRetry"),
            (ROLE_CAN_SHOW_FILES, "canShowFiles"),
            (ROLE_KEY, "key"),
            (ROLE_SINCE_DISMISSED, "sinceDismissed"),
            (ROLE_SERIAL, "serial"),
        ] {
            roles.insert(role, QByteArray::from(name));
        }
        roles
    }

    /// How many entries the inbox lists.
    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        qt_int(self.rows.len())
    }

    /// The drives' names follow the mount table: from the inbox's start on, a change re-renders every row (`drives_changed`, on
    /// the Qt thread). Made once; a second call is a no-op.
    fn follow_drives(mut self: Pin<&mut Self>) {
        if self.as_mut().rust_mut().drives.is_some() {
            return;
        }
        let model = self.qt_thread();
        let gate = pg_desktop_core::mount_events::Gate::new();
        let run = gate.clone();
        let registration = app::mount_events().register(gate, move || {
            let run = run.clone();
            pg_desktop_core::pump::deliver(&model, move |notices| {
                run.taken();
                notices.drives_changed();
            });
        });
        self.as_mut().rust_mut().drives = Some(registration);
    }

    /// The mount table changed: every row's title and body are read again, which name the drives as they are now.
    fn drives_changed(self: Pin<&mut Self>) {
        let root = QModelIndex::default();
        let Ok(count) = i32::try_from(self.rows.len()) else { return };
        if count == 0 {
            return;
        }
        let first = self.index(0, 0, &root);
        let last = self.index(count - 1, 0, &root);
        self.data_changed(&first, &last, &QList::default());
    }

    /// Follows the inbox: its listings and its toasts, from the inbox's pump thread to the Qt thread. Once; later calls do
    /// nothing.
    pub fn start(mut self: Pin<&mut Self>) {
        if self.started {
            return;
        }
        self.as_mut().rust_mut().started = true;
        self.as_mut().follow_drives();
        let inbox = app::get().inbox();
        // Subscribed before the listing is read, so a change meanwhile comes as an event.
        let mut subscribed = Some(inbox.subscribe());
        self.as_mut().show(&inbox.listing());
        // Without its thread the window isn't told the inbox's changes. A start that fails is tried again on a new
        // subscription (its listing read after the subscription, so what came meanwhile is not lost).
        let mut error = None;
        for attempt in 1..=FOLLOWER_STARTS {
            let events = match subscribed.take() {
                Some(events) => events,
                None => {
                    let events = inbox.subscribe();
                    self.as_mut().show(&inbox.listing());
                    events
                }
            };
            let started = pg_desktop_core::pump::start(
                "inbox-view",
                self.qt_thread(),
                move || events.recv(),
                |changes: &mut InboxChanges, event: InboxEvent| match event {
                    InboxEvent::Changed(listing) => changes.listing = Some(listing),
                    InboxEvent::Toast(notice) => changes.toasts.push(notice),
                },
                |notices, pending| notices.on_pass(&pending),
            );
            match started {
                Ok(()) => return,
                Err(e) => {
                    tracing::warn!("the inbox view's follower didn't start (attempt {attempt}): {e:#}");
                    error = Some(e);
                }
            }
        }
        // The window has no follower, so nothing else will show what it would have: the failure is said here.
        if let Some(e) = error {
            tracing::error!("the inbox view has no follower, so its changes don't reach it: {e:#}");
            let notice = Notice::ToastFollowerFailed;
            let words = pg_wording::render(&Message::NoticeTitle {
                notice: notice.clone(),
                places: app::places(),
                plain: false,
            });
            TOAST_NOTICE.with_borrow_mut(|toast| *toast = None);
            self.as_mut().set_toast_shown(QString::from(&words), notice.level().code());
        }
    }

    /// One pass on the Qt thread: the latest listing, and the newest toast.
    fn on_pass(mut self: Pin<&mut Self>, pending: &Mutex<Pending<InboxChanges>>) {
        let InboxChanges { listing, toasts } = Pending::take(pending);
        if let Some(listing) = listing {
            self.as_mut().show(&listing);
        }
        if let Some(notice) = toasts.last() {
            let words = pg_wording::render(&Message::NoticeTitle {
                notice: notice.clone(),
                places: app::places(),
                plain: false,
            });
            TOAST_NOTICE.with_borrow_mut(|toast| *toast = Some(notice.clone()));
            self.as_mut().set_toast_shown(QString::from(&words), notice.level().code());
            // Read already (the window marks what it shows as the user sees it): the toast is no news.
            self.as_mut().end_toast_if_read();
        }
    }

    /// The toast goes once its notice is read: the inbox lists the notice as read, so the toast says nothing new.
    fn end_toast_if_read(mut self: Pin<&mut Self>) {
        if self.rows.iter().any(|e| e.read && is_toast_of(&e.notice)) {
            self.as_mut().dismiss_toast();
        }
    }

    /// Show `listing`: the changes from the rows shown (`list_diff`), then each row whose entry changed in place (a new
    /// revision, its counts, read) told so. Shown while the panel is open in an active window, what is new is read.
    fn show(mut self: Pin<&mut Self>, shown: &InboxListing) {
        let listing = &hide_dismissed(shown);
        let old: Vec<InboxEntryId> = self.rows.iter().map(|e| e.id.entry()).collect();
        let new: Vec<InboxEntryId> = listing.entries.iter().map(|e| e.id.entry()).collect();
        let root = QModelIndex::default();
        for op in list_diff::diff(&old, &new) {
            match op {
                Op::Remove { at, count } => {
                    self.as_mut().begin_remove_rows(&root, qt_int(at), qt_int(at + count - 1));
                    list_diff::apply(&mut self.as_mut().rust_mut().rows, op, &listing.entries);
                    self.as_mut().end_remove_rows();
                }
                Op::Insert { at, count } => {
                    self.as_mut().begin_insert_rows(&root, qt_int(at), qt_int(at + count - 1));
                    list_diff::apply(&mut self.as_mut().rust_mut().rows, op, &listing.entries);
                    self.as_mut().end_insert_rows();
                }
                Op::Move { from, to } => {
                    // A row moves up only (`to < from`), which Qt always takes.
                    let moved = self.as_mut().begin_move_rows(&root, qt_int(from), qt_int(from), &root, qt_int(to));
                    debug_assert!(moved, "Qt takes a row that moves up");
                    list_diff::apply(&mut self.as_mut().rust_mut().rows, op, &listing.entries);
                    self.as_mut().end_move_rows();
                }
            }
        }
        for (at, entry) in listing.entries.iter().enumerate() {
            if self.rows.get(at) != Some(entry) {
                if let Some(row) = self.as_mut().rust_mut().rows.get_mut(at) {
                    *row = entry.clone();
                }
                self.as_mut().row_changed(at);
            }
        }
        self.as_mut().set_unread_count(qt_int(listing.unread));
        let passes = passes_of(&self.rows);
        self.as_mut().set_passes_shown(passes);
        keep_seen(&self.rows, !self.viewing);
        if self.marking {
            self.as_mut().mark_shown_read();
        }
        self.as_mut().end_toast_if_read();
        self.as_mut().refresh_selection();
    }

    /// The row at `at` changed in place: every role is read again.
    fn row_changed(mut self: Pin<&mut Self>, at: usize) {
        let index = self.index(qt_int(at), 0, &QModelIndex::default());
        self.as_mut().data_changed(&index, &index, &QList::default());
    }

    fn set_unread_count(mut self: Pin<&mut Self>, unread: i32) {
        if self.unread != unread {
            self.as_mut().rust_mut().unread = unread;
            self.unread_changed();
        }
    }

    fn set_passes_shown(mut self: Pin<&mut Self>, passes: i32) {
        if self.passes != passes {
            self.as_mut().rust_mut().passes = passes;
            self.passes_changed();
        }
    }

    fn set_toast_shown(mut self: Pin<&mut Self>, words: QString, level: i32) {
        self.as_mut().rust_mut().toast = words;
        self.as_mut().rust_mut().toast_level = level;
        self.as_mut().toast_level_changed();
        self.toast_changed();
    }

    /// Mark the unread entries shown read, as they were displayed: none the window wasn't given. Nothing is sent when
    /// every entry shown is read.
    fn mark_shown_read(mut self: Pin<&mut Self>) {
        let unread: Vec<usize> = self.rows.iter().enumerate().filter(|(_, e)| !e.read).map(|(at, _)| at).collect();
        if unread.is_empty() {
            return;
        }
        let ids: Vec<InboxEntryId> = unread.iter().filter_map(|&at| self.rows.get(at)).map(|e| e.id).collect();
        for &at in &unread {
            if let Some(entry) = self.as_mut().rust_mut().rows.get_mut(at) {
                entry.read = true;
            }
            self.as_mut().row_changed(at);
        }
        let left = self.unread.saturating_sub(qt_int(unread.len()));
        self.as_mut().set_unread_count(left);
        app::get().inbox().mark_read(ids);
    }

    /// The panel is `open` or not, in a window that is `active` or not: the inbox reads the ledgers' counts while it is
    /// open, and what is shown is read while it is open in an active window.
    pub fn set_viewing(mut self: Pin<&mut Self>, open: bool, active: bool) {
        if self.viewing != open {
            self.as_mut().rust_mut().viewing = open;
            // The marks the inbox opens with stay while it is open (opening marks it read: what was new stays so).
            if !open {
                keep_seen(&self.rows, true);
                // A warning raised while the inbox was open is in its list, and read by it: the toast it left behind
                // is dismissed too, rather than outliving the panel.
                if Level::from_code(self.toast_level) >= Level::Warning {
                    self.as_mut().dismiss_toast();
                }
            }
            app::get().inbox().set_viewing(open);
        }
        self.as_mut().rust_mut().marking = open && active;
        if self.marking {
            self.mark_shown_read();
        }
    }

    /// Dismisses the entry at `row`, as it was displayed.
    pub fn dismiss(mut self: Pin<&mut Self>, row: i32) {
        let Some(at) = usize::try_from(row).ok().filter(|&at| at < self.rows.len()) else { return };
        let root = QModelIndex::default();
        self.as_mut().begin_remove_rows(&root, row, row);
        let entry = self.as_mut().rust_mut().rows.remove(at);
        self.as_mut().end_remove_rows();
        if !entry.read {
            let unread = self.unread.saturating_sub(1);
            self.as_mut().set_unread_count(unread);
        }
        let passes = passes_of(&self.rows);
        self.as_mut().set_passes_shown(passes);
        // The toast was this notice's: it goes with it.
        if is_toast_of(&entry.notice) {
            self.as_mut().dismiss_toast();
        }
        self.as_mut().refresh_selection();
        let seq = app::get().inbox().dismiss(entry.id);
        remember_dismissed(&[entry.id], seq);
    }

    /// "Clear all": every kept entry the inbox lists goes, not only the rows shown: the inbox clears by its filter, so the
    /// entries past the rows shown (up to the kept ones) do not come back in the listing after it. The rows shown are
    /// remembered as dismissed until a listing reflects the write (`remember_dismissed`).
    pub fn dismiss_all(mut self: Pin<&mut Self>) {
        let ids: Vec<InboxEntryId> = self.rows.iter().map(|e| e.id).collect();
        let unread = self.unread.saturating_sub(qt_int(self.rows.iter().filter(|e| !e.read).count()));
        if self.rows.iter().any(|e| is_toast_of(&e.notice)) {
            self.as_mut().dismiss_toast();
        }
        self.as_mut().begin_reset_model();
        self.as_mut().rust_mut().rows.clear();
        self.as_mut().end_reset_model();
        self.as_mut().set_unread_count(unread);
        self.as_mut().set_passes_shown(0);
        self.as_mut().refresh_selection();
        let seq = app::get().inbox().clear_all();
        remember_dismissed(&ids, seq);
    }

    /// Select the entry at `row` (none for a row past the list). Its details are what the panel shows.
    pub fn select(mut self: Pin<&mut Self>, row: i32) {
        let key = usize::try_from(row)
            .ok()
            .and_then(|at| self.rows.get(at))
            .map_or_else(QString::default, |entry| QString::from(&key_of(entry.id)));
        self.as_mut().rust_mut().selected_key = key;
        self.as_mut().selected_key_changed();
        self.as_mut().refresh_selection();
    }

    /// Clear the selection, and close its details.
    pub fn unselect(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().selected_key = QString::default();
        self.as_mut().rust_mut().details_open = false;
        self.as_mut().selected_key_changed();
        self.as_mut().details_open_changed();
        self.as_mut().refresh_selection();
    }

    /// Open or close the selected entry's details.
    pub fn set_details_open(mut self: Pin<&mut Self>, open: bool) {
        if self.details_open != open {
            self.as_mut().rust_mut().details_open = open;
            self.as_mut().details_open_changed();
            self.as_mut().refresh_selection();
        }
    }

    /// Dismiss the selected entry, which clears the selection.
    pub fn dismiss_selected(mut self: Pin<&mut Self>) {
        let row = self.selected_row;
        if row < 0 {
            return;
        }
        self.as_mut().unselect();
        self.as_mut().dismiss(row);
        // The notice that takes the dismissed one's place is selected, or the last one (D7: Space dismisses one after another).
        // Its details stay closed, as the dismissal closed them.
        if let Some(next) = row_after_dismiss(row, self.rows.len()) {
            self.as_mut().select(next);
        }
    }

    /// Try the selected entry's failed files again, when it can be retried.
    pub fn retry_selected(&self) {
        if self.selected_row >= 0 && self.selected_can_retry {
            self.retry(self.selected_row);
        }
    }

    /// The selection as the panel reads it. It is held by key, so it follows its entry as the rows move, and it is
    /// dropped, with its details, when the entry is gone. Then the failed files of a ledger are asked for, while its
    /// details are open, once per entry and newest failure.
    fn refresh_selection(mut self: Pin<&mut Self>) {
        let key = self.selected_key.to_string();
        let row = if key.is_empty() { None } else { self.rows.iter().position(|e| key_of(e.id) == key) };
        if row.is_none() && !key.is_empty() {
            self.as_mut().rust_mut().selected_key = QString::default();
            self.as_mut().rust_mut().details_open = false;
            self.as_mut().selected_key_changed();
            self.as_mut().details_open_changed();
        }
        let shown = match row.and_then(|at| self.rows.get(at).map(|entry| (at, entry))) {
            Some((at, entry)) => {
                let places = app::places();
                let notice = &entry.notice;
                let serial = match entry.id {
                    InboxEntryId::Ledger { seen, .. } => pg_model::num::signed(seen),
                    InboxEntryId::Row { .. } => 0.0,
                };
                (
                    qt_int(at),
                    QString::from(&pg_wording::render(&Message::NoticeBody {
                        notice: notice.clone(),
                        places,
                        plain: false,
                    })),
                    kind_code(ledger_kind(entry.id)),
                    serial,
                    notice.actions().contains(&Action::Retry),
                    notice.actions().contains(&Action::ShowFailedFiles),
                    // The ledger's rows in all: a file cleared that is not the newest changes it, and the list is read again.
                    entry.counts.as_ref().map_or(0.0, |c| i64::try_from(c.total).map_or(0.0, pg_model::num::signed)),
                )
            }
            None => (-1, QString::default(), -1, 0.0, false, false, 0.0),
        };
        let (row_index, text, pass, serial, retry, files, count) = shown;
        self.as_mut().rust_mut().selected_count = count;
        self.as_mut().selected_count_changed();
        self.as_mut().rust_mut().selected_row = row_index;
        self.as_mut().selected_row_changed();
        self.as_mut().rust_mut().selected_text = text;
        self.as_mut().selected_text_changed();
        // The details' header: the title, where it comes from, its level and when it was last posted (-1 and 0 for none).
        let header = match row.and_then(|at| self.rows.get(at)) {
            Some(entry) => {
                let notice = &entry.notice;
                (
                    QString::from(&pg_wording::render(&Message::NoticeTitle {
                        notice: notice.clone(),
                        places: app::places(),
                        plain: false,
                    })),
                    QString::from(&pg_wording::render(&Message::SourceLabel { source: notice.source() })),
                    notice.level().code(),
                    pg_model::num::signed(entry.updated),
                )
            }
            None => (QString::default(), QString::default(), -1, 0.0),
        };
        self.as_mut().rust_mut().selected_title = header.0;
        self.as_mut().selected_title_changed();
        self.as_mut().rust_mut().selected_source = header.1;
        self.as_mut().selected_source_changed();
        self.as_mut().rust_mut().selected_level = header.2;
        self.as_mut().selected_level_changed();
        self.as_mut().rust_mut().selected_updated = header.3;
        self.as_mut().selected_updated_changed();
        self.as_mut().rust_mut().selected_pass = pass;
        self.as_mut().selected_pass_changed();
        self.as_mut().rust_mut().selected_serial = serial;
        self.as_mut().selected_serial_changed();
        self.as_mut().rust_mut().selected_can_retry = retry;
        self.as_mut().selected_can_retry_changed();
        self.as_mut().rust_mut().selected_can_show_files = files;
        self.as_mut().selected_can_show_files_changed();
        self.as_mut().maybe_request_files();
    }

    /// The failed files of the selected ledger are to be listed while its details are open: once per entry and newest
    /// failure (`filesRequested`), so the list is read again only when what it is of changes.
    fn maybe_request_files(mut self: Pin<&mut Self>) {
        let pass = if self.details_open && self.selected_row >= 0 { self.selected_pass } else { -1 };
        let key = if pass >= 0 { self.selected_key.to_string() } else { String::new() };
        let serial = self.selected_serial;
        let count = self.selected_count;
        let (requested_key, requested_serial, requested_count) = self.requested.clone();
        if key == requested_key.to_string()
            && (key.is_empty()
                || (serial.to_bits() == requested_serial.to_bits() && count.to_bits() == requested_count.to_bits()))
        {
            return;
        }
        self.as_mut().rust_mut().requested = (QString::from(&key), serial, count);
        self.as_mut().files_requested(pass);
    }

    /// Put the entry at `row` on the clipboard: at once for a kept notice; for a ledger, once its files (or folders) are
    /// read off the window's thread.
    pub fn copy(mut self: Pin<&mut Self>, row: i32) {
        let Some((notice, ledger)) = usize::try_from(row)
            .ok()
            .and_then(|row| self.rows.get(row))
            .map(|entry| (entry.notice.clone(), ledger_kind(entry.id)))
        else {
            return;
        };
        let places = app::places();
        // This copy is the latest asked for: a ledger copy still reading does not write the clipboard after it.
        let seq = COPY_SEQ.with(|seq| {
            seq.set(seq.get() + 1);
            seq.get()
        });
        let Some(kind) = ledger else {
            pg_desktop_shared::bridges::clipboard::ffi::copy_text(&QString::from(&copy_words(&notice, &places, None)));
            self.as_mut().set_copying(false);
            self.as_mut().copied();
            return;
        };
        // Waited for until the read is written (`copying`): the button is busy, and a paste is not taken for this copy.
        self.as_mut().set_copying(true);
        let notices = self.qt_thread();
        app::session().copy_details(kind, COPIED_FILES, seen_at_open(kind), move |read| {
            // The items read, with how many the ledger holds in all (the copy says when it is cut short).
            let items = match read {
                Ok(failed) => Ok((failed.items, failed.counts.total)),
                Err(e) => {
                    tracing::warn!("the failed files to copy couldn't be read: {e:#}");
                    Err(pg_model::notice::error_text(&e))
                }
            };
            // On the Qt thread, which the clipboard and the inbox's notices are.
            pg_desktop_core::pump::deliver(&notices, move |mut notices| {
                let items = match items {
                    Ok(items) => Some(items),
                    Err(error) => {
                        // The copy holds the headline alone: the user is told why it is not the whole entry.
                        app::post(Notice::ListingFailed { error });
                        None
                    }
                };
                // A copy asked for after this one writes the clipboard (and ends the wait) itself.
                if COPY_SEQ.with(Cell::get) == seq {
                    let read = items.as_ref().map(|(items, total)| (items, *total));
                    let words = copy_words(&notice, &places, read);
                    pg_desktop_shared::bridges::clipboard::ffi::copy_text(&QString::from(&words));
                    notices.as_mut().set_copying(false);
                    notices.copied();
                }
            });
        });
    }

    /// The row of the entry with `key` (the `key` role), -1 when the inbox lists none.
    pub fn row_of_key(&self, key: &QString) -> i32 {
        let key = key.to_string();
        self.rows.iter().position(|e| key_of(e.id) == key).map_or(-1, qt_int)
    }

    /// The key of a ledger's entry (a `pass` code), "" for a code that names none.
    pub fn pass_key(&self, pass: i32) -> QString {
        kind_of(pass).map_or_else(QString::default, |kind| QString::from(&ledger_key(kind)))
    }

    /// The `pass` code of a ledger's code (`thumbs`, `borders`, `import`, `scan-folders`: `--inbox-expand`), -1 for none.
    pub fn pass_of_code(&self, code: &QString) -> i32 {
        kind_code(LedgerKind::from_key(&code.to_string()))
    }

    /// Try the failed files of the entry at `row` again (a pass's ledger with Retry): one command of the inbox's writer,
    /// which then wakes the job to make them. The entry stays until the listing after it says what still fails.
    pub fn retry(&self, row: i32) {
        let Some(entry) = usize::try_from(row).ok().and_then(|row| self.rows.get(row)) else { return };
        let (Some(LedgerKind::File(pass)), true) =
            (ledger_kind(entry.id), entry.notice.actions().contains(&Action::Retry))
        else {
            return;
        };
        app::get().inbox().retry(pass, Box::new(|| app::get().library().wake_job()));
    }

    /// Takes the toast down.
    pub fn dismiss_toast(self: Pin<&mut Self>) {
        TOAST_NOTICE.with_borrow_mut(|toast| *toast = None);
        if !self.toast.is_empty() {
            self.set_toast_shown(QString::default(), 0);
        }
    }

    /// The clipboard was written: a toast says so. It is the window's own (`Notice::Copied`), not an entry of the inbox.
    fn copied(mut self: Pin<&mut Self>) {
        let notice = Notice::Copied;
        let words =
            pg_wording::render(&Message::NoticeTitle { notice: notice.clone(), places: app::places(), plain: false });
        TOAST_NOTICE.with_borrow_mut(|toast| *toast = None);
        self.as_mut().set_toast_shown(QString::from(&words), notice.level().code());
    }

    /// Looks for what another process changed in the inbox (the window was activated, or a pass wrote ledger rows).
    pub fn poke(&self) {
        app::get().inbox().check_now();
    }
}

#[cfg(test)]
mod tests {
    use pg_model::ids::{FileId, RootId};
    use pg_model::ledger::{FailedFile, FailedFolder, FolderFailure};
    use pg_model::location::Location;
    use pg_model::notice::{FilePass, LedgerCounts};
    use pg_model::rules::PathRules;
    use pg_platform::mounts::{Mount, MountPoint, MountTable};

    use super::*;

    /// Two drives under the Windows rules: volume 1 mounted at `D:`, volume 2 at `E:`.
    fn drives() -> Places {
        let rules = PathRules::Windows;
        let mount = |volume: u64, at: &str| Mount {
            volume,
            label: String::new(),
            guid_path: String::new(),
            points: vec![MountPoint::whole(rules.parse(at).unwrap())],
        };
        Places::new(std::sync::Arc::new(MountTable::new(rules, vec![mount(1, "D:"), mount(2, "E:")])))
    }

    /// The location a path on [`drives`] names.
    fn at(text: &str) -> Location {
        let volume = if text.starts_with('E') { 2 } else { 1 };
        Location::new(volume, PathRules::Windows.parse(text).unwrap().parts)
    }

    fn entry(id: InboxEntryId, notice: Notice) -> InboxEntry {
        InboxEntry { id, notice, counts: None, created: 0, updated: 0, read: false, decode_error: None, seen_to: None }
    }

    /// What a ledger's list calls new: past the mark of the latest listing while the inbox is closed, and past the mark
    /// it opened with while it is open (opening marks it read, which moves the listed mark); a ledger that appears
    /// while it is open keeps its first.
    #[test]
    fn a_ledgers_new_rows_are_those_new_when_the_inbox_opened() {
        let ledger = |kind, seen_to| InboxEntry {
            seen_to: Some(seen_to),
            ..entry(InboxEntryId::Ledger { kind, seen: 0 }, Notice::ThumbsFailed { counts: None })
        };
        let thumbs = LedgerKind::File(FilePass::Thumbs);
        keep_seen(&[ledger(thumbs, 3)], true);
        keep_seen(&[ledger(thumbs, 5)], true);
        assert_eq!(seen_at_open(thumbs), Some(5), "closed: the latest listing's");
        // Open: the listing after the mark doesn't move it; a ledger new meanwhile is kept from its first listing.
        keep_seen(&[ledger(thumbs, 9), ledger(LedgerKind::ScanFolders, 2)], false);
        keep_seen(&[ledger(LedgerKind::ScanFolders, 7)], false);
        assert_eq!((seen_at_open(thumbs), seen_at_open(LedgerKind::ScanFolders)), (Some(5), Some(2)));
        // Closed again: the listing's.
        keep_seen(&[ledger(thumbs, 9)], true);
        assert_eq!((seen_at_open(thumbs), seen_at_open(LedgerKind::ScanFolders)), (Some(9), None));
    }

    /// A dismissed row hands its place to the notice that follows it, or to the last one; none is left when none is.
    #[test]
    fn a_dismissed_row_hands_its_place_to_the_next_notice() {
        assert_eq!(row_after_dismiss(2, 5), Some(2), "the next notice takes the row");
        assert_eq!(row_after_dismiss(4, 4), Some(3), "the last one, when the dismissed row was the last");
        assert_eq!(row_after_dismiss(0, 1), Some(0));
        assert_eq!(row_after_dismiss(0, 0), None, "no notice left: nothing selected");
    }

    /// An entry's key is its identity: a new revision of a row, a ledger listed up to a newer serial, keep it.
    #[test]
    fn a_key_names_the_entry_whatever_its_revision() {
        let row = |rev| InboxEntryId::Row { id: 4, uid: 9, rev };
        assert_eq!(key_of(row(1)), key_of(row(2)));
        assert_eq!(key_of(row(1)), "row:4:9");
        assert_ne!(key_of(row(1)), key_of(InboxEntryId::Row { id: 4, uid: 10, rev: 1 }), "a reused id is another row");
        let ledger = |seen| InboxEntryId::Ledger { kind: LedgerKind::ScanFolders, seen };
        assert_eq!(key_of(ledger(3)), key_of(ledger(30)));
        assert_eq!(key_of(ledger(3)), ledger_key(LedgerKind::ScanFolders));
        assert_eq!(key_of(ledger(3)), "ledger:scan-folders");
    }

    /// The status bar links a pass's "N failed" only to a ledger the inbox lists. An unreadable-files row names no ledger,
    /// so its pass gets no link.
    #[test]
    fn the_passes_are_the_ledgers_listed() {
        let thumbs = LedgerKind::File(FilePass::Thumbs);
        let row = |id| InboxEntryId::Row { id, uid: id, rev: 0 };
        let listed = [
            entry(InboxEntryId::Ledger { kind: thumbs, seen: 5 }, thumbs.notice(None)),
            entry(row(1), Notice::UnreadableFiles { pass: FilePass::Import, count: 2, drives: Vec::new() }),
            entry(row(2), Notice::RoundFailed { error: "x".into() }),
        ];
        assert_eq!(passes_of(&listed), 1 << kind_code(Some(thumbs)));
        assert_eq!(passes_of(&listed[1..]), 0);
        let folders = [entry(
            InboxEntryId::Ledger { kind: LedgerKind::ScanFolders, seen: 1 },
            Notice::ScanFoldersFailed { counts: Some(LedgerCounts { new: 1, earlier: 0 }) },
        )];
        assert_eq!(passes_of(&folders), 1 << 3);
    }

    /// Copy puts a ledger's files one a line, and its folders under the library folder that holds them.
    #[test]
    fn copy_lists_a_ledgers_files_and_its_folders_by_library_folder() {
        let places = drives();
        let notice = LedgerKind::File(FilePass::Thumbs).notice(None);
        let file = FailedFile {
            file_id: FileId::new(1),
            location: at(r"D:\p\a.jpg"),
            error: "not a JPEG".into(),
            retry: false,
            first_seen: 0,
            new: true,
        };
        let words = copy_words(&notice, &places, Some((&FailedItems::Files(vec![file]), 1)));
        let mut lines = words.lines();
        assert_eq!(lines.next(), Some(pg_wording::notice_line_plain(&notice, &places).as_str()));
        assert_eq!(lines.next(), Some(r"D:\p\a.jpg: not a JPEG"), "the file at its full path");
        assert_eq!(lines.next(), None);

        let folder = |root: i64, root_path: &str, path: &str| FailedFolder {
            root: RootId::new(root),
            root_location: at(root_path),
            location: at(path),
            failure: FolderFailure::Unreadable,
            error: "denied".into(),
            first_seen: 0,
            new: false,
        };
        let folders = vec![folder(1, r"D:\p", r"D:\p\x"), folder(1, r"D:\p", r"D:\p\y"), folder(2, r"E:\q", r"E:\q\z")];
        let notice = LedgerKind::ScanFolders.notice(None);
        let words = copy_words(&notice, &places, Some((&FailedItems::Folders(folders), 3)));
        let lines: Vec<&str> = words.lines().skip(1).collect();
        assert_eq!(
            lines,
            [
                r"In D:\p:",
                r"  D:\p\x: it couldn't be read (denied)",
                r"  D:\p\y: it couldn't be read (denied)",
                r"In E:\q:",
                r"  E:\q\z: it couldn't be read (denied)",
            ]
        );
        // A kept notice, or a ledger whose read failed: the notice alone.
        assert_eq!(copy_words(&notice, &places, None), pg_wording::notice_line_plain(&notice, &places));
    }

    /// A read that holds fewer than the ledger does ends with the "newest N of M" line; a whole one has none.
    #[test]
    fn a_cut_short_copy_says_how_much_of_the_ledger_it_has() {
        let places = drives();
        let notice = LedgerKind::File(FilePass::Thumbs).notice(None);
        let file = FailedFile {
            file_id: FileId::new(1),
            location: at(r"D:\p\a.jpg"),
            error: "not a JPEG".into(),
            retry: false,
            first_seen: 0,
            new: true,
        };
        let items = FailedItems::Files(vec![file]);
        let cut = copy_words(&notice, &places, Some((&items, 3)));
        let last = cut.lines().last().unwrap();
        assert_eq!(last, pg_wording::notice_line_plain(&Notice::CopyTruncated { shown: 1, total: 3 }, &places));
        assert_eq!(copy_words(&notice, &places, Some((&items, 1))).lines().count(), 2);
    }
}
