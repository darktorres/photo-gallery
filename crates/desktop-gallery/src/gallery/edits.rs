//! The edits the model carries out: turns, ratings, verdicts, fix marks, border marks, and the cropped copies. A turn, a
//! rating, a verdict, a fix mark and a border mark are written off the Qt thread (`worker`), and the item shows them when
//! the write is made; a write that fails is a notice, and the item is left as it was.

use core::pin::Pin;
use std::collections::{BTreeMap, BTreeSet};

use cxx_qt::{CxxQtType, Threading};
use pg_app::Legend;
use pg_client::grid::Edit;
use pg_client::shown::is_bordered;
use pg_model::grid::{Borders, Entry};
use pg_model::ids::FileId;
use pg_model::notice::{EditOp, NothingKind, Notice, Op};
use pg_model::rating::Rating;
use pg_model::turns::Turns;
use pg_model::verdict::Verdict;
use pg_model::volume::VolumeState;

use super::qobject;
use crate::bridges::gallery_state::GalleryRust;
use pg_desktop_core::rows::{qt_int, row_of};
use pg_desktop_core::worker;

impl qobject::GalleryModel {
    /// Turn a file by quarter turns clockwise (three is counterclockwise), losslessly, in the background: the
    /// controller's `Turn` command. The item shows the press at once (`pending_turns`), before the write, which waits on
    /// the writes' thread for the catalog's write lock; a press that is not written is taken back off the item.
    pub fn rotate(mut self: Pin<&mut Self>, item: i32, turns: Turns) {
        let Some(entry) = self.entry(item).copied() else { return };
        if turns == Turns::NONE {
            return;
        }
        let id = entry.id;
        // The press counts at once (`GalleryRust::press`), and shows on the item before its write. A turn that swaps the
        // picture's axes changes its shape, and so the rows.
        self.as_mut().rust_mut().press(&entry, turns);
        self.as_mut().edit_shown(id, row_of(item), Edit::Pressed(turns));
        let model = self.qt_thread();
        worker::run(move || {
            // Done whatever the write does: a write that panics counts as refused, and takes its press back.
            let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                edit_outcome(EditOp::Rotate, pg_desktop_core::app::get().library().turn(id, turns))
            }))
            .ok()
            .flatten()
            .is_some();
            pg_desktop_core::pump::deliver(&model, move |model| model.turn_done(id, turns, written));
        });
    }

    /// A press's write is done: `written`, or refused. A refused press is taken back, from the count and the item. A
    /// written one is in the catalog's counter, which the next read of the file counts (`settle_turns`): the file's
    /// entries are read again, which counts it for the ones shown (`turned_read`).
    fn turn_done(mut self: Pin<&mut Self>, id: FileId, turns: Turns, written: bool) {
        if !written {
            self.as_mut().rust_mut().turn_refused(id, turns);
            self.edit_shown(id, None, Edit::TakenBack(turns));
            return;
        }
        {
            let mut this = self.as_mut().rust_mut();
            this.turn_written(id);
            this.note_write(id);
            // The file changed in the catalog: what was read of it before is stale.
            this.forget_details();
        }
        self.request_turned();
    }

    /// Files were turned: re-read the items still waiting for a turn (new image, size and version), in place, so
    /// nothing is renumbered under the viewer (the controller's `RefreshTurned` command, and a list that arrives).
    pub fn refresh_turned(mut self: Pin<&mut Self>) {
        // The list on its way may have been read before these turns were written: do it again when it arrives.
        let loading = self.loading;
        self.as_mut().rust_mut().grid.note_turns_written(loading);
        self.request_turned();
    }

    /// Asks the reader for the entries of the items still waiting for a turn (`Grid::turned_request`). What it reads
    /// is put in by `turned_read`. While a worker looks for the other items of an edited file, some of them may lack the turn
    /// they wait for, so the read is made after that (`seek`).
    pub(super) fn request_turned(mut self: Pin<&mut Self>) {
        if self.grid.is_seeking() {
            self.as_mut().rust_mut().turns_wait = true;
            return;
        }
        let Some((ids, revision)) = self.grid.turned_request() else { return };
        // The read's answer is made on the reader's thread: it is queued to the Qt thread, not posted (`gallery::post`).
        let model = self.qt_thread();
        pg_desktop_core::app::session().entries(ids, move |read| {
            let Some(fresh) = pg_desktop_core::app::observe(Op::Reload, read, |e| Notice::ReloadFailed {
                error: pg_model::notice::error_text(e),
            }) else {
                return;
            };
            pg_desktop_core::pump::deliver(&model, move |model| model.turned_read(revision, fresh));
        });
    }

    /// The entries read for the items waiting for a turn (`request_turned`), put in unless an edit or a new list came
    /// since the read was made: then they are read again.
    fn turned_read(mut self: Pin<&mut Self>, revision: u64, fresh: Vec<Entry>) {
        // What is shown of these files, for a read older than it (`settle_turns`).
        let shown: BTreeMap<FileId, Entry> =
            fresh.iter().filter_map(|e| self.grid.waiting(e.link)).map(|shown| (shown.id, *shown)).collect();
        let files: BTreeSet<FileId> = fresh.iter().map(|e| e.id).collect();
        let fresh = self.as_mut().rust_mut().settle_turns(fresh, |id| shown.get(&id).copied());
        let Some(turned) = self.as_mut().rust_mut().grid.refresh_turned(revision, fresh) else {
            self.request_turned();
            return;
        };
        self.as_mut().rust_mut().drop_settled(|file| files.contains(&file));
        if !turned.items.is_empty() {
            // A written turn changes the file's size too: what was read of it is stale.
            self.as_mut().rust_mut().forget_details();
        }
        self.show_edited(&turned);
    }

    /// Rate the item (`None` takes its rating away), in the catalog and, through the writer, in its file: the controller's
    /// `Rate` command. The write is made on the writes' thread, and the item shows the rating once it is made.
    pub fn set_rating(self: Pin<&mut Self>, at: usize, rating: Option<Rating>) {
        let Some(id) = self.grid.id_at(at) else { return };
        let model = self.qt_thread();
        worker::run(move || {
            if edit_outcome(EditOp::Rate, pg_desktop_core::app::get().edit().rate(id, rating)).is_some() {
                pg_desktop_core::pump::deliver(&model, move |model| model.rating_written(id, at, rating));
            }
        });
    }

    /// A rating was written for the file: the viewer's popup says so (`ratingWritten`), and the file's items show it, the item
    /// `at` it was asked for on first.
    fn rating_written(mut self: Pin<&mut Self>, id: FileId, at: usize, rating: Option<Rating>) {
        self.as_mut().emit_rating_written(rating.map_or(0, |r| i32::from(r.get())));
        self.edit_written(id, at, Edit::Rated(rating));
    }

    /// An edit of a file is in the catalog: a list on its way reads the file again, and the items show it.
    fn edit_written(mut self: Pin<&mut Self>, id: FileId, at: usize, edit: Edit) {
        self.as_mut().rust_mut().note_write(id);
        self.edit_shown(id, Some(at), edit);
    }

    /// Set the file's verdict (`None` clears it), in the catalog only: nothing is written to the file. The write is made
    /// on the writes' thread, as a rating's is, and the item shows the verdict once it is written (the controller's
    /// `SetVerdict` command).
    pub fn set_verdict(self: Pin<&mut Self>, at: usize, verdict: Option<Verdict>) {
        let Some(id) = self.grid.id_at(at) else { return };
        // Asked for while the viewer is open: a Reject then asks for the list again (`verdict_written`).
        let in_viewer = self.viewing >= 0;
        let model = self.qt_thread();
        worker::run(move || {
            if edit_outcome(EditOp::Verdict, pg_desktop_core::app::get().edit().set_verdict(id, verdict)).is_some() {
                pg_desktop_core::pump::deliver(&model, move |model| model.verdict_written(id, at, verdict, in_viewer));
            }
        });
    }

    /// A verdict was written for the file: the viewer's popup says so (`verdictWritten`, the verdict's code, 0 for none),
    /// and the file's items show it. A verdict is not in what was read of a file's details, so nothing is forgotten.
    /// A Reject asked for in the viewer, in a list that hides rejects, asks for the list again, which takes the file
    /// out of it: at once when the viewer has closed since the ask (the write landed after the close), else when it
    /// closes (`viewer_closed`). A Reject in the grid stays until the next reload.
    fn verdict_written(mut self: Pin<&mut Self>, id: FileId, at: usize, verdict: Option<Verdict>, in_viewer: bool) {
        self.as_mut().emit_verdict_written(verdict.map_or(0, |v| i32::from(v.code())));
        if in_viewer && verdict == Some(Verdict::Reject) && self.grid.hides_rejected() {
            if self.viewing < 0 {
                self.as_mut().emit_list_reload_requested();
            } else {
                self.as_mut().rust_mut().reload_on_close = true;
            }
        }
        self.edit_written(id, at, Edit::Judged(verdict));
    }

    /// Mark the item's borders as not a border, or take the mark back. Only items with borders found. The mark is
    /// written on the writes' thread, and the item shows it once it is written. A toggle reads the mark the writes
    /// queued before it leave (`GalleryRust::mark_target`), so two quick toggles are two changes.
    pub fn set_border_marked(mut self: Pin<&mut Self>, item: i32, marked: bool) {
        let Some(at) = pg_desktop_core::rows::row_of(item) else { return };
        let Some(e) = self.grid.item(at).copied() else { return };
        if !matches!(e.borders, Borders::Found | Borders::Marked) {
            // The key was received and has nothing to mark: the user is told why nothing changed.
            pg_desktop_core::app::post(Notice::NothingToDo { what: NothingKind::BorderMarkNoBorders });
            return;
        }
        if self.mark_target(e.id, e.borders) == marked {
            return;
        }
        self.as_mut().rust_mut().queue_mark(e.id, marked);
        let model = self.qt_thread();
        worker::run(move || {
            // Done whatever the write does: a write that panics still lets go of its queued mark, so the item does not
            // keep a target that was never written.
            let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                edit_outcome(EditOp::MarkBorder, pg_desktop_core::app::get().edit().set_border_mark(e.id, marked))
            }))
            .ok()
            .flatten();
            pg_desktop_core::pump::deliver(&model, move |model| {
                model.border_mark_done(e.id, at, marked, written.is_some())
            });
        });
    }

    /// A border mark's write is done (written or not): the file's items show the mark when it was written.
    fn border_mark_done(mut self: Pin<&mut Self>, id: FileId, at: usize, marked: bool, written: bool) {
        self.as_mut().rust_mut().mark_done(id);
        if written {
            self.edit_written(id, at, Edit::Bordered(if marked { Borders::Marked } else { Borders::Found }));
        }
    }

    /// Mark the item's file as needing work, or take the mark back (the controller's `ToggleFix` command). The toggle reads
    /// the mark the writes queued before it leave (`GalleryRust::fix_target`), so two quick toggles are two changes. The
    /// mark is in the catalog only, as the verdict is.
    pub fn set_fix(mut self: Pin<&mut Self>, item: i32, marked: bool) {
        let Some(at) = pg_desktop_core::rows::row_of(item) else { return };
        let Some(e) = self.grid.item(at).copied() else { return };
        if self.fix_target(e.id, e.fix) == marked {
            return;
        }
        self.as_mut().rust_mut().queue_fix(e.id, marked);
        let model = self.qt_thread();
        worker::run(move || {
            // Done whatever the write does: a write that panics still lets go of its queued mark, so the item does not
            // keep a target that was never written.
            let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                edit_outcome(EditOp::Fix, pg_desktop_core::app::get().edit().set_fix(e.id, marked))
            }))
            .ok()
            .flatten();
            pg_desktop_core::pump::deliver(&model, move |model| {
                model.fix_mark_done(e.id, at, marked, written.is_some())
            });
        });
    }

    /// A fix mark's write is done (written or not): the file's items show the mark when it was written, and the viewer's
    /// popup says so (`fixWritten`).
    fn fix_mark_done(mut self: Pin<&mut Self>, id: FileId, at: usize, marked: bool, written: bool) {
        self.as_mut().rust_mut().fix_done(id);
        if !written {
            return;
        }
        self.as_mut().emit_fix_written(marked);
        self.edit_written(id, at, Edit::Fixed(marked));
    }

    /// Crops the listed files with borders found into the folder the user chose. Nothing queued is said to the user: no
    /// file with borders found, or a library that has not started yet (`save_crops` is a no-op then).
    pub fn save_cropped_copies_picked(&self) -> i32 {
        // The picker says `done` only with its folder, so no folder means nothing to save.
        let Some(folder) =
            pg_desktop_shared::picker::take(pg_desktop_shared::bridges::picker_state::Purpose::SaveCrops)
        else {
            return 0;
        };
        let ids = self.borders_found();
        if ids.is_empty() {
            pg_desktop_core::app::post(Notice::NothingToDo { what: NothingKind::CropNoBorders });
            return 0;
        }
        if pg_desktop_library::library::running().is_none() {
            pg_desktop_core::app::post(Notice::NothingToDo { what: NothingKind::CropLibraryNotRunning });
            return 0;
        }
        let n = qt_int(ids.len());
        pg_desktop_core::app::get().library().save_crops(ids, folder);
        n
    }

    /// The cut dialog opens: the files it asks about are the listed files with borders found now, and they are kept for its
    /// answer (`GalleryRust::cut_asked`). Returns how many they are.
    pub fn ask_cut_borders(self: Pin<&mut Self>) -> i32 {
        qt_int(self.rust_mut().ask_cut())
    }

    /// The user confirmed "Cut borders from originals" in CutBordersDialog: the library rewrites the originals of the files
    /// the dialog counted, in the background, and no others: the list may have changed while it was open. A file that went,
    /// was marked or was rejected meanwhile is left as it is (`pg_crop::cut` reads each again). The only call that passes
    /// `confirmed` as true. Returns how many it asked for.
    pub fn cut_borders_confirmed(self: Pin<&mut Self>) -> i32 {
        let ids = core::mem::take(&mut self.rust_mut().cut_asked);
        let n = qt_int(ids.len());
        if n > 0 {
            pg_desktop_core::app::get().library().cut_borders(ids, true);
        }
        n
    }

    /// The cut dialog was closed without a choice: the files it asked about are let go (a confirm took them already).
    pub fn drop_cut_borders(self: Pin<&mut Self>) {
        self.rust_mut().cut_asked = Vec::new();
    }
}

impl GalleryRust {
    /// Keeps the files a cut takes now for the dialog's answer (`cut_asked`), in place of any it kept before. Returns how many.
    fn ask_cut(&mut self) -> usize {
        self.cut_asked = self.borders_found();
        self.cut_asked.len()
    }

    /// The listed files whose borders were found (and not marked as not a border, nor rejected: `is_bordered`), each once:
    /// a file at two links is cropped once. An entry counts only on an online volume: a file on an offline drive can't be
    /// copied or cut now, so the dialogs' counts leave it out up front (the library still says so for a drive that goes
    /// away after the request). A file whose mark is asked for and not written yet counts as marked (`mark_target`).
    fn borders_found(&self) -> Vec<FileId> {
        self.grid.files(|e| bordered_online(e, &self.legend) && !self.mark_target(e.id, e.borders))
    }
}

/// Whether an entry is one the border actions take: its borders were found and it is not rejected (`is_bordered`), and its
/// volume is online now. An entry on an offline or unavailable volume is left out of the dialogs' counts and the requests.
fn bordered_online(entry: &Entry, legend: &Legend) -> bool {
    is_bordered(entry) && legend.state(i64::from(entry.volume)) == VolumeState::Online
}

/// The inbox says that the edit `op` couldn't be saved, for `error`.
fn edit_outcome<T, E: core::error::Error + 'static>(op: EditOp, result: Result<T, E>) -> Option<T> {
    pg_desktop_core::app::observe(pg_model::notice::Op::Edit(op), result, |e| Notice::EditFailed {
        op,
        error: pg_model::notice::error_text(e),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pg_app::{Snapshot, VolumeRecords};
    use pg_catalog::VolumeRecord;
    use pg_platform::mounts::MountTable;

    use super::*;
    use crate::gallery::fixtures;

    /// An entry on `volume`, with its borders as given and no verdict.
    fn entry(volume: u32, borders: Borders) -> Entry {
        Entry { volume, borders, ..fixtures::entry(1, 1) }
    }

    /// The cut takes the files counted when its dialog opened, also when another list came while it was open; a file whose
    /// "not a border" mark is asked for and not written yet is not among them.
    #[test]
    fn a_cut_takes_the_files_its_dialog_counted() {
        let list = |ids: [i64; 3]| {
            ids.map(|id| Entry { borders: Borders::Found, volume: 3, ..fixtures::entry(id, id) }).to_vec()
        };
        let mut gallery = GalleryRust::default();
        let plan = gallery.grid.plan_first(list([1, 2, 3]));
        let committed = gallery.grid.commit(plan);
        assert!(committed.updates.is_empty() && committed.renumbered.is_empty(), "a first list is put in whole");
        gallery.queue_mark(FileId::new(2), true);
        assert_eq!(gallery.ask_cut(), 2);
        let plan = gallery.grid.plan_first(list([1, 4, 5]));
        let committed = gallery.grid.commit(plan);
        assert!(committed.updates.is_empty() && committed.renumbered.is_empty(), "a list that came is put in whole");
        assert_eq!(
            gallery.cut_asked,
            [FileId::new(1), FileId::new(3)],
            "the list that came changes nothing in the cut"
        );
        assert_eq!(gallery.ask_cut(), 3, "asked again, it counts the list shown now");
    }

    // Volume 1 is named by a record and not mounted (offline); volume 2 is unavailable; volume 3 has no record, which reads
    // online.
    #[test]
    fn borders_found_leaves_out_the_offline_and_unavailable_volumes() {
        let unavailable = BTreeSet::from([2]);
        let table = MountTable::empty(pg_platform::native::PATH_RULES).with_overlay(&unavailable, &BTreeMap::new());
        let rows = vec![
            VolumeRecord { id: 1, serial: 1, label: String::new(), guid_path: String::new() },
            VolumeRecord { id: 2, serial: 2, label: String::new(), guid_path: String::new() },
        ];
        let legend = Legend::of(&Snapshot { table: Arc::new(table), records: Arc::new(VolumeRecords::new(rows)) });
        assert_eq!(legend.state(1), VolumeState::Offline);
        assert_eq!(legend.state(2), VolumeState::Unavailable);
        assert_eq!(legend.state(3), VolumeState::Online);
        assert!(!bordered_online(&entry(1, Borders::Found), &legend), "offline: not counted or requested");
        assert!(!bordered_online(&entry(2, Borders::Found), &legend), "unavailable: not counted or requested");
        assert!(bordered_online(&entry(3, Borders::Found), &legend), "online: counted and requested");
        // The same volume, but no border found, or a rejected one: out whatever the volume.
        assert!(!bordered_online(&entry(3, Borders::Unknown), &legend));
        let mut rejected = entry(3, Borders::Found);
        rejected.verdict = Some(Verdict::Reject);
        assert!(!bordered_online(&rejected, &legend));
    }
}
