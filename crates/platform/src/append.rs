//! The append handle of a log file: a file held open for appending, which no other process can unlink while it is open.
//!
//! On Windows it is opened with a share mode that lets others read and write the file but not delete it (no
//! `FILE_SHARE_DELETE`), so Explorer, a cleaner or a retention pass cannot remove a live log. It is not a buffered writer:
//! each [`AppendFile::write_line`] is one `write_all` on the file, and it takes no lock. The caller holds its own mutex
//! for the ordering of its records; a panic hook or a watchdog that must not wait for that mutex writes through
//! [`AppendFile::file`] instead.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;

/// A file held open for appending. Clones share the one open file.
#[derive(Clone, Debug)]
pub struct AppendFile {
    file: Arc<File>,
    path: Arc<Path>,
}

/// Opens the file at `path` for appending, creating it when it is missing. The file is shared for reading and writing
/// but not for deleting (on Windows), so it cannot be unlinked while the returned handle lives.
pub fn open(path: &Path) -> io::Result<AppendFile> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
    }
    let file = options.open(path)?;
    Ok(AppendFile { file: Arc::new(file), path: Arc::from(path) })
}

impl AppendFile {
    /// Writes `bytes` with one `write_all` at the end of the file. No lock is taken here: the caller orders its writes.
    /// A failure may leave a part of `bytes` written; the caller decides how to mark that.
    pub fn write_line(&self, bytes: &[u8]) -> io::Result<()> {
        (&*self.file).write_all(bytes)
    }

    /// The open file, for a writer that must not take the caller's mutex: `impl Write for &File` writes to it directly.
    pub fn file(&self) -> &File {
        &self.file
    }

    /// The path the file was opened at.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::run_folder;

    #[test]
    fn lines_are_appended_and_read_back() {
        let dir = run_folder("scratch_platform", "append").unwrap();
        let path = dir.join("run.log");
        let first = open(&path).unwrap();
        first.write_line(b"one\n").unwrap();
        first.write_line(b"two\n").unwrap();
        // A second handle on the same file appends after the first one's lines.
        let second = open(&path).unwrap();
        second.write_line(b"three\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\nthree\n");
        assert_eq!(first.path(), path.as_path());
    }

    #[test]
    fn a_clone_and_the_file_reference_write_to_the_same_file() {
        let dir = run_folder("scratch_platform", "append-clone").unwrap();
        let path = dir.join("run.log");
        let file = open(&path).unwrap();
        let clone = file.clone();
        clone.write_line(b"from the clone\n").unwrap();
        // The unlocked path a panic hook takes: `impl Write for &File` on the handle's file.
        let mut writer = file.file();
        writer.write_all(b"from the reference\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "from the clone\nfrom the reference\n");
    }

    // A live log file cannot be unlinked: the handle has no delete sharing, so the removal is refused while it is open,
    // and it succeeds once the handle is gone.
    #[cfg(windows)]
    #[test]
    fn a_held_file_cannot_be_deleted_while_open() {
        let dir = run_folder("scratch_platform", "append-delete").unwrap();
        let path = dir.join("run.log");
        let file = open(&path).unwrap();
        file.write_line(b"held\n").unwrap();
        assert!(std::fs::remove_file(&path).is_err(), "a live log file was unlinked while it was open");
        drop(file);
        std::fs::remove_file(&path).unwrap();
    }
}
