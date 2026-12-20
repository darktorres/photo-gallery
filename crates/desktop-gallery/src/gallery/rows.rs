//! Every change of the grid's rows as Qt is told of it: a plan is made, Qt hears of the rows that come or go around the moment it
//! is put in, and then of those that changed in place (`show`). Here too: the layouts at another size, and an edit of a file,
//! which shows at once on the item it was made on and on the file's other items when a worker has found them.

use core::pin::Pin;
use std::ops::Range;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QModelIndex};
use pg_client::changes::Shape;
use pg_client::grid::{Committed, Edit, Edited, Plan};
use pg_client::shown::{Relaid, Size};
use pg_desktop_core::pump;
use pg_desktop_core::rows::{qt_int, row_of};
use pg_model::ids::FileId;

use super::roles::{ROLE_COUNT, ROLE_FIRST, row_change_roles};
use super::{qobject, workers};

impl qobject::GalleryModel {
    /// Puts a change of the list in. A reset, an insert or a removal is made around the change of the rows, as Qt wants it; then
    /// each run of rows that changed in place is sent its changed roles. The others keep their delegates: ListView keeps the
    /// first row in view where it is through them, where a reset takes the view to the top and fills it there.
    pub(super) fn show(mut self: Pin<&mut Self>, plan: Plan) {
        let root = QModelIndex::default();
        let shape = plan.shape().clone();
        match &shape {
            Shape::Reset => self.as_mut().begin_reset_model(),
            Shape::Insert(rows) => self.as_mut().begin_insert_rows(&root, qt_int(rows.start), qt_int(rows.end) - 1),
            Shape::Remove(rows) => self.as_mut().begin_remove_rows(&root, qt_int(rows.start), qt_int(rows.end) - 1),
            Shape::Same => {}
        }
        let Committed { updates, renumbered, replaced } = self.as_mut().rust_mut().grid.commit(plan);
        match shape {
            Shape::Reset => self.as_mut().end_reset_model(),
            Shape::Insert(_) => self.as_mut().end_insert_rows(),
            Shape::Remove(_) => self.as_mut().end_remove_rows(),
            Shape::Same => {}
        }
        if !replaced.is_empty() {
            workers::let_go(replaced);
        }
        // A row's span or items, and its height, are signalled as they changed: a span or items change names the row's
        // values, one role each, the count last (`row_change_roles`).
        for update in updates {
            self.as_mut().rows_changed(update.rows, &row_change_roles(update.span || update.items, update.height));
        }
        // These rows hold the photos they held, at other numbers.
        self.rows_changed(renumbered, &[ROLE_FIRST, ROLE_COUNT]);
    }

    /// Signals that `roles` of these rows changed.
    pub(super) fn rows_changed(self: Pin<&mut Self>, rows: Range<usize>, roles: &[i32]) {
        if rows.is_empty() || roles.is_empty() {
            return;
        }
        let root = QModelIndex::default();
        let (top, bottom) = (self.index(qt_int(rows.start), 0, &root), self.index(qt_int(rows.end) - 1, 0, &root));
        self.data_changed(&top, &bottom, &QList::from(roles));
    }

    /// The grid is `width` wide and its rows `row_height` high from now on. A short list is laid out at once and a long one by a
    /// worker, the rows shown staying meanwhile. `aboutToLayOut` and `laidOut` are around the change of the rows, where the
    /// window holds the view. The cells are spaced by [`pg_client::layout::GAP`].
    pub fn relayout(mut self: Pin<&mut Self>, width: f64, row_height: f64) {
        if !(width.is_finite() && row_height.is_finite()) {
            tracing::warn!(width, row_height, "a grid size that is not a number is not laid out");
            return;
        }
        self.as_mut().rust_mut().grid.set_size(Size { width, row_height, spacing: pg_client::layout::GAP });
        self.as_mut().lay_out_soon();
        // The first part of a list waits for the grid's width.
        self.resume_parts();
    }

    /// Lays the list out, when its rows are not those of the size wanted or of the photos' shapes. One layout is made at a time,
    /// and each is put in: while a size slider moves, the newest is never ready, and nothing would show.
    pub(super) fn lay_out_soon(mut self: Pin<&mut Self>) {
        let Some((shown, size)) = self.as_mut().rust_mut().grid.layout_job() else { return };
        if shown.items().len() <= workers::AT_ONCE {
            let relaid = shown.relay(size);
            drop(shown);
            return self.laid(relaid);
        }
        let model = self.qt_thread();
        workers::lay_out(move || {
            let relaid = shown.relay(size);
            drop(shown);
            pump::deliver(&model, move |model| model.laid(relaid));
        });
    }

    /// A layout is made: it is put in, unless another list is shown by now.
    fn laid(mut self: Pin<&mut Self>, relaid: Relaid) {
        self.as_mut().rust_mut().grid.layout_done();
        if let Some(plan) = self.grid.plan_layout(relaid) {
            self.as_mut().about_to_lay_out();
            self.as_mut().show(plan);
            self.as_mut().laid_out();
        }
        // Another size is wanted by now, or a photo was turned.
        self.lay_out_soon();
    }

    /// An edit of a file. It shows at once on the items the window points at: the selected one, the viewer's, and `item`, the one
    /// the edit was asked for on. A worker looks for the file's others.
    pub(super) fn edit_shown(mut self: Pin<&mut Self>, file: FileId, item: Option<usize>, edit: Edit) {
        let at: Vec<usize> = [row_of(self.current), row_of(self.viewing), item].into_iter().flatten().collect();
        // A rating and a turn are in what was read of a file's details; the marks are not.
        if matches!(edit, Edit::Rated(_) | Edit::Pressed(_) | Edit::TakenBack(_) | Edit::Read(_)) {
            self.as_mut().rust_mut().forget_details();
        }
        let edited = self.as_mut().rust_mut().grid.edit(file, &at, edit);
        self.as_mut().show_edited(&edited);
        self.seek();
    }

    /// Looks for the items of the files edited since the last search, on a worker.
    fn seek(mut self: Pin<&mut Self>) {
        let Some(search) = self.as_mut().rust_mut().grid.search_job() else { return };
        let model = self.qt_thread();
        workers::search(move || {
            let items = workers::find(&search);
            pump::deliver(&model, move |mut model| {
                let edited = model.as_mut().rust_mut().grid.found(&search, &items);
                // The search holds a copy of the list.
                workers::let_go(search);
                model.as_mut().show_edited(&edited);
                model.as_mut().seek();
                if !model.grid.is_seeking() && core::mem::take(&mut model.as_mut().rust_mut().turns_wait) {
                    model.request_turned();
                }
            });
        });
    }

    /// Items changed in place: their rows are sent again, and a photo that changed its shape is laid out near it.
    pub(super) fn show_edited(mut self: Pin<&mut Self>, edited: &Edited) {
        if edited.items.is_empty() {
            return;
        }
        if edited.reshaped {
            for &item in &edited.items {
                if let Some(plan) = self.grid.plan_near(item) {
                    self.as_mut().show(plan);
                }
            }
            self.as_mut().lay_out_soon();
        } else {
            for row in self.grid.touch(&edited.items) {
                self.as_mut().rows_changed(row..row + 1, &row_change_roles(true, false));
            }
        }
        self.bump_revision();
    }
}
