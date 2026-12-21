//! A folder of a run folder, as the catalog holds it.

use std::path::Path;

use pg_model::location::Location;

use super::Result;

/// The folder at `path` (in a run folder) as the catalog holds it: its location on its volume.
pub(crate) fn location(path: &Path) -> Result<Location> {
    Ok(pg_platform::testing::located(path)?.1)
}
