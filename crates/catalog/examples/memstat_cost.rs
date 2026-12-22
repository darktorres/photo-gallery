//! What SQLite's memory statistics cost with several connections writing at once: `memstat_cost [threads]` opens one catalog
//! file per thread, each with its own connection, and runs the same batch of writes and reads on every thread at once. It
//! prints the wall time of the slowest thread. `PG_PROBE_MEMSTAT=1` turns the statistics on before any connection opens
//! (the build turns them off, the rusqlite fork's `photo-gallery-defaults`), so run it once each way.
//!
//! The batch is what a scan's writer does per file: an upsert and a read by key, in one transaction per batch.

#![expect(clippy::print_stdout, reason = "a probe reports its numbers on stdout")]
#![expect(unsafe_code, reason = "the SQLite C API's own configuration call, made before SQLite starts")]

use std::path::{Path, PathBuf};
use std::time::Instant;

use rusqlite::{Connection, ffi, params};

/// Rows written per thread, in batches of `BATCH` per transaction.
const ROWS: i64 = 40_000;
const BATCH: i64 = 1_000;

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let threads: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(4);
    if std::env::var("PG_PROBE_MEMSTAT").is_ok_and(|v| v == "1") {
        // SAFETY: called before any SQLite connection exists in this process; SQLite refuses the call after it has started.
        let rc = unsafe { ffi::sqlite3_config(ffi::SQLITE_CONFIG_MEMSTATUS, 1) };
        if rc != ffi::SQLITE_OK {
            println!("memstat_cost: sqlite3_config(MEMSTATUS) returned {rc}");
            return Ok(());
        }
    }
    let dir = pg_platform::dirs::temp_folder().join(format!("memstat-cost-{}", std::process::id()));
    if std::fs::create_dir_all(&dir).is_err() {
        println!("memstat_cost: can't make {}", dir.display());
        return Ok(());
    }
    // Each thread's file is made and its table created before the timed part.
    let files: Vec<PathBuf> = (0..threads).map(|i| dir.join(format!("part-{i}.sqlite"))).collect();
    for file in &files {
        if let Err(error) = prepare(file) {
            println!("memstat_cost: can't prepare {}: {error}", file.display());
            return Ok(());
        }
    }

    let start = Instant::now();
    let results: Vec<Run> = std::thread::scope(|scope| {
        #[expect(
            clippy::needless_collect,
            reason = "every thread is spawned before the first join, so they run at once"
        )]
        let handles: Vec<_> = files.iter().map(|file| scope.spawn(move || write_and_read(file))).collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
            .collect::<Result<_, _>>()
    })?;
    let wall = start.elapsed();
    let slowest = results.iter().map(|r| r.wall).max().unwrap_or_default();
    let memstat = std::env::var("PG_PROBE_MEMSTAT").is_ok_and(|v| v == "1");
    println!(
        "memstat_cost: {threads} threads, {ROWS} rows each, statistics {}: wall {} ms, slowest thread {} ms",
        if memstat { "on" } else { "off" },
        wall.as_millis(),
        slowest.as_millis(),
    );
    // What the cache counters read while the connections were open: each connection's own cache (`CACHE_USED`, summed),
    // and the process's page cache (`PAGECACHE_USED`, the largest reading any thread took).
    let cache_bytes: i64 = results.iter().map(|r| r.cache_bytes).sum();
    let pages = results.iter().map(|r| r.pages).max().unwrap_or_default();
    println!(
        "memstat_cost: cache counters: connections {cache_bytes} bytes summed, process page cache {pages} pages (largest reading)"
    );
    Ok(())
}

/// One thread's run: its wall time, and the cache counters read on its connection before it closed.
#[derive(Default)]
struct Run {
    wall: std::time::Duration,
    cache_bytes: i64,
    pages: i64,
}

/// A fresh file with the table the batch writes. A file left by an earlier run is removed first; a file that is not there
/// has nothing to remove.
fn prepare(file: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if file.exists() {
        std::fs::remove_file(file)?;
    }
    let conn = Connection::open(file)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE rows(id INTEGER PRIMARY KEY, name TEXT NOT NULL, size INTEGER NOT NULL, mtime INTEGER NOT NULL);",
    )?;
    Ok(())
}

/// The batch on one thread: upserts and reads by key, a transaction per `BATCH` rows. Returns the thread's wall time. Each
/// upsert must change one row, and each read must find the size the upsert wrote; a failure is the thread's error.
fn write_and_read(file: &Path) -> Result<Run, Box<dyn std::error::Error + Send + Sync>> {
    let start = Instant::now();
    let mut conn = Connection::open(file)?;
    let mut id = 0;
    while id < ROWS {
        let tx = conn.transaction()?;
        {
            let mut upsert = tx.prepare_cached(
                "INSERT INTO rows(id, name, size, mtime) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET size = excluded.size, mtime = excluded.mtime",
            )?;
            let mut read = tx.prepare_cached("SELECT size FROM rows WHERE id = ?1")?;
            for n in id..id + BATCH {
                let name = format!("folder-{:02}/IMG_{n:08}.jpg", n % 80);
                let changed = upsert.execute(params![n, name, n * 37, n * 11])?;
                if changed != 1 {
                    return Err(format!("the upsert of row {n} changed {changed} rows, one was expected").into());
                }
                let size: i64 = read.query_row(params![n], |row| row.get(0))?;
                if size != n * 37 {
                    return Err(format!("row {n} reads back size {size}, not {}", n * 37).into());
                }
            }
        }
        tx.commit()?;
        id += BATCH;
    }
    let wall = start.elapsed();
    Ok(Run { wall, cache_bytes: conn_cache_bytes(&conn), pages: page_cache_pages() })
}

/// The bytes of page cache this connection holds now (`SQLITE_DBSTATUS_CACHE_USED`). Read on the connection's own thread.
fn conn_cache_bytes(conn: &Connection) -> i64 {
    let (mut current, mut highwater) = (0, 0);
    // SAFETY: the handle is this open connection's, used on this thread; the out pointers are locals that outlive the call.
    let rc = unsafe {
        ffi::sqlite3_db_status(conn.handle(), ffi::SQLITE_DBSTATUS_CACHE_USED, &raw mut current, &raw mut highwater, 0)
    };
    if rc == ffi::SQLITE_OK { i64::from(current) } else { -i64::from(rc) }
}

/// The pages the process's page cache holds across all connections (`SQLITE_STATUS_PAGECACHE_USED`), a process-wide read.
fn page_cache_pages() -> i64 {
    let (mut current, mut highwater): (i64, i64) = (0, 0);
    // SAFETY: the out pointers are locals that outlive the call; the status is process-wide and takes no connection.
    let rc =
        unsafe { ffi::sqlite3_status64(ffi::SQLITE_STATUS_PAGECACHE_USED, &raw mut current, &raw mut highwater, 0) };
    if rc == ffi::SQLITE_OK { current } else { -i64::from(rc) }
}
