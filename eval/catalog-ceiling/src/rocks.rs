//! C: RocksDB. Each catalog structure is a column family; the ones keyed by file id or reference are written as SST files
//! straight from the MFT-order ranges, the folder-keyed ones (links by folder and name, links by merged folder and name
//! key) from the sorted buckets; every SST is built on its own thread and all are ingested at the end.

use std::path::Path;
use std::time::Instant;

use rocksdb::{ColumnFamilyDescriptor, DB, DBCompressionType, Direction, IngestExternalFileOptions, IteratorMode, Options, SstFileWriter};

use crate::bucket::{self, Plan, Res, be};
use crate::gen::{self, Dataset, VOLUME};
use crate::util;

const RANGED: [&str; 5] = ["files", "identity", "import", "present", "links_by_file"];
const BUCKETED: [&str; 2] = ["links", "links_mn"];
const SMALL: [&str; 3] = ["folders", "folders_path", "counts"];

fn opts() -> Options {
    let mut o = Options::default();
    o.set_compression_type(DBCompressionType::Lz4);
    o
}

fn link_key(folder: u32, name: &[u8], link: i64) -> Vec<u8> {
    let mut k = Vec::with_capacity(8 + name.len() + 9);
    k.extend(be(folder as u64));
    k.extend(name);
    k.push(0);
    k.extend(be(link as u64));
    k
}

fn mn_key(mid: u32, name: &[u8], link: i64) -> Vec<u8> {
    let mut k = Vec::with_capacity(9 + name.len() + 9);
    k.extend(be(mid as u64));
    k.push(0); // missing = 0
    k.extend(gen::name_key(name));
    k.push(0);
    k.extend(be(link as u64));
    k
}

fn ref_key(file_ref: i64) -> Vec<u8> {
    let mut k = (VOLUME as u32).to_be_bytes().to_vec();
    k.extend(be(file_ref as u64));
    k
}

pub fn build(dir: &Path, ds: &Dataset, workers: usize) -> Res<Vec<(String, f64)>> {
    let mut phases = Vec::new();
    std::fs::create_dir_all(dir)?;
    let plan = Plan::new(ds, workers);
    let o = opts();
    let o = &o;
    let sst = dir.join("sst");
    for cf in RANGED.iter().chain(&BUCKETED).chain(&SMALL) {
        std::fs::create_dir_all(sst.join(cf))?;
    }
    let t = Instant::now();
    // The small structures: folders by id, by path key, and the counts.
    {
        let mut w = SstFileWriter::create(o);
        w.open(sst.join("folders").join("all.sst"))?;
        for (j, f) in ds.folders.iter().enumerate() {
            let mut v = be(f.parent as u64).to_vec();
            v.extend(be(f.files)); // present
            v.extend((f.name.len() as u32).to_le_bytes());
            v.extend(f.name.as_bytes());
            v.extend(f.path.as_bytes());
            w.put(be(j as u64 + 1), v)?;
        }
        w.finish()?;
        let mut keys: Vec<(Vec<u8>, u32)> = (1..=ds.folder_count()).map(|id| (ds.path_key(id), id)).collect();
        keys.sort_unstable();
        let mut w = SstFileWriter::create(o);
        w.open(sst.join("folders_path").join("all.sst"))?;
        for (k, id) in keys {
            w.put(k, be(id as u64))?;
        }
        w.finish()?;
        let mut w = SstFileWriter::create(o);
        w.open(sst.join("counts").join("all.sst"))?;
        w.put(b"files", be(ds.n))?;
        w.finish()?;
    }
    phases.push(("folders".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    bucket::phase1(dir, &plan, ds, &BUCKETED, |p, (a, b), spill| {
        let mut ws: Vec<SstFileWriter> = RANGED
            .iter()
            .map(|cf| {
                let w = SstFileWriter::create(o);
                w.open(sst.join(cf).join(format!("r{p:05}.sst")))?;
                Ok(w)
            })
            .collect::<Res<_>>()?;
        bucket::slices(ds, a, b, |recs| {
            for r in recs {
                let id = be(r.file_id as u64);
                let mut v = Vec::with_capacity(64);
                v.extend((VOLUME as u32).to_be_bytes());
                v.extend(be(r.file_ref as u64));
                v.extend(be(r.created as u64));
                v.push(r.kind as u8);
                v.extend(be(r.size as u64));
                v.extend(be(r.mtime as u64));
                v.push(0b110); // pending, unpaired; not missing
                v.extend(be(1)); // seq
                v.extend(1u32.to_be_bytes()); // content_gen
                ws[0].put(id, v)?;
                ws[1].put(ref_key(r.file_ref), id)?;
                let mut q = ref_key(r.file_ref & 0xFFFF_FFFF_FFFF);
                q.extend(id);
                ws[2].put(&q, b"")?;
                ws[3].put(&q, b"")?;
                let lk = link_key(r.folder, &r.name, r.file_id);
                let mut bf = id.to_vec();
                bf.extend(be(r.file_id as u64));
                ws[4].put(bf, &lk)?;
                let mut lv = Vec::with_capacity(48);
                lv.extend(id);
                lv.push(r.ext as u8);
                lv.extend(be(r.size as u64));
                lv.extend(be(r.mtime as u64));
                lv.extend(be(r.created as u64));
                lv.push(0);
                lv.extend(be(1));
                let bucket = plan.bucket_of[r.folder as usize];
                spill.put(0, bucket, &lk, &lv)?;
                spill.put(1, bucket, &mn_key(r.folder, &r.name, r.file_id), &lk)?;
            }
            Ok(())
        })?;
        for w in &mut ws {
            w.finish()?;
        }
        Ok(())
    })?;
    phases.push(("phase 1: ranges and spill".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    bucket::parallel(plan.buckets * BUCKETED.len(), plan.workers, |i, _| {
        let (cf, b) = (BUCKETED[i % BUCKETED.len()], i / BUCKETED.len());
        let recs = bucket::sorted(dir, cf, b, plan.workers)?;
        if recs.is_empty() {
            return Ok(());
        }
        let mut w = SstFileWriter::create(o);
        w.open(sst.join(cf).join(format!("b{b:05}.sst")))?;
        for (k, v) in &recs {
            w.put(k, v)?;
        }
        w.finish()?;
        Ok(())
    })?;
    phases.push(("phase 2: buckets sorted".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    let db = open(dir, true)?;
    let mut io = IngestExternalFileOptions::default();
    io.set_move_files(true);
    for cf in RANGED.iter().chain(&BUCKETED).chain(&SMALL) {
        let files = bucket::files_in(&sst.join(cf))?;
        if !files.is_empty() {
            db.ingest_external_file_cf_opts(db.cf_handle(cf).unwrap(), &io, files)?;
        }
    }
    db.flush_wal(true)?;
    drop(db);
    phases.push(("ingest".into(), t.elapsed().as_secs_f64()));
    Ok(phases)
}

fn open(dir: &Path, create: bool) -> Res<DB> {
    let mut o = opts();
    o.create_if_missing(create);
    o.create_missing_column_families(create);
    let cfs = RANGED.iter().chain(&BUCKETED).chain(&SMALL).map(|cf| ColumnFamilyDescriptor::new(*cf, opts()));
    Ok(DB::open_cf_descriptors(&o, dir.join("db"), cfs)?)
}

/// r1 a file by reference (identity, its first link through links_by_file, the link's row), r2 a page of 200 of a
/// folder's links in name-key order (links_mn, each link's row), r3 a folder's link count (links by prefix).
pub fn read_back(dir: &Path, ds: &Dataset) -> Res<Vec<(String, f64)>> {
    let db = open(dir, false)?;
    let (identity, by_file, links, mn) =
        (db.cf_handle("identity").unwrap(), db.cf_handle("links_by_file").unwrap(), db.cf_handle("links").unwrap(), db.cf_handle("links_mn").unwrap());
    let mut out = Vec::new();
    let refs = util::sample(ds.n, 2_000, 1);
    let t = Instant::now();
    for &i in &refs {
        let id = db.get_cf(identity, ref_key(gen::file_ref(i)))?.expect("identity");
        let (_, lk) = db.iterator_cf(by_file, IteratorMode::From(&id, Direction::Forward)).next().unwrap()?;
        db.get_cf(links, &lk)?.expect("link");
    }
    out.push(("r1 file by reference (us)".into(), t.elapsed().as_secs_f64() * 1e6 / refs.len() as f64));
    let mut big: Vec<u32> = (2..=ds.folder_count()).collect();
    big.sort_by_key(|&id| std::cmp::Reverse(ds.folders[id as usize - 1].files));
    let pages: Vec<u32> = big.iter().take(50).copied().chain(util::sample(ds.folder_count() as u64 - 1, 50, 2).into_iter().map(|x| x as u32 + 2)).collect();
    let t = Instant::now();
    for &id in &pages {
        let mut prefix = be(id as u64).to_vec();
        prefix.push(0);
        let mut n = 0;
        for item in db.iterator_cf(mn, IteratorMode::From(&prefix, Direction::Forward)) {
            let (k, lk) = item?;
            if !k.starts_with(&prefix) || n == 200 {
                break;
            }
            db.get_cf(links, &lk)?.expect("link");
            n += 1;
        }
        assert_eq!(n as u64, ds.folders[id as usize - 1].files.min(200));
    }
    out.push(("r2 page of 200 names (us)".into(), t.elapsed().as_secs_f64() * 1e6 / pages.len() as f64));
    let folders: Vec<u32> = util::sample(ds.folder_count() as u64 - 1, 1_000, 3).into_iter().map(|x| x as u32 + 2).collect();
    let t = Instant::now();
    let mut total = 0u64;
    for &id in &folders {
        let prefix = be(id as u64);
        let mut n = 0u64;
        for item in db.iterator_cf(links, IteratorMode::From(&prefix, Direction::Forward)) {
            let (k, _) = item?;
            if !k.starts_with(&prefix) {
                break;
            }
            n += 1;
        }
        assert_eq!(n, ds.folders[id as usize - 1].files);
        total += n;
    }
    out.push(("r3 folder count (us)".into(), t.elapsed().as_secs_f64() * 1e6 / folders.len() as f64));
    out.push(("r3 links counted".into(), total as f64));
    Ok(out)
}
