//! The parallel shape C and D share. Phase 1: the volume's MFT order is cut into `ranges` contiguous index ranges, taken
//! by `workers` threads; what is keyed by file id or reference is in order within a range already and is written there,
//! and what is keyed by folder is spilled to bucket files (one per worker and bucket, buckets by folder range). Phase 2:
//! each bucket's spill is read, sorted and written, buckets on all threads at once.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use pg_model::bytes::ByteUnits;

use crate::gen::{Dataset, Rec};

pub type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub struct Plan {
    pub ranges: usize,
    pub buckets: usize,
    pub workers: usize,
    pub bucket_of: Vec<u32>,
}

impl Plan {
    pub fn new(ds: &Dataset, workers: usize) -> Plan {
        let buckets = ((ds.n / 400_000) as usize).max(64);
        Plan { ranges: workers * 8, buckets, workers, bucket_of: ds.folder_ranges(buckets) }
    }

    pub fn range(&self, ds: &Dataset, p: usize) -> (u64, u64) {
        (ds.n * p as u64 / self.ranges as u64, ds.n * (p as u64 + 1) / self.ranges as u64)
    }
}

/// A worker's spill writers: one per (stream, bucket).
pub struct Spill {
    writers: Vec<Vec<BufWriter<File>>>,
}

impl Spill {
    pub fn new(dir: &Path, streams: &[&str], buckets: usize, worker: usize) -> Res<Spill> {
        let mut writers = Vec::new();
        for s in streams {
            let d = dir.join("spill").join(s);
            std::fs::create_dir_all(&d)?;
            writers.push(
                (0..buckets)
                    .map(|b| Ok(BufWriter::with_capacity(64 * usize::KIB, File::create(d.join(format!("{b:05}-{worker:02}.bin")))?)))
                    .collect::<Res<Vec<_>>>()?,
            );
        }
        Ok(Spill { writers })
    }

    pub fn put(&mut self, stream: usize, bucket: u32, key: &[u8], value: &[u8]) -> Res<()> {
        let w = &mut self.writers[stream][bucket as usize];
        w.write_all(&(key.len() as u32).to_le_bytes())?;
        w.write_all(&(value.len() as u32).to_le_bytes())?;
        w.write_all(key)?;
        w.write_all(value)?;
        Ok(())
    }

    pub fn finish(self) -> Res<()> {
        for ws in self.writers {
            for mut w in ws {
                w.flush()?;
            }
        }
        Ok(())
    }
}

/// A bucket's spilled records of `stream`, from every worker, sorted by key. The spill files are removed.
pub fn sorted(dir: &Path, stream: &str, bucket: usize, workers: usize) -> Res<Vec<(Vec<u8>, Vec<u8>)>> {
    let mut out = Vec::new();
    for w in 0..workers {
        let path = dir.join("spill").join(stream).join(format!("{bucket:05}-{w:02}.bin"));
        let mut r = BufReader::with_capacity(256 * usize::KIB, File::open(&path)?);
        let mut head = [0u8; 8];
        loop {
            match r.read_exact(&mut head) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(e.into()),
            }
            let kl = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
            let vl = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
            let mut k = vec![0u8; kl];
            let mut v = vec![0u8; vl];
            r.read_exact(&mut k)?;
            r.read_exact(&mut v)?;
            out.push((k, v));
        }
        drop(r);
        std::fs::remove_file(&path)?;
    }
    out.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Runs `job(i)` for i in 0..count on `threads` threads, each taking the next index.
pub fn parallel<F>(count: usize, threads: usize, job: F) -> Res<()>
where
    F: Fn(usize, usize) -> Res<()> + Sync,
{
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                let (next, job) = (&next, &job);
                s.spawn(move || -> Res<()> {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= count {
                            return Ok(());
                        }
                        job(i, t)?;
                    }
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect::<Res<Vec<()>>>()
    })?;
    Ok(())
}

/// The records of indexes `a..b` in slices of 65,536, so a range's records are never all in memory at once.
pub fn slices(ds: &Dataset, a: u64, b: u64, mut f: impl FnMut(&[Rec]) -> Res<()>) -> Res<()> {
    let mut at = a;
    while at < b {
        let end = (at + 65_536).min(b);
        f(&ds.records(at, end))?;
        at = end;
    }
    Ok(())
}

/// Phase 1: every range on `workers` threads; `each(range, (a, b), spill)` writes the range's ordered parts (its records
/// through [`slices`]) and spills the rest. Each worker's spill is finished at the end.
pub fn phase1<F>(dir: &Path, plan: &Plan, ds: &Dataset, streams: &[&str], each: F) -> Res<()>
where
    F: Fn(usize, (u64, u64), &mut Spill) -> Res<()> + Sync,
{
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..plan.workers)
            .map(|w| {
                let (next, each) = (&next, &each);
                s.spawn(move || -> Res<()> {
                    let mut spill = Spill::new(dir, streams, plan.buckets, w)?;
                    loop {
                        let p = next.fetch_add(1, Ordering::Relaxed);
                        if p >= plan.ranges {
                            break;
                        }
                        each(p, plan.range(ds, p), &mut spill).map_err(|e| format!("range {p}: {e}"))?;
                    }
                    spill.finish()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect::<Res<Vec<()>>>()
    })?;
    Ok(())
}

pub fn be(x: u64) -> [u8; 8] {
    x.to_be_bytes()
}

pub fn files_in(dir: &Path) -> Res<Vec<PathBuf>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    v.sort();
    Ok(v)
}
