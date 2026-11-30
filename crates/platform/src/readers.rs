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
    file.seek(SeekFrom::Start(len.saturating_sub(max_bytes)))?;
    read_capped(&mut file, max_bytes)
}

/// Up to `max_bytes` bytes of the file at `path`, from `offset`, and the file's length when it was read. An `offset` past
/// the end reads nothing. The bytes are returned as they are (see the module's note on torn lines).
pub fn read_range(path: &Path, offset: u64, max_bytes: u64) -> io::Result<(Vec<u8>, u64)> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(offset))?;
    Ok((read_capped(&mut file, max_bytes)?, len))
}

/// Reads from `file`'s position to its end, or `max_bytes` bytes, whichever is first.
fn read_capped(file: &mut File, max_bytes: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.by_ref().take(max_bytes).read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::run_folder;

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
}
