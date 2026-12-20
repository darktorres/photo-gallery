//! The grid model: the files of the open folder, laid out in justified rows (`pg_client::layout`). QML sees one
//! list row per layout row (virtualized by ListView) and asks for each item's file id and size by index. The
//! model holds a compact entry per file (`pg_model::grid::Entry`); a file's path and size are read when it is shown
//! (`GalleryRust::read_details`, on the reader), for the selection and the viewer's file.
//!
//! The files are listed off the GUI thread (the app's catalog reader): the controller's `OpenList` command asks (the
//! listing says what). Another list comes in parts (`partShown`, and `listEnded` after the last), and the list shown, read
//! again, comes whole (`loaded`).
//! So that nothing is renumbered under the user, the model keeps the items QML holds: the selection (`current`)
//! moves with its file when the list is refreshed, and while the viewer is open (`viewing`) a list that would take the place
//! of the one shown waits for it to close. A rating or a turn made while a list was on its way is read again into it.
//!
//! The bridge and the registry (`post`) are here; the model's methods are in its children: `model` (the rows Qt reads
//! and the values the views follow), `listing`, `parts` and `refresh` (a list asked for, in parts, or read again; `incoming`
//! holds a list on its way in parts, as the backing struct keeps it), `rows`
//! (every change of the rows, the layouts and the edits shown), `items` (what it says of one item), `edits` and `nav`, over
//! the roles (`roles`), the workers' threads (`workers`) and the backing struct
//! ([`GalleryRust`](crate::bridges::gallery_state::GalleryRust)).

mod edits;
#[cfg(test)]
pub(crate) mod fixtures;
pub(crate) mod incoming;
mod items;
mod listing;
mod model;
mod nav;
mod parts;
mod refresh;
mod roles;
mod rows;
mod workers;
use crate::bridges::gallery_bridge::qobject;

use core::pin::Pin;
use std::cell::{Cell, RefCell};
use std::sync::Arc;

use crate::bridges::gallery_state::DetailsDelivery;
use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use pg_client::revision::Ticket;
use pg_desktop_core::fit::{self, FitOutcome};
use pg_desktop_core::pump;
use pg_model::details::Details;
use pg_model::ids::FileId;
use pg_span::Counts;

thread_local! {
    /// The model's thread handle, kept at `register`. Only the GUI thread touches it.
    static MODEL: RefCell<Option<CxxQtThread<qobject::GalleryModel>>> = const { RefCell::new(None) };
    /// The window's refresh in progress (`ui.refresh`): begun where the window asks for its files and tree again, and
    /// closed when the refreshed list is shown (`refresh_shown`). Only the GUI thread touches it.
    static REFRESH: RefCell<Option<tracing::Span>> = const { RefCell::new(None) };
    /// The generation (`Command::OpenList`'s) of the list the model put in last, `None` before any: written as the list's
    /// first part, or a refresh, is put in (or a refresh failed, and the list shown stays), and read by `Shell::list_grew` and
    /// `Shell::list_shown` on the same thread, since the shell reaches the model only through `post`, queued. The one
    /// record of what is applied.
    pub static APPLIED: Cell<Option<u64>> = const { Cell::new(None) };
    /// The file the window shows (the viewer's, while it is open, else the selection's), as the model last set it:
    /// written where either changes (`publish_shown`), read where the session's last file is saved (`shown_file`).
    static SHOWN: Cell<Option<FileId>> = const { Cell::new(None) };
}

/// The generation of the list the grid shows now ([`APPLIED`]); `None` before any was shown.
pub fn applied() -> Option<u64> {
    APPLIED.with(Cell::get)
}

/// The file the window shows now, `None` for none (`SHOWN`).
pub fn shown_file() -> Option<FileId> {
    SHOWN.with(Cell::get)
}

/// Begins a refresh of the window's files and folder tree, for `reason` (`scanned`, `reload`): one `ui.refresh` span, which
/// `refresh_shown` closes when the list it asks for is shown. A refresh begun while one is open replaces it, and the
/// one replaced is closed here.
pub fn refresh_begun(reason: &'static str) {
    let span = pg_span::pg_span!(tracing::Level::INFO, "ui.refresh", reason = reason);
    let replaced = REFRESH.with(|refresh| refresh.replace(Some(span)));
    drop(replaced);
}

/// A list of `items` files is shown: if it is the one a refresh asked for, the refresh ends with its count.
pub(super) fn refresh_shown(items: usize) {
    let Some(span) = REFRESH.with(|refresh| refresh.take()) else { return };
    span.items(u64::try_from(items).unwrap_or(u64::MAX));
}

/// Record the file the window shows, from the model (`GalleryModel::refresh_derived` and `refresh_viewed`).
pub(super) fn publish_shown(file: Option<FileId>) {
    SHOWN.with(|shown| shown.set(file));
}

/// Carry out `run` on the grid model, after the events already queued to it: the controller's model commands (rate,
/// turn, list, border marks) and the thumbnail height come through here, and only the window's thread makes them. The
/// model registers itself when Qt makes it (`Initialize`), before the window sends it anything. A reply from another
/// thread goes to the Qt thread directly (`pump::deliver`), not through here. So a `post` with no model, or from another
/// thread, is a bug: it is logged at error, with the thread's name, and dropped. The dispatch is named by `post`'s
/// caller, not by this function.
#[track_caller]
pub fn post(run: impl FnOnce(Pin<&mut qobject::GalleryModel>) + Send + 'static) {
    let call = std::panic::Location::caller();
    MODEL.with(|model| match model.borrow().as_ref() {
        Some(thread) => pg_desktop_core::pump::deliver_from(call, thread, run),
        None => tracing::error!(
            thread = ?std::thread::current().name(),
            "a command reached the grid model off the window's thread, or before it was made; it wasn't carried out"
        ),
    });
}

impl cxx_qt::Initialize for qobject::GalleryModel {
    /// Make this model the one the window's commands are carried out on (`post`), the one a details read's answer is
    /// delivered to, and the one the viewer's fit outcomes are delivered to. Qt calls this when the model is made.
    fn initialize(mut self: Pin<&mut Self>) {
        MODEL.with(|model| *model.borrow_mut() = Some(self.qt_thread()));
        // A details read's answer and a fit's outcome are made off the window's thread, so each is queued to the Qt thread
        // here (`pump::deliver`), not through `post`.
        let details_thread = self.qt_thread();
        let deliver: DetailsDelivery = Arc::new(move |ticket: Ticket, file: FileId, details: Option<Details>| {
            pump::deliver(&details_thread, move |model| model.details_read(ticket, file, details));
        });
        self.as_mut().rust_mut().details_delivery = Some(deliver);
        let fit_thread = self.qt_thread();
        fit::set_sink(Some(Arc::new(move |outcome: FitOutcome| {
            pump::deliver(&fit_thread, move |model| model.fit_outcome(outcome.file, outcome.code));
        })));
        // The volumes' legend follows the mount watch: read now, and again at each mount change (`volumes_changed`).
        self.as_mut().follow_volumes();
    }
}
