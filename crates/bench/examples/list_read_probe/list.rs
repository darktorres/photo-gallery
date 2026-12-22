//! Where the time of the grid's list read goes (`docs/plans/STARTUP_PLAN.md`, Phase 6), on samples of a real catalog.
//! `cargo run --release -p pg-bench --example list_read_probe -- <catalog.sqlite> <mode> [places] [rows] [seed]`.
//!
//! The catalog is opened read-only (`fixture::open_read_only`) and nothing is written. Each sample starts at a random
//! present link, so the places are spread as the files are, and reads `rows` rows on from it in the list's name order, as
//! `Catalog::listed_grid` does. Modes:
//! - `stages`: the list's statement built up a table at a time. Each stage reads the same rows twice, on a new connection
//!   each time (an empty SQLite cache). The first read finds that stage's new table not read yet and the tables before it
//!   in Windows' file cache; the second finds all of it there. So first less second is the wait for that table, and second
//!   less the stage before's second is its processor time.
//! - `threads`: the whole statement over 1, 2, 4, 8 and 12 connections, each at places of its own.
//! - `idorder`: the same columns read in the order the links are stored, against the name order.
//! - `first`: the first 500 rows at each place.
//! - `rows`: which of the joined tables hold anything.
//! - `layout`: where the leaf pages of the list's four trees are in the file, and what they take to read one at a time and
//!   in blocks read ahead. It reads the trees' interior pages from the file itself (Windows).
//! - `cpu`: the statement's processor time on rows in memory, with a join left out at a time.
//! - `purge`: drops the file from Windows' cache, when nothing else has it open.
//!
//! Modes for reading pages instead of the list (`docs/plans/PAGED_GRID_PLAN.md`), also read-only:
//! - `paging`: folder starts, jumps to a photo number (`places` of them), and scrolling on and back, in name order.
//! - `counts`: the folders' own counts against the index, over `places` connections.
//! - `rated`: the rated files found from `ratings`.
//! - `sorted`: a sort index made, read and kept up. It writes to the catalog it is given: a synthetic one only.
//!
//! Modes with a scratch file, named after the seed. They write to that file alone:
//! - `sort-build`: writes the modified time of every link in it, by range, over `places` workers.
//! - `sort-open`: pages by that time for the library and for `places` folders.
//! - `sort-upkeep`: adds photos to it and changes some.
//! - `full-made-up`: gives a made-up library pixel sizes, dates and types. It writes to the catalog it is given, and refuses
//!   one with any analysis.
//! - `full-fill`: the plan's own tables for the whole library, in turns of `rows` photos. The other `full-` modes read them.
//!   The environment's `RANGE_ROWS` is the photos of a range (100,000 when it is not set), the same for each `full-` mode.
//! - `full-ties`, `full-filter`: pages of values many photos share, and of filters.
//! - `full-file`: photos filed, changed and moved to another range, in turns of `rows`. Run it last: it changes the file.
//! - `full-apart`: the same photos with a table for each sort, filed one sort after another in turns of `rows` entries. It
//!   reads the scratch file and writes one beside it (`.apart`).

#![expect(unsafe_code, reason = "SQLite's count of cache misses, which rusqlite does not wrap")]
#![expect(
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a measurement: a page that is not as expected stops the run, and its figures are rounded anyway"
)]

use std::io::Write as _;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pg_model::bytes::ByteUnits;
use pg_model::num::count_u64;
use pg_model::rules::PathRules;
use pg_testrng::Rng;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, Params, StatementStatus, ffi};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

macro_rules! say {
    ($($arg:tt)*) => { writeln!(std::io::stdout().lock(), $($arg)*)? };
}

// After `say!`, which it uses.
#[path = "chunks.rs"]
mod chunks;
#[path = "full.rs"]
mod full;
#[path = "paging.rs"]
mod paging;
#[path = "sorts.rs"]
mod sorts;

/// The grid reader's page cache, in bytes (`role::GRID_CACHE`).
const GRID_CACHE: u64 = 256 * u64::MIB;

/// A stage: its name, the columns it adds, and the join it adds.
const STAGES: [(&str, &str, &str); 6] = [
    ("name index", "l.id", ""),
    ("links", ", l.ext, l.file_id, l.folder_id", ""),
    ("files", ", f.id, f.mtime, f.turns, f.turns_queued, f.content_gen", " CROSS JOIN files f ON f.id = l.file_id"),
    ("folders", ", fo.volume", " CROSS JOIN folders fo ON fo.id = l.folder_id"),
    (
        "analysis",
        ", a.width, a.height, a.duration_ms, a.frames, a.orientation, a.cut_left, a.cut_top, a.cut_right, a.cut_bottom, \
         a.exif_orientation",
        " LEFT JOIN analysis a ON a.file_id = f.id AND a.error IS NULL",
    ),
    (
        "marks",
        ", r.rating, w.value, m.file_id, v.verdict, x.file_id",
        " LEFT JOIN ratings r ON r.file_id = f.id
          LEFT JOIN file_writes w ON w.file_id = f.id AND w.kind = 'rotation'
          LEFT JOIN border_marks m ON m.file_id = f.id
          LEFT JOIN verdicts v ON v.file_id = f.id
          LEFT JOIN fixes x ON x.file_id = f.id",
    ),
];

const NAMED: &str = "mfolders mf CROSS JOIN links l INDEXED BY links_mn ON l.mid = mf.id";

/// The threads of one `threads` round, held until all of them have arrived, so that they start together.
struct StartGate {
    threads: usize,
    arrived: Mutex<Arrived>,
    all_arrived: Condvar,
}

/// How many threads have reached the gate.
#[derive(Default)]
struct Arrived {
    count: usize,
}

impl StartGate {
    fn new(threads: usize) -> Self {
        Self { threads, arrived: Mutex::new(Arrived::default()), all_arrived: Condvar::new() }
    }

    /// Waits until `threads` threads have called this. A poisoned lock is taken as it is: the count is still right.
    fn wait(&self) {
        let mut arrived = self.arrived.lock().unwrap_or_else(PoisonError::into_inner);
        arrived.count += 1;
        if arrived.count == self.threads {
            self.all_arrived.notify_all();
        }
        while arrived.count < self.threads {
            arrived = self.all_arrived.wait(arrived).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// A place in the list: a merged folder and a name in it.
struct Place {
    link: i64,
    mid: i64,
    folder: Vec<u8>,
    name: Vec<u8>,
}

/// What a read took.
#[derive(Clone, Copy, Default)]
struct Took {
    wall: Duration,
    cpu: Duration,
    misses: i64,
    rows: usize,
}

impl Took {
    fn add(&mut self, other: Took) {
        self.wall += other.wall;
        self.cpu += other.cpu;
        self.misses += other.misses;
        self.rows += other.rows;
    }

    /// Microseconds a row of `time`.
    fn each(self, time: Duration) -> f64 {
        time.as_secs_f64() * 1e6 / self.rows as f64
    }
}

fn cpu() -> Duration {
    Duration::from_nanos(pg_platform::process::current_thread_cpu_ns().unwrap_or(0))
}

fn misses(conn: &Connection) -> Result<i64> {
    let (mut current, mut highwater) = (0, 0);
    // SAFETY: an open connection's handle, on its own thread between statements; the out pointers are locals.
    let status = unsafe {
        ffi::sqlite3_db_status(conn.handle(), ffi::SQLITE_DBSTATUS_CACHE_MISS, &raw mut current, &raw mut highwater, 0)
    };
    if status != ffi::SQLITE_OK {
        return Err(format!("sqlite3_db_status returned {status}").into());
    }
    Ok(i64::from(current))
}

struct Probe {
    file: String,
}

impl Probe {
    /// A read-only connection with a page cache of `cache` bytes. `MMAP_MIB` (when set) gives it a memory map of that many
    /// MiB (`PRAGMA mmap_size`), so the reads go through the file's mapping: the probe's knob for `GRID_LOAD_PLAN` L6. A
    /// probe's own input, read like `RANGE_ROWS` (not a registered `PG_*` variable).
    fn open(&self, cache: u64) -> Result<Connection> {
        let conn = pg_catalog::fixture::open_read_only(&self.file, PathRules::Windows, cache)?;
        if let Some(mib) = std::env::var("MMAP_MIB").ok().and_then(|v| v.parse::<u64>().ok()) {
            conn.pragma_update(None, "mmap_size", mib * u64::MIB)?;
        }
        Ok(conn)
    }

    fn places(&self, n: usize, rng: &mut Rng) -> Result<Vec<Place>> {
        let conn = self.open(8 * u64::MIB)?;
        let max: i64 = conn.query_row("SELECT max(id) FROM links", [], |r| r.get(0))?;
        let mut stmt = conn.prepare(
            "SELECT l.id, l.mid, mf.key, path_name_key(l.name) FROM links l CROSS JOIN mfolders mf ON mf.id = l.mid
             WHERE l.id >= ?1 AND l.missing = 0 ORDER BY l.id LIMIT 1",
        )?;
        (0..n)
            .map(|_| {
                let at = i64::try_from(rng.below(usize::try_from(max)?))?;
                Ok(stmt.query_row([at], |r| {
                    Ok(Place { link: r.get(0)?, mid: r.get(1)?, folder: r.get(2)?, name: r.get(3)? })
                })?)
            })
            .collect()
    }

    /// `rows` rows from `place` on, in name order, with the first `stages` stages' tables, on a cache of `cache` bytes.
    fn named(&self, place: &Place, rows: usize, stages: usize, cache: u64) -> Result<Took> {
        let (columns, joins) = built(stages);
        let hide = if stages == STAGES.len() { " AND v.verdict IS NOT 1" } else { "" };
        let conn = self.open(cache)?;
        let mut kept = Vec::with_capacity(rows);
        let (wall, cpu0) = (Instant::now(), cpu());
        take(
            &conn,
            &format!(
                "SELECT {columns} FROM {NAMED}{joins}
                 WHERE l.missing = 0 AND mf.id = ?1 AND path_name_key(l.name) >= ?2{hide}
                 ORDER BY path_name_key(l.name), l.id LIMIT {rows}"
            ),
            (place.mid, &place.name),
            &mut kept,
        )?;
        let left = rows - kept.len();
        if left > 0 {
            take(
                &conn,
                &format!(
                    "SELECT {columns} FROM {NAMED}{joins} WHERE l.missing = 0 AND mf.key > ?1{hide}
                     ORDER BY mf.key, path_name_key(l.name), l.id LIMIT {left}"
                ),
                [&place.folder],
                &mut kept,
            )?;
        }
        let took =
            Took { wall: wall.elapsed(), cpu: cpu().saturating_sub(cpu0), misses: misses(&conn)?, rows: kept.len() };
        if std::hint::black_box(&kept).len() > rows {
            return Err("more rows than asked for".into());
        }
        Ok(took)
    }

    /// `rows` rows from `place` on, in the order the links are stored.
    fn stored(&self, place: &Place, rows: usize) -> Result<Took> {
        let (columns, joins) = built(STAGES.len());
        let conn = self.open(GRID_CACHE)?;
        let mut kept = Vec::with_capacity(rows);
        let (wall, cpu0) = (Instant::now(), cpu());
        take(
            &conn,
            &format!(
                "SELECT {columns} FROM links l{joins} WHERE l.missing = 0 AND l.id >= ?1 AND v.verdict IS NOT 1
                 ORDER BY l.id LIMIT {rows}"
            ),
            [place.link],
            &mut kept,
        )?;
        Ok(Took { wall: wall.elapsed(), cpu: cpu().saturating_sub(cpu0), misses: misses(&conn)?, rows: kept.len() })
    }
}

fn built(stages: usize) -> (String, String) {
    STAGES.iter().take(stages).fold(Default::default(), |(mut columns, mut joins): (String, String), (_, c, j)| {
        columns.push_str(c);
        joins.push_str(j);
        (columns, joins)
    })
}

/// Every row of `sql`, each column read, into an entry's 80 bytes.
fn take(conn: &Connection, sql: &str, params: impl Params, kept: &mut Vec<[i64; 10]>) -> Result<()> {
    let mut stmt = conn.prepare(sql)?;
    let columns = stmt.column_count();
    {
        // Scoped so that the rows, which borrow the statement, are finished before its status is read.
        let mut rows = stmt.query(params)?;
        while let Some(row) = rows.next()? {
            let mut entry = [0_i64; 10];
            for i in 0..columns {
                if let ValueRef::Integer(n) = row.get_ref(i)? {
                    entry[i % 10] ^= n;
                }
            }
            kept.push(entry);
        }
    }
    if stmt.get_status(StatementStatus::Sort) != 0 {
        return Err("the statement sorted: it is not the list's plan".into());
    }
    Ok(())
}

pub(super) fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let usage = "usage: list_read_probe <catalog.sqlite> <mode> [places] [rows] [seed] [scratch.sqlite]; the modes are in its docs";
    let probe = Probe { file: args.get(1).ok_or(usage)?.clone() };
    let number = |i: usize, or: u64| args.get(i).map_or(Ok(or), |s| s.replace('_', "").parse::<u64>());
    let (places, rows) = (usize::try_from(number(3, 8)?)?, usize::try_from(number(4, 200_000)?)?);
    let mut rng = Rng::new(number(5, 1)?);
    match args.get(2).map(String::as_str) {
        Some("stages") => stages(&probe, &probe.places(places, &mut rng)?, rows),
        Some("threads") => threads(&probe, places, rows, &mut rng),
        Some("idorder") => id_order(&probe, places, rows, &mut rng),
        Some("first") => first(&probe, &probe.places(places, &mut rng)?),
        Some("rows") => joined(&probe),
        Some("layout") => layout(&probe, &mut rng),
        Some("cpu") => processor(&probe, &probe.places(places, &mut rng)?, rows),
        Some("purge") => chunks::purge(&probe.file),
        Some("paging") => paging::paging(&probe, places, &mut rng),
        Some("rated") => paging::rated(&probe),
        Some("counts") => paging::counts(&probe, places),
        Some("sorted") => paging::sorted(&probe, &mut rng),
        Some("sort-build") => sorts::build(&probe, args.get(6).ok_or(usage)?, places),
        Some("sort-open") => sorts::open(&probe, args.get(6).ok_or(usage)?, places, &mut rng),
        Some("sort-upkeep") => sorts::upkeep(args.get(6).ok_or(usage)?, &mut rng),
        Some("full-made-up") => full::made_up(&probe, &mut rng),
        Some("full-fill") => full::fill(&probe, args.get(6).ok_or(usage)?, rows),
        Some("full-ties") => full::ties(&probe, args.get(6).ok_or(usage)?, places, &mut rng),
        Some("full-filter") => full::filter(&probe, args.get(6).ok_or(usage)?, &mut rng),
        Some("full-file") => full::file(args.get(6).ok_or(usage)?, rows, &mut rng),
        Some("full-apart") => full::apart(args.get(6).ok_or(usage)?, rows, &mut rng),
        _ => Err(usage.into()),
    }
}

fn stages(probe: &Probe, places: &[Place], rows: usize) -> Result<()> {
    let mut cold = [Took::default(); STAGES.len()];
    let mut warm = cold;
    for place in places {
        for n in 0..STAGES.len() {
            cold[n].add(probe.named(place, rows, n + 1, GRID_CACHE)?);
            warm[n].add(probe.named(place, rows, n + 1, GRID_CACHE)?);
        }
    }
    say!("us a row: the first read's wall; the wait this table adds; the processor time it adds; pages it adds");
    let (mut waits, mut before, mut pages) = (0.0, 0.0, 0.0);
    for (n, (name, ..)) in STAGES.iter().enumerate() {
        let (c, w) = (cold[n], warm[n]);
        let wait = c.each(c.wall) - w.each(w.wall);
        let cpu = w.each(w.cpu);
        let missed = c.misses as f64 / c.rows as f64;
        waits += wait;
        say!(
            "{name:<11} first {:6.2}  wait +{wait:5.2}  cpu +{:5.2}  pages +{:5.3}  (second wall {:5.2}, its cpu {cpu:5.2}, first's cpu {:5.2})",
            c.each(c.wall),
            cpu - before,
            missed - pages,
            w.each(w.wall),
            c.each(c.cpu),
        );
        (before, pages) = (cpu, missed);
    }
    say!("in all: wait {waits:.2}, cached read {:.2} us a row, {} rows", before, warm[0].rows);
    Ok(())
}

fn threads(probe: &Probe, rounds: usize, rows: usize, rng: &mut Rng) -> Result<()> {
    for round in 0..rounds {
        for n in [1_usize, 2, 4, 8, 12] {
            let places = probe.places(n, rng)?;
            let gate = StartGate::new(n);
            let cache = GRID_CACHE / count_u64(n);
            let start = Instant::now();
            let took = std::thread::scope(|s| {
                let running: Vec<_> = places
                    .iter()
                    .map(|place| {
                        let gate = &gate;
                        s.spawn(move || {
                            gate.wait();
                            probe.named(place, rows, STAGES.len(), cache)
                        })
                    })
                    .collect();
                running.into_iter().map(|t| t.join().map_err(|_| "a reader panicked")?).collect::<Result<Vec<Took>>>()
            })?;
            let wall = start.elapsed().as_secs_f64();
            let all: usize = took.iter().map(|t| t.rows).sum();
            // Each connection's own rate, summed: what they do while all of them run.
            let rate: f64 = took.iter().map(|t| t.rows as f64 / t.wall.as_secs_f64()).sum();
            let cpu: f64 = took.iter().map(|t| t.cpu.as_secs_f64()).sum();
            say!(
                "round {round} connections {n:>2}: {:>7.0} rows/s to the last one's end, {rate:>7.0} summed; cpu {:5.2} us a row, {:4.1} cores",
                all as f64 / wall,
                cpu * 1e6 / all as f64,
                cpu / wall,
            );
        }
    }
    Ok(())
}

fn id_order(probe: &Probe, places: usize, rows: usize, rng: &mut Rng) -> Result<()> {
    let (mut named, mut stored) = (Took::default(), Took::default());
    for _ in 0..places {
        named.add(probe.named(&probe.places(1, rng)?[0], rows, STAGES.len(), GRID_CACHE)?);
        stored.add(probe.stored(&probe.places(1, rng)?[0], rows)?);
    }
    for (name, t) in [("name order", named), ("stored order", stored)] {
        say!(
            "{name:<13} wall {:5.2}  cpu {:5.2} us a row, {:.3} pages a row, {:.0} rows/s",
            t.each(t.wall),
            t.each(t.cpu),
            t.misses as f64 / t.rows as f64,
            t.rows as f64 / t.wall.as_secs_f64()
        );
    }
    Ok(())
}

fn first(probe: &Probe, places: &[Place]) -> Result<()> {
    let mut ms = Vec::new();
    let mut again = Vec::new();
    for place in places {
        ms.push(probe.named(place, 500, STAGES.len(), GRID_CACHE)?.wall.as_secs_f64() * 1e3);
        again.push(probe.named(place, 500, STAGES.len(), GRID_CACHE)?.wall.as_secs_f64() * 1e3);
    }
    for (name, v) in [("first read", &mut ms), ("again", &mut again)] {
        v.sort_by(f64::total_cmp);
        say!("500 rows, {name}: least {:.1}, middle {:.1}, most {:.1} ms", v[0], v[v.len() / 2], v[v.len() - 1]);
    }
    Ok(())
}

fn joined(probe: &Probe) -> Result<()> {
    let conn = probe.open(8 * u64::MIB)?;
    for table in ["ratings", "file_writes", "border_marks", "verdicts", "fixes"] {
        let n: i64 =
            conn.query_row(&format!("SELECT count(*) FROM (SELECT 1 FROM {table} LIMIT 100000)"), [], |r| r.get(0))?;
        say!("{table}: {n} rows (counted to 100,000)");
    }
    let page: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    say!("page size {page}");
    Ok(())
}

/// A tree of the file (a table or an index): its leaf pages in key order, read from its interior pages alone.
struct Tree {
    name: &'static str,
    leaves: Vec<u32>,
    interior: usize,
}

const PAGE: usize = 4096;

fn page_at(file: &std::fs::File, n: u32, into: &mut [u8]) -> Result<()> {
    use std::os::windows::fs::FileExt;
    let mut at = (u64::from(n) - 1) * PAGE as u64;
    let mut filled = 0;
    while filled < into.len() {
        let got = file.seek_read(&mut into[filled..], at)?;
        if got == 0 {
            return Err("past the file's end".into());
        }
        filled += got;
        at += got as u64;
    }
    Ok(())
}

/// The children of an interior page in key order, or `None` for a leaf.
fn children(page: &[u8]) -> Option<Vec<u32>> {
    if page[0] != 5 && page[0] != 2 {
        return None;
    }
    let long = |at: usize| u32::from_be_bytes([page[at], page[at + 1], page[at + 2], page[at + 3]]);
    let cells = usize::from(u16::from_be_bytes([page[3], page[4]]));
    let mut all: Vec<u32> =
        (0..cells).map(|i| long(usize::from(u16::from_be_bytes([page[12 + 2 * i], page[13 + 2 * i]])))).collect();
    all.push(long(8));
    Some(all)
}

fn tree(file: &std::fs::File, conn: &Connection, name: &'static str) -> Result<Tree> {
    let root: u32 = conn.query_row("SELECT rootpage FROM sqlite_schema WHERE name = ?1", [name], |r| r.get(0))?;
    let mut page = vec![0_u8; PAGE];
    let (mut level, mut interior) = (vec![root], 0);
    loop {
        // Every leaf is at one depth, so the first page of a level tells what the level is.
        page_at(file, level[0], &mut page)?;
        if children(&page).is_none() {
            return Ok(Tree { name, leaves: level, interior });
        }
        let mut next = Vec::new();
        for n in level {
            page_at(file, n, &mut page)?;
            next.extend(children(&page).ok_or("a leaf among interior pages")?);
            interior += 1;
        }
        level = next;
    }
}

/// Where the list's pages are in the file, and what reading them ahead in blocks gives.
fn layout(probe: &Probe, rng: &mut Rng) -> Result<()> {
    let conn = probe.open(8 * u64::MIB)?;
    let file = std::fs::File::open(&probe.file)?;
    let start = Instant::now();
    let mut all = 0;
    for name in ["links_mn", "links", "files", "analysis"] {
        let t = tree(&file, &conn, name)?;
        let n = t.leaves.len();
        all += n;
        let share = |f: &dyn Fn(i64) -> bool| {
            let near = t.leaves.windows(2).filter(|w| f(i64::from(w[1]) - i64::from(w[0]))).count();
            100.0 * near as f64 / n as f64
        };
        // Of the 256 KB blocks that a stretch of 4,096 leaves (16 MB) falls in: how much of each is the stretch's.
        let (mut stretches, mut blocks) = (0, 0);
        for stretch in t.leaves.chunks(4096) {
            let mut b: Vec<u32> = stretch.iter().map(|p| (p - 1) / 64).collect();
            b.sort_unstable();
            b.dedup();
            blocks += b.len();
            stretches += 1;
        }
        say!(
            "{:<9} {n:>8} leaf pages ({:4.1} GB), {} above them; the next leaf is the next page {:4.1}%, 2 to 16 on {:4.1}%, \
             further on {:4.1}%, back {:4.1}%; 16 MB of leaves lie in {:5.1} MB of 256 KB blocks",
            t.name,
            n as f64 * PAGE as f64 / 1e9,
            t.interior,
            share(&|d| d == 1),
            share(&|d| (2..=16).contains(&d)),
            share(&|d| d > 16),
            share(&|d| d < 0),
            blocks as f64 / f64::from(stretches) * 0.262_144,
        );
        // The same count of leaves read a page at a time in key order, then (elsewhere) in blocks of what lies together.
        let take = 12_000.min(n / 4);
        let mut page = vec![0_u8; PAGE];
        let from = rng.below(n - take);
        let one = Instant::now();
        for &p in &t.leaves[from..from + take] {
            page_at(&file, p, &mut page)?;
        }
        let one = one.elapsed();
        let from = rng.below(n - take);
        let (mut reads, mut bytes) = (0, 0);
        let mut block = vec![0_u8; 256 * PAGE];
        let ahead = Instant::now();
        // 1,024 leaves ahead, sorted by place; pages up to 64 KB apart go in one read of at most 1 MB.
        for window in t.leaves[from..from + take].chunks(1024) {
            let mut w = window.to_vec();
            w.sort_unstable();
            let mut i = 0;
            while i < w.len() {
                let mut j = i;
                while j + 1 < w.len() && w[j + 1] - w[j] <= 16 && w[j + 1] - w[i] < 256 {
                    j += 1;
                }
                let len = (w[j] - w[i] + 1) as usize * PAGE;
                page_at(&file, w[i], &mut block[..len])?;
                (reads, bytes) = (reads + 1, bytes + len);
                i = j + 1;
            }
        }
        let ahead = ahead.elapsed();
        say!(
            "          {take} leaves: one at a time {:6.1} us each; in blocks {:6.1} us each ({reads} reads, {:.2} times the bytes)",
            one.as_secs_f64() * 1e6 / take as f64,
            ahead.as_secs_f64() * 1e6 / take as f64,
            bytes as f64 / (take * PAGE) as f64,
        );
    }
    say!(
        "the four trees: {all} leaf pages, {:.1} GB; mapped in {:.1} s",
        all as f64 * PAGE as f64 / 1e9,
        start.elapsed().as_secs_f64()
    );
    Ok(())
}

/// The processor time of the list's statement, by what is left out of it, on rows already in memory.
fn processor(probe: &Probe, places: &[Place], rows: usize) -> Result<()> {
    let (full_columns, _) = built(STAGES.len());
    let base: String = STAGES.iter().take(5).map(|s| s.2).collect();
    let marks = [
        ("ratings", " LEFT JOIN ratings r ON r.file_id = f.id"),
        ("file_writes", " LEFT JOIN file_writes w ON w.file_id = f.id AND w.kind = 'rotation'"),
        ("border_marks", " LEFT JOIN border_marks m ON m.file_id = f.id"),
        ("verdicts", " LEFT JOIN verdicts v ON v.file_id = f.id"),
        ("fixes", " LEFT JOIN fixes x ON x.file_id = f.id"),
    ];
    let without = |skip: Option<usize>| {
        let mut columns = full_columns.clone();
        let mut joins = base.clone();
        for (i, (_, join)) in marks.iter().enumerate() {
            if skip == Some(i) || skip == Some(99) {
                let column = ["r.rating", "w.value", "m.file_id", "v.verdict", "x.file_id"][i];
                columns = columns.replace(column, "NULL");
            } else {
                joins.push_str(join);
            }
        }
        (columns, joins)
    };
    let mut kinds: Vec<(String, (String, String), bool)> = vec![("the whole statement".into(), without(None), true)];
    kinds.push(("the same, its columns not read".into(), without(None), false));
    kinds.extend(marks.iter().enumerate().map(|(i, (n, _))| (format!("without {n}"), without(Some(i)), true)));
    kinds.push(("without the five".into(), without(Some(99)), true));
    kinds.push(("the name index alone".into(), ("l.id".into(), String::new()), true));
    let mut totals = vec![Took::default(); kinds.len()];
    let mut reopened = Took::default();
    let mut warm = Took::default();
    for place in places {
        let conn = probe.open(u64::GIB)?;
        let run = |conn: &Connection, (columns, joins): &(String, String), read: bool| -> Result<Took> {
            let (before, cpu0, wall) = (misses(conn)?, cpu(), Instant::now());
            let mut kept = Vec::with_capacity(rows);
            let sql = |of: &str, order: &str, left: usize| {
                format!(
                    "SELECT {columns} FROM {NAMED}{joins} WHERE l.missing = 0 AND {of} ORDER BY {order}path_name_key(l.name), l.id LIMIT {left}"
                )
            };
            take_if(
                conn,
                &sql("mf.id = ?1 AND path_name_key(l.name) >= ?2", "", rows),
                (place.mid, &place.name),
                &mut kept,
                read,
            )?;
            let left = rows - kept.len();
            if left > 0 {
                take_if(conn, &sql("mf.key > ?1", "mf.key, ", left), [&place.folder], &mut kept, read)?;
            }
            Ok(Took {
                wall: wall.elapsed(),
                cpu: cpu().saturating_sub(cpu0),
                misses: misses(conn)? - before,
                rows: kept.len(),
            })
        };
        warm.add(run(&conn, &kinds[0].1, true)?);
        for ((_, statement, read), total) in kinds.iter().zip(&mut totals) {
            total.add(run(&conn, statement, *read)?);
        }
        reopened.add(run(&probe.open(GRID_CACHE)?, &kinds[0].1, true)?);
    }
    say!(
        "the warm-up runs, not in the totals: {:5.2} us a row (wall {:5.2}, {:.4} pages a row)",
        warm.each(warm.cpu),
        warm.each(warm.wall),
        warm.misses as f64 / warm.rows as f64
    );
    for ((name, ..), t) in kinds.iter().zip(&totals) {
        say!(
            "{name:<32} {:5.2} us a row (wall {:5.2}, {:.4} pages a row)",
            t.each(t.cpu),
            t.each(t.wall),
            t.misses as f64 / t.rows as f64
        );
    }
    let pages = reopened.misses as f64 / reopened.rows as f64;
    say!(
        "from Windows' file cache          {:5.2} us a row ({pages:.4} pages a row): {:.1} us a page for the read call",
        reopened.each(reopened.cpu),
        (reopened.each(reopened.cpu) - totals[0].each(totals[0].cpu)) / pages,
    );
    Ok(())
}

fn take_if(conn: &Connection, sql: &str, params: impl Params, kept: &mut Vec<[i64; 10]>, read: bool) -> Result<()> {
    if read {
        return take(conn, sql, params, kept);
    }
    let mut stmt = conn.prepare(sql)?;
    let mut rows = stmt.query(params)?;
    while rows.next()?.is_some() {
        kept.push([0; 10]);
    }
    Ok(())
}

/// A table's leaves with the greatest rowid each can hold, in key order.
fn keyed_leaves(file: &std::fs::File, conn: &Connection, name: &str) -> Result<Vec<(i64, u32)>> {
    let root: u32 = conn.query_row("SELECT rootpage FROM sqlite_schema WHERE name = ?1", [name], |r| r.get(0))?;
    let mut page = vec![0_u8; PAGE];
    let mut level = vec![(i64::MAX, root)];
    loop {
        page_at(file, level[0].1, &mut page)?;
        if children(&page).is_none() {
            return Ok(level);
        }
        let mut next = Vec::new();
        for (upper, n) in level {
            page_at(file, n, &mut page)?;
            let below = children(&page).ok_or("a leaf among interior pages")?;
            let cells = below.len() - 1;
            for (i, child) in below.into_iter().enumerate() {
                let key = if i < cells {
                    let at = usize::from(u16::from_be_bytes([page[12 + 2 * i], page[13 + 2 * i]]));
                    varint(&page[at + 4..]).0
                } else {
                    upper
                };
                next.push((key, child));
            }
        }
        level = next;
    }
}

/// A SQLite varint and its length.
fn varint(b: &[u8]) -> (i64, usize) {
    let mut v = 0_u64;
    for (i, byte) in b.iter().take(8).enumerate() {
        v = v << 7 | u64::from(byte & 0x7f);
        if *byte < 0x80 {
            return (v.cast_signed(), i + 1);
        }
    }
    ((v << 8 | u64::from(b[8])).cast_signed(), 9)
}

/// The rowid at the end of the first entry of an index's leaf.
fn first_rowid(page: &[u8]) -> i64 {
    let at = usize::from(u16::from_be_bytes([page[8], page[9]]));
    let (_, n) = varint(&page[at..]);
    let record = &page[at + n..];
    let (header, mut h) = varint(record);
    let mut body = usize::try_from(header).unwrap_or(0);
    let (mut last, mut from) = (0, 0);
    while h < usize::try_from(header).unwrap_or(0) {
        let (kind, n) = varint(&record[h..]);
        h += n;
        (last, from) = (kind, body);
        body += match kind {
            0 | 8 | 9 => 0,
            1..=4 => usize::try_from(kind).unwrap_or(0),
            5 => 6,
            6 | 7 => 8,
            k => usize::try_from((k - 12) / 2).unwrap_or(0),
        };
    }
    match last {
        9 => 1,
        8 => 0,
        _ => record[from..body].iter().fold(0, |v, &b| v << 8 | i64::from(b)),
    }
}

fn leaves_of(map: &[(i64, u32)], ids: &[i64]) -> Vec<u32> {
    let mut pages: Vec<u32> = ids.iter().map(|id| map[map.partition_point(|(upper, _)| upper < id)].1).collect();
    pages.dedup();
    pages
}
