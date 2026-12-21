//! The mount table the tests' passes reach their run folders by.

use std::sync::Arc;

use pg_platform::mounts::MountTable;

/// The system's mount table, by which the tests' passes reach their run folders.
pub(crate) fn mounts() -> Arc<MountTable> {
    pg_platform::testing::system_mounts().0.table()
}
