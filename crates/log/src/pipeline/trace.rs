//! The trace stream's file (F12): `<run>.trace` beside the run file, written by one drain thread (`pg-trace`), and its
//! reader (`pg-driver log trace`).
//!
//! The emitters write fixed-width binary records into per-thread rings (`pg_span::trace`); this module's thread drains
//! them ([`pg_span::drain_traces`]) whenever a ring passes half full, a writer waits, or a quarter of a second has passed,
//! and appends them to the file in zstd-compressed blocks. Nothing goes through `tracing` or the run file's queue: a trace
//! record is a ring store for its emitter, and a compressed block write for the drain. The stream is turned on once the
//! drain runs (`start`, at the attach) and off at the shutdown (`stop`), which drains what is left.
//!
//! **The file.** A header, then blocks:
//!
//! | Bytes | Field |
//! |---|---|
//! | 0..8 | the magic `PGTRACE\0` |
//! | 8..12 | the file format version, `u32` little-endian ([`versions::TRACE_FORMAT_VERSION`]) |
//! | 12..16 | the record width in bytes, `u32` (`pg_span::TRACE_RECORD_BYTES`, 32) |
//!
//! Each block is a kind byte, the uncompressed length (`u32`), the compressed length (`u32`), then the zstd frame:
//!
//! - `N` (names): entries of a code (`u32`), a length (`u16`) and the name's UTF-8 bytes. The name table only grows, and
//!   each drain writes the names added since its previous one after its records, so a reader that has read the whole
//!   file knows every code (the reader reads the names first, in a pass of its own).
//! - `R` (records): chunks, each the writing thread's pulse serial (`u64`), its OS id (`u64`), the chunk's base time
//!   (`u64`, µs on `pg_span::mono_ms`'s anchor), the records' byte length (`u32`), then the records as
//!   `pg_span::decode_trace` reads them.
//!
//! A block is at most about a mebibyte uncompressed. A file cut short by a crash ends in a partial block, which the reader
//! stops at. Memory: the drain's buffer is one block; the reader's is one block, the name table, for `--unit` the set
//! of units linked to the one asked about, and for `--summary` the scan's folders in its look-ahead at once.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pg_model::bytes::ByteUnits;
use pg_model::containers::{MapExt as _, SetExt as _, VacantExt as _};
use pg_model::versions;
use pg_span::{TraceOp, Unit};

use super::file;
use super::record::unit_text;

/// The file's magic bytes.
pub const MAGIC: &[u8; 8] = b"PGTRACE\0";

/// The kind byte of a names block.
const NAMES: u8 = b'N';

/// The kind byte of a records block.
const RECORDS: u8 = b'R';

/// The uncompressed size at which a records block is written out (a drain also writes its last, smaller one).
const BLOCK_BYTES: usize = usize::MIB;

/// The largest block a reader accepts (a length beyond it is a torn or foreign file).
const MAX_BLOCK: usize = 64 * usize::MIB;

/// The zstd level: fast, and still several times smaller than the raw records.
const LEVEL: i32 = 3;

/// The longest the drain sleeps between two drains when no ring asks for one.
const DRAIN_EVERY: Duration = Duration::from_millis(250);

/// A chunk's header in a records block: serial, OS id, base time and length.
const CHUNK_HEADER: usize = 8 + 8 + 8 + 4;

/// Set by [`stop`]: the drain drains once more and ends.
static STOP: AtomicBool = AtomicBool::new(false);

/// The drain thread, once started.
static DRAIN: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// Creates `<run>.trace`, writes its header, turns the trace stream on and starts the drain thread (`pg-trace`), once per
/// process. Nothing happens before the run file exists, and a file or thread that can't be made leaves the stream off
/// (each failure is counted with the log's write failures).
pub(crate) fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let Some(path) = file::side_path(file::TRACE_EXT) else { return };
        let made = File::create(&path).and_then(|out| {
            let mut writer = TraceWriter::new(BufWriter::new(out));
            writer.header()?;
            Ok(writer)
        });
        let writer = match made {
            Ok(writer) => writer,
            Err(e) => {
                file::post_failure(format!("trace file: {e}"));
                return;
            }
        };
        pg_span::set_trace_enabled(true);
        match std::thread::Builder::new().name("pg-trace".to_string()).spawn(move || drain_loop(writer)) {
            Ok(handle) => *file::lock(&DRAIN) = Some(handle),
            Err(e) => {
                pg_span::set_trace_enabled(false);
                file::post_failure(format!("trace file: {e}"));
            }
        }
    });
}

/// Turns the stream off, and waits at most `bound` for the drain to write what is left and end. A drain still running at
/// the bound is left (the process is ending; the file then ends at its last whole block).
pub(crate) fn stop(bound: Duration) {
    STOP.store(true, Ordering::SeqCst);
    pg_span::set_trace_enabled(false);
    let Some(handle) = file::lock(&DRAIN).take() else { return };
    let deadline = Instant::now() + bound;
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    if handle.join().is_err() {
        file::post_failure("trace file: the drain thread panicked".to_string());
    }
}

/// The drain thread's loop: waits for a ring to ask (or a quarter of a second), drains every ring, writes the blocks and
/// the new names. A write that fails turns the stream off (so no emitter waits on a drain that can't write) and ends.
fn drain_loop(mut writer: TraceWriter<BufWriter<File>>) {
    loop {
        let stopping = STOP.load(Ordering::SeqCst);
        if !stopping {
            pg_span::wait_traces(DRAIN_EVERY);
        }
        if let Err(e) = writer.drain_once() {
            pg_span::set_trace_enabled(false);
            file::post_failure(format!("trace file: {e}"));
            return;
        }
        if stopping {
            return;
        }
    }
}

/// The trace file's writer: the header, the records blocks and the names blocks, over any output (a file; a buffer in
/// the tests).
pub(crate) struct TraceWriter<W: Write> {
    out: W,
    /// The records block being filled.
    block: Vec<u8>,
    /// The highest name code written so far.
    names_through: u32,
}

impl<W: Write> TraceWriter<W> {
    /// A writer that has written nothing.
    pub(crate) fn new(out: W) -> TraceWriter<W> {
        TraceWriter { out, block: Vec::new(), names_through: 0 }
    }

    /// Writes the header.
    pub(crate) fn header(&mut self) -> io::Result<()> {
        self.out.write_all(MAGIC)?;
        let version = u32::try_from(versions::TRACE_FORMAT_VERSION).unwrap_or(u32::MAX);
        self.out.write_all(&version.to_le_bytes())?;
        let width = u32::try_from(pg_span::TRACE_RECORD_BYTES).unwrap_or(u32::MAX);
        self.out.write_all(&width.to_le_bytes())?;
        self.out.flush()
    }

    /// Drains every ring into records blocks, then writes the names added since the last drain, and flushes.
    fn drain_once(&mut self) -> io::Result<()> {
        let mut failed: Option<io::Error> = None;
        pg_span::drain_traces(&mut |chunk| {
            if failed.is_none()
                && let Err(e) = self.chunk(chunk.thread, chunk.tid, chunk.base_us, chunk.records)
            {
                failed = Some(e);
            }
        });
        if let Some(e) = failed {
            return Err(e);
        }
        self.end_block()?;
        self.names(&pg_span::trace_names())?;
        self.out.flush()
    }

    /// Adds one thread's chunk to the block being filled, writing the block out first when the chunk would overfill it.
    pub(crate) fn chunk(&mut self, thread: u64, tid: u64, base_us: u64, records: &[u8]) -> io::Result<()> {
        if !self.block.is_empty() && self.block.len().saturating_add(records.len()) > BLOCK_BYTES {
            self.end_block()?;
        }
        let len = u32::try_from(records.len()).map_err(|_| io::Error::other("a trace chunk over 4 GiB"))?;
        self.block.extend_from_slice(&thread.to_le_bytes());
        self.block.extend_from_slice(&tid.to_le_bytes());
        self.block.extend_from_slice(&base_us.to_le_bytes());
        self.block.extend_from_slice(&len.to_le_bytes());
        self.block.extend_from_slice(records);
        Ok(())
    }

    /// Writes out the records block being filled, if it has anything.
    pub(crate) fn end_block(&mut self) -> io::Result<()> {
        if self.block.is_empty() {
            return Ok(());
        }
        let block = std::mem::take(&mut self.block);
        let written = write_block(&mut self.out, RECORDS, &block);
        // The buffer is kept for the next block (its capacity is one block).
        self.block = block;
        self.block.clear();
        written
    }

    /// Writes the names of `table` whose codes are above the last one written, as one names block.
    pub(crate) fn names(&mut self, table: &[(u32, &str)]) -> io::Result<()> {
        let mut raw = Vec::new();
        let mut through = self.names_through;
        for (code, name) in table.iter().filter(|(code, _)| *code > self.names_through) {
            let bytes = name.as_bytes();
            let len = u16::try_from(bytes.len()).unwrap_or(u16::MAX);
            raw.extend_from_slice(&code.to_le_bytes());
            raw.extend_from_slice(&len.to_le_bytes());
            raw.extend_from_slice(bytes.get(..usize::from(len)).unwrap_or(bytes));
            through = through.max(*code);
        }
        if raw.is_empty() {
            return Ok(());
        }
        write_block(&mut self.out, NAMES, &raw)?;
        self.names_through = through;
        Ok(())
    }

    /// The output, flushed (for the tests).
    #[cfg(test)]
    fn into_inner(mut self) -> io::Result<W> {
        self.end_block()?;
        self.out.flush()?;
        Ok(self.out)
    }
}

/// Writes one block: its kind, its lengths and its zstd frame.
fn write_block<W: Write>(out: &mut W, kind: u8, raw: &[u8]) -> io::Result<()> {
    let packed = zstd::bulk::compress(raw, LEVEL)?;
    let raw_len = u32::try_from(raw.len()).map_err(|_| io::Error::other("a trace block over 4 GiB"))?;
    let packed_len = u32::try_from(packed.len()).map_err(|_| io::Error::other("a trace block over 4 GiB"))?;
    out.write_all(&[kind])?;
    out.write_all(&raw_len.to_le_bytes())?;
    out.write_all(&packed_len.to_le_bytes())?;
    out.write_all(&packed)
}

/// One record of a trace file, as the reader gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceLine {
    /// The writing thread's pulse serial.
    pub thread: u64,
    /// The writing thread's OS id.
    pub tid: u64,
    /// The record.
    pub record: pg_span::TraceRecord,
}

/// Reads a trace file's blocks one at a time.
struct Blocks<R: Read> {
    input: R,
}

impl<R: Read> Blocks<R> {
    /// Checks the header and returns the block reader. A file of another version or width is refused.
    fn open(mut input: R) -> io::Result<Blocks<R>> {
        let mut header = [0u8; 16];
        input.read_exact(&mut header)?;
        let (magic, rest) = header.split_at(8);
        if magic != MAGIC {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not a trace file (bad magic)"));
        }
        let version = u32_at(rest, 0);
        let width = u32_at(rest, 4);
        let reads = versions::TRACE_FORMAT_VERSION;
        if i64::from(version) != reads || usize::try_from(width).ok() != Some(pg_span::TRACE_RECORD_BYTES) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("trace file version {version}, record width {width}: this reader reads version {reads}"),
            ));
        }
        Ok(Blocks { input })
    }

    /// The next block's kind and uncompressed bytes; `None` at the end, or at a block cut short.
    fn next_block(&mut self) -> io::Result<Option<(u8, Vec<u8>)>> {
        let mut head = [0u8; 9];
        match self.input.read_exact(&mut head) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e),
        }
        let (kind, lengths) = head.split_at(1);
        let raw_len = usize::try_from(u32_at(lengths, 0)).unwrap_or(usize::MAX);
        let packed_len = usize::try_from(u32_at(lengths, 4)).unwrap_or(usize::MAX);
        if raw_len > MAX_BLOCK || packed_len > MAX_BLOCK {
            return Ok(None);
        }
        let mut packed = vec![0u8; packed_len];
        match self.input.read_exact(&mut packed) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e),
        }
        let raw = zstd::bulk::decompress(&packed, raw_len)?;
        Ok(Some((kind.first().copied().unwrap_or(0), raw)))
    }
}

/// The little-endian `u32` at `at` of `bytes` (0 past the end).
fn u32_at(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at.saturating_add(4)).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes)
}

/// The little-endian `u64` at `at` of `bytes` (0 past the end).
fn u64_at(bytes: &[u8], at: usize) -> u64 {
    bytes.get(at..at.saturating_add(8)).and_then(|b| b.try_into().ok()).map_or(0, u64::from_le_bytes)
}

/// The names of a names block, into `names`. A code is named once in a trace (the table only grows), so a block that names
/// a code differently is a foreign or damaged file, and is refused.
fn read_names(raw: &[u8], names: &mut BTreeMap<u32, String>) -> io::Result<()> {
    let mut at = 0usize;
    while at.saturating_add(6) <= raw.len() {
        let code = u32_at(raw, at);
        let len = raw.get(at + 4..at + 6).and_then(|b| b.try_into().ok()).map_or(0, u16::from_le_bytes);
        let start = at + 6;
        let end = start.saturating_add(usize::from(len));
        let Some(bytes) = raw.get(start..end) else { return Ok(()) };
        let name = String::from_utf8_lossy(bytes).into_owned();
        match names.entry(code) {
            Entry::Vacant(slot) => slot.fill(name),
            Entry::Occupied(named) if *named.get() == name => {}
            Entry::Occupied(named) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("trace name code {code} is named twice, as {:?} and {name:?}", named.get()),
                ));
            }
        }
        at = end;
    }
    Ok(())
}

/// Calls `each` with every record of a records block, in the order written.
fn read_records(raw: &[u8], each: &mut dyn FnMut(TraceLine)) {
    let mut at = 0usize;
    while at.saturating_add(CHUNK_HEADER) <= raw.len() {
        let thread = u64_at(raw, at);
        let tid = u64_at(raw, at + 8);
        let base_us = u64_at(raw, at + 16);
        let len = usize::try_from(u32_at(raw, at + 24)).unwrap_or(usize::MAX);
        let start = at + CHUNK_HEADER;
        let end = start.saturating_add(len).min(raw.len());
        let Some(records) = raw.get(start..end) else { return };
        for record in pg_span::decode_trace(records, base_us) {
            each(TraceLine { thread, tid, record });
        }
        at = end;
    }
}

/// The trace file of `path`: the path itself when it is a `.trace` file, else the `.trace` beside the run file.
pub fn trace_path(path: &Path) -> std::path::PathBuf {
    if path.extension().is_some_and(|ext| ext == file::TRACE_EXT) {
        path.to_path_buf()
    } else {
        path.with_extension(file::TRACE_EXT)
    }
}

/// Every name code of the trace file at `path` with its name: one pass over the file's names blocks.
pub fn read_trace_names(path: &Path) -> io::Result<BTreeMap<u32, String>> {
    let mut blocks = Blocks::open(BufReader::new(File::open(path)?))?;
    let mut names = BTreeMap::new();
    while let Some((kind, raw)) = blocks.next_block()? {
        if kind == NAMES {
            read_names(&raw, &mut names)?;
        }
    }
    Ok(names)
}

/// Calls `each` with every record of the trace file at `path`, in file order (each thread's records in the order it wrote
/// them; threads interleave by drain). Streams: one block in memory at a time.
pub fn for_each_trace(path: &Path, each: &mut dyn FnMut(TraceLine)) -> io::Result<()> {
    let mut blocks = Blocks::open(BufReader::new(File::open(path)?))?;
    while let Some((kind, raw)) = blocks.next_block()? {
        if kind == RECORDS {
            read_records(&raw, each);
        }
    }
    Ok(())
}

/// The units linked to `unit` in the trace file at `path` (it included): a `link_from` record followed by its `link_to`
/// joins the two units, both ways, and the joins are followed until the set stops growing. Bounded by the links that
/// touch the set; a file's passes are repeated at most a few times (a chain of links is short).
pub fn linked_units(path: &Path, unit: Unit) -> io::Result<Vec<Unit>> {
    let mut set = BTreeSet::from([UnitKey(unit)]);
    // A pass adds every unit joined to one in the set; a chain written out of order needs another pass.
    for _ in 0..8 {
        let before = set.len();
        let mut from: BTreeMap<u64, Unit> = BTreeMap::new();
        for_each_trace(path, &mut |line| match line.record.op {
            TraceOp::LinkFrom => {
                if let Some(u) = line.record.unit {
                    from.put(line.thread, u);
                }
            }
            TraceOp::LinkTo => {
                if let (Some(a), Some(b)) = (from.remove(&line.thread), line.record.unit)
                    && (set.contains(&UnitKey(a)) || set.contains(&UnitKey(b)))
                {
                    set.put(UnitKey(a));
                    set.put(UnitKey(b));
                }
            }
            _ => {}
        })?;
        if set.len() == before {
            break;
        }
    }
    Ok(set.into_iter().map(|key| key.0).collect())
}

/// A unit as an ordered key (`Unit` itself is not `Ord`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UnitKey(Unit);

impl Ord for UnitKey {
    fn cmp(&self, other: &UnitKey) -> std::cmp::Ordering {
        self.0.parts().cmp(&other.0.parts())
    }
}

impl PartialOrd for UnitKey {
    fn partial_cmp(&self, other: &UnitKey) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// A unit from its text as the records write it (`file:12`, `identity:3:77`, `folder:5`, `batch:2`, `other:9`,
/// `listing:81985529216486895`).
pub fn unit_of_text(text: &str) -> Option<Unit> {
    let (kind, a, b) = super::record::parse_unit(text)?;
    let code = match kind {
        "file" => 1,
        "identity" => 2,
        "folder" => 3,
        "batch" => 4,
        "other" => 5,
        "listing" => 6,
        _ => return None,
    };
    Unit::from_parts(code, a, b)
}

/// One record as a line of text: its time (ms since the process's anchor), thread, op, name, unit and value.
pub fn line_text(line: &TraceLine, names: &BTreeMap<u32, String>) -> String {
    let r = &line.record;
    let name = match r.name {
        0 => String::new(),
        code => names.get(&code).cloned().unwrap_or_else(|| format!("#{code}")),
    };
    let unit = r.unit.map(|u| unit_text(&u)).unwrap_or_default();
    let value = match r.op {
        TraceOp::UnitEnd | TraceOp::Step => format!("{:.3} ms", pg_model::num::size(r.value) / 1000.0),
        _ => r.value.to_string(),
    };
    format!(
        "{:>12.3} tid {:<6} {:<10} {:<28} {:<20} {}",
        pg_model::num::size(r.mono_us) / 1000.0,
        line.tid,
        r.op.as_str(),
        name,
        unit,
        value
    )
}

/// Writes the trace file of `path` (a run file or its `.trace`) to `out`, one line per record; with `unit`, only the
/// records of that unit and the units linked to it. Returns the records written.
pub fn print_trace(path: &Path, unit: Option<&str>, out: &mut dyn Write) -> io::Result<u64> {
    let path = trace_path(path);
    let names = read_trace_names(&path)?;
    let wanted: Option<BTreeSet<UnitKey>> = match unit {
        Some(text) => {
            let unit = unit_of_text(text).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, format!("not a unit: {text} (kind:id, as file:12)"))
            })?;
            Some(linked_units(&path, unit)?.into_iter().map(UnitKey).collect())
        }
        None => None,
    };
    let mut written = 0u64;
    let mut failed: Option<io::Error> = None;
    for_each_trace(&path, &mut |line| {
        if failed.is_some() {
            return;
        }
        if let Some(set) = &wanted
            && !line.record.unit.is_some_and(|u| set.contains(&UnitKey(u)))
        {
            return;
        }
        match writeln!(out, "{}", line_text(&line, &names)) {
            Ok(()) => written += 1,
            Err(e) => failed = Some(e),
        }
    })?;
    match failed {
        Some(e) => Err(e),
        None => Ok(written),
    }
}

/// The tally of one op and name in a trace's summary ([`summarize_trace`]): its records, and for the timed ops (a step, a
/// unit's end) their total, their longest and a histogram of their times by power of two (bucket `b` holds the times
/// under `2^b` µs), from which the quantiles are read as bounds.
#[derive(Debug, Clone)]
struct Tally {
    count: u64,
    total_us: u64,
    max_us: u64,
    buckets: [u64; 65],
}

impl Tally {
    fn new() -> Tally {
        Tally { count: 0, total_us: 0, max_us: 0, buckets: [0; 65] }
    }

    fn add(&mut self, timed: bool, us: u64) {
        self.count += 1;
        if timed {
            self.total_us = self.total_us.saturating_add(us);
            self.max_us = self.max_us.max(us);
            let bucket = usize::try_from(u64::BITS - us.leading_zeros()).unwrap_or(64);
            if let Some(slot) = self.buckets.get_mut(bucket) {
                *slot += 1;
            }
        }
    }

    /// The bound under which the fraction `q` of the times fall, in ms: the upper end of the bucket that reaches it.
    fn quantile_ms(&self, q: f64) -> f64 {
        let wanted = (pg_model::num::size(self.count) * q).ceil();
        let mut seen = 0u64;
        for (bucket, n) in self.buckets.iter().enumerate() {
            seen += n;
            if pg_model::num::size(seen) >= wanted && seen > 0 {
                let exp = i32::try_from(bucket).unwrap_or(64);
                return 2f64.powi(exp) / 1000.0;
            }
        }
        pg_model::num::size(self.max_us) / 1000.0
    }
}

/// Whether `op`'s value is a time (µs).
fn timed(op: TraceOp) -> bool {
    matches!(op, TraceOp::Step | TraceOp::UnitEnd)
}

/// The scan's look-ahead events (F19), each tagged with a folder's listing unit: a folder offered to the workers, a
/// listing dropped to make room, the walk's need of the folder (its value how the walk found it), and the walk's wait
/// for a worker's listing (a step of the walk's folder unit, after the need on the same thread).
const AHEAD_OFFER: &str = "scan.ahead_offer";
/// See [`AHEAD_OFFER`].
const AHEAD_DROP: &str = "scan.ahead_drop";
/// See [`AHEAD_OFFER`].
const AHEAD_NEED: &str = "scan.ahead_need";
/// See [`AHEAD_OFFER`].
const WAIT_LISTING: &str = "scan.wait_listing";

/// A scan worker's listing, one event per listing by how it ended (`pg_scan`'s `worker_outcome`), its value the entries
/// it read: all of a folder's for an inline listing, the first piece's for a streamed one (the walk lists the rest).
const WORKER_LISTINGS: [&str; 6] = [
    "scan.worker_inline",
    "scan.worker_streamed",
    "scan.worker_unreadable",
    "scan.worker_failed",
    "scan.worker_panicked",
    "scan.worker_stopped",
];

/// The worker listing whose value is only its first piece's entries (see [`WORKER_LISTINGS`]).
const WORKER_STREAMED: &str = "scan.worker_streamed";

/// Events whose value is not a count, so a mean of it means nothing: a listed file's file reference (`scan.file`), and
/// an offer, whose value is always 0.
const VALUE_NOT_A_COUNT: [&str; 2] = ["scan.file", AHEAD_OFFER];

/// How the walk found a folder as it came to it, as the summary sorts the needs: by the code the walk wrote
/// (`scan.ahead_need`: 0 never offered, 1 ready, 2 being listed, 3 offered and not taken, 4 not in the look-ahead), a
/// wait for a listing split by whether the folder's listing was dropped before (a listing made, dropped and made again).
const NEED_CLASSES: [&str; 7] = [
    "never offered: the walk lists it",
    "listing ready",
    "waited: first listing",
    "waited: listed again after a drop",
    "offered, not taken: the walk lists it",
    "not in the look-ahead: the walk lists it",
    "unknown code",
];

/// The class in [`NEED_CLASSES`] of a need of code `code`, for a folder whose listing was dropped before or not.
fn need_class(code: u64, dropped: bool) -> usize {
    match code {
        0 => 0,
        1 => 1,
        2 if dropped => 3,
        2 => 2,
        3 => 4,
        4 => 5,
        _ => 6,
    }
}

/// A folder in the look-ahead, from its first offer to the walk's need of it: when it was first offered, and the
/// listings of it dropped.
#[derive(Debug, Clone, Copy, Default)]
struct Flight {
    offered_us: Option<u64>,
    drops: u64,
}

/// The needs of one class: their count, the offer-to-need time summed over those offered, and the walk's waits after
/// them (count and time).
#[derive(Debug, Clone, Copy, Default)]
struct NeedTally {
    count: u64,
    aged: u64,
    age_us: u64,
    waits: u64,
    wait_us: u64,
}

/// The look-ahead's events read in one pass: the offers and drops, the folders between their offer and their need, the
/// needs by class, and per thread the class of its last need, whose wait step follows. Bounded by the folders in the
/// look-ahead at once (a need takes its folder out; what a stopped walk leaves is at most its pool) and by the threads,
/// never by the records.
#[derive(Debug, Default)]
struct LookAhead {
    codes: [Option<u32>; 4],
    offers: u64,
    drops: u64,
    flights: BTreeMap<u64, Flight>,
    needs: [NeedTally; 7],
    /// Per thread, the class of its last need whose wait step is still to come.
    awaiting: BTreeMap<u64, usize>,
}

impl LookAhead {
    /// The reader of the trace whose names are `names` (codes of the look-ahead's names, when the trace has them).
    fn new(names: &BTreeMap<u32, String>) -> LookAhead {
        let code = |wanted: &str| names.iter().find(|(_, name)| name.as_str() == wanted).map(|(code, _)| *code);
        LookAhead { codes: [AHEAD_OFFER, AHEAD_DROP, AHEAD_NEED, WAIT_LISTING].map(code), ..LookAhead::default() }
    }

    /// Reads one record of thread `tid`.
    fn add(&mut self, tid: u64, r: &pg_span::TraceRecord) {
        let [offer, dropped, need, wait] = self.codes;
        let is = |code: Option<u32>| code == Some(r.name);
        if r.op == TraceOp::Step && is(wait) {
            if let Some(class) = self.awaiting.remove(&tid)
                && let Some(tally) = self.needs.get_mut(class)
            {
                tally.waits += 1;
                tally.wait_us = tally.wait_us.saturating_add(r.value);
            }
            return;
        }
        let (TraceOp::Event, Some(Unit::Listing(folder))) = (r.op, r.unit) else { return };
        if is(offer) {
            self.offers += 1;
            let flight = self.flights.entry(folder).or_default();
            flight.offered_us = flight.offered_us.or(Some(r.mono_us));
        } else if is(dropped) {
            self.drops += 1;
            self.flights.entry(folder).or_default().drops += 1;
        } else if is(need) {
            let flight = self.flights.remove(&folder).unwrap_or_default();
            let class = need_class(r.value, flight.drops > 0);
            if let Some(tally) = self.needs.get_mut(class) {
                tally.count += 1;
                if let Some(offered) = flight.offered_us {
                    tally.aged += 1;
                    tally.age_us = tally.age_us.saturating_add(r.mono_us.saturating_sub(offered));
                }
            }
            // A folder never offered has no wait; any other's wait step closes next on this thread.
            if r.value == 0 {
                self.awaiting.forget(&tid);
            } else {
                self.awaiting.put(tid, class);
            }
        }
    }

    /// Writes the look-ahead's section, if the trace had any of its events.
    fn write(&self, out: &mut dyn Write) -> io::Result<()> {
        let needs: u64 = self.needs.iter().map(|t| t.count).sum();
        if self.offers == 0 && self.drops == 0 && needs == 0 {
            return Ok(());
        }
        writeln!(out)?;
        writeln!(
            out,
            "look-ahead: {} folders offered, {} listings dropped, {needs} folders needed by the walk:",
            self.offers, self.drops
        )?;
        writeln!(
            out,
            "  {:<40} {:>9} {:>17} {:>9} {:>10}",
            "found", "folders", "offer→need avg ms", "waits", "wait s"
        )?;
        for (class, tally) in NEED_CLASSES.iter().zip(&self.needs).filter(|(_, t)| t.count > 0) {
            let age = if tally.aged > 0 {
                format!("{:.1}", pg_model::num::size(tally.age_us) / pg_model::num::size(tally.aged) / 1000.0)
            } else {
                "-".to_string()
            };
            writeln!(
                out,
                "  {class:<40} {:>9} {age:>17} {:>9} {:>10.1}",
                tally.count,
                tally.waits,
                pg_model::num::size(tally.wait_us) / 1_000_000.0
            )?;
        }
        Ok(())
    }
}

/// Writes a summary of the trace file of `path` (a run file or its `.trace`) to `out`, read in one pass; with `unit`, of
/// that unit's records and its linked units' only. The summary: the records, threads (those with steps among them: a
/// scan's workers' listings are units of their own, so their steps count) and time span; per op and name, the records
/// and, for steps and units, their total, longest and quantile bounds; per thread, its steps' time; the scan's look-ahead
/// (F19: its offers and drops, and how the walk found each folder it needed, its waits for a listing split into a first
/// listing and one made again after a drop); and the `top` slowest units. Memory: the name table, a tally per op and
/// name, one per thread and step, the folders in the look-ahead at once, and `top` units: none grows with the records.
pub fn summarize_trace(path: &Path, unit: Option<&str>, top: usize, out: &mut dyn Write) -> io::Result<()> {
    let path = trace_path(path);
    let names = read_trace_names(&path)?;
    let wanted: Option<BTreeSet<UnitKey>> = match unit {
        Some(text) => {
            let unit = unit_of_text(text).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, format!("not a unit: {text} (kind:id, as file:12)"))
            })?;
            Some(linked_units(&path, unit)?.into_iter().map(UnitKey).collect())
        }
        None => None,
    };
    let mut tallies: BTreeMap<(&'static str, u32), Tally> = BTreeMap::new();
    let mut per_thread: BTreeMap<(u64, u32), (u64, u64)> = BTreeMap::new();
    let mut ahead = LookAhead::new(&names);
    let mut all_threads: BTreeSet<u64> = BTreeSet::new();
    // The slowest units: (time, unit, name code), the slowest first, at most `top`.
    let mut slowest: Vec<(u64, (u8, u64, u64), u32)> = Vec::new();
    let (mut records, mut first, mut last) = (0u64, u64::MAX, 0u64);
    for_each_trace(&path, &mut |line| {
        if let Some(set) = &wanted
            && !line.record.unit.is_some_and(|u| set.contains(&UnitKey(u)))
        {
            return;
        }
        let r = &line.record;
        records += 1;
        first = first.min(r.mono_us);
        last = last.max(r.mono_us);
        tallies.entry((r.op.as_str(), r.name)).or_insert_with(Tally::new).add(timed(r.op), r.value);
        ahead.add(line.tid, r);
        all_threads.put(line.tid);
        if r.op == TraceOp::Step {
            let slot = per_thread.entry((line.tid, r.name)).or_insert((0, 0));
            slot.0 += 1;
            slot.1 = slot.1.saturating_add(r.value);
        }
        if r.op == TraceOp::UnitEnd
            && top > 0
            && let Some(u) = r.unit
        {
            let entry = (r.value, u.parts(), r.name);
            let at = slowest.partition_point(|kept| *kept > entry);
            slowest.insert(at, entry);
            slowest.truncate(top);
        }
    })?;
    let name_of = |code: u32| match code {
        0 => String::new(),
        code => names.get(&code).cloned().unwrap_or_else(|| format!("#{code}")),
    };
    let secs = |us: u64| pg_model::num::size(us) / 1_000_000.0;
    if records == 0 {
        writeln!(out, "no records")?;
        return Ok(());
    }
    let threads: BTreeSet<u64> = per_thread.keys().map(|(tid, _)| *tid).collect();
    writeln!(
        out,
        "{records} records, from {:.1} s to {:.1} s; {} threads, {} with steps",
        secs(first),
        secs(last),
        all_threads.len(),
        threads.len()
    )?;
    writeln!(out)?;
    writeln!(
        out,
        "{:<10} {:<28} {:>11} {:>10} {:>10} {:>9} {:>9} {:>9}",
        "op", "name", "records", "total s", "max ms", "p50 ≤ms", "p90 ≤ms", "p99 ≤ms"
    )?;
    let mut rows: Vec<_> = tallies.iter().collect();
    rows.sort_by(|a, b| b.1.total_us.cmp(&a.1.total_us).then(b.1.count.cmp(&a.1.count)));
    for ((op, code), t) in rows {
        if t.total_us > 0 || t.max_us > 0 {
            writeln!(
                out,
                "{op:<10} {:<28} {:>11} {:>10.1} {:>10.1} {:>9.2} {:>9.2} {:>9.2}",
                name_of(*code),
                t.count,
                secs(t.total_us),
                pg_model::num::size(t.max_us) / 1000.0,
                t.quantile_ms(0.5),
                t.quantile_ms(0.9),
                t.quantile_ms(0.99)
            )?;
        } else {
            writeln!(out, "{op:<10} {:<28} {:>11}", name_of(*code), t.count)?;
        }
    }
    writeln!(out)?;
    writeln!(out, "steps per thread:")?;
    let mut by_thread: Vec<_> = per_thread.iter().collect();
    by_thread.sort_by(|a, b| a.0.0.cmp(&b.0.0).then(b.1.1.cmp(&a.1.1)));
    for ((tid, code), (count, total)) in by_thread {
        writeln!(out, "  tid {tid:<7} {:<28} {count:>11} {:>10.1} s", name_of(*code), secs(*total))?;
    }
    ahead.write(out)?;
    if !slowest.is_empty() {
        writeln!(out)?;
        writeln!(out, "the {} slowest units:", slowest.len())?;
        for (us, (kind, a, b), code) in slowest {
            let text = Unit::from_parts(kind, a, b).map(|u| unit_text(&u)).unwrap_or_default();
            writeln!(out, "  {:>10.1} ms  {:<20} {}", pg_model::num::size(us) / 1000.0, name_of(code), text)?;
        }
    }
    Ok(())
}

/// One bucket of [`course_of_trace`]: per timed name (a step or a unit's end), its tally; per event name, its count and
/// the sum of its values; and the look-ahead's needs by the code the walk wrote.
#[derive(Default)]
struct Bucket {
    timed: BTreeMap<(&'static str, u32), Tally>,
    events: BTreeMap<u32, (u64, u64)>,
    needs: BTreeMap<u64, u64>,
}

/// The course of a run's trace stream (`<run>.trace` beside `path`), in buckets of `bucket_s` seconds on the app's
/// clock: per bucket, each step's and unit's count, total, mean and quantiles (so a latency that changes over the run
/// shows: a disk's listings, the walk's waits); each event's count, and its mean value where the value is a count
/// (`VALUE_NOT_A_COUNT`); the mean entries over every worker listing, however it ended (`WORKER_LISTINGS`; a streamed
/// listing counts its first piece); and the walk's needs of folders by how it found them (`scan.ahead_need`). One pass;
/// the memory is the buckets', a few per minute of the run, never the records'.
pub fn course_of_trace(path: &Path, bucket_s: u64, out: &mut dyn Write) -> io::Result<()> {
    let path = trace_path(path);
    let names = read_trace_names(&path)?;
    let code_of = |name: &str| names.iter().find(|(_, n)| n.as_str() == name).map(|(code, _)| *code);
    let need = code_of(AHEAD_NEED);
    let listings: Vec<u32> = WORKER_LISTINGS.iter().filter_map(|n| code_of(n)).collect();
    let streamed = code_of(WORKER_STREAMED);
    let not_counts: Vec<u32> = VALUE_NOT_A_COUNT.iter().filter_map(|n| code_of(n)).collect();
    let bucket_us = bucket_s.max(1).saturating_mul(1_000_000);
    let mut buckets: BTreeMap<u64, Bucket> = BTreeMap::new();
    for_each_trace(&path, &mut |line| {
        let r = &line.record;
        let bucket = buckets.entry(r.mono_us / bucket_us).or_default();
        match r.op {
            TraceOp::Step | TraceOp::UnitEnd => {
                bucket.timed.entry((r.op.as_str(), r.name)).or_insert_with(Tally::new).add(true, r.value);
            }
            TraceOp::Event if Some(r.name) == need => *bucket.needs.entry(r.value).or_default() += 1,
            TraceOp::Event => {
                let slot = bucket.events.entry(r.name).or_insert((0, 0));
                slot.0 += 1;
                slot.1 = slot.1.saturating_add(r.value);
            }
            _ => {}
        }
    })?;
    if buckets.is_empty() {
        writeln!(out, "no records")?;
        return Ok(());
    }
    let name_of = |code: u32| names.get(&code).cloned().unwrap_or_else(|| format!("#{code}"));
    writeln!(
        out,
        "{:>8}  {:<10} {:<28} {:>10} {:>9} {:>9} {:>8} {:>8} {:>8}",
        "from s", "op", "name", "count", "total s", "mean ms", "p50 ≤ms", "p90 ≤ms", "p99 ≤ms"
    )?;
    for (index, bucket) in &buckets {
        let from = index.saturating_mul(bucket_s.max(1));
        let mut rows: Vec<_> = bucket.timed.iter().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1.total_us));
        for ((op, code), t) in rows {
            let mean_ms = pg_model::num::size(t.total_us) / pg_model::num::size(t.count.max(1)) / 1000.0;
            writeln!(
                out,
                "{from:>8}  {op:<10} {:<28} {:>10} {:>9.1} {:>9.2} {:>8.2} {:>8.2} {:>8.2}",
                name_of(*code),
                t.count,
                pg_model::num::size(t.total_us) / 1_000_000.0,
                mean_ms,
                t.quantile_ms(0.5),
                t.quantile_ms(0.9),
                t.quantile_ms(0.99)
            )?;
        }
        let mean = |sum: u64, count: u64| pg_model::num::size(sum) / pg_model::num::size(count.max(1));
        let (mut listed, mut entries) = (0u64, 0u64);
        for (code, (count, sum)) in &bucket.events {
            let name = name_of(*code);
            if not_counts.contains(code) {
                writeln!(out, "{from:>8}  {:<10} {name:<28} {count:>10}", "event")?;
                continue;
            }
            let what = if Some(*code) == streamed {
                "(mean entries of the first piece)"
            } else if listings.contains(code) {
                "(mean entries)"
            } else {
                "(mean value)"
            };
            if listings.contains(code) {
                listed += count;
                entries = entries.saturating_add(*sum);
            }
            writeln!(
                out,
                "{from:>8}  {:<10} {name:<28} {count:>10} {:>9} {:>9.1}  {what}",
                "event",
                "",
                mean(*sum, *count)
            )?;
        }
        if listed > 0 {
            writeln!(
                out,
                "{from:>8}  {:<10} {:<28} {listed:>10} {:>9} {:>9.1}  (mean entries; a streamed one its first piece)",
                "listings",
                "every worker listing",
                "",
                mean(entries, listed)
            )?;
        }
        if !bucket.needs.is_empty() {
            let classes: Vec<String> = bucket
                .needs
                .iter()
                .map(|(code, n)| format!("{} {n}", NEED_CLASSES.get(need_class(*code, false)).copied().unwrap_or("?")))
                .collect();
            writeln!(out, "{from:>8}  needs: {}", classes.join("; "))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One raw record as `pg_span` writes it: the delta, the tag (name code, op, unit kind), the unit's ids, the value.
    fn raw(dt_us: u32, code: u32, op: TraceOp, unit: Option<Unit>, value: u64) -> Vec<u8> {
        let (kind, a, b) = unit.map_or((0, 0, 0), Unit::parts);
        let tag = (code & 0x00FF_FFFF) | (u32::from(op.code()) << 24) | (u32::from(kind) << 28);
        let mut out = Vec::new();
        out.extend_from_slice(&dt_us.to_le_bytes());
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&a.to_le_bytes());
        out.extend_from_slice(&b.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
        out
    }

    /// The names of the synthetic trace, by code.
    const SYNTHETIC_NAMES: [(u32, &str); 9] = [
        (1, "scan.file"),
        (2, "scan.hash"),
        (3, "import.sample"),
        (4, "scan.worker_folder"),
        (5, "scan.list"),
        (6, "scan.ahead_offer"),
        (7, "scan.ahead_drop"),
        (8, "scan.ahead_need"),
        (9, "scan.wait_listing"),
    ];

    /// A synthetic trace file: two threads, a unit that becomes another through a link; a scan worker's listing (a unit
    /// of its folder's listing id, with a step); the walk's look-ahead events for that folder (offered, its listing
    /// dropped, needed while it was being listed again), its wait and its link to the walk's folder unit; and the names
    /// after the records. 15 records on four threads, three of them with steps.
    fn synthetic() -> Vec<u8> {
        let identity = Unit::Identity { volume: 3, file_ref: 77 };
        let file = Unit::File(12);
        let listing = Unit::Listing(5);
        let folder = Unit::Folder(1);
        let mut writer = TraceWriter::new(Vec::new());
        writer.header().expect("a header");
        let mut first = Vec::new();
        first.extend(raw(0, 1, TraceOp::UnitBegin, Some(identity), 0));
        first.extend(raw(10, 2, TraceOp::Step, Some(identity), 1_500));
        first.extend(raw(5, 0, TraceOp::LinkFrom, Some(identity), 0));
        first.extend(raw(0, 0, TraceOp::LinkTo, Some(file), 0));
        first.extend(raw(7, 3, TraceOp::Event, Some(file), 42));
        writer.chunk(1, 101, 1_000_000, &first).expect("a chunk");
        let second = raw(3, 3, TraceOp::Event, Some(Unit::File(99)), 7);
        writer.chunk(2, 102, 2_000_000, &second).expect("a chunk");
        let mut worker = Vec::new();
        worker.extend(raw(0, 4, TraceOp::UnitBegin, Some(listing), 0));
        worker.extend(raw(2_000, 5, TraceOp::Step, Some(listing), 2_000));
        worker.extend(raw(500, 4, TraceOp::UnitEnd, Some(listing), 2_500));
        writer.chunk(3, 103, 3_000_000, &worker).expect("a chunk");
        let mut walk = Vec::new();
        walk.extend(raw(0, 6, TraceOp::Event, Some(listing), 0));
        walk.extend(raw(10, 7, TraceOp::Event, Some(listing), 11));
        walk.extend(raw(20, 8, TraceOp::Event, Some(listing), 2));
        walk.extend(raw(4_000, 9, TraceOp::Step, Some(folder), 4_000));
        walk.extend(raw(1, 0, TraceOp::LinkFrom, Some(listing), 0));
        walk.extend(raw(0, 0, TraceOp::LinkTo, Some(folder), 0));
        writer.chunk(4, 104, 4_000_000, &walk).expect("a chunk");
        writer.end_block().expect("a block");
        writer.names(&SYNTHETIC_NAMES).expect("the names");
        writer.names(&SYNTHETIC_NAMES).expect("no new names");
        writer.into_inner().expect("the bytes")
    }

    /// Writes the synthetic trace to a scratch file and returns its path.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = pg_platform::testing::run_folder("scratch_log", name).expect("a scratch folder");
        let path = dir.join("20200101-000000-000-1.trace");
        std::fs::write(&path, synthetic()).expect("the trace file");
        path
    }

    #[test]
    fn a_written_trace_reads_back_with_its_names_times_and_units() {
        let path = scratch("trace-read");
        let names = read_trace_names(&path).expect("the names");
        assert_eq!(names.get(&2).map(String::as_str), Some("scan.hash"));
        assert_eq!(names.len(), SYNTHETIC_NAMES.len(), "a name is written once");
        let mut lines = Vec::new();
        for_each_trace(&path, &mut |line| lines.push(line)).expect("the records");
        assert_eq!(lines.len(), 15);
        assert_eq!(lines[1].record.mono_us, 1_000_010, "the deltas add to the chunk's base");
        assert_eq!(lines[1].record.op, TraceOp::Step);
        assert_eq!(lines[5].tid, 102);
        let text = line_text(&lines[1], &names);
        assert!(text.contains("scan.hash") && text.contains("identity:3:77") && text.contains("1.500 ms"), "{text}");
        // A worker's listing is a unit of its own, whose step reads back under it.
        assert_eq!((lines[7].tid, lines[7].record.op), (103, TraceOp::Step));
        assert_eq!(lines[7].record.unit, Some(Unit::Listing(5)));
        let text = line_text(&lines[7], &names);
        assert!(text.contains("scan.list") && text.contains("listing:5") && text.contains("2.000 ms"), "{text}");
        assert_eq!(unit_of_text("listing:5"), Some(Unit::Listing(5)));
    }

    #[test]
    fn a_unit_filter_follows_its_links() {
        let path = scratch("trace-links");
        let mut out = Vec::new();
        let written = print_trace(&path, Some("identity:3:77"), &mut out).expect("the trace");
        let text = String::from_utf8_lossy(&out);
        assert_eq!(written, 5, "the identity's records and the file's it became: {text}");
        assert!(text.contains("file:12") && !text.contains("file:99"), "{text}");
        let mut out = Vec::new();
        assert_eq!(print_trace(&path, Some("file:12"), &mut out).expect("the trace"), 5, "the link goes both ways");
        assert!(print_trace(&path, Some("nonsense"), &mut Vec::new()).is_err(), "a unit that is not one is refused");
        // A folder's listing unit and the walk's unit of the folder, joined by the walk's link: the worker's listing and
        // the walk's events and wait.
        let mut out = Vec::new();
        assert_eq!(
            print_trace(&path, Some("folder:1"), &mut out).expect("the trace"),
            9,
            "{}",
            String::from_utf8_lossy(&out)
        );
    }

    /// The summary counts every record by op and name, times the steps, counts the threads with steps (a worker's
    /// listing's among them), reads the look-ahead (a folder needed while it was listed again after a drop, and the wait
    /// after it), lists the slowest units (the worker's listing among them), and with a unit counts only its linked
    /// records.
    #[test]
    fn a_summary_counts_and_times_the_records_by_op_and_name() {
        let path = scratch("trace-summary");
        let mut out = Vec::new();
        summarize_trace(&path, None, 5, &mut out).expect("the summary");
        let text = String::from_utf8_lossy(&out);
        assert!(text.starts_with("15 records"), "{text}");
        assert!(text.lines().next().is_some_and(|l| l.ends_with("4 threads, 3 with steps")), "{text}");
        let step = text.lines().find(|l| l.starts_with("step") && l.contains("scan.hash")).expect("the step's row");
        assert!(step.contains(" 1 ") && step.contains("1.5"), "one step of 1.5 ms: {step}");
        let event =
            text.lines().find(|l| l.starts_with("event") && l.contains("import.sample")).expect("the events' row");
        assert!(event.trim_end().ends_with('2'), "two events: {event}");
        assert!(text.contains("tid 101") && text.contains("scan.hash"), "the step under its thread: {text}");
        assert!(text.contains("tid 103") && text.contains("scan.list"), "the worker's step under its thread: {text}");
        assert!(text.contains("1 folders offered, 1 listings dropped, 1 folders needed"), "{text}");
        let again = text.lines().find(|l| l.contains("waited: listed again after a drop")).expect("the need's class");
        let figures: Vec<&str> = again.split_whitespace().rev().take(4).collect();
        assert_eq!(figures, ["0.0", "1", "0.0", "1"], "one folder, offered 0.03 ms before, one wait of 4 ms: {again}");
        assert!(!text.contains("waited: first listing"), "no class without a need: {text}");
        let slowest = text.split("slowest units:").nth(1).unwrap_or_default();
        assert!(slowest.contains("scan.worker_folder") && slowest.contains("listing:5"), "{text}");
        let mut out = Vec::new();
        summarize_trace(&path, Some("file:99"), 5, &mut out).expect("the unit's summary");
        assert!(String::from_utf8_lossy(&out).starts_with("1 records"), "the unit's one record");
    }

    /// The course puts each record in its bucket of the app's clock: the steps and units timed there, the events counted
    /// with their mean value, the walk's needs by how it found the folder.
    #[test]
    fn the_course_buckets_the_records_by_time() {
        let path = scratch("trace-course");
        let mut out = Vec::new();
        course_of_trace(&path, 1, &mut out).expect("the course");
        let text = String::from_utf8_lossy(&out);
        let rows = |from: &str| -> Vec<String> {
            text.lines().filter(|l| l.split_whitespace().next() == Some(from)).map(str::to_owned).collect()
        };
        let first = rows("1");
        assert!(first.iter().any(|l| l.contains("scan.hash") && l.contains("1.50")), "a 1.5 ms step at 1 s: {text}");
        assert!(first.iter().any(|l| l.contains("import.sample") && l.contains("42.0")), "the event's value: {text}");
        let third = rows("3");
        assert!(third.iter().any(|l| l.contains("scan.list") && l.contains("2.00")), "the worker's listing: {text}");
        assert!(third.iter().any(|l| l.contains("scan.worker_folder") && l.contains("2.50")), "its unit: {text}");
        let fourth = rows("4");
        assert!(
            fourth.iter().any(|l| l.contains("scan.wait_listing") && l.contains("4.00")),
            "the walk's wait: {text}"
        );
        assert!(fourth.iter().any(|l| l.contains("needs: waited: first listing 1")), "the need's class: {text}");
        assert!(!fourth.iter().any(|l| l.contains("scan.ahead_need")), "a need is a class, not an event row: {text}");
        let mut out = Vec::new();
        course_of_trace(&path, 10, &mut out).expect("the course");
        let text = String::from_utf8_lossy(&out);
        assert!(text.lines().skip(1).all(|l| l.starts_with("       0")), "one bucket of 10 s: {text}");
    }

    /// The course gives one mean over every worker listing however it ended, names a streamed listing's value its first
    /// piece, and prints no mean for an event whose value is not a count (a file reference, an offer's 0).
    #[test]
    fn the_course_means_every_worker_listing_and_only_counts() {
        const NAMES: [(u32, &str); 3] = [(1, "scan.worker_inline"), (2, "scan.worker_streamed"), (3, "scan.file")];
        let listing = Unit::Listing(5);
        let mut writer = TraceWriter::new(Vec::new());
        writer.header().expect("a header");
        let mut records = Vec::new();
        records.extend(raw(0, 1, TraceOp::Event, Some(listing), 100));
        records.extend(raw(10, 1, TraceOp::Event, Some(listing), 300));
        records.extend(raw(10, 2, TraceOp::Event, Some(listing), 16_387));
        records.extend(raw(10, 3, TraceOp::Event, Some(Unit::Folder(1)), 562_950_033_132_351));
        writer.chunk(1, 101, 0, &records).expect("a chunk");
        writer.end_block().expect("a block");
        writer.names(&NAMES).expect("the names");
        let dir = pg_platform::testing::run_folder("scratch_log", "trace-course-listings").expect("a scratch folder");
        let path = dir.join("20200101-000000-000-1.trace");
        std::fs::write(&path, writer.into_inner().expect("the bytes")).expect("the trace file");

        let mut out = Vec::new();
        course_of_trace(&path, 60, &mut out).expect("the course");
        let text = String::from_utf8_lossy(&out);
        let row = |name: &str| text.lines().find(|l| l.contains(name)).unwrap_or_default().to_owned();
        assert!(row("scan.worker_inline").contains("200.0  (mean entries)"), "{text}");
        assert!(row("scan.worker_streamed").contains("16387.0  (mean entries of the first piece)"), "{text}");
        let every = row("every worker listing");
        assert!(every.contains(" 3 ") && every.contains("5595.7"), "three listings, one mean: {text}");
        let file = row("scan.file");
        assert!(file.trim_end().ends_with(" 1") && !file.contains("mean"), "a file reference has no mean: {text}");
    }

    /// A timed tally's quantiles are the bounds of the buckets that reach them.
    #[test]
    fn a_tallys_quantiles_are_bucket_bounds() {
        let mut t = Tally::new();
        for us in [1_000, 1_000, 1_000, 100_000] {
            t.add(true, us);
        }
        assert!((t.quantile_ms(0.5) - 1.024).abs() < 1e-9, "1 ms falls under 2^10 µs");
        assert!((t.quantile_ms(0.99) - 131.072).abs() < 1e-9, "100 ms falls under 2^17 µs");
        assert_eq!((t.count, t.total_us, t.max_us), (4, 103_000, 100_000));
    }

    #[test]
    fn a_file_cut_short_reads_up_to_its_last_whole_block_and_another_version_is_refused() {
        let mut bytes = synthetic();
        bytes.truncate(bytes.len() - 3);
        let dir = pg_platform::testing::run_folder("scratch_log", "trace-torn").expect("a scratch folder");
        let path = dir.join("torn.trace");
        std::fs::write(&path, &bytes).expect("the torn file");
        let mut count = 0;
        for_each_trace(&path, &mut |_| count += 1).expect("a torn file reads");
        assert_eq!(count, 15, "the records block is whole; only the names block is cut");
        let mut other = synthetic();
        other[8] = 9;
        std::fs::write(&path, &other).expect("another version");
        assert!(for_each_trace(&path, &mut |_| {}).is_err(), "another version is refused, not misread");
    }

    #[test]
    fn a_run_file_path_reads_its_trace_beside_it() {
        assert_eq!(trace_path(Path::new("logs/a.log")), Path::new("logs/a.trace"));
        assert_eq!(trace_path(Path::new("logs/a.trace")), Path::new("logs/a.trace"));
    }
}
