//! The spill queue and stack: items kept in files, read back first in first out (the queue) or last in first out (the stack).
//! A queue is a run of numbered segment files, each closed by an end mark and deleted once it is read through; a stack is
//! one file, and a mark truncates it back in O(1).

use std::fs::{self, File, OpenOptions};
use std::path::PathBuf;

use pg_model::bytes::ByteUnits;
use pg_platform::file::{read_at, write_at};

use crate::dir::SpillDir;
use crate::error::{Error, Result};
use crate::record::{advance, read_len, record_len, widen};

/// The size a queue's segment reaches before it is closed and the next one begun. Its file is deleted once it is read through.
const SEGMENT_BYTES: u64 = 64 * u64::MIB;

/// The length word that closes a queue segment: a record never has this length (the longest is `MAX_RECORD`).
const END_MARK: [u8; 4] = u32::MAX.to_le_bytes();

/// The file of a stack, in its folder.
const STACK_FILE: &str = "stack.bin";

/// A position in a [`SpillStack`], taken with [`SpillStack::mark`] and returned to with [`SpillStack::truncate_to`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    items: u64,
    end: u64,
}

/// A last-in, first-out spill. Each item is written at the end of one file, followed by its length, so a pop reads that
/// length back from the end. A mark records the item count and the end, so truncating to one is O(1): the bytes above it
/// are reused by later pushes, and the file keeps its size until the stack is dropped.
#[derive(Debug)]
pub struct SpillStack {
    file: File,
    end: u64,
    items: u64,
    // Held for its drop, which removes the folder: the stack's file goes with it.
    _dir: SpillDir,
}

impl SpillStack {
    /// An empty stack, in `dir`.
    pub fn new(dir: SpillDir) -> Result<SpillStack> {
        let file = OpenOptions::new().read(true).write(true).create_new(true).open(dir.path().join(STACK_FILE))?;
        Ok(SpillStack { file, end: 0, items: 0, _dir: dir })
    }

    /// The number of items.
    pub fn len(&self) -> u64 {
        self.items
    }

    /// Whether the stack holds no items.
    pub fn is_empty(&self) -> bool {
        self.items == 0
    }

    /// Pushes `item` on the top.
    pub fn push(&mut self, item: &[u8]) -> Result<()> {
        let len = record_len(item)?;
        let mut record = Vec::with_capacity(item.len() + 4);
        record.extend_from_slice(item);
        record.extend_from_slice(&len.to_le_bytes());
        write_at(&self.file, &record, self.end)?;
        self.end = advance(self.end, record.len())?;
        self.items += 1;
        Ok(())
    }

    /// Removes and returns the top item, or `None` when the stack is empty.
    pub fn pop(&mut self) -> Result<Option<Vec<u8>>> {
        if self.items == 0 {
            return Ok(None);
        }
        let mut trailer = [0u8; 4];
        let trailer_at =
            self.end.checked_sub(4).ok_or(Error::Corrupt { what: "a stack shorter than its last record" })?;
        read_at(&self.file, &mut trailer, trailer_at)?;
        let len = read_len(trailer)?;
        let start = trailer_at
            .checked_sub(widen(len))
            .ok_or(Error::Corrupt { what: "a stack record longer than the stack" })?;
        let mut item = vec![0u8; len];
        read_at(&self.file, &mut item, start)?;
        self.end = start;
        self.items -= 1;
        Ok(Some(item))
    }

    /// The position of the top, for [`truncate_to`](Self::truncate_to).
    pub fn mark(&self) -> Mark {
        Mark { items: self.items, end: self.end }
    }

    /// Drops every item pushed after `mark` was taken, in O(1). A mark stays valid while the stack has not been popped below
    /// it since it was taken; the caller keeps to that (LIFO use). A mark past the top is refused ([`Error::StaleMark`]).
    pub fn truncate_to(&mut self, mark: Mark) -> Result<()> {
        if mark.items > self.items || mark.end > self.end {
            return Err(Error::StaleMark);
        }
        self.items = mark.items;
        self.end = mark.end;
        Ok(())
    }
}

/// One segment of a queue: its number and an open handle to its file.
#[derive(Debug)]
struct Segment {
    number: u64,
    file: File,
}

/// A first-in, first-out spill. Items are appended to the back segment and read from the front one. Each item is its length
/// (a `u32`) and its bytes. When the back segment reaches the segment size it is closed with an end mark and the next
/// segment begins; a front segment is deleted when its end mark is read. Segments are numbered in order, so the queue is
/// the range of numbers from the front to the back, and no list of segments is held in memory.
#[derive(Debug)]
pub struct SpillQueue {
    front: Segment,
    front_at: u64,
    back: Segment,
    back_end: u64,
    count: u64,
    segment_bytes: u64,
    dir: SpillDir,
}

impl SpillQueue {
    /// An empty queue, in `dir`.
    pub fn new(dir: SpillDir) -> Result<SpillQueue> {
        Self::with_segment_bytes(dir, SEGMENT_BYTES)
    }

    /// An empty queue whose segments close at `segment_bytes`.
    pub(crate) fn with_segment_bytes(dir: SpillDir, segment_bytes: u64) -> Result<SpillQueue> {
        let back_file = create_segment(&dir, 0)?;
        let front_file = back_file.try_clone()?;
        Ok(SpillQueue {
            front: Segment { number: 0, file: front_file },
            front_at: 0,
            back: Segment { number: 0, file: back_file },
            back_end: 0,
            count: 0,
            segment_bytes,
            dir,
        })
    }

    /// The number of items.
    pub fn len(&self) -> u64 {
        self.count
    }

    /// Whether the queue holds no items.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Appends `item` at the back.
    pub fn push(&mut self, item: &[u8]) -> Result<()> {
        let len = record_len(item)?;
        let mut record = Vec::with_capacity(item.len() + 4);
        record.extend_from_slice(&len.to_le_bytes());
        record.extend_from_slice(item);
        write_at(&self.back.file, &record, self.back_end)?;
        self.back_end = advance(self.back_end, record.len())?;
        self.count += 1;
        if self.back_end >= self.segment_bytes {
            // The end mark sits where the next record would start, so a front that reaches it moves on to the next segment.
            write_at(&self.back.file, &END_MARK, self.back_end)?;
            let number = self.back.number + 1;
            let file = create_segment(&self.dir, number)?;
            self.back = Segment { number, file };
            self.back_end = 0;
        }
        Ok(())
    }

    /// Removes and returns the front item, or `None` when the queue is empty.
    pub fn pop(&mut self) -> Result<Option<Vec<u8>>> {
        if self.count == 0 {
            return Ok(None);
        }
        loop {
            let mut head = [0u8; 4];
            read_at(&self.front.file, &mut head, self.front_at)?;
            if head == END_MARK {
                self.advance_front()?;
                continue;
            }
            let len = read_len(head)?;
            let body_at = advance(self.front_at, 4)?;
            let mut item = vec![0u8; len];
            read_at(&self.front.file, &mut item, body_at)?;
            self.front_at = advance(body_at, len)?;
            self.count -= 1;
            if self.count == 0 {
                self.rewind()?;
            }
            return Ok(Some(item));
        }
    }

    /// Moves the front to the next segment, and deletes the one it leaves.
    fn advance_front(&mut self) -> Result<()> {
        let left = self.front.number;
        let file = open_segment(&self.dir, left + 1)?;
        let old = std::mem::replace(&mut self.front, Segment { number: left + 1, file });
        drop(old);
        self.front_at = 0;
        fs::remove_file(segment_path(&self.dir, left))?;
        Ok(())
    }

    /// The queue is empty. Both ends go to the back segment's start, so the disk the read segments held is deleted and the
    /// back segment is reused. (At most one segment lies between the front and the back here, since a segment is closed
    /// only on a push, and the front cannot pass a segment it has not read.)
    fn rewind(&mut self) -> Result<()> {
        if self.front.number != self.back.number {
            let left = self.front.number;
            let file = self.back.file.try_clone()?;
            let old = std::mem::replace(&mut self.front, Segment { number: self.back.number, file });
            drop(old);
            fs::remove_file(segment_path(&self.dir, left))?;
        }
        self.front_at = 0;
        self.back_end = 0;
        Ok(())
    }
}

/// The path of queue segment `number` in `dir`.
fn segment_path(dir: &SpillDir, number: u64) -> PathBuf {
    dir.path().join(format!("queue-{number}.bin"))
}

/// A new segment file, which must not exist yet.
fn create_segment(dir: &SpillDir, number: u64) -> Result<File> {
    let file = OpenOptions::new().read(true).write(true).create_new(true).open(segment_path(dir, number))?;
    Ok(file)
}

/// An existing segment file.
fn open_segment(dir: &SpillDir, number: u64) -> Result<File> {
    let file = OpenOptions::new().read(true).write(true).open(segment_path(dir, number))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::collection::vec;
    use proptest::prelude::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A fresh folder per proptest case, under one test run's folder.
    fn case_dir(base: &std::path::Path) -> SpillDir {
        static CASE: AtomicU64 = AtomicU64::new(0);
        let n = CASE.fetch_add(1, Ordering::Relaxed);
        SpillDir::create(&base.join(format!("case-{n}"))).unwrap()
    }

    #[derive(Clone, Debug)]
    enum Op {
        Push(Vec<u8>),
        Pop,
        Mark,
        Truncate(usize),
    }

    // A stack agrees with a Vec, with marks truncating in place: every pop returns what the model pops, and a truncation
    // lands the stack where the model's length at the mark says.
    proptest! {
        #[test]
        fn a_stack_agrees_with_a_vec_under_pushes_pops_marks_and_truncations(
            ops in vec(prop_oneof![
                vec(any::<u8>(), 0..40).prop_map(Op::Push),
                Just(Op::Pop),
                Just(Op::Mark),
                (0usize..8).prop_map(Op::Truncate),
            ], 0..200)
        ) {
            let base = pg_platform::testing::run_folder("spill", "stack-proptest").unwrap();
            let mut stack = SpillStack::new(case_dir(&base)).unwrap();
            let mut model: Vec<Vec<u8>> = Vec::new();
            // Each mark with the model's length when it was taken.
            let mut marks: Vec<(Mark, usize)> = Vec::new();
            for op in ops {
                match op {
                    Op::Push(item) => {
                        stack.push(&item).unwrap();
                        model.push(item);
                    }
                    Op::Pop => {
                        assert_eq!(stack.pop().unwrap(), model.pop());
                        marks.retain(|(_, n)| *n <= model.len());
                    }
                    Op::Mark => marks.push((stack.mark(), model.len())),
                    Op::Truncate(k) => {
                        if let Some(&(mark, n)) = marks.get(k % marks.len().max(1)) {
                            stack.truncate_to(mark).unwrap();
                            model.truncate(n);
                            marks.retain(|(_, m)| *m <= n);
                        }
                    }
                }
                assert_eq!(stack.len(), u64::try_from(model.len()).unwrap());
            }
            while let Some(item) = model.pop() {
                assert_eq!(stack.pop().unwrap(), Some(item));
            }
            assert_eq!(stack.pop().unwrap(), None);
        }
    }

    // A queue returns its items in order across many segments, and the segments it has read through are deleted.
    #[test]
    fn a_queue_is_first_in_first_out_across_segments() {
        let base = pg_platform::testing::run_folder("spill", "queue-fifo").unwrap();
        let dir = case_dir(&base);
        let folder = dir.path().to_path_buf();
        let mut queue = SpillQueue::with_segment_bytes(dir, 100).unwrap();
        let mut model = std::collections::VecDeque::new();
        // Pushes and pops interleaved, so the front and the back meet, rewind and cross several segments.
        for round in 0u32..400 {
            let item = round.to_le_bytes().repeat(usize::try_from(round % 13).unwrap());
            queue.push(&item).unwrap();
            model.push_back(item);
            if round % 3 != 0 {
                assert_eq!(queue.pop().unwrap(), model.pop_front());
            }
        }
        while let Some(item) = model.pop_front() {
            assert_eq!(queue.pop().unwrap(), Some(item));
        }
        assert_eq!(queue.pop().unwrap(), None);
        assert!(queue.is_empty());
        let queue_files = std::fs::read_dir(&folder)
            .unwrap()
            .filter(|e| e.as_ref().is_ok_and(|e| e.file_name().to_string_lossy().starts_with("queue-")))
            .count();
        assert_eq!(queue_files, 1, "only the back segment is left once the queue is empty");
    }

    // Marks return the stack to an earlier top in O(1), and a mark past the top is refused.
    #[test]
    fn a_mark_truncates_back_and_a_stale_mark_is_refused() {
        let base = pg_platform::testing::run_folder("spill", "stack-mark").unwrap();
        let mut stack = SpillStack::new(case_dir(&base)).unwrap();
        stack.push(b"a").unwrap();
        let mark = stack.mark();
        stack.push(b"bb").unwrap();
        stack.push(b"ccc").unwrap();
        stack.truncate_to(mark).unwrap();
        assert_eq!(stack.len(), 1);
        assert_eq!(stack.pop().unwrap(), Some(b"a".to_vec()));
        stack.push(b"d").unwrap();
        assert!(matches!(stack.truncate_to(Mark { items: 5, end: 99 }), Err(Error::StaleMark)));
    }
}
