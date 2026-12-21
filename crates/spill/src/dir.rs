//! A spill's folder: made when the spill starts, removed with everything in it when the spill is dropped.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use pg_platform::diag;
use pg_platform::live::LiveFile;

use crate::claim::Claim;
use crate::error::Result;

/// A folder one spill keeps its files in. It is made when the spill starts, and removed with everything in it when the
/// spill is dropped. A folder from the scratch root also holds the claim's disk reservation and its liveness sidecar (see
/// [`crate::scratch`]), both released when it is dropped.
#[derive(Debug)]
pub struct SpillDir {
    path: PathBuf,
    live: Option<LiveFile>,
    claim: Option<Claim>,
}

impl SpillDir {
    /// A new folder at `path`, which must not exist. It is not claimed against a scratch root: for a spill outside one.
    pub fn create(path: &Path) -> Result<SpillDir> {
        #[expect(clippy::create_dir, reason = "the spill's folder must be new: an existing one is an error")]
        fs::create_dir(path)?;
        Ok(SpillDir { path: path.to_path_buf(), live: None, claim: None })
    }

    /// The folder's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A folder the scratch root made and claimed (see [`crate::scratch::ScratchRoot::claim`]).
    pub(crate) fn claimed(path: PathBuf, live: LiveFile, claim: Claim) -> SpillDir {
        SpillDir { path, live: Some(live), claim: Some(claim) }
    }
}

impl Drop for SpillDir {
    fn drop(&mut self) {
        // The liveness hold goes first: Windows does not remove a folder that holds an open file.
        drop(self.live.take());
        if let Err(error) = fs::remove_dir_all(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            diag::failure("spill_dir_not_removed", &format!("{}: {error}", self.path.display()));
        }
        drop(self.claim.take());
    }
}
