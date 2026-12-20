//! The model's plumbing: the rows Qt reads, and the values the views follow (the selection's text, the viewer's item, the
//! revision).

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QStringList, QVariant};
use pg_client::revision::Ticket;
use pg_model::details::Details;
use pg_model::detection::Edge;
use pg_model::ids::FileId;
use pg_model::size::ThumbHeight;

use super::qobject;
use super::roles::{
    ROLE_ANIMATED, ROLE_ASPECTS, ROLE_BADGES, ROLE_BORDERS_MARKED, ROLE_CONTENT_HEIGHT, ROLE_CONTENT_WIDTH,
    ROLE_CONTENT_X, ROLE_CONTENT_Y, ROLE_COUNT, ROLE_FIRST, ROLE_FIXES, ROLE_HEIGHT, ROLE_IDS, ROLE_IMAGE_ASPECTS,
    ROLE_NAMES, ROLE_PLAYER_MIRRORED, ROLE_PLAYER_TURNS, ROLE_RATINGS, ROLE_SPOKEN_NAMES, ROLE_THUMB_URLS,
    ROLE_THUMBHASH_URLS, ROLE_VERDICTS, ROLE_VOLUME_IDS, row_change_roles,
};
use pg_app::Legend;
use pg_desktop_core::app;
use pg_desktop_core::mount_events::Gate;
use pg_desktop_core::pump;
use pg_desktop_core::rows::{qt_int, qt_int_exact};

/// How many items to each side of the viewer's item the viewer asks for before they are shown (`viewedNeighbourKeys`).
pub(super) const REACH: usize = 4;

impl qobject::GalleryModel {
    /// The value of `role` at the index's row (`QAbstractListModel::data`): the row's first item, its count, or a list
    /// of its items' values. The height role is the row's height.
    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Ok(at) = usize::try_from(index.row()) else { return QVariant::default() };
        if role == ROLE_HEIGHT {
            return match self.grid.rows().get(at) {
                Some(row) => QVariant::from(&row.height),
                None => QVariant::default(),
            };
        }
        self.row_field(at, role).unwrap_or_default()
    }

    /// One role of the row at `at`: its first item or its count, or a list with an entry per item of the row (in the
    /// row's order): the file each item is, and the values its cells show. None when there is no such row, or no such
    /// role. The items' ints are Qt's, which the item getters take.
    fn row_field(&self, at: usize, role: i32) -> Option<QVariant> {
        let row = self.grid.rows().get(at)?;
        let (Some(first), Some(end)) = (qt_int_exact(row.first), qt_int_exact(row.first + row.count)) else {
            return None;
        };
        let items = first..end;
        Some(match role {
            ROLE_FIRST => QVariant::from(&first),
            ROLE_COUNT => QVariant::from(&qt_int(row.count)),
            ROLE_IDS => QVariant::from(&items.map(|i| self.file_id(i)).collect::<QList<i64>>()),
            ROLE_THUMB_URLS => QVariant::from(
                &items.map(|i| self.thumb_url(&self.image_key(i), self.thumb_height)).collect::<QStringList>(),
            ),
            ROLE_THUMBHASH_URLS => {
                QVariant::from(&items.map(|i| self.thumbhash_url(&self.image_key(i))).collect::<QStringList>())
            }
            ROLE_BADGES => QVariant::from(&items.map(|i| self.badge(i)).collect::<QStringList>()),
            ROLE_RATINGS => QVariant::from(&items.map(|i| self.rating(i)).collect::<QList<i32>>()),
            ROLE_VERDICTS => QVariant::from(&items.map(|i| self.verdict(i)).collect::<QList<i32>>()),
            ROLE_FIXES => QVariant::from(&items.map(|i| self.fix(i)).collect::<QList<bool>>()),
            ROLE_VOLUME_IDS => QVariant::from(&items.map(|i| self.volume_id(i)).collect::<QList<i32>>()),
            ROLE_SPOKEN_NAMES => QVariant::from(&items.map(|i| self.spoken_name(i)).collect::<QStringList>()),
            ROLE_BORDERS_MARKED => QVariant::from(&items.map(|i| self.border_marked(i)).collect::<QList<bool>>()),
            ROLE_IMAGE_ASPECTS => QVariant::from(&items.map(|i| self.image_aspect(i)).collect::<QList<f64>>()),
            ROLE_ASPECTS => QVariant::from(&items.map(|i| self.aspect(i)).collect::<QList<f64>>()),
            ROLE_CONTENT_X => QVariant::from(&items.map(|i| self.border_box(i).x()).collect::<QList<f64>>()),
            ROLE_CONTENT_Y => QVariant::from(&items.map(|i| self.border_box(i).y()).collect::<QList<f64>>()),
            ROLE_CONTENT_WIDTH => QVariant::from(&items.map(|i| self.border_box(i).width()).collect::<QList<f64>>()),
            ROLE_CONTENT_HEIGHT => QVariant::from(&items.map(|i| self.border_box(i).height()).collect::<QList<f64>>()),
            ROLE_ANIMATED => QVariant::from(
                &items.map(|i| self.media_type(i) == pg_model::media::MediaType::Animated).collect::<QList<bool>>(),
            ),
            ROLE_PLAYER_TURNS => QVariant::from(&items.map(|i| self.player_turns(i).turns).collect::<QList<i32>>()),
            ROLE_PLAYER_MIRRORED => {
                QVariant::from(&items.map(|i| self.player_turns(i).mirrored).collect::<QList<bool>>())
            }
            _ => return None,
        })
    }

    /// The role names QML reads each role by (`roleNames`): `ROLE_NAMES`.
    pub fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in ROLE_NAMES {
            roles.insert(role, QByteArray::from(name));
        }
        roles
    }

    /// How many rows the grid lays the list out in (`rowCount`).
    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        qt_int(self.grid.rows().len())
    }

    /// The viewer's item changed (`viewing`, -1 when the viewer closes): the viewed values are read again, and a close
    /// is carried out (`viewer_closed`).
    pub fn set_viewing_holding(mut self: Pin<&mut Self>, value: i32) {
        if self.viewing == value {
            return;
        }
        let viewed = self.viewing;
        self.as_mut().rust_mut().viewing = value;
        self.as_mut().viewing_changed();
        self.as_mut().refresh_viewed();
        if value < 0 {
            self.as_mut().viewer_closed(viewed);
        }
    }

    /// The viewer closed on the item `viewed` (the window emits `closed(index)`, then `moved(-1)`). The selection is
    /// that item first, while the list it is in is still the one shown. A Reject written from the viewer asks for the
    /// list again, which takes the rejected file out of it. A list that waited under the viewer is put in on the lane, after
    /// the select the window queued at the close (`Command::Select`, which names an index of the list shown): the
    /// select runs against that list, and the new one could renumber it. Until then a list that comes waits as it did under
    /// the viewer (`under_viewer`). A list asked for again is newer, so it makes the waiting one stale, and that one is dropped.
    fn viewer_closed(mut self: Pin<&mut Self>, viewed: i32) {
        self.as_mut().rust_mut().viewer_closing = true;
        if self.is_item(viewed) {
            self.as_mut().set_current_item(viewed);
        }
        let asked = {
            let mut this = self.as_mut().rust_mut();
            core::mem::take(&mut this.reload_on_close)
        };
        if asked {
            self.as_mut().emit_list_reload_requested();
        }
        let window = self.qt_thread();
        pg_desktop_core::pump::deliver(&window, |model| model.viewer_left());
    }

    /// Where the view goes once a refreshed list is shown (`placeRequested`): `anchor`, the item that was at the view's top, to
    /// the top again; without one the current item, which the view had and still has; else -1, the top of the list.
    pub fn place_list(self: Pin<&mut Self>, anchor: i32) {
        let (item, contain) = if anchor >= 0 { (anchor, false) } else { (self.current, true) };
        self.place_requested(item, contain);
    }

    /// The view goes to `item`: contained in the view when `contain`, else with it at the view's top (`placeRequested`).
    pub fn place_at(self: Pin<&mut Self>, item: i32, contain: bool) {
        self.place_requested(item, contain);
    }

    /// The thumbnails' height changed: every row is signalled, since its cells' URLs are made for the new height.
    pub fn set_thumb_height(mut self: Pin<&mut Self>, height: ThumbHeight) {
        if Some(height) == self.thumb_height {
            return;
        }
        self.as_mut().rust_mut().thumb_height = Some(height);
        let rows = self.grid.rows().len();
        self.rows_changed(0..rows, &row_change_roles(true, false));
    }

    /// The selection (`current`) changed, from QML or from a new list: its text is read again.
    pub fn set_current_item(mut self: Pin<&mut Self>, value: i32) {
        if value == self.current {
            return;
        }
        self.as_mut().rust_mut().current = value;
        self.as_mut().current_changed();
        self.as_mut().refresh_derived();
    }

    /// The grid's values changed (the list, a turn, a rating, a border mark): what the views read from them is read
    /// again first, then the revision moves on, which the views follow.
    pub(super) fn bump_revision(mut self: Pin<&mut Self>) {
        self.as_mut().refresh_viewed();
        self.as_mut().refresh_derived();
        let revision = self.revision + 1;
        self.as_mut().set_revision(revision);
    }

    /// A file's details came in (`GalleryRust::read_details`): kept, and the values that show them are read again. A
    /// read asked for before the details were emptied is dropped.
    pub(super) fn details_read(mut self: Pin<&mut Self>, ticket: Ticket, file: FileId, details: Option<Details>) {
        {
            let mut this = self.as_mut().rust_mut();
            if !this.details_revisions.get().is_latest(ticket) {
                return;
            }
            if this.details_pending.get() == Some(file) {
                this.details_pending.set(None);
            }
            this.details.retain(|(id, _)| *id != file);
            this.details.insert(0, (file, details));
            this.details.truncate(2);
        }
        self.as_mut().refresh_derived();
        self.as_mut().refresh_viewed();
    }

    /// The status bar's selection text and the bordered count, the values the views call for.
    pub(super) fn refresh_derived(mut self: Pin<&mut Self>) {
        let selection = if self.current >= 0 {
            // The item's marks, in the order rating, verdict, fix mark, volume: the ones it has, separated by a space.
            let rating = self.rating(self.current);
            let verdict = u8::try_from(self.verdict(self.current)).unwrap_or(0);
            let mut marks: Vec<String> = Vec::new();
            if rating > 0 {
                marks.push(pg_wording::rating_symbol(u8::try_from(rating.clamp(0, 5)).unwrap_or(0)).to_string());
            }
            if verdict > 0 {
                marks.push(pg_wording::verdict_symbol(verdict).to_string());
            }
            if self.fix(self.current) {
                marks.push(pg_wording::FIX_SYMBOL.to_string());
            }
            if let Some(word) = pg_wording::selection_volume_word(self.volume_state(self.current)) {
                marks.push(word);
            }
            let symbol = marks.join(" ");
            pg_wording::ui(pg_wording::SELECTION_LINE, 0.0, &String::from(&self.info(self.current)), &symbol)
        } else {
            String::new()
        };
        self.as_mut().set_selection_info(QString::from(&selection));
        let bordered = self.bordered_count();
        self.as_mut().set_croppable(bordered);
        super::publish_shown(self.shown_file());
    }

    /// Sets what the viewer shows of its item (`viewing`), the viewed properties. Read again wherever what they show
    /// may have changed: when the item is set (`set_viewing_holding`), and before each change of `revision`. With no
    /// item (`-1`, the viewer closed) each reads as the item-less value (`""`, `0`, an empty rectangle, `-1` for a
    /// border line), which is what the viewer shows nothing with.
    pub(super) fn refresh_viewed(mut self: Pin<&mut Self>) {
        super::publish_shown(self.shown_file());
        let item = self.viewing;
        let key = self.image_key(item);
        let full = self.full_url(&key);
        self.as_mut().set_viewed_key(key);
        self.as_mut().set_viewed_full_url(full);
        let neighbours = self.keys_around(item, qt_int(REACH));
        self.as_mut().set_viewed_neighbour_keys(neighbours);
        let turns = self.pending_turns(item);
        self.as_mut().set_viewed_turns(turns);
        let rating = self.rating(item);
        self.as_mut().set_viewed_rating(rating);
        let width = self.full_width(item);
        self.as_mut().set_viewed_full_width(width);
        let height = self.full_height(item);
        self.as_mut().set_viewed_full_height(height);
        let kind = self.media_type(item);
        if self.viewed_kind != kind {
            self.as_mut().rust_mut().viewed_kind = kind;
            self.as_mut().viewed_kind_changed();
        }
        let player = self.player_turns(item);
        self.as_mut().set_viewed_player_turns(player.turns);
        self.as_mut().set_viewed_player_mirrored(player.mirrored);
        let file = pg_desktop_core::rows::file_real(self.file_at(item));
        self.as_mut().set_viewed_file_id(file);
        let info = self.info(item);
        self.as_mut().set_viewed_info(info);
        let border_box = self.border_box(item);
        self.as_mut().set_viewed_border_box(border_box);
        let top = self.border_rejected(item, Edge::Top);
        self.as_mut().set_viewed_rejected_top(top);
        let bottom = self.border_rejected(item, Edge::Bottom);
        self.as_mut().set_viewed_rejected_bottom(bottom);
        let left = self.border_rejected(item, Edge::Left);
        self.as_mut().set_viewed_rejected_left(left);
        let right = self.border_rejected(item, Edge::Right);
        self.as_mut().set_viewed_rejected_right(right);
        let marked = self.border_marked(item);
        self.as_mut().set_viewed_border_marked(marked);
        let verdict = self.verdict(item);
        self.as_mut().set_viewed_verdict(verdict);
        let fix = self.fix(item);
        self.as_mut().set_viewed_fix(fix);
        let volume = self.volume_state(item);
        self.as_mut().set_viewed_volume_state(i32::from(volume.code()));
        let note = self.volume_note(item);
        self.as_mut().set_viewed_volume_note(QString::from(&note));
        let fit = match (self.file_at(item), self.last_fit_error) {
            (Some(file), Some((fitted, code))) if fitted == file => code,
            _ => 0,
        };
        self.as_mut().set_viewed_fit_error(fit);
    }

    /// A fit of a file was made (`code`: 0) or failed with that error (the codes of `viewedFitError`, from the image
    /// provider's thread): the viewer's item shows it when it is the file.
    pub fn fit_outcome(mut self: Pin<&mut Self>, file: FileId, code: i32) {
        self.as_mut().rust_mut().last_fit_error = Some((file, code));
        if self.file_at(self.viewing) == Some(file) {
            self.as_mut().set_viewed_fit_error(code);
        }
    }

    /// Follows the mount table and the volume records: `volumes_changed` runs on each change, and once now, when the model
    /// registers (the registration queues a run at once). The registration lives as long as the model.
    pub(super) fn follow_volumes(mut self: Pin<&mut Self>) {
        if self.volumes.is_some() {
            return;
        }
        let model = self.qt_thread();
        let gate = Gate::new();
        let run = gate.clone();
        let registration = app::mount_events().register(gate, move || {
            let run = run.clone();
            pump::deliver(&model, move |model| {
                run.taken();
                model.volumes_changed();
            });
        });
        self.as_mut().rust_mut().volumes = Some(registration);
    }

    /// The mount table or the volume records changed: the legend is read again. When it differs, its states and notes are
    /// set (the cells look their volume's state up in them, so no row changes), and the viewer and the status bar read the
    /// legend again. A legend that is the same sets nothing.
    fn volumes_changed(mut self: Pin<&mut Self>) {
        let Some(legend) = changed_legend(&self.legend, Legend::of(&app::get().mount_watch().snapshot())) else {
            return;
        };
        let states: QList<i32> = legend.states().iter().map(|s| i32::from(s.code())).collect();
        let notes: QStringList = legend
            .states()
            .iter()
            .zip(legend.names())
            .map(|(state, name)| QString::from(&pg_wording::volume_note(*state, name.as_deref())))
            .collect();
        self.as_mut().set_volume_states(states);
        self.as_mut().set_volume_notes(notes);
        self.as_mut().rust_mut().legend = legend;
        self.as_mut().refresh_viewed();
        self.as_mut().refresh_derived();
    }
}

/// The legend the model holds after a change of the table: `next` when it differs from `held`, and `None` when it is the same,
/// which sets nothing and reads nothing again (`volumes_changed`). The notes are words of the names too, so a changed name
/// with the same states is a change.
fn changed_legend(held: &Legend, next: Legend) -> Option<Legend> {
    (next != *held).then_some(next)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    use pg_app::{Snapshot, VolumeRecords};
    use pg_catalog::VolumeRecord;
    use pg_platform::mounts::MountTable;

    use super::*;

    /// A legend of `table` with the volume rows `rows` (id, serial, label).
    fn legend(table: MountTable, rows: &[(i64, u64, &str)]) -> Legend {
        let rows = rows
            .iter()
            .map(|&(id, serial, label)| VolumeRecord { id, serial, label: label.to_string(), guid_path: String::new() })
            .collect();
        Legend::of(&Snapshot { table: Arc::new(table), records: Arc::new(VolumeRecords::new(rows)) })
    }

    /// A table that mounts nothing, with `unavailable` serials and `names` (serial, name) given as the records name them.
    fn table(unavailable: &[u64], names: &[(u64, &str)]) -> MountTable {
        let unavailable: BTreeSet<u64> = unavailable.iter().copied().collect();
        let names: BTreeMap<u64, String> = names.iter().map(|&(serial, name)| (serial, name.to_string())).collect();
        MountTable::empty(pg_platform::native::PATH_RULES).with_overlay(&unavailable, &names)
    }

    #[test]
    fn an_unchanged_legend_is_not_set_again() {
        let held = legend(table(&[], &[]), &[(1, 7, "Photos")]);
        assert_eq!(changed_legend(&held, legend(table(&[], &[]), &[(1, 7, "Photos")])), None);
    }

    #[test]
    fn an_unknown_table_is_a_legend_of_unread_volumes_and_the_first_read_changes_it() {
        let unknown = || MountTable::unknown(pg_platform::native::PATH_RULES);
        assert_eq!(changed_legend(&Legend::default(), legend(unknown(), &[])), None, "no volume, nothing to set");
        let held = legend(unknown(), &[(1, 7, "Photos")]);
        let read = legend(table(&[], &[]), &[(1, 7, "Photos")]);
        assert_eq!(changed_legend(&held, read.clone()), Some(read), "the cells ask again for what failed meanwhile");
    }

    #[test]
    fn a_changed_state_is_the_legend_to_hold() {
        let held = legend(table(&[], &[]), &[(1, 7, "Photos")]);
        let next = legend(table(&[7], &[]), &[(1, 7, "Photos")]);
        assert_eq!(changed_legend(&held, next.clone()), Some(next));
    }

    #[test]
    fn a_changed_name_with_the_same_states_is_a_change() {
        let held = legend(table(&[], &[(7, "Old")]), &[(1, 7, "Old")]);
        let next = legend(table(&[], &[(7, "New")]), &[(1, 7, "New")]);
        assert_eq!(changed_legend(&held, next.clone()), Some(next));
    }
}
