//! A list is asked for (`open_listing`). One that replaces the list shown comes in parts (`parts`); the list shown, read again, is
//! put in whole, as what changed (`refresh`). Both are read in parts off the window's thread (`Session::grid_parts`), and a
//! newer one cuts the older one short.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use pg_app::{GridStep, ReadError};
use pg_desktop_core::{app, pump};
use pg_model::grid::Entry;
use pg_model::ids::FileId;
use pg_model::notice::{ERROR_CAP, Notice, Op, error_text, tidy};
use pg_model::query::SortKey;
use pg_model::view::Listing;

use super::{qobject, workers};

/// A step of the list's read as the window takes it: its failure is said already.
pub(super) type Step = Result<GridStep, ()>;

/// Says how the read of the list that `label` leads has ended. A part is passed on as it is.
pub(super) fn said(label: &str, step: Result<GridStep, ReadError>) -> Step {
    match step {
        Ok(part @ GridStep::Part(_)) => Ok(part),
        end => app::observe_result(Op::Listing, end.map_err(pg_app::Error::from), |e| Notice::ListingFailed {
            error: tidy(&format!("{label}{}", pg_model::error::chain(e)), ERROR_CAP),
        })
        .map_err(|_| ()),
    }
}

impl qobject::GalleryModel {
    /// Show the files of `listing` (a merged folder, with or without its subfolders, that pass its query, in its order). With
    /// `keep` (the same listing, refreshed), the selection and the photo at the view's top stay; otherwise the selection is
    /// cleared. `generation` is the controller's for this list (`Command::OpenList`): the grid shows it only while it is the
    /// newest asked for, and once it is shown the window reports it back (`APPLIED`, `Shell::list_shown`).
    pub fn open_listing(mut self: Pin<&mut Self>, listing: Listing, keep: bool, generation: u64) {
        let loading = self.loading;
        let (held, cut) = {
            let mut this = self.as_mut().rust_mut();
            this.grid.set_hides_rejected(listing.query.hides_rejected());
            (this.grid.request(keep, loading, generation), this.incoming.take())
        };
        if held.is_some() {
            workers::let_go(held);
        }
        if let Some(cut) = cut {
            // The photos shown of a list that is cut short stay until the one asked for now is put in. If that one can't be
            // read, they are part of a list.
            if cut.begun() {
                self.as_mut().set_list_incomplete(true);
            }
            workers::let_go(cut);
        }
        self.as_mut().set_holding(false);
        self.as_mut().set_loading(true);
        self.as_mut().set_list_growing(false);
        let refreshes = self.grid.refreshes();
        self.as_mut().set_list_replacing(!refreshes);
        self.as_mut().set_list_sorting(listing.sort.key != SortKey::Name);
        self.as_mut().set_list_progress(-1);
        // The folder's name leads the failure, unless the folder has none (all folders): then the error stands alone.
        let shown = pg_platform::native::PATH_RULES.display_merged(&listing.folder);
        let label = if shown.is_empty() { String::new() } else { format!("{shown}: ") };
        if refreshes {
            self.refresh_listing(listing, generation, label);
        } else {
            self.stream_listing(listing, label);
        }
    }

    /// Reads the entries of `files` as the catalog has them now, on the point lane, which a list that loads does not hold up,
    /// and hands them to `then` on the window's thread. A file that can't be read is left out, and the inbox says why.
    pub(super) fn read_entries(
        &self,
        files: Vec<FileId>,
        then: impl FnOnce(Pin<&mut Self>, Vec<Entry>) + Send + 'static,
    ) {
        let model = self.qt_thread();
        app::get().point().entries(files, move |read| {
            let failed = |e: &pg_app::Error| app::post(Notice::ReloadFailed { error: error_text(e) });
            let files = read.unwrap_or_else(|e| {
                failed(&e);
                Vec::new()
            });
            let fresh: Vec<Entry> = files
                .into_iter()
                .flat_map(|(_, entries)| {
                    entries.unwrap_or_else(|e| {
                        failed(&e);
                        Vec::new()
                    })
                })
                .collect();
            pump::deliver(&model, move |model| then(model, fresh));
        });
    }

    /// The viewer is closed, and the window's select of the photo it was on is carried out (`viewer_closed`): what waited for
    /// that is put in.
    pub(super) fn viewer_left(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().viewer_closing = false;
        self.as_mut().release_refresh();
        self.resume_parts();
    }

    /// Whether a list that takes the place of the one shown waits: the viewer is open, or the window's select of the photo it
    /// closed on is still on its way. That select names an item of the list shown.
    pub(super) fn under_viewer(&self) -> bool {
        self.viewing >= 0 || self.viewer_closing
    }
}
