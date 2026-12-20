//! What a change of the list shown sends to the view: how its rows change (`Shape`), which rows changed in place (`Update`), and
//! both together with the rows renumbered (`Changes`). The grid's plans and the refreshes both speak in them, and they depend on
//! neither.

use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::ops::Range;

/// How the model's rows change, for the desktop to open the matching model change around `commit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Every row is made again: the view goes back to the top.
    Reset,
    /// These rows are inserted, in the new rows' numbering.
    Insert(Range<usize>),
    /// These rows of the old rows are removed.
    Remove(Range<usize>),
    /// The same rows, some of them changed in place (`Update`).
    Same,
}

impl Shape {
    /// The change of `was` rows at `at` into `now` others: those both have are changed in place, the rest come after them.
    pub(crate) fn of(at: usize, was: usize, now: usize) -> Shape {
        match now.cmp(&was) {
            Ordering::Greater => Shape::Insert(at + was..at + now),
            Ordering::Less => Shape::Remove(at + now..at + was),
            Ordering::Equal => Shape::Same,
        }
    }
}

/// A row that changed in place, in the new rows' numbering, and which of its roles the view is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    /// The rows the update covers.
    pub rows: Range<usize>,
    /// Its span (its first item and count) changed.
    pub span: bool,
    /// Its items changed (rated, turned, marked, a new list): its cells read their items again.
    pub items: bool,
    /// The height role is sent with the others, unless the row's only change is its items: a row whose span or height
    /// changed is sent its height, and a row whose only change is its items is sent its items alone.
    pub height: bool,
}

impl Update {
    /// Whether the two tell their rows the same.
    pub(crate) fn same_roles(&self, other: &Update) -> bool {
        (self.span, self.items, self.height) == (other.span, other.items, other.height)
    }

    /// These rows were laid out again; none for no row.
    pub(crate) fn laid(rows: Range<usize>) -> Vec<Update> {
        if rows.is_empty() { Vec::new() } else { vec![Update { rows, span: true, items: false, height: true }] }
    }
}

/// How the view goes from the rows shown to the new ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changes {
    /// The rows inserted or removed.
    pub shape: Shape,
    /// The rows that changed in place.
    pub updates: Vec<Update>,
    /// The rows that hold the photos they held, at other numbers: the view is told the numbers and nothing else.
    pub renumbered: Range<usize>,
}
