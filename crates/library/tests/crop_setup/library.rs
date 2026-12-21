use std::path::{Path, PathBuf};

use pg_catalog::Catalog;
use pg_jobs::control::Control;

use crate::common::{Result, location, mounts, opts};

/// The catalog at `dir` (the run folder), with each of `roots` added as a library root, scanned, imported and with the
/// borders found. The folders' files are written before the call.
pub(crate) fn with_borders(dir: &Path, roots: &[PathBuf]) -> Result<Catalog> {
    let mut c = Catalog::prepare(&dir.join("catalog.sqlite"), pg_library::versions(), pg_platform::native::PATH_RULES)?;
    let ctl = Control::new();
    let opts = opts();
    let mounts = mounts();
    for folder in roots {
        let root = location(folder)?;
        c.add_root(&root)?;
        pg_scan::scan(&mut c, &root, &mounts, &ctl)?;
    }
    let root_ids: Vec<pg_model::ids::RootId> = c.roots()?.iter().map(|root| root.id).collect();
    pg_import::import(&mut c, &mounts, &opts, &root_ids, &ctl)?;
    pg_borders::find(&mut c, &mounts, &opts, &root_ids, &ctl)?;
    Ok(c)
}
