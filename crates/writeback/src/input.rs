//! The copies of originals that ExifTool reads. ExifTool opens a file by its path, in its own process, where the library's
//! open that leaves a file's last-access time alone (`pg_platform::file::open_read_keep_times`) can't reach: a rating's
//! or an orientation's write, and a crop's copy of the tags, would each change the original's last-access time, even when
//! nothing is then written to it (a rating that doesn't read back, a failed orientation, a cut left untouched). So
//! ExifTool never reads an original. It reads a copy made here, through that open or from bytes already read, in a folder
//! claimed under the catalog's scratch root (`Owner::ToolInputs`). The copy keeps the original's file name, so ExifTool
//! takes the same format from its extension and names the same file in its messages. The folder goes when the copy is
//! dropped, and a crash's folder is swept when the root is next opened.
//!
//! ExifTool reading the bytes on its standard input gave the same output on every sample (JPEG, PNG, TIFF, DNG, CR2:
//! `docs/plans/DISK_ORDER_READS_PLAN.md` A3), but each such read is an ExifTool process of its own, ~230 ms to start,
//! where the copy of an 8 MB photo takes ~25 ms and the kept process is reused.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pg_platform::file::{ReadHint, open_path_keep_times};
use pg_platform::names::shown;
use pg_spill::SpillDir;
use pg_spill::owner::Owner;
use pg_spill::scratch::{Priority, ScratchRoot};

use crate::error::{Error, Result};

/// The folder names of copies for a catalog in memory, numbered within the process (with the process id, across them).
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Where the copies ExifTool reads are made: the catalog's scratch root, or, for a catalog in memory, the system's
/// temporary folder.
#[derive(Debug)]
pub struct Inputs {
    root: Option<ScratchRoot>,
}

impl Inputs {
    /// The copies of the catalog at `catalog` (its file; `None` for one in memory). Opening its scratch root sweeps the
    /// folders a crash left.
    pub fn for_catalog(catalog: Option<&Path>) -> Result<Inputs> {
        let root = catalog
            .map(|catalog| ScratchRoot::open(catalog).map_err(|e| Error::io("opening the scratch folder", io_of(e))))
            .transpose()?;
        Ok(Inputs { root })
    }

    /// A copy of the original at `original`, read through the open that keeps its last-access time.
    pub fn copy_of(&self, original: &Path) -> Result<ToolInput> {
        let reading = |e| Error::io(format!("reading {}", shown(original)), e);
        let mut from = open_path_keep_times(original, Some(ReadHint::Sequential), None).map_err(reading)?;
        let size = from.metadata().map_err(reading)?.len();
        let input = self.made(original, size)?;
        let mut to = std::fs::File::create_new(&input.path).map_err(|e| input.writing(e))?;
        // The folder was claimed for `size` bytes: a copy of another length means the original changed while copied.
        let copied = io::copy(&mut from, &mut to).map_err(|e| input.writing(e))?;
        if copied != size {
            return Err(Error::invalid(format!(
                "{} changed while its copy was made: it is read again at the next try",
                shown(original)
            )));
        }
        Ok(input)
    }

    /// A copy of the original at `original` holding `bytes`, its content as already read.
    pub fn with_bytes(&self, original: &Path, bytes: &[u8]) -> Result<ToolInput> {
        let input = self.made(original, u64::try_from(bytes.len()).unwrap_or(u64::MAX))?;
        let mut to = std::fs::File::create_new(&input.path).map_err(|e| input.writing(e))?;
        io::Write::write_all(&mut to, bytes).map_err(|e| input.writing(e))?;
        Ok(input)
    }

    /// A folder for a copy of `size` bytes of `original`, and the copy's path in it (the original's file name).
    fn made(&self, original: &Path, size: u64) -> Result<ToolInput> {
        let dir = match &self.root {
            Some(root) => root
                .claim(Owner::ToolInputs, size, Priority::Interactive)
                .map_err(|e| Error::io("claiming a scratch folder", io_of(e)))?,
            // As the scan's frame spill does for a catalog in memory (`pg_scan`'s `frames`).
            None => {
                let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
                let folder = pg_platform::dirs::temp_folder().join(format!("pg-tool-input-{}-{n}", std::process::id()));
                // A folder an earlier process left under this name is removed first; none is the usual case.
                if let Err(e) = std::fs::remove_dir_all(&folder)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(Error::io(format!("clearing {}", shown(&folder)), e));
                }
                SpillDir::create(&folder).map_err(|e| Error::io(format!("making {}", shown(&folder)), io_of(e)))?
            }
        };
        let name = original.file_name().unwrap_or_else(|| std::ffi::OsStr::new("input"));
        Ok(ToolInput { path: dir.path().join(name), _dir: dir })
    }
}

/// A copy of an original for ExifTool to read: the file, in a folder of its own that goes with it.
#[derive(Debug)]
pub struct ToolInput {
    path: PathBuf,
    _dir: SpillDir,
}

impl ToolInput {
    /// The copy's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The error of a write of the copy.
    fn writing(&self, error: io::Error) -> Error {
        Error::io(format!("writing {}", shown(&self.path)), error)
    }
}

/// A spill's failure as the I/O error it is (its own, or one that carries it).
fn io_of(error: pg_spill::Error) -> io::Error {
    match error {
        pg_spill::Error::Io(e) | pg_spill::Error::DiskFull(e) => e,
        pg_spill::Error::OutOfSpace { .. } => io::Error::new(io::ErrorKind::StorageFull, error),
        other => io::Error::other(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A copy holds the original's bytes under its name, in a folder claimed under the catalog's scratch root, and the
    // folder goes with the copy; the original is not touched.
    #[test]
    fn a_copy_keeps_the_originals_name_and_goes_when_dropped() {
        let dir = pg_testkit::run_folder("scratch_writeback", "tool-input").unwrap();
        let original = dir.join("IMG 1.tif");
        std::fs::write(&original, b"tiff bytes").unwrap();
        let inputs = Inputs::for_catalog(Some(&dir.join("catalog.sqlite"))).unwrap();
        let scratch = dir.join("catalog.sqlite.scratch").join(Owner::ToolInputs.folder());
        for input in [inputs.copy_of(&original).unwrap(), inputs.with_bytes(&original, b"tiff bytes").unwrap()] {
            assert_eq!(input.path().file_name(), original.file_name(), "the original's name, so its extension");
            assert!(input.path().starts_with(&scratch), "{}", input.path().display());
            assert_eq!(std::fs::read(input.path()).unwrap(), b"tiff bytes");
            let folder = input.path().parent().unwrap().to_path_buf();
            drop(input);
            assert!(!folder.exists(), "the folder goes with the copy");
        }
        assert_eq!(std::fs::read(&original).unwrap(), b"tiff bytes");
        let missing = inputs.copy_of(&dir.join("missing.jpg")).unwrap_err();
        assert!(missing.to_string().contains("missing.jpg"), "{missing}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // A catalog in memory has no scratch root: its copies go to the system's temporary folder, and go the same way.
    #[test]
    fn a_catalog_in_memory_copies_to_the_temporary_folder() {
        let inputs = Inputs::for_catalog(None).unwrap();
        let input = inputs.with_bytes(Path::new("a.jpg"), b"jpeg").unwrap();
        assert!(input.path().starts_with(pg_platform::dirs::temp_folder()));
        let folder = input.path().parent().unwrap().to_path_buf();
        drop(input);
        assert!(!folder.exists());
    }
}
