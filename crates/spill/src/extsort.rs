//! The external sort. Records are collected in a fixed buffer, sorted stably in memory, and written as runs; runs are merged,
//! at most [`FAN_IN`] at a time, into the one stream the caller reads. A record that compares equal to an earlier one comes
//! out after it: the sort is stable, and the merge breaks ties by run, runs being in input order.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use pg_model::bytes::ByteUnits;

use crate::dir::SpillDir;
use crate::error::{Error, Result};
use crate::record::{check_record_len, read_len, record_len};

/// The runs one merge reads at once. A sort with more runs merges them in groups of this many, level by level.
pub const FAN_IN: usize = 64;

/// The sort buffer of a caller that does not choose one: 16 MiB, sized for speed. It is fixed, not a share of anything.
pub const DEFAULT_SORT_BUFFER: usize = 16 * usize::MIB;

/// The smallest buffer a sort is given, whatever the caller asks.
const MIN_BUFFER: usize = 4096;

/// The buffer of each run's reader and writer.
const IO_BUFFER: usize = 64 * usize::KIB;

/// A comparison of two records' keys (the records' bytes).
pub type KeyFn = fn(&[u8], &[u8]) -> Ordering;

/// Where a record sits in the sort buffer.
#[derive(Clone, Copy, Debug)]
struct Span {
    start: usize,
    end: usize,
}

/// The bookkeeping the buffer charges per record, on top of its bytes.
const SPAN_COST: usize = std::mem::size_of::<Span>();

/// The slice a span names in `data` (an empty slice for a span that does not fit it, which a span never does).
fn slice(data: &[u8], span: Span) -> &[u8] {
    data.get(span.start..span.end).unwrap_or(&[])
}

/// A stable external sort of byte records, by a key function. Push the records, then [`merge_reduce`](Self::merge_reduce)
/// for the sorted stream.
#[derive(Debug)]
pub struct ExtSort {
    buffer_bytes: usize,
    key: KeyFn,
    data: Vec<u8>,
    spans: Vec<Span>,
    runs: Vec<PathBuf>,
    next_run: u64,
    dir: SpillDir,
}

impl ExtSort {
    /// An empty sort in `dir`, with a buffer of `buffer_bytes` (raised to a small minimum) and records ordered by `key`.
    pub fn new(dir: SpillDir, buffer_bytes: usize, key: KeyFn) -> ExtSort {
        ExtSort {
            buffer_bytes: buffer_bytes.max(MIN_BUFFER),
            key,
            data: Vec::new(),
            spans: Vec::new(),
            runs: Vec::new(),
            next_run: 0,
            dir,
        }
    }

    /// Adds a record. When the buffer is full, its records are sorted and written as a run first.
    pub fn push(&mut self, record: &[u8]) -> Result<()> {
        check_record_len(record)?;
        let used = self.data.len() + self.spans.len() * SPAN_COST;
        if !self.spans.is_empty() && used + record.len() + SPAN_COST > self.buffer_bytes {
            self.flush_run()?;
        }
        let start = self.data.len();
        self.data.extend_from_slice(record);
        self.spans.push(Span { start, end: self.data.len() });
        Ok(())
    }

    /// The sorted records, as one stream. Where `reduce(earlier, later)` returns a record for two adjacent records of the
    /// stream, they are replaced by it: `reduce` joins records whose keys are equal (say, by summing a count), and it must
    /// be associative, since the merges apply it level by level. Records are combined as the merge reaches them, so the
    /// combined stream is never held in memory.
    pub fn merge_reduce<R>(mut self, reduce: R) -> Result<Sorted<R>>
    where
        R: Fn(&[u8], &[u8]) -> Option<Vec<u8>>,
    {
        self.flush_run()?;
        let mut level = std::mem::take(&mut self.runs);
        while level.len() > FAN_IN {
            let mut next_level = Vec::with_capacity(level.len() / FAN_IN + 1);
            let mut group = Vec::with_capacity(FAN_IN);
            for run in std::mem::take(&mut level) {
                group.push(run);
                if group.len() == FAN_IN {
                    next_level.push(self.merge_group(std::mem::take(&mut group), &reduce)?);
                }
            }
            if !group.is_empty() {
                next_level.push(self.merge_group(group, &reduce)?);
            }
            level = next_level;
        }
        let merge = Merge::new(&level, self.key, reduce)?;
        Ok(Sorted { merge, failed: false, _dir: self.dir })
    }

    /// Sorts the buffer's records stably and writes them as the next run. Nothing happens when the buffer is empty.
    fn flush_run(&mut self) -> Result<()> {
        if self.spans.is_empty() {
            return Ok(());
        }
        let key = self.key;
        let data = &self.data;
        self.spans.sort_by(|a, b| key(slice(data, *a), slice(data, *b)));
        let path = self.new_run_path();
        let mut out = RunWriter::create(&path)?;
        for span in &self.spans {
            out.push(slice(&self.data, *span))?;
        }
        out.finish()?;
        self.runs.push(path);
        self.data.clear();
        self.spans.clear();
        Ok(())
    }

    /// Merges a group of runs, in order, into one new run, which is returned; the group's runs are deleted.
    fn merge_group<R>(&mut self, group: Vec<PathBuf>, reduce: &R) -> Result<PathBuf>
    where
        R: Fn(&[u8], &[u8]) -> Option<Vec<u8>>,
    {
        let path = self.new_run_path();
        let mut out = RunWriter::create(&path)?;
        let mut merge = Merge::new(&group, self.key, reduce)?;
        while let Some(record) = merge.next_record()? {
            out.push(&record)?;
        }
        drop(merge);
        out.finish()?;
        for run in &group {
            fs::remove_file(run)?;
        }
        Ok(path)
    }

    /// A path for the next run, in the sort's folder.
    fn new_run_path(&mut self) -> PathBuf {
        let n = self.next_run;
        self.next_run += 1;
        self.dir.path().join(format!("run-{n}.bin"))
    }
}

/// The sorted stream of an [`ExtSort`]: records in key order, each as `Result`. After an error the stream ends.
#[derive(Debug)]
pub struct Sorted<R> {
    merge: Merge<R>,
    failed: bool,
    // Last, so the readers close before the folder (with the runs in it) is removed.
    _dir: SpillDir,
}

impl<R> Iterator for Sorted<R>
where
    R: Fn(&[u8], &[u8]) -> Option<Vec<u8>>,
{
    type Item = Result<Vec<u8>>;

    fn next(&mut self) -> Option<Result<Vec<u8>>> {
        if self.failed {
            return None;
        }
        match self.merge.next_record() {
            Ok(Some(record)) => Some(Ok(record)),
            Ok(None) => None,
            Err(error) => {
                self.failed = true;
                Some(Err(error))
            }
        }
    }
}

/// A record in a merge's heap: the head of one run. The heap is a min-heap by key, ties broken by the lower run.
#[derive(Debug)]
struct Head {
    record: Vec<u8>,
    run: usize,
    key: KeyFn,
}

impl PartialEq for Head {
    fn eq(&self, other: &Head) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Head {}

impl PartialOrd for Head {
    fn partial_cmp(&self, other: &Head) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Head {
    fn cmp(&self, other: &Head) -> Ordering {
        // The heap pops its greatest: the one whose key is least, and among equals the lowest run.
        (self.key)(&other.record, &self.record).then_with(|| other.run.cmp(&self.run))
    }
}

/// The k-way merge of runs, one record at a time, with `reduce` applied to adjacent records.
#[derive(Debug)]
struct Merge<R> {
    readers: Vec<RunReader>,
    heap: BinaryHeap<Head>,
    pending: Option<Vec<u8>>,
    key: KeyFn,
    reduce: R,
}

impl<R> Merge<R>
where
    R: Fn(&[u8], &[u8]) -> Option<Vec<u8>>,
{
    /// A merge of `runs`, whose first records are read now.
    fn new(runs: &[PathBuf], key: KeyFn, reduce: R) -> Result<Merge<R>> {
        let mut readers = Vec::with_capacity(runs.len());
        let mut heap = BinaryHeap::with_capacity(runs.len());
        for (run, path) in runs.iter().enumerate() {
            let mut reader = RunReader::open(path)?;
            if let Some(record) = reader.next_record()? {
                heap.push(Head { record, run, key });
            }
            readers.push(reader);
        }
        Ok(Merge { readers, heap, pending: None, key, reduce })
    }

    /// The next record of the merge, with the adjacent ones that `reduce` joins combined.
    fn next_record(&mut self) -> Result<Option<Vec<u8>>> {
        while let Some(Head { record, run, .. }) = self.heap.pop() {
            let Some(reader) = self.readers.get_mut(run) else {
                return Err(Error::Corrupt { what: "a merge's run" });
            };
            if let Some(next) = reader.next_record()? {
                self.heap.push(Head { record: next, run, key: self.key });
            }
            match self.pending.take() {
                None => self.pending = Some(record),
                Some(acc) => match (self.reduce)(&acc, &record) {
                    Some(joined) => self.pending = Some(joined),
                    None => {
                        self.pending = Some(record);
                        return Ok(Some(acc));
                    }
                },
            }
        }
        Ok(self.pending.take())
    }
}

/// A run's writer: each record as its `u32` length and its bytes.
struct RunWriter {
    out: BufWriter<File>,
}

impl RunWriter {
    fn create(path: &Path) -> Result<RunWriter> {
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        Ok(RunWriter { out: BufWriter::with_capacity(IO_BUFFER, file) })
    }

    fn push(&mut self, record: &[u8]) -> Result<()> {
        let len = record_len(record)?;
        self.out.write_all(&len.to_le_bytes())?;
        self.out.write_all(record)?;
        Ok(())
    }

    fn finish(mut self) -> Result<()> {
        self.out.flush()?;
        Ok(())
    }
}

/// A run's reader, one record at a time.
#[derive(Debug)]
struct RunReader {
    input: BufReader<File>,
}

impl RunReader {
    fn open(path: &Path) -> Result<RunReader> {
        let file = File::open(path)?;
        Ok(RunReader { input: BufReader::with_capacity(IO_BUFFER, file) })
    }

    /// The next record, or `None` at the run's end.
    fn next_record(&mut self) -> Result<Option<Vec<u8>>> {
        let mut head = [0u8; 4];
        let got = fill(&mut self.input, &mut head)?;
        if got == 0 {
            return Ok(None);
        }
        if got < head.len() {
            return Err(Error::Corrupt { what: "a run's record length cut short" });
        }
        let len = read_len(head)?;
        let mut record = vec![0u8; len];
        self.input.read_exact(&mut record)?;
        Ok(Some(record))
    }
}

/// Reads into `buf` until it is full or the input ends; the count read (less than `buf` only at the end).
fn fill(input: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let Some(rest) = buf.get_mut(filled..) else { break };
        let n = input.read(rest)?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by_key(a: &[u8], b: &[u8]) -> Ordering {
        a.get(..2).cmp(&b.get(..2))
    }

    /// Records of a two-byte key and a four-byte sequence number, from a fixed generator.
    fn records(n: u32, keys: u16) -> Vec<Vec<u8>> {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        (0..n)
            .map(|seq| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let key = u16::try_from(state % u64::from(keys)).unwrap();
                let mut record = key.to_be_bytes().to_vec();
                record.extend_from_slice(&seq.to_be_bytes());
                record
            })
            .collect()
    }

    // The sort equals a stable sort by key, with runs and merge levels: a small buffer makes more than FAN_IN runs.
    #[test]
    fn the_sort_equals_a_stable_sort() {
        let base = pg_platform::testing::run_folder("spill", "extsort-stable").unwrap();
        let dir = SpillDir::create(&base.join("sort")).unwrap();
        let input = records(40_000, 300);
        let mut sort = ExtSort::new(dir, 4096, by_key);
        for record in &input {
            sort.push(record).unwrap();
        }
        let got: Vec<Vec<u8>> = sort.merge_reduce(|_, _| None).unwrap().map(|r| r.unwrap()).collect();
        let mut expected = input;
        expected.sort_by(|a, b| by_key(a, b));
        assert_eq!(got, expected, "records with equal keys keep their input order");
    }

    // The reduce joins adjacent equal-key records as the merge reaches them: each key comes out once, with its count.
    /// The precondition of `merge_reduce` (an associative `reduce`): the same records give the same sums however the runs
    /// group, here many small runs against one.
    #[test]
    fn merge_reduce_gives_the_same_sums_however_the_runs_group() {
        let base = pg_platform::testing::run_folder("spill", "extsort-groups").unwrap();
        let sums = |buffer: usize, dir: &str| -> Vec<(u16, u32)> {
            let dir = SpillDir::create(&base.join(dir)).unwrap();
            let mut sort = ExtSort::new(dir, buffer, by_key);
            for seq in 0u32..30_000 {
                let key = u16::try_from(seq % 50).unwrap();
                let mut record = key.to_be_bytes().to_vec();
                record.extend_from_slice(&1u32.to_be_bytes());
                sort.push(&record).unwrap();
            }
            let sum = |a: &[u8], b: &[u8]| {
                (a.get(..2) == b.get(..2)).then(|| {
                    let count = u32::from_be_bytes(a[2..6].try_into().unwrap())
                        + u32::from_be_bytes(b[2..6].try_into().unwrap());
                    let mut joined = a[..2].to_vec();
                    joined.extend_from_slice(&count.to_be_bytes());
                    joined
                })
            };
            sort.merge_reduce(sum)
                .unwrap()
                .map(|r| {
                    let r = r.unwrap();
                    (u16::from_be_bytes([r[0], r[1]]), u32::from_be_bytes([r[2], r[3], r[4], r[5]]))
                })
                .collect()
        };
        let many_runs = sums(4096, "many");
        let one_run = sums(16 * usize::MIB, "one");
        assert_eq!(many_runs.len(), 50);
        assert_eq!(many_runs, one_run);
    }

    #[test]
    fn merge_reduce_joins_equal_keys_across_runs() {
        let base = pg_platform::testing::run_folder("spill", "extsort-reduce").unwrap();
        let dir = SpillDir::create(&base.join("sort")).unwrap();
        let mut sort = ExtSort::new(dir, 4096, by_key);
        let mut expected = [0u32; 50];
        for seq in 0u32..30_000 {
            let key = u16::try_from(seq % 50).unwrap();
            expected[usize::from(key)] += 1;
            let mut record = key.to_be_bytes().to_vec();
            record.extend_from_slice(&1u32.to_be_bytes());
            sort.push(&record).unwrap();
        }
        let sum = |a: &[u8], b: &[u8]| {
            (a.get(..2) == b.get(..2)).then(|| {
                let count =
                    u32::from_be_bytes(a[2..6].try_into().unwrap()) + u32::from_be_bytes(b[2..6].try_into().unwrap());
                let mut joined = a[..2].to_vec();
                joined.extend_from_slice(&count.to_be_bytes());
                joined
            })
        };
        let got: Vec<(u16, u32)> = sort
            .merge_reduce(sum)
            .unwrap()
            .map(|r| {
                let r = r.unwrap();
                (u16::from_be_bytes([r[0], r[1]]), u32::from_be_bytes([r[2], r[3], r[4], r[5]]))
            })
            .collect();
        assert_eq!(got.len(), 50);
        for (key, count) in got {
            assert_eq!(count, expected[usize::from(key)], "key {key}");
        }
    }

    // An empty sort is an empty stream.
    #[test]
    fn an_empty_sort_has_no_records() {
        let base = pg_platform::testing::run_folder("spill", "extsort-empty").unwrap();
        let dir = SpillDir::create(&base.join("sort")).unwrap();
        let mut stream = ExtSort::new(dir, DEFAULT_SORT_BUFFER, by_key).merge_reduce(|_, _| None).unwrap();
        assert!(stream.next().is_none());
    }
}
