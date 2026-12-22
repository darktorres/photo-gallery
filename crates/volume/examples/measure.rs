//! Step 10's measurements (`docs/plans/NTFS_MFT_SCAN_PLAN.md`): each part of the MFT read on its own, on a real volume.
//! Run elevated (the raw reads need it), Windows only. Each subcommand is short enough to run alone; the record sweep
//! takes a range of the MFT, so a large volume can be measured in pieces.
//!
//! - `probe <X:> <random reads>`: the drive's positioning time, from random 4 KiB unbuffered reads across the volume and
//!   within 1 GiB, and its sequential bandwidth, from 1 GiB read from the MFT's start in 4 MiB reads, with 1 and then 2
//!   in flight.
//! - `<in flight>` in the sweep below is a count of reads (`2`), at normal IO priority. (The low priority hint was
//!   measured with this harness until 2026-12-02, and dropped: it issues a handle's reads one at a time.)
//! - `records <X:> <in flight> <first record> <records> <out>`: the record sweep over that range of the MFT, in 4 MiB
//!   reads in extent order: every record's header, and the directories' attributes (security ID, parent, reparse tag).
//!   Writes `dirs-<first>.bin` (32 bytes a directory: record, parent, security ID, reparse tag, sequence, flags) to
//!   `<out>`.
//! - `positions <X:> <in flight> <out file>`: the same sweep over the whole MFT, writing each file's disk position (the
//!   first cluster of its data) for `docs/plans/DISK_ORDER_READS_PLAN.md`'s Step 0b: 16 bytes a file, its reference then
//!   the cluster (-1: none).
//! - `access <X:> <dir>`: `$Secure:$SDS`'s descriptors, and the access check of each against this user's unelevated token
//!   (`pg_platform::mft::AccessChecker`), timed; with the directories of `<dir>`, how many each security ID covers and how
//!   many are denied.
//!
//! The index sweep and the comparison of every index entry with its file record (`index`, `compare`), which decided that
//! the MFT read takes the records' values and reads no index (the plan's The index is not read, 2026-12-02), were removed
//! with the index parser.

#![expect(clippy::print_stdout, reason = "an example prints its results")]

#[path = "common/device.rs"]
mod device;

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use pg_model::bytes::ByteUnits;
use pg_model::num::{count, size};
use pg_platform::mft::{ALIGN, AccessChecker, AlignedBuf, LIST_FOLDER, VolumeReader};
use pg_volume::mft::{self, Mft};
use pg_volume::record::{self, Body, FileName, namespace};
use pg_volume::sds;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The size of a sweep's read.
const CHUNK: usize = 4 * usize::MIB;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("probe") => probe(rest),
        Some("records") => records(rest),
        Some("positions") => positions(rest),
        Some("access") => access(rest),
        _ => Err("usage: measure probe|records|positions|access ... (see the module doc)".into()),
    }
}

/// Argument `i`, parsed.
fn arg<T: FromStr>(args: &[String], i: usize, what: &str) -> Result<T>
where
    T::Err: Error + 'static,
{
    Ok(args.get(i).ok_or_else(|| format!("missing {what}"))?.parse::<T>()?)
}

/// The reads in flight, from argument 1.
fn inflight(args: &[String]) -> Result<usize> {
    arg(args, 1, "the reads in flight")
}

/// The root of the volume `letter` names (`E:` → `E:\`).
fn root(args: &[String]) -> Result<PathBuf> {
    let letter = args.first().ok_or("missing the volume")?;
    Ok(PathBuf::from(format!("{}\\", letter.trim_end_matches('\\'))))
}

/// Megabytes (10^6) per second.
fn mbps(bytes: u64, time: Duration) -> f64 {
    size(bytes) / 1e6 / time.as_secs_f64()
}

/// A small, fixed-seed generator for the probe's offsets.
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// One read of a sweep.
#[derive(Debug, Clone, Copy)]
struct Read {
    offset: u64,
    len: usize,
}

/// Reads `reads` with `inflight` readers (each its own handle), and gives each filled buffer to `each` with the read's
/// index, in the order the reads complete. Returns the elapsed time, from the first read to the last parse.
fn read_all(
    root: &Path,
    reads: &[Read],
    inflight: usize,
    mut each: impl FnMut(usize, &mut [u8]) -> Result<()>,
) -> Result<Duration> {
    let handles: Vec<VolumeReader> = (0..inflight).map(|_| VolumeReader::open(root)).collect::<std::io::Result<_>>()?;
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    let (done_tx, done_rx) = mpsc::sync_channel::<(usize, usize, std::io::Result<AlignedBuf>)>(inflight * 2);
    let mut returns = Vec::new();
    let mut first_error: Option<Box<dyn Error>> = None;
    std::thread::scope(|scope| -> Result<()> {
        let mut workers = Vec::new();
        for (reader, handle) in handles.iter().enumerate() {
            let (ret_tx, ret_rx) = mpsc::channel::<AlignedBuf>();
            for _ in 0..2 {
                ret_tx.send(AlignedBuf::new(CHUNK)?)?;
            }
            returns.push(ret_tx);
            let done_tx = done_tx.clone();
            let next = &next;
            workers.push(scope.spawn(move || {
                while let Ok(mut buf) = ret_rx.recv() {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(read) = reads.get(i) else { break };
                    let result = handle.read(read.offset, &mut buf, read.len).map(|()| buf);
                    if done_tx.send((reader, i, result)).is_err() {
                        break;
                    }
                }
            }));
        }
        drop(done_tx);
        for (reader, i, result) in done_rx.iter() {
            match result {
                Ok(mut buf) => {
                    if first_error.is_none() {
                        let len = reads.get(i).map_or(0, |r| r.len);
                        if let Err(e) = each(i, buf.bytes_mut().get_mut(..len).unwrap_or_default()) {
                            first_error = Some(e);
                        }
                    }
                    if first_error.is_none() {
                        // A reader that has finished takes no more buffers: its send fails, and the buffer is let go here.
                        drop(returns.get(reader).map(|r| r.send(buf)));
                    } else {
                        returns.clear();
                    }
                }
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(format!("read {i}: {e}").into());
                    }
                    returns.clear();
                }
            }
        }
        // Every reader has ended: the results' channel closes only when the last reader's sender is gone.
        for worker in workers {
            if let Err(payload) = worker.join() {
                std::panic::resume_unwind(payload);
            }
        }
        Ok(())
    })?;
    match first_error {
        Some(e) => Err(e),
        None => Ok(start.elapsed()),
    }
}

/// `probe <X:> <random reads>`.
fn probe(args: &[String]) -> Result<()> {
    let root = root(args)?;
    let n: usize = arg(args, 1, "the count of random reads")?;
    let volume = device::Volume::open(&root)?;
    let mft = Mft::open(&volume)?;
    let total = mft.boot.total_sectors * u64::from(mft.boot.bytes_per_sector);
    let start = mft.boot.mft_offset().ok_or("no MFT offset")?;
    let align = u64::try_from(ALIGN)?;
    let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
    let mut buf = AlignedBuf::new(ALIGN)?;
    let mut sample = |span_start: u64, span: u64| -> Result<Vec<f64>> {
        let mut times = Vec::with_capacity(n);
        for _ in 0..n {
            let offset = span_start + rng.next() % (span / align) * align;
            let t = Instant::now();
            volume.0.read(offset, &mut buf, ALIGN)?;
            times.push(t.elapsed().as_secs_f64() * 1e3);
        }
        times.sort_by(f64::total_cmp);
        Ok(times)
    };
    let across = sample(0, total - align)?;
    let local = sample(start, u64::GIB)?;
    let stats = |t: &[f64]| {
        let mean = t.iter().sum::<f64>() / count(t.len());
        let at = |q: usize| t.get(t.len() * q / 100).copied().unwrap_or(0.0);
        format!("mean {mean:.3} ms, median {:.3} ms, p90 {:.3} ms", at(50), at(90))
    };
    println!("{}: {n} random 4 KiB reads across {:.1} GB: {}", root.display(), size(total) / 1e9, stats(&across));
    println!("{}: {n} random 4 KiB reads within 1 GiB: {}", root.display(), stats(&local));
    let reads: Vec<Read> =
        (0..256u64).map(|i| Read { offset: start + i * u64::try_from(CHUNK).unwrap_or(0), len: CHUNK }).collect();
    for inflight in [1, 2] {
        let time = read_all(&root, &reads, inflight, |_, _| Ok(()))?;
        let rate = mbps(256 * u64::try_from(CHUNK)?, time);
        println!("{}: 1 GiB sequential, {inflight} in flight: {rate:.0} MB/s", root.display());
    }
    Ok(())
}

/// The record sweep's tallies.
#[derive(Default, Debug)]
struct Tally {
    records: u64,
    empty: u64,
    bad_magic: u64,
    torn: u64,
    free: u64,
    files: u64,
    dirs: u64,
    extensions: u64,
    lists: u64,
    reparse_dirs: u64,
    errors: u64,
}

/// What the record sweep writes as it goes.
struct Sweep {
    tally: Tally,
    dirs: BufWriter<File>,
}

impl Sweep {
    /// One record (`rec`, as on disk) of the sweep.
    fn record(&mut self, n: u64, rec: &mut [u8]) -> Result<()> {
        self.tally.records += 1;
        if rec.get(..4) == Some(&[0u8; 4]) {
            self.tally.empty += 1;
            return Ok(());
        }
        let header = match record::parse(rec) {
            Ok(h) => h,
            Err(pg_volume::Error::Magic { .. }) => {
                self.tally.bad_magic += 1;
                return Ok(());
            }
            Err(_) => {
                self.tally.torn += 1;
                return Ok(());
            }
        };
        if !header.in_use() {
            self.tally.free += 1;
            return Ok(());
        }
        if header.extension() {
            self.tally.extensions += 1;
            return Ok(());
        }
        if !header.directory() {
            self.tally.files += 1;
            return Ok(());
        }
        self.tally.dirs += 1;
        let (mut security, mut parent, mut tag, mut list) = (0u32, 0u64, 0u32, false);
        for a in record::attributes(rec, &header) {
            let Ok(a) = a else {
                self.tally.errors += 1;
                break;
            };
            match (a.kind, a.body) {
                (record::STANDARD_INFORMATION, Body::Resident(v)) => security = record::security_id(v).unwrap_or(0),
                (record::FILE_NAME, Body::Resident(v)) => {
                    if let Ok(f) = FileName::parse(v)
                        && f.namespace != namespace::DOS
                    {
                        parent = f.parent.0;
                    }
                }
                (record::REPARSE_POINT, Body::Resident(v)) => tag = record::reparse_tag(v).unwrap_or(0),
                (record::ATTRIBUTE_LIST, _) => list = true,
                _ => {}
            }
        }
        if tag != 0 {
            self.tally.reparse_dirs += 1;
        }
        if list {
            self.tally.lists += 1;
        }
        let mut row = Vec::with_capacity(32);
        row.extend(n.to_le_bytes());
        row.extend(parent.to_le_bytes());
        row.extend(security.to_le_bytes());
        row.extend(tag.to_le_bytes());
        row.extend(header.sequence.to_le_bytes());
        row.extend(u16::from(list).to_le_bytes());
        row.extend([0u8; 4]);
        self.dirs.write_all(&row)?;
        Ok(())
    }
}

/// A sweep's reads, each with its first record and its count of records.
type SweepReads = (Vec<Read>, Vec<(u64, u64)>);

/// The reads of a sweep of records `from..end`, in extent order, each with its first record and its count of records.
fn sweep_reads(mft: &Mft, from: u64, end: u64) -> Result<SweepReads> {
    let rs = u64::from(mft.boot.record_size);
    let cl = mft.boot.bytes_per_cluster;
    let mut reads = Vec::new();
    let mut firsts = Vec::new();
    let chunk = u64::try_from(CHUNK)?;
    for r in &mft.runs {
        let Some(lcn) = r.lcn else { continue };
        let (vstart, vend) = (r.vcn * cl, (r.vcn + r.clusters) * cl);
        let (lo, hi) = (vstart.max(from * rs), vend.min(end * rs));
        let mut at = lo;
        while at < hi {
            let len = chunk.min(hi - at);
            reads.push(Read {
                offset: lcn * cl + (at - vstart),
                len: usize::try_from(len.next_multiple_of(u64::try_from(ALIGN)?))?,
            });
            firsts.push((at / rs, len / rs));
            at += len;
        }
    }
    Ok((reads, firsts))
}

/// The disk position a file record gives its file: `Some((file_ref, cluster))` with the first cluster of the unnamed
/// `$DATA`'s first real run, or -1 when the record holds that attribute's start with no real run (resident data, all
/// sparse); `None` when the record says nothing of it (a directory, a free record, a later segment, or a base whose
/// attribute list puts the start in an extension record, which then gives it under the base's reference).
fn position_of(n: u64, rec: &mut [u8]) -> Option<(u64, i64)> {
    if rec.get(..4) == Some(&[0u8; 4]) {
        return None;
    }
    let header = record::parse(rec).ok()?;
    if !header.in_use() || header.directory() {
        return None;
    }
    let (mut start, mut list) = (None, false);
    for a in record::attributes(rec, &header) {
        let Ok(a) = a else { break };
        match (a.kind, a.body) {
            (record::ATTRIBUTE_LIST, _) => list = true,
            (record::DATA, Body::Resident(_)) if a.name.is_empty() => start = Some(-1),
            (record::DATA, Body::NonResident { start_vcn: 0, pairs, .. }) if a.name.is_empty() => {
                let runs = pg_volume::runs::decode(pairs, 0).ok()?;
                let first = runs.iter().find_map(|r| r.lcn);
                start = Some(first.and_then(|lcn| i64::try_from(lcn).ok()).unwrap_or(-1));
            }
            _ => {}
        }
    }
    let file_ref = if header.extension() { header.base.0 } else { n | (u64::from(header.sequence) << 48) };
    match start {
        Some(pos) => Some((file_ref, pos)),
        // A base record with neither: no data stream of its own (a file with none), unless its list names another record.
        None if !header.extension() && !list => Some((file_ref, -1)),
        None => None,
    }
}

/// `positions <X:> <in flight> <out file>`: the sweep over the whole MFT, writing each file's disk position
/// ([`position_of`]) as 16 bytes, its file reference then its first cluster (-1: none), both little-endian: the
/// positions Step 0b's sweep arm reads in (`docs/plans/DISK_ORDER_READS_PLAN.md`, the prototype of B1).
fn positions(args: &[String]) -> Result<()> {
    let root = root(args)?;
    let inflight = inflight(args)?;
    let out = PathBuf::from(args.get(2).ok_or("missing the output file")?);
    let volume = device::Volume::open(&root)?;
    let mft = Mft::open(&volume)?;
    let rs = u64::from(mft.boot.record_size);
    let end = mft.records();
    let (reads, firsts) = sweep_reads(&mft, 0, end)?;
    let mut file = BufWriter::with_capacity(usize::MIB, File::create(&out)?);
    let (mut files, mut none) = (0u64, 0u64);
    let record_len = usize::try_from(rs)?;
    let time = read_all(&root, &reads, inflight, |i, bytes| {
        let (first, n) = firsts.get(i).copied().ok_or("no read")?;
        for (k, rec) in bytes.chunks_exact_mut(record_len).take(usize::try_from(n)?).enumerate() {
            if let Some((file_ref, pos)) = position_of(first + u64::try_from(k)?, rec) {
                file.write_all(&file_ref.to_le_bytes())?;
                file.write_all(&pos.to_le_bytes())?;
                files += 1;
                none += u64::from(pos < 0);
            }
        }
        Ok(())
    })?;
    file.flush()?;
    println!(
        "{}: positions of {files} files ({none} with none), records 0..{end} ({:.2} GB), {inflight} in flight: \
         {:.1} s, {:.0} MB/s",
        root.display(),
        size(end * rs) / 1e9,
        time.as_secs_f64(),
        mbps(end * rs, time)
    );
    Ok(())
}

/// `records <X:> <in flight> <first record> <records> <out>`.
#[expect(clippy::use_debug, reason = "this tool prints the measured tally as a developer's debug dump")]
fn records(args: &[String]) -> Result<()> {
    let root = root(args)?;
    let inflight = inflight(args)?;
    let from: u64 = arg(args, 2, "the first record")?;
    let want: u64 = arg(args, 3, "the count of records")?;
    let out = PathBuf::from(args.get(4).ok_or("missing the output folder")?);
    fs::create_dir_all(&out)?;
    let volume = device::Volume::open(&root)?;
    let mft = Mft::open(&volume)?;
    let rs = u64::from(mft.boot.record_size);
    if !(from * rs).is_multiple_of(u64::try_from(ALIGN)?) {
        return Err("the first record must start a 4 KiB unit".into());
    }
    let end = (from + want).min(mft.records());
    let (reads, firsts) = sweep_reads(&mft, from, end)?;
    let mut sweep =
        Sweep { tally: Tally::default(), dirs: BufWriter::new(File::create(out.join(format!("dirs-{from}.bin")))?) };
    let record_len = usize::try_from(rs)?;
    let time = read_all(&root, &reads, inflight, |i, bytes| {
        let (first, n) = firsts.get(i).copied().ok_or("no read")?;
        for (k, rec) in bytes.chunks_exact_mut(record_len).take(usize::try_from(n)?).enumerate() {
            sweep.record(first + u64::try_from(k)?, rec)?;
        }
        Ok(())
    })?;
    sweep.dirs.flush()?;
    let bytes = (end - from) * rs;
    let t = &sweep.tally;
    println!(
        "{}: records {from}..{end} ({:.2} GB), {inflight} in flight, {} reads: {:.1} s, {:.0} MB/s",
        root.display(),
        size(bytes) / 1e9,
        reads.len(),
        time.as_secs_f64(),
        mbps(bytes, time)
    );
    println!("  {t:?}");
    println!(
        "  directories {:.2}% of records in use",
        100.0 * count(usize::try_from(t.dirs)?) / count(usize::try_from((t.files + t.dirs).max(1))?)
    );
    Ok(())
}

/// The rows of every `<prefix>-*.bin` in `dir`, `width` bytes each.
fn rows(dir: &Path, prefix: &str, width: usize) -> Result<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if name.starts_with(prefix) && name.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("bin")) {
            out.extend(fs::read(&path)?.chunks_exact(width).map(<[u8]>::to_vec));
        }
    }
    Ok(out)
}

/// The little-endian value at `at` of `row`.
fn le<const N: usize>(row: &[u8], at: usize) -> Result<[u8; N]> {
    Ok(row.get(at..at + N).ok_or("a short row")?.try_into()?)
}

/// `$SDS` as UTF-16LE bytes.
const SDS_NAME: &[u8] = &[b'$', 0, b'S', 0, b'D', 0, b'S', 0];

/// `access <X:> <dir>`.
fn access(args: &[String]) -> Result<()> {
    let root = root(args)?;
    let dir = PathBuf::from(args.get(1).ok_or("missing the folder of the record sweep")?);
    let volume = device::Volume::open(&root)?;
    let mft = Mft::open(&volume)?;
    let (sds_runs, sds_size) = mft.attribute_runs(&volume, 9, record::DATA, SDS_NAME)?.ok_or("no $SDS in record 9")?;
    let t = Instant::now();
    let mut bytes = vec![0u8; usize::try_from(sds_size)?];
    mft::read_virtual(&volume, &mft.boot, &sds_runs, 0, &mut bytes)?;
    let read_time = t.elapsed();
    let mut descriptors: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    let block = sds::BLOCK;
    let mut at = 0usize;
    while at < bytes.len() {
        let end = (at + block).min(bytes.len());
        for d in sds::block_entries(bytes.get(at..end).ok_or("short")?, u64::try_from(at)?)? {
            // Each security ID is in `$SDS` once (the mirrors are skipped): a repeat means a bad stream.
            if descriptors.insert(d.id, d.bytes.to_vec()).is_some() {
                return Err(format!("security ID {} is in $SDS twice", d.id).into());
            }
        }
        at += 2 * block;
    }
    let checker = AccessChecker::unelevated()?;
    let t = Instant::now();
    let mut denied = BTreeSet::new();
    let mut failed = 0;
    for (&id, sd) in &descriptors {
        match checker.granted(sd, LIST_FOLDER) {
            Ok(true) => {}
            Ok(false) => {
                let added = denied.insert(id);
                debug_assert!(added, "each descriptor's id is visited once");
            }
            Err(_) => failed += 1,
        }
    }
    let check_time = t.elapsed();
    println!(
        "{}: $SDS {:.2} MB read in {:.3} s; {} descriptors; access checks {:.3} s ({:.1} us each), {} denied, {failed} malformed",
        root.display(),
        size(sds_size) / 1e6,
        read_time.as_secs_f64(),
        descriptors.len(),
        check_time.as_secs_f64(),
        check_time.as_secs_f64() * 1e6 / count(descriptors.len().max(1)),
        denied.len()
    );
    let mut per_id: BTreeMap<u32, u64> = BTreeMap::new();
    let mut dirs = 0u64;
    for row in rows(&dir, "dirs-", 32)? {
        let id = u32::from_le_bytes(le(&row, 16)?);
        *per_id.entry(id).or_default() += 1;
        dirs += 1;
        if !descriptors.contains_key(&id) {
            println!(
                "  directory record {} (parent record {}) has security ID {id:#x}, not in $SDS",
                u64::from_le_bytes(le(&row, 0)?),
                u64::from_le_bytes(le(&row, 8)?) & 0xFFFF_FFFF_FFFF
            );
        }
    }
    let unknown: u64 = per_id.iter().filter(|(id, _)| !descriptors.contains_key(id)).map(|(_, n)| n).sum();
    let denied_dirs: u64 = per_id.iter().filter(|(id, _)| denied.contains(id)).map(|(_, n)| n).sum();
    println!(
        "  {dirs} directories in {} distinct security IDs; {denied_dirs} directories denied to this user unelevated; \
         {unknown} with an ID not in $SDS",
        per_id.len()
    );
    Ok(())
}
