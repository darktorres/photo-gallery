//! The reorder buffer of ordered results: rows arrive by index, out of order, and are taken back by index. Each row is appended
//! to a segment file, and a segment closes at 64 MiB for the next. A paged table of 12 bytes per index records where its row
//! is, and a paged count of 8 bytes per segment records the rows of it not yet taken. A segment that empties, other than the
//! one being written, is deleted.

use std::fs::{self, File, OpenOptions};
use std::path::PathBuf;

use pg_model::bytes::ByteUnits;
use pg_platform::file::{read_at, write_at};

use crate::dir::SpillDir;
use crate::error::{Error, Result};
use crate::paged::PagedFile;
use crate::record::{advance, read_len, record_len, widen};

/// The size a segment reaches before it is closed and the next one begun.
const SEGMENT_BYTES: u64 = 64 * u64::MIB;

/// A table entry: the segment's number plus one as a `u32` (zero when the index has no row here), then the offset of the
/// row's length word in the segment as a `u64`.
const ENTRY_BYTES: usize = 12;

/// A segment's count of rows not yet taken, as a `u64`.
const COUNT_BYTES: usize = 8;

/// Rows held on disk by index, in segments; see the module's docs.
#[derive(Debug)]
pub struct ReorderSpill {
    table: PagedFile,
    live: PagedFile,
    segment_bytes: u64,
    current: Option<u64>,
    current_len: u64,
    next_segment: u64,
    handle: Option<(u64, File)>,
    rows: u64,
    dir: SpillDir,
}

impl ReorderSpill {
    /// An empty buffer, in `dir`.
    pub fn new(dir: SpillDir) -> Result<ReorderSpill> {
        Self::with_segment_bytes(dir, SEGMENT_BYTES)
    }

    /// An empty buffer whose segments close at `segment_bytes` (a test makes them small).
    pub(crate) fn with_segment_bytes(dir: SpillDir, segment_bytes: u64) -> Result<ReorderSpill> {
        let table = PagedFile::create(&dir.path().join("table.bin"), ENTRY_BYTES)?;
        let live = PagedFile::create(&dir.path().join("live.bin"), COUNT_BYTES)?;
        Ok(ReorderSpill {
            table,
            live,
            segment_bytes,
            current: None,
            current_len: 0,
            next_segment: 0,
            handle: None,
            rows: 0,
            dir,
        })
    }

    /// The number of rows held.
    pub fn len(&self) -> u64 {
        self.rows
    }

    /// Whether no row is held.
    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// Stores `row` under `index`. Each index is put once; a row put under an index that holds one is not checked for.
    pub fn put(&mut self, index: u64, row: &[u8]) -> Result<()> {
        let len = record_len(row)?;
        let record_size = widen(4 + row.len());
        let needs_segment = match self.current {
            None => true,
            Some(_) => self.current_len > 0 && self.current_len.saturating_add(record_size) > self.segment_bytes,
        };
        if needs_segment {
            self.open_next_segment()?;
        }
        let seg = self.current.ok_or(Error::Corrupt { what: "a segment to write to" })?;
        let at = self.current_len;
        let mut record = Vec::with_capacity(4 + row.len());
        record.extend_from_slice(&len.to_le_bytes());
        record.extend_from_slice(row);
        write_at(self.segment(seg)?, &record, at)?;
        self.current_len = advance(at, record.len())?;

        let count = self.live_count(seg)?;
        self.set_live(seg, count.saturating_add(1))?;

        let seg_field = u32::try_from(seg + 1).map_err(|_| Error::Corrupt { what: "too many segments" })?;
        let mut entry = Vec::with_capacity(ENTRY_BYTES);
        entry.extend_from_slice(&seg_field.to_le_bytes());
        entry.extend_from_slice(&at.to_le_bytes());
        self.table.write_page(index, &entry)?;
        self.rows += 1;
        Ok(())
    }

    /// Removes the row under `index` and returns it, or `None` when no row is held there.
    pub fn take(&mut self, index: u64) -> Result<Option<Vec<u8>>> {
        let mut entry = [0u8; ENTRY_BYTES];
        self.table.read_page(index, &mut entry)?;
        let [s0, s1, s2, s3, o0, o1, o2, o3, o4, o5, o6, o7] = entry;
        let seg_field = u32::from_le_bytes([s0, s1, s2, s3]);
        if seg_field == 0 {
            return Ok(None);
        }
        let seg = u64::from(seg_field - 1);
        let at = u64::from_le_bytes([o0, o1, o2, o3, o4, o5, o6, o7]);

        let file = self.segment(seg)?;
        let mut head = [0u8; 4];
        read_at(file, &mut head, at)?;
        let len = read_len(head)?;
        let mut row = vec![0u8; len];
        read_at(file, &mut row, advance(at, 4)?)?;

        self.table.write_page(index, &[0u8; ENTRY_BYTES])?;
        let left = self.live_count(seg)?.saturating_sub(1);
        self.set_live(seg, left)?;
        self.rows = self.rows.saturating_sub(1);
        if left == 0 && self.current != Some(seg) {
            self.delete_segment(seg)?;
        }
        Ok(Some(row))
    }

    /// Closes the segment being written (deleting it if all its rows are taken) and starts the next.
    fn open_next_segment(&mut self) -> Result<()> {
        if let Some(old) = self.current
            && self.live_count(old)? == 0
        {
            self.delete_segment(old)?;
        }
        let seg = self.next_segment;
        self.next_segment += 1;
        let file = OpenOptions::new().read(true).write(true).create_new(true).open(self.segment_path(seg))?;
        self.handle = Some((seg, file));
        self.current = Some(seg);
        self.current_len = 0;
        Ok(())
    }

    /// The open file of segment `seg`: the cached handle when it holds that segment, else the segment opened in its place.
    fn segment(&mut self, seg: u64) -> Result<&File> {
        if !matches!(&self.handle, Some((held, _)) if *held == seg) {
            let file = OpenOptions::new().read(true).write(true).open(self.segment_path(seg))?;
            self.handle = Some((seg, file));
        }
        match &self.handle {
            Some((_, file)) => Ok(file),
            None => Err(Error::Corrupt { what: "a segment without its handle" }),
        }
    }

    /// Deletes segment `seg`'s file, and the handle to it if one is open.
    fn delete_segment(&mut self, seg: u64) -> Result<()> {
        if matches!(&self.handle, Some((held, _)) if *held == seg) {
            self.handle = None;
        }
        fs::remove_file(self.segment_path(seg))?;
        Ok(())
    }

    /// The rows of segment `seg` not yet taken.
    fn live_count(&self, seg: u64) -> Result<u64> {
        let mut count = [0u8; COUNT_BYTES];
        self.live.read_page(seg, &mut count)?;
        Ok(u64::from_le_bytes(count))
    }

    /// Sets the count of rows of segment `seg` not yet taken.
    fn set_live(&mut self, seg: u64, count: u64) -> Result<()> {
        self.live.write_page(seg, &count.to_le_bytes())
    }

    /// The path of segment `seg`.
    fn segment_path(&self, seg: u64) -> PathBuf {
        self.dir.path().join(format!("seg-{seg}.bin"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(index: u64) -> Vec<u8> {
        format!("row-{index}").into_bytes()
    }

    // Rows put in reverse come back by index, and a taken index is absent; the segments that emptied are deleted, and the
    // one being written is kept.
    #[test]
    fn a_reorder_spill_deletes_its_empty_segments() {
        let base = pg_platform::testing::run_folder("spill", "reorder").unwrap();
        let folder = base.join("reorder");
        let dir = SpillDir::create(&folder).unwrap();
        let mut spill = ReorderSpill::with_segment_bytes(dir, 64).unwrap();
        for index in (0..20u64).rev() {
            spill.put(index, &row(index)).unwrap();
        }
        assert_eq!(spill.len(), 20);
        let segments_before = std::fs::read_dir(&folder)
            .unwrap()
            .filter(|e| e.as_ref().is_ok_and(|e| e.file_name().to_string_lossy().starts_with("seg-")))
            .count();
        assert!(segments_before > 1, "the rows span several segments");
        for index in 0..20u64 {
            assert_eq!(spill.take(index).unwrap(), Some(row(index)));
        }
        assert_eq!(spill.take(3).unwrap(), None, "a taken index is absent");
        assert!(spill.is_empty());
        let segments_after = std::fs::read_dir(&folder)
            .unwrap()
            .filter(|e| e.as_ref().is_ok_and(|e| e.file_name().to_string_lossy().starts_with("seg-")))
            .count();
        assert_eq!(segments_after, 1, "the emptied segments are deleted; the one being written is kept");
    }
}
