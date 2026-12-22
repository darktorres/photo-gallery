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
    let options = options.create(true).append(true);
    #[cfg(windows)]
    let options = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
    };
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
    use crate::readers;
    use crate::testing::{ChildGuard, run_folder};
    use pg_model::bytes::ByteUnits;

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

    // A second writer is let in (the share mode allows writes from others), and the file cannot be unlinked while either
    // handle is open: the delete is refused until the last of them is gone.
    #[cfg(windows)]
    #[test]
    fn a_second_writer_is_let_in_and_the_file_stays_undeletable_while_either_is_open() {
        let dir = run_folder("scratch_platform", "append-second").unwrap();
        let path = dir.join("run.log");
        let first = open(&path).unwrap();
        first.write_line(b"first\n").unwrap();
        let second = open(&path).expect("a second writer is let in while the first holds the file");
        second.write_line(b"second\n").unwrap();
        assert!(std::fs::remove_file(&path).is_err(), "a live log file was unlinked with two handles open");
        drop(first);
        assert!(std::fs::remove_file(&path).is_err(), "a live log file was unlinked with one handle open");
        drop(second);
        std::fs::remove_file(&path).unwrap();
    }

    // A read-only file (a home made read-only) is refused for append: the open returns an error, not a panic, and the
    // file is left as it was.
    #[cfg(windows)]
    #[test]
    fn a_read_only_file_is_refused_for_append_with_an_error() {
        let dir = run_folder("scratch_platform", "append-readonly").unwrap();
        let path = dir.join("run.log");
        std::fs::write(&path, b"kept\n").unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions.clone()).unwrap();
        assert!(open(&path).is_err(), "a read-only file was opened for append");
        // The file is made writable again, so the test's folder can be removed.
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "a scratch file of this test, restored to remove its folder"
        )]
        permissions.set_readonly(false);
        std::fs::set_permissions(&path, permissions).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"kept\n");
    }

    /// The child of [`a_child_killed_mid_write_leaves_a_torn_tail_that_the_reader_returns_as_it_is`]: with
    /// `PLATFORM_CHILD_APPEND` naming a file, it appends one whole line and the start of another with no newline, says
    /// so, and waits to be killed. Without the variable it returns, so the normal run does nothing here.
    #[test]
    fn child_appends_a_torn_line() {
        let Some(path) = std::env::var_os("PLATFORM_CHILD_APPEND") else { return };
        let file = open(Path::new(&path)).unwrap();
        file.write_line(b"{\"n\":1}\n").unwrap();
        file.write_line(b"{\"n\":2,\"msg\":\"hal").unwrap();
        println!("ready");
        std::thread::sleep(std::time::Duration::from_secs(60));
    }

    // A child killed mid-write: the reader returns the torn line as the bytes that reached the file, with no panic. The
    // caller trims it.
    #[test]
    fn a_child_killed_mid_write_leaves_a_torn_tail_that_the_reader_returns_as_it_is() {
        let dir = run_folder("scratch_platform", "append-torn").unwrap();
        let path = dir.join("run.log");
        let mut child = ChildGuard::start("append::tests::child_appends_a_torn_line", "PLATFORM_CHILD_APPEND", &path);
        child.kill().unwrap();
        assert_eq!(readers::tail(&path, u64::MIB).unwrap(), b"{\"n\":1}\n{\"n\":2,\"msg\":\"hal".to_vec());
    }
}
