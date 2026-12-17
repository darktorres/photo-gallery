//! A and B: the gallery's schema, bulk-built (one file, or one file per shard): tables loaded with their rowid order and
//! no secondary index or trigger on `files` and `links`, the indexes made after (SQLite's sorter, `PRAGMA threads`) and
//! the triggers put back. E: one file with its indexes live, written by several connections at once (multiwriter) or
//! by one (stock SQLite), each transaction retried when it loses.

use std::path::{Path, PathBuf};
use std::time::Instant;

use pg_model::bytes::ByteUnits;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, functions::FunctionFlags};

use crate::gen::{self, Dataset, Rec, VOLUME};
use crate::util::{self, Ordered};

const BASELINE: &str = include_str!("../../../crates/catalog/src/baseline.sql");
const V2: &str = include_str!("../../../crates/catalog/src/migrations/v2_placeholder_marks.sql");

/// The multiwriter extension (E and R only): `CEILING_MULTIWRITER`, the path of a built `multiwriter.dll` (README).
pub fn multiwriter() -> String {
    std::env::var("CEILING_MULTIWRITER").expect("CEILING_MULTIWRITER: the path of multiwriter.dll (see the README)")
}

const ROWS: usize = 64;
const FILES: &str = "files(id, volume, file_ref, created, kind, size, mtime, missing, turns, pending, seq, changed, content_gen, unpaired, turns_queued, borders_due)";
const FILE_COLS: usize = 16;
const LINKS: &str = "links(id, file_id, folder_id, mid, name, ext, size, mtime, created, missing, changed)";
const LINK_COLS: usize = 11;
/// The tuned schema's links: the name key stored as a column (links_mn indexes it instead of calling path_name_key).
const LINKS_KEYED: &str = "links(id, file_id, folder_id, mid, name, ext, size, mtime, created, missing, changed, name_key)";
const LINK_KEYED_COLS: usize = 12;

type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn insert_sql(table: &str, cols: usize, rows: usize) -> String {
    let one = format!("({})", vec!["?"; cols].join(","));
    format!("INSERT INTO {table} VALUES {}", vec![one; rows].join(","))
}

pub fn register(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_scalar_function("path_name_key", 1, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |ctx| {
        Ok(match ctx.get_raw(0) {
            ValueRef::Blob(b) | ValueRef::Text(b) => gen::name_key(b),
            _ => Vec::new(),
        })
    })
}

fn bind_file(st: &mut rusqlite::Statement<'_>, p: usize, r: &Rec, seq: i64) -> rusqlite::Result<usize> {
    let v: [i64; FILE_COLS] =
        [r.file_id, VOLUME, r.file_ref, r.created, r.kind, r.size, r.mtime, 0, 0, 1, seq, seq, 1, 1, 0, 0];
    for (j, x) in v.iter().enumerate() {
        st.raw_bind_parameter(p + j, *x)?;
    }
    Ok(p + FILE_COLS)
}

fn bind_link(st: &mut rusqlite::Statement<'_>, p: usize, r: &Rec, seq: i64) -> rusqlite::Result<usize> {
    st.raw_bind_parameter(p, r.file_id)?;
    st.raw_bind_parameter(p + 1, r.file_id)?;
    st.raw_bind_parameter(p + 2, r.folder as i64)?;
    st.raw_bind_parameter(p + 3, r.folder as i64)?;
    st.raw_bind_parameter(p + 4, &r.name[..])?;
    st.raw_bind_parameter(p + 5, r.ext)?;
    st.raw_bind_parameter(p + 6, r.size)?;
    st.raw_bind_parameter(p + 7, r.mtime)?;
    st.raw_bind_parameter(p + 8, r.created)?;
    st.raw_bind_parameter(p + 9, 0i64)?;
    st.raw_bind_parameter(p + 10, seq)?;
    Ok(p + LINK_COLS)
}

fn bind_link_keyed(st: &mut rusqlite::Statement<'_>, p: usize, r: &Rec, seq: i64) -> rusqlite::Result<usize> {
    let next = bind_link(st, p, r, seq)?;
    st.raw_bind_parameter(next, &gen::name_key(&r.name)[..])?;
    Ok(next + 1)
}

/// Inserts `recs`' files, then their links, with the multi-row statements.
fn insert(conn: &Connection, recs: &[Rec], seq: i64, keyed: bool) -> rusqlite::Result<()> {
    type Bind = fn(&mut rusqlite::Statement<'_>, usize, &Rec, i64) -> rusqlite::Result<usize>;
    let links: (&str, usize, Bind) =
        if keyed { (LINKS_KEYED, LINK_KEYED_COLS, bind_link_keyed) } else { (LINKS, LINK_COLS, bind_link) };
    let parts: [(&str, usize, Bind); 2] = [(FILES, FILE_COLS, bind_file), links];
    for (table, cols, bind) in parts {
        let mut big = conn.prepare_cached(&insert_sql(table, cols, ROWS))?;
        let mut one = conn.prepare_cached(&insert_sql(table, cols, 1))?;
        for chunk in recs.chunks(ROWS) {
            if chunk.len() == ROWS {
                let mut p = 1;
                for r in chunk {
                    p = bind(&mut big, p, r, seq)?;
                }
                big.raw_execute()?;
            } else {
                for r in chunk {
                    bind(&mut one, 1, r, seq)?;
                    one.raw_execute()?;
                }
            }
        }
    }
    Ok(())
}

/// The schema: the baseline and v2, with the volume, every folder (its `present` for this file) and the counts.
fn schema(conn: &Connection, ds: &Dataset, present: impl Fn(u32) -> u64, autoincrement: bool, keyed: bool) -> Res<()> {
    let baseline = if autoincrement { BASELINE.to_string() } else { BASELINE.replace("AUTOINCREMENT", "") };
    conn.execute_batch(&baseline)?;
    conn.execute_batch(V2)?;
    if keyed {
        conn.execute_batch(
            "ALTER TABLE links ADD COLUMN name_key BLOB;
             DROP INDEX links_mn;
             CREATE INDEX links_mn ON links(mid, missing, name_key);",
        )?;
    }
    conn.execute("INSERT INTO volumes(id, serial) VALUES (?1, ?2)", (VOLUME, 0x0e0e_0e0ei64))?;
    {
        let mut mf = conn.prepare("INSERT INTO mfolders(id, key) VALUES (?1, ?2)")?;
        let mut f = conn.prepare(
            "INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid, present)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?1, ?8)",
        )?;
        for (j, folder) in ds.folders.iter().enumerate() {
            let id = j as u32 + 1;
            let key = ds.path_key(id);
            mf.execute((id as i64, &key))?;
            let parent = (folder.parent != 0).then_some(folder.parent as i64);
            let name = folder.name.as_bytes();
            f.execute((
                id as i64,
                parent,
                name,
                gen::name_key(name),
                VOLUME,
                folder.path.as_bytes(),
                &key,
                present(id) as i64,
            ))?;
        }
    }
    let total: u64 = (1..=ds.folder_count()).map(&present).sum();
    conn.execute("INSERT INTO counts(id) VALUES (1) ON CONFLICT(id) DO NOTHING", [])?;
    conn.execute("UPDATE counts SET files = ?1, present = ?1, pending = ?1 WHERE id = 1", [total as i64])?;
    Ok(())
}

pub struct Built {
    pub phases: Vec<(String, f64)>,
    pub retries: u64,
    /// The indexes and triggers of `files` and `links` (type, name, SQL), dropped for the load.
    pub held: Vec<(String, String, String)>,
}

/// How a bulk build runs. `tuned`: at least 512 MiB of sort memory per connection and the stored name key (the sort's
/// temporary files go to the data disk through TMP, set in main). `indexes`: build the indexes and triggers after the
/// load (false: stop after the load, journal off, for the REINDEX and page-writer experiments).
#[derive(Clone, Copy)]
pub struct Opts {
    pub tuned: bool,
    pub auto_vacuum: &'static str,
    pub indexes: bool,
}

pub const PLAIN: Opts = Opts { tuned: false, auto_vacuum: "INCREMENTAL", indexes: true };
pub const TUNED: Opts = Opts { tuned: true, auto_vacuum: "INCREMENTAL", indexes: true };

/// One bulk-built file, on a page cache of `cache` bytes: the folders in `shard` (by `shard_of`) get their files and
/// links, read in order from `rx`.
fn build_one(path: &Path, ds: &Dataset, shard: u32, shard_of: &[u32], rx: Ordered, threads: u32, cache: u64, opts: Opts) -> Res<Built> {
    let mut phases = Vec::new();
    let t0 = Instant::now();
    let conn = Connection::open(path)?;
    register(&conn)?;
    // CEILING_APP_PRAGMAS set: the app's durability and checks instead of the bulk ones (FAST_FIRST_IMPORT_PLAN M4):
    // WAL, synchronous NORMAL, foreign keys on, temporary tables in files, the normal locking mode. The WAL is folded in
    // by SQLite's own automatic checkpoint (the app runs its own instead).
    let durability = if std::env::var_os("CEILING_APP_PRAGMAS").is_some() {
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA temp_store = FILE;"
    } else {
        "PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF; PRAGMA locking_mode = EXCLUSIVE; PRAGMA foreign_keys = OFF;"
    };
    conn.execute_batch(&format!(
        "PRAGMA page_size = 4096; PRAGMA auto_vacuum = {}; {durability} PRAGMA threads = {threads};",
        opts.auto_vacuum
    ))?;
    pg_dbfile::set_cache_size(&conn, cache)?;
    conn.execute_batch("BEGIN")?;
    schema(&conn, ds, |id| if shard_of[id as usize] == shard { ds.folders[id as usize - 1].files } else { 0 }, true, opts.tuned)?;
    conn.execute_batch("COMMIT")?;
    let held: Vec<(String, String, String)> = conn
        .prepare(
            "SELECT type, name, sql FROM sqlite_master WHERE sql IS NOT NULL
             AND ((type = 'index' AND tbl_name IN ('files', 'links')) OR type = 'trigger')",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (kind, name, _) in &held {
        conn.execute_batch(&format!("DROP {} {name}", kind.to_uppercase()))?;
    }
    phases.push(("schema".into(), t0.elapsed().as_secs_f64()));
    let t1 = Instant::now();
    conn.execute_batch("BEGIN")?;
    let mut since = 0usize;
    for recs in rx {
        insert(&conn, &recs, 1, opts.tuned)?;
        since += recs.len();
        if since >= 2_000_000 {
            conn.execute_batch("COMMIT; BEGIN")?;
            since = 0;
        }
    }
    conn.execute_batch("COMMIT")?;
    phases.push(("load".into(), t1.elapsed().as_secs_f64()));
    if !opts.indexes {
        drop(conn);
        return Ok(Built { phases, retries: 0, held });
    }
    for (kind, name, sql) in &held {
        if kind == "index" {
            let t = Instant::now();
            conn.execute_batch(sql)?;
            phases.push((format!("index {name}"), t.elapsed().as_secs_f64()));
        }
    }
    let t2 = Instant::now();
    for (kind, _, sql) in &held {
        if kind == "trigger" {
            conn.execute_batch(sql)?;
        }
    }
    conn.execute_batch("PRAGMA journal_mode = WAL")?;
    drop(conn);
    std::fs::OpenOptions::new().write(true).open(path)?.sync_all()?;
    phases.push(("triggers, WAL, sync".into(), t2.elapsed().as_secs_f64()));
    Ok(Built { phases, retries: 0, held })
}

/// A (shards = 1) and B: `shards` files built at once, each by its own thread, fed by the shared generators.
pub fn bulk(dir: &Path, ds: &Dataset, shards: usize, gens: usize, opts: Opts) -> Res<(Vec<PathBuf>, Vec<Built>)> {
    std::fs::create_dir_all(dir)?;
    let shard_of = ds.folder_ranges(shards);
    let threads = (12 / shards).clamp(1, 8) as u32;
    // The files share 1 GiB, and each has at least this.
    let least = if opts.tuned { 512 * u64::MIB } else { 64 * u64::MIB };
    let cache = (u64::GIB / shards as u64).max(least);
    let paths: Vec<PathBuf> = (0..shards).map(|s| dir.join(format!("shard{s:02}.sqlite"))).collect();
    let (tx, rx) = util::channels(shards);
    let built = std::thread::scope(|s| {
        let handles: Vec<_> = rx
            .into_iter()
            .enumerate()
            .map(|(k, rx)| {
                let (path, shard_of) = (&paths[k], &shard_of);
                s.spawn(move || build_one(path, ds, k as u32, shard_of, Ordered::new(rx), threads, cache, opts))
            })
            .collect();
        util::feed(ds, &shard_of, gens, tx);
        handles.into_iter().map(|h| h.join().unwrap()).collect::<Res<Vec<Built>>>()
    })?;
    Ok((paths, built))
}

pub fn is_busy(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::DatabaseBusy)
}

/// E: one file, indexes live and no triggers, ids from the generator (no AUTOINCREMENT), written by `writers`
/// connections, each on its own folders: through the multiwriter VFS, or stock SQLite with BEGIN IMMEDIATE.
pub fn live(dir: &Path, ds: &Dataset, writers: usize, gens: usize, multiwriter: bool) -> Res<(PathBuf, Built)> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("live.sqlite");
    let mut phases = Vec::new();
    let t0 = Instant::now();
    {
        let conn = Connection::open(&path)?;
        register(&conn)?;
        conn.execute_batch("PRAGMA page_size = 4096; PRAGMA auto_vacuum = NONE; PRAGMA journal_mode = WAL; PRAGMA foreign_keys = OFF;")?;
        pg_dbfile::set_cache_size(&conn, 256 * u64::MIB)?;
        conn.execute_batch("BEGIN")?;
        schema(&conn, ds, |id| ds.folders[id as usize - 1].files, false, false)?;
        let triggers: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger'")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for t in triggers {
            conn.execute_batch(&format!("DROP TRIGGER {t}"))?;
        }
        conn.execute_batch("COMMIT")?;
    }
    phases.push(("schema".into(), t0.elapsed().as_secs_f64()));
    // The VFS is registered by loading the extension; the loading connection stays open, so the library stays loaded.
    let loader = Connection::open_in_memory()?;
    if multiwriter {
        unsafe {
            loader.load_extension_enable()?;
            loader.load_extension(self::multiwriter(), Some("sqlite3_multiwriter_init"))?;
            loader.load_extension_disable()?;
        }
    }
    let uri = format!("file:{}{}", path.to_string_lossy().replace('\\', "/"), if multiwriter { "?vfs=multiwriter" } else { "" });
    let shard_of = ds.folder_ranges(writers);
    let (tx, rx) = util::channels(writers);
    let t1 = Instant::now();
    let results: Vec<(u64, Connection)> = std::thread::scope(|s| {
        let handles: Vec<_> = rx
            .into_iter()
            .map(|rx| {
                let uri = &uri;
                s.spawn(move || -> Res<(u64, Connection)> {
                    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX;
                    let conn = Connection::open_with_flags(uri, flags)?;
                    register(&conn)?;
                    conn.busy_timeout(std::time::Duration::from_secs(30))?;
                    conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = OFF;")?;
                    pg_dbfile::set_cache_size(&conn, 64 * u64::MIB)?;
                    let begin = if multiwriter { "BEGIN" } else { "BEGIN IMMEDIATE" };
                    let mut retries = 0;
                    for recs in Ordered::new(rx) {
                        if recs.is_empty() {
                            continue;
                        }
                        loop {
                            let run = || -> rusqlite::Result<()> {
                                conn.execute_batch(begin)?;
                                insert(&conn, &recs, 1, false)?;
                                conn.execute_batch("COMMIT")
                            };
                            match run() {
                                Ok(()) => break,
                                Err(e) if is_busy(&e) => {
                                    let _ = conn.execute_batch("ROLLBACK");
                                    retries += 1;
                                }
                                Err(e) => return Err(e.into()),
                            }
                        }
                    }
                    Ok((retries, conn))
                })
            })
            .collect();
        util::feed(ds, &shard_of, gens, tx);
        handles.into_iter().map(|h| h.join().unwrap()).collect::<Res<Vec<_>>>()
    })?;
    phases.push(("load".into(), t1.elapsed().as_secs_f64()));
    let retries = results.iter().map(|(r, _)| r).sum();
    let t2 = Instant::now();
    for (_, conn) in results {
        drop(conn);
    }
    drop(loader);
    {
        let conn = Connection::open(&path)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    }
    std::fs::OpenOptions::new().write(true).open(&path)?.sync_all()?;
    phases.push(("close, checkpoint, sync".into(), t2.elapsed().as_secs_f64()));
    Ok((path, Built { phases, retries, held: Vec::new() }))
}

/// The read-back on SQLite files (one, or shards by folder): r1 a file by its reference (every shard asked until one
/// has it), r2 a page of 200 of a folder's names in name order, r3 a folder's link count. Mean microseconds each, and
/// the links counted.
pub fn read_back(paths: &[PathBuf], ds: &Dataset, keyed: bool) -> Res<Vec<(String, f64)>> {
    let order = if keyed { "name_key" } else { "path_name_key(name)" };
    let shard_of = ds.folder_ranges(paths.len());
    let conns: Vec<Connection> = paths
        .iter()
        .map(|p| {
            let c = Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            register(&c)?;
            Ok(c)
        })
        .collect::<Res<_>>()?;
    let mut out = Vec::new();
    let refs = util::sample(ds.n, 2_000, 1);
    let t = Instant::now();
    let mut found = 0;
    for &i in &refs {
        for c in &conns {
            let hit: Option<i64> = c
                .prepare_cached(
                    "SELECT f.id FROM files f JOIN links l ON l.file_id = f.id WHERE f.volume = ?1 AND f.file_ref = ?2 LIMIT 1",
                )?
                .query_row((VOLUME, gen::file_ref(i)), |r| r.get(0))
                .ok();
            if hit.is_some() {
                found += 1;
                break;
            }
        }
    }
    out.push(("r1 file by reference (us)".into(), t.elapsed().as_secs_f64() * 1e6 / refs.len() as f64));
    assert_eq!(found, refs.len(), "every sampled reference is found");
    let mut big: Vec<u32> = (2..=ds.folder_count()).collect();
    big.sort_by_key(|&id| std::cmp::Reverse(ds.folders[id as usize - 1].files));
    let pages: Vec<u32> = big.iter().take(50).copied().chain(util::sample(ds.folder_count() as u64 - 1, 50, 2).into_iter().map(|x| x as u32 + 2)).collect();
    let t = Instant::now();
    for &id in &pages {
        let c = &conns[shard_of[id as usize] as usize];
        let names: Vec<Vec<u8>> = c
            .prepare_cached(&format!("SELECT name FROM links WHERE mid = ?1 AND missing = 0 ORDER BY {order} LIMIT 200"))?
            .query_map([id as i64], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        assert_eq!(names.len() as u64, ds.folders[id as usize - 1].files.min(200));
    }
    out.push(("r2 page of 200 names (us)".into(), t.elapsed().as_secs_f64() * 1e6 / pages.len() as f64));
    let folders: Vec<u32> = util::sample(ds.folder_count() as u64 - 1, 1_000, 3).into_iter().map(|x| x as u32 + 2).collect();
    let t = Instant::now();
    let mut links = 0u64;
    for &id in &folders {
        let c = &conns[shard_of[id as usize] as usize];
        let n: i64 = c
            .prepare_cached("SELECT count(*) FROM links WHERE folder_id = ?1 AND mid = ?1 AND missing = 0")?
            .query_row([id as i64], |r| r.get(0))?;
        assert_eq!(n as u64, ds.folders[id as usize - 1].files);
        links += n as u64;
    }
    out.push(("r3 folder count (us)".into(), t.elapsed().as_secs_f64() * 1e6 / folders.len() as f64));
    out.push(("r3 links counted".into(), links as f64));
    let total: i64 = conns.iter().map(|c| c.query_row("SELECT count(*) FROM links", [], |r| r.get::<_, i64>(0)).unwrap()).sum();
    assert_eq!(total as u64, ds.n, "every record is a link");
    Ok(out)
}
