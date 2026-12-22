//! The state of the `GalleryModel` QObject: the bridge's backing struct (the property values, the viewer's item's
//! values, the grid and the details read last), and what it reads of the catalog.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use cxx_qt_lib::{QList, QRectF, QString, QStringList};
use pg_app::Legend;
use pg_client::grid::{Grid, TurnCount};
use pg_client::revision::{Revisions, Ticket};
use pg_desktop_core::mount_events::Registration;
use pg_model::details::Details;
use pg_model::grid::{Borders, Entry};
use pg_model::ids::FileId;
use pg_model::media::MediaType;
use pg_model::notice::{Notice, Op};
use pg_model::turns::Turns;

use crate::gallery::incoming::{Incoming, Looked};

/// Hands a details read's answer to the model's thread: the generation the read was asked in, the file, and what the
/// catalog had (`None`: gone, or unreadable). The model's `initialize` sets it (`gallery.rs`); the state holds it rather
/// than calling into the module that holds the state.
pub type DetailsDelivery = Arc<dyn Fn(Ticket, FileId, Option<Details>) + Send + Sync>;

/// The model's properties, the list and the details read last.
pub struct GalleryRust {
    /// How many files the list holds (`count`): its row count.
    pub count: i32,
    /// How many rejected files the list left out (`hidden`): the hidden count of the list shown, 0 while it is being read and
    /// the count is not known yet (`say_progress`).
    pub hidden: i32,
    /// The cells' and rows' space (`gap`, a constant): `pg_client::layout::GAP`.
    pub gap: f64,
    /// Counts the changes to the rows and their state (`revision`, `bump_revision`).
    pub revision: i32,
    /// How many of the listed files have borders found and not marked: what `saveCroppedCopies` crops (`croppable`).
    pub croppable: i32,
    /// A list asked for hasn't arrived yet; the one shown stays meanwhile (`loading`).
    pub loading: bool,
    /// The list asked for has arrived and waits under the viewer (`holding`).
    pub holding: bool,
    /// The list shown was asked for and could not be read (`listingFailed`).
    pub listing_failed: bool,
    /// Another list is being read, and nothing of it is shown yet (`listReplacing`).
    pub list_replacing: bool,
    /// The list shown is still being read (`listGrowing`).
    pub list_growing: bool,
    /// The list shown is a part of one whose rest could not be read (`listIncomplete`).
    pub list_incomplete: bool,
    /// The list asked for last is sorted by something else than the name (`listSorting`).
    pub list_sorting: bool,
    /// How much of the list on its way is read, in hundredths, -1 until that is known (`listProgress`).
    pub list_progress: i32,
    /// How many files that list has without a filter, -1 until that is known (`listTotal`).
    pub list_total: i32,
    /// The list on its way in parts, until its end (`parts`).
    pub(crate) incoming: Option<Incoming>,
    /// The scroll bar is held: the parts wait (`hold_parts`).
    pub parts_held: bool,
    /// The files looked for in the list shown, one part after another (`look_for_file`).
    pub(crate) looked: BTreeMap<FileId, Looked>,
    /// The viewer has closed, and the window's select of the photo it was on is still on its way (`viewer_closed`).
    pub viewer_closing: bool,
    /// Turns wait to be read again until every item of their files has its press (`request_turned`).
    pub turns_wait: bool,
    /// The selected item (`current`), -1 for none.
    pub current: i32,
    /// The status bar's text for the selected item (`selectionInfo`), empty for none.
    pub selection_info: QString,
    /// The viewer's item (`viewing`), -1 when the viewer is closed.
    pub viewing: i32,
    /// A Reject was written from the viewer while the list hides rejects, and the viewer has not closed since: the
    /// list is asked for again when it does (`verdict_written`, `viewer_closed`).
    pub reload_on_close: bool,
    /// The item a list read again keeps at the view's top, when the view does not hold the selected one (`anchor`).
    pub anchor: i32,
    // The viewer's item's values (`refresh_viewed`): the qproperties' backing fields. Before any refresh they are the
    // values of no item, which `refresh_viewed` gives with `viewing` out of range.
    /// The viewer's item's image key (`viewedKey`).
    pub viewed_key: QString,
    /// The image keys of the items around the viewer's item (`viewedNeighbourKeys`).
    pub viewed_neighbour_keys: QStringList,
    /// The viewer's item's quarter turns (`viewedTurns`).
    pub viewed_turns: i32,
    /// The viewer's item's rating (`viewedRating`).
    pub viewed_rating: i32,
    /// The viewer's item's full-size width in pixels (`viewedFullWidth`).
    pub viewed_full_width: i32,
    /// The viewer's item's full-size height in pixels (`viewedFullHeight`).
    pub viewed_full_height: i32,
    /// `viewedKind`'s value, as the domain's type: the bridge's `MediaKind` is read from it (`read_viewed_kind`).
    pub viewed_kind: MediaType,
    /// The quarter turns Qt's player adds to show the viewer's file upright (`viewedPlayerTurns`).
    pub viewed_player_turns: i32,
    /// Whether the viewer's animation is mirrored left-right before its turns (`viewedPlayerMirrored`).
    pub viewed_player_mirrored: bool,
    /// The viewed item's file, as QML's `real` (0 for none).
    pub viewed_file_id: f64,
    /// The viewer's item's URL at full size (`viewedFullUrl`).
    pub viewed_full_url: QString,
    /// The thumbnails' height, once the shell has one: the thumbnail URLs are made for it. None until then, and the rows
    /// show their thumbhashes.
    pub thumb_height: Option<pg_model::size::ThumbHeight>,
    /// The viewer's item's status-bar line (`viewedInfo`).
    pub viewed_info: QString,
    /// What is left of the viewer's item without its borders, as fractions of the image as shown (`viewedBorderBox`).
    pub viewed_border_box: QRectF,
    /// Where the border detector's first rejected candidate at the top would have cut, as a fraction of the image from
    /// that edge (`viewedRejectedTop`); -1 for none.
    pub viewed_rejected_top: f64,
    /// As `viewed_rejected_top`, at the bottom edge (`viewedRejectedBottom`).
    pub viewed_rejected_bottom: f64,
    /// As `viewed_rejected_top`, at the left edge (`viewedRejectedLeft`).
    pub viewed_rejected_left: f64,
    /// As `viewed_rejected_top`, at the right edge (`viewedRejectedRight`).
    pub viewed_rejected_right: f64,
    /// Whether the viewer's item's borders are marked as not a border (`viewedBorderMarked`).
    pub viewed_border_marked: bool,
    /// The viewer's item's verdict as its code, 0 for none (`viewedVerdict`).
    pub viewed_verdict: i32,
    /// Whether the viewer's item is marked as needing work (`viewedFix`).
    pub viewed_fix: bool,
    /// `viewedFitError`: the viewer's item's fit error, as `refresh_viewed` sets it from `last_fit_error`.
    pub viewed_fit_error: i32,
    /// The last fit of a file that was made (`fit_outcome`): the file and its error code (0 when the fit was made). One
    /// slot, not a record per file, so it does not grow with the library: only the viewer's item's counts.
    pub last_fit_error: Option<(FileId, i32)>,
    /// The legend of the volumes, read at each mount change (`volumes_changed`): what the cells and the viewer look up.
    pub legend: Legend,
    /// `volumeStates`: each volume's state code by its catalog id (the legend's states). Set when the legend differs.
    pub volume_states: QList<i32>,
    /// `volumeNotes`: each volume's tooltip by its catalog id, empty for an online volume.
    pub volume_notes: QStringList,
    /// `viewedVolumeState`: the viewer's item's volume state code (`refresh_viewed`).
    pub viewed_volume_state: i32,
    /// `viewedVolumeNote`: the viewer's item's volume tooltip, empty while its volume is online.
    pub viewed_volume_note: QString,
    /// The mount watch's registration of the model (`follow_volumes`): it lives as long as the model.
    pub volumes: Option<Registration>,
    /// The files the open cut dialog asks about, as they were when it opened (`ask_cut_borders`): its answer cuts these, and
    /// no others. Empty while no cut is asked about.
    pub cut_asked: Vec<FileId>,
    /// The list, its rows and the list session (`pg_client::grid`).
    pub grid: Grid,
    /// The details read last, of at most two files (the selection's and the viewer's), newest first, each as the
    /// catalog had it (`None`: the file is gone). Read off the window's thread (`read_details`). Emptied whenever a
    /// list is shown or a file changes.
    pub details: Vec<(FileId, Option<Details>)>,
    /// The details reads, by revision: an emptying of `details` supersedes the reads asked for before it, which are dropped
    /// when they come in. A `Cell`, as `with_details` reads through `&self` and asks for a read.
    pub details_revisions: Cell<Revisions>,
    /// Where a details read's answer goes; set when the model is made. A read asked before it is set is not carried out.
    pub details_delivery: Option<DetailsDelivery>,
    /// The file whose details read is asked for and not yet delivered. The reader keeps only its newest details read, so
    /// a read asked for another file supersedes this one, and that file is asked for again when it is next wanted.
    pub details_pending: Cell<Option<FileId>>,
    /// The border marks written off the window's thread and not yet shown, per file: the marks the writes still to be
    /// made set, in the order they were asked for (`set_border_marked`).
    pub mark_writes: BTreeMap<FileId, VecDeque<bool>>,
    /// The fix marks written off the window's thread and not yet shown, per file: the marks the writes still to be made
    /// set, in the order they were asked for (`set_fix`). Kept as `mark_writes` is.
    pub fix_writes: BTreeMap<FileId, VecDeque<bool>>,
    /// The turns pressed on each file that has a press in flight or not yet counted by a read (`TurnCount`). A press
    /// is counted at once, and a read counts the presses its catalog counter reaches (`settle_turns`); a file's count is
    /// dropped once a read that counts all of them is shown and none is in flight (`drop_settled`). So the map holds only
    /// those files, and does not grow with the library.
    pub turn_counts: BTreeMap<FileId, TurnCount>,
}

impl Default for GalleryRust {
    fn default() -> Self {
        GalleryRust {
            count: 0,
            hidden: 0,
            gap: pg_client::layout::GAP,
            revision: 0,
            croppable: 0,
            loading: false,
            holding: false,
            listing_failed: false,
            list_replacing: false,
            list_growing: false,
            list_incomplete: false,
            list_sorting: false,
            list_progress: -1,
            list_total: -1,
            incoming: None,
            parts_held: false,
            looked: BTreeMap::new(),
            viewer_closing: false,
            turns_wait: false,
            current: -1,
            selection_info: QString::default(),
            viewing: -1,
            reload_on_close: false,
            anchor: -1,
            viewed_key: QString::default(),
            viewed_neighbour_keys: QStringList::default(),
            viewed_turns: 0,
            viewed_rating: 0,
            viewed_full_width: 0,
            viewed_full_height: 0,
            viewed_kind: MediaType::Image,
            viewed_player_turns: 0,
            viewed_player_mirrored: false,
            viewed_file_id: 0.0,
            viewed_full_url: QString::default(),
            thumb_height: None,
            viewed_info: QString::default(),
            viewed_border_box: QRectF::default(),
            viewed_rejected_top: -1.0,
            viewed_rejected_bottom: -1.0,
            viewed_rejected_left: -1.0,
            viewed_rejected_right: -1.0,
            viewed_border_marked: false,
            viewed_verdict: 0,
            viewed_fix: false,
            viewed_fit_error: 0,
            last_fit_error: None,
            legend: Legend::default(),
            volume_states: QList::default(),
            volume_notes: QStringList::default(),
            viewed_volume_state: 0,
            viewed_volume_note: QString::default(),
            volumes: None,
            cut_asked: Vec::new(),
            grid: Grid::default(),
            details: Vec::new(),
            details_revisions: Cell::new(Revisions::default()),
            details_delivery: None,
            details_pending: Cell::new(None),
            mark_writes: BTreeMap::new(),
            fix_writes: BTreeMap::new(),
            turn_counts: BTreeMap::new(),
        }
    }
}

impl Drop for GalleryRust {
    /// The model is gone, so a fit's outcome has nowhere to go (`fit::set_sink`). A live reload deletes the old window's
    /// roots before it makes the new model, so this never clears a sink the new model set.
    fn drop(&mut self) {
        pg_desktop_core::fit::set_sink(None);
    }
}

impl GalleryRust {
    /// The entry of an item as QML numbers it (`None` for -1, or past the list).
    pub fn entry(&self, item: i32) -> Option<&Entry> {
        pg_desktop_core::rows::row_of(item).and_then(|i| self.grid.item(i))
    }

    /// The file of an item as QML numbers it (`None` for -1, or past the list).
    pub fn file_at(&self, item: i32) -> Option<FileId> {
        self.entry(item).map(|e| e.id)
    }

    /// The file the window shows: the viewer's while it is open, else the selection's (`None` for neither).
    pub fn shown_file(&self) -> Option<FileId> {
        self.file_at(if self.viewing >= 0 { self.viewing } else { self.current })
    }

    /// `f` of an item's entry and details, as the item's details stand. A read is asked for on a miss, and the model shows
    /// the details once they come in (`details_read`): until then they are `Loading`. `Unavailable` is an item with no
    /// file, or a file that is gone from the catalog or can't be read.
    pub fn with_details<R>(&self, item: i32, f: impl FnOnce(&Entry, &Details) -> R) -> Detail<R> {
        let Some(e) = self.entry(item) else { return Detail::Unavailable };
        match self.details.iter().find(|(id, _)| *id == e.id) {
            Some((_, Some(details))) => Detail::Loaded(f(e, details)),
            Some((_, None)) => Detail::Unavailable,
            None => {
                if self.details_pending.get() != Some(e.id) {
                    self.read_details(e.id);
                }
                Detail::Loading
            }
        }
    }

    /// Asks the reader for a file's details. The answer is delivered to the model, which keeps it (`details_read`)
    /// unless the details were emptied since the request.
    fn read_details(&self, file: FileId) {
        let mut revisions = self.details_revisions.get();
        let ticket = revisions.issue();
        self.details_revisions.set(revisions);
        let Some(deliver) = self.details_delivery.clone() else {
            tracing::warn!("a file's details were asked for before the grid model was made; not read");
            return;
        };
        self.details_pending.set(Some(file));
        pg_desktop_core::app::session().details(file, move |read| {
            // No details when the read fails (the notice says why) or the file is gone.
            let details = pg_desktop_core::app::observe(Op::RowRead, read, |err| Notice::RowReadFailed {
                error: pg_model::notice::error_text(err),
            })
            .flatten();
            deliver(ticket, file, details);
        });
    }

    /// A file changed, or a list is shown: what was read of it may be stale.
    pub fn forget_details(&mut self) {
        self.details.clear();
        let mut revisions = self.details_revisions.get();
        revisions.supersede();
        self.details_revisions.set(revisions);
        self.details_pending.set(None);
    }

    /// The mark an item's borders will have once the border marks asked for are written: the last one asked for, else
    /// the mark its borders have now (`borders`).
    pub fn mark_target(&self, file: FileId, borders: Borders) -> bool {
        self.mark_writes.get(&file).and_then(|queue| queue.back().copied()).unwrap_or(borders == Borders::Marked)
    }

    /// A border mark is asked for: its write is queued (`mark_target` then reads it).
    pub fn queue_mark(&mut self, file: FileId, marked: bool) {
        self.mark_writes.entry(file).or_default().push_back(marked);
    }

    /// A queued border mark's write is done, written or not: the first one asked for of the file is no longer waiting.
    pub fn mark_done(&mut self, file: FileId) {
        let empty = match self.mark_writes.get_mut(&file) {
            Some(queue) => {
                let waited = queue.pop_front();
                debug_assert!(waited.is_some(), "a kept queue of border marks is never empty");
                queue.is_empty()
            }
            None => false,
        };
        if empty {
            let removed = self.mark_writes.remove(&file);
            debug_assert!(removed.is_some_and(|queue| queue.is_empty()), "the emptied queue is the one removed");
        }
    }

    /// The fix mark a file will have once the fix marks asked for are written: the last one asked for, else the mark it
    /// has now (`fix`). As `mark_target` is for the border marks.
    pub fn fix_target(&self, file: FileId, fix: bool) -> bool {
        self.fix_writes.get(&file).and_then(|queue| queue.back().copied()).unwrap_or(fix)
    }

    /// A fix mark is asked for: its write is queued (`fix_target` then reads it).
    pub fn queue_fix(&mut self, file: FileId, marked: bool) {
        self.fix_writes.entry(file).or_default().push_back(marked);
    }

    /// A queued fix mark's write is done, written or not: the first one asked for of the file is no longer waiting.
    pub fn fix_done(&mut self, file: FileId) {
        let empty = match self.fix_writes.get_mut(&file) {
            Some(queue) => {
                let waited = queue.pop_front();
                debug_assert!(waited.is_some(), "a kept queue of fix marks is never empty");
                queue.is_empty()
            }
            None => false,
        };
        if empty {
            let removed = self.fix_writes.remove(&file);
            debug_assert!(removed.is_some_and(|queue| queue.is_empty()), "the emptied queue is the one removed");
        }
    }

    /// A press of `turns` on the file of `shown`, the entry it is made on: it is counted at once, and shown from now
    /// (`TurnCount::press`). A file with no count yet starts at the catalog's counter that entry was read at.
    pub fn press(&mut self, shown: &Entry, turns: Turns) {
        let read = u64::from(shown.turns_queued);
        let count = self.turn_counts.entry(shown.id).or_insert_with(|| TurnCount::new(read));
        // A count whose presses are all counted may still be here, and the entry may be newer.
        count.read(read);
        count.press(turns);
    }

    /// The press on `file` is committed by its write (`TurnCount::written`). The read that reaches its counter counts it.
    pub fn turn_written(&mut self, file: FileId) {
        if let Some(count) = self.turn_counts.get_mut(&file) {
            count.written();
        }
    }

    /// The press on `file` is refused by its write, so it is taken back (`TurnCount::refused`).
    pub fn turn_refused(&mut self, file: FileId, turns: Turns) {
        if let Some(count) = self.turn_counts.get_mut(&file) {
            count.refused(turns);
        }
    }

    /// The entries a read brings, with their pending turns made to count the presses the read does not reach
    /// (`TurnCount::pending`). Each file's count takes the read's counter (`TurnCount::read`). The count stays until the
    /// entries are shown (`drop_settled`).
    ///
    /// An entry older than the one `shown` gives for its file (its counter below the shown one's: a read asked for
    /// earlier that came in later) takes the file's state from the one shown, and keeps its own link and extension (the
    /// shown one may be another link's).
    pub fn settle_turns(&mut self, mut entries: Vec<Entry>, shown: impl Fn(FileId) -> Option<Entry>) -> Vec<Entry> {
        for entry in &mut entries {
            if let Some(prior) = shown(entry.id)
                && prior.turns_queued > entry.turns_queued
            {
                // The volume is the link's own folder's: the shown entry may be another link's, so it is kept from this one.
                *entry = Entry { link: entry.link, ext: entry.ext, volume: entry.volume, ..prior };
                continue;
            }
            if let Some(count) = self.turn_counts.get_mut(&entry.id) {
                count.read(u64::from(entry.turns_queued));
                let pending = count.pending(entry);
                entry.pending_turns = pending;
            }
        }
        entries
    }

    /// Entries that were read are shown now, of the files `shown` says: the count of each of those goes when the read counts
    /// all its presses and none is in flight (`TurnCount::settled`). Not before: a press starts a new count at the entry shown,
    /// and one that is older than the read would count a press twice, or not at all.
    pub fn drop_settled(&mut self, shown: impl Fn(FileId) -> bool) {
        self.turn_counts.retain(|&file, count| !(count.settled() && shown(file)));
    }
}

/// A file's details as the model shows them (`GalleryRust::with_details`): read and in the catalog, not yet read, or
/// not to be had. Kept apart so that a value shown for a file says which of the three it is.
pub enum Detail<R> {
    /// Asked for from the reader, not yet delivered.
    Loading,
    /// The file has no details to show: it is gone from the catalog, or its read failed (the inbox says why).
    Unavailable,
    /// The file's details, read.
    Loaded(R),
}

impl<R> Detail<R> {
    /// The value, when the details are read.
    pub fn loaded(self) -> Option<R> {
        match self {
            Detail::Loaded(value) => Some(value),
            Detail::Loading | Detail::Unavailable => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gallery::fixtures;

    fn entry(id: i64, volume: u32, turns_queued: u32) -> Entry {
        Entry { volume, turns_queued, ..fixtures::entry(id, id) }
    }

    /// A read counts a press before its entry is shown (a refresh on its way): the next press, made on the older entry still
    /// shown, is one more, and shows in every read until its own write is counted.
    #[test]
    fn a_press_on_an_entry_older_than_the_last_read_is_counted_once() {
        let mut state = GalleryRust::default();
        let (shown, file) = (entry(7, 1, 4), FileId::new(7));
        let one = Turns::new(1);
        state.press(&shown, one);
        state.turn_written(file);
        // The read after that write: the catalog has the turn queued.
        let read = Entry { turns_queued: 5, pending_turns: one, ..shown };
        assert_eq!(state.settle_turns(vec![read], |_| None), [read]);
        // Other files are shown meanwhile. The count stays, since this file's read is not shown yet.
        state.drop_settled(|shown| shown != file);
        state.press(&shown, one);
        assert_eq!(state.settle_turns(vec![read], |_| None)[0].pending_turns, Turns::new(2), "the second press shows");
        state.turn_written(file);
        let both = Entry { turns_queued: 6, pending_turns: Turns::new(2), ..shown };
        assert_eq!(state.settle_turns(vec![both], |_| None), [both]);
        state.drop_settled(|shown| shown == file);
        assert!(state.turn_counts.is_empty(), "nothing is left to count");
    }

    /// A count that was left over starts from the entry shown when that one is newer.
    #[test]
    fn a_press_after_turns_made_elsewhere_is_counted_from_the_entry_shown() {
        let mut state = GalleryRust::default();
        let one = Turns::new(1);
        state.press(&entry(7, 1, 4), one);
        state.turn_refused(FileId::new(7), one);
        let newer = entry(7, 1, 7);
        state.press(&newer, one);
        assert_eq!(state.settle_turns(vec![newer], |_| None)[0].pending_turns, one);
    }

    #[test]
    fn a_settled_entry_keeps_its_own_volume_when_the_shown_one_is_on_another() {
        let mut state = GalleryRust::default();
        // The shown entry is on volume 1 with more queued turns, so it wins the count; the entry itself is on volume 2.
        let shown = entry(7, 1, 3);
        let settled = state.settle_turns(vec![entry(7, 2, 1)], |_| Some(shown));
        assert_eq!(settled[0].turns_queued, 3, "the shown entry's count is the newer one");
        assert_eq!(settled[0].volume, 2, "the volume is the link's own folder's, not the shown entry's");
    }
}
