//! F: Postgres 18.7 (theseus-rs Windows build), a server of our own in the run's directory, set up for a bulk build as
//! A was for SQLite (no fsync, no full-page writes, minimal WAL, no autovacuum). Rows go into UNLOGGED tables through
//! binary COPY on `k` workers (two connections each, files and links); the tables are then made LOGGED, every index is
//! built with `sessions` CREATE INDEX statements at once (each with `workers` parallel workers), and the tables are
//! analyzed and checkpointed. Folders and the derived counts are computed in Rust and loaded with the rest, as in A. The
//! name key is a column filled by the loader (Postgres has no `path_name_key`; SQLite indexes the function's result).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Instant;

use pg_model::bytes::ByteUnits;
use postgres::binary_copy::BinaryCopyInWriter;
use postgres::types::{ToSql, Type};
use postgres::{Client, NoTls};

use crate::gen::{self, Dataset, VOLUME};
use crate::util::{self, Ordered};

type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const PORT: u16 = 54329;

/// The Postgres `bin` folder (F and P only): `CEILING_PG_BIN` (README).
fn bin() -> String {
    std::env::var("CEILING_PG_BIN").expect("CEILING_PG_BIN: the bin folder of the Postgres 18.7 binaries (see the README)")
}

pub struct Server {
    data: PathBuf,
    stopped: std::sync::atomic::AtomicBool,
}

/// A run that fails or panics still stops its server (an orphaned server holds the bench's output pipe open).
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn run(cmd: &mut Command) -> Res<()> {
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(format!(
            "{:?} failed: {}{}",
            cmd,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    Ok(())
}

impl Server {
    /// initdb and start, with the bulk settings and `workers` parallel maintenance workers per statement.
    pub fn start(dir: &Path, workers: u32) -> Res<Server> {
        std::fs::create_dir_all(dir)?;
        let data = dir.join("data");
        run(Command::new(format!("{}/initdb.exe", bin()))
            .arg("-D")
            .arg(&data)
            .args(["-U", "postgres", "-A", "trust", "-E", "UTF8", "--no-locale", "--no-sync"]))?;
        let opts = format!(
            "-c port={PORT} -c listen_addresses=localhost -c max_connections=100 -c fsync=off -c synchronous_commit=off \
             -c full_page_writes=off -c wal_level=minimal -c max_wal_senders=0 -c autovacuum=off -c shared_buffers=4GB \
             -c work_mem=64MB -c maintenance_work_mem=1GB -c max_parallel_maintenance_workers={workers} \
             -c max_worker_processes=64 -c max_parallel_workers=48 -c max_wal_size=100GB -c checkpoint_timeout=1d \
             -c wal_buffers=64MB -c huge_pages=off"
        );
        // No pipes: the server inherits pg_ctl's handles, so a captured stdout would never reach end of file. Its
        // output goes to the log (-l).
        let status = Command::new(format!("{}/pg_ctl.exe", bin()))
            .arg("-D")
            .arg(&data)
            .arg("-l")
            .arg(dir.join("server.log"))
            .args(["-w", "-t", "120", "-o", &opts, "start"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        if !status.success() {
            return Err(format!("pg_ctl start failed ({status}); see {}", dir.join("server.log").display()).into());
        }
        Ok(Server { data, stopped: false.into() })
    }

    pub fn client(&self) -> Res<Client> {
        Ok(Client::connect(&format!("host=localhost port={PORT} user=postgres dbname=postgres"), NoTls)?)
    }

    pub fn stop(&self) -> Res<()> {
        if self.stopped.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Ok(());
        }
        run(Command::new(format!("{}/pg_ctl.exe", bin())).arg("-D").arg(&self.data).args(["-m", "fast", "-w", "stop"]))
    }
}

const SCHEMA: &str = "
CREATE TABLE volumes(id bigint PRIMARY KEY, serial bigint NOT NULL UNIQUE);
CREATE TABLE folders(
    id bigint PRIMARY KEY, parent_id bigint, name bytea NOT NULL, name_key bytea NOT NULL, volume bigint NOT NULL,
    path bytea NOT NULL, path_key bytea NOT NULL, mid bigint NOT NULL, present bigint NOT NULL DEFAULT 0);
CREATE TABLE counts(id int PRIMARY KEY, files bigint NOT NULL, present bigint NOT NULL, pending bigint NOT NULL);
CREATE UNLOGGED TABLE files(
    id bigint NOT NULL, volume bigint NOT NULL, file_ref bigint NOT NULL, created bigint, kind int NOT NULL,
    size bigint NOT NULL, mtime bigint NOT NULL, missing smallint NOT NULL, turns int NOT NULL, pending smallint NOT NULL,
    seq bigint NOT NULL, changed bigint NOT NULL, content_gen int NOT NULL, unpaired smallint NOT NULL,
    turns_queued int NOT NULL, borders_due smallint NOT NULL);
CREATE UNLOGGED TABLE links(
    id bigint NOT NULL, file_id bigint NOT NULL, folder_id bigint NOT NULL, mid bigint NOT NULL, name bytea NOT NULL,
    name_key bytea NOT NULL, ext int, size bigint NOT NULL, mtime bigint NOT NULL, created bigint,
    missing smallint NOT NULL, changed bigint NOT NULL);
";

/// The indexes, largest first (the order sessions take them in). The primary keys are unique indexes here: ADD
/// PRIMARY KEY takes a lock that would stop the other builds on its table.
const INDEXES: [(&str, &str); 14] = [
    ("links_mn", "CREATE INDEX links_mn ON links(mid, missing, name_key)"),
    ("links_name", "CREATE INDEX links_name ON links(folder_id, name)"),
    ("links_fm", "CREATE INDEX links_fm ON links(folder_id, mid, missing)"),
    ("links_file", "CREATE INDEX links_file ON links(file_id, missing)"),
    ("links_pkey", "CREATE UNIQUE INDEX links_pkey ON links(id)"),
    ("files_identity", "CREATE UNIQUE INDEX files_identity ON files(volume, file_ref)"),
    ("files_to_import", "CREATE INDEX files_to_import ON files(volume, (file_ref & 281474976710655)) WHERE missing = 0 AND pending = 1"),
    ("files_present_order", "CREATE INDEX files_present_order ON files(volume, (file_ref & 281474976710655)) WHERE missing = 0"),
    ("files_seq", "CREATE INDEX files_seq ON files(seq)"),
    ("files_unpaired", "CREATE INDEX files_unpaired ON files(id) WHERE unpaired = 1"),
    ("files_pkey", "CREATE UNIQUE INDEX files_pkey ON files(id)"),
    ("files_borders_due", "CREATE INDEX files_borders_due ON files(volume, (file_ref & 281474976710655)) WHERE missing = 0 AND pending = 0 AND borders_due = 1"),
    ("folders_path_key", "CREATE UNIQUE INDEX folders_path_key ON folders(path_key)"),
    ("folders_child", "CREATE UNIQUE INDEX folders_child ON folders(parent_id, name_key)"),
];

const FILE_TYPES: [Type; 16] = [
    Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT4, Type::INT8, Type::INT8, Type::INT2, Type::INT4, Type::INT2,
    Type::INT8, Type::INT8, Type::INT4, Type::INT2, Type::INT4, Type::INT2,
];
const LINK_TYPES: [Type; 12] = [
    Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::BYTEA, Type::BYTEA, Type::INT4, Type::INT8, Type::INT8,
    Type::INT8, Type::INT2, Type::INT8,
];

fn load_folders(c: &mut Client, ds: &Dataset) -> Res<()> {
    c.execute("INSERT INTO volumes VALUES ($1, $2)", &[&VOLUME, &0x0e0e_0e0ei64])?;
    let sink = c.copy_in("COPY folders FROM STDIN (FORMAT binary)")?;
    let types = [
        Type::INT8, Type::INT8, Type::BYTEA, Type::BYTEA, Type::INT8, Type::BYTEA, Type::BYTEA, Type::INT8, Type::INT8,
    ];
    let mut w = BinaryCopyInWriter::new(sink, &types);
    for (j, f) in ds.folders.iter().enumerate() {
        let id = j as i64 + 1;
        let parent = (f.parent != 0).then_some(f.parent as i64);
        let name = f.name.as_bytes();
        let key = gen::name_key(name);
        let path_key = ds.path_key(id as u32);
        let present = f.files as i64;
        let row: [&(dyn ToSql + Sync); 9] =
            [&id, &parent, &name, &key, &VOLUME, &f.path.as_bytes(), &path_key, &id, &present];
        w.write(&row)?;
    }
    w.finish()?;
    let n = ds.n as i64;
    c.execute("INSERT INTO counts VALUES (1, $1, $1, $1)", &[&n])?;
    Ok(())
}

/// Everything from the schema to the checkpoint, on a started server.
pub fn build(server: &Server, ds: &Dataset, k: usize, sessions: usize, workers: u32, gens: usize) -> Res<Vec<(String, f64)>> {
    let mut phases = Vec::new();
    let wall = Instant::now();
    let t = Instant::now();
    {
        let mut c = server.client()?;
        c.batch_execute(SCHEMA)?;
        load_folders(&mut c, ds)?;
    }
    phases.push(("schema and folders".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    let shard_of = ds.folder_ranges(k);
    let (tx, rx) = util::channels(k);
    std::thread::scope(|s| -> Res<()> {
        let handles: Vec<_> = rx
            .into_iter()
            .map(|rx| {
                let server = &server;
                s.spawn(move || -> Res<()> {
                    let mut cf = server.client()?;
                    let mut cl = server.client()?;
                    let mut wf = BinaryCopyInWriter::new(cf.copy_in("COPY files FROM STDIN (FORMAT binary)")?, &FILE_TYPES);
                    let mut wl = BinaryCopyInWriter::new(cl.copy_in("COPY links FROM STDIN (FORMAT binary)")?, &LINK_TYPES);
                    let (zero2, one2, zero4, one4, one8) = (0i16, 1i16, 0i32, 1i32, 1i64);
                    for recs in Ordered::new(rx) {
                        for r in &recs {
                            let (kind, ext) = (r.kind as i32, r.ext as i32);
                            let file: [&(dyn ToSql + Sync); 16] = [
                                &r.file_id, &VOLUME, &r.file_ref, &r.created, &kind, &r.size, &r.mtime, &zero2, &zero4,
                                &one2, &one8, &one8, &one4, &one2, &zero4, &zero2,
                            ];
                            wf.write(&file)?;
                            let (folder, key) = (r.folder as i64, gen::name_key(&r.name));
                            let link: [&(dyn ToSql + Sync); 12] = [
                                &r.file_id, &r.file_id, &folder, &folder, &r.name, &key, &ext, &r.size, &r.mtime,
                                &r.created, &zero2, &one8,
                            ];
                            wl.write(&link)?;
                        }
                    }
                    wf.finish()?;
                    wl.finish()?;
                    Ok(())
                })
            })
            .collect();
        util::feed(ds, &shard_of, gens, tx);
        for h in handles {
            h.join().unwrap()?;
        }
        Ok(())
    })?;
    phases.push(("load (binary COPY, unlogged)".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    std::thread::scope(|s| -> Res<()> {
        let hs: Vec<_> = ["files", "links"]
            .into_iter()
            .map(|table| {
                let server = &server;
                s.spawn(move || -> Res<()> {
                    server.client()?.batch_execute(&format!("ALTER TABLE {table} SET LOGGED"))?;
                    Ok(())
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap()?;
        }
        Ok(())
    })?;
    phases.push(("SET LOGGED".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    let queue = Mutex::new(INDEXES.iter());
    let timings = Mutex::new(Vec::new());
    std::thread::scope(|s| -> Res<()> {
        let hs: Vec<_> = (0..sessions)
            .map(|_| {
                let (server, queue, timings) = (&server, &queue, &timings);
                s.spawn(move || -> Res<()> {
                    let mut c = server.client()?;
                    c.batch_execute(&format!("SET max_parallel_maintenance_workers = {workers}"))?;
                    loop {
                        let Some((name, sql)) = queue.lock().unwrap().next() else { return Ok(()) };
                        let t = Instant::now();
                        c.batch_execute(sql)?;
                        timings.lock().unwrap().push((format!("  index {name}"), t.elapsed().as_secs_f64()));
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap()?;
        }
        Ok(())
    })?;
    phases.push((format!("indexes ({sessions} sessions, {workers} workers each)"), t.elapsed().as_secs_f64()));
    phases.extend(timings.into_inner().unwrap());
    let t = Instant::now();
    std::thread::scope(|s| -> Res<()> {
        let hs: Vec<_> = ["files", "links", "folders"]
            .into_iter()
            .map(|table| {
                let server = &server;
                s.spawn(move || -> Res<()> {
                    server.client()?.batch_execute(&format!("ANALYZE {table}"))?;
                    Ok(())
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap()?;
        }
        Ok(())
    })?;
    phases.push(("ANALYZE".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    server.client()?.batch_execute("CHECKPOINT")?;
    phases.push(("CHECKPOINT".into(), t.elapsed().as_secs_f64()));
    phases.push(("wall (schema to checkpoint)".into(), wall.elapsed().as_secs_f64()));
    Ok(phases)
}

/// P: the Postgres way. `links` is partitioned by merged folder (`mid`, the grid's key) and `files` by reference range
/// (`file_ref`, MFT order), `k` partitions each. Each partition is created, filled with COPY FREEZE and indexed by its
/// own session in one transaction: under wal_level=minimal none of it is WAL-logged, the rows are written frozen (no
/// later vacuum, the visibility map set for index-only scans), and nothing is rewritten. Each partition carries a CHECK
/// equal to its bounds, so ATTACH PARTITION skips the validation scan; its indexes are attached to the parent's
/// (`CREATE INDEX ON ONLY`). Columns are in alignment order. A unique index on a partitioned table must contain the
/// partition key, so the id indexes are per-partition unique and plain on the parent.
const PSCHEMA: &str = "
CREATE TABLE volumes(id bigint PRIMARY KEY, serial bigint NOT NULL UNIQUE);
CREATE TABLE folders(
    id bigint PRIMARY KEY, parent_id bigint, volume bigint NOT NULL, mid bigint NOT NULL, present bigint NOT NULL DEFAULT 0,
    name bytea NOT NULL, name_key bytea NOT NULL, path bytea NOT NULL, path_key bytea NOT NULL);
CREATE TABLE counts(id int PRIMARY KEY, files bigint NOT NULL, present bigint NOT NULL, pending bigint NOT NULL);
CREATE TABLE files(
    id bigint NOT NULL, volume bigint NOT NULL, file_ref bigint NOT NULL, created bigint, size bigint NOT NULL,
    mtime bigint NOT NULL, seq bigint NOT NULL, changed bigint NOT NULL, kind int NOT NULL, turns int NOT NULL,
    content_gen int NOT NULL, turns_queued int NOT NULL, missing smallint NOT NULL, pending smallint NOT NULL,
    unpaired smallint NOT NULL, borders_due smallint NOT NULL) PARTITION BY RANGE (file_ref);
CREATE TABLE links(
    id bigint NOT NULL, file_id bigint NOT NULL, folder_id bigint NOT NULL, mid bigint NOT NULL, size bigint NOT NULL,
    mtime bigint NOT NULL, created bigint, changed bigint NOT NULL, ext int, missing smallint NOT NULL,
    name bytea NOT NULL, name_key bytea NOT NULL) PARTITION BY RANGE (mid);
";

/// (parent index, its definition after `ON`, per-partition unique?) for each partitioned table.
const P_FILE_INDEXES: [(&str, &str, bool); 7] = [
    ("files_id", "(id)", false),
    ("files_identity", "(volume, file_ref)", true),
    ("files_seq", "(seq)", false),
    ("files_to_import", "(volume, (file_ref & 281474976710655)) WHERE missing = 0 AND pending = 1", false),
    ("files_present_order", "(volume, (file_ref & 281474976710655)) WHERE missing = 0", false),
    ("files_borders_due", "(volume, (file_ref & 281474976710655)) WHERE missing = 0 AND pending = 0 AND borders_due = 1", false),
    ("files_unpaired", "(id) WHERE unpaired = 1", false),
];
const P_LINK_INDEXES: [(&str, &str, bool); 5] = [
    ("links_id", "(id)", false),
    ("links_mn", "(mid, missing, name_key)", false),
    ("links_fm", "(folder_id, mid, missing)", false),
    ("links_name", "(folder_id, name)", false),
    ("links_file", "(file_id, missing)", false),
];

const P_FILE_TYPES: [Type; 16] = [
    Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT4, Type::INT4,
    Type::INT4, Type::INT4, Type::INT2, Type::INT2, Type::INT2, Type::INT2,
];
const P_LINK_TYPES: [Type; 12] = [
    Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT4, Type::INT2,
    Type::BYTEA, Type::BYTEA,
];

fn bound(v: Option<i64>) -> String {
    v.map_or("MAXVALUE".into(), |x| x.to_string())
}

/// One partition, in one transaction: create (with its CHECK), COPY FREEZE the rows `fill` writes, build its indexes.
fn partition<F>(
    c: &mut Client,
    table: &str,
    key: &str,
    p: usize,
    (lo, hi): (i64, Option<i64>),
    types: &[Type],
    indexes: &[(&str, &str, bool)],
    mem_mb: u64,
    fill: F,
) -> Res<Vec<(String, f64)>>
where
    F: FnOnce(&mut BinaryCopyInWriter) -> Res<()>,
{
    let mut times = Vec::new();
    let name = format!("{table}_p{p:02}");
    let check = match hi {
        Some(h) => format!("CHECK ({key} >= {lo} AND {key} < {h})"),
        None => format!("CHECK ({key} >= {lo})"),
    };
    let mut tx = c.transaction()?;
    tx.batch_execute(&format!(
        "SET LOCAL maintenance_work_mem = '{mem_mb}MB'; SET LOCAL max_parallel_maintenance_workers = 0;
         CREATE TABLE {name} (LIKE {table}, {check});"
    ))?;
    let t = Instant::now();
    {
        let sink = tx.copy_in(&format!("COPY {name} FROM STDIN (FORMAT binary, FREEZE)"))?;
        let mut w = BinaryCopyInWriter::new(sink, types);
        fill(&mut w)?;
        w.finish()?;
    }
    times.push((format!("{name} copy"), t.elapsed().as_secs_f64()));
    for (idx, def, unique) in indexes {
        let t = Instant::now();
        let u = if *unique { "UNIQUE " } else { "" };
        let (cols, pred) = match def.find(" WHERE ") {
            Some(i) => (&def[..i], &def[i..]),
            None => (*def, ""),
        };
        tx.batch_execute(&format!("CREATE {u}INDEX {name}_{idx} ON {name} {cols}{pred}"))?;
        times.push((format!("{name} {idx}"), t.elapsed().as_secs_f64()));
    }
    tx.commit()?;
    Ok(times)
}

pub fn build_partitioned(server: &Server, ds: &Dataset, k: usize, gens: usize) -> Res<Vec<(String, f64)>> {
    let mut phases = Vec::new();
    let wall = Instant::now();
    let t = Instant::now();
    {
        let mut c = server.client()?;
        c.batch_execute(PSCHEMA)?;
        c.execute("INSERT INTO volumes VALUES ($1, $2)", &[&VOLUME, &0x0e0e_0e0ei64])?;
        let mut tx = c.transaction()?;
        tx.batch_execute("TRUNCATE folders")?;
        {
            let sink = tx.copy_in("COPY folders FROM STDIN (FORMAT binary, FREEZE)")?;
            let types = [
                Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::INT8, Type::BYTEA, Type::BYTEA, Type::BYTEA,
                Type::BYTEA,
            ];
            let mut w = BinaryCopyInWriter::new(sink, &types);
            for (j, f) in ds.folders.iter().enumerate() {
                let id = j as i64 + 1;
                let parent = (f.parent != 0).then_some(f.parent as i64);
                let name = f.name.as_bytes();
                let (key, path_key, present) = (gen::name_key(name), ds.path_key(id as u32), f.files as i64);
                let row: [&(dyn ToSql + Sync); 9] =
                    [&id, &parent, &VOLUME, &id, &present, &name, &key, &f.path.as_bytes(), &path_key];
                w.write(&row)?;
            }
            w.finish()?;
        }
        tx.batch_execute(
            "CREATE UNIQUE INDEX folders_path_key ON folders(path_key);
             CREATE UNIQUE INDEX folders_child ON folders(parent_id, name_key);",
        )?;
        let n = ds.n as i64;
        tx.execute("INSERT INTO counts VALUES (1, $1, $1, $1)", &[&n])?;
        tx.commit()?;
    }
    phases.push(("schema and folders".into(), t.elapsed().as_secs_f64()));
    // Both tables' partitions at once: k sessions on files (MFT ranges), k on links (folder ranges).
    // PG_MEM_MB overrides the per-session sort memory (default 12 GiB split over the 2k sessions).
    let mem_mb = std::env::var("PG_MEM_MB")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or((12 * u64::GIB / (2 * k as u64) / u64::MIB).clamp(256, 2048));
    println!("  maintenance_work_mem per session: {mem_mb} MB");
    let file_bounds: Vec<(u64, u64)> = (0..k).map(|p| (ds.n * p as u64 / k as u64, ds.n * (p as u64 + 1) / k as u64)).collect();
    let shard_of = ds.folder_ranges(k);
    let mut starts: Vec<(usize, i64)> = Vec::new();
    for id in 1..=ds.folder_count() {
        let s = shard_of[id as usize] as usize;
        if starts.last().map(|&(ls, _)| ls) != Some(s) {
            starts.push((s, id as i64));
        }
    }
    let link_bounds: Vec<Option<(i64, Option<i64>)>> = (0..k)
        .map(|s| {
            let i = starts.iter().position(|&(ss, _)| ss == s)?;
            let lo = if i == 0 { 1 } else { starts[i].1 };
            Some((lo, starts.get(i + 1).map(|&(_, id)| id)))
        })
        .collect();
    let t = Instant::now();
    let times = Mutex::new(Vec::new());
    let (tx, rx) = util::channels(k);
    std::thread::scope(|s| -> Res<()> {
        let mut hs = Vec::new();
        for (p, &(a, b)) in file_bounds.iter().enumerate() {
            let (times, server) = (&times, server);
            hs.push(s.spawn(move || -> Res<()> {
                let mut c = server.client()?;
                let lo = if p == 0 { i64::MIN } else { gen::file_ref(a) };
                let hi = (p + 1 < k).then(|| gen::file_ref(b));
                let tt = partition(&mut c, "files", "file_ref", p, (lo, hi), &P_FILE_TYPES, &P_FILE_INDEXES, mem_mb, |w| {
                    let (zero2, one2, zero4, one4, one8) = (0i16, 1i16, 0i32, 1i32, 1i64);
                    crate::bucket::slices(ds, a, b, |recs| {
                        for r in recs {
                            let kind = r.kind as i32;
                            let row: [&(dyn ToSql + Sync); 16] = [
                                &r.file_id, &VOLUME, &r.file_ref, &r.created, &r.size, &r.mtime, &one8, &one8, &kind,
                                &zero4, &one4, &zero4, &zero2, &one2, &one2, &zero2,
                            ];
                            w.write(&row)?;
                        }
                        Ok(())
                    })
                })?;
                times.lock().unwrap().extend(tt);
                Ok(())
            }));
        }
        for (p, rx) in rx.into_iter().enumerate() {
            let (times, server, bounds) = (&times, server, link_bounds[p]);
            hs.push(s.spawn(move || -> Res<()> {
                let recs = Ordered::new(rx);
                let Some(bounds) = bounds else {
                    for v in recs {
                        assert!(v.is_empty(), "rows for a shard with no folders");
                    }
                    return Ok(());
                };
                let mut c = server.client()?;
                let tt = partition(&mut c, "links", "mid", p, bounds, &P_LINK_TYPES, &P_LINK_INDEXES, mem_mb, |w| {
                    let (zero2, one8) = (0i16, 1i64);
                    for v in recs {
                        for r in &v {
                            let (folder, ext, key) = (r.folder as i64, r.ext as i32, gen::name_key(&r.name));
                            let row: [&(dyn ToSql + Sync); 12] = [
                                &r.file_id, &r.file_id, &folder, &folder, &r.size, &r.mtime, &r.created, &one8, &ext,
                                &zero2, &r.name, &key,
                            ];
                            w.write(&row)?;
                        }
                    }
                    Ok(())
                })?;
                times.lock().unwrap().extend(tt);
                Ok(())
            }));
        }
        util::feed(ds, &shard_of, gens, tx);
        for h in hs {
            h.join().unwrap()?;
        }
        Ok(())
    })?;
    phases.push((format!("partitions: create, COPY FREEZE, index ({} sessions)", 2 * k), t.elapsed().as_secs_f64()));
    let mut times = times.into_inner().unwrap();
    let sum = |what: &str| -> f64 { times.iter().filter(|(n, _)| n.ends_with(what)).map(|(_, x)| x).sum() };
    let mut summary: Vec<(String, f64)> = ["copy"]
        .iter()
        .chain(P_FILE_INDEXES.iter().map(|(n, _, _)| n))
        .chain(P_LINK_INDEXES.iter().map(|(n, _, _)| n))
        .map(|w| (format!("  sum over partitions: {w}"), sum(&format!(" {w}"))))
        .collect();
    phases.append(&mut summary);
    times.clear();
    let t = Instant::now();
    {
        let mut c = server.client()?;
        let mut tx = c.transaction()?;
        for (table, key, indexes, bounds) in [
            ("files", "file_ref", &P_FILE_INDEXES[..], (0..k).map(|p| {
                let (a, b) = file_bounds[p];
                Some((if p == 0 { i64::MIN } else { gen::file_ref(a) }, (p + 1 < k).then(|| gen::file_ref(b))))
            }).collect::<Vec<_>>()),
            ("links", "mid", &P_LINK_INDEXES[..], link_bounds.clone()),
        ] {
            let _ = key;
            // A partition's unique index attaches only to a unique parent index, which must contain the partition key.
            for (idx, def, unique) in indexes {
                let (cols, pred) = match def.find(" WHERE ") {
                    Some(i) => (&def[..i], &def[i..]),
                    None => (*def, ""),
                };
                let u = if *unique { "UNIQUE " } else { "" };
                tx.batch_execute(&format!("CREATE {u}INDEX {idx} ON ONLY {table} {cols}{pred}"))?;
            }
            for (p, b) in bounds.iter().enumerate() {
                let Some((lo, hi)) = b else { continue };
                let name = format!("{table}_p{p:02}");
                let from = if *lo == i64::MIN { "MINVALUE".to_string() } else { lo.to_string() };
                // ATTACH PARTITION attaches the partition's matching indexes to the parent's; one that did not match
                // would be built here instead (checked below).
                tx.batch_execute(&format!(
                    "ALTER TABLE {table} ATTACH PARTITION {name} FOR VALUES FROM ({from}) TO ({})",
                    bound(*hi)
                ))?;
                let n: i64 = tx
                    .query_one("SELECT count(*) FROM pg_index WHERE indrelid = to_regclass($1)", &[&name])?
                    .get(0);
                assert_eq!(n as usize, indexes.len(), "{name} gained an index at attach");
            }
            let invalid: i64 = tx
                .query_one(
                    "SELECT count(*) FROM pg_index WHERE indrelid = to_regclass($1) AND NOT indisvalid",
                    &[&table],
                )?
                .get(0);
            assert_eq!(invalid, 0, "{table} has parent indexes not attached everywhere");
        }
        tx.commit()?;
    }
    phases.push(("attach partitions and indexes".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    std::thread::scope(|s| -> Res<()> {
        let hs: Vec<_> = ["files", "links", "folders"]
            .into_iter()
            .map(|table| s.spawn(move || -> Res<()> { Ok(server.client()?.batch_execute(&format!("ANALYZE {table}"))?) }))
            .collect();
        for h in hs {
            h.join().unwrap()?;
        }
        Ok(())
    })?;
    phases.push(("ANALYZE".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    server.client()?.batch_execute("CHECKPOINT")?;
    phases.push(("CHECKPOINT".into(), t.elapsed().as_secs_f64()));
    phases.push(("wall (schema to checkpoint)".into(), wall.elapsed().as_secs_f64()));
    Ok(phases)
}

/// The same three reads as the SQLite variants, through one client connection (each a round trip to the server).
pub fn read_back(server: &Server, ds: &Dataset) -> Res<Vec<(String, f64)>> {
    let mut c = server.client()?;
    let mut out = Vec::new();
    let refs = util::sample(ds.n, 2_000, 1);
    let st = c.prepare(
        "SELECT f.id FROM files f JOIN links l ON l.file_id = f.id WHERE f.volume = $1 AND f.file_ref = $2 LIMIT 1",
    )?;
    let t = Instant::now();
    for &i in &refs {
        let rows = c.query(&st, &[&VOLUME, &gen::file_ref(i)])?;
        assert_eq!(rows.len(), 1, "every sampled reference is found");
    }
    out.push(("r1 file by reference (us)".into(), t.elapsed().as_secs_f64() * 1e6 / refs.len() as f64));
    let mut big: Vec<u32> = (2..=ds.folder_count()).collect();
    big.sort_by_key(|&id| std::cmp::Reverse(ds.folders[id as usize - 1].files));
    let pages: Vec<u32> = big
        .iter()
        .take(50)
        .copied()
        .chain(util::sample(ds.folder_count() as u64 - 1, 50, 2).into_iter().map(|x| x as u32 + 2))
        .collect();
    let st = c.prepare("SELECT name FROM links WHERE mid = $1 AND missing = 0 ORDER BY name_key LIMIT 200")?;
    let t = Instant::now();
    for &id in &pages {
        let rows = c.query(&st, &[&(id as i64)])?;
        assert_eq!(rows.len() as u64, ds.folders[id as usize - 1].files.min(200));
    }
    out.push(("r2 page of 200 names (us)".into(), t.elapsed().as_secs_f64() * 1e6 / pages.len() as f64));
    let folders: Vec<u32> =
        util::sample(ds.folder_count() as u64 - 1, 1_000, 3).into_iter().map(|x| x as u32 + 2).collect();
    let st = c.prepare("SELECT count(*) FROM links WHERE folder_id = $1 AND mid = $1 AND missing = 0")?;
    let t = Instant::now();
    let mut links = 0u64;
    for &id in &folders {
        let n: i64 = c.query_one(&st, &[&(id as i64)])?.get(0);
        assert_eq!(n as u64, ds.folders[id as usize - 1].files);
        links += n as u64;
    }
    out.push(("r3 folder count (us)".into(), t.elapsed().as_secs_f64() * 1e6 / folders.len() as f64));
    out.push(("r3 links counted".into(), links as f64));
    let total: i64 = c.query_one("SELECT count(*) FROM links", &[])?.get(0);
    assert_eq!(total as u64, ds.n, "every record is a link");
    for (what, sql) in [
        ("plan r1", "EXPLAIN SELECT f.id FROM files f JOIN links l ON l.file_id = f.id WHERE f.volume = 1 AND f.file_ref = 281474976710720 LIMIT 1"),
        ("plan r2", "EXPLAIN SELECT name FROM links WHERE mid = 5 AND missing = 0 ORDER BY name_key LIMIT 200"),
        ("plan r3", "EXPLAIN SELECT count(*) FROM links WHERE folder_id = 5 AND mid = 5 AND missing = 0"),
    ] {
        let plan: Vec<String> = c.query(sql, &[])?.iter().map(|r| r.get::<_, String>(0)).collect();
        println!("  {what}: {}", plan.join(" | "));
    }
    Ok(out)
}
