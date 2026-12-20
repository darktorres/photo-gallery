//! The list shown, read again: it is put together beside the list shown, from its chunks where they are the same, and a worker
//! makes it ready (its rows, what changed, where the selection goes). The window only puts it in. What the window did meanwhile
//! (an edit, a layout, another selection) is brought into it first, by the worker again (`Grid::arrive`).

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use pg_app::GridStep;
use pg_client::chunks::Chunks;
use pg_client::grid::{Arrival, Coming, Edit};
use pg_client::refresh::{Refresh, Sharer};
use pg_desktop_core::rows::{qt_int, row_of, to_row};
use pg_desktop_core::{app, pump};
use pg_model::grid::{Entry, GridSplit};
use pg_model::ids::FileId;
use pg_model::view::Listing;

use super::listing::said;
use super::{qobject, refresh_shown, workers};

/// Nothing of a refresh is shown before its end, so its parts are all of one size.
const SPLIT: GridSplit = GridSplit { first: 5000, rest: 5000 };

impl qobject::GalleryModel {
    /// Asks for the list shown again.
    pub(super) fn refresh_listing(&self, listing: Listing, generation: u64, label: String) {
        let shown = self.grid.items().clone();
        let mut sharer = None;
        let mut hidden = 0;
        let model = self.qt_thread();
        let Listing { folder, recursive, sort, query } = listing;
        app::session().grid_parts(folder, recursive, query, sort, SPLIT, move |step| match said(&label, step) {
            Ok(GridStep::Part(part)) => {
                hidden = part.totals.map_or(hidden, |t| t.hidden);
                sharer.get_or_insert_with(|| Sharer::new(&shown)).part(part.entries);
            }
            Ok(GridStep::Done) => {
                let items = sharer.take().map(Sharer::finish).unwrap_or_default();
                pump::deliver(&model, move |model| model.refresh_read(generation, items, hidden));
            }
            Err(()) => pump::deliver(&model, move |model| model.refresh_failed(generation)),
        });
    }

    /// The list is read: a worker makes it ready for what the window shows now.
    fn refresh_read(self: Pin<&mut Self>, generation: u64, items: Chunks<Entry>, hidden: usize) {
        if generation != self.grid.generation() {
            return workers::let_go(items);
        }
        let (shown, size, current) = (self.grid.shown().clone(), self.grid.wanted(), row_of(self.current));
        let model = self.qt_thread();
        workers::refresh(move || {
            let refresh = Refresh::new(&shown, items, size, current);
            drop(shown);
            let coming = Box::new(Coming::new(generation, refresh, hidden));
            pump::deliver(&model, move |model| model.refresh_made(coming));
        });
    }

    /// A refresh is ready. It is put in when it was made for what the window shows; it waits for the viewer to close; and it goes
    /// back to the worker when the window went on meanwhile.
    fn refresh_made(mut self: Pin<&mut Self>, coming: Box<Coming>) {
        let (under_viewer, current) = (self.under_viewer(), row_of(self.current));
        // What was read of a file with a turn on its way lacks the turn.
        let pressed: Vec<FileId> = self.turn_counts.keys().copied().collect();
        match self.as_mut().rust_mut().grid.arrive(coming, under_viewer, current, pressed) {
            Arrival::Stale(old) => workers::let_go(old),
            Arrival::Held => self.set_holding(true),
            Arrival::Late(coming, files) if files.is_empty() => self.bring_up(coming, Vec::new()),
            Arrival::Late(coming, files) => self.read_entries(files, move |mut model, fresh| {
                let fresh = model.as_mut().rust_mut().settle_turns(fresh, |_| None);
                model.bring_up(coming, fresh);
            }),
            Arrival::Ready(coming, late) => self.put_refresh(*coming, late),
        }
    }

    /// The refresh that waited for the viewer to close.
    pub(super) fn release_refresh(mut self: Pin<&mut Self>) {
        if let Some(coming) = self.as_mut().rust_mut().grid.release_held() {
            self.as_mut().set_holding(false);
            self.refresh_made(coming);
        }
    }

    /// Brings a refresh that came too late up to what the window shows now, on the worker; `fresh` are its edited files, read
    /// again.
    fn bring_up(&self, mut coming: Box<Coming>, fresh: Vec<Entry>) {
        let (shown, size, current) = (self.grid.shown().clone(), self.grid.wanted(), row_of(self.current));
        let hides = self.grid.hides_rejected();
        let model = self.qt_thread();
        workers::refresh(move || {
            coming.catch_up(&shown, &fresh, hides, size, current);
            drop(shown);
            pump::deliver(&model, move |model| model.refresh_made(coming));
        });
    }

    /// Puts a refresh in. The files `late` are behind what the window showed, so they are read again afterwards.
    fn put_refresh(mut self: Pin<&mut Self>, coming: Coming, late: Vec<FileId>) {
        let (generation, hidden, selection) = (coming.generation(), coming.hidden(), to_row(coming.selection()));
        // The window names the photo that keeps its place, if it is not the selected one (`anchor`).
        self.as_mut().about_to_load();
        let top = row_of(self.anchor).and_then(|item| self.grid.top_in(&coming, item));
        let plan = self.grid.plan_refresh(coming);
        self.as_mut().show(plan);
        {
            let mut this = self.as_mut().rust_mut();
            this.drop_settled(|_| true);
            this.forget_details();
            this.looked.clear();
        }
        super::APPLIED.with(|applied| applied.set(Some(generation)));
        refresh_shown(self.grid.len());
        let count = qt_int(self.grid.len());
        self.as_mut().set_count(count);
        self.as_mut().set_hidden(qt_int(hidden));
        self.as_mut().set_listing_failed(false);
        self.as_mut().set_list_incomplete(false);
        self.as_mut().list_read();
        // The selection stays with its photo. If that one left the list (rated out of "Unrated"), it goes to the nearest one
        // still listed.
        self.as_mut().set_current_item(selection);
        self.as_mut().set_anchor(-1);
        self.as_mut().bump_revision();
        pg_trace::pg_stage_list_shown();
        self.as_mut().loaded(to_row(top));
        // The window was resized meanwhile.
        self.as_mut().lay_out_soon();
        if !late.is_empty() {
            self.read_late(late);
        }
    }

    /// Reads files again that were edited faster than a refresh could be brought up to date, and shows them as they are. An edit
    /// made meanwhile may be newer than the read, so they are then read once more.
    fn read_late(&self, files: Vec<FileId>) {
        let revision = self.grid.revision();
        self.read_entries(files.clone(), move |mut model, fresh| {
            if model.grid.revision() != revision {
                return model.read_late(files);
            }
            let fresh = model.as_mut().rust_mut().settle_turns(fresh, |_| None);
            for now in fresh {
                model.as_mut().edit_shown(now.id, None, Edit::Read(now));
            }
            model.as_mut().rust_mut().drop_settled(|file| files.contains(&file));
        });
    }

    /// The list shown could not be read again: it stays as it is, with its mark if it is part of one. Its hidden count is of the
    /// hide it was read under, so it goes when the hide is another now.
    fn refresh_failed(mut self: Pin<&mut Self>, generation: u64) {
        if generation != self.grid.generation() {
            return;
        }
        super::APPLIED.with(|applied| applied.set(Some(generation)));
        refresh_shown(self.grid.len());
        if !self.grid.keeps_hidden() {
            self.as_mut().set_hidden(0);
        }
        self.as_mut().set_listing_failed(true);
        self.as_mut().list_read();
        self.list_ended();
    }
}
