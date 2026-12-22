//! A run folder scanned into a catalog, for the tests that go on from its files.

use std::path::{Path, PathBuf};

use pg_catalog::Catalog;
use pg_jobs::control::Control;

use super::{Result, location, mounts};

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
    if !c.add_root(&root)? {
        return Err("the images folder is already a root".into());
    }
    if !pg_scan::scan(&mut c, &root, &mounts(), &ctl)?.complete {
        return Err("the scan was stopped".into());
    }
    Ok((c, ctl, dir))
}
