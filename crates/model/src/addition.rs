//! What adding a folder to the library made of it.

use crate::location::Location;
use crate::rules::Path;

/// A folder added to the library (`pg_library::folders::add_folder`): the catalog's row, and the real path it was added
/// under.
#[derive(Clone, Debug)]
pub struct Added {
    /// The folder as the catalog has it.
    pub location: Location,
    /// Its real path, as it was added: the notices about the add name it so (`FolderAlreadyAdded`).
    pub folder: Path,
    /// Whether it was new: one already in the library is no error.
    pub new: bool,
}
