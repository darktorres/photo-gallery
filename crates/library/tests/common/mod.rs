//! The setup the library's integration tests share. Each test file includes it with `mod common;`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pg_catalog::Catalog;
use pg_jobs::control::Control;
use pg_jobs::pipeline::Options;
use pg_model::ids::RootId;
use pg_model::location::Location;
use pg_platform::mounts::MountTable;
use pg_platform::priority::Priority;

/// The tests' result: any error of the crates they use.
pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The options the tests' passes run with: normal priority.
pub(crate) fn opts() -> Options {
    Options::new(Priority::Normal)
}

/// The system's mount table, by which the tests' passes reach their run folders.
pub(crate) fn mounts() -> Arc<MountTable> {
    pg_platform::testing::system_mounts().0.table()
}

/// Every root of `c`: the roots a test's passes are given (the library folders the test added, all on the test's volumes).
#[expect(
    clippy::unwrap_used,
    reason = "a test helper: a catalog that cannot list its roots fails the test that calls it"
)]
pub(crate) fn roots(c: &Catalog) -> Vec<RootId> {
    c.roots().unwrap().iter().map(|root| root.id).collect()
}

/// The folder at `path` (in a run folder) as the catalog holds it: its location on its volume.
pub(crate) fn location(path: &Path) -> Result<Location> {
    Ok(pg_platform::testing::located(path)?.1)
}

/// A run folder whose `images` folder `write` fills, scanned into a catalog beside it and not imported: the catalog, the
/// run's control, and the folder.
pub(crate) fn scanned(prefix: &str, write: impl FnOnce(&Path) -> Result<()>) -> Result<(Catalog, Control, PathBuf)> {
    let dir = pg_testkit::run_folder("scratch_library", prefix)?;
    let images = dir.join("images");
    std::fs::create_dir_all(&images)?;
    write(&images)?;
    let mut c = Catalog::prepare(&dir.join("catalog.sqlite"), pg_library::versions(), pg_platform::native::PATH_RULES)?;
    let ctl = Control::new();
    let root = location(&images)?;
    c.add_root(&root)?;
    pg_scan::scan(&mut c, &root, &mounts(), &ctl)?;
    Ok((c, ctl, dir))
}
