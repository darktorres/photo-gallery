//! The state of the `Filters` QObject: the bridge's backing struct, which the filter bar's properties are kept in.

use cxx_qt_lib::QString;
use pg_model::facets::Facets;

pub struct FiltersRust {
    pub(crate) active: i32,
    pub(crate) name: QString,
    pub(crate) duplicates_index: i32,
    pub(crate) border_marked_index: i32,
    pub(crate) total: i32,
    pub(crate) matching: i32,
    /// The counts for what is shown are not in yet, or are kept from before (`countsPending`).
    pub(crate) counts_pending: bool,
    /// The counts for what is shown could not be read (`countsFailed`): the choices show a failed mark, not a count.
    pub(crate) counts_failed: bool,
    pub(crate) description: QString,
    /// The folder's counts as the reads have them: pending, current, stale after a change, or failed (`pg_client::read`).
    pub(crate) facets: pg_client::read::Read<Facets, ()>,
    /// The count reads: the latest one asked for is the one that applies; older ones arriving are dropped.
    pub(crate) revisions: pg_client::revision::Revisions,
    /// The filter bar is open (the window reports it): the counts are kept while it is.
    pub(crate) bar_open: bool,
}
