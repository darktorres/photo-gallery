//! A list that comes in parts and takes the place of the one shown: the first part replaces it, and the others go after the last
//! photo. The reader's thread leaves the parts in one queue, and the window's thread takes them from it for a few milliseconds at
//! a time, however many wait, so that it goes on between them. The parts wait there while the scroll bar is held (a list that
//! grows under a held bar moves away from it), while the grid has no width yet, and, when the list is not begun, while the
//! viewer is open.

use core::pin::Pin;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cxx_qt::{CxxQtType, Threading};
use pg_app::GridStep;
use pg_client::stream::{Next, Stream};
use pg_desktop_core::rows::{qt_int, row_of, to_row};
use pg_desktop_core::{app, pump};
use pg_model::grid::{Entry, GridSplit, GridTotals};
use pg_model::ids::FileId;
use pg_model::view::Listing;

use super::listing::{Step, said};
use super::model::REACH;
use super::{qobject, refresh_shown, workers};
use crate::bridges::gallery_state::GalleryRust;

/// The first part is a screen of photos or two, so it comes at once. The others are the size a chunk of the list is kept in.
const SPLIT: GridSplit = GridSplit { first: 500, rest: 5000 };

/// How long one call takes parts before it lets the window go on.
const TAKE: Duration = Duration::from_millis(4);

/// What the reader's thread leaves for the window's.
#[derive(Default)]
struct Queue {
    steps: Mutex<VecDeque<Step>>,
    /// A call that takes the steps is on its way to the window's thread, so the next step needs none.
    asked: AtomicBool,
}

impl Queue {
    fn steps(&self) -> MutexGuard<'_, VecDeque<Step>> {
        self.steps.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A list on its way in parts.
pub(crate) struct Incoming {
    queue: Arc<Queue>,
    order: Stream,
    /// Its first part is shown.
    begun: bool,
    /// How many links are read so far.
    examined: usize,
    /// How many there are to read and what the filters hide, once that is known.
    totals: Option<GridTotals>,
    /// The rejects taken out of its parts, which the totals don't count.
    dropped: usize,
    /// The read is over, and whether it failed. Parts may still wait.
    ended: Option<bool>,
}

impl Incoming {
    fn new(hides_rejected: bool) -> Incoming {
        Incoming {
            queue: Arc::default(),
            order: Stream::new(hides_rejected),
            begun: false,
            examined: 0,
            totals: None,
            dropped: 0,
            ended: None,
        }
    }

    /// Whether its first part is shown.
    pub(super) fn begun(&self) -> bool {
        self.begun
    }

    /// Takes the reader's next step, if there is one, and says what the first waiting part needs.
    fn take(&mut self, step: Option<Step>) -> Next {
        match step {
            Some(Ok(GridStep::Part(part))) => {
                self.examined = part.examined;
                self.totals = part.totals.or(self.totals);
                // A part with nothing in it only says how far the read is, and the list before it stays.
                if !part.entries.is_empty() {
                    self.order.part(part.entries);
                }
            }
            Some(Ok(GridStep::Done)) => self.ended = Some(false),
            Some(Err(())) => self.ended = Some(true),
            None => {}
        }
        let next = self.order.advance();
        self.dropped += self.order.take_dropped();
        next
    }

    /// How much of the list is read, in hundredths, rounded down: 100 only at its end. `None` until its length is known.
    fn progress(&self) -> Option<usize> {
        let links = self.totals?.links;
        Some((self.examined.min(links) * 100).checked_div(links).unwrap_or(100))
    }

    /// How many photos the list has without a filter but the hide of the rejects. `None` until that is known.
    fn total(&self) -> Option<usize> {
        self.totals.map(|t| t.links.saturating_sub(t.hidden))
    }

    /// How many rejects the list hides, as far as that is known.
    fn hidden(&self) -> usize {
        self.totals.map_or(0, |t| t.hidden) + self.dropped
    }
}

/// How far a file was looked for in the list shown, and its first item there.
#[derive(Clone, Copy, Default)]
pub(crate) struct Looked {
    upto: usize,
    found: Option<usize>,
}

impl qobject::GalleryModel {
    /// Asks for a list that takes the place of the one shown.
    pub(super) fn stream_listing(mut self: Pin<&mut Self>, listing: Listing, label: String) {
        let incoming = Incoming::new(self.grid.hides_rejected());
        let queue = incoming.queue.clone();
        self.as_mut().rust_mut().incoming = Some(incoming);
        let model = self.qt_thread();
        let Listing { folder, recursive, sort, query } = listing;
        app::session().grid_parts(folder, recursive, query, sort, SPLIT, move |step| {
            queue.steps().push_back(said(&label, step));
            ask(&queue, &model);
        });
    }

    /// The scroll bar is held, or let go: the parts wait while it is.
    pub fn hold_parts(mut self: Pin<&mut Self>, hold: bool) {
        self.as_mut().rust_mut().parts_held = hold;
        self.resume_parts();
    }

    /// Takes the parts that waited, when what they waited for is over.
    pub(super) fn resume_parts(self: Pin<&mut Self>) {
        let Some(queue) = self.incoming.as_ref().map(|i| i.queue.clone()) else { return };
        self.take_parts(&queue);
    }

    /// Takes the steps in `queue`, for [`TAKE`] at most, and then asks for another call.
    fn take_parts(mut self: Pin<&mut Self>, queue: &Arc<Queue>) {
        queue.asked.store(false, Ordering::SeqCst);
        let began = Instant::now();
        loop {
            // Another list was asked for since, or this one ended.
            let Some(incoming) = self.incoming.as_ref().filter(|i| Arc::ptr_eq(&i.queue, queue)) else { return };
            let waits_for_viewer = !incoming.begun && self.under_viewer();
            self.as_mut().set_holding(waits_for_viewer);
            if waits_for_viewer || self.parts_held || !self.grid.wanted().has_room() {
                return;
            }
            let step = queue.steps().pop_front();
            let nothing_came = step.is_none();
            let (next, over) = {
                let mut this = self.as_mut().rust_mut();
                let Some(incoming) = this.incoming.as_mut() else { return };
                let next = incoming.take(step);
                (next, incoming.ended.filter(|_| incoming.order.is_empty()))
            };
            match next {
                Next::Show(entries) => self.as_mut().put_part(entries),
                Next::Read(files) => self.read_part_again(files, queue),
                Next::Wait => {
                    if let Some(failed) = over {
                        self.end_parts(failed);
                        return;
                    }
                    if nothing_came {
                        return;
                    }
                }
            }
            self.as_mut().say_progress();
            if began.elapsed() >= TAKE {
                ask(queue, &self.qt_thread());
                return;
            }
        }
    }

    /// Files of the first waiting part were edited since the list was asked for: they are read again for it.
    fn read_part_again(&self, files: Vec<FileId>, queue: &Arc<Queue>) {
        let queue = queue.clone();
        self.read_entries(files, move |mut model, fresh| {
            {
                let mut this = model.as_mut().rust_mut();
                if let Some(incoming) = this.incoming.as_mut().filter(|i| Arc::ptr_eq(&i.queue, &queue)) {
                    incoming.order.fresh(fresh);
                }
            }
            model.take_parts(&queue);
        });
    }

    /// Puts a part in: the first in place of the list shown, another after its last photo.
    fn put_part(mut self: Pin<&mut Self>, entries: Vec<Entry>) {
        let first = !self.incoming.as_ref().is_some_and(Incoming::begun);
        let entries = self.as_mut().rust_mut().settle_turns(entries, |_| None);
        let turned: Vec<FileId> =
            self.turn_counts.keys().copied().filter(|file| entries.iter().any(|e| e.id == *file)).collect();
        let edge = self.grid.len();
        if first {
            self.as_mut().about_to_load();
        }
        let plan = if first { self.grid.plan_first(entries) } else { self.grid.plan_part(entries) };
        self.as_mut().show(plan);
        self.as_mut().rust_mut().drop_settled(|file| turned.contains(&file));
        let count = qt_int(self.grid.len());
        self.as_mut().set_count(count);
        if first {
            {
                let mut this = self.as_mut().rust_mut();
                this.forget_details();
                this.looked.clear();
                if let Some(incoming) = this.incoming.as_mut() {
                    incoming.begun = true;
                }
            }
            let generation = self.grid.generation();
            super::APPLIED.with(|applied| applied.set(Some(generation)));
            self.as_mut().set_listing_failed(false);
            self.as_mut().set_list_incomplete(false);
            self.as_mut().set_list_replacing(false);
            self.as_mut().set_list_growing(true);
            self.as_mut().say_progress();
            self.as_mut().set_current_item(-1);
            self.as_mut().set_anchor(-1);
            self.as_mut().bump_revision();
            pg_trace::pg_stage_list_shown();
        } else if row_of(self.viewing).is_some_and(|item| item + REACH >= edge) {
            // The viewer's neighbours ended at the last photo there was.
            self.as_mut().refresh_viewed();
        }
        self.part_shown(first);
    }

    /// How far the list on its way is read, and, once it is the one shown, how many rejects it hides.
    fn say_progress(mut self: Pin<&mut Self>) {
        let Some(incoming) = self.incoming.as_ref() else { return };
        let (progress, total) = (to_row(incoming.progress()), to_row(incoming.total()));
        let hidden = incoming.begun.then(|| qt_int(incoming.hidden()));
        self.as_mut().set_list_progress(progress);
        self.as_mut().set_list_total(total);
        if let Some(hidden) = hidden {
            self.set_hidden(hidden);
        }
    }

    /// Every part is shown, and the read is over: the list is whole, or the rest of it `failed`. A list that failed with nothing
    /// shown of it is an empty one, so the photos of the folder before never stand under its name.
    fn end_parts(mut self: Pin<&mut Self>, failed: bool) {
        let empty = !self.incoming.as_ref().is_some_and(Incoming::begun);
        if empty {
            self.as_mut().put_part(Vec::new());
        }
        self.as_mut().say_progress();
        self.as_mut().rust_mut().incoming = None;
        self.as_mut().set_listing_failed(failed && empty);
        self.as_mut().set_list_incomplete(failed && !empty);
        self.as_mut().set_list_growing(false);
        if self.grid.keep() {
            refresh_shown(self.grid.len());
        }
        self.as_mut().list_read();
        // The files to crop are counted.
        self.as_mut().refresh_derived();
        self.list_ended();
    }

    /// The list asked for last is in, or failed: it isn't loading any more. Before the turns are read again: they aren't on
    /// their way any more.
    pub(super) fn list_read(mut self: Pin<&mut Self>) {
        self.as_mut().set_loading(false);
        if self.as_mut().rust_mut().grid.take_turned() {
            self.refresh_turned();
        }
    }

    /// The first item of a file, -1 while the list has none (the last session's file, a reveal's). Only the photos that came since
    /// it was last asked for are looked at, so it may be asked at each part.
    pub fn look_for_file(mut self: Pin<&mut Self>, file: FileId) -> i32 {
        let len = self.grid.len();
        let Looked { upto, found } = self.looked.get(&file).copied().unwrap_or_default();
        let found = found.or_else(|| self.grid.look_for(file).find(upto..len).first().copied());
        self.as_mut().rust_mut().looked.insert(file, Looked { upto: len, found });
        to_row(found)
    }
}

/// Asks the window's thread to take what is in the queue, unless it is asked already.
fn ask(queue: &Arc<Queue>, model: &cxx_qt::CxxQtThread<qobject::GalleryModel>) {
    if !queue.asked.swap(true, Ordering::SeqCst) {
        let queue = queue.clone();
        pump::deliver(model, move |model| model.take_parts(&queue));
    }
}

impl GalleryRust {
    /// A file's write is committed: a list on its way in parts may have been read before it, so its parts read the file again.
    pub(super) fn note_write(&mut self, file: FileId) {
        if let Some(incoming) = self.incoming.as_mut() {
            incoming.order.edited(file);
        }
    }
}

impl Drop for Incoming {
    /// A list cut short may leave many parts, and it is let go on a worker: the window's calls still on their way hold the queue
    /// too, and must not be the ones to let go of them.
    fn drop(&mut self) {
        let left = core::mem::take(&mut *self.queue.steps());
        if !left.is_empty() {
            workers::let_go(left);
        }
    }
}

#[cfg(test)]
mod tests {
    use pg_model::grid::GridPart;

    use super::*;
    use crate::gallery::fixtures::entry;

    fn part(links: &[i64], examined: usize, totals: Option<(usize, usize)>) -> Option<Step> {
        let entries = links.iter().map(|&link| entry(link, link)).collect();
        let totals = totals.map(|(links, hidden)| GridTotals { links, hidden });
        Some(Ok(GridStep::Part(GridPart { entries, examined, totals })))
    }

    /// The first part comes before the totals are known; they are kept for the parts after the one they come with.
    #[test]
    fn the_progress_is_known_once_the_totals_are() {
        let mut list = Incoming::new(true);
        assert!(matches!(list.take(part(&[1, 2], 500, None)), Next::Show(e) if e.len() == 2));
        assert_eq!((list.progress(), list.total(), list.hidden()), (None, None, 0));
        assert_eq!(list.take(part(&[], 5500, Some((20_000, 30)))), Next::Wait);
        assert_eq!((list.progress(), list.total(), list.hidden()), (Some(27), Some(19_970), 30));
        assert!(matches!(list.take(part(&[3], 19_999, None)), Next::Show(_)));
        assert_eq!(list.progress(), Some(99), "rounded down: the end alone is 100");
        assert_eq!(list.ended, None);
        assert_eq!(list.take(Some(Ok(GridStep::Done))), Next::Wait);
        assert_eq!(list.ended, Some(false));
    }

    #[test]
    fn a_list_of_nothing_is_all_read() {
        let mut list = Incoming::new(false);
        list.take(part(&[], 0, Some((0, 0))));
        assert_eq!((list.progress(), list.total()), (Some(100), Some(0)));
    }

    /// A file rejected while the list loads is taken out of its part, and counted with the rejects the list hides.
    #[test]
    fn a_reject_taken_out_of_a_part_is_counted_as_hidden() {
        let mut list = Incoming::new(true);
        list.order.edited(FileId::new(2));
        assert_eq!(list.take(part(&[1, 2], 2, Some((5, 3)))), Next::Read(vec![FileId::new(2)]));
        list.order.fresh(vec![Entry { verdict: Some(pg_model::verdict::Verdict::Reject), ..entry(2, 2) }]);
        assert!(matches!(list.take(None), Next::Show(e) if e.len() == 1));
        assert_eq!(list.hidden(), 4);
    }

    /// A read that fails after parts came: they are shown first, and the failure is known.
    #[test]
    fn a_failure_comes_after_the_parts_before_it() {
        let mut list = Incoming::new(false);
        list.order.edited(FileId::new(1));
        assert!(matches!(list.take(part(&[1], 1, None)), Next::Read(_)));
        assert_eq!(list.take(Some(Err(()))), Next::Wait);
        assert!(list.ended == Some(true) && !list.order.is_empty());
        list.order.fresh(Vec::new());
        assert!(matches!(list.take(None), Next::Show(_)));
        assert!(list.order.is_empty());
    }
}
