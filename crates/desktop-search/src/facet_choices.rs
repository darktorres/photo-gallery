//! One list facet of the filter bar as a model: a row per choice (a media type, a shape, an import status, a borders
//! value, a rating, or an extension of the folder), with the choice's count (how many files choosing it would show,
//! `countFacets()`, or 0 where the bar shows none) and whether the query has it. `facet` is the list (a `ChoiceFacet`
//! QML names), which `pg_client::facets::choices` turns into the rows. The query and the counts are both read from
//! `pg_desktop_shared::controller` (the counts as `Filters` last set them): `refresh` rebuilds the rows, and the filter bar calls it when
//! the query or the counts change.
use crate::bridges::facet_choices_state::Row;

use crate::bridges::facet_choices_bridge::qobject::{self, ChoiceFacet};

use core::pin::Pin;
use cxx_qt::CxxQtType;

use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QVariant};
use pg_client::facets::{Counts, choices};
use pg_client::input::key_of;
use pg_client::read::Read;
use pg_model::query::{ListFacet, Query};

use pg_desktop_core::rows::qt_int;
use pg_desktop_shared::controller;

const ROLE_KEY: i32 = 256;
const ROLE_LABEL: i32 = 257;
const ROLE_COUNT: i32 = 258;
const ROLE_CHOSEN: i32 = 259;
const ROLE_PENDING: i32 = 260;
const ROLE_FAILED: i32 = 261;

/// Counts saturate: the properties are ints, as QML's are. (`Filters` shows its totals with the same function.)
pub fn count(n: i64) -> i32 {
    qt_int(n.max(0))
}

/// The list facet a QML `FacetChoices.ChoiceFacet` value names (the bridge's enum, compared by its value).
pub fn list_facet(kind: ChoiceFacet) -> Option<ListFacet> {
    [
        (ChoiceFacet::Types, ListFacet::Types),
        (ChoiceFacet::Shapes, ListFacet::Shapes),
        (ChoiceFacet::Status, ListFacet::Status),
        (ChoiceFacet::Borders, ListFacet::Borders),
        (ChoiceFacet::Ratings, ListFacet::Ratings),
        (ChoiceFacet::Verdicts, ListFacet::Verdicts),
        (ChoiceFacet::Exts, ListFacet::Exts),
    ]
    .into_iter()
    .find(|(value, _)| *value == kind)
    .map(|(_, facet)| facet)
}

/// The rows of `facet` for a query and counts. A count that is not current (the folder's are pending, or kept from before a
/// change) shows as pending, not as a number; one that failed shows as failed. Neither shows a count of the last read.
fn rows(facet: ListFacet, query: &Query, counts: &Read<Counts, ()>) -> Vec<Row> {
    let empty = Counts::default();
    let pending = counts.is_pending();
    let failed = counts.failure().is_some();
    choices(facet, counts.value().unwrap_or(&empty))
        .into_iter()
        .map(|(choice, shown)| Row {
            chosen: query.has(&choice),
            label: pg_wording::choice_label(&choice),
            count: count(shown.unwrap_or(0)),
            pending: pending && shown.is_some(),
            failed: failed && shown.is_some(),
            key: key_of(&choice),
        })
        .collect()
}

/// The QML value of a list facet: the inverse of `list_facet`.
fn choice_of(facet: ListFacet) -> ChoiceFacet {
    match facet {
        ListFacet::Types => ChoiceFacet::Types,
        ListFacet::Shapes => ChoiceFacet::Shapes,
        ListFacet::Status => ChoiceFacet::Status,
        ListFacet::Borders => ChoiceFacet::Borders,
        ListFacet::Ratings => ChoiceFacet::Ratings,
        ListFacet::Verdicts => ChoiceFacet::Verdicts,
        ListFacet::Exts => ChoiceFacet::Exts,
    }
}

impl qobject::FacetChoices {
    /// The list the rows are, as QML's `ChoiceFacet` value.
    pub fn get_facet(&self) -> ChoiceFacet {
        choice_of(self.facet)
    }

    /// Sets the list the rows are (Types until it is set), and rebuilds the rows.
    pub fn set_facet(mut self: Pin<&mut Self>, value: ChoiceFacet) {
        self.as_mut().rust_mut().facet = list_facet(value).unwrap_or(ListFacet::Types);
        self.refresh();
    }

    /// Rebuilds the rows from the listing's query and the counts, and tells the view of the change.
    pub fn refresh(mut self: Pin<&mut Self>) {
        let query = controller::listing().query;
        let counts = controller::counts();
        let rows = rows(self.facet, &query, &counts);
        // A list whose rows are as they were is not reset: the chips it shows don't redraw for a count that didn't move.
        if rows == self.rows {
            return;
        }
        // The same choices in the same order (only a count or a chosen mark moved): the rows are signalled as changed, not
        // reset. A reset destroys the chip delegates, and with them the chip that has the keyboard focus.
        let same_choices = rows.len() == self.rows.len()
            && rows.iter().zip(&self.rows).all(|(new, old)| new.key == old.key && new.label == old.label);
        if same_choices {
            let last = rows.len().checked_sub(1);
            self.as_mut().rust_mut().rows = rows;
            if let Some(last) = last {
                let root = QModelIndex::default();
                let (top, bottom) = (self.index(0, 0, &root), self.index(qt_int(last), 0, &root));
                let roles = [ROLE_COUNT, ROLE_CHOSEN, ROLE_PENDING, ROLE_FAILED];
                self.as_mut().data_changed(&top, &bottom, &QList::from(roles.as_slice()));
            }
            return;
        }
        self.as_mut().begin_reset_model();
        self.as_mut().rust_mut().rows = rows;
        self.as_mut().end_reset_model();
    }

    /// The value of `role` for the row `index`: its key, label, count, chosen, pending or failed role.
    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(row) = usize::try_from(index.row()).ok().and_then(|i| self.rows.get(i)) else {
            return QVariant::default();
        };
        match role {
            ROLE_KEY => QVariant::from(&QString::from(&row.key)),
            ROLE_LABEL => QVariant::from(&QString::from(&row.label)),
            ROLE_COUNT => QVariant::from(&row.count),
            ROLE_CHOSEN => QVariant::from(&row.chosen),
            ROLE_PENDING => QVariant::from(&row.pending),
            ROLE_FAILED => QVariant::from(&row.failed),
            _ => QVariant::default(),
        }
    }

    /// The names of the roles the view reads a row by (`key`, `label`, `count`, `chosen`, `pending`, `failed`).
    pub fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (ROLE_KEY, "key"),
            (ROLE_LABEL, "label"),
            (ROLE_COUNT, "count"),
            (ROLE_CHOSEN, "chosen"),
            (ROLE_PENDING, "pending"),
            (ROLE_FAILED, "failed"),
        ] {
            roles.insert(role, QByteArray::from(name));
        }
        roles
    }

    /// The number of rows (the list is flat, so the parent is not used).
    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        qt_int(self.rows.len())
    }

    /// The largest count among the rows whose count is current (`largest_of`): what a bar is drawn against.
    pub fn largest(&self) -> i32 {
        largest_of(&self.rows)
    }

    /// How many rows the list has.
    pub fn size(&self) -> i32 {
        qt_int(self.rows.len())
    }

    /// The label of row `row` (`label_at_of`).
    pub fn label_at(&self, row: i32) -> QString {
        QString::from(&label_at_of(&self.rows, row))
    }

    /// The count of row `row` (`count_at_of`).
    pub fn count_at(&self, row: i32) -> i32 {
        count_at_of(&self.rows, row)
    }
}

/// The largest count among the rows whose count is current (not pending, not failed); 0 when none is. A bar in the panel's
/// "count bars" style is its count's share of this.
pub fn largest_of(rows: &[Row]) -> i32 {
    rows.iter().filter(|row| !row.pending && !row.failed).map(|row| row.count).max().unwrap_or(0)
}

/// The label of row `row` (`""` when there is none): what a search among the choices reads.
pub fn label_at_of(rows: &[Row], row: i32) -> String {
    row_at(rows, row).map_or_else(String::new, |found| found.label.clone())
}

/// The count of row `row` (0 when there is none); a row still pending or failed has the count it was last given.
pub fn count_at_of(rows: &[Row], row: i32) -> i32 {
    row_at(rows, row).map_or(0, |found| found.count)
}

fn row_at(rows: &[Row], row: i32) -> Option<&Row> {
    usize::try_from(row).ok().and_then(|at| rows.get(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(count: i32, pending: bool, failed: bool) -> Row {
        Row { key: String::new(), label: String::new(), count, chosen: false, pending, failed }
    }

    #[test]
    fn the_largest_count_is_among_the_current_rows_only() {
        assert_eq!(largest_of(&[]), 0);
        assert_eq!(
            largest_of(&[row(3, false, false), row(7, false, false), row(9, true, false)]),
            7,
            "a pending count is not one"
        );
        assert_eq!(largest_of(&[row(12, false, true), row(2, false, false)]), 2, "a failed count is not one");
    }

    #[test]
    fn a_row_is_read_by_its_position_and_a_missing_one_is_empty() {
        let rows =
            [Row { key: "a".into(), label: "Alpha".into(), count: 4, chosen: false, pending: false, failed: false }];
        assert_eq!(label_at_of(&rows, 0), "Alpha");
        assert_eq!(count_at_of(&rows, 0), 4);
        assert_eq!(label_at_of(&rows, 1), "");
        assert_eq!(count_at_of(&rows, 1), 0);
        assert_eq!(label_at_of(&rows, -1), "", "a negative position is no row");
        assert_eq!(count_at_of(&rows, -1), 0);
    }

    #[test]
    fn every_list_facet_has_its_qml_value_and_back() {
        // A facet with no QML value falls back to Types in `set_facet`, which would show the wrong choices silently.
        for facet in pg_client::facets::ALL {
            assert_eq!(list_facet(choice_of(facet)), Some(facet));
        }
    }
}
