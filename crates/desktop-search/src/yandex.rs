//! Reverse image search on Yandex, from the viewer: the Qt glue over `pg_app::yandex`. A thread subscribes to the search's
//! changes and queues a `poll()` onto the Qt thread for each one, as the library's change pump does; QML doesn't poll.
//! The results are the model's rows, as the grid's are (`GalleryModel`): the other sizes first (`otherCount` of them),
//! then the similar images (`similarCount`). A row's `picked` role follows the picks to save. Each result's frame (its
//! `frameX`, `frameY`, `frameWidth` and `frameHeight` roles) places it in the panel's justified layout: the panel sets
//! `layoutWidth`, and the spacing is the gallery's (`layout::GAP`); each group's block is `otherHeight` or `similarHeight` high. A result's size
//! (its `imageWidth` and `imageHeight` roles, 0 until known) is its file's, as it decodes once fetched (`Poll::sized`):
//! until then its frame is square, and the results are laid out again as their sizes come in. Yandex's stated sizes are
//! never shown.
//! The preview shows one result (`previewItem`): its URL, size and pick are properties, set whenever the item or its
//! pick changes. The words the panel shows are `pg_wording`'s (and the QML's own), from the outcomes the app
//! returns as data (`pg_model::yandex`).
use crate::bridges::yandex_state::YandexSearchRust;

use crate::bridges::yandex_bridge::qobject;

use std::path::{Path, PathBuf};
use std::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QVariant};
use pg_app::yandex::{Hit, Measured};
use pg_client::image::ImageRequest;
use pg_client::layout;
use pg_client::results::Results;
use pg_client::revision::Ticket;
use pg_desktop_core::rows::{file_id_of, qt_int};
use pg_desktop_shared::bridges::picker_state::Purpose;
use pg_desktop_shared::{command_line, picker};
use pg_model::containers::MapExt as _;
use pg_model::ids::FileId;
use pg_model::notice::Notice;
use pg_model::size::RowHeight;
use pg_model::yandex::{YandexPhase, YandexStatus};
use pg_wording::{Message, notice_line, render};

/// A status line's text. A panic's line names the log's file as it is on disk: the log is open before the window is made.
fn status_text(status: &YandexStatus) -> String {
    let log = pg_log::pipeline::path().map(|p| p.display().to_string()).unwrap_or_default();
    pg_wording::yandex_status(status, &log)
}

const ROLE_THUMB: i32 = 256;
const ROLE_IMAGE_WIDTH: i32 = 257;
const ROLE_IMAGE_HEIGHT: i32 = 258;
const ROLE_PICKED: i32 = 259;
const ROLE_FRAME_X: i32 = 260;
const ROLE_FRAME_Y: i32 = 261;
const ROLE_FRAME_WIDTH: i32 = 262;
const ROLE_FRAME_HEIGHT: i32 = 263;
/// Whether the row is one of the first group's (the other sizes): the panel's two groups show their own rows by it.
const ROLE_IS_OTHER: i32 = 264;
/// The URL of the result's original when it is an animation (`""` for a still): the tile plays it.
const ROLE_ANIMATION_URL: i32 = 265;
/// Whether the result's frames are mirrored before their turns, and the quarter turns (its file's EXIF orientation).
const ROLE_MIRRORED: i32 = 266;
const ROLE_TURNS: i32 = 267;

/// The height a row of results is laid out at: fixed, at the size the gallery's rows start at. The search makes its grid
/// pictures at this height. Not the gallery's row height range (`pg_model::size::ROW_HEIGHT`).
const RESULT_ROW_HEIGHT: RowHeight = RowHeight::DEFAULT;

/// The app's search, which the panel shows.
fn search() -> &'static pg_app::yandex::Yandex {
    pg_desktop_core::app::get().yandex()
}

impl YandexSearchRust {
    /// The results `first..first + count` that exist.
    fn range(&self, first: i32, count: i32) -> std::ops::Range<usize> {
        let (first, count) =
            (pg_desktop_core::rows::row_of(first).unwrap_or(0), pg_desktop_core::rows::row_of(count).unwrap_or(0));
        self.results.picks().range(first, count)
    }
}

/// The URL of a result's grid picture: the image provider serves it from the search's files.
fn picture_url(id: u64) -> String {
    ImageRequest::Yandex { id, original: false }.url()
}

/// The URL of a result's file as its host gave it, for the preview at full size.
fn original_url(id: u64) -> String {
    ImageRequest::Yandex { id, original: true }.url()
}

/// The step the keys take across the results: left and right one result along the order (other sizes, then similar
/// images), up and down to the row above or below in the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The result before this one in the order.
    Left,
    /// The result after this one in the order.
    Right,
    /// The row above, in the layout.
    Up,
    /// The row below, in the layout.
    Down,
}

impl Step {
    /// The step a number names, as the panel passes it: 0 left, 1 right, 2 up, 3 down. `None` for any other number.
    pub fn from_code(code: i32) -> Option<Step> {
        Some(match code {
            0 => Step::Left,
            1 => Step::Right,
            2 => Step::Up,
            3 => Step::Down,
            _ => return None,
        })
    }
}

/// The result a step takes the keys to from `item`, in the panel's layout. `frames` are the results' frames in order:
/// the first `split` are the other sizes and the rest the similar images, each frame at its group's block. The second
/// block's top lies `second_top` below the first's, so a frame's top is its `y` plus that for the second group. Up and down
/// take the nearest row above or below the item's top, and the result in that row whose centre is nearest in x; a row of
/// the other group is reached the same way. `None` where the step leaves the results.
pub fn neighbour(frames: &[layout::Frame], split: usize, second_top: f64, item: usize, step: Step) -> Option<usize> {
    match step {
        Step::Left => item.checked_sub(1),
        Step::Right => (item + 1 < frames.len()).then_some(item + 1),
        Step::Up | Step::Down => vertical(frames, split, second_top, item, step),
    }
}

/// The row above (`Up`) or below (`Down`) for [`neighbour`]: the nearest row, then the result nearest in x to `item`.
fn vertical(frames: &[layout::Frame], split: usize, second_top: f64, item: usize, step: Step) -> Option<usize> {
    /// Frames whose tops differ by less than this are one row.
    const SAME_ROW: f64 = 0.5;
    let top = |i: usize, frame: &layout::Frame| frame.y + if i < split { 0.0 } else { second_top };
    let centre = |frame: &layout::Frame| frame.x + frame.width / 2.0;
    let here = frames.get(item)?;
    let (y, x) = (top(item, here), centre(here));
    // The best candidate so far: its row's distance from `item`, then its distance in x.
    let mut best: Option<(f64, f64, usize)> = None;
    for (i, frame) in frames.iter().enumerate().filter(|&(i, _)| i != item) {
        let dy = top(i, frame) - y;
        let ahead = match step {
            Step::Up => dy < -SAME_ROW,
            Step::Down => dy > SAME_ROW,
            Step::Left | Step::Right => false,
        };
        if !ahead {
            continue;
        }
        let (row, across) = (dy.abs(), (centre(frame) - x).abs());
        let better = match best {
            None => true,
            Some((best_row, best_across, _)) => {
                if (row - best_row).abs() <= SAME_ROW {
                    across < best_across
                } else {
                    row < best_row
                }
            }
        };
        if better {
            best = Some((row, across, i));
        }
    }
    best.map(|(_, _, i)| i)
}

/// A result's aspect ratio, for its frame: its file's, or square until the file is in.
fn hit_aspect(hit: &Hit) -> f64 {
    match hit.size {
        Some((width, height)) if width > 0 && height > 0 => f64::from(width) / f64::from(height),
        _ => 1.0,
    }
}

/// A result's size for the roles and the preview: (width, height), or 0×0 until its file is in.
fn hit_size(hit: &Hit) -> (i32, i32) {
    hit.size.map_or((0, 0), |(width, height)| (qt_int(width), qt_int(height)))
}

/// The URL of a result's grid picture, `""` until its file is in. The grid asks for a picture only once the file is kept,
/// so the provider never has to wait for a download. The file is in exactly when `hit.size` is known (`apply_sizes`).
fn thumb_url(hit: &Hit) -> QString {
    if hit.size.is_some() { QString::from(&picture_url(hit.id)) } else { QString::default() }
}

/// The URL of the result's original when it is an animation, `""` for a still (what the preview and a tile play).
fn animation_url(hit: &Hit) -> QString {
    if hit.animated { QString::from(&original_url(hit.id)) } else { QString::default() }
}

/// The rows of `items` that `sized` names, with their sizes, in row order. A size for a result that is not shown (an
/// older search's, or one taken off) names none.
fn sized_rows(items: &[Hit], sized: &[Measured]) -> Vec<(usize, Measured)> {
    items.iter().enumerate().filter_map(|(row, hit)| sized.iter().find(|m| m.id == hit.id).map(|m| (row, *m))).collect()
}

/// The runs of consecutive results whose ids are in `dead`, as row ranges, in order.
fn dead_runs(items: &[Hit], dead: &[u64]) -> Vec<std::ops::Range<usize>> {
    let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, hit) in items.iter().enumerate() {
        if !dead.contains(&hit.id) {
            continue;
        }
        match runs.last_mut() {
            Some(run) if run.end == i => run.end = i + 1,
            _ => runs.push(i..i + 1),
        }
    }
    runs
}

/// The preview's item once the results are `ids` (in order): the position of the picture it showed (`shown`, its id),
/// or -1 when that picture is gone or nothing was shown.
fn preview_item_after(ids: &[u64], shown: Option<u64>) -> i32 {
    shown.and_then(|id| ids.iter().position(|&x| x == id)).map_or(-1, qt_int)
}

impl qobject::YandexSearch {
    /// Searches the catalog file `file_id`. Its path is read on the point lane; the search starts when it arrives, unless
    /// another file was asked for since (`file_read`). The panel is cleared now, as `search_photo` clears it: the read is
    /// asynchronous, so the last photo's results would otherwise show for the time it takes.
    pub fn search_file(mut self: Pin<&mut Self>, file_id: f64) {
        let Some(file) = file_id_of(file_id) else { return };
        self.as_mut().keep_picks();
        self.as_mut().rust_mut().photo = None;
        self.as_mut().show(Results::default());
        self.as_mut().set_status(QString::from(&pg_wording::yandex_phase(YandexPhase::Starting)));
        let ticket = self.as_mut().rust_mut().file_reads.issue();
        let panel = self.qt_thread();
        pg_desktop_core::app::get().point().file_path(file, move |path| {
            pg_desktop_core::pump::deliver(&panel, move |panel| panel.file_read(ticket, file, path));
        });
    }

    /// The path of a file to search, read: the search starts on it, or the panel says the photo can't be read. A request
    /// for another file since then drops this one.
    fn file_read(mut self: Pin<&mut Self>, ticket: Ticket, file: FileId, path: pg_app::Result<PathBuf>) {
        if !self.rust().file_reads.is_latest(ticket) {
            return;
        }
        match path {
            Ok(path) => self.search_photo(&path),
            Err(err) => {
                tracing::warn!("file {}: {err:#}", file.get());
                // The results on the panel are another photo's: they go, so the error is not read as theirs. The panel is for
                // no photo now, so the search that is running (if any) shows nothing here.
                self.as_mut().keep_picks();
                self.as_mut().rust_mut().photo = None;
                self.as_mut().show(Results::default());
                // An original that can't be read says why (its drive isn't connected): that is the reason, not the error's
                // "original unavailable:" label.
                let error = match &err {
                    pg_app::Error::Original(why) => why.clone(),
                    other => format!("{other:#}"),
                };
                self.as_mut().set_status(QString::from(&render(&Message::YandexUnreadablePhoto { error })));
            }
        }
    }

    /// Starts the search for the photo the command line names (`--find-similar=<path>`), if it names one.
    pub fn search_command_line(self: Pin<&mut Self>) {
        if let Some(path) = command_line::path("find-similar") {
            self.search_photo(path);
        }
    }

    /// Start a search for the photo at `path`. The app refuses one already running; the status line keeps showing that
    /// one's progress.
    fn search_photo(mut self: Pin<&mut Self>, path: &Path) {
        // The panel is for this photo from now on, whatever the search does: the last photo's picks are kept for it, and
        // its results leave the screen, so Save can't act on them (a refused search leaves none of the last photo's behind).
        self.as_mut().keep_picks();
        self.as_mut().rust_mut().photo = Some(path.to_path_buf());
        self.as_mut().show(Results::default());
        if let Err(e) = self.as_mut().ensure_pump() {
            return self.not_started("search", &e);
        }
        match search().start(path, RESULT_ROW_HEIGHT) {
            // The app's search is this photo's from now on: its results and progress are the panel's.
            Ok(true) => self.as_mut().rust_mut().searched = Some(path.to_path_buf()),
            // Another photo's search is still running: the panel shows nothing of it (`poll`), and says why.
            Ok(false) => return self.refused("search"),
            Err(e) => return self.not_started("search", &e),
        }
        // The pump's poll reads `busy` with the rest of the state; set it here too, so the panel doesn't wait for it.
        self.as_mut().set_busy(true);
        self.as_mut().set_status(QString::from(&pg_wording::yandex_phase(YandexPhase::Starting)));
    }

    /// The picks of the photo the panel shows are kept for it, by its results' ids, before its results leave the panel.
    /// Nothing is kept when no results are shown (a refused search's clearing keeps the photo's picks as they were).
    fn keep_picks(mut self: Pin<&mut Self>) {
        let Some(photo) = self.photo.clone() else { return };
        if self.results.is_empty() {
            return;
        }
        let picked: Vec<u64> = self.results.picked().map(|hit| hit.id).collect();
        self.as_mut().rust_mut().picks.put(photo, picked);
    }

    /// The picks kept for the photo the panel shows are put back on its results, the ones with the same ids.
    fn restore_picks(mut self: Pin<&mut Self>) {
        let Some(kept) = self.photo.as_ref().and_then(|photo| self.picks.get(photo)).cloned() else { return };
        let rows: Vec<usize> = self
            .results
            .items()
            .iter()
            .enumerate()
            .filter(|(_, hit)| kept.contains(&hit.id))
            .map(|(row, _)| row)
            .collect();
        for row in rows {
            self.as_mut().rust_mut().results.picks_mut().set(row..row + 1, true);
        }
        self.picks_changed();
    }

    /// Start the thread that polls on each change of the search (once, unless it couldn't start). It subscribes before
    /// any search or save starts, so none of their changes is missed. Without it no result would be shown, so a search
    /// or a save is not started then: the error is returned, and the next one tries again.
    fn ensure_pump(mut self: Pin<&mut Self>) -> std::io::Result<()> {
        if self.pump {
            return Ok(());
        }
        self.as_mut().rust_mut().pump = true;
        let changes = search().subscribe();
        // A poll reads the whole state, so the changes carry nothing: a change that comes in while a poll is queued is
        // read by it (the pump queues no more until it has run).
        let pump = pg_desktop_core::pump::start(
            "yandex-chg",
            self.qt_thread(),
            move || {
                changes.recv().map(|()| {
                    // The poll reads the whole state: what is taken is only the count of changes the bus dropped.
                    let taken = changes.take();
                    if taken.lagged > 0 {
                        tracing::debug!(lagged = taken.lagged, "yandex.changes_lagged");
                    }
                })
            },
            |_: &mut (), ()| {},
            |search, pending| {
                pg_desktop_core::pump::Pending::take(&pending);
                search.poll();
            },
        );
        // Without its thread the panel isn't told the search's changes: the log says why, and the next search tries
        // again.
        if let Err(e) = pump {
            tracing::warn!("the change pump didn't start: {e:#}");
            self.as_mut().rust_mut().pump = false;
            return Err(e);
        }
        Ok(())
    }

    /// Show these results, none picked. The counts and the layout are set inside the reset, so that no row is ever
    /// shown with a count or a frame that does not match the results (a delegate reads them as it is made).
    fn show(mut self: Pin<&mut Self>, results: Results<Hit>) {
        self.as_mut().begin_reset_model();
        self.as_mut().rust_mut().results = results;
        // The results taken off the grid so far are the last set's: the new set's count starts at none.
        self.as_mut().rust_mut().dropped = 0;
        // The page of the last set's search is not this set's: `poll` sets it when these results are a search's.
        self.as_mut().set_search_page_url(QString::default());
        self.as_mut().set_group_counts();
        self.as_mut().compute_layout();
        self.as_mut().end_reset_model();
        self.picks_changed();
    }

    /// The groups' counts, from the results.
    fn set_group_counts(mut self: Pin<&mut Self>) {
        let (other, similar) = (qt_int(self.results.first().len()), qt_int(self.results.second().len()));
        self.as_mut().set_other_count(other);
        self.as_mut().set_similar_count(similar);
    }

    /// After the results changed (not by a reset): the groups' counts, the layout and the picks.
    fn groups_changed(mut self: Pin<&mut Self>) {
        self.as_mut().set_group_counts();
        self.as_mut().relayout();
        self.picks_changed();
    }

    /// The panel's width changed: the results are laid out in it again.
    pub fn set_layout_width(mut self: Pin<&mut Self>, value: f64) {
        if self.layout_width.to_bits() == value.to_bits() {
            return;
        }
        self.as_mut().rust_mut().layout_width = value;
        self.as_mut().layout_width_changed();
        self.relayout();
    }

    /// The results whose files died come off the grid, one run of consecutive rows at a time (the model says which rows
    /// went). Each run goes highest first, so the rows below it keep their indices; the frames of the rows go with them,
    /// and the layout of the rest is made once all are gone. The picks of the others stay on their results. The preview
    /// keeps its picture where it went with the removals, and closes if the picture died. Returns how many rows went.
    fn drop_dead(mut self: Pin<&mut Self>, dead: &[u64]) -> usize {
        let runs = dead_runs(self.results.items(), dead);
        if runs.is_empty() {
            return 0;
        }
        let removed: usize = runs.iter().map(|run| run.len()).sum();
        let shown = self.shown_id();
        let root = QModelIndex::default();
        for run in runs.into_iter().rev() {
            self.as_mut().begin_remove_rows(&root, qt_int(run.start), qt_int(run.end) - 1);
            let mut state = self.as_mut().rust_mut();
            state.results.remove_range(run.clone());
            let end = run.end.min(state.frames.len());
            // The rows are removed when the `Drain` is dropped: dropping it is the removal.
            drop(state.frames.drain(run.start.min(end)..end));
            self.as_mut().end_remove_rows();
        }
        // Before the groups' counts and the layout are set: the preview's item is then one the results have.
        let ids: Vec<u64> = self.results.items().iter().map(|hit| hit.id).collect();
        self.as_mut().set_preview_item(preview_item_after(&ids, shown));
        self.groups_changed();
        removed
    }

    /// The results whose files came in take their sizes: each row's size roles change, the results are laid out again
    /// by their aspects (once for all of them), and the preview's size follows.
    fn apply_sizes(mut self: Pin<&mut Self>, sized: &[Measured]) {
        let rows = sized_rows(self.results.items(), sized);
        let (Some(&(first, _)), Some(&(last, _))) = (rows.first(), rows.last()) else {
            return;
        };
        {
            let mut state = self.as_mut().rust_mut();
            for &(row, measured) in &rows {
                if let Some(hit) = state.results.get_mut(row) {
                    hit.size = Some(measured.size);
                    hit.animated = measured.animated;
                    hit.orientation = measured.orientation;
                }
            }
        }
        let root = QModelIndex::default();
        let (top, bottom) = (self.index(qt_int(first), 0, &root), self.index(qt_int(last), 0, &root));
        let roles = [ROLE_THUMB, ROLE_IMAGE_WIDTH, ROLE_IMAGE_HEIGHT, ROLE_ANIMATION_URL, ROLE_MIRRORED, ROLE_TURNS];
        self.as_mut().data_changed(&top, &bottom, &QList::from(&roles[..]));
        self.as_mut().relayout();
        self.refresh_preview();
    }

    /// The id of the result the preview shows, if it shows one.
    fn shown_id(&self) -> Option<u64> {
        let i = pg_desktop_core::rows::row_of(self.preview_item)?;
        self.results.get(i).map(|hit| hit.id)
    }

    /// Lay the results out in the panel's width, at `RESULT_ROW_HEIGHT` and `layout::GAP`, as the gallery lays its rows
    /// out: each group's rows are justified (`layout::frames`), from the top of the group's block, and the blocks'
    /// heights are set. Each result's frame is read again (its roles).
    fn relayout(mut self: Pin<&mut Self>) {
        self.as_mut().compute_layout();
        self.emit_frames();
    }

    /// The frames of the results, and the two blocks' heights, from the results and the panel's width. Inside a model
    /// reset this is run before the reset ends, so `data()` reads the frames of the rows the reset makes.
    fn compute_layout(mut self: Pin<&mut Self>) {
        let other_aspects: Vec<f64> = self.results.first().iter().map(hit_aspect).collect();
        let similar_aspects: Vec<f64> = self.results.second().iter().map(hit_aspect).collect();
        let (width, height, gap) = (self.layout_width, f64::from(RESULT_ROW_HEIGHT.get()), layout::GAP);
        let (mut frames, other_height) = layout::frames(&other_aspects, width, height, gap);
        let (similar, similar_height) = layout::frames(&similar_aspects, width, height, gap);
        frames.extend(similar);
        self.as_mut().rust_mut().frames = frames;
        self.as_mut().set_other_height(other_height);
        self.as_mut().set_similar_height(similar_height);
    }

    /// Signals that the frame roles of every row changed (after `compute_layout`).
    fn emit_frames(mut self: Pin<&mut Self>) {
        let rows = qt_int(self.frames.len());
        if rows > 0 {
            let root = QModelIndex::default();
            let (top, bottom) = (self.index(0, 0, &root), self.index(rows - 1, 0, &root));
            let roles = [ROLE_FRAME_X, ROLE_FRAME_Y, ROLE_FRAME_WIDTH, ROLE_FRAME_HEIGHT];
            self.as_mut().data_changed(&top, &bottom, &QList::from(&roles[..]));
        }
    }

    /// After the picks change: each row's `picked` role, the counts, and the preview's pick.
    fn picks_changed(mut self: Pin<&mut Self>) {
        let rows = qt_int(self.results.len());
        if rows > 0 {
            let root = QModelIndex::default();
            let (top, bottom) = (self.index(0, 0, &root), self.index(rows - 1, 0, &root));
            self.as_mut().data_changed(&top, &bottom, &QList::from(&[ROLE_PICKED][..]));
        }
        let picks = self.results.picks();
        let other_picked = qt_int(picks.picked_in(self.results.first_range()));
        let similar_picked = qt_int(picks.picked_in(self.results.second_range()));
        let picked_count = qt_int(picks.count());
        self.as_mut().set_picked_count(picked_count);
        self.as_mut().set_other_picked(other_picked);
        self.as_mut().set_similar_picked(similar_picked);
        self.refresh_preview();
    }

    /// The result a key step takes the keys to from `item` (`neighbour`), in the panel's layout, with the similar images'
    /// block `second_top` below the other sizes'. -1 where the step leaves the results, or the step is no step.
    pub fn neighbor(&self, item: i32, step: i32, second_top: f64) -> i32 {
        let (Ok(item), Some(step)) = (usize::try_from(item), Step::from_code(step)) else { return -1 };
        let split = usize::try_from(self.other_count).unwrap_or(0);
        neighbour(&self.frames, split, second_top, item, step).map_or(-1, qt_int)
    }

    /// The previous (`by` -1) or next (`by` 1) result of the preview, wrapping round the results.
    pub fn step_preview(self: Pin<&mut Self>, by: i32) {
        let total = self.other_count + self.similar_count;
        if total > 0 {
            let next = (self.preview_item + by).rem_euclid(total);
            self.set_preview_item(next);
        }
    }

    /// Shows the result at row `value` in the preview (-1: none), and refreshes the preview's values.
    pub fn set_preview_item(mut self: Pin<&mut Self>, value: i32) {
        if self.preview_item == value {
            return;
        }
        self.as_mut().rust_mut().preview_item = value;
        self.as_mut().preview_item_changed();
        self.refresh_preview();
    }

    /// The preview's values for its item: the picture's URL, its size and its pick (empty for no item), and the URLs of
    /// the previous and the next result, which the preview loads ahead (empty when there is no other result). The
    /// neighbours are set after the item's own URL, in the same update.
    fn refresh_preview(mut self: Pin<&mut Self>) {
        let shown =
            pg_desktop_core::rows::row_of(self.preview_item).and_then(|i| self.results.get(i).map(|hit| (i, hit)));
        let len = self.results.len();
        let (url, width, height, picked, prev, next, mirrored, turns, animation) = match shown {
            Some((i, hit)) => {
                // The result `k` steps from the shown one, wrapping as the preview's ←/→ do.
                let around = |k: usize| {
                    if len < 2 {
                        String::new()
                    } else {
                        self.results.get(k % len).map_or_else(String::new, |h| original_url(h.id))
                    }
                };
                let (width, height) = hit_size(hit);
                // A result's file is turned by its own EXIF orientation alone (no catalog turns); an animation's URL is
                // set only when the file is one, so the preview plays it and no still.
                let (mirrored, turns) = hit.orientation.parts();
                let animation = animation_url(hit);
                (
                    QString::from(&original_url(hit.id)),
                    width,
                    height,
                    self.results.picks().is_picked(i),
                    QString::from(&around(i + len - 1)),
                    QString::from(&around(i + 1)),
                    mirrored,
                    i32::from(turns.get()),
                    animation,
                )
            }
            None => {
                (QString::default(), 0, 0, false, QString::default(), QString::default(), false, 0, QString::default())
            }
        };
        self.as_mut().set_preview_url(url);
        self.as_mut().set_preview_prev_url(prev);
        self.as_mut().set_preview_next_url(next);
        self.as_mut().set_preview_width(width);
        self.as_mut().set_preview_height(height);
        self.as_mut().set_preview_picked(picked);
        // The turn is set before the animation's URL: a player starts with its own item's turn, never the last one's.
        self.as_mut().set_preview_mirrored(mirrored);
        self.as_mut().set_preview_turns(turns);
        self.as_mut().set_preview_animation_url(animation);
    }

    fn poll(mut self: Pin<&mut Self>) {
        let poll = search().poll();
        // The app's search is shown only for the panel's photo: another photo's (one still running when this one was asked
        // for) is not the panel's, so its results, status and progress are left out.
        let ours = self.photo.is_some() && self.photo == self.searched;
        // The results first: whatever watches `busy` going off finds them in place.
        if let Some(found) = poll.found.filter(|_| ours) {
            self.as_mut().show(Results::new(found.other, found.similar));
            // After `show`, which clears the page of the results it replaces.
            self.as_mut().set_search_page_url(QString::from(&found.page.unwrap_or_default()));
            self.as_mut().restore_picks();
        }
        // The results whose files died come off the grid (their ids are the search's, so an older search's are ignored).
        let dropped = if poll.dead.is_empty() { 0 } else { self.as_mut().drop_dead(&poll.dead) };
        // The results whose files came in show their sizes, and are laid out by them.
        if !poll.sized.is_empty() {
            self.as_mut().apply_sizes(&poll.sized);
        }
        // The status line says what the panel's own request got (`refused`) while the app's search is another photo's.
        if let Some(status) = poll.status.filter(|_| ours) {
            self.as_mut().set_status(QString::from(&status_text(&status)));
        }
        // Results taken off the grid are said on the status line, as the notice that reports them: after the poll's
        // status, which may be older. It is the line a panel with no results left shows, instead of "No results".
        // Each poll takes only the results that died since the last one, so the count the line gives is the running sum.
        if dropped > 0 {
            let total_dropped = self.dropped + dropped;
            self.as_mut().rust_mut().dropped = total_dropped;
            let notice = Notice::YandexResultsDropped {
                dropped: u64::try_from(total_dropped).unwrap_or(u64::MAX),
                found: u64::try_from(poll.total).unwrap_or(u64::MAX),
            };
            self.as_mut().set_status(QString::from(&notice_line(&notice, &pg_desktop_core::app::places())));
        }
        // Not the panel's photo's search: the panel is not busy with it.
        self.set_busy(poll.busy && ours);
    }

    /// The value of `role` for the row `index`: a result's picture, size, pick, frame, animation and turn.
    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(i) = pg_desktop_core::rows::row_of(index.row()) else {
            return QVariant::default();
        };
        let Some(hit) = self.results.get(i) else {
            return QVariant::default();
        };
        let frame = self.frames.get(i).copied().unwrap_or_default();
        match role {
            ROLE_THUMB => QVariant::from(&thumb_url(hit)),
            ROLE_IMAGE_WIDTH => QVariant::from(&hit_size(hit).0),
            ROLE_IMAGE_HEIGHT => QVariant::from(&hit_size(hit).1),
            ROLE_PICKED => QVariant::from(&self.results.picks().is_picked(i)),
            ROLE_FRAME_X => QVariant::from(&frame.x),
            ROLE_FRAME_Y => QVariant::from(&frame.y),
            ROLE_FRAME_WIDTH => QVariant::from(&frame.width),
            ROLE_FRAME_HEIGHT => QVariant::from(&frame.height),
            ROLE_IS_OTHER => QVariant::from(&(i < self.results.first().len())),
            ROLE_ANIMATION_URL => QVariant::from(&animation_url(hit)),
            ROLE_MIRRORED => QVariant::from(&hit.orientation.parts().0),
            ROLE_TURNS => QVariant::from(&i32::from(hit.orientation.parts().1.get())),
            _ => QVariant::default(),
        }
    }

    /// The names of the roles the view reads a result by.
    pub fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (ROLE_THUMB, "thumb"),
            (ROLE_IMAGE_WIDTH, "imageWidth"),
            (ROLE_IMAGE_HEIGHT, "imageHeight"),
            (ROLE_PICKED, "picked"),
            (ROLE_FRAME_X, "frameX"),
            (ROLE_FRAME_Y, "frameY"),
            (ROLE_FRAME_WIDTH, "frameWidth"),
            (ROLE_FRAME_HEIGHT, "frameHeight"),
            (ROLE_IS_OTHER, "isOther"),
            (ROLE_ANIMATION_URL, "animationUrl"),
            (ROLE_MIRRORED, "mirrored"),
            (ROLE_TURNS, "turns"),
        ] {
            roles.insert(role, QByteArray::from(name));
        }
        roles
    }

    /// The number of results (the list is flat, so the parent is not used).
    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        qt_int(self.results.len())
    }

    /// Picks the result at row `item` to be saved, or unpicks it.
    pub fn toggle_pick(mut self: Pin<&mut Self>, item: i32) {
        let Some(i) = pg_desktop_core::rows::row_of(item) else { return };
        self.as_mut().rust_mut().results.picks_mut().toggle(i);
        self.picks_changed();
    }

    /// Shift-click: picks the results from the anchor (the last one toggled) to row `item`, or unpicks them.
    pub fn pick_to(mut self: Pin<&mut Self>, item: i32) {
        let Some(i) = pg_desktop_core::rows::row_of(item) else { return };
        self.as_mut().rust_mut().results.picks_mut().pick_to(i);
        self.picks_changed();
    }

    /// Picks (or unpicks) the `count` results from row `first`: a group's Select all and Select none.
    pub fn set_picked(mut self: Pin<&mut Self>, first: i32, count: i32, picked: bool) {
        let range = self.range(first, count);
        self.as_mut().rust_mut().results.picks_mut().set(range, picked);
        self.picks_changed();
    }

    /// Shows `text` on the status line.
    pub fn show_failure(mut self: Pin<&mut Self>, text: &QString) {
        let text = String::from(text);
        self.as_mut().set_status(QString::from(&text));
    }

    /// Marks the picture of the result `item` unavailable: the results of its file come off the grid, here and in the later
    /// searches (the app's `Yandex::mark`). The removal is the poll's, as a dead result's is. A result with no kept file has
    /// no picture to mark, and nothing happens.
    pub fn mark_unavailable(mut self: Pin<&mut Self>, item: i32) {
        let Some(i) = pg_desktop_core::rows::row_of(item) else { return };
        let Some(id) = self.results.items().get(i).map(|hit| hit.id) else { return };
        match search().mark(id) {
            Ok(()) => {}
            // A result with no picture has nothing to mark: nothing happens, as it did before.
            Err(pg_app::yandex::MarkError::Picture(_)) => {}
            Err(pg_app::yandex::MarkError::NotSaved { path, error }) => {
                self.as_mut().set_status(QString::from(&render(&Message::YandexMarkNotSaved { path, error })));
            }
        }
    }

    /// Saves the picked results into the folder the picker chose for them (its `YandexSave` purpose).
    pub fn download_picked(mut self: Pin<&mut Self>) {
        // The picks are checked before the folder is taken, so a folder chosen for nothing to save is kept. A pick whose
        // file died while the dialog was open is off the grid already, and the status line says so (`poll`): with no pick
        // left, the save has nothing to do and says nothing over that line.
        let hits: Vec<Hit> = self.results.picked().cloned().collect();
        if hits.is_empty() {
            return;
        }
        let Some(folder) = picker::take(Purpose::YandexSave) else {
            self.as_mut().set_status(QString::from(&render(&Message::YandexNoFolder)));
            return;
        };
        let files = hits.len();
        if let Err(e) = self.as_mut().ensure_pump() {
            return self.not_started("save", &e);
        }
        // The app refuses a search or a save already running (the status line keeps showing its progress), and
        // remembers the folder when it saves.
        match search().save(hits, folder) {
            Ok(true) => {}
            Ok(false) => return self.refused("save"),
            Err(e) => return self.not_started("save", &e),
        }
        self.as_mut().set_busy(true);
        self.as_mut().set_status(QString::from(&status_text(&YandexStatus::Working(YandexPhase::Saving { files }))));
    }

    /// A search or a save (`what`) the app refused because another is running: the status line says so, so the request
    /// is not taken for the running one's (the panel keeps the results it shows, which may be that search's).
    fn refused(mut self: Pin<&mut Self>, what: &str) {
        tracing::warn!("the {what} was refused: a search or a save is still running");
        let error = "a search or a save is still running".to_string();
        self.as_mut().set_status(QString::from(&render(&Message::YandexNotStarted { error })));
    }

    /// A search or a save (`what`) whose thread the system refused: the log says why, and so does the status line.
    /// Nothing runs, so the panel isn't busy.
    fn not_started(mut self: Pin<&mut Self>, what: &str, e: &std::io::Error) {
        tracing::warn!("the {what} didn't start: {e:#}");
        self.as_mut().set_busy(false);
        self.as_mut().set_status(QString::from(&render(&Message::YandexNotStarted { error: e.to_string() })));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The layout the keys walk in these tests: other sizes 0..5 (rows `[0,1,2]` and `[3,4]`), similar images 5..7 (one row,
    /// `[5,6]`) whose block lies 250 below the other sizes'.
    fn layout_of_seven() -> Vec<layout::Frame> {
        let frame = |x: f64, y: f64| layout::Frame { x, y, width: 90.0, height: 90.0 };
        vec![
            frame(0.0, 0.0),
            frame(100.0, 0.0),
            frame(200.0, 0.0),
            frame(0.0, 100.0),
            frame(100.0, 100.0),
            frame(0.0, 0.0),
            frame(100.0, 0.0),
        ]
    }

    #[test]
    fn the_keys_walk_the_layout_and_go_from_one_group_into_the_other() {
        let frames = layout_of_seven();
        let step = |item: usize, step: Step| neighbour(&frames, 5, 250.0, item, step);
        // Left and right go one result along the order, across the groups too; the ends have no neighbour.
        assert_eq!(step(2, Step::Right), Some(3));
        assert_eq!(step(4, Step::Right), Some(5));
        assert_eq!(step(5, Step::Left), Some(4));
        assert_eq!(step(0, Step::Left), None);
        assert_eq!(step(6, Step::Right), None);
        // Up and down take the nearest row, and in it the result nearest in x: from the middle of the first row, down is the
        // middle of the second.
        assert_eq!(step(1, Step::Down), Some(4));
        assert_eq!(step(4, Step::Up), Some(1));
        assert_eq!(step(3, Step::Up), Some(0));
        // Down from the last row of the other sizes goes into the similar images' row, to the result whose centre is nearest
        // item 4's (both at x 100: 6, not 5).
        assert_eq!(step(4, Step::Down), Some(6));
        // The similar images' row goes up to the nearest row above it: the second group's top is 250 below, so the second row
        // of the other sizes (top 100) is nearer than the first (top 0), and the item nearest in x there is 3.
        assert_eq!(step(5, Step::Up), Some(3));
        // The bottom row has no row below, and the top row none above.
        assert_eq!(step(6, Step::Down), None);
        assert_eq!(step(1, Step::Up), None);
    }

    #[test]
    fn a_step_code_names_one_of_the_four_steps() {
        assert_eq!(Step::from_code(0), Some(Step::Left));
        assert_eq!(Step::from_code(1), Some(Step::Right));
        assert_eq!(Step::from_code(2), Some(Step::Up));
        assert_eq!(Step::from_code(3), Some(Step::Down));
        assert_eq!(Step::from_code(4), None);
        assert_eq!(Step::from_code(-1), None);
        // No results: every step is none.
        assert_eq!(neighbour(&[], 0, 0.0, 0, Step::Right), None);
    }

    #[test]
    fn a_tile_asks_for_its_picture_only_once_the_file_is_in() {
        let hit = |size: Option<(u32, u32)>| Hit {
            id: 7,
            url: String::new(),
            size,
            animated: false,
            orientation: pg_model::orientation::Orientation::UPRIGHT,
            label: pg_app::yandex::Label::OtherSize,
        };
        assert_eq!(thumb_url(&hit(None)), QString::default(), "no file yet: no picture to ask for");
        assert_eq!(thumb_url(&hit(Some((4, 3)))), QString::from(&picture_url(7)), "the file is in: its grid picture");
    }

    #[test]
    fn sizes_go_to_the_rows_of_their_results() {
        let hit = |id: u64| Hit {
            id,
            url: String::new(),
            size: None,
            animated: false,
            orientation: pg_model::orientation::Orientation::UPRIGHT,
            label: pg_app::yandex::Label::OtherSize,
        };
        let measured = |id: u64, size: (u32, u32)| Measured {
            id,
            size,
            animated: false,
            orientation: pg_model::orientation::Orientation::UPRIGHT,
        };
        let items = [hit(10), hit(20), hit(30)];
        let sized = [measured(30, (810, 1080)), measured(99, (1, 1)), measured(10, (4, 3))];
        assert_eq!(
            sized_rows(&items, &sized),
            [(0, measured(10, (4, 3))), (2, measured(30, (810, 1080)))],
            "in row order; an unknown id is no row"
        );
        assert!(sized_rows(&items, &[]).is_empty());
        // Until its file is in, a result is square and shows no size; then it has its file's.
        assert_eq!((hit_aspect(&items[0]), hit_size(&items[0])), (1.0, (0, 0)));
        let known = Hit { size: Some((810, 1080)), ..hit(1) };
        assert_eq!((hit_aspect(&known), hit_size(&known)), (0.75, (810, 1080)));
    }

    #[test]
    fn the_preview_follows_its_picture_through_removals() {
        assert_eq!(preview_item_after(&[10, 20, 30], Some(30)), 2);
        assert_eq!(preview_item_after(&[10, 30], Some(30)), 1, "the picture moved up over a removed one before it");
        assert_eq!(preview_item_after(&[10, 20], Some(30)), -1, "the picture died: the preview closes");
        assert_eq!(preview_item_after(&[10, 20], None), -1);
    }
}
