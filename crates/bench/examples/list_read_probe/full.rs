//! The tables of `docs/plans/PAGED_GRID_PLAN.md` Phase 1 in a scratch file: every present link's range, folder id and sort
//! values (numbers only; no name or path), with the plan's fourteen indexes made on the empty table. The catalog is only
//! read, but by `made_up`. A made-up library of a few million photos does (`first_import_probe` makes one): the cost of a
//! photo and of a range is the same there, and `RANGE_ROWS` sets how many ranges the library has.
//!
//! - `made_up`: gives a made-up library the pixel sizes, dates and types that its files have no analysis for.
//! - `fill`: the first fill: ranges in name order, in turns of a given number of photos, through a write-ahead log.
//! - `file`: photos filed afterwards, changed ones, and a range split.
//! - `apart`: the same with a table for each sort, filed one sort after another.
//! - `ties`: pages in the order of a value many photos share, with the photos of one value in name order as the list has
//!   them, against reading the folder and sorting it.
//! - `filter`: the first page of filters that keep from one photo in ten to one in a million.

use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use super::chunks::{Plan, drop_cache, range_rows};
use super::sorts::{Folders, Scope, spread};
use super::*;
use pg_dbfile::expect_rows;
use pg_model::containers::{MapExt as _, SetExt as _};
use pg_model::num::{f64_to_i64, signed};

const PAGE_ROWS: usize = 200;
/// A folder of up to this many photos is read and sorted in memory (the plan's 3.2), so the index is not asked for it.
const SORTED_IN_MEMORY: usize = 16_384;
/// The values of a row after its link: range, folder, then the sorts' values.
const VALUES: usize = 14;

const TABLES: &str = "
CREATE TABLE r(link INTEGER PRIMARY KEY, range INTEGER NOT NULL, folder INTEGER NOT NULL, ext INTEGER, size INTEGER,
    modified INTEGER, created INTEGER, taken INTEGER, width INTEGER, height INTEGER, rating INTEGER, duration INTEGER,
    frames INTEGER, verdict INTEGER, border INTEGER);
CREATE INDEX r_ext ON r(range, ext, folder);
CREATE INDEX r_size ON r(range, size, folder);
CREATE INDEX r_modified ON r(range, modified, folder, (taken IS NULL));
CREATE INDEX r_created ON r(range, created, folder);
CREATE INDEX r_megapixels ON r(range, width * height, folder);
CREATE INDEX r_width ON r(range, width, folder);
CREATE INDEX r_height ON r(range, height, folder);
CREATE INDEX r_shape ON r(range, 1000000 * width / height, folder);
CREATE INDEX r_taken ON r(range, taken, folder) WHERE taken IS NOT NULL;
CREATE INDEX r_rating ON r(range, rating, folder) WHERE rating IS NOT NULL;
CREATE INDEX r_duration ON r(range, duration, folder) WHERE duration IS NOT NULL;
CREATE INDEX r_frames ON r(range, frames, folder) WHERE frames > 1;
CREATE INDEX r_verdict ON r(range, verdict, folder) WHERE verdict IS NOT NULL;
CREATE INDEX r_border ON r(range, border, folder) WHERE border IS NOT NULL;
CREATE TABLE counts(sort INTEGER, range INTEGER, step INTEGER, n INTEGER NOT NULL, PRIMARY KEY(sort, range, step)) WITHOUT ROWID;";

const ADD: &str = "INSERT INTO r VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)";
const COUNT: &str =
    "INSERT INTO counts VALUES (?1, ?2, ?3, ?4) ON CONFLICT(sort, range, step) DO UPDATE SET n = n + excluded.n";

type Row = (i64, [Option<i64>; VALUES]);

/// The step of a sort's value that the scrollbar counts by: the value itself for a type and a side, a day for a time, and
/// an eighth of a doubling for a size.
fn steps(row: &Row) -> [(i64, Option<i64>); 8] {
    const DAY: i64 = 864_000_000_000;
    let v = &row.1;
    let eighths = |n: i64| f64_to_i64(signed(n.max(1)).log2() * 8.0);
    let sides = v[7].zip(v[8]);
    [
        (0, v[2]),
        (1, v[3].map(eighths)),
        (2, v[4].map(|t| t.div_euclid(DAY))),
        (3, v[5].map(|t| t.div_euclid(DAY))),
        (4, sides.map(|(w, h)| eighths(w * h))),
        (5, v[7]),
        (6, v[8]),
        (7, sides.filter(|s| s.1 > 0).map(|(w, h)| eighths(1_000_000 * w / h))),
    ]
}

/// One turn: these photos filed in one transaction, with their counts. How long it took, and the part the counts took.
fn turn(conn: &Connection, rows: &[Row]) -> Result<(f64, f64)> {
    let start = Instant::now();
    conn.execute_batch("BEGIN IMMEDIATE")?;
    {
        let mut add = conn.prepare_cached(ADD)?;
        for (link, values) in rows {
            add.raw_bind_parameter(1, link)?;
            for (i, value) in values.iter().enumerate() {
                add.raw_bind_parameter(i + 2, value)?;
            }
            expect_rows(add.raw_execute()?, 1, format_args!("the row of link {link}"))?;
        }
    }
    let counting = Instant::now();
    let mut counts: BTreeMap<(i64, i64, i64), i64> = BTreeMap::new();
    for row in rows {
        for (sort, step) in steps(row) {
            *counts.entry((sort, row.1[0].unwrap_or(0), step.unwrap_or(i64::MIN))).or_default() += 1;
        }
    }
    let mut count = conn.prepare_cached(COUNT)?;
    for ((sort, range, step), n) in counts {
        expect_rows(count.execute((sort, range, step, n))?, 1, "a step's count")?;
    }
    let counted = counting.elapsed().as_secs_f64();
    conn.execute_batch("COMMIT")?;
    Ok((start.elapsed().as_secs_f64(), counted))
}

fn writer(scratch: &str) -> Result<Connection> {
    let conn = Connection::open(scratch)?;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL")?;
    pg_dbfile::set_cache_size(&conn, 64 * u64::MIB)?;
    Ok(conn)
}

/// Gives the files of a made-up library an analysis each, and their links a type. Refuses a catalog with any analysis: a real
/// library has some. The triggers are set aside meanwhile, as nothing read here is kept by them.
pub(super) fn made_up(probe: &Probe, rng: &mut Rng) -> Result<()> {
    /// Pixel sizes, with the share of the photos (in a hundred) that have them; the others have one of their own.
    const SHAPES: [(i64, i64, usize); 8] = [
        (4032, 3024, 18),
        (3024, 4032, 14),
        (1920, 1080, 9),
        (1080, 1920, 8),
        (6000, 4000, 7),
        (1080, 1350, 6),
        (2048, 1536, 5),
        (1080, 1080, 5),
    ];
    if !probe.file.contains("scratch") {
        return Err("only on a scratch catalog: rows are written to it".into());
    }
    let mut conn = pg_catalog::fixture::open_raw(std::path::Path::new(&probe.file), PathRules::Windows)?;
    if conn.query_row("SELECT EXISTS (SELECT 1 FROM analysis)", [], |r| r.get(0))? {
        return Err("the catalog has analyses: it is not a made-up library as it was made".into());
    }
    let start = Instant::now();
    let types = ["jpg", "png", "webp", "gif"]
        .map(|t| pg_model::media::Ext::of(t).map(pg_model::media::Ext::code))
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or("a type without a code")?;
    let tx = conn.transaction()?;
    let triggers: Vec<(String, String)> = tx
        .prepare("SELECT name, sql FROM sqlite_schema WHERE type = 'trigger' ORDER BY rowid")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (name, _) in &triggers {
        tx.execute_batch(&format!("DROP TRIGGER \"{name}\""))?;
    }
    let files: i64 = tx.query_row("SELECT max(id) FROM files", [], |r| r.get(0))?;
    let mut typed_links = 0;
    {
        let mut analyse = tx.prepare(
            "INSERT INTO analysis(file_id, version, size, mtime, rotation, kind, content_gen, analyzed, width, height, frames, taken)
             SELECT id, 1, size, mtime, 0, kind, content_gen, 0, ?2, ?3, 1, ?4 FROM files WHERE id = ?1",
        )?;
        let mut typed = tx.prepare("UPDATE links SET ext = ?2 WHERE file_id = ?1")?;
        for id in 1..=files {
            let mut at = rng.below(100);
            let shape = SHAPES.iter().find(|s| {
                let here = at < s.2;
                at = at.saturating_sub(s.2);
                here
            });
            let (width, height) = match shape {
                Some((w, h, _)) => (*w, *h),
                None => (i64::try_from(200 + rng.below(6000))?, i64::try_from(200 + rng.below(6000))?),
            };
            let taken =
                if rng.below(10) < 7 { Some(i64::try_from(1_200_000_000 + rng.below(600_000_000))?) } else { None };
            expect_rows(analyse.execute((id, width, height, taken))?, 1, format_args!("the analysis of file {id}"))?;
            let kind = match rng.below(100) {
                0..=79 => 0,
                80..=91 => 1,
                92..=97 => 2,
                _ => 3,
            };
            if kind > 0 {
                typed_links += typed.execute((id, types[kind]))?;
            }
        }
    }
    for (_, sql) in &triggers {
        tx.execute_batch(sql)?;
    }
    tx.commit()?;
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    say!("{files} files made up in {:.0} s, {typed_links} links typed", start.elapsed().as_secs_f64());
    Ok(())
}

pub(super) fn fill(probe: &Probe, scratch: &str, each: usize) -> Result<()> {
    const COLUMNS: &str = "l.id, l.folder_id, l.ext, f.size, f.mtime, f.created, a.taken, a.width, a.height, r.rating, \
                           a.duration_ms, a.frames, v.verdict";
    const JOINS: &str =
        " CROSS JOIN files f ON f.id = l.file_id LEFT JOIN analysis a ON a.file_id = f.id AND a.error IS NULL
                          LEFT JOIN ratings r ON r.file_id = f.id LEFT JOIN verdicts v ON v.file_id = f.id";
    let plan = Plan::new(probe)?;
    if std::path::Path::new(scratch).exists() {
        return Err(format!("{scratch} exists").into());
    }
    let out = writer(scratch)?;
    out.execute_batch(TABLES)?;
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    let (send, receive) = mpsc::sync_channel::<(usize, Vec<Row>)>(4);
    let (mut rows, mut writing, mut counting, mut turns) = (0_usize, 0.0, 0.0, Vec::new());
    std::thread::scope(|s| -> Result<()> {
        let readers: Vec<_> = (0..8)
            .map(|_| {
                let (send, next, plan) = (send.clone(), &next, &plan);
                s.spawn(move || -> Result<()> {
                    let conn = probe.open(16 * u64::MIB)?;
                    let file = std::fs::File::open(&probe.file)?;
                    loop {
                        let n = next.fetch_add(1, Ordering::Relaxed);
                        let Some(chunk) = plan.chunks.get(n) else { return Ok(()) };
                        plan.read_ahead(&conn, &file, chunk, true)?;
                        let mut found: Vec<Row> = Vec::new();
                        chunk.read(&conn, COLUMNS, JOINS, |r| {
                            let mut values = [None; VALUES];
                            values[0] = Some(i64::try_from(n)?);
                            for (i, value) in values[1..13].iter_mut().enumerate() {
                                *value = r.get(i + 1)?;
                            }
                            found.push((r.get(0)?, values));
                            Ok(())
                        })?;
                        if send.send((n, found)).is_err() {
                            return Ok(());
                        }
                    }
                })
            })
            .collect();
        drop(send);
        let (mut waiting, mut due, mut part) = (BTreeMap::new(), 0, (0_usize, 0.0));
        for (n, found) in receive {
            waiting.put_new(n, found);
            while let Some(found) = waiting.remove(&due) {
                for some in found.chunks(each) {
                    let (took, counted) = turn(&out, some)?;
                    writing += took;
                    counting += counted;
                    part = (part.0 + some.len(), part.1 + took);
                    turns.push(took * 1e3);
                }
                rows += found.len();
                due += 1;
                if due % 100 == 0 {
                    say!(
                        "  {due} ranges, {rows} photos, {:.0} s; the last 100: {:.1} us a photo to write",
                        start.elapsed().as_secs_f64(),
                        part.1 * 1e6 / part.0 as f64
                    );
                    part = (0, 0.0);
                }
            }
        }
        readers.into_iter().try_for_each(|r| r.join().map_err(|_| "a reader panicked")?)
    })?;
    let total = start.elapsed().as_secs_f64();
    let t = Instant::now();
    out.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    say!(
        "filled: {rows} photos of {} in {total:.0} s, {:.0} s of it writing ({:.1} us a photo, {:.1} of them the counts); \
         folding the log at the end {:.1} s",
        plan.rows,
        writing,
        writing * 1e6 / rows as f64,
        counting * 1e6 / rows as f64,
        t.elapsed().as_secs_f64()
    );
    spread(&format!("a turn of {each} photos"), turns)?;
    out.execute_batch("PRAGMA journal_mode = DELETE")?;
    sizes(scratch, rows)
}

/// What each table and index takes.
pub(super) fn sizes(scratch: &str, rows: usize) -> Result<()> {
    let conn = Connection::open(scratch)?;
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_schema ORDER BY type DESC, rowid")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let file = std::fs::File::open(scratch)?;
    for name in names {
        let pages = pages_of(&file, &conn, &name)?;
        let bytes = pages as f64 * PAGE as f64;
        say!("  {name:<14} {:6.2} GB, {:5.1} bytes a photo", bytes / 1e9, bytes / rows as f64);
    }
    let bytes = std::fs::metadata(scratch)?.len() as f64;
    say!("  the file       {:6.2} GB, {:5.1} bytes a photo", bytes / 1e9, bytes / rows as f64);
    Ok(())
}

/// The pages of a tree: its interior pages are read, and their children counted.
fn pages_of(file: &std::fs::File, conn: &Connection, name: &str) -> Result<usize> {
    let root: u32 = conn.query_row("SELECT rootpage FROM sqlite_schema WHERE name = ?1", [name], |r| r.get(0))?;
    let mut page = vec![0_u8; PAGE];
    let (mut level, mut pages) = (vec![root], 1);
    loop {
        let mut next = Vec::new();
        for n in &level {
            page_at(file, *n, &mut page)?;
            match children(&page) {
                Some(below) => next.extend(below),
                None => return Ok(pages),
            }
        }
        pages += next.len();
        level = next;
    }
}

/// Rows like those of `range`, under new link ids, taken from the scratch file itself.
fn like(conn: &Connection, range: i64, n: usize, link: &mut i64) -> Result<Vec<Row>> {
    let mut stmt = conn.prepare_cached(
        "SELECT * FROM r WHERE link IN (SELECT link FROM r INDEXED BY r_ext WHERE range = ?1 LIMIT ?2)",
    )?;
    let mut rows = stmt.query((range, i64::try_from(n)?))?;
    let mut found = Vec::with_capacity(n);
    while let Some(r) = rows.next()? {
        let mut values = [None; VALUES];
        for (i, value) in values.iter_mut().enumerate() {
            *value = r.get(i + 1)?;
        }
        *link += 1;
        found.push((*link, values));
    }
    Ok(found)
}

pub(super) fn file(scratch: &str, each: usize, rng: &mut Rng) -> Result<()> {
    let read = Connection::open(scratch)?;
    let ranges: i64 = read.query_row("SELECT max(range) + 1 FROM r INDEXED BY r_ext", [], |r| r.get(0))?;
    let some = |rng: &mut Rng| -> Result<i64> { Ok(i64::try_from(rng.below(usize::try_from(ranges)?))?) };
    let mut link = 1_i64 << 40;
    for (what, places, of_each) in [
        ("200,000 new photos in 10 places", 10, 20_000),
        ("100,000 new photos in 100 places", 100, 1_000),
        ("50,000 new photos all over the library", 5_000, 10),
    ] {
        let mut new = Vec::new();
        for _ in 0..places {
            new.extend(like(&read, some(rng)?, of_each, &mut link)?);
        }
        // As a scan that found them in the order of their folders; the small batches come as they were drawn.
        let conn = writer(scratch)?;
        let (mut turns, mut counting) = (Vec::new(), 0.0);
        for rows in new.chunks(each) {
            let (took, counted) = turn(&conn, rows)?;
            turns.push(took * 1e3);
            counting += counted;
        }
        let total: f64 = turns.iter().sum();
        say!(
            "{what}: {:.1} us a photo, {:.1} of them the counts",
            total * 1e3 / new.len() as f64,
            counting * 1e6 / new.len() as f64
        );
        spread(&format!("    a turn of {each}"), turns)?;
    }
    // Photos changed one at a time, as a rating is, and then in turns: taken out, and filed again with another time.
    let max: i64 = read.query_row("SELECT max(link) FROM r WHERE link < 1 << 40", [], |r| r.get(0))?;
    let mut pick = |n: usize| -> Result<Vec<Row>> {
        let mut found = Vec::with_capacity(n);
        let mut stmt = read.prepare_cached("SELECT * FROM r WHERE link >= ?1 ORDER BY link LIMIT 1")?;
        for _ in 0..n {
            found.push(stmt.query_row([i64::try_from(rng.below(usize::try_from(max)?))?], |r| {
                let mut values = [None; VALUES];
                for (i, value) in values.iter_mut().enumerate() {
                    *value = r.get(i + 1)?;
                }
                Ok((r.get(0)?, values))
            })?);
        }
        Ok(found)
    };
    let (single, many) = (pick(300)?, pick(50_000)?);
    for (what, photos, at_once) in
        [("one photo changed", &single, 1), ("photos changed, in turns", &many, each.min(500))]
    {
        let conn = writer(scratch)?;
        let mut turns = Vec::new();
        for rows in photos.chunks(at_once) {
            let start = Instant::now();
            conn.execute_batch("BEGIN IMMEDIATE")?;
            for (link, mut values) in rows.iter().copied() {
                if conn.prepare_cached("DELETE FROM r WHERE link = ?1")?.execute([link])? == 0 {
                    continue;
                }
                values[4] = values[4].map(|t| t + 10_000_000);
                let mut add = conn.prepare_cached(ADD)?;
                add.raw_bind_parameter(1, link)?;
                for (i, value) in values.iter().enumerate() {
                    add.raw_bind_parameter(i + 2, value)?;
                }
                expect_rows(add.raw_execute()?, 1, format_args!("the row of link {link}"))?;
            }
            conn.execute_batch("COMMIT")?;
            turns.push(start.elapsed().as_secs_f64() * 1e3);
        }
        let total: f64 = turns.iter().sum();
        say!("{what}: {:.0} us a photo", total * 1e3 / photos.len() as f64);
        spread(&format!("    {at_once} at once"), turns)?;
    }
    // A split: half of a range takes a new range.
    let conn = writer(scratch)?;
    let range = some(rng)?;
    let half: Vec<i64> = read
        .prepare("SELECT link FROM r INDEXED BY r_ext WHERE range = ?1")?
        .query_map([range], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let half = &half[half.len() / 2..];
    let mut turns = Vec::new();
    for links in half.chunks(each) {
        let start = Instant::now();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        for link in links {
            let moved = conn.prepare_cached("UPDATE r SET range = ?2 WHERE link = ?1")?.execute((link, ranges))?;
            expect_rows(moved, 1, format_args!("the range of link {link}"))?;
        }
        conn.execute_batch("COMMIT")?;
        turns.push(start.elapsed().as_secs_f64() * 1e3);
    }
    let total: f64 = turns.iter().sum();
    say!(
        "a split moves {} photos: {:.1} s, {:.1} us a photo",
        half.len(),
        total / 1e3,
        total * 1e3 / half.len() as f64
    );
    spread(&format!("    a turn of {each}"), turns)?;
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    drop(read);
    conn.execute_batch("PRAGMA journal_mode = DELETE")?;
    Ok(())
}

/// The other way to keep the sorts: a table for each, filed one sort after another, so that a turn writes neighbouring
/// pages of one tree and not a few entries in each of ten. `scratch` is a filled file, whose photos are taken as they are;
/// the tables go in a file beside it.
pub(super) fn apart(scratch: &str, each: usize, rng: &mut Rng) -> Result<()> {
    type Value = fn(&[Option<i64>; VALUES]) -> Option<i64>;
    const SORTS: [(&str, Value); 9] = [
        ("ext", |v| v[2]),
        ("size", |v| v[3]),
        ("modified", |v| v[4]),
        ("created", |v| v[5]),
        ("taken", |v| v[6]),
        ("width", |v| v[7]),
        ("height", |v| v[8]),
        ("megapixels", |v| Some(v[7]? * v[8]?)),
        ("shape", |v| Some(1_000_000 * v[7]? / v[8]?)),
    ];
    /// Files `rows` in every table, `each` entries in a transaction. How long each took, in ms.
    fn filed(conn: &Connection, rows: &[Row], each: usize) -> Result<Vec<f64>> {
        let mut turns = Vec::new();
        let mut by_link: Vec<&Row> = rows.iter().collect();
        by_link.sort_unstable_by_key(|row| row.0);
        for some in by_link.chunks(each) {
            let start = Instant::now();
            conn.execute_batch("BEGIN IMMEDIATE")?;
            let mut add = conn.prepare_cached("INSERT INTO v VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)")?;
            for (link, v) in some {
                let added = add.execute((link, v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8]))?;
                expect_rows(added, 1, format_args!("the values of link {link}"))?;
            }
            conn.execute_batch("COMMIT")?;
            turns.push(start.elapsed().as_secs_f64() * 1e3);
        }
        for (name, value) in SORTS {
            let mut entries: Vec<_> =
                rows.iter().filter_map(|(link, v)| Some((v[0]?, value(v)?, v[1]?, *link))).collect();
            entries.sort_unstable();
            for some in entries.chunks(each) {
                let start = Instant::now();
                conn.execute_batch("BEGIN IMMEDIATE")?;
                let mut add = conn.prepare_cached(&format!("INSERT INTO s_{name} VALUES (?1, ?2, ?3, ?4)"))?;
                for entry in some {
                    expect_rows(add.execute(*entry)?, 1, format_args!("the {name} entry of link {}", entry.3))?;
                }
                conn.execute_batch("COMMIT")?;
                turns.push(start.elapsed().as_secs_f64() * 1e3);
            }
        }
        Ok(turns)
    }
    let said = |what: &str, photos: usize, turns: Vec<f64>| -> Result<()> {
        say!("{what}: {:.1} us a photo", turns.iter().sum::<f64>() * 1e3 / photos as f64);
        spread(&format!("    a turn of {each} entries"), turns)
    };

    let read = Connection::open_with_flags(scratch, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    pg_dbfile::set_cache_size(&read, 256 * u64::MIB)?;
    let ranges: i64 = read.query_row("SELECT max(range) + 1 FROM r INDEXED BY r_ext", [], |r| r.get(0))?;
    let to = format!("{scratch}.apart");
    if std::path::Path::new(&to).exists() {
        return Err(format!("{to} exists").into());
    }
    let conn = writer(&to)?;
    conn.execute_batch(
        "CREATE TABLE v(link INTEGER PRIMARY KEY, range INTEGER, folder INTEGER, ext INTEGER, size INTEGER, modified INTEGER,
             created INTEGER, taken INTEGER, width INTEGER, height INTEGER)",
    )?;
    for (name, _) in SORTS {
        conn.execute_batch(&format!(
            "CREATE TABLE s_{name}(range INTEGER, value INTEGER, folder INTEGER, link INTEGER,
                 PRIMARY KEY(range, value, folder, link)) WITHOUT ROWID"
        ))?;
    }
    let (mut turns, mut photos) = (Vec::new(), 0);
    for range in 0..ranges {
        let mut stmt = read.prepare_cached("SELECT * FROM r INDEXED BY r_ext WHERE range = ?1 AND link < 1 << 40")?;
        let rows = stmt
            .query_map([range], |r| {
                let mut values = [None; VALUES];
                for (i, value) in values.iter_mut().enumerate() {
                    *value = r.get(i + 1)?;
                }
                Ok((r.get(0)?, values))
            })?
            .collect::<rusqlite::Result<Vec<Row>>>()?;
        photos += rows.len();
        turns.extend(filed(&conn, &rows, each)?);
    }
    said(&format!("filled: {photos} photos in {ranges} ranges"), photos, turns)?;

    let mut link = 1_i64 << 41;
    let some = |rng: &mut Rng| -> Result<i64> { Ok(i64::try_from(rng.below(usize::try_from(ranges)?))?) };
    for (what, places, of_each) in [
        ("200,000 new photos in 10 places", 10, 20_000),
        ("100,000 new photos in 100 places", 100, 1_000),
        ("50,000 new photos all over the library", 5_000, 10),
    ] {
        let mut new = Vec::new();
        for _ in 0..places {
            new.extend(like(&read, some(rng)?, of_each, &mut link)?);
        }
        said(what, new.len(), filed(&conn, &new, each)?)?;
    }

    // Photos given another time: their row and their entry in that one sort.
    let max: i64 = conn.query_row("SELECT max(link) FROM v WHERE link < 1 << 40", [], |r| r.get(0))?;
    for (what, n, at_once) in [("one photo changed", 300, 1), ("50,000 photos changed", 50_000, each)] {
        let mut picked: Vec<i64> =
            (0..n).map(|_| Ok(i64::try_from(rng.below(usize::try_from(max)?))?)).collect::<Result<_>>()?;
        picked.sort_unstable();
        picked.dedup();
        let mut turns = Vec::new();
        for some in picked.chunks(at_once) {
            let start = Instant::now();
            conn.execute_batch("BEGIN IMMEDIATE")?;
            let mut was = Vec::with_capacity(some.len());
            for link in some {
                was.extend(
                    conn.prepare_cached("SELECT range, modified, folder, link FROM v WHERE link = ?1")?
                        .query_map([link], |r| {
                            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?))
                        })?
                        .collect::<rusqlite::Result<Vec<_>>>()?,
                );
            }
            was.sort_unstable();
            for (range, time, folder, link) in was {
                let now = time + 10_000_000;
                let changed =
                    conn.prepare_cached("UPDATE v SET modified = ?2 WHERE link = ?1")?.execute((link, now))?;
                expect_rows(changed, 1, format_args!("the values of link {link}"))?;
                let removed = conn
                    .prepare_cached(
                        "DELETE FROM s_modified WHERE range = ?1 AND value = ?2 AND folder = ?3 AND link = ?4",
                    )?
                    .execute((range, time, folder, link))?;
                expect_rows(removed, 1, format_args!("the old entry of link {link}"))?;
                let added = conn
                    .prepare_cached("INSERT INTO s_modified VALUES (?1, ?2, ?3, ?4)")?
                    .execute((range, now, folder, link))?;
                expect_rows(added, 1, format_args!("the new entry of link {link}"))?;
            }
            conn.execute_batch("COMMIT")?;
            turns.push(start.elapsed().as_secs_f64() * 1e3);
        }
        say!("{what}: {:.0} us a photo", turns.iter().sum::<f64>() * 1e3 / picked.len() as f64);
        spread(&format!("    {at_once} at once"), turns)?;
    }
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    conn.execute_batch("PRAGMA journal_mode = DELETE")?;
    sizes(&to, photos + 350_000)
}

/// A connection to the scratch file and one to the catalog.
struct Pair {
    rows: Connection,
    catalog: Connection,
}

/// What both read modes stand on.
struct Library {
    plan: Plan,
    folders: Folders,
    /// The photos before each merged folder.
    starts: Vec<usize>,
    /// The place in the name order of each folder row.
    place: BTreeMap<i64, usize>,
}

impl Library {
    fn new(probe: &Probe) -> Result<Library> {
        let plan = Plan::new(probe)?;
        let folders = Folders::read(probe, &plan)?;
        let mut starts = Vec::with_capacity(plan.folders.len());
        let mut rows = 0;
        for (.., present) in &plan.folders {
            starts.push(rows);
            rows += present;
        }
        let at: BTreeMap<i64, usize> = plan.folders.iter().enumerate().map(|(n, f)| (f.0, n)).collect();
        let conn = probe.open(8 * u64::MIB)?;
        let place = conn
            .prepare("SELECT id, mid FROM folders")?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
            .filter_map(|r| r.map(|(id, mid)| at.get(&mid).map(|p| (id, *p))).transpose())
            .collect::<rusqlite::Result<_>>()?;
        Ok(Library { plan, folders, starts, place })
    }

    fn whole(&self) -> Result<Scope> {
        Ok(self.folders.scopes.values().copied().max_by_key(|s| s.rows).ok_or("no folders")?)
    }

    /// The ranges `scope` lies in.
    fn ranges(&self, scope: Scope) -> (usize, usize) {
        let chunks = &self.plan.chunks;
        (chunks.partition_point(|c| c.folders.1 < scope.first), chunks.partition_point(|c| c.folders.0 <= scope.last))
    }

    /// Up to `n` of the photos `of` a range, after `skip` of them, in name order, folder by folder: the range's name index is
    /// walked and the others left out, or, for a few photos of a large folder, their names are looked up. With them, the
    /// names read.
    fn by_name(
        &self,
        catalog: &Connection,
        range: usize,
        of: &[(i64, i64)],
        skip: usize,
        n: usize,
    ) -> Result<(Vec<i64>, usize)> {
        let mut folders: BTreeMap<usize, BTreeSet<i64>> = BTreeMap::new();
        for (link, folder) in of {
            // A link has one row, so it is given once.
            folders.entry(self.place[folder]).or_default().put_new(*link);
        }
        let (mut skip, mut found, mut walked) = (skip, Vec::with_capacity(n), 0);
        for (place, links) in folders {
            if skip >= links.len() {
                skip -= links.len();
                continue;
            }
            // A few photos in many: their own names are looked up and sorted, which takes about as long for one photo as
            // walking twenty names does.
            if links.len() * 20 < self.plan.folders[place].2.min(range_rows()?) {
                let mut name = catalog.prepare_cached("SELECT path_name_key(name) FROM links WHERE id = ?1")?;
                let mut named = links
                    .iter()
                    .map(|link| Ok((name.query_row([link], |r| r.get::<_, Vec<u8>>(0))?, *link)))
                    .collect::<Result<Vec<_>>>()?;
                named.sort_unstable();
                walked += links.len();
                found.extend(named.into_iter().skip(skip).map(|(_, link)| link).take(n - found.len()));
                skip = 0;
                if found.len() >= n {
                    break;
                }
                continue;
            }
            let mut left = links.len();
            self.plan.chunks[range].names_in(catalog, self.plan.folders[place].0, |link| {
                walked += 1;
                if links.contains(&link) {
                    left -= 1;
                    if skip > 0 {
                        skip -= 1;
                    } else {
                        found.push(link);
                    }
                }
                found.len() < n && left > 0
            })?;
            if found.len() >= n {
                break;
            }
        }
        Ok((found, walked))
    }
}

fn pairs(probe: &Probe, scratch: &str, n: usize) -> Result<Vec<Pair>> {
    drop_cache(scratch)?;
    (0..n)
        .map(|_| {
            let rows = Connection::open_with_flags(scratch, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            pg_dbfile::set_cache_size(&rows, 8 * u64::MIB)?;
            Ok(Pair { rows, catalog: probe.open(8 * u64::MIB)? })
        })
        .collect()
}

/// Runs `one` for each of `of` over the connections, and gathers what it gives.
fn shared<T: Sync, R: Send>(
    pairs: &mut [Pair],
    of: &[T],
    one: impl Fn(&Pair, &T) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    let next = AtomicUsize::new(0);
    let found = std::thread::scope(|s| {
        let all: Vec<_> = pairs
            .iter_mut()
            .map(|pair| {
                let (next, one) = (&next, &one);
                s.spawn(move || -> Result<Vec<(usize, R)>> {
                    let mut found = Vec::new();
                    loop {
                        let n = next.fetch_add(1, Ordering::Relaxed);
                        let Some(t) = of.get(n) else { return Ok(found) };
                        found.push((n, one(pair, t)?));
                    }
                })
            })
            .collect();
        all.into_iter().map(|t| t.join().map_err(|_| "a reader panicked")?).collect::<Result<Vec<_>>>()
    })?;
    let mut found: Vec<(usize, R)> = found.into_iter().flatten().collect();
    found.sort_by_key(|f| f.0);
    Ok(found.into_iter().map(|f| f.1).collect())
}

/// A sort whose values many photos share.
struct Tied {
    name: &'static str,
    index: &'static str,
    value: &'static str,
    /// The same of the catalog's own tables, as the list has it.
    listed: &'static str,
    /// Its number in `counts`, when its values are read from there: the types, whose codes are not in their order.
    counted: Option<i64>,
}

const TIED: [Tied; 3] = [
    Tied { name: "type", index: "r_ext", value: "ext", listed: "l.ext", counted: Some(0) },
    Tied { name: "width", index: "r_width", value: "width", listed: "a.width", counted: None },
    Tied {
        name: "megapixels",
        index: "r_megapixels",
        value: "width * height",
        listed: "a.width * a.height",
        counted: None,
    },
];

/// A folder's photos in the order of a tied value: by value, then range, then name.
struct Groups<'a> {
    library: &'a Library,
    tied: &'a Tied,
    /// The order of a value among the others, so that the greatest comes first.
    rank: &'a BTreeMap<i64, i64>,
    down: bool,
    scope: Scope,
    /// Each range's next value: its rank, the range (the first first), the value.
    heap: BinaryHeap<(i64, std::cmp::Reverse<usize>, i64)>,
    /// The values of each range still to come, when they are read from the counts.
    left: BTreeMap<usize, Vec<i64>>,
    /// The photos given of the group at the top.
    given: usize,
    walked: usize,
}

impl<'a> Groups<'a> {
    fn open(
        library: &'a Library,
        pairs: &mut [Pair],
        tied: &'a Tied,
        rank: &'a BTreeMap<i64, i64>,
        scope: Scope,
        down: bool,
    ) -> Result<Groups<'a>> {
        let (a, b) = library.ranges(scope);
        let mut groups = Groups {
            library,
            tied,
            rank,
            down,
            scope,
            heap: BinaryHeap::new(),
            left: BTreeMap::new(),
            given: 0,
            walked: 0,
        };
        if let Some(sort) = tied.counted {
            let mut stmt = pairs[0]
                .rows
                .prepare("SELECT range, step FROM counts WHERE sort = ?1 AND range >= ?2 AND range < ?3 AND n > 0")?;
            let mut rows = stmt.query((sort, i64::try_from(a)?, i64::try_from(b)?))?;
            while let Some(r) = rows.next()? {
                groups.left.entry(usize::try_from(r.get::<_, i64>(0)?)?).or_default().push(r.get(1)?);
            }
            for values in groups.left.values_mut() {
                values.sort_by_key(|v| if down { rank[v] } else { -rank[v] });
            }
            let ranges: Vec<usize> = groups.left.keys().copied().collect();
            for range in ranges {
                groups.next_value(&pairs[0], range, None)?;
            }
        } else {
            let ranges: Vec<usize> = (a..b).collect();
            let firsts = shared(pairs, &ranges, |pair, range| groups.value_after(pair, *range, None))?;
            for (range, first) in ranges.into_iter().zip(firsts) {
                if let Some(value) = first {
                    groups.heap.push((if down { value } else { -value }, std::cmp::Reverse(range), value));
                }
            }
        }
        Ok(groups)
    }

    /// A range's next value after `last`, from the index.
    fn value_after(&self, pair: &Pair, range: usize, last: Option<i64>) -> Result<Option<i64>> {
        let Tied { index, value, .. } = self.tied;
        let (test, order) = if self.down { ("<", "DESC") } else { (">", "ASC") };
        let last = last.unwrap_or(if self.down { i64::MAX } else { i64::MIN });
        let found = pair
            .rows
            .prepare_cached(&format!(
                "SELECT {value} FROM r INDEXED BY {index} WHERE range = ?1 AND {value} {test} ?2 ORDER BY {value} {order} LIMIT 1"
            ))?
            .query_map((i64::try_from(range)?, last), |r| r.get(0))?
            .next()
            .transpose()?;
        Ok(found)
    }

    fn next_value(&mut self, pair: &Pair, range: usize, last: Option<i64>) -> Result<()> {
        let value = match self.left.get_mut(&range) {
            Some(values) => values.pop(),
            None => self.value_after(pair, range, last)?,
        };
        if let Some(value) = value {
            let rank = self.rank.get(&value).copied().unwrap_or(value);
            self.heap.push((if self.down { rank } else { -rank }, std::cmp::Reverse(range), value));
        }
        Ok(())
    }

    fn page(&mut self, pair: &Pair) -> Result<Vec<i64>> {
        let mut page = Vec::with_capacity(PAGE_ROWS);
        while page.len() < PAGE_ROWS {
            let Some(top) = self.heap.pop() else { break };
            let (_, std::cmp::Reverse(range), value) = top;
            let (index, column) = (self.tied.index, self.tied.value);
            let of: Vec<(i64, i64)> = pair
                .rows
                .prepare_cached(&format!(
                    "SELECT link, folder FROM r INDEXED BY {index} WHERE range = ?1 AND {column} = ?2"
                ))?
                .query_map((i64::try_from(range)?, value), |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let of: Vec<_> = of
                .into_iter()
                .filter(|(_, folder)| (self.scope.first..=self.scope.last).contains(&self.library.place[folder]))
                .collect();
            let (found, walked) =
                self.library.by_name(&pair.catalog, range, &of, self.given, PAGE_ROWS - page.len())?;
            self.walked += walked;
            self.given += found.len();
            page.extend(found);
            if self.given >= of.len() {
                self.given = 0;
                self.next_value(pair, range, Some(value))?;
            } else {
                // Photos of this value are left for the next page: it is the top again.
                self.heap.push(top);
            }
        }
        Ok(page)
    }
}

pub(super) fn ties(probe: &Probe, scratch: &str, tries: usize, rng: &mut Rng) -> Result<()> {
    let library = Library::new(probe)?;
    let exts: BTreeMap<i64, i64> = {
        let conn = probe.open(8 * u64::MIB)?;
        let scratch = Connection::open(scratch)?;
        let mut named: Vec<(String, i64)> = Vec::new();
        for code in scratch
            .prepare("SELECT DISTINCT step FROM counts WHERE sort = 0")?
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
        {
            named.push((conn.query_row("SELECT pg_ext(?1)", [code], |r| r.get(0))?, code));
        }
        named.sort();
        named.into_iter().enumerate().map(|(n, (_, code))| (code, i64::try_from(n).unwrap_or(i64::MAX))).collect()
    };
    let none = BTreeMap::new();
    let whole = library.whole()?;
    for tied in &TIED {
        let rank = if tied.counted.is_some() { &exts } else { &none };
        let (mut same, mut checked) = (0, 0);
        for n in 0..20 {
            let scope = loop {
                let s = library.folders.some(&library.plan, &library.starts, 1000, rng);
                if s.rows < 300_000 {
                    break s;
                }
            };
            let down = n % 2 == 1;
            let mut pairs = pairs(probe, scratch, 8)?;
            // The list as it is today: the folder read in name order, then a stable sort on the value, none last.
            let mut listed: Vec<(Option<i64>, i64)> = Vec::with_capacity(scope.rows);
            {
                let mut stmt = pairs[0].catalog.prepare(&format!(
                    "SELECT {}, l.id FROM links l INDEXED BY links_mn CROSS JOIN files f ON f.id = l.file_id
                     LEFT JOIN analysis a ON a.file_id = f.id AND a.error IS NULL
                     WHERE l.mid = ?1 AND l.missing = 0 ORDER BY path_name_key(l.name), l.id",
                    tied.listed
                ))?;
                for (mid, ..) in &library.plan.folders[scope.first..=scope.last] {
                    let mut rows = stmt.query([mid])?;
                    while let Some(r) = rows.next()? {
                        listed.push((r.get(0)?, r.get(1)?));
                    }
                }
            }
            let of = |v: Option<i64>| v.map(|v| rank.get(&v).copied().unwrap_or(v)).map(|v| if down { -v } else { v });
            listed.sort_by_key(|(v, _)| (v.is_none(), of(*v)));
            listed.retain(|(v, _)| v.is_some());
            let mut groups = Groups::open(&library, &mut pairs, tied, rank, scope, down)?;
            let mut got = Vec::new();
            for _ in 0..4 {
                got.extend(groups.page(&pairs[0])?);
            }
            checked += got.len();
            same += usize::from(
                got.len() == listed.len().min(4 * PAGE_ROWS) && got.iter().zip(&listed).all(|(a, b)| *a == b.1),
            );
        }
        say!(
            "{}: the first 4 pages are the list's in {same} of 20 folders ({checked} photos, half of them downwards)",
            tied.name
        );
        for (what, scopes) in [
            ("the whole library", vec![whole; 6]),
            (
                "folders above 16,384 photos",
                (0..tries)
                    .map(|_| library.folders.some(&library.plan, &library.starts, SORTED_IN_MEMORY, rng))
                    .collect(),
            ),
        ] {
            let (mut first, mut next, mut most, mut shown) = (Vec::new(), Vec::new(), 0, 0);
            for (n, scope) in scopes.into_iter().enumerate() {
                let mut pairs = pairs(probe, scratch, 8)?;
                let start = Instant::now();
                let mut groups = Groups::open(&library, &mut pairs, tied, rank, scope, n % 2 == 1)?;
                shown += groups.page(&pairs[0])?.len();
                first.push(start.elapsed().as_secs_f64() * 1e3);
                for _ in 0..10 {
                    let start = Instant::now();
                    shown += groups.page(&pairs[0])?.len();
                    next.push(start.elapsed().as_secs_f64() * 1e3);
                }
                most = most.max(groups.walked);
            }
            spread(&format!("    {what}: the first 200"), first)?;
            spread("    the next 200", next)?;
            say!("    most names walked for 11 pages: {most}; {shown} names shown");
        }
        // A jump: 200 photos from the middle of a random group, among the photos of one value in one range.
        let mut jumps = Vec::new();
        let (mut jump_shown, mut jump_walked) = (0, 0);
        for _ in 0..tries {
            let pairs = pairs(probe, scratch, 1)?;
            let range = rng.below(library.plan.chunks.len());
            let (index, column) = (tied.index, tied.value);
            let skip = rng.below(50_000);
            let value: Option<i64> = pairs[0]
                .rows
                .prepare(&format!("SELECT {column} FROM r INDEXED BY {index} WHERE range = ?1 AND {column} IS NOT NULL LIMIT 1 OFFSET ?2"))?
                .query_map((i64::try_from(range)?, i64::try_from(skip)?), |r| r.get(0))?
                .next()
                .transpose()?;
            let Some(value) = value else { continue };
            let start = Instant::now();
            let of: Vec<(i64, i64)> = pairs[0]
                .rows
                .prepare_cached(&format!(
                    "SELECT link, folder FROM r INDEXED BY {index} WHERE range = ?1 AND {column} = ?2"
                ))?
                .query_map((i64::try_from(range)?, value), |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let (found, walked) = library.by_name(&pairs[0].catalog, range, &of, of.len() / 2, PAGE_ROWS)?;
            jumps.push(start.elapsed().as_secs_f64() * 1e3);
            jump_shown += found.len();
            jump_walked += walked;
        }
        spread("    a jump into the middle of a group", jumps)?;
        say!("    the jumps: {jump_shown} names shown, {jump_walked} names walked");
    }
    Ok(())
}

pub(super) fn filter(probe: &Probe, scratch: &str, rng: &mut Rng) -> Result<()> {
    let library = Library::new(probe)?;
    let ranges: Vec<usize> = (0..library.plan.chunks.len()).collect();
    // Sizes that a share of the photos are above, from a sample.
    let sizes: Vec<i64> = {
        let conn = Connection::open(scratch)?;
        let max: i64 = conn.query_row("SELECT max(link) FROM r WHERE link < 1 << 40", [], |r| r.get(0))?;
        let mut stmt = conn.prepare("SELECT size FROM r WHERE link >= ?1 ORDER BY link LIMIT 500")?;
        let mut sizes = Vec::new();
        for _ in 0..2000 {
            let from = i64::try_from(rng.below(usize::try_from(max)?))?;
            sizes.extend(stmt.query_map([from], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        sizes
    };
    for share in [10, 100, 1_000, 10_000, 100_000, 1_000_000] {
        let above = sizes[(sizes.len() / share).max(usize::from(share < 1_000_000))];
        let mut all = pairs(probe, scratch, 8)?;
        let counts = shared(&mut all, &ranges, |pair, range| {
            Ok(pair
                .rows
                .prepare_cached("SELECT count(*) FROM r INDEXED BY r_size WHERE range = ?1 AND size > ?2")?
                .query_row((i64::try_from(*range)?, above), |r| r.get::<_, i64>(0))?)
        })?;
        let matches: i64 = counts.iter().sum();
        drop(all);
        if matches == 0 {
            say!("one in {share}: no photo is above {above} bytes");
            continue;
        }
        say!("photos above {above} bytes: {matches}, one in {:.0}", library.plan.rows as f64 / matches as f64);

        // In name order: range after range, each one's matches from the size index, 8 ranges at a time.
        let mut all = pairs(probe, scratch, 8)?;
        let start = Instant::now();
        let (mut page, mut looked) = (Vec::new(), 0);
        for some in ranges.chunks(32) {
            let found = shared(&mut all, some, |pair, range| {
                let of: Vec<(i64, i64)> = pair
                    .rows
                    .prepare_cached("SELECT link, folder FROM r INDEXED BY r_size WHERE range = ?1 AND size > ?2")?
                    .query_map((i64::try_from(*range)?, above), |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(library.by_name(&pair.catalog, *range, &of, 0, PAGE_ROWS)?.0)
            })?;
            page.extend(found.into_iter().flatten());
            looked += some.len();
            if page.len() >= PAGE_ROWS {
                break;
            }
        }
        say!("    in name order: {:.0} ms, {looked} ranges looked at", start.elapsed().as_secs_f64() * 1e3);
        drop(all);

        // By date, collected: every match, its time looked up, sorted.
        if matches <= 1_000_000 {
            let mut all = pairs(probe, scratch, 8)?;
            let start = Instant::now();
            let found = shared(&mut all, &ranges, |pair, range| {
                let links: Vec<i64> = pair
                    .rows
                    .prepare_cached("SELECT link FROM r INDEXED BY r_size WHERE range = ?1 AND size > ?2")?
                    .query_map((i64::try_from(*range)?, above), |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(links)
            })?;
            let mut links: Vec<i64> = found.into_iter().flatten().collect();
            links.sort_unstable();
            let collected = start.elapsed().as_secs_f64() * 1e3;
            let parts: Vec<&[i64]> = links.chunks(256).collect();
            let times = shared(&mut all, &parts, |pair, part| {
                let mut stmt = pair.rows.prepare_cached("SELECT modified, link FROM r WHERE link = ?1")?;
                part.iter()
                    .map(|link| Ok(stmt.query_row([link], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?))
                    .collect::<Result<Vec<_>>>()
            })?;
            let mut times: Vec<(i64, i64)> = times.into_iter().flatten().collect();
            times.sort_unstable_by(|a, b| b.cmp(a));
            let sorted = std::hint::black_box(&times).len();
            say!(
                "    by date, collected: {sorted} photos in {:.0} ms ({collected:.0} ms to find them)",
                start.elapsed().as_secs_f64() * 1e3
            );
        }

        // By date, sifted: the newest photos taken in order, and each one's size looked up, until a page is full.
        let mut all = pairs(probe, scratch, 8)?;
        let start = Instant::now();
        let (mut found, mut looked, mut before, mut take) = (0, 0, i64::MAX, 2_000_usize);
        while found < PAGE_ROWS && looked < 400_000 {
            // The next `take` photos: each range's newest few, then those newer than the oldest all of them reach.
            let few = (take * 8 / ranges.len()).max(8);
            let heads = shared(&mut all, &ranges, |pair, range| {
                Ok(pair
                    .rows
                    .prepare_cached("SELECT modified, link FROM r INDEXED BY r_modified WHERE range = ?1 AND modified < ?2 ORDER BY modified DESC LIMIT ?3")?
                    .query_map((i64::try_from(*range)?, before, i64::try_from(few)?), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?)
            })?;
            let floor =
                heads.iter().filter(|h| h.len() == few).filter_map(|h| h.last()).map(|p| p.0).max().unwrap_or(i64::MIN);
            let mut links: Vec<i64> = heads.into_iter().flatten().filter(|p| p.0 >= floor).map(|p| p.1).collect();
            if links.is_empty() {
                break;
            }
            links.sort_unstable();
            looked += links.len();
            let parts: Vec<&[i64]> = links.chunks(64).collect();
            found += shared(&mut all, &parts, |pair, part| {
                let mut stmt = pair.rows.prepare_cached("SELECT size > ?2 FROM r WHERE link = ?1")?;
                let mut n = 0;
                for link in *part {
                    n += usize::from(stmt.query_row((link, above), |r| r.get::<_, bool>(0))?);
                }
                Ok(n)
            })?
            .into_iter()
            .sum::<usize>();
            before = floor;
            take = (take * 2).min(64_000);
        }
        say!(
            "    by date, sifted: {:.0} ms, {looked} photos looked at, {found} found{}",
            start.elapsed().as_secs_f64() * 1e3,
            if found < PAGE_ROWS { " (given up)" } else { "" }
        );
    }
    Ok(())
}
