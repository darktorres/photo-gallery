//! A list on its way in parts, as the model holds it (`GalleryRust::incoming`): the queue the reader's thread leaves its steps
//! in, the parts in their order, and how far the read is. What the window does with them is `parts`'. A leaf of the model, so
//! the backing struct can hold it without depending on the model's methods.

use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pg_app::GridStep;
use pg_client::stream::{Next, Stream};
use pg_model::grid::GridTotals;

use super::workers;

/// A step of the list's read as the window takes it: its failure is said already (`listing::said`).
pub(super) type Step = Result<GridStep, ()>;

/// What the reader's thread leaves for the window's.
#[derive(Default)]
pub(super) struct Queue {
    steps: Mutex<VecDeque<Step>>,
    /// A call that takes the steps is on its way to the window's thread, so the next step needs none.
    pub(super) asked: AtomicBool,
}

impl Queue {
    pub(super) fn steps(&self) -> MutexGuard<'_, VecDeque<Step>> {
        self.steps.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A list on its way in parts.
pub(crate) struct Incoming {
    pub(super) queue: Arc<Queue>,
    pub(super) order: Stream,
    /// Its first part is shown.
    pub(super) begun: bool,
    /// How many links are read so far.
    examined: usize,
    /// How many there are to read and what the filters hide, once that is known.
    totals: Option<GridTotals>,
    /// The rejects taken out of its parts, which the totals don't count.
    dropped: usize,
    /// The read is over, and whether it failed. Parts may still wait.
    pub(super) ended: Option<bool>,
}

impl Incoming {
    pub(super) fn new(hides_rejected: bool) -> Incoming {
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
    pub(super) fn take(&mut self, step: Option<Step>) -> Next {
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
    pub(super) fn progress(&self) -> Option<usize> {
        let links = self.totals?.links;
        Some((self.examined.min(links) * 100).checked_div(links).unwrap_or(100))
    }

    /// How many photos the list has without a filter but the hide of the rejects. `None` until that is known.
    pub(super) fn total(&self) -> Option<usize> {
        self.totals.map(|t| t.links.saturating_sub(t.hidden))
    }

    /// How many rejects the list hides, as far as that is known.
    pub(super) fn hidden(&self) -> usize {
        self.totals.map_or(0, |t| t.hidden) + self.dropped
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

/// How far a file was looked for in the list shown, and its first item there.
#[derive(Clone, Copy, Default)]
pub(crate) struct Looked {
    pub(super) upto: usize,
    pub(super) found: Option<usize>,
}

#[cfg(test)]
mod tests {
    use pg_model::grid::{Entry, GridPart};
    use pg_model::ids::FileId;

    use super::*;
    use crate::gallery::fixtures::entry;

    fn part(links: &[i64], examined: usize, totals: Option<(usize, usize)>) -> GridStep {
        let entries = links.iter().map(|&link| entry(link, link)).collect();
        let totals = totals.map(|(links, hidden)| GridTotals { links, hidden });
        GridStep::Part(GridPart { entries, examined, totals })
    }

    /// The first part comes before the totals are known; they are kept for the parts after the one they come with.
    #[test]
    fn the_progress_is_known_once_the_totals_are() {
        let mut list = Incoming::new(true);
        assert!(matches!(list.take(Some(Ok(part(&[1, 2], 500, None)))), Next::Show(e) if e.len() == 2));
        assert_eq!((list.progress(), list.total(), list.hidden()), (None, None, 0));
        assert_eq!(list.take(Some(Ok(part(&[], 5500, Some((20_000, 30)))))), Next::Wait);
        assert_eq!((list.progress(), list.total(), list.hidden()), (Some(27), Some(19_970), 30));
        assert!(matches!(list.take(Some(Ok(part(&[3], 19_999, None)))), Next::Show(_)));
        assert_eq!(list.progress(), Some(99), "rounded down: the end alone is 100");
        assert_eq!(list.ended, None);
        assert_eq!(list.take(Some(Ok(GridStep::Done))), Next::Wait);
        assert_eq!(list.ended, Some(false));
    }

    #[test]
    fn a_list_of_nothing_is_all_read() {
        let mut list = Incoming::new(false);
        // A part with nothing in it is not queued, so no part waits for a read or a show.
        assert_eq!(list.take(Some(Ok(part(&[], 0, Some((0, 0)))))), Next::Wait);
        assert_eq!((list.progress(), list.total()), (Some(100), Some(0)));
    }

    /// A file rejected while the list loads is taken out of its part, and counted with the rejects the list hides.
    #[test]
    fn a_reject_taken_out_of_a_part_is_counted_as_hidden() {
        let mut list = Incoming::new(true);
        list.order.edited(FileId::new(2));
        assert_eq!(list.take(Some(Ok(part(&[1, 2], 2, Some((5, 3)))))), Next::Read(vec![FileId::new(2)]));
        list.order.fresh(vec![Entry { verdict: Some(pg_model::verdict::Verdict::Reject), ..entry(2, 2) }]);
        assert!(matches!(list.take(None), Next::Show(e) if e.len() == 1));
        assert_eq!(list.hidden(), 4);
    }

    /// A read that fails after parts came: they are shown first, and the failure is known.
    #[test]
    fn a_failure_comes_after_the_parts_before_it() {
        let mut list = Incoming::new(false);
        list.order.edited(FileId::new(1));
        assert!(matches!(list.take(Some(Ok(part(&[1], 1, None)))), Next::Read(_)));
        assert_eq!(list.take(Some(Err(()))), Next::Wait);
        assert!(list.ended == Some(true) && !list.order.is_empty());
        list.order.fresh(Vec::new());
        assert!(matches!(list.take(None), Next::Show(_)));
        assert!(list.order.is_empty());
    }
}
