//! The first import of a large volume, measured (`docs/plans/FAST_FIRST_IMPORT_PLAN.md`, M1–M3):
//! `cargo run --release -p pg-bench --example first_import_probe -- <files> <run folder> [option...]`.
//!
//! The walk is the app's (`pg_scan::scan_with`), over a synthetic E:-shaped tree with no file system under it: about
//! one folder per 170 files, Pareto-sized, in a random tree; four naming styles; NTFS-style references whose record
//! numbers come in runs, each folder's files one run or (big folders and a fifth of the small ones) scattered pieces,
//! shuffled together, as on E:; and a half percent of the files with a second name in another folder (hard links).
//! The catalog is a new file in the run folder, prepared as the app prepares it, then opened as a lane opens it
//! (`Role::Lane`), so the walk writes through the lane's own settings. The run's log is the app's (`pg_log`), attached
//! to the run folder: `pg-driver log summary` and `log steps` on it give the walk's steps and statements.
//!
//! The library folder's scan is asked for before the walk (`Catalog::request_scan`), as the app asks for it, and its
//! request is done only when a complete walk ends (`resume` does it): so a walk cut short leaves what the app's would, a
//! request that the next start's preparation and walk continue the first import for (FAST_FIRST_IMPORT_PLAN R1, R6).
//!
//! Options, each a change from today's path:
//! - `cache=KIB`: the lane connection's page cache, in KiB (today 8,192). The walk raises it to at least
//!   `pg_scan::WALK_CACHE` for its run, so only a larger size changes the walk's.
//! - `drop=NAME,...`: these indexes are dropped before the walk and built after it, each timed with the WAL it wrote.
//!   `drop=links_mn` is the walk without the name index (M7): its expression calls `path_name_key` per new link, and no
//!   statement of a first import's walk reads it (the pairing's tiers that name it read fresh rows, which a settled first
//!   import has none of), so it needs no option of its own.
//! - `notrig`: the INSERT triggers on `files` and `links` are dropped for the walk (a reference: the catalog is left
//!   without their state) and put back after it.
//! - `droptrig=NAME,...`: these triggers alone are dropped for the walk and put back after it, as `notrig` does.
//! - `batch=N`: the walk writes a batch once it holds N entries (today 10,000; `pg_scan::scan_with_batch`).
//! - `ceiling=MB`: the WAL ceiling the walk's batches hold (today 512; `pg_catalog::fixture::set_wal_ceiling`). One the
//!   walk never reaches measures it without its checkpoints (the WAL then grows to the catalog's size).
//! - `rebuild`: after the walk, every index on `files` and `links` is dropped and built again, one at a time, each timed
//!   with the WAL it wrote; then the set-based recomputes a bulk load would need are timed.
//! - `nodefer`: the walk keeps its indexes live (V2 off): one file row on another volume, with no link, is written
//!   before it, so the catalog is not empty and the walk sets nothing aside. Its pairing is still settled: the root
//!   holds no link.
//!
//! The WAL file's size is sampled every 200 ms during the walk; its peak is reported (`WAL peak`). The process's CPU
//! time and its I/O counters (bytes and operations read and written) are read as the walk begins and ends, and
//! reported for the walk (`PROC`): the walk's index builds included, as they end it.
//!
//! - `rescan=PCT`: the first import walks the tree less PCT percent of its files; the timed walk is then the rescan
//!   of the full tree, which finds them new.
//! - `second=N`: after the walk, a second library folder (another volume) of N files is imported into that catalog.
//! - `pairq`: after everything, the pairing's page query is timed in today's shape and in a join shape.
//! - `abort=walk:S` or `abort=build:S`: the process ends itself as a crash would, S seconds into the walk or into the
//!   builds after it (M5).
//! - `stop=walk:S`: the walk is stopped through its control S seconds in, as the app's close stops it: it commits what it
//!   has, makes none of the indexes it set aside (they stay owed, R6), and the probe ends.
//!
//! `first_import_probe resume <files> <run folder>` then opens that catalog as the app does at startup (after `abort=`,
//! a crash; after `stop=`, a clean stop), checks it, says what it holds and what is owed, and walks the same tree again,
//! each timed: the continued first import (R1), which takes the owed indexes over and makes them at its end.
//!
//! `first_import_probe add <files> <run folder> [file.sql]` imports a second library folder into the catalog an earlier run
//! left, with that file's statements run around the import (`add` says how).
//!
//! The run folder must not exist (except for `resume` and `add`). Nothing outside it is written.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use pg_catalog::{Catalog, Role, Versions};
use pg_jobs::control::Control;
use pg_model::bytes::ByteUnits;
use pg_model::containers::MapExt as _;
use pg_model::location::Location;
use pg_model::name::Name;
use pg_model::num::{count_u64, f64_to_u64, signed, size};
use pg_model::rules::{Path as RulePath, PathRules};
use pg_platform::names::units_of;
use pg_platform::native::Unit;
use pg_scan::fake::{TreeEntry, TreeListing};
use pg_testrng::Rng;

/// The probe's result: any error of the crates it uses.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const RULES: PathRules = PathRules::Windows;
const VOLUME: u64 = 1;
/// Files per folder, on average (E:'s 100M files in about 590k folders).
const PER_FOLDER: u64 = 170;
/// One file in this many has a second name in another folder.
const HARD_LINK_EVERY: u64 = 200;

/// When the probe ends itself as a crash would (`abort=PHASE:SECONDS`, M5): `std::process::abort`, which on Windows ends
/// the process at once (no destructor, no SQLite close), so the catalog is left as a power cut or a kill leaves it.
#[derive(Clone, Copy, PartialEq)]
enum Abort {
    Walk(u64),
    Build(u64),
}

fn abort_in(seconds: u64) {
    // Never joined: the thread ends the process, or the process ends before its time.
    drop(std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(seconds));
        // The marker is for the run's parent, which reads stdout. There is no one to return a failed write to, and
        // `eprintln!` could panic before the abort.
        if let Err(e) = writeln!(std::io::stdout(), "ABORT now") {
            pg_platform::diag::failure("probe_abort_marker", &e.to_string());
        }
        std::process::abort();
    }));
}

/// Stops the walk of `ctl` after `limit`, as the app's close does, and says so. A walk that ends before that drops the
/// sender of `walk_over`, which ends this wait: nothing is stopped then.
fn stop_after(limit: Duration, walk_over: &Receiver<()>, ctl: &Control) -> std::io::Result<()> {
    match walk_over.recv_timeout(limit) {
        Err(RecvTimeoutError::Timeout) => {}
        Ok(()) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
    }
    // The marker is for the run's parent, which reads stdout. The walk is stopped whether or not it could be written.
    let said = writeln!(std::io::stdout(), "STOP now");
    ctl.request_stop();
    said
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let usage = "usage: first_import_probe <files> <run folder> [cache=KIB] [drop=NAME,...] [notrig] \
                 [droptrig=NAME,...] [nodefer] [batch=N] [ceiling=MB] [rebuild] \
                 [abort=walk:S|build:S] [stop=walk:S]\n       first_import_probe resume <files> <run folder>";
    if args.get(1).map(String::as_str) == Some("resume") {
        let files: u64 = args.get(2).ok_or(usage)?.replace('_', "").parse()?;
        let dir = PathBuf::from(args.get(3).ok_or(usage)?);
        pg_log::pipeline::install("first_import_probe", pg_log::pipeline::Attach::Now);
        pg_log::pipeline::attach(&dir)?;
        let outcome = resume(files, &dir);
        pg_log::pipeline::shutdown();
        return outcome;
    }
    if args.get(1).map(String::as_str) == Some("add") {
        let files: u64 = args.get(2).ok_or(usage)?.replace('_', "").parse()?;
        let sql = args.get(4).map_or(Ok(String::new()), std::fs::read_to_string)?;
        return add(files, &PathBuf::from(args.get(3).ok_or(usage)?), &sql);
    }
    let files: u64 = args.get(1).ok_or(usage)?.replace('_', "").parse()?;
    let dir = PathBuf::from(args.get(2).ok_or(usage)?);
    let mut opts = Opts::default();
    for option in args.iter().skip(3) {
        match option.split_once('=') {
            Some(("cache", kib)) => opts.cache = Some(kib.parse::<u64>()? * u64::KIB),
            Some(("drop", names)) => opts.drop.extend(names.split(',').map(str::to_string)),
            Some(("droptrig", names)) => opts.drop_triggers.extend(names.split(',').map(str::to_string)),
            Some(("batch", n)) => opts.batch = Some(n.replace('_', "").parse()?),
            Some(("ceiling", mb)) => {
                let mb: u64 = mb.parse()?;
                opts.ceiling_mb = Some(mb);
                pg_catalog::fixture::set_wal_ceiling(mb.saturating_mul(u64::MIB));
            }
            Some(("rescan", pct)) => opts.rescan_pct = Some(pct.parse()?),
            Some(("second", n)) => opts.second = Some(n.replace('_', "").parse()?),
            Some(("abort", at)) => {
                opts.abort = Some(match at.split_once(':') {
                    Some(("walk", s)) => Abort::Walk(s.parse()?),
                    Some(("build", s)) => Abort::Build(s.parse()?),
                    _ => return Err(format!("{option}: unknown abort\n{usage}").into()),
                });
            }
            Some(("stop", at)) => {
                opts.stop_walk = Some(match at.split_once(':') {
                    Some(("walk", s)) => s.parse()?,
                    _ => return Err(format!("{option}: unknown stop\n{usage}").into()),
                });
            }
            None if option == "notrig" => opts.notrig = true,
            None if option == "rebuild" => opts.rebuild = true,
            None if option == "pairq" => opts.pairq = true,
            None if option == "nodefer" => opts.nodefer = true,
            _ => return Err(format!("{option}: unknown option\n{usage}").into()),
        }
    }
    if dir.exists() {
        return Err(format!("{} exists", dir.display()).into());
    }
    std::fs::create_dir_all(&dir)?;
    pg_log::pipeline::install("first_import_probe", pg_log::pipeline::Attach::Now);
    pg_log::pipeline::attach(&dir)?;
    let outcome = run(files, &dir, &opts);
    pg_log::pipeline::shutdown();
    outcome
}

/// `add <files> <run folder> [file.sql]`: a second library folder of `files` files imported into the catalog an earlier
/// run left in the folder, with that file's statements run around the import: those above its line `-- import` before it,
/// those below after it. One statement a line, each timed. `@pass` before a statement runs it for every 10,000 link ids
/// the import made (`?1` up to and without `?2`), a transaction each, as a background pass would.
fn add(files: u64, dir: &Path, sql: &str) -> Result<()> {
    let path = dir.join("catalog.sqlite");
    let root = RULES.parse(r"F:\library").ok_or("the root does not parse")?;
    let location = Location::new(VOLUME + 1, root.parts.clone());
    let (mut tree, _, names) = generate(&root, files, VOLUME + 1, 0)?;
    // Opened before the statements: its open checks the schema.
    let mut catalog = Catalog::open(&path, RULES, Role::Lane)?;
    if !catalog.add_root(&location)? {
        return Err("the root was already in the library".into());
    }
    let raw = pg_catalog::fixture::open_raw(&path, RULES)?;
    let last = || -> Result<i64> { Ok(raw.query_row("SELECT coalesce(max(id), 0) FROM links", [], |r| r.get(0))?) };
    let checkpoint = || -> Result<()> {
        raw.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    };
    let fold = || -> Result<f64> {
        let t = Instant::now();
        checkpoint()?;
        Ok(t.elapsed().as_secs_f64())
    };
    let before = last()?;
    let run = |line: &str| -> Result<()> {
        let t = Instant::now();
        let passed = line.strip_prefix("@pass ");
        let mut rows = 0;
        if let Some(statement) = passed {
            let mut stmt = raw.prepare(statement)?;
            let (mut from, to) = (before + 1, last()? + 1);
            while from < to {
                let until = (from + 10_000).min(to);
                raw.execute_batch("BEGIN IMMEDIATE")?;
                rows += stmt.execute([from, until])?;
                raw.execute_batch("COMMIT")?;
                from = until;
            }
        } else {
            raw.execute_batch(line)?;
        }
        let took = t.elapsed().as_secs_f64();
        let folded = fold()?;
        let text: String = line.chars().take(90).collect();
        let each = if passed.is_some() {
            format!(" ({:.1} us a photo, {rows} rows)", (took + folded) * 1e6 / size(u64::try_from(last()? - before)?))
        } else {
            String::new()
        };
        say(format!(
            "  {took:6.1} s + {folded:4.1} s folding the log{each}: {text}; catalog {} MB",
            mb(file_len(&path))
        ))
    };
    let (first, then) = sql.split_once("-- import").unwrap_or((sql, ""));
    for line in first.lines().filter(|l| !l.trim().is_empty()) {
        run(line)?;
    }
    checkpoint()?;
    let t = Instant::now();
    let stats = pg_scan::scan_with(&mut catalog, &location, &root, &Control::new(), &mut tree)?;
    let walk = t.elapsed().as_secs_f64();
    let folded = fold()?;
    say(format!(
        "ADDED {} of {names} names, complete {}: {walk:.1} s + {folded:.1} s folding the log, {:.0} files/s, {:.1} us a file; catalog {} MB",
        stats.files,
        stats.complete,
        size(stats.files) / walk,
        (walk + folded) * 1e6 / size(stats.files),
        mb(file_len(&path))
    ))?;
    for line in then.lines().filter(|l| !l.trim().is_empty()) {
        run(line)?;
    }
    Ok(())
}

/// After a crash (M5): the catalog opened again as the app opens it at startup (`Catalog::prepare`, timed: the WAL's
/// recovery, and whatever the preparation decides about what it finds), its integrity check (timed), what it holds, and
/// the same walk run again over it (timed), as the next scan would.
fn resume(files: u64, dir: &Path) -> Result<()> {
    let path = dir.join("catalog.sqlite");
    let root = RULES.parse(r"E:\library").ok_or("the root does not parse")?;
    let location = Location::new(VOLUME, root.parts.clone());
    say(format!("before: catalog {} MB, WAL {} MB", mb(file_len(&path)), mb(file_len(&wal_of(&path)))))?;
    let t = Instant::now();
    let prepared = Catalog::prepare(&path, Versions::current(), RULES);
    say(format!(
        "RESUME prepare: {:.2} s, {}",
        t.elapsed().as_secs_f64(),
        match &prepared {
            Ok(_) => "ok".to_string(),
            Err(e) => format!("error {e:?}"),
        }
    ))?;
    drop_conn(prepared?);
    let raw = pg_catalog::fixture::open_raw(&path, RULES)?;
    let t = Instant::now();
    let verdict: String = raw.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    say(format!("RESUME integrity_check: {:.2} s, {verdict}", t.elapsed().as_secs_f64()))?;
    let (files_now, links_now): (i64, i64) =
        raw.query_row("SELECT (SELECT count(*) FROM files), (SELECT count(*) FROM links)", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let (objects, owed, asked): (i64, i64, i64) = raw.query_row(
        "SELECT (SELECT count(*) FROM sqlite_schema WHERE tbl_name IN ('files', 'links') AND type IN ('index', 'trigger')
                 AND sql IS NOT NULL),
                (SELECT count(*) FROM deferred_ddl),
                (SELECT count(*) FROM scan_requests)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    say(format!(
        "RESUME holds {files_now} files, {links_now} links; {objects} indexes and triggers on files and links; \
         {owed} owed; {asked} scans asked for"
    ))?;
    drop_conn(raw);
    let (mut tree, _, _) = generate(&root, files, VOLUME, 0)?;
    let mut catalog = Catalog::open(&path, RULES, Role::Lane)?;
    // The crashed walk's lease is held until it is `SCAN_LEASE_SECS` without a heartbeat: until then the walk is
    // refused as busy, and the app's lane would try again later. The wait is timed apart.
    let t = Instant::now();
    let stats = loop {
        match pg_scan::scan_with(&mut catalog, &location, &root, &Control::new(), &mut tree) {
            Err(e) if format!("{e:?}").contains("Busy") => std::thread::sleep(Duration::from_secs(2)),
            other => break other?,
        }
    };
    let total = t.elapsed().as_secs_f64();
    say(format!(
        "RESUME walk again: {total:.1} s from the first try (the dead walk's lease lasts {} s); {} files, {} changed, complete {}",
        pg_catalog::SCAN_LEASE_SECS,
        stats.files,
        stats.changed,
        stats.complete
    ))?;
    if stats.complete {
        // As the app's lane does once a complete walk of the library folder ends.
        catalog.finish_scan_request(&location)?;
    }
    drop_conn(catalog);
    // After that walk: the indexes the cut-short first import left owed are back (the walk took them over as it began,
    // once the dead walk's lease had expired, and made them at its end), and none is owed.
    let raw = pg_catalog::fixture::open_raw(&path, RULES)?;
    let (objects, owed): (i64, i64) = raw.query_row(
        "SELECT (SELECT count(*) FROM sqlite_schema WHERE tbl_name IN ('files', 'links') AND type IN ('index', 'trigger')
                 AND sql IS NOT NULL),
                (SELECT count(*) FROM deferred_ddl)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    say(format!("RESUME after the walk: {objects} indexes and triggers on files and links; {owed} owed"))?;
    Ok(())
}

fn say(line: String) -> Result<()> {
    writeln!(std::io::stdout(), "{line}")?;
    Ok(())
}

/// The probe's options (the module doc lists them).
#[derive(Default)]
struct Opts {
    /// The lane connection's page cache, in bytes.
    cache: Option<u64>,
    drop: Vec<String>,
    notrig: bool,
    rebuild: bool,
    abort: Option<Abort>,
    /// `stop=walk:S`: the walk stopped through its control S seconds in.
    stop_walk: Option<u64>,
    rescan_pct: Option<u64>,
    second: Option<u64>,
    pairq: bool,
    nodefer: bool,
    drop_triggers: Vec<String>,
    batch: Option<usize>,
    ceiling_mb: Option<u64>,
}

fn run(files: u64, dir: &Path, opts: &Opts) -> Result<()> {
    let (cache, drop, notrig, rebuild, abort) = (opts.cache, &opts.drop[..], opts.notrig, opts.rebuild, opts.abort);
    let path = dir.join("catalog.sqlite");
    let root = RULES.parse(r"E:\library").ok_or("the root does not parse")?;
    let location = Location::new(VOLUME, root.parts.clone());
    {
        let catalog = Catalog::prepare(&path, Versions::current(), RULES)?;
        if !catalog.add_root(&location)? {
            return Err("the root was already in the library".into());
        }
        // Asked for as the app asks for it: kept until a complete walk ends (`resume` ends it).
        catalog.request_scan(&location)?;
    }
    if let Some(pct) = opts.rescan_pct {
        // The first import, of the tree less `pct` percent of its files; the timed walk below is the rescan that finds them.
        let (mut first, _, names) = generate(&root, files, VOLUME, pct)?;
        let mut catalog = Catalog::open(&path, RULES, Role::Lane)?;
        if let Some(cache) = cache {
            catalog.set_cache_size(cache)?;
        }
        let t = Instant::now();
        let stats = pg_scan::scan_with(&mut catalog, &location, &root, &Control::new(), &mut first)?;
        say(format!(
            "FIRST walk (the tree less {pct}% of its files): {:.1} s; {} of {names} names",
            t.elapsed().as_secs_f64(),
            stats.files
        ))?;
    }
    let t = Instant::now();
    let (mut tree, folders, links) = generate(&root, files, VOLUME, 0)?;
    say(format!(
        "tree: {files} files, {links} names, {folders} folders, made in {:.1} s (not counted)",
        t.elapsed().as_secs_f64()
    ))?;

    // The lane's catalog is opened first: its open checks the schema and would refuse a dropped object as drift (the
    // plan's first binding fact). Nothing on the walk's path opens it again with the check: its readers open read-only.
    let mut catalog = Catalog::open(&path, RULES, Role::Lane)?;
    if let Some(cache) = cache {
        catalog.set_cache_size(cache)?;
    }
    // What the walk runs without: these objects' DDL, kept to put them back.
    let raw = pg_catalog::fixture::open_raw(&path, RULES)?;
    let mut held: Vec<(String, String)> = Vec::new();
    for name in drop {
        let sql: String =
            raw.query_row("SELECT sql FROM sqlite_schema WHERE type = 'index' AND name = ?1", [name], |r| r.get(0))?;
        held.push((name.clone(), sql));
    }
    for name in &opts.drop_triggers {
        let sql: String =
            raw.query_row("SELECT sql FROM sqlite_schema WHERE type = 'trigger' AND name = ?1", [name], |r| r.get(0))?;
        held.push((name.clone(), sql));
    }
    if notrig {
        let mut st = raw.prepare(
            "SELECT name, sql FROM sqlite_schema WHERE type = 'trigger' AND tbl_name IN ('files', 'links')
             AND instr(upper(sql), ' INSERT ON ') > 0 ORDER BY name",
        )?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            held.push(row?);
        }
    }
    for (name, sql) in &held {
        let kind = if sql.trim_start().to_uppercase().starts_with("CREATE TRIGGER") { "TRIGGER" } else { "INDEX" };
        raw.execute_batch(&format!("DROP {kind} {name}"))?;
        say(format!("dropped for the walk: {kind} {name}"))?;
    }
    if opts.nodefer {
        // One file of another volume, with no link: the catalog is not empty, so the walk sets no index aside.
        raw.execute_batch(
            "INSERT INTO volumes(serial) VALUES (424242);
             INSERT INTO files(volume, file_ref, kind, size, mtime, pending, seq, changed, content_gen)
             VALUES ((SELECT id FROM volumes WHERE serial = 424242), 1, 1, 1, 1, 1, 0, 0, 1);",
        )?;
    }
    drop_conn(raw);

    let ctl = std::sync::Arc::new(Control::new());
    if let Some(Abort::Walk(seconds)) = abort {
        abort_in(seconds);
    }
    // The app's close: a stop through the walk's control, which ends the walk at its next checkpoint. The sender is
    // kept until the walk ends, and its drop ends the thread's wait.
    let stop = opts.stop_walk.map(|seconds| {
        let (walking, walk_over) = std::sync::mpsc::channel::<()>();
        let stopping = ctl.clone();
        let thread = std::thread::spawn(move || stop_after(Duration::from_secs(seconds), &walk_over, &stopping));
        (walking, thread)
    });
    // The WAL's peak during the walk, sampled from its file's size.
    let sampling = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let sampler = {
        let (sampling, wal) = (sampling.clone(), wal_of(&path));
        std::thread::spawn(move || {
            let mut peak = 0;
            while sampling.load(std::sync::atomic::Ordering::Relaxed) {
                peak = peak.max(file_len(&wal));
                std::thread::sleep(Duration::from_millis(200));
            }
            peak
        })
    };
    let before = pg_platform::process::stats();
    let t = Instant::now();
    let walked = match opts.batch {
        Some(batch) => pg_scan::scan_with_batch(&mut catalog, &location, &root, &ctl, &mut tree, batch),
        None => pg_scan::scan_with(&mut catalog, &location, &root, &ctl, &mut tree),
    };
    let walk = t.elapsed().as_secs_f64();
    let after = pg_platform::process::stats();
    sampling.store(false, std::sync::atomic::Ordering::Relaxed);
    let wal_peak = sampler.join();
    let stopped = stop.map(|(walking, thread)| {
        std::mem::drop(walking);
        thread.join()
    });
    // Both threads have ended. The walk's own error is the first to be told.
    let stats = walked?;
    let wal_peak = wal_peak.map_err(|_| "the WAL sampler panicked")?;
    if let Some(stopped) = stopped {
        stopped.map_err(|_| "the walk's stop panicked")??;
    }
    drop_conn(catalog);
    drop_conn(tree);
    let dropped: Vec<&str> = drop.iter().chain(&opts.drop_triggers).map(String::as_str).collect();
    say(format!(
        "RESULT walk {walk:.1} s, {:.0} files/s; {} files, {} folders, complete {}; cache {} KiB; batch {}; ceiling {} MB; dropped {}{}{}; WAL peak {} MB",
        size(stats.files) / walk,
        stats.files,
        stats.folders,
        stats.complete,
        cache.unwrap_or(8 * u64::MIB).max(pg_scan::WALK_CACHE) / u64::KIB,
        opts.batch.map_or_else(|| "10000".to_string(), |b| b.to_string()),
        opts.ceiling_mb.unwrap_or(512),
        if dropped.is_empty() { "-".to_string() } else { dropped.join(",") },
        if notrig { "; INSERT triggers off" } else { "" },
        if opts.nodefer { "; indexes kept live" } else { "" },
        mb(wal_peak),
    ))?;
    let (io0, io1) = (before.io, after.io);
    say(format!(
        "PROC walk: cpu {:.1} s over {walk:.1} s; read {} MB in {} ops; written {} MB in {} ops; other {} ops",
        (after.cpu_ms - before.cpu_ms) / 1000.0,
        mb(io1.read_bytes.saturating_sub(io0.read_bytes)),
        io1.read_ops.saturating_sub(io0.read_ops),
        mb(io1.write_bytes.saturating_sub(io0.write_bytes)),
        io1.write_ops.saturating_sub(io0.write_ops),
        io1.other_ops.saturating_sub(io0.other_ops),
    ))?;

    let raw = pg_catalog::fixture::open_raw(&path, RULES)?;
    let exec = |sql: &str| -> Result<()> {
        raw.execute_batch(sql)?;
        Ok(())
    };
    if let Some(Abort::Build(seconds)) = abort {
        // Counted from the first build, after the walk's checkpoint below.
        exec("PRAGMA wal_checkpoint(TRUNCATE)")?;
        abort_in(seconds);
    }
    let read = |sql: &str| -> Result<()> {
        let mut st = raw.prepare(sql)?;
        let mut rows = st.query([])?;
        while rows.next()?.is_some() {}
        Ok(())
    };
    exec("PRAGMA wal_checkpoint(TRUNCATE)")?;
    let owed: i64 = raw.query_row("SELECT count(*) FROM deferred_ddl", [], |r| r.get(0))?;
    say(format!("after the walk: catalog {} MB; {owed} indexes owed", mb(file_len(&path))))?;
    let mut held_total = 0.0;
    for (name, sql) in &held {
        held_total += build(&exec, &path, name, sql)?;
    }
    say(format!("BUILT the {} held indexes: {held_total:.1} s", held.len()))?;
    if opts.stop_walk.is_some() && !stats.complete {
        // Stopped as the app's close stops it: what it left is `resume`'s to continue.
        say("STOPPED: `first_import_probe resume` continues this first import".to_string())?;
        return Ok(());
    }
    if rebuild {
        let mut st = raw.prepare(
            "SELECT name, sql FROM sqlite_schema WHERE type = 'index' AND tbl_name IN ('files', 'links') AND sql IS NOT NULL
             ORDER BY tbl_name, name",
        )?;
        let all: Vec<(String, String)> = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        drop_conn(st);
        let mut total = 0.0;
        for (name, sql) in &all {
            exec(&format!("DROP INDEX {name}; PRAGMA wal_checkpoint(TRUNCATE);"))?;
            total += build(&exec, &path, name, sql)?;
        }
        say(format!("REBUILD all {} indexes on files and links: {total:.1} s", all.len()))?;
        recomputes(&exec, &read)?;
    }
    let verdict: String = raw.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    say(format!("quick_check: {verdict}; catalog {} MB", mb(file_len(&path))))?;
    if let Some(n) = opts.second {
        // A second library folder, on another volume, imported into the catalog the walk above filled.
        let root2 = RULES.parse(r"F:\library").ok_or("the root does not parse")?;
        let location2 = Location::new(VOLUME + 1, root2.parts.clone());
        let (mut tree2, _, names) = generate(&root2, n, VOLUME + 1, 0)?;
        let mut catalog = Catalog::open(&path, RULES, Role::Lane)?;
        if let Some(cache) = cache {
            catalog.set_cache_size(cache)?;
        }
        if !catalog.add_root(&location2)? {
            return Err("the second root was already in the library".into());
        }
        let t = Instant::now();
        let stats = pg_scan::scan_with(&mut catalog, &location2, &root2, &Control::new(), &mut tree2)?;
        say(format!(
            "SECOND root walk: {:.1} s; {} of {names} names, complete {}",
            t.elapsed().as_secs_f64(),
            stats.files,
            stats.complete
        ))?;
    }
    if opts.pairq {
        // The pairing's page of fresh rows (`pair.rs` `fresh_rows`, its macros written out), on the walked catalog with
        // every file taken as fresh: today's shape, whose subtree test is `l.folder_id IN (SELECT id FROM folders WHERE
        // <range>)`, against one that tests the link's own folder through a join. `files.unpaired = 1` is left out (the
        // pairing has cleared it); the rest of the plan is the same. Each shape's plan, rows and time per page.
        exec(
            "CREATE TEMP TABLE IF NOT EXISTS pq_seen(id INTEGER PRIMARY KEY, unpaired INTEGER NOT NULL);
             DELETE FROM temp.pq_seen; INSERT INTO temp.pq_seen SELECT id, 1 FROM files;",
        )?;
        let low: Vec<u8> = raw.query_row("SELECT path_key FROM folders ORDER BY path_key LIMIT 1", [], |r| r.get(0))?;
        let max_id: i64 = raw.query_row("SELECT max(id) FROM files", [], |r| r.get(0))?;
        let head = "SELECT files.id, files.volume, files.file_ref, files.created, l.folder_id, l.name, l.ext, files.kind, \
                    l.size, l.mtime, l.mid, (SELECT path_key FROM folders WHERE id = l.folder_id) \
                    FROM temp.pq_seen s CROSS JOIN files ON files.id = s.id \
                    JOIN links l ON l.id = (SELECT id FROM links WHERE file_id = files.id ORDER BY missing, id LIMIT 1)";
        let children = "(files.turns <> 0 OR EXISTS (SELECT 1 FROM ratings WHERE file_id = files.id) \
                        OR EXISTS (SELECT 1 FROM file_ratings WHERE file_id = files.id) \
                        OR EXISTS (SELECT 1 FROM verdicts WHERE file_id = files.id) \
                        OR EXISTS (SELECT 1 FROM fixes WHERE file_id = files.id) \
                        OR EXISTS (SELECT 1 FROM analysis WHERE file_id = files.id) \
                        OR EXISTS (SELECT 1 FROM file_writes WHERE file_id = files.id))";
        let shapes = [
            (
                "today: IN (folders under the root)",
                format!(
                    "{head} WHERE s.unpaired = 1 AND files.volume IS NOT NULL AND s.id > ?3 \
                     AND l.folder_id IN (SELECT id FROM folders WHERE path_key >= ?1 AND (?2 IS NULL OR path_key < ?2)) \
                     AND NOT {children} ORDER BY s.id LIMIT ?4"
                ),
            ),
            (
                "join: the link's folder in the range",
                format!(
                    "{head} JOIN folders fo ON fo.id = l.folder_id \
                     WHERE s.unpaired = 1 AND files.volume IS NOT NULL AND s.id > ?3 \
                     AND fo.path_key >= ?1 AND (?2 IS NULL OR fo.path_key < ?2) \
                     AND NOT {children} ORDER BY s.id LIMIT ?4"
                ),
            ),
        ];
        for (what, sql) in &shapes {
            let plan: Vec<String> = raw
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                .query_map(rusqlite_params(&low, 0, 1000), |r| r.get::<_, String>(3))?
                .collect::<std::result::Result<_, _>>()?;
            say(format!("PAIRQ {what}: plan {}", plan.join(" | ")))?;
            let mut st = raw.prepare(sql)?;
            let (mut rows, pages) = (0usize, 20i64);
            let t = Instant::now();
            for p in 0..pages {
                let after = max_id * p / pages;
                let mut q = st.query(rusqlite_params(&low, after, 1000))?;
                while q.next()?.is_some() {
                    rows += 1;
                }
            }
            say(format!(
                "PAIRQ {what}: {:.2} ms per page of 1,000 ({rows} rows over {pages} pages)",
                t.elapsed().as_secs_f64() * 1000.0 / signed(pages)
            ))?;
        }
    }
    Ok(())
}

/// The fresh-row page's parameters: the subtree's low key and no upper one, the id to start after, the page's size.
fn rusqlite_params(low: &[u8], after: i64, limit: i64) -> (&[u8], Option<&[u8]>, i64, i64) {
    (low, None, after, limit)
}

/// Runs SQL on the probe's raw connection (`pg_catalog::fixture::open_raw`; this crate doesn't name its type).
type Exec<'a> = &'a dyn Fn(&str) -> Result<()>;

/// Builds one dropped object again, timed, with the WAL it wrote and the checkpoint that folds it in. The seconds.
fn build(exec: Exec<'_>, path: &Path, name: &str, sql: &str) -> Result<f64> {
    let t = Instant::now();
    exec(sql)?;
    let secs = t.elapsed().as_secs_f64();
    let wal = file_len(&wal_of(path));
    let t = Instant::now();
    exec("PRAGMA wal_checkpoint(TRUNCATE)")?;
    say(format!("BUILD {name}: {secs:.2} s, WAL {} MB, checkpoint {:.2} s", mb(wal), t.elapsed().as_secs_f64()))?;
    Ok(secs)
}

/// The set-based statements a bulk load would run for the INSERT triggers' state (the plan's V1 table): each folder's
/// present count, the counts row's totals, and the files with more than one link. `read` runs a query to its end.
fn recomputes(exec: Exec<'_>, read: Exec<'_>) -> Result<()> {
    let statements = [
        (
            "folders.present",
            "UPDATE folders SET present = (SELECT count(*) FROM links AS l WHERE l.folder_id = folders.id AND l.missing = 0)",
        ),
        ("counts totals", "SELECT count(*), sum(missing = 0), sum(pending), sum(borders_due) FROM files"),
        ("multi-link files", "SELECT count(*) FROM (SELECT file_id FROM links GROUP BY file_id HAVING count(*) > 1)"),
    ];
    for (what, sql) in statements {
        let t = Instant::now();
        if sql.starts_with("UPDATE") {
            exec(&format!("BEGIN; {sql}; COMMIT;"))?;
        } else {
            read(sql)?;
        }
        say(format!("RECOMPUTE {what}: {:.2} s", t.elapsed().as_secs_f64()))?;
    }
    Ok(())
}

fn drop_conn<T>(value: T) {
    drop(value);
}

fn wal_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}

fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn mb(bytes: u64) -> u64 {
    bytes / 1_000_000
}

/// One folder of the synthetic tree.
struct Folder {
    parent: usize,
    path: RulePath,
    files: u64,
    style: usize,
    file_id: u64,
}

/// The E:-shaped tree: the listing, the number of folders, and the number of names (files plus their second names).
/// The E:-shaped tree of `files` files under `root` on `volume`, less the files a `leave_out_pct` percent draw leaves
/// out (the same draw on every call, so a later call with 0 holds them as new).
fn generate(root: &RulePath, files: u64, volume: u64, leave_out_pct: u64) -> Result<(TreeListing, usize, u64)> {
    const OUT_OF_TREE: &str = "the generator indexed past its own tree";
    let mut rng = Rng::new(0x5eed_f00d ^ volume);
    let count = usize::try_from((files / PER_FOLDER).max(1)).unwrap_or(usize::MAX);
    // Pareto sizes (shape 1.2), scaled to `files`; the root holds folder 0's.
    let raw: Vec<f64> = (0..count)
        .map(|_| {
            // 53 random bits over 2^53: both below 2^53, so exact as f64.
            let u = size(rng.next_u64() >> 11) / size(1u64 << 53);
            1.0 / (1.0 - u).max(1e-9).powf(1.0 / 1.2)
        })
        .collect();
    let sum: f64 = raw.iter().sum();
    let mut sizes: Vec<u64> = raw.iter().map(|r| f64_to_u64(((r / sum) * size(files)).floor())).collect();
    let assigned: u64 = sizes.iter().sum();
    for i in 0..usize::try_from(files - assigned).unwrap_or(0) {
        *sizes.get_mut(i % count).ok_or(OUT_OF_TREE)? += 1;
    }
    let mut folders: Vec<Folder> = Vec::with_capacity(count);
    for (j, &size) in sizes.iter().enumerate() {
        let (parent, path) = if j == 0 {
            (0, root.clone())
        } else {
            // A random earlier folder: a random recursive tree, a few levels deep.
            let parent = rng.below(j);
            let name = match j % 4 {
                0 => format!("Album {j}"),
                1 => format!("{}-{:02}-{:02} trip {j}", 2005 + j % 20, 1 + j % 12, 1 + j % 28),
                2 => format!("{:012x}", mix(count_u64(j))),
                _ => format!("DCIM {j}"),
            };
            (parent, folders.get(parent).ok_or(OUT_OF_TREE)?.path.child(&Name::from(name.as_str())))
        };
        folders.push(Folder { parent, path, files: size, style: j % 4, file_id: 0 });
    }
    // Record numbers: each folder's files are one run, or (big folders, and one small one in five) pieces of 1 to 50;
    // all the runs are shuffled together and numbered in that order.
    let mut runs: Vec<(usize, u64, u64)> = Vec::new(); // (folder, first file index, length)
    for (j, f) in folders.iter().enumerate() {
        if f.files == 0 {
            continue;
        }
        if f.files > 1_000 || rng.below(5) == 0 {
            let mut at = 0;
            while at < f.files {
                let len = (1 + count_u64(rng.below(50))).min(f.files - at);
                runs.push((j, at, len));
                at += len;
            }
        } else {
            runs.push((j, 0, f.files));
        }
    }
    for i in (1..runs.len()).rev() {
        runs.swap(i, rng.below(i + 1));
    }
    let mut record_of: Vec<Vec<u64>> = folders.iter().map(|f| vec![0; usize::try_from(f.files).unwrap_or(0)]).collect();
    let mut next = 64u64;
    for (j, first, len) in runs {
        let records = record_of.get_mut(j).ok_or(OUT_OF_TREE)?;
        for k in first..first + len {
            *records.get_mut(usize::try_from(k).unwrap_or(0)).ok_or(OUT_OF_TREE)? = next;
            next += 1;
        }
    }
    for f in &mut folders {
        f.file_id = next;
        next += 1;
    }
    // The listings: each folder's files, then its subfolders.
    let mut entries: Vec<Vec<TreeEntry>> = (0..folders.len()).map(|_| Vec::new()).collect();
    let mut names = 0u64;
    for (j, f) in folders.iter().enumerate() {
        let records = record_of.get(j).ok_or(OUT_OF_TREE)?;
        for k in 0..f.files {
            let record = *records.get(usize::try_from(k).unwrap_or(0)).ok_or(OUT_OF_TREE)?;
            if mix(record ^ 99) % 100 < leave_out_pct {
                // Not on the disk yet: a later walk of the full tree finds it new (`rescan=PCT`).
                continue;
            }
            let sequence = 1 + (mix(record) % 5);
            let file_id = (sequence << 48) | record;
            // Record numbers repeat across volumes, as on NTFS; a volume's sizes and times are its own (volume 1's are
            // those of the first measurements), so a file on another volume matches only by chance.
            let salt = (volume - 1) << 40;
            let size = 50_000 + mix(record ^ 7 ^ salt) % 20_000_000;
            let mtime = 1_200_000_000 + i64::try_from(mix(record ^ 11 ^ salt) % 600_000_000).unwrap_or(0);
            let name = file_name(f.style, k, record);
            entries.get_mut(j).ok_or(OUT_OF_TREE)?.push(TreeEntry {
                name: units_of(name.as_bytes()),
                folder: false,
                reparse: false,
                file_id,
                size,
                mtime,
                device: None,
                created: None,
            });
            names += 1;
            if record.is_multiple_of(HARD_LINK_EVERY) && folders.len() > 1 {
                let other = (j + 1 + usize::try_from(mix(record) % (count_u64(folders.len()) - 1)).unwrap_or(0))
                    % folders.len();
                let name = format!("link-{record}.jpg");
                entries.get_mut(other).ok_or(OUT_OF_TREE)?.push(TreeEntry {
                    name: units_of(name.as_bytes()),
                    folder: false,
                    reparse: false,
                    file_id,
                    size,
                    mtime,
                    device: None,
                    created: None,
                });
                names += 1;
            }
        }
    }
    for f in folders.iter().skip(1) {
        let name = f.path.parts.last().map(|p| p.to_string()).unwrap_or_default();
        entries.get_mut(f.parent).ok_or(OUT_OF_TREE)?.push(TreeEntry {
            name: units_of(name.as_bytes()),
            folder: true,
            reparse: false,
            file_id: f.file_id,
            size: 0,
            mtime: 0,
            device: None,
            created: None,
        });
    }
    let mut map: BTreeMap<Vec<Unit>, Vec<TreeEntry>> = BTreeMap::new();
    for (f, list) in folders.iter().zip(entries) {
        // Each folder's name is made from its number, so no two have one path.
        map.put_new(units_of(&RULES.join(&f.path)), list);
    }
    Ok((TreeListing::new(RULES, volume, map), folders.len(), names))
}

fn file_name(style: usize, k: u64, record: u64) -> String {
    match style {
        0 => format!("IMG_{:04}.JPG", k % 10_000 + k / 10_000 * 10_000),
        1 => format!("DSC{k:05}.jpg"),
        2 => format!("{:016x}.jpg", mix(record)),
        _ => {
            if k % 10 == 9 {
                format!("clip ({k}).mp4")
            } else {
                format!("photo ({k}).png")
            }
        }
    }
}

/// A 64-bit mix (splitmix64's finalizer): the synthetic values' source.
fn mix(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}
