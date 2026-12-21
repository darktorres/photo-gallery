//! The roots a test's passes are given.

use pg_catalog::Catalog;
use pg_model::ids::RootId;

/// Every root of `c`: the roots a test's passes are given (the library folders the test added, all on the test's volumes).
#[expect(
    clippy::unwrap_used,
    reason = "a test helper: a catalog that cannot list its roots fails the test that calls it"
)]
pub(crate) fn roots(c: &Catalog) -> Vec<RootId> {
    c.roots().unwrap().iter().map(|root| root.id).collect()
}
