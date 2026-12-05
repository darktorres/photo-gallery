//! The state of the `FacetChoices` QObject: the bridge's backing struct, and the rows it shows.

use pg_model::query::ListFacet;

/// One row: its key (the value the bar sends back, `key_of`), its label, its count (0 where none is shown or none is read
/// yet), whether it's chosen, whether its count is pending (the folder's counts are being read: `count` is not one), and
/// whether its count failed to be read (a failed mark shows instead of a count).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The value the bar sends back for this choice (`pg_client::input::key_of`).
    pub key: String,
    /// The choice's label, as the bar shows it (`pg_wording::choice_label`).
    pub label: String,
    /// How many files choosing it would show (0 where none is shown or none is read yet).
    pub count: i32,
    /// Whether the query has this choice.
    pub chosen: bool,
    /// Whether the count is pending: the folder's counts are being read, so `count` is not one.
    pub pending: bool,
    /// Whether the count failed to be read: a failed mark shows instead of a count.
    pub failed: bool,
}

/// The `FacetChoices` QObject's backing struct.
pub struct FacetChoicesRust {
    /// The list the rows are (the model's `ListFacet`; QML's `ChoiceFacet` is converted at the bridge); Types until QML
    /// sets it.
    pub facet: ListFacet,
    /// The rows of the list, as the last `refresh` built them.
    pub rows: Vec<Row>,
}

impl Default for FacetChoicesRust {
    fn default() -> Self {
        Self { facet: ListFacet::Types, rows: Vec::new() }
    }
}
