//! The files a probe copies a catalog into: the catalog's write-ahead log beside it.

use std::path::{Path, PathBuf};

/// The write-ahead log of the catalog at `db` (SQLite's `<name>-wal`), as a path.
pub(crate) fn wal_of(db: &Path) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}
