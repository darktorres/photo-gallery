//! The grid's workers: what grows with the list is done here, on a copy of the list shown (a pointer for each chunk), and the
//! window only puts the result in. Three threads, since none may wait behind another: the layouts, which the eye waits for; the
//! searches for an edited file's items, which come faster than they end while a key is held down; and the refreshes, which take
//! seconds for a whole library, with the lists let go.
//!
//! A thread is started at its first work and lives as long as the window. Work is done where it is asked for when there is no
//! thread.

use std::ops::Range;
use std::sync::LazyLock;
use std::sync::mpsc::{SendError, Sender, channel};

use pg_client::grid::Search;

/// A list of at most this many photos is laid out, or looked through, where it is asked for: about a millisecond's work.
pub(super) const AT_ONCE: usize = 100_000;

/// The most threads one search is split over.
const LOOKERS: usize = 8;

type Work = Box<dyn FnOnce() + Send>;

static LAYOUTS: LazyLock<Sender<Work>> = LazyLock::new(|| start("grid-layouts"));
static SEARCHES: LazyLock<Sender<Work>> = LazyLock::new(|| start("grid-searches"));
static REFRESHES: LazyLock<Sender<Work>> = LazyLock::new(|| start("grid-refreshes"));

/// Starts a thread that does the works sent to it, in their order.
fn start(name: &str) -> Sender<Work> {
    let (sender, works) = channel::<Work>();
    let thread = std::thread::Builder::new().name(name.into()).spawn(move || {
        pg_span::tick();
        loop {
            let next = {
                let _idle = pg_span::idle_for("grid_work");
                works.recv()
            };
            let Ok(work) = next else { break };
            let _job = pg_span::pg_span!(tracing::Level::DEBUG, "grid.work").entered();
            // A panic is the panic hook's to report; the works behind it are still done.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err() {
                tracing::warn!("a grid work panicked; the panic hook reported it, and the works after it go on");
            }
        }
    });
    if let Err(e) = thread {
        tracing::warn!("{name} can't be started, so its work is done on the window's thread: {e}");
    }
    sender
}

fn send(to: &Sender<Work>, work: impl FnOnce() + Send + 'static) {
    if let Err(SendError(work)) = to.send(Box::new(work)) {
        work();
    }
}

/// Makes a layout.
pub(super) fn lay_out(work: impl FnOnce() + Send + 'static) {
    send(&LAYOUTS, work);
}

/// Looks for the items of edited files.
pub(super) fn search(work: impl FnOnce() + Send + 'static) {
    send(&SEARCHES, work);
}

/// Makes a refresh ready.
pub(super) fn refresh(work: impl FnOnce() + Send + 'static) {
    send(&REFRESHES, work);
}

/// Lets go of what may be a whole list, which takes up to half a second.
pub(super) fn let_go(old: impl Send + 'static) {
    send(&REFRESHES, move || drop(old));
}

/// The items a search is for, in order, looked for by several threads when there are many to look at.
pub(super) fn find(search: &Search) -> Vec<usize> {
    let all = search.len();
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(LOOKERS);
    if all <= AT_ONCE || threads == 1 {
        return search.find(0..all);
    }
    let share = all.div_ceil(threads);
    let shares = (0..threads).map(|n| (n * share).min(all)..((n + 1) * share).min(all));
    std::thread::scope(|scope| {
        // Collected, so that every thread starts before the first one is joined: a lazy iterator would run the shares one after
        // another.
        #[expect(
            clippy::needless_collect,
            reason = "collecting is what starts every share's thread before the first join"
        )]
        let looks: Vec<(Range<usize>, _)> = shares
            .map(|range| {
                let its = range.clone();
                (range, std::thread::Builder::new().spawn_scoped(scope, move || search.find(its)))
            })
            .collect();
        // A thread that could not be started, or that panicked, leaves its share to this one.
        looks
            .into_iter()
            .flat_map(|(range, look)| look.ok().and_then(|look| look.join().ok()).unwrap_or_else(|| search.find(range)))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use pg_client::grid::Grid;
    use pg_client::shown::Size;
    use pg_model::ids::FileId;

    use super::*;
    use crate::gallery::fixtures::entry;

    /// A search split over threads finds what one thread finds, in order, also at the shares' edges.
    #[test]
    fn a_search_split_over_threads_finds_every_item_in_order() {
        let mut grid = Grid::default();
        grid.set_size(Size { width: 1000.0, row_height: 200.0, spacing: 4.0 });
        let files = i64::try_from(AT_ONCE).unwrap();
        for file in 0..3 {
            // Every file is listed three times, a list apart.
            let part = (1..=files).map(|id| entry(file * files + id, id)).collect();
            let plan = if file == 0 { grid.plan_first(part) } else { grid.plan_part(part) };
            let committed = grid.commit(plan);
            assert!(committed.renumbered.is_empty(), "a part laid at the end renumbers no row");
        }
        for file in [1, 37_500, files] {
            let search = grid.look_for(FileId::new(file));
            let first = usize::try_from(file).unwrap() - 1;
            assert_eq!(find(&search), [first, first + AT_ONCE, first + 2 * AT_ONCE]);
        }
    }
}
