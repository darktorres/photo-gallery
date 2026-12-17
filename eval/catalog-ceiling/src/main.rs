//! ceiling <variant> <records> <dir> [k]
//!   a           one SQLite file, bulk-built
//!   b <k>       k SQLite shard files, bulk-built at once
//!   c <k>       RocksDB, SSTs built on k threads and ingested
//!   d <k>       codec segments on k threads
//!   e <k>       one SQLite file, k writers through the multiwriter VFS
//!   s <k>       one SQLite file, k writers on stock SQLite (BEGIN IMMEDIATE)
//!   gen         the generator alone (its cost, on 12 threads)
//!   f <k>       Postgres, one table each, k COPY workers (PG_SESSIONS index sessions x PG_WORKERS workers)
//!   p <k>       Postgres, partitioned, k partitions per table built at once
//!   t           A tuned: sort temp files on the data disk, 8 sort threads, >= 512 MiB sort memory, stored name key
//!   u <k>       B tuned the same way, k shards
//!   r <k>       one SQLite file, indexes filled by k parallel REINDEX sessions through the multiwriter VFS
//!   w <k>       the links_name page writer on k threads, against SQLite's CREATE INDEX on the same file
//! The directory must not exist. Prints the wall and CPU time, peak private bytes, size on disk, phases and read-back.

mod bucket;
mod gen;
mod pg;
mod rocks;
mod seg;
mod sqlite;
mod sqlx;
mod util;

use std::path::PathBuf;
use std::time::Instant;

use pg_model::bytes::ByteUnits;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let variant = args[1].as_str();
    let n: u64 = args[2].replace('_', "").parse().expect("records");
    let dir = PathBuf::from(&args[3]);
    let k: usize = args.get(4).map(|s| s.parse().unwrap()).unwrap_or(1);
    assert!(!dir.exists(), "{} exists", dir.display());
    if variant == "f" || variant == "p" {
        return postgres_variant(variant, n, &dir, k);
    }
    if matches!(variant, "t" | "u" | "r" | "w") {
        // SQLite's sorter puts its temporary files where GetTempPath says, which reads TMP first.
        let tmp = dir.with_extension("tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        std::env::set_var("TMP", &tmp);
        std::env::set_var("TEMP", &tmp);
    }
    let t = Instant::now();
    let ds = gen::Dataset::new(n);
    let big = ds.folders.iter().map(|f| f.files).max().unwrap();
    println!(
        "dataset {n} records, {} folders (largest {big}), {} runs, built in {:.1}s",
        ds.folder_count(),
        ds.runs.len(),
        t.elapsed().as_secs_f64()
    );
    let (cpu0, t0) = (util::cpu_seconds(), Instant::now());
    let gens = 12;
    let (phases, retries, reader): (Vec<(String, f64)>, u64, Box<dyn Fn() -> Vec<(String, f64)>>) = match variant {
        "a" | "b" | "t" | "u" => {
            let shards = if matches!(variant, "a" | "t") { 1 } else { k };
            let tuned = matches!(variant, "t" | "u");
            let opts = if tuned { sqlite::TUNED } else { sqlite::PLAIN };
            let (paths, built) = sqlite::bulk(&dir, &ds, shards, gens, opts).unwrap();
            let phases = built.into_iter().enumerate().flat_map(|(s, b)| b.phases.into_iter().map(move |(p, x)| (format!("shard {s}: {p}"), x))).collect();
            let ds = &ds;
            (phases, 0, Box::new(move || sqlite::read_back(&paths, ds, tuned).unwrap()))
        }
        "r" => {
            let (path, phases) = sqlx::reindex(&dir, &ds, k).unwrap();
            let ds = &ds;
            (phases, 0, Box::new(move || {
                let mut out = sqlite::read_back(std::slice::from_ref(&path), ds, true).unwrap();
                out.push(("integrity_check, whole file (s)".into(), sqlx::integrity(&path, None).unwrap()));
                out
            }))
        }
        "w" => {
            let (path, phases) = sqlx::pagewriter(&dir, &ds, k).unwrap();
            let ds = &ds;
            (phases, 0, Box::new(move || {
                let mut out = sqlx::check_links_name(&path, ds).unwrap();
                out.push(("integrity_check(links) (s)".into(), sqlx::integrity(&path, Some("links")).unwrap()));
                out
            }))
        }
        "e" | "s" => {
            let (path, built) = sqlite::live(&dir, &ds, k, gens, variant == "e").unwrap();
            let ds = &ds;
            (built.phases, built.retries, Box::new(move || sqlite::read_back(std::slice::from_ref(&path), ds, false).unwrap()))
        }
        "c" => {
            let phases = rocks::build(&dir, &ds, k).unwrap();
            let (dir, ds) = (dir.clone(), &ds);
            (phases, 0, Box::new(move || rocks::read_back(&dir, ds).unwrap()))
        }
        "d" => {
            let phases = seg::build(&dir, &ds, k).unwrap();
            let (dir, ds) = (dir.clone(), &ds);
            (phases, 0, Box::new(move || seg::read_back(&dir, ds).unwrap()))
        }
        "gen" => {
            let shard_of = vec![0u32; ds.folders.len() + 1];
            let (tx, rx) = util::channels(1);
            let count = std::thread::scope(|s| {
                let h = s.spawn(move || util::Ordered::new(rx.into_iter().next().unwrap()).map(|v| v.len() as u64).sum::<u64>());
                util::feed(&ds, &shard_of, gens, tx);
                h.join().unwrap()
            });
            assert_eq!(count, n);
            (Vec::new(), 0, Box::new(Vec::new))
        }
        _ => panic!("unknown variant {variant}"),
    };
    let wall = t0.elapsed().as_secs_f64();
    let cpu = util::cpu_seconds() - cpu0;
    let peak = util::peak_private_mib();
    let bytes = util::dir_bytes(&dir);
    for (p, x) in &phases {
        println!("  phase {p:<40} {x:>9.1}s");
    }
    println!(
        "RESULT variant={variant} k={k} n={n} wall={wall:.1}s rate={:.0}/s cpu={cpu:.1}s cpu_per_rec={:.2}us peak={peak:.0}MiB disk={:.2}GiB bytes_per_rec={:.0} retries={retries}",
        n as f64 / wall,
        cpu * 1e6 / n as f64,
        bytes as f64 / f64::GIB,
        bytes as f64 / n as f64,
    );
    let t = Instant::now();
    for (what, x) in reader() {
        println!("  read {what:<32} {x:>10.1}");
    }
    println!("  read-back took {:.1}s", t.elapsed().as_secs_f64());
}

/// F: Postgres. `k` COPY workers; PG_SESSIONS index sessions (default 12) with PG_WORKERS parallel workers each
/// (default 1). CPU, peak memory and bytes written are the job's: this process, the server and its backends.
fn postgres_variant(variant: &str, n: u64, dir: &std::path::Path, k: usize) {
    let sessions: usize = std::env::var("PG_SESSIONS").ok().and_then(|s| s.parse().ok()).unwrap_or(12);
    let workers: u32 = std::env::var("PG_WORKERS").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let job = util::Job::enter();
    let ds = gen::Dataset::new(n);
    println!("dataset {n} records, {} folders; {k} COPY workers, {sessions} index sessions x {workers} workers", ds.folder_count());
    let t = Instant::now();
    let server = pg::Server::start(dir, workers).unwrap_or_else(|e| {
        eprintln!("start failed: {e}");
        std::process::exit(1)
    });
    println!("  initdb and start {:.1}s (not counted)", t.elapsed().as_secs_f64());
    let before = job.totals();
    let built = if variant == "p" {
        pg::build_partitioned(&server, &ds, k, 12)
    } else {
        pg::build(&server, &ds, k, sessions, workers, 12)
    };
    let phases = match built {
        Ok(r) => r,
        Err(e) => {
            eprintln!("build failed: {e}");
            let _ = server.stop();
            std::process::exit(1);
        }
    };
    let after = job.totals();
    let wall = phases.iter().find(|(p, _)| p.starts_with("wall")).unwrap().1;
    for (p, x) in &phases {
        println!("  phase {p:<48} {x:>9.1}s");
    }
    let data = dir.join("data");
    let (base, wal) = (util::dir_bytes(&data.join("base")), util::dir_bytes(&data.join("pg_wal")));
    let gib = |b: u64| b as f64 / f64::GIB;
    let cpu = after.cpu_s - before.cpu_s;
    println!(
        "RESULT variant={variant} k={k} sessions={sessions} workers={workers} n={n} wall={wall:.1}s rate={:.0}/s cpu={cpu:.1}s cpu_per_rec={:.2}us peak={:.0}MiB disk={:.2}GiB bytes_per_rec={:.0} wal={:.2}GiB written={:.1}GiB processes={}",
        n as f64 / wall,
        cpu * 1e6 / n as f64,
        after.peak_mib,
        gib(base),
        base as f64 / n as f64,
        gib(wal),
        after.written_gib - before.written_gib,
        after.processes - before.processes,
    );
    let t = Instant::now();
    match pg::read_back(&server, &ds) {
        Ok(reads) => {
            for (what, x) in reads {
                println!("  read {what:<32} {x:>10.1}");
            }
        }
        Err(e) => eprintln!("read-back failed: {e}"),
    }
    println!("  read-back took {:.1}s", t.elapsed().as_secs_f64());
    if let Err(e) = server.stop() {
        eprintln!("stop failed: {e}");
    }
}
