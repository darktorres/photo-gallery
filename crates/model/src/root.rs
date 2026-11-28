//! A library folder as the catalog hands it out: the plain data the window reads, so no crate above the catalog names
//! the catalog to read it.

use crate::ids::RootId;
use crate::rules::Path;

/// A library folder: the user added it, and a rescan walks it again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    /// The root's id in the catalog.
    pub id: RootId,
    /// Absolute, with no trailing separator.
    pub path: Path,
}
