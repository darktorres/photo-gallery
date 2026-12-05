//! The filter bar's query: the files a `query::Query` keeps, edited through typed calls
//! (`pg_model::query`'s editing API), so the QML never builds or reads it, and the counts next to the choices
//! (`browse::read::facets`). The query is the listing's (`pg_desktop_shared::controller`): this object edits it and shows its properties,
//! and the list facets' rows are `FacetChoices` (facet_choices.rs), which read the query and the counts directly. FilterBar.qml
//! makes one and is the only QML that calls into it.
use crate::bridges::filters_state::FiltersRust;

use crate::bridges::filters_bridge::qobject::{self, ListFacetKind};

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use pg_client::input::parse_number;
use pg_model::date::Day;
use pg_model::facets::Facets;
use pg_model::query::{ListFacet, Query};

use pg_client::facets::Counts;
use pg_client::input::{Edge, Field, bound_is_valid, choice, tri_index, tri_of_index};
use pg_client::read::Read;
use pg_client::revision::{Revisions, Ticket};

use crate::facet_choices::count;
use pg_desktop_core::rows::{qt_int, row_of, to_row};
use pg_desktop_shared::controller;

impl Default for FiltersRust {
    /// The query the window starts with (the listing's).
    fn default() -> FiltersRust {
        let q = controller::listing().query;
        FiltersRust {
            active: qt_int(q.active()),
            name: QString::from(&q.name),
            duplicates_index: duplicates_index(q.duplicates),
            border_marked_index: review_index(q.border_marked),
            fix_index: fix_index(q.fix),
            total: 0,
            matching: 0,
            counts_pending: true,
            counts_failed: false,
            description: QString::from(&pg_wording::describe(&q)),
            facets: Read::Pending,
            revisions: Revisions::default(),
            bar_open: false,
        }
    }
}

/// The duplicates box lists "with a duplicate" first.
const DUPLICATES_FIRST: bool = true;
/// The review box lists "borders not marked" first.
const REVIEW_FIRST: bool = false;
/// The fix box lists "needs work" first.
const FIX_FIRST: bool = true;

/// The duplicates box's index for a query's choice: 0 either way, 1 with a duplicate, 2 without one.
fn duplicates_index(d: Option<bool>) -> i32 {
    to_row(Some(tri_index(d, DUPLICATES_FIRST)))
}

/// The review box's index for a query's choice: 0 either way, 1 borders not marked, 2 borders marked.
fn review_index(marked: Option<bool>) -> i32 {
    to_row(Some(tri_index(marked, REVIEW_FIRST)))
}

/// The fix box's index for a query's choice: 0 either way, 1 marked as needing work, 2 not marked.
fn fix_index(fix: Option<bool>) -> i32 {
    to_row(Some(tri_index(fix, FIX_FIRST)))
}

impl qobject::Filters {
    /// After the query changed: the properties that show it, and the counts the choices show.
    fn sync(mut self: Pin<&mut Self>) {
        let q = controller::listing().query;
        // The choices' counts follow the folder's read and the query (`publish`).
        self.as_mut().publish(&q);
        // The generated setters notify only on a change.
        self.as_mut().set_name(QString::from(&q.name));
        self.as_mut().set_duplicates_index(duplicates_index(q.duplicates));
        self.as_mut().set_border_marked_index(review_index(q.border_marked));
        self.as_mut().set_fix_index(fix_index(q.fix));
        let description = QString::from(&pg_wording::describe(&q));
        self.as_mut().set_active(qt_int(q.active()));
        self.as_mut().set_description(description);
    }

    /// The user changed the query: the listing takes it (its policy, `listing::dispatch`), then the bar shows it and
    /// `edited` asks for the list after its pause. The session is saved when that list is shown, not per key.
    fn edit(mut self: Pin<&mut Self>, change: impl FnOnce(&mut Query)) {
        let before = controller::listing().query;
        let mut query = before.clone();
        change(&mut query);
        // A change that leaves the query as it was (a bound typed to the value it had) asks for nothing: no new list.
        if query != before {
            self.as_mut().set_query(query);
        }
    }

    fn set_query(mut self: Pin<&mut Self>, query: Query) {
        controller::query_changed(query);
        // The counts of the query before are stale until a count for this one comes in (`apply_facets`).
        self.as_mut().ask_facets();
        self.as_mut().sync();
        self.as_mut().count_if_needed();
        self.edited();
    }

    /// The folder or the query changed (or a saved view was applied): the bar shows the query again, and its counts are asked
    /// for anew.
    pub fn reload(mut self: Pin<&mut Self>) {
        // The folder or the query may have changed: the counts shown are pending until the new ones are in, and a count
        // asked for before this is dropped (its revision is older), so it can't stand for the new listing.
        self.as_mut().rust_mut().revisions.supersede();
        self.as_mut().ask_facets();
        self.as_mut().sync();
        self.as_mut().loaded();
        self.as_mut().count_if_needed();
    }

    /// A newer count is asked for: the folder's counts kept are stale until it comes in (`Read::ask`).
    fn ask_facets(mut self: Pin<&mut Self>) {
        let mut this = self.as_mut().rust_mut();
        let asked = std::mem::take(&mut this.facets).ask();
        this.facets = asked;
    }

    /// Publishes the counts the choices show, from the folder's read and `q`: pending while the read is not current (kept
    /// counts are not shown as current), failed when it failed, and the counts when it is current.
    fn publish(mut self: Pin<&mut Self>, q: &Query) {
        let counts = match &self.facets {
            Read::Pending => Read::Pending,
            Read::Ready(facets) => Read::Ready(counts_of(facets, q)),
            Read::Stale(facets) => Read::Stale(counts_of(facets, q)),
            Read::Failed(()) => Read::Failed(()),
        };
        self.as_mut().set_counts_pending(counts.is_pending());
        self.as_mut().set_counts_failed(counts.failure().is_some());
        controller::set_counts(counts);
    }

    /// The user typed a name: the query takes it, if it changed.
    pub fn edit_name(self: Pin<&mut Self>, value: &QString) {
        let name = value.to_string().trim().to_string();
        if name != controller::listing().query.name {
            self.edit(|q| q.name = name);
        }
    }

    /// The user chose a duplicates index: the query takes its choice, if it changed.
    pub fn choose_duplicates(self: Pin<&mut Self>, index: i32) {
        let duplicates = row_of(index).and_then(|i| tri_of_index(i, DUPLICATES_FIRST));
        if duplicates != controller::listing().query.duplicates {
            self.edit(|q| q.duplicates = duplicates);
        }
    }

    /// The user chose a review index: the query takes its choice, if it changed.
    pub fn choose_border_marked(self: Pin<&mut Self>, index: i32) {
        let marked = row_of(index).and_then(|i| tri_of_index(i, REVIEW_FIRST));
        if marked != controller::listing().query.border_marked {
            self.edit(|q| q.border_marked = marked);
        }
    }

    /// The user chose the fix box's index: the query takes its choice, if it changed.
    pub fn choose_fix(self: Pin<&mut Self>, index: i32) {
        let fix = row_of(index).and_then(|i| tri_of_index(i, FIX_FIRST));
        if fix != controller::listing().query.fix {
            self.edit(|q| q.fix = fix);
        }
    }

    /// The user chose or unchose a value of a list facet: `facet` is the `ListFacetKind` value as an int (`kind_of`).
    pub fn toggle(self: Pin<&mut Self>, facet: i32, value: &QString) {
        let value = value.to_string();
        if let Some(choice) = kind_of(facet).and_then(list_facet).and_then(|facet| choice(facet, &value)) {
            self.edit(|q| q.toggle(choice));
        }
    }

    /// `field` is the bound's field's index in `input::Field::ALL` (not a list facet).
    pub fn bound(&self, field: i32, end: i32) -> QString {
        let query = controller::listing().query;
        let text = match (row_of(field).and_then(Field::from_index), row_of(end).and_then(Edge::from_index)) {
            (Some(Field::Range(f)), Some(e)) => query.number(f, e.number()).map(|v| v.to_string()),
            (Some(Field::Day(f)), Some(e)) => query.day(f, e.day()).map(|d| d.to_string()),
            _ => None,
        };
        QString::from(&text.unwrap_or_default())
    }

    /// A bound typed as text: an empty field is no bound; text that doesn't parse (mid-typing, "5x") keeps the bound it
    /// had, so the list is not widened by it (the field shows the text in red, `bound_valid`).
    pub fn set_bound(self: Pin<&mut Self>, field: i32, end: i32, text: &QString) {
        let text = text.to_string();
        let empty = text.trim().is_empty();
        match (row_of(field).and_then(Field::from_index), row_of(end).and_then(Edge::from_index)) {
            (Some(Field::Range(f)), Some(e)) => {
                let value = parse_number(&text);
                if empty || value.is_some() {
                    self.edit(|q| q.set_number(f, e.number(), value));
                }
            }
            (Some(Field::Day(f)), Some(e)) => {
                let value = Day::parse(&text);
                if empty || value.is_some() {
                    self.edit(|q| q.set_day(f, e.day(), value));
                }
            }
            _ => {}
        }
    }

    /// Whether text typed for a bound's field is empty or parses (`input::bound_is_valid`).
    pub fn bound_valid(&self, field: i32, text: &QString) -> bool {
        row_of(field).and_then(Field::from_index).is_some_and(|f| bound_is_valid(f, &text.to_string()))
    }

    /// Filters nothing: the query is cleared, and the bar shows it.
    pub fn clear(mut self: Pin<&mut Self>) {
        // A count in flight is for the query being cleared: it is not taken for the cleared one.
        self.as_mut().rust_mut().revisions.supersede();
        // The counts of the query cleared are not republished: they are pending until a count for the cleared query comes in.
        self.as_mut().rust_mut().facets = Read::Pending;
        controller::query_changed(Query::default());
        self.as_mut().sync();
        self.as_mut().loaded();
        self.edited();
    }

    /// The filter bar opened or closed (the window reports it). Opening it counts the choices.
    pub fn set_bar_open(mut self: Pin<&mut Self>, open: bool) {
        if self.bar_open != open {
            self.as_mut().rust_mut().bar_open = open;
            if open {
                self.count_facets();
            }
        }
    }

    /// The counts are asked for while the bar is open or a filter is set; otherwise they are not computed, since nothing
    /// shows them.
    pub fn count_if_needed(self: Pin<&mut Self>) {
        if self.bar_open || self.active > 0 {
            self.count_facets();
        }
    }

    /// Counts the files of the listed folder for the query, off the GUI thread: the counts come in later, and `counted` says so.
    pub fn count_facets(mut self: Pin<&mut Self>) {
        let ticket = self.as_mut().rust_mut().revisions.issue();
        let listing = controller::listing();
        let filters = self.qt_thread();
        let shown = pg_platform::native::PATH_RULES.display_merged(&listing.folder);
        pg_desktop_core::app::session().facets(listing.folder, listing.recursive, listing.query, move |facets| {
            // A count that couldn't be read is said as failed (the choices show a failed mark), and the inbox says why.
            let read: Read<Facets, ()> =
                pg_desktop_core::app::observe_result(pg_model::notice::Op::Facets, facets, |e| {
                    pg_model::notice::Notice::FacetsFailed {
                        error: pg_model::notice::tidy(
                            &format!("{shown}: {}", pg_model::error::chain(e)),
                            pg_model::notice::ERROR_CAP,
                        ),
                    }
                })
                .map_err(|_| ())
                .into();
            pg_desktop_core::pump::deliver(&filters, move |filters| filters.apply_facets(ticket, read));
        });
    }

    /// The counts arrived, for the newest read asked for (`ticket`): published, with the totals when they came in. A failed
    /// read shows as failed, and the totals keep the last ones read (the bar shows its failed mark, not those).
    fn apply_facets(mut self: Pin<&mut Self>, ticket: Ticket, read: Read<Facets, ()>) {
        if !self.revisions.is_latest(ticket) {
            return;
        }
        let totals = read.value().map(|facets| (count(facets.total), count(facets.matching)));
        self.as_mut().rust_mut().facets = read;
        self.as_mut().publish(&controller::listing().query);
        if let Some((total, matching)) = totals {
            self.as_mut().set_total(total);
            self.as_mut().set_matching(matching);
        }
        self.counted();
    }
}

/// The counts the choices show, from a folder's read and the query: the catalog's counts, with the query's extensions the
/// folder lacks at 0 (`Counts::new`).
fn counts_of(facets: &Facets, q: &Query) -> Counts {
    Counts::new(facets.types.clone(), facets.borders.clone(), facets.verdicts.clone(), &facets.exts, q)
}

/// The `ListFacetKind` a QML `Filters.ListFacetKind` value names: the int of the enum's value, in declaration order.
fn kind_of(value: i32) -> Option<ListFacetKind> {
    [
        ListFacetKind::Types,
        ListFacetKind::Shapes,
        ListFacetKind::Status,
        ListFacetKind::Borders,
        ListFacetKind::Ratings,
        ListFacetKind::Verdicts,
        ListFacetKind::Exts,
    ]
    .into_iter()
    .nth(usize::try_from(value).ok()?)
}

/// The list facet a QML `Filters.ListFacetKind` value names (the bridge's enum, compared by its value).
fn list_facet(kind: ListFacetKind) -> Option<ListFacet> {
    [
        (ListFacetKind::Types, ListFacet::Types),
        (ListFacetKind::Shapes, ListFacet::Shapes),
        (ListFacetKind::Status, ListFacet::Status),
        (ListFacetKind::Borders, ListFacet::Borders),
        (ListFacetKind::Ratings, ListFacet::Ratings),
        (ListFacetKind::Verdicts, ListFacet::Verdicts),
        (ListFacetKind::Exts, ListFacet::Exts),
    ]
    .into_iter()
    .find(|(value, _)| *value == kind)
    .map(|(_, facet)| facet)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_names_the_facet_at_its_index_in_the_bars_order() {
        // The QML enum's int is the index in the bar's order: a facet inserted out of place shows another's choices.
        for (i, facet) in pg_client::facets::ALL.into_iter().enumerate() {
            let kind = kind_of(i32::try_from(i).unwrap()).unwrap();
            assert_eq!(list_facet(kind), Some(facet), "index {i}");
        }
        assert!(kind_of(i32::try_from(pg_client::facets::ALL.len()).unwrap()).is_none());
    }
}
