//! Reading a run file: its lines as records, the tail of a file, the newest snapshot, and the verdict `log open` prints.
//!
//! It reads bytes and paths and nothing else: the only file access is in [`tail_records`], [`last_snapshot`], the windows
//! ([`window_from`], [`window_before`]) and the head and listing readers, which read through `std::fs`. The liveness of a run (its sidecar lock) is the caller's to ask, and comes in as `live`, so
//! [`open_report`] stays pure. It does not decide what a record means to the watchdog (that is `watch`) and does not
//! build the summary table (that is `summary`). A line that is not a JSON object is kept as `{"text": ...}`, so a torn or
//! foreign line still shows.

use std::collections::{BTreeSet, VecDeque};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use pg_model::bytes::ByteUnits;
use serde_json::{Value, json};

use super::watch::Config;

/// How much a backward scan reads at a time.
const CHUNK: u64 = 64 * u64::KIB;

/// The records of a file's bytes, one per line. Only lines a newline ends are read: a last piece with no newline is a
/// line still being written, and is dropped. Blank lines and NUL runs are skipped; a line that is not a JSON object is
/// returned as `{"text": ...}` (with its NULs removed), so a torn or foreign line still shows.
pub fn parse_lines(bytes: &[u8]) -> Vec<Value> {
    let complete: &[u8] = match bytes.iter().rposition(|&b| b == b'\n') {
        Some(end) => bytes.get(..=end).unwrap_or_default(),
        None => <&[u8]>::default(),
    };
    complete.split(|&b| b == b'\n').filter_map(line_record).collect()
}

/// One line as a record, or `None` for a blank line or a line of NULs alone (the NULs are removed first, as a torn write
/// leaves them).
fn line_record(line: &[u8]) -> Option<Value> {
    let clean: Vec<u8> = line.iter().copied().filter(|&b| b != 0).collect();
    let text = clean.trim_ascii();
    if text.is_empty() { None } else { Some(record_of(text)) }
}

/// One line as a record: its JSON object, or the line's text.
fn record_of(line: &[u8]) -> Value {
    match serde_json::from_slice::<Value>(line) {
        Ok(object @ Value::Object(_)) => object,
        _ => json!({ "text": String::from_utf8_lossy(line).into_owned() }),
    }
}

/// The newest `max_records` records of a file, reading only its last `max_bytes` bytes. A read that starts inside a
/// line drops that line's head, so every record returned is whole.
pub fn tail_records(path: &Path, max_records: usize, max_bytes: u64) -> io::Result<Vec<Value>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(max_bytes);
    seek_to(&mut file, start)?;
    let mut bytes = Vec::new();
    read_measured(&mut file, len - start, &mut bytes)?;
    let from = if start > 0 { bytes.iter().position(|&b| b == b'\n').map_or(bytes.len(), |i| i + 1) } else { 0 };
    let body = bytes.get(from..).unwrap_or_default();
    let mut records = parse_lines(body);
    let excess = records.len().saturating_sub(max_records);
    Ok(records.split_off(excess))
}

/// How far a window looks back, and then forward, for the line a byte offset falls in.
const RESYNC: u64 = 64 * u64::KIB;

/// How far into a file the session record is looked for.
const HEAD: u64 = 64 * u64::KIB;

/// One record of a window: where its line starts in the file, and the record.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The byte offset of the record's line: the record starts there in the file.
    pub offset: u64,
    /// The record, as [`parse_lines`] reads it.
    pub value: Value,
}

/// A window of a run file: the records it holds, oldest first, and the bytes they cover.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    /// The records, oldest first.
    pub records: Vec<Entry>,
    /// The byte offset the window starts at: the start of a line, which is its first record's line.
    pub start: u64,
    /// The byte offset just past the window's last whole line: the window covers `start..end`.
    pub end: u64,
    /// The file's length when it was read.
    pub len: u64,
}

/// The window that starts at the line holding byte `anchor` (the line's start, see `line_start`): up to `max_records`
/// records within `max_bytes` bytes, oldest first. Its `end` is past its last whole line, where the next window forward
/// starts.
pub fn window_from(path: &Path, anchor: u64, max_records: usize, max_bytes: u64) -> io::Result<Window> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let start = line_start(&mut file, len, anchor)?;
    let bytes = bytes_from(&mut file, start, max_bytes)?;
    let (records, end) = entries_of(&bytes, start, max_records);
    Ok(Window { records, start, end, len })
}

/// The window that ends at byte `end` (clamped to the file, and resynced to a line's start): up to `max_records` of its
/// newest records, read from at most `max_bytes` bytes before `end`, oldest first. Its `start` is the first record it keeps,
/// and its `end` is past its last whole line, which is where the next window back ends.
pub fn window_before(path: &Path, end: u64, max_records: usize, max_bytes: u64) -> io::Result<Window> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let end = end.min(len);
    let from = line_start(&mut file, len, end.saturating_sub(max_bytes))?.min(end);
    let bytes = bytes_from(&mut file, from, end - from)?;
    let mut records: VecDeque<Entry> = VecDeque::new();
    let mut at = from;
    for piece in bytes.split_inclusive(|&b| b == b'\n') {
        if piece.last() != Some(&b'\n') {
            break;
        }
        if let Some(value) = line_record(piece) {
            records.push_back(Entry { offset: at, value });
            if records.len() > max_records {
                // The oldest record is dropped to keep the newest `max_records`: dropping it is the point.
                drop(records.pop_front());
            }
        }
        at = at.saturating_add(u64::try_from(piece.len()).unwrap_or(0));
    }
    let start = records.front().map_or(at, |first| first.offset);
    Ok(Window { records: Vec::from(records), start, end: at, len })
}

/// The records of `bytes`, which start at byte `base` of their file: the whole lines that are records, up to `max_records`
/// of them, each with its line's offset. Also returns the byte offset just past the last whole line taken: a line no newline
/// ends is left for later, and so is a record past `max_records`. Blank and NUL-only lines are skipped.
pub fn entries_of(bytes: &[u8], base: u64, max_records: usize) -> (Vec<Entry>, u64) {
    let mut entries = Vec::new();
    let mut at = base;
    for piece in bytes.split_inclusive(|&b| b == b'\n') {
        if piece.last() != Some(&b'\n') {
            break;
        }
        if let Some(value) = line_record(piece) {
            if entries.len() >= max_records {
                break;
            }
            entries.push(Entry { offset: at, value });
        }
        at = at.saturating_add(u64::try_from(piece.len()).unwrap_or(0));
    }
    (entries, at)
}

/// The start of the line that holds byte `at` of a file `len` bytes long: the byte past the last newline before `at`, found
/// within [`RESYNC`] bytes back. With no newline in that reach, the first line that starts after `at`, or the file's end.
fn line_start(file: &mut File, len: u64, at: u64) -> io::Result<u64> {
    let at = at.min(len);
    if at == 0 {
        return Ok(0);
    }
    if at == len {
        return Ok(len);
    }
    let from = at.saturating_sub(RESYNC);
    let behind = bytes_from(file, from, at - from)?;
    if let Some(i) = behind.iter().rposition(|&b| b == b'\n') {
        return Ok(from + u64::try_from(i + 1).unwrap_or(0));
    }
    if from == 0 {
        return Ok(0);
    }
    let ahead = bytes_from(file, at, RESYNC.min(len - at))?;
    Ok(match ahead.iter().position(|&b| b == b'\n') {
        Some(i) => at + u64::try_from(i + 1).unwrap_or(0),
        None => len,
    })
}

/// Seeks `file` to byte `at`. A seek lands where it was asked, so any other position is an error.
fn seek_to(file: &mut File, at: u64) -> io::Result<()> {
    let landed = file.seek(SeekFrom::Start(at))?;
    if landed == at { Ok(()) } else { Err(io::Error::other(format!("seek to byte {at} landed at byte {landed}"))) }
}

/// The bytes of `file` from byte `from`: at most `max_bytes` of them, fewer at the file's end.
fn bytes_from(file: &mut File, from: u64, max_bytes: u64) -> io::Result<Vec<u8>> {
    seek_to(file, from)?;
    let len = file.metadata()?.len();
    let mut bytes = Vec::new();
    read_measured(file, max_bytes.min(len.saturating_sub(from)), &mut bytes)?;
    Ok(bytes)
}

/// Reads `want` bytes from `file`'s position into `bytes`, where `want` is what the file's length said is there. A read
/// that gets fewer means the file shrank while it was read: that is an error, not a shorter record set. (A file that grows
/// is no error: the read stops at `want`.)
fn read_measured(file: &mut File, want: u64, bytes: &mut Vec<u8>) -> io::Result<()> {
    let read = file.by_ref().take(want).read_to_end(bytes)?;
    let read = u64::try_from(read).unwrap_or(u64::MAX);
    if read == want {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "read {read} of the {want} bytes the file's length gave: the file shrank while it was read"
        )))
    }
}

/// The local UTC offset, in minutes, that a run's session record carries (`fields.utc_offset_min`), read from the first
/// session record in the file's first 64 KiB. `None` when there is none there (a file with no session record).
pub fn session_offset_minutes(path: &Path) -> io::Result<Option<i64>> {
    let mut file = File::open(path)?;
    let head = bytes_from(&mut file, 0, HEAD)?;
    let (entries, _) = entries_of(&head, 0, usize::MAX);
    Ok(entries
        .iter()
        .find(|entry| kind(&entry.value) == Some("session"))
        .and_then(|entry| entry.value.get("fields")?.get("utc_offset_min")?.as_i64()))
}

/// The run files in `logs` (each `<start>-<pid>.log`), newest first. A folder that can't be read is an error.
pub fn run_files(logs: &Path) -> io::Result<Vec<String>> {
    super::file::run_files_newest_first(logs)
}

/// The newest `snapshot` record of a file, found by a chunked scan backward from the end, reading at most `budget`
/// bytes. A snapshot older than the budget is not found; the file is never read whole.
pub fn last_snapshot(path: &Path, budget: u64) -> io::Result<Option<Value>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let floor = len.saturating_sub(budget);
    let mut pos = len;
    // The bytes after the region read so far that belong to a line not yet seen whole: they end just before a newline
    // (or at the end of the file, while `at_eof`).
    let mut carry: Vec<u8> = Vec::new();
    let mut at_eof = true;
    while pos > floor {
        let n = (pos - floor).min(CHUNK);
        let start = pos - n;
        let mut buf: Vec<u8> = vec![0; usize::try_from(n).unwrap_or(0)];
        seek_to(&mut file, start)?;
        file.read_exact(&mut buf)?;
        pos = start;
        buf.extend_from_slice(&carry);
        let pieces: Vec<&[u8]> = buf.split(|&b| b == b'\n').collect();
        let Some((head, rest)) = pieces.split_first() else { continue };
        let mut lines: Vec<&[u8]> = Vec::new();
        if let Some((trailing, middle)) = rest.split_last() {
            // Every piece between two newlines is whole; the last one is whole unless it ends the file.
            lines.extend_from_slice(middle);
            if !at_eof {
                lines.push(*trailing);
            }
            at_eof = false;
        }
        if let Some(found) = lines.iter().rev().copied().find_map(snapshot_in) {
            return Ok(Some(found));
        }
        carry = head.to_vec();
    }
    // The carry is whole when the scan reached the start of the file and a newline ends it.
    if floor == 0 && !at_eof && !carry.is_empty() {
        return Ok(snapshot_in(&carry));
    }
    Ok(None)
}

/// The record of a line, if it is a snapshot. The text is checked first, so most lines are never parsed.
fn snapshot_in(line: &[u8]) -> Option<Value> {
    if !line.windows(8).any(|w| w == b"snapshot") {
        return None;
    }
    match serde_json::from_slice::<Value>(line) {
        Ok(value) if kind(&value) == Some("snapshot") => Some(value),
        _ => None,
    }
}

/// The verdict `log open` gives a run file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenVerdict {
    /// The run is live and writing; the fields say what its last snapshot said about it.
    Running {
        /// Work is moving: the spans progress, or the process is blocked in I/O but moving.
        progressing: bool,
        /// A span or thread is stalled: nothing moves and the process is not working.
        stalled: bool,
        /// The process is busy, but the loop has not moved for a while.
        busy_quiet: bool,
        /// Nothing is entered and the process is idle.
        idle: bool,
    },
    /// The run's sidecar lock is held (live), but no record came for twice the snapshot interval.
    LiveButSilent,
    /// The run ended with a `session_end` and no death mark.
    EndedCleanly,
    /// The run is not live and never wrote a clean end, or its `session_end` says it died.
    Died,
}

/// What `log open` reports about one run file.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenReport {
    /// The verdict.
    pub verdict: OpenVerdict,
    /// Milliseconds from the last record's write time (`t`) to now, if any record has one.
    pub last_record_age_ms: Option<u64>,
    /// The newest snapshot record, if the file has one.
    pub last_snapshot: Option<Value>,
    /// Spans begun and not yet ended.
    pub open_spans: usize,
    /// Whether a `session_end` record is present.
    pub session_end_present: bool,
    /// `end` records for a span that was not open (no `begin` came before them): the file is torn or foreign there.
    pub unmatched_ends: usize,
    /// `begin` records for a span that was already open: the file is torn or foreign there.
    pub repeated_begins: usize,
}

/// The verdict of a run file's records. `live` is the caller's sidecar oracle: `Some(true)` the lock is held,
/// `Some(false)` it is free (the run is dead), `None` unknown (treated as live: a file is never called dead on no
/// evidence). `now_wall_ms` is the wall clock, against which the last record's write time is aged.
pub fn open_report(records: &[Value], live: Option<bool>, now_wall_ms: u64) -> OpenReport {
    let mut scan = OpenScan::default();
    for record in records {
        scan.add(record);
    }
    scan.report(live, now_wall_ms)
}

/// [`open_report`] of the run file at `path`, read as a stream: one line in memory at a time, plus the newest snapshot,
/// the last session end and the numbers of the spans open at the point read (bounded by the spans open at once, not by
/// the file).
pub fn open_report_path(path: &Path, live: Option<bool>, now_wall_ms: u64) -> io::Result<OpenReport> {
    let mut scan = OpenScan::default();
    for_each_record(path, &mut |record| scan.add(&record))?;
    Ok(scan.report(live, now_wall_ms))
}

/// What [`open_report`] keeps of the records it has read.
#[derive(Debug, Default)]
struct OpenScan {
    /// The last `session_end`'s death mark, if a session end was read.
    session_end: Option<bool>,
    /// The newest snapshot.
    last_snapshot: Option<Value>,
    /// The newest write time (`t`).
    last_t: Option<u64>,
    /// The spans begun and not yet ended.
    open: BTreeSet<u64>,
    /// `end` records whose span was not open: an anomaly (a torn or foreign file), counted and reported.
    unmatched_ends: usize,
    /// `begin` records for a span already open: an anomaly, counted and reported.
    repeated_begins: usize,
}

impl OpenScan {
    /// Reads one record.
    fn add(&mut self, record: &Value) {
        if let Some(t) = record.get("t").and_then(Value::as_u64) {
            self.last_t = Some(t);
        }
        match kind(record) {
            Some("session_end") => {
                let died = record
                    .get("fields")
                    .and_then(|f| f.get("died"))
                    .is_some_and(|d| !matches!(d, Value::Null | Value::Bool(false)));
                self.session_end = Some(died);
            }
            Some("snapshot") => self.last_snapshot = Some(record.clone()),
            Some("begin") => {
                if let Some(sid) = record.get("sid").and_then(Value::as_u64)
                    && !self.open.insert(sid)
                {
                    self.repeated_begins = self.repeated_begins.saturating_add(1);
                }
            }
            Some("end") => {
                if let Some(sid) = record.get("sid").and_then(Value::as_u64)
                    && !self.open.remove(&sid)
                {
                    self.unmatched_ends = self.unmatched_ends.saturating_add(1);
                }
            }
            _ => {}
        }
    }

    /// The report of what was read.
    fn report(self, live: Option<bool>, now_wall_ms: u64) -> OpenReport {
        let last_record_age_ms = self.last_t.map(|t| now_wall_ms.saturating_sub(t));
        // The silence allowed is twice the interval the last snapshot declared (the alive interval before any snapshot).
        let interval = self
            .last_snapshot
            .as_ref()
            .and_then(|s| s.get("fields")?.get("interval_ms")?.as_u64())
            .unwrap_or_else(|| Config::default().snapshot_alive_ms);
        let silent = last_record_age_ms.is_none_or(|age| age >= interval.saturating_mul(2));
        let verdict = match self.session_end {
            Some(true) => OpenVerdict::Died,
            Some(false) => OpenVerdict::EndedCleanly,
            None if live == Some(false) => OpenVerdict::Died,
            None if silent => OpenVerdict::LiveButSilent,
            None => running(self.last_snapshot.as_ref()),
        };
        OpenReport {
            verdict,
            last_record_age_ms,
            open_spans: self.open.len(),
            session_end_present: self.session_end.is_some(),
            unmatched_ends: self.unmatched_ends,
            repeated_begins: self.repeated_begins,
            last_snapshot: self.last_snapshot,
        }
    }
}

/// Calls `each` with every record of the run file at `path`, in order, reading it as a stream (one line in memory at a
/// time). As [`parse_lines`]: blank and NUL-only lines are skipped, a line that is not a JSON object is given as
/// `{"text": ...}`, and a last line with no newline (still being written) is left out.
pub fn for_each_record(path: &Path, each: &mut dyn FnMut(Value)) -> io::Result<()> {
    use std::io::BufRead;
    let mut input = io::BufReader::with_capacity(usize::MIB, File::open(path)?);
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = input.read_until(b'\n', &mut line)?;
        if n == 0 || line.last() != Some(&b'\n') {
            return Ok(());
        }
        if let Some(record) = line_record(&line) {
            each(record);
        }
    }
}

/// The running verdict, from the verdict the last snapshot carried. A run with no snapshot yet is progressing: its
/// records are arriving.
fn running(snapshot: Option<&Value>) -> OpenVerdict {
    let verdict = snapshot.and_then(|s| s.get("fields")?.get("verdict")?.as_str());
    let (progressing, stalled, busy_quiet, idle) = match verdict {
        Some("stalled") => (false, true, false, false),
        Some("busy-quiet" | "busy-in-sql") => (false, false, true, false),
        Some("idle") => (false, false, false, true),
        _ => (true, false, false, false),
    };
    OpenVerdict::Running { progressing, stalled, busy_quiet, idle }
}

/// A record's `kind`, if it has one.
fn kind(record: &Value) -> Option<&str> {
    record.get("kind").and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch file with `text` written to it, in a folder of its own.
    fn file_with(name: &str, text: &[u8]) -> std::path::PathBuf {
        let dir = pg_platform::testing::run_folder("pipeline_read", name).unwrap();
        let path = dir.join("run.log");
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn the_streaming_open_report_matches_the_one_of_the_records() {
        let mut text = String::new();
        text.push_str(&line("session", 1));
        text.push_str("{\"kind\":\"begin\",\"sid\":1,\"t\":2}\n{\"kind\":\"begin\",\"sid\":2,\"t\":3}\n");
        text.push_str("{\"kind\":\"end\",\"sid\":2,\"t\":4}\n");
        text.push_str("{\"kind\":\"snapshot\",\"t\":5,\"fields\":{\"verdict\":\"stalled\",\"interval_ms\":30000}}\n");
        text.push_str("{\"kind\":\"event\",\"t\":6,\"msg\":\"torn");
        let path = file_with("open-stream", text.as_bytes());
        let streamed = open_report_path(&path, Some(true), 10).unwrap();
        let whole = open_report(&parse_lines(text.as_bytes()), Some(true), 10);
        assert_eq!(streamed, whole);
        assert_eq!(streamed.open_spans, 1);
        assert_eq!(streamed.last_record_age_ms, Some(5), "the torn last line is not read");
        assert!(matches!(streamed.verdict, OpenVerdict::Running { stalled: true, .. }));
        let mut count = 0;
        for_each_record(&path, &mut |_| count += 1).unwrap();
        assert_eq!(count, 5);
    }

    /// A record line of `kind` at write time `t`.
    fn line(kind: &str, t: u64) -> String {
        format!("{{\"kind\":\"{kind}\",\"t\":{t},\"msg\":\"m\",\"fields\":{{}}}}\n")
    }

    #[test]
    fn a_torn_last_line_and_a_blank_line_are_dropped() {
        let bytes = b"{\"kind\":\"event\",\"msg\":\"a\"}\n\n   \n{\"kind\":\"end\"}\n{\"partial\":";
        let records = parse_lines(bytes);
        assert_eq!(records.len(), 2, "{records:?}");
        assert_eq!(records[0]["msg"], json!("a"));
        assert_eq!(records[1]["kind"], json!("end"));
    }

    #[test]
    fn a_nul_run_is_skipped_or_removed_and_a_foreign_line_shows_as_text() {
        let mut bytes = b"\0\0\0\0\n".to_vec();
        bytes.extend_from_slice(b"\0\0{\"kind\":\"event\"}\n");
        bytes.extend_from_slice(b"2026-10-30 plain text\n");
        let records = parse_lines(&bytes);
        assert_eq!(records.len(), 2, "{records:?}");
        assert_eq!(records[0]["kind"], json!("event"));
        assert_eq!(records[1]["text"], json!("2026-10-30 plain text"));
    }

    #[test]
    fn the_tail_is_bounded_by_bytes_and_records_and_starts_on_a_whole_line() {
        let mut text = String::new();
        for i in 0..2_000 {
            text.push_str(&format!("{{\"kind\":\"event\",\"msg\":\"n{i}\"}}\n"));
        }
        let path = file_with("tail", text.as_bytes());
        let records = tail_records(&path, 5, 4_096).unwrap();
        assert_eq!(records.len(), 5, "at most the newest five");
        assert_eq!(records[4]["msg"], json!("n1999"), "the newest is last");
        assert!(records.iter().all(|r| r.get("kind").is_some()), "no partial line: {records:?}");
        let all = tail_records(&path, usize::MAX, u64::MAX).unwrap();
        assert_eq!(all.len(), 2_000, "a budget past the file reads the whole file");
    }

    #[test]
    fn the_snapshot_is_found_from_the_end_within_the_budget_only() {
        let mut text = line("snapshot", 1);
        for i in 0..3_000 {
            text.push_str(&line("event", 10 + i));
        }
        text.push_str(&line("snapshot", 5_000));
        for i in 0..50 {
            text.push_str(&line("event", 6_000 + i));
        }
        let path = file_with("snapshot", text.as_bytes());
        let found = last_snapshot(&path, 4 * u64::KIB).unwrap().expect("the newest snapshot is in the tail");
        assert_eq!(found["t"], json!(5_000), "the newer of the two");
        let old_only = file_with("snapshot_old", line("snapshot", 1).as_bytes());
        assert!(last_snapshot(&old_only, u64::MIB).unwrap().is_some(), "a snapshot within the budget is found");
        let mut far = line("snapshot", 1);
        for i in 0..20_000 {
            far.push_str(&line("event", i));
        }
        let beyond = file_with("snapshot_beyond", far.as_bytes());
        assert!(last_snapshot(&beyond, 64 * u64::KIB).unwrap().is_none(), "a snapshot before the budget is not read");
        assert!(last_snapshot(&beyond, u64::GIB).unwrap().is_some(), "and is with a larger budget");
    }

    #[test]
    fn a_snapshot_with_no_newline_after_it_is_still_being_written_and_is_not_returned() {
        let mut text = line("event", 1);
        text.push_str(line("snapshot", 2).trim_end());
        let path = file_with("torn_snapshot", text.as_bytes());
        assert!(last_snapshot(&path, u64::MIB).unwrap().is_none());
    }

    fn snapshot_with(verdict: &str, interval_ms: u64, t: u64) -> Value {
        json!({ "kind": "snapshot", "t": t, "fields": { "verdict": verdict, "interval_ms": interval_ms } })
    }

    #[test]
    fn a_live_run_with_recent_records_is_running_by_its_snapshot() {
        let records = [
            json!({ "kind": "session", "t": 1_000, "fields": {} }),
            json!({ "kind": "begin", "sid": 1, "t": 1_100 }),
            snapshot_with("stalled", 30_000, 2_000),
            json!({ "kind": "event", "t": 60_000 }),
        ];
        let report = open_report(&records, Some(true), 61_000);
        assert_eq!(report.last_record_age_ms, Some(1_000));
        assert_eq!(report.open_spans, 1);
        assert!(!report.session_end_present);
        assert_eq!(
            report.verdict,
            OpenVerdict::Running { progressing: false, stalled: true, busy_quiet: false, idle: false }
        );
    }

    #[test]
    fn a_live_run_whose_process_is_busy_with_a_flat_loop_says_busy_quiet() {
        let records = [snapshot_with("busy-quiet", 30_000, 1_000), json!({ "kind": "event", "t": 1_000 })];
        let report = open_report(&records, Some(true), 2_000);
        assert_eq!(
            report.verdict,
            OpenVerdict::Running { progressing: false, stalled: false, busy_quiet: true, idle: false }
        );
    }

    #[test]
    fn an_idle_run_says_idle() {
        let records = [snapshot_with("idle", 600_000, 1_000), json!({ "kind": "event", "t": 1_000 })];
        let report = open_report(&records, Some(true), 2_000);
        assert_eq!(
            report.verdict,
            OpenVerdict::Running { progressing: false, stalled: false, busy_quiet: false, idle: true }
        );
    }

    #[test]
    fn a_live_run_silent_for_twice_its_interval_is_live_but_silent() {
        let records = [snapshot_with("progressing", 30_000, 1_000)];
        assert_eq!(
            open_report(&records, Some(true), 60_000).verdict,
            OpenVerdict::Running { progressing: true, stalled: false, busy_quiet: false, idle: false }
        );
        assert_eq!(open_report(&records, Some(true), 61_000).verdict, OpenVerdict::LiveButSilent);
    }

    #[test]
    fn a_run_that_ended_cleanly_and_one_that_died_are_told_apart() {
        let ended = [json!({ "kind": "session_end", "t": 5_000, "fields": {} })];
        assert_eq!(open_report(&ended, Some(false), 9_000).verdict, OpenVerdict::EndedCleanly);
        let marked = [json!({ "kind": "session_end", "t": 5_000, "fields": { "died": true } })];
        assert_eq!(open_report(&marked, Some(false), 9_000).verdict, OpenVerdict::Died);
        let silent_dead = [json!({ "kind": "event", "t": 5_000 })];
        let report = open_report(&silent_dead, Some(false), 9_000);
        assert_eq!(report.verdict, OpenVerdict::Died);
        assert!(!report.session_end_present);
    }

    #[test]
    fn an_unknown_oracle_is_never_called_dead() {
        let records = [json!({ "kind": "event", "t": 5_000 })];
        assert_ne!(open_report(&records, None, 6_000).verdict, OpenVerdict::Died);
    }

    /// `count` event records, `msg` "n<i>" each, and the byte offset each line starts at.
    fn numbered(count: usize) -> (String, Vec<u64>) {
        let mut text = String::new();
        let mut offsets = Vec::new();
        for i in 0..count {
            offsets.push(u64::try_from(text.len()).unwrap_or(0));
            text.push_str(&format!("{{\"kind\":\"event\",\"msg\":\"n{i}\"}}\n"));
        }
        (text, offsets)
    }

    /// The `msg` of each record, in order.
    fn msgs(records: &[Entry]) -> Vec<String> {
        records.iter().map(|entry| entry.value["msg"].as_str().unwrap_or_default().to_string()).collect()
    }

    #[test]
    fn a_window_starts_on_the_line_its_anchor_is_in() {
        let (text, offsets) = numbered(10);
        let path = file_with("window_anchor", text.as_bytes());
        let inside = offsets[3] + 5;
        let window = window_from(&path, inside, 100, u64::MIB).unwrap();
        assert_eq!(window.start, offsets[3], "the line the anchor is in starts the window");
        assert_eq!(msgs(&window.records)[0], "n3");
        let at_a_start = window_from(&path, offsets[7], 100, u64::MIB).unwrap();
        assert_eq!(at_a_start.start, offsets[7], "an anchor at a line's start is that line");
    }

    #[test]
    fn a_window_is_bounded_by_its_records_and_by_its_bytes() {
        let (text, offsets) = numbered(10);
        let path = file_with("window_bounds", text.as_bytes());
        let by_records = window_from(&path, 0, 4, u64::MIB).unwrap();
        assert_eq!(msgs(&by_records.records), ["n0", "n1", "n2", "n3"]);
        assert_eq!(by_records.end, offsets[4], "the window ends where the next record begins");
        let by_bytes = window_from(&path, 0, 100, offsets[3]).unwrap();
        assert_eq!(by_bytes.records.len(), 3, "three whole lines fit in the bytes of the first three");
        assert_eq!(by_bytes.end, offsets[3]);
    }

    #[test]
    fn paging_forward_and_back_meets_without_a_gap_or_an_overlap() {
        let (text, _) = numbered(10);
        let path = file_with("window_paging", text.as_bytes());
        let first = window_from(&path, 0, 4, u64::MIB).unwrap();
        let second = window_from(&path, first.end, 4, u64::MIB).unwrap();
        assert_eq!(second.start, first.end, "the next window starts where the last one ended");
        assert_eq!(msgs(&second.records), ["n4", "n5", "n6", "n7"]);
        let before = window_before(&path, second.start, 4, u64::MIB).unwrap();
        assert_eq!(before.end, second.start, "the window before ends where the next one starts");
        assert_eq!(msgs(&before.records), ["n0", "n1", "n2", "n3"]);
        assert_eq!(before.start, first.start);
    }

    #[test]
    fn the_tail_is_the_newest_records_and_a_torn_last_line_is_left_out() {
        let (complete, _) = numbered(10);
        let path = file_with("window_tail", format!("{complete}{{\"kind\":\"event\",\"msg\":\"torn").as_bytes());
        let tail = window_before(&path, u64::MAX, 2, u64::MIB).unwrap();
        assert_eq!(msgs(&tail.records), ["n8", "n9"], "the newest two");
        assert_eq!(tail.end, u64::try_from(complete.len()).unwrap_or(0), "the torn line is not in the window");
        let all = window_from(&path, 0, usize::MAX, u64::MIB).unwrap();
        assert_eq!(all.records.len(), 10);
    }

    #[test]
    fn the_session_offset_is_the_one_the_session_record_carries() {
        let with = file_with(
            "session_offset",
            b"{\"kind\":\"session\",\"t\":1,\"fields\":{\"utc_offset_min\":-480}}\n{\"kind\":\"event\"}\n",
        );
        assert_eq!(session_offset_minutes(&with).unwrap(), Some(-480));
        let without = file_with("session_none", b"{\"kind\":\"event\"}\n");
        assert_eq!(session_offset_minutes(&without).unwrap(), None);
    }

    #[test]
    fn the_run_files_are_listed_newest_first_and_only_run_names() {
        let dir = pg_platform::testing::run_folder("pipeline_read", "run_files").unwrap();
        let logs = dir.join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        for name in
            ["20260101-000000-000-1.log", "20260102-000000-000-2.log", "20260102-000000-000-2.live", "notes.txt"]
        {
            std::fs::write(logs.join(name), "").unwrap();
        }
        assert_eq!(run_files(&logs).unwrap(), ["20260102-000000-000-2.log", "20260101-000000-000-1.log"]);
    }
}
