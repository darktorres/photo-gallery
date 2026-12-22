//! Reads of a file's tail and of a range of it, for the log's readers. They return bytes, not lines, and they parse nothing:
//! a read that starts inside a line returns its tail, and a read that ends inside a line returns the partial line as it
//! is. The caller trims the torn line at the end (no `\n` after it), and a run of NUL bytes that a failed write left
//! behind. Each call opens the file, reads, and closes it; nothing is kept open.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// The last `max_bytes` bytes of the file at `path`, or the whole file when it is shorter. The first byte may be inside a
/// line and the last may be a torn line; the caller trims both.
pub fn tail(path: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    seek_to(&mut file, len.saturating_sub(max_bytes))?;
    read_capped(&mut file, max_bytes)
}

/// Up to `max_bytes` bytes of the file at `path`, from `offset`, and the file's length when it was read. An `offset` past
/// the end reads nothing. The bytes are returned as they are (see the module's note on torn lines).
pub fn read_range(path: &Path, offset: u64, max_bytes: u64) -> io::Result<(Vec<u8>, u64)> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    seek_to(&mut file, offset)?;
    Ok((read_capped(&mut file, max_bytes)?, len))
}

/// Reads from `file`'s position to its end, or `max_bytes` bytes, whichever is first.
fn read_capped(file: &mut File, max_bytes: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let read = file.by_ref().take(max_bytes).read_to_end(&mut bytes)?;
    // The count is the number of bytes appended, which is `bytes.len()`: checked, and returned as the bytes.
    debug_assert_eq!(read, bytes.len(), "read_to_end counts the bytes it appends");
    Ok(bytes)
}

/// Moves `file` to `at`. The position a seek returns is `at` for a file; any other is an error, since the read after it
/// would start somewhere else.
fn seek_to(file: &mut File, at: u64) -> io::Result<()> {
    if file.seek(SeekFrom::Start(at))? != at {
        return Err(io::Error::other("the file did not move to the offset asked for"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::run_folder;
    use pg_model::bytes::ByteUnits;

    #[test]
    fn a_tail_longer_than_the_bound_is_exactly_the_last_bytes() {
        let dir = run_folder("scratch_platform", "tail").unwrap();
        let path = dir.join("run.log");
        let text: String = (0..100).map(|_| "0123456789").collect();
        std::fs::write(&path, &text).unwrap();
        assert_eq!(tail(&path, 37).unwrap(), &text.as_bytes()[text.len() - 37..]);
        // A bound past the file's length gives the whole file.
        assert_eq!(tail(&path, 5000).unwrap(), text.as_bytes());
    }

    #[test]
    fn a_torn_last_line_is_returned_as_it_is_for_the_caller_to_trim() {
        let dir = run_folder("scratch_platform", "tail-torn").unwrap();
        let path = dir.join("run.log");
        let mut bytes = b"first\nsecond\npart".to_vec();
        bytes.extend_from_slice(&[0, 0]);
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(tail(&path, 1000).unwrap(), bytes);
    }

    #[test]
    fn a_range_reads_from_its_offset_and_reports_the_length() {
        let dir = run_folder("scratch_platform", "range").unwrap();
        let path = dir.join("run.log");
        std::fs::write(&path, b"first\nsecond\nthird\n").unwrap();
        let (bytes, len) = read_range(&path, 6, 6).unwrap();
        assert_eq!((bytes.as_slice(), len), (b"second".as_slice(), 19));
        // An offset past the end reads nothing, and still reports the length.
        let (past, len) = read_range(&path, 500, 6).unwrap();
        assert_eq!((past.len(), len), (0, 19));
    }

    #[test]
    fn a_range_past_the_end_returns_the_bytes_that_are_there() {
        let dir = run_folder("scratch_platform", "range-end").unwrap();
        let path = dir.join("run.log");
        std::fs::write(&path, b"first\nsecond\nthird\n").unwrap();
        // Offset 15 leaves four bytes; the bound of 100 asks for more than the file holds.
        let (bytes, len) = read_range(&path, 15, 100).unwrap();
        assert_eq!((bytes, len), (b"ird\n".to_vec(), 19));
    }

    #[test]
    fn an_empty_file_and_an_offset_at_its_end_read_nothing() {
        let dir = run_folder("scratch_platform", "range-empty").unwrap();
        let empty = dir.join("empty.log");
        std::fs::write(&empty, b"").unwrap();
        assert_eq!(read_range(&empty, 0, 64).unwrap(), (Vec::<u8>::new(), 0_u64));
        assert_eq!(tail(&empty, 64).unwrap(), Vec::<u8>::new());
        let path = dir.join("run.log");
        std::fs::write(&path, b"first\nsecond\nthird\n").unwrap();
        assert_eq!(read_range(&path, 19, 64).unwrap(), (Vec::<u8>::new(), 19_u64));
    }

    // A run of NUL bytes that a failed write left behind is returned as bytes: the reader does not interpret it.
    #[test]
    fn an_injected_nul_run_is_returned_as_bytes_unchanged() {
        let dir = run_folder("scratch_platform", "tail-nul").unwrap();
        let path = dir.join("run.log");
        let mut bytes = b"{\"n\":1}\n".to_vec();
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(b"{\"n\":2}\n");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(tail(&path, u64::MIB).unwrap(), bytes);
        let (run, len) = read_range(&path, 8, 16).unwrap();
        assert_eq!((run, len), (vec![0_u8; 16], u64::try_from(bytes.len()).unwrap()));
    }
}
