//! The state of the `Filters` QObject: the bridge's backing struct, which the filter bar's properties are kept in.

use cxx_qt_lib::QString;
use pg_model::facets::Facets;

/// The `Filters` QObject's backing struct.
pub struct FiltersRust {
    /// How many facets filter.
    pub active: i32,
    /// Part of the file name the query keeps, any case (`""` doesn't filter).
    pub name: QString,
    /// The duplicates box's index: 0 either way, 1 with a duplicate, 2 without one.
    pub duplicates_index: i32,
    /// The review box's index: 0 either way, 1 borders not marked, 2 borders marked.
    pub border_marked_index: i32,
    /// The fix box's index: 0 either way, 1 files marked as needing work, 2 files not marked.
    pub fix_index: i32,
    /// Files in the folder, unfiltered.
    pub total: i32,
    /// Files the query keeps.
    pub matching: i32,
    /// The counts for what is shown are not in yet, or are kept from before (`countsPending`).
    pub counts_pending: bool,
    /// The counts for what is shown could not be read (`countsFailed`): the choices show a failed mark, not a count.
    pub counts_failed: bool,
    /// One line saying what the query keeps, for the save-view dialog.
    pub description: QString,
    /// The folder's counts as the reads have them: pending, current, stale after a change, or failed (`pg_client::read`).
    pub facets: pg_client::read::Read<Facets, ()>,
    /// The count reads: the latest one asked for is the one that applies; older ones arriving are dropped.
    pub revisions: pg_client::revision::Revisions,
    /// The filter bar is open (the window reports it): the counts are kept while it is.
    pub bar_open: bool,
}
