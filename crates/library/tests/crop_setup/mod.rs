//! The setup the crop tests (`crop*.rs`) share beyond `common`: the size of their letterboxed picture, and the library of
//! written files scanned, imported and with its borders found. Each crop test file includes it with `mod crop_setup;`
//! (and `mod common;`, for the options and the tests' result), and the other library tests do not compile it.

use std::path::{Path, PathBuf};

use pg_catalog::Catalog;
use pg_jobs::control::Control;

use crate::common::{Result, opts};

/// The letterboxed picture the crop tests cut: 320 by 240, black bars 40 deep.
pub(crate) const W: u32 = 320;
pub(crate) const H: u32 = 240;
pub(crate) const BAR: u32 = 40;

/// The catalog at `dir` (the run folder), with each of `roots` added as a library root, scanned, imported and with the
/// borders found. The folders' files are written before the call.
pub(crate) fn with_borders(dir: &Path, roots: &[PathBuf]) -> Result<Catalog> {
    let mut c = Catalog::prepare(&dir.join("catalog.sqlite"), pg_library::versions(), pg_platform::native::PATH_RULES)?;
    let ctl = Control::new();
    let opts = opts();
    for folder in roots {
        let root = pg_platform::names::normalize_path(folder)?;
        c.add_root(&root)?;
        pg_scan::scan(&mut c, &root, &ctl)?;
    }
    pg_import::import(&mut c, &opts, &pg_catalog::VolumeSet::All, &ctl)?;
    pg_borders::find(&mut c, &opts, &pg_catalog::VolumeSet::All, &ctl)?;
    Ok(c)
}
