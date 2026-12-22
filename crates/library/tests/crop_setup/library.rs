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
        if !c.add_root(&root)? {
            return Err(format!("{} is already a root", folder.display()).into());
        }
        if !pg_scan::scan(&mut c, &root, &mounts, &ctl)?.complete {
            return Err("the scan was stopped".into());
        }
    }
    let root_ids: Vec<pg_model::ids::RootId> = c.roots()?.iter().map(|root| root.id).collect();
    // The counts are not checked here: a failed file is recorded in the import ledger, and the tests that use this catalog
    // check what they need of it. What is checked is that each pass runs to its end.
    let imported = pg_import::import(&mut c, &mounts, &opts, &root_ids, &ctl)?;
    if !imported.complete {
        return Err("the import was stopped".into());
    }
    let found = pg_borders::find(&mut c, &mounts, &opts, &root_ids, &ctl)?;
    if !found.complete {
        return Err("the borders pass was stopped".into());
    }
    Ok(c)
}
