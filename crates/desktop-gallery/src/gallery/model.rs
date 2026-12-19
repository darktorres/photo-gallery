//! The model's plumbing: the rows Qt reads, a list arriving and shown, the layout, and the values the views
//! follow (the selection's text, the viewer's item, the revision).

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QStringList, QVariant};
use pg_client::grid::{Arrival, Changed, Plan, Shape};
use pg_client::revision::Ticket;
use pg_model::details::Details;
use pg_model::detection::Edge;
use pg_model::grid::Entry;
use pg_model::ids::FileId;
use pg_model::notice::Notice;
use pg_model::size::ThumbHeight;

use super::qobject;
use super::roles::{
    ROLE_ANIMATED, ROLE_ASPECTS, ROLE_BADGES, ROLE_BORDERS_MARKED, ROLE_CONTENT_HEIGHT, ROLE_CONTENT_WIDTH,
    ROLE_CONTENT_X, ROLE_CONTENT_Y, ROLE_COUNT, ROLE_FIRST, ROLE_FIXES, ROLE_HEIGHT, ROLE_IDS, ROLE_IMAGE_ASPECTS,
    ROLE_NAMES, ROLE_PLAYER_MIRRORED, ROLE_PLAYER_TURNS, ROLE_RATINGS, ROLE_SPOKEN_NAMES, ROLE_THUMB_URLS,
    ROLE_THUMBHASH_URLS, ROLE_VERDICTS, ROLE_VOLUME_IDS, row_change_roles,
};
use crate::bridges::gallery_state::turned_entries;
use pg_app::Legend;
use pg_desktop_core::app;
use pg_desktop_core::mount_events::Gate;
use pg_desktop_core::pump;
use pg_desktop_core::rows::{qt_int, qt_int_exact};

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

    /// Show the files of `listing` (a merged folder, with or without its subfolders, that pass its query, in its
    /// order). The list arrives later (`loaded`). With `keep` (the same listing, refreshed), the selection and `anchor`
    /// stay with their files; otherwise the selection is cleared. `generation` is the controller's for this list
    /// (`Command::OpenList`): the grid shows it only while it is the newest asked for, and once it is shown the window
    /// reports it back (`APPLIED`, `Shell::list_shown`).
    pub fn open_listing(mut self: Pin<&mut Self>, listing: pg_model::view::Listing, keep: bool, generation: u64) {
        let loading = self.loading;
        self.as_mut().rust_mut().grid.set_hides_rejected(listing.query.hides_rejected());
        self.as_mut().rust_mut().grid.request(keep, loading, generation);
        // A list held for the viewer is stale now: the one asked for is loading.
        let holding = self.grid.is_held();
        self.as_mut().set_holding(holding);
        self.as_mut().set_loading(true);
        let pg_model::view::Listing { folder, recursive, sort, query } = listing;
        let model = self.qt_thread();
        // The folder's name leads the failure, unless the folder has none (all folders): then the error stands alone.
        let shown = pg_platform::native::PATH_RULES.display_merged(&folder);
        let label = if shown.is_empty() { String::new() } else { format!("{shown}: ") };
        pg_desktop_core::app::session().grid(folder, recursive, query, sort, move |listed| {
            let read = pg_desktop_core::app::observe_result(pg_model::notice::Op::Listing, listed, |e| {
                pg_model::notice::Notice::ListingFailed {
                    error: pg_model::notice::tidy(
                        &format!("{label}{}", pg_model::error::chain(e)),
                        pg_model::notice::ERROR_CAP,
                    ),
                }
            });
            match read {
                // The hidden count comes with the list: noted before the list is applied, which `show_list` takes it from.
                Ok(listed) => pg_desktop_core::pump::deliver(&model, move |mut model| {
                    model.as_mut().rust_mut().grid.note_hidden(generation, listed.hidden);
                    model.apply(generation, listed.entries)
                }),
                Err(_) => pg_desktop_core::pump::deliver(&model, move |model| model.apply_failed(generation)),
            }
        });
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
    /// list again, which takes the rejected file out of it. A list held under the viewer is applied on the lane, after
    /// the select the window queued at the close (`Command::Select`, which names an index of the list shown): the
    /// select runs against that list, and the held list could renumber it. A list asked for again is newer, so it
    /// makes the held one stale, and that one is dropped.
    fn viewer_closed(mut self: Pin<&mut Self>, viewed: i32) {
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
        pg_desktop_core::pump::deliver(&window, |model| model.apply_held());
    }

    /// Applies the list that waited under the viewer, if one did (`Grid::release_held`).
    fn apply_held(mut self: Pin<&mut Self>) {
        if let Some((generation, entries)) = self.as_mut().rust_mut().grid.release_held() {
            self.apply(generation, entries);
        }
    }

    /// Show a list `open_listing` asked for, unless a newer one was asked for since; while the viewer is open, when
    /// it closes. The files edited while it loaded are read again first, on the point lane (`arrived`).
    pub(super) fn apply(mut self: Pin<&mut Self>, generation: u64, entries: Vec<Entry>) {
        let viewing = self.viewing >= 0;
        let arrival = self.as_mut().rust_mut().grid.arrive(generation, entries, viewing);
        self.as_mut().arrived(generation, arrival);
    }

    /// What `Grid::arrive` or `Grid::reloaded` said of a list: shown when it is ready, its edited files read again when
    /// they wait, and held or dropped otherwise.
    fn arrived(mut self: Pin<&mut Self>, generation: u64, arrival: Arrival) {
        let holding = self.grid.is_held();
        self.as_mut().set_holding(holding);
        match arrival {
            Arrival::Ready(entries) => self.as_mut().show_list(generation, entries),
            Arrival::Reloading(reads) => {
                let window = self.qt_thread();
                app::get().point().entries(reads, move |read| {
                    pg_desktop_core::pump::deliver(&window, move |window| window.reloaded(generation, read));
                });
            }
            Arrival::Stale | Arrival::Held => {}
        }
    }

    /// The edited files' entries as the catalog has them now: the list finishes with them. A file that can't be read is
    /// shown with the entry it had, and the inbox says why (`Notice::ReloadFailed`).
    fn reloaded(
        mut self: Pin<&mut Self>,
        generation: u64,
        read: pg_app::Result<Vec<(FileId, pg_app::Result<Vec<Entry>>)>>,
    ) {
        let read = match read {
            Ok(read) => read,
            Err(e) => {
                app::post(Notice::ReloadFailed { error: pg_model::notice::error_text(&e) });
                Vec::new()
            }
        };
        let fresh: Vec<Entry> = read
            .into_iter()
            .flat_map(|(_, entries)| match entries {
                Ok(entries) => entries,
                Err(e) => {
                    app::post(Notice::ReloadFailed { error: pg_model::notice::error_text(&e) });
                    Vec::new()
                }
            })
            .collect();
        let viewing = self.viewing >= 0;
        let arrival = self.as_mut().rust_mut().grid.reloaded(generation, fresh, viewing);
        self.as_mut().arrived(generation, arrival);
    }

    /// Shows a list that is ready: its turns pressed on the files it reads count in it (`settle_turns`).
    fn show_list(mut self: Pin<&mut Self>, generation: u64, entries: Vec<Entry>) {
        // The turns pressed on the files the list reads count in it (`settle_turns`), against the entries shown now: the
        // ones with a turn queued, the only ones it can take, so the copy is as large as the turns and not the list.
        let turned = turned_entries(self.grid.entries());
        let entries = self.as_mut().rust_mut().settle_turns(entries, |id| turned.get(&id).copied());
        self.as_mut().about_to_load();
        let keep = self.grid.keep();
        // The anchor is the item's, which its link names: a file at two links is two items.
        let anchor = self.link_at(self.anchor);
        let count = qt_int(entries.len());
        // A refreshed list (the same listing read again) ends the refresh that asked for it.
        if keep {
            super::refresh_shown(entries.len());
        }
        let shown = {
            let mut this = self.as_mut().rust_mut();
            this.forget_details();
            this.grid.swap_entries(entries)
        };
        // The list the window shows from now on: what its `ListShown` reports (`Shell::list_shown`).
        super::APPLIED.with(|applied| applied.set(Some(generation)));
        // A list whose read failed (`apply_failed`) is shown as failed; any other list is not.
        let failed = self.as_mut().rust_mut().failed_generation.take() == Some(generation);
        self.as_mut().set_listing_failed(failed);
        // The rejects the list hides: its own count. A failed list kept in place of the one before keeps that count
        // while the hide is the same (`keeps_hidden`); any other failed list shows none.
        let taken = self.as_mut().rust_mut().grid.take_hidden(generation);
        // A list read in full came with its count (`note_hidden`, before it was applied); only a failed read may not.
        debug_assert!(taken.is_some() || failed, "a list read in full came with its hidden count");
        match taken {
            Some(hidden) => self.as_mut().set_hidden(qt_int(hidden)),
            None if !(failed && keep && self.grid.keeps_hidden()) => self.as_mut().set_hidden(0),
            None => {}
        }
        self.as_mut().set_count(count);
        // The same folder read again: only the rows that changed change.
        let changed = if keep { Changed::List(&shown) } else { Changed::All };
        let plan = self.as_mut().rust_mut().grid.plan(changed);
        self.as_mut().show(plan);
        // Before the turns are read again: they aren't on their way any more.
        self.as_mut().set_loading(false);
        if self.as_mut().rust_mut().grid.take_turned() {
            self.as_mut().refresh_turned();
        }
        // The selection stays with its item; if the item left the list (rated out of "Unrated"), the nearest one still
        // listed after it, else before it (`selection_after` reads the list it replaced).
        let selection = self.grid.selection_after(&shown, keep, pg_desktop_core::rows::row_of(self.current), anchor);
        self.as_mut().set_current_item(pg_desktop_core::rows::to_row(selection.current));
        self.as_mut().set_anchor(-1);
        self.as_mut().bump_revision();
        pg_trace::pg_stage_list_shown();
        self.loaded(pg_desktop_core::rows::to_row(selection.anchor));
    }

    /// Where the view goes once a list is shown (`placeRequested`): the current item, which is contained in the view; else
    /// `anchor`, the item the list was given, at the view's top; else -1, the top of the list.
    pub fn place_list(self: Pin<&mut Self>, anchor: i32) {
        let (item, contain) = if self.current >= 0 { (self.current, true) } else { (anchor, false) };
        self.place_requested(item, contain);
    }

    /// Lays the list out at `width` and `row_height`. The view does not move: the window places it (`place_at`), on the
    /// item it holds across the change. The cells are spaced by [`pg_client::layout::GAP`].
    pub fn relayout(mut self: Pin<&mut Self>, width: f64, row_height: f64) {
        let plan = {
            let mut this = self.as_mut().rust_mut();
            this.grid.set_size(width, row_height, pg_client::layout::GAP);
            this.grid.plan(Changed::Nothing)
        };
        self.show(plan);
    }

    /// The view goes to `item`: contained in the view when `contain`, else with it at the view's top (`placeRequested`).
    pub fn place_at(self: Pin<&mut Self>, item: i32, contain: bool) {
        self.place_requested(item, contain);
    }

    /// Puts a laid-out list in (`Grid::plan`). A reset, an insert or a remove is made around the change of the rows,
    /// as Qt wants it; then each row that changed in place is sent its changed roles, in one change per run of rows.
    /// The others keep their delegates: ListView keeps the first row in view where it is through them, where a reset
    /// takes the view to the top and fills it there.
    pub(super) fn show(mut self: Pin<&mut Self>, plan: Plan) {
        let root = QModelIndex::default();
        let updates = match plan.shape() {
            Shape::Reset => {
                self.as_mut().begin_reset_model();
                let updates = self.as_mut().rust_mut().grid.commit(plan);
                self.as_mut().end_reset_model();
                updates
            }
            Shape::Insert(rows) => {
                self.as_mut().begin_insert_rows(&root, qt_int(rows.start), qt_int(rows.end) - 1);
                let updates = self.as_mut().rust_mut().grid.commit(plan);
                self.as_mut().end_insert_rows();
                updates
            }
            Shape::Remove(rows) => {
                self.as_mut().begin_remove_rows(&root, qt_int(rows.start), qt_int(rows.end) - 1);
                let updates = self.as_mut().rust_mut().grid.commit(plan);
                self.as_mut().end_remove_rows();
                updates
            }
            Shape::Same => self.as_mut().rust_mut().grid.commit(plan),
        };
        // A row's span or items, and its height, are signalled as they changed: a span or items change names the row's
        // values, one role each, the count last (`row_change_roles`).
        for update in updates {
            let (top, bottom) =
                (self.index(qt_int(update.rows.start), 0, &root), self.index(qt_int(update.rows.end) - 1, 0, &root));
            let roles = row_change_roles(update.span || update.items, update.height);
            if !roles.is_empty() {
                self.as_mut().data_changed(&top, &bottom, &QList::from(roles.as_slice()));
            }
        }
    }

    /// The thumbnails' height changed: each row gets a new version, and its row (its cells' URLs are made for the new
    /// height) is signalled once.
    pub fn set_thumb_height(mut self: Pin<&mut Self>, height: ThumbHeight) {
        if Some(height) == self.thumb_height {
            return;
        }
        self.as_mut().rust_mut().thumb_height = Some(height);
        let rows = self.as_mut().rust_mut().grid.touch_all();
        self.signal_values_changed(0..rows);
    }

    /// Items changed (rated, turned, marked) without changing shape: their rows are signalled once, with their new
    /// version (its values, `row_change_roles`).
    pub(super) fn items_changed(mut self: Pin<&mut Self>, items: &[usize]) {
        let rows = self.as_mut().rust_mut().grid.touch(items);
        self.signal_values_changed(rows);
    }

    /// Signals each of these rows as changed in its values (`row_change_roles`, the count last).
    fn signal_values_changed(mut self: Pin<&mut Self>, rows: impl IntoIterator<Item = usize>) {
        let roles = row_change_roles(true, false);
        for row in rows {
            let index = self.index(qt_int(row), 0, &QModelIndex::default());
            self.as_mut().data_changed(&index, &index, &QList::from(roles.as_slice()));
        }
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

    /// A list asked for could not be read (`open_listing`; the failure is posted there). It is applied as a failed list:
    /// a refresh of the folder shown keeps its photos as they are, and any other listing shows none, so the photos of the
    /// folder before never stand under the name of the one that failed. A list asked for since is left to its own read.
    pub(super) fn apply_failed(mut self: Pin<&mut Self>, generation: u64) {
        if generation != self.grid.generation() {
            return;
        }
        self.as_mut().rust_mut().failed_generation = Some(generation);
        let entries = if self.grid.keep() { self.grid.entries().to_vec() } else { Vec::new() };
        self.apply(generation, entries);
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
        let neighbours = self.keys_around(item, 4);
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
