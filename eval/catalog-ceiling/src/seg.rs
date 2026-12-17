//! D: our own immutable segments, the volume's mirror only (each file's reference, folder, name, size and mtime; not the
//! catalog's other columns): one segment per MFT-order range in reference order, and one per bucket in (folder, name)
//! order, as `pg_spill::codec` blocks (64 KiB, names prefix-compressed) with a sparse index of each block's first key.

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Instant;

use pg_model::bytes::ByteUnits;
use pg_spill::codec::{BlockEncoder, Frame, decode_block};

use crate::bucket::{self, Plan, Res, be};
use crate::gen::{self, Dataset};
use crate::util;

fn units(name: &[u8]) -> Vec<u16> {
    String::from_utf8_lossy(name).encode_utf16().collect()
}

/// A segment file and its sparse index (each block's first key, offset and length).
struct Segment {
    data: BufWriter<File>,
    index: BufWriter<File>,
    at: u64,
    enc: BlockEncoder,
    first: Option<Vec<u8>>,
}

impl Segment {
    fn create(base: &Path) -> Res<Segment> {
        Ok(Segment {
            data: BufWriter::with_capacity(usize::MIB, File::create(base.with_extension("seg"))?),
            index: BufWriter::new(File::create(base.with_extension("idx"))?),
            at: 0,
            enc: BlockEncoder::new(),
            first: None,
        })
    }

    fn block(&mut self, block: Vec<u8>, first: Vec<u8>) -> Res<()> {
        self.data.write_all(&block)?;
        self.index.write_all(&(first.len() as u32).to_le_bytes())?;
        self.index.write_all(&first)?;
        self.index.write_all(&self.at.to_le_bytes())?;
        self.index.write_all(&(block.len() as u32).to_le_bytes())?;
        self.at += block.len() as u64;
        Ok(())
    }

    /// Adds a frame whose sort key is `key`.
    fn push(&mut self, key: Vec<u8>, frame: &Frame) -> Res<()> {
        if let Some(block) = self.enc.push(frame)? {
            let first = self.first.replace(key).expect("a block's first key");
            self.block(block, first)?;
        } else if self.first.is_none() {
            self.first = Some(key);
        }
        Ok(())
    }

    fn finish(mut self) -> Res<()> {
        let enc = std::mem::replace(&mut self.enc, BlockEncoder::new());
        if let Some(block) = enc.finish() {
            let first = self.first.take().expect("a block's first key");
            self.block(block, first)?;
        }
        self.data.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        self.index.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        Ok(())
    }
}

pub fn build(dir: &Path, ds: &Dataset, workers: usize) -> Res<Vec<(String, f64)>> {
    let mut phases = Vec::new();
    let plan = Plan::new(ds, workers);
    for d in ["ref", "folder"] {
        std::fs::create_dir_all(dir.join(d))?;
    }
    let t = Instant::now();
    bucket::phase1(dir, &plan, ds, &["folder"], |p, (a, b), spill| {
        let mut seg = Segment::create(&dir.join("ref").join(format!("{p:05}")))?;
        bucket::slices(ds, a, b, |recs| {
            for r in recs {
                let frame = Frame {
                    volume: r.folder as u64,
                    id: r.file_ref as u64,
                    name: units(&r.name),
                    flags: r.kind as u8,
                    extra: r.size as u64,
                    aux: Some(r.mtime as u64),
                };
                seg.push(be(r.file_ref as u64).to_vec(), &frame)?;
                let mut k = be(r.folder as u64).to_vec();
                k.extend(&r.name);
                let mut v = be(r.file_ref as u64).to_vec();
                v.extend(be(r.size as u64));
                v.extend(be(r.mtime as u64));
                v.push(r.kind as u8);
                spill.put(0, plan.bucket_of[r.folder as usize], &k, &v)?;
            }
            Ok(())
        })?;
        seg.finish()
    })?;
    phases.push(("phase 1: ranges and spill".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    bucket::parallel(plan.buckets, plan.workers, |b, _| {
        let recs = bucket::sorted(dir, "folder", b, plan.workers)?;
        if recs.is_empty() {
            return Ok(());
        }
        let mut seg = Segment::create(&dir.join("folder").join(format!("{b:05}")))?;
        for (k, v) in recs {
            let folder = u64::from_be_bytes(k[..8].try_into().unwrap());
            let frame = Frame {
                volume: folder,
                id: u64::from_be_bytes(v[..8].try_into().unwrap()),
                name: units(&k[8..]),
                flags: v[24],
                extra: u64::from_be_bytes(v[8..16].try_into().unwrap()),
                aux: Some(u64::from_be_bytes(v[16..24].try_into().unwrap())),
            };
            seg.push(k, &frame)?;
        }
        seg.finish()
    })?;
    phases.push(("phase 2: buckets sorted".into(), t.elapsed().as_secs_f64()));
    Ok(phases)
}

/// A segment's sparse index: (first key, offset, length) per block.
fn index(base: &Path) -> Res<Vec<(Vec<u8>, u64, u32)>> {
    let mut bytes = Vec::new();
    File::open(base.with_extension("idx"))?.read_to_end(&mut bytes)?;
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let kl = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let key = bytes[at + 4..at + 4 + kl].to_vec();
        at += 4 + kl;
        let off = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        let len = u32::from_le_bytes(bytes[at + 8..at + 12].try_into().unwrap());
        at += 12;
        out.push((key, off, len));
    }
    Ok(out)
}

fn read_block(base: &Path, off: u64, len: u32) -> Res<Vec<Frame>> {
    let mut f = File::open(base.with_extension("seg"))?;
    f.seek(SeekFrom::Start(off))?;
    let mut buf = vec![0u8; len as usize];
    f.read_exact(&mut buf)?;
    Ok(decode_block(&buf)?)
}

/// r1 a file by reference (its range's segment: the sparse index, one block), r2 a page of 200 of a folder's names
/// (its bucket's segment, from the folder's first block), r3 a folder's count (its blocks). The sparse indexes are read
/// once per query, as a cold reader would.
pub fn read_back(dir: &Path, ds: &Dataset) -> Res<Vec<(String, f64)>> {
    let plan = Plan::new(ds, 12);
    let mut out = Vec::new();
    let refs = util::sample(ds.n, 2_000, 1);
    let t = Instant::now();
    for &i in &refs {
        let p = (0..plan.ranges).find(|&p| plan.range(ds, p).1 > i).unwrap();
        let base = dir.join("ref").join(format!("{p:05}"));
        let idx = index(&base)?;
        let key = be(gen::file_ref(i) as u64).to_vec();
        let at = idx.partition_point(|(k, _, _)| *k <= key) - 1;
        let frames = read_block(&base, idx[at].1, idx[at].2)?;
        assert!(frames.iter().any(|f| f.id == gen::file_ref(i) as u64));
    }
    out.push(("r1 file by reference (us)".into(), t.elapsed().as_secs_f64() * 1e6 / refs.len() as f64));
    let walk = |id: u32, limit: u64| -> Res<u64> {
        let base = dir.join("folder").join(format!("{:05}", plan.bucket_of[id as usize]));
        let idx = index(&base)?;
        let key = be(id as u64).to_vec();
        let mut at = idx.partition_point(|(k, _, _)| *k < key).saturating_sub(1);
        let mut n = 0;
        while at < idx.len() && n < limit {
            let frames = read_block(&base, idx[at].1, idx[at].2)?;
            let mut past = false;
            for f in frames {
                if f.volume == id as u64 && n < limit {
                    n += 1;
                } else if f.volume > id as u64 {
                    past = true;
                }
            }
            if past {
                break;
            }
            at += 1;
        }
        Ok(n)
    };
    let mut big: Vec<u32> = (2..=ds.folder_count()).collect();
    big.sort_by_key(|&id| std::cmp::Reverse(ds.folders[id as usize - 1].files));
    let pages: Vec<u32> = big.iter().take(50).copied().chain(util::sample(ds.folder_count() as u64 - 1, 50, 2).into_iter().map(|x| x as u32 + 2)).collect();
    let t = Instant::now();
    for &id in &pages {
        assert_eq!(walk(id, 200)?, ds.folders[id as usize - 1].files.min(200));
    }
    out.push(("r2 page of 200 names (us)".into(), t.elapsed().as_secs_f64() * 1e6 / pages.len() as f64));
    let folders: Vec<u32> = util::sample(ds.folder_count() as u64 - 1, 1_000, 3).into_iter().map(|x| x as u32 + 2).collect();
    let t = Instant::now();
    let mut total = 0;
    for &id in &folders {
        let n = walk(id, u64::MAX)?;
        assert_eq!(n, ds.folders[id as usize - 1].files);
        total += n;
    }
    out.push(("r3 folder count (us)".into(), t.elapsed().as_secs_f64() * 1e6 / folders.len() as f64));
    out.push(("r3 links counted".into(), total as f64));
    Ok(out)
}
