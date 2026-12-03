//! A folder added to the library, the same way for the window and the command line: its real path, the scanner's
//! check, and the catalog's row.

use std::path::Path;

use pg_catalog::Catalog;
use pg_model::refusal::RefusedReason;
use pg_model::location::Location;
use pg_model::rules::Path as RulePath;
use pg_platform::mounts::MountTable;
use pg_platform::names::NormalizeError;

/// Why a folder wasn't added. The front end words it: a refusal by its notice (`FolderRefused`), a path by the
/// client's `Message::PathUnreadable` and `Message::NotAPath`; the `Display` form is for the log.
#[derive(Debug, thiserror::Error)]
pub enum AddError {
    /// The scanner refuses the folder (`pg_scan::check_folder`): it would stay in the library with a notice on every
    /// scan.
    #[error("{} can't be added: {reason}", pg_platform::native::PATH_RULES.display(folder))]
    Refused {
        /// The folder that was refused.
        folder: RulePath,
        /// Why the scanner refuses it.
        reason: RefusedReason,
    },
    /// The path can't be opened, or isn't one.
    #[error(transparent)]
    Path(#[from] NormalizeError),
    /// The catalog failed (see `pg_catalog::Error`).
    #[error(transparent)]
    Catalog(#[from] pg_catalog::Error),
}

/// A folder added to the library ([`add_folder`]).
#[derive(Clone, Debug)]
pub struct Added {
    /// The folder as the catalog has it.
    pub location: Location,
    /// Its real path, as it was added: the notices about the add name it so (`FolderAlreadyAdded`).
    pub folder: RulePath,
    /// Whether it was new: one already in the library is no error.
    pub new: bool,
}

/// Add the folder at `path` (exact) to the library: its real path (`names::normalize_path`), checked by the scanner's
/// rule, located on its volume by `mounts` (the system's table, read again by the caller when a device may have come),
/// then recorded. A folder on no volume of the table has no stable identity to be kept by, and is refused. One already
/// in the library is no error. Nothing is scanned: the caller does that.
pub fn add_folder(catalog: &Catalog, mounts: &MountTable, path: &Path) -> Result<Added, AddError> {
    let root = pg_platform::names::normalize_path(path)?;
    if let Err(reason) = pg_scan::check_folder(catalog.rules(), &root) {
        return Err(AddError::Refused { folder: root, reason });
    }
    let Some(location) = mounts.locate(&root) else {
        return Err(AddError::Refused { folder: root, reason: RefusedReason::NoStableIdentity });
    };
    let new = catalog.add_root(&location)?;
    Ok(Added { location, folder: root, new })
}
