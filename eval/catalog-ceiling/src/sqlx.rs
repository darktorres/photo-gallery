//! The SQLite index experiments.
//!
//! R: parallel REINDEX through the multiwriter VFS. The tables are bulk-loaded with no index (auto_vacuum NONE, which
//! the VFS requires); each index is then created empty on an empty copy of its table and pointed at the real table by
//! editing sqlite_schema (the forum's method), and `sessions` connections each REINDEX one index at a time, at once.
//!
//! W: a page writer for one index, links_name (folder_id, name). SQLite's own CREATE INDEX is timed on the same file
//! first and dropped; then the keys are taken from the import's stream (the generator, as the importer would have
//! them), sorted in parallel by folder range, encoded as SQLite index records, laid out greedily into full leaf pages
//! and the interior levels above them (SQLite index b-trees hold each key once: a key between two pages is in the
//! parent), serialized in parallel, written through sqlite_dbpage in one transaction, and registered in sqlite_schema.

use std::path::{Path, PathBuf};
use std::time::Instant;

use pg_model::bytes::ByteUnits;
use rusqlite::{Connection, OpenFlags};

use crate::bucket::{self, Res};
use crate::gen::Dataset;
use crate::sqlite::{self, Opts};
use crate::util;

const PAGE: usize = 4096;
/// The lock-byte page (the page holding the byte at 1 GiB), which never holds data.
const LOCK_PAGE: u32 = u32::GIB / PAGE as u32 + 1;

/// The tables, loaded with no index, journal off, auto_vacuum NONE, the stored name key.
fn load(dir: &Path, ds: &Dataset) -> Res<(PathBuf, Vec<(String, String, String)>, Vec<(String, f64)>)> {
    let opts = Opts { tuned: true, auto_vacuum: "NONE", indexes: false };
    let (paths, mut built) = sqlite::bulk(dir, ds, 1, 12, opts)?;
    let b = built.remove(0);
    Ok((paths[0].clone(), b.held, b.phases))
}

pub fn reindex(dir: &Path, ds: &Dataset, sessions: usize) -> Res<(PathBuf, Vec<(String, f64)>)> {
    let wall = Instant::now();
    let (path, held, mut phases) = load(dir, ds)?;
    let indexes: Vec<(String, String, String)> = held.iter().filter(|(k, _, _)| k == "index").cloned().collect();
    let t = Instant::now();
    {
        let conn = Connection::open(&path)?;
        sqlite::register(&conn)?;
        conn.execute_batch("PRAGMA journal_mode = WAL; BEGIN;")?;
        for table in ["files", "links"] {
            conn.execute_batch(&format!("CREATE TABLE dummy_{table} AS SELECT * FROM {table} WHERE 0"))?;
        }
        for (_, name, sql) in &indexes {
            let table = if sql.contains(" ON links(") { "links" } else { "files" };
            let on = format!(" ON {table}(");
            assert!(sql.contains(&on), "{name}: {sql}");
            conn.execute_batch(&sql.replacen(&on, &format!(" ON dummy_{table}("), 1))?;
        }
        conn.execute_batch("COMMIT")?;
        conn.execute_batch("PRAGMA writable_schema = ON; BEGIN;")?;
        for (_, name, sql) in &indexes {
            let table = if sql.contains(" ON links(") { "links" } else { "files" };
            conn.execute("UPDATE sqlite_schema SET tbl_name = ?1, sql = ?2 WHERE type = 'index' AND name = ?3", (table, sql, name))?;
        }
        let v: i64 = conn.query_row("PRAGMA schema_version", [], |r| r.get(0))?;
        conn.execute_batch(&format!("PRAGMA schema_version = {}; COMMIT; PRAGMA writable_schema = OFF;", v + 1))?;
    }
    {
        let conn = Connection::open(&path)?;
        sqlite::register(&conn)?;
        conn.execute_batch("DROP TABLE dummy_files; DROP TABLE dummy_links; PRAGMA wal_checkpoint(TRUNCATE);")?;
    }
    phases.push(("empty indexes pointed at the tables".into(), t.elapsed().as_secs_f64()));
    let loader = Connection::open_in_memory()?;
    unsafe {
        loader.load_extension_enable()?;
        loader.load_extension(sqlite::multiwriter(), Some("sqlite3_multiwriter_init"))?;
        loader.load_extension_disable()?;
    }
    let uri = format!("file:{}?vfs=multiwriter", path.to_string_lossy().replace('\\', "/"));
    let threads = (12 / sessions).clamp(1, 8);
    let queue = std::sync::Mutex::new({
        // Largest first: the links indexes.
        let mut q: Vec<String> = indexes.iter().map(|(_, n, _)| n.clone()).collect();
        q.sort_by_key(|n| !n.starts_with("links"));
        q.into_iter()
    });
    let t = Instant::now();
    let results: Vec<(String, f64, u64)> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..sessions)
            .map(|_| {
                let (uri, queue) = (&uri, &queue);
                s.spawn(move || -> Res<Vec<(String, f64, u64)>> {
                    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX;
                    let conn = Connection::open_with_flags(uri, flags)?;
                    sqlite::register(&conn)?;
                    conn.busy_timeout(std::time::Duration::from_secs(600))?;
                    conn.execute_batch(&format!("PRAGMA synchronous = OFF; PRAGMA threads = {threads};"))?;
                    pg_dbfile::set_cache_size(&conn, 512 * u64::MIB)?;
                    let mut out = Vec::new();
                    loop {
                        let Some(name) = queue.lock().unwrap().next() else { return Ok(out) };
                        let t = Instant::now();
                        let mut retries = 0;
                        loop {
                            let run = || conn.execute_batch(&format!("BEGIN; REINDEX {name}; COMMIT;"));
                            match run() {
                                Ok(()) => break,
                                Err(e) if sqlite::is_busy(&e) => {
                                    let _ = conn.execute_batch("ROLLBACK");
                                    retries += 1;
                                }
                                Err(e) => return Err(format!("REINDEX {name}: {e}").into()),
                            }
                        }
                        out.push((name, t.elapsed().as_secs_f64(), retries));
                    }
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect::<Res<Vec<_>>>().map(|v| v.into_iter().flatten().collect())
    })?;
    phases.push((format!("REINDEX ({sessions} sessions at once, threads {threads} each)"), t.elapsed().as_secs_f64()));
    let mut retries = 0;
    for (name, secs, r) in results {
        phases.push((format!("  REINDEX {name} (retries {r})"), secs));
        retries += r;
    }
    let t = Instant::now();
    {
        let conn = Connection::open_with_flags(&uri, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    }
    drop(loader);
    std::fs::OpenOptions::new().write(true).open(&path)?.sync_all()?;
    phases.push(("close, checkpoint, sync".into(), t.elapsed().as_secs_f64()));
    phases.push((format!("wall (load to sync), {retries} retries"), wall.elapsed().as_secs_f64()));
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        println!("  file {} {} bytes", e.file_name().to_string_lossy(), e.metadata()?.len());
    }
    Ok((path, phases))
}

/// PRAGMA integrity_check (whole file, or one table and its indexes), timed; panics on any finding.
pub fn integrity(path: &Path, table: Option<&str>) -> Res<f64> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    sqlite::register(&conn)?;
    conn.execute_batch("PRAGMA threads = 8;")?;
    pg_dbfile::set_cache_size(&conn, u64::GIB)?;
    let t = Instant::now();
    let sql = match table {
        Some(t) => format!("PRAGMA integrity_check({t})"),
        None => "PRAGMA integrity_check".into(),
    };
    let rows: Vec<String> = conn.prepare(&sql)?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    assert_eq!(rows, vec!["ok".to_string()], "integrity_check: {:?}", &rows[..rows.len().min(10)]);
    Ok(t.elapsed().as_secs_f64())
}

fn varint(out: &mut Vec<u8>, v: u64) {
    if v <= 0x7f {
        out.push(v as u8);
        return;
    }
    if v > 0x00ff_ffff_ffff_ffff {
        let mut buf = [0u8; 9];
        buf[8] = v as u8;
        let mut x = v >> 8;
        for i in (0..8).rev() {
            buf[i] = (x as u8 & 0x7f) | 0x80;
            x >>= 7;
        }
        out.extend_from_slice(&buf);
        return;
    }
    let mut buf = [0u8; 9];
    let mut n = 0;
    let mut x = v;
    while x != 0 {
        buf[n] = (x as u8 & 0x7f) | 0x80;
        x >>= 7;
        n += 1;
    }
    buf[0] &= 0x7f;
    for i in (0..n).rev() {
        out.push(buf[i]);
    }
}

fn varint_len(v: u64) -> usize {
    let mut b = Vec::with_capacity(9);
    varint(&mut b, v);
    b.len()
}

/// SQLite's serial type and byte width for an integer (file format 4: 0 and 1 take no bytes).
fn int_type(v: i64) -> (u64, usize) {
    match v {
        0 => (8, 0),
        1 => (9, 0),
        -128..=127 => (1, 1),
        -32768..=32767 => (2, 2),
        -8_388_608..=8_388_607 => (3, 3),
        -2_147_483_648..=2_147_483_647 => (4, 4),
        -140_737_488_355_328..=140_737_488_355_327 => (5, 6),
        _ => (6, 8),
    }
}

/// The index record (folder_id, name, rowid), as SQLite encodes it.
fn record(folder: i64, name: &[u8], rowid: i64) -> Vec<u8> {
    let (tf, wf) = int_type(folder);
    let tn = 12 + 2 * name.len() as u64;
    let (tr, wr) = int_type(rowid);
    let types_len = varint_len(tf) + varint_len(tn) + varint_len(tr);
    let mut header_len = types_len + 1;
    if varint_len(header_len as u64) > 1 {
        header_len = types_len + varint_len((types_len + 2) as u64);
    }
    let mut out = Vec::with_capacity(header_len + wf + name.len() + wr);
    varint(&mut out, header_len as u64);
    varint(&mut out, tf);
    varint(&mut out, tn);
    varint(&mut out, tr);
    out.extend_from_slice(&folder.to_be_bytes()[8 - wf..]);
    out.extend_from_slice(name);
    out.extend_from_slice(&rowid.to_be_bytes()[8 - wr..]);
    out
}

/// The most payload an index cell keeps on its page (4096-byte pages, no reserved bytes); longer ones overflow,
/// which this prototype does not write.
const MAX_LOCAL: usize = (PAGE - 12) * 64 / 255 - 23;

fn leaf_cell_len(payload: usize) -> usize {
    varint_len(payload as u64) + payload
}

fn interior_cell_len(payload: usize) -> usize {
    4 + varint_len(payload as u64) + payload
}

/// Greedy layout of one level: `items` in key order, each cell's size; returns the pages (ranges of item indexes
/// stored on each page) and the dividers (item indexes promoted between consecutive pages). Every page holds at
/// least one item: a final page left empty by a promotion takes the promoted item back, and the page before gives
/// up its last item as the divider instead.
fn layout(sizes: &[usize], header: usize) -> (Vec<(usize, usize)>, Vec<usize>) {
    let room = PAGE - header;
    let mut pages = Vec::new();
    let mut dividers = Vec::new();
    let mut start = 0;
    let mut used = 0;
    let mut i = 0;
    while i < sizes.len() {
        let need = sizes[i] + 2;
        if used + need > room && i > start {
            pages.push((start, i));
            dividers.push(i);
            i += 1;
            start = i;
            used = 0;
            continue;
        }
        used += need;
        i += 1;
    }
    if start < sizes.len() || pages.is_empty() {
        pages.push((start, sizes.len()));
    } else {
        // The last item went up as a divider and nothing followed it.
        let d = dividers.pop().unwrap();
        let (ps, pe) = pages.pop().unwrap();
        assert!(pe - ps >= 2, "a full page holds at least two cells");
        pages.push((ps, pe - 1));
        dividers.push(pe - 1);
        pages.push((d, d + 1));
    }
    (pages, dividers)
}

fn page_header(page: &mut [u8], kind: u8, cells: usize, content: usize, right: Option<u32>) {
    page[0] = kind;
    page[1..3].copy_from_slice(&0u16.to_be_bytes());
    page[3..5].copy_from_slice(&(cells as u16).to_be_bytes());
    page[5..7].copy_from_slice(&(content as u16).to_be_bytes());
    page[7] = 0;
    if let Some(r) = right {
        page[8..12].copy_from_slice(&r.to_be_bytes());
    }
}

/// A leaf page (0x0a) of `payloads`.
fn leaf_page(payloads: &[&[u8]]) -> Vec<u8> {
    let mut page = vec![0u8; PAGE];
    let mut end = PAGE;
    for (j, p) in payloads.iter().enumerate() {
        let mut cell = Vec::with_capacity(9 + p.len());
        varint(&mut cell, p.len() as u64);
        cell.extend_from_slice(p);
        end -= cell.len();
        page[end..end + cell.len()].copy_from_slice(&cell);
        page[8 + 2 * j..10 + 2 * j].copy_from_slice(&(end as u16).to_be_bytes());
    }
    assert!(8 + 2 * payloads.len() <= end, "leaf overfull");
    page_header(&mut page, 0x0a, payloads.len(), end, None);
    page
}

/// An interior page (0x02): cells (left child, payload) and the right-most child.
fn interior_page(cells: &[(u32, &[u8])], right: u32) -> Vec<u8> {
    let mut page = vec![0u8; PAGE];
    let mut end = PAGE;
    for (j, (child, p)) in cells.iter().enumerate() {
        let mut cell = Vec::with_capacity(13 + p.len());
        cell.extend_from_slice(&child.to_be_bytes());
        varint(&mut cell, p.len() as u64);
        cell.extend_from_slice(p);
        end -= cell.len();
        page[end..end + cell.len()].copy_from_slice(&cell);
        page[12 + 2 * j..14 + 2 * j].copy_from_slice(&(end as u16).to_be_bytes());
    }
    assert!(12 + 2 * cells.len() <= end, "interior overfull");
    page_header(&mut page, 0x02, cells.len(), end, Some(right));
    page
}

/// Page numbers from `next`, skipping the lock-byte page.
struct Pages {
    next: u32,
}

impl Pages {
    fn take(&mut self) -> u32 {
        if self.next == LOCK_PAGE {
            self.next += 1;
        }
        let p = self.next;
        self.next += 1;
        p
    }
}

pub fn pagewriter(dir: &Path, ds: &Dataset, workers: usize) -> Res<(PathBuf, Vec<(String, f64)>)> {
    let (path, _held, mut phases) = load(dir, ds)?;
    let conn = Connection::open(&path)?;
    sqlite::register(&conn)?;
    conn.execute_batch(
        "PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF; PRAGMA locking_mode = EXCLUSIVE;
         PRAGMA threads = 8;",
    )?;
    pg_dbfile::set_cache_size(&conn, 512 * u64::MIB)?;
    let t = Instant::now();
    conn.execute_batch("CREATE INDEX links_name ON links(folder_id, name)")?;
    phases.push(("SQLite CREATE INDEX links_name (reads the table)".into(), t.elapsed().as_secs_f64()));
    let sqlite_pages: i64 = conn.query_row("SELECT count(*) FROM dbstat WHERE name = 'links_name'", [], |r| r.get(0))?;
    conn.execute_batch("DROP INDEX links_name")?;
    phases.push((format!("  (its pages: {sqlite_pages})"), 0.0));

    let wall = Instant::now();
    // 1. Keys from the stream, into folder-range buckets, on `workers` threads.
    let t = Instant::now();
    let buckets = workers * 8;
    let bucket_of = ds.folder_ranges(buckets);
    let ranges = workers * 4;
    let parts: Vec<std::sync::Mutex<Vec<Vec<(u32, Vec<u8>, i64)>>>> =
        (0..buckets).map(|_| std::sync::Mutex::new(Vec::new())).collect();
    bucket::parallel(ranges, workers, |p, _| {
        let (a, b) = (ds.n * p as u64 / ranges as u64, ds.n * (p as u64 + 1) / ranges as u64);
        let mut mine: Vec<Vec<(u32, Vec<u8>, i64)>> = (0..buckets).map(|_| Vec::new()).collect();
        bucket::slices(ds, a, b, |recs| {
            for r in recs {
                mine[bucket_of[r.folder as usize] as usize].push((r.folder, r.name.clone(), r.file_id));
            }
            Ok(())
        })?;
        for (b, v) in mine.into_iter().enumerate() {
            if !v.is_empty() {
                parts[b].lock().unwrap().push(v);
            }
        }
        Ok(())
    })?;
    phases.push(("keys from the stream into buckets".into(), t.elapsed().as_secs_f64()));
    // 2. Each bucket sorted and encoded, buckets on all threads.
    let t = Instant::now();
    let encoded: Vec<std::sync::Mutex<Vec<Vec<u8>>>> = (0..buckets).map(|_| std::sync::Mutex::new(Vec::new())).collect();
    bucket::parallel(buckets, workers, |b, _| {
        let mut keys: Vec<(u32, Vec<u8>, i64)> = parts[b].lock().unwrap().drain(..).flatten().collect();
        keys.sort_unstable();
        let recs: Vec<Vec<u8>> = keys.iter().map(|(f, n, id)| record(*f as i64, n, *id)).collect();
        for r in &recs {
            assert!(r.len() <= MAX_LOCAL, "a record of {} bytes would overflow", r.len());
        }
        *encoded[b].lock().unwrap() = recs;
        Ok(())
    })?;
    let cells: Vec<Vec<u8>> = encoded.into_iter().flat_map(|m| m.into_inner().unwrap()).collect();
    assert_eq!(cells.len() as u64, ds.n);
    phases.push(("sort and encode (parallel by bucket)".into(), t.elapsed().as_secs_f64()));
    // 3. Layout: the leaves, then each interior level over the dividers of the one below, until one page.
    let t = Instant::now();
    let first: u32 = conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    let mut alloc = Pages { next: first + 1 };
    let sizes: Vec<usize> = cells.iter().map(|c| leaf_cell_len(c.len())).collect();
    let (leaves, mut dividers) = layout(&sizes, 8);
    let leaf_pages: Vec<u32> = leaves.iter().map(|_| alloc.take()).collect();
    let mut children = leaf_pages.clone();
    let mut levels: Vec<Vec<(Vec<(u32, usize)>, u32, u32)>> = Vec::new(); // per level: (cells (child, item), right child, page)
    while children.len() > 1 {
        // Items of this level: dividers[i] sits between children[i] and children[i + 1].
        let sizes: Vec<usize> = dividers.iter().map(|&d| interior_cell_len(cells[d].len())).collect();
        // An interior page's cells are (child[i], divider[i]); laying out the dividers alone, a page of dividers
        // [s, e) owns children [s, e] with children[e] as its right-most child, and divider e goes up.
        let (pages, ups) = layout(&sizes, 12);
        let mut level = Vec::new();
        let mut next_children = Vec::new();
        for &(s, e) in &pages {
            let page = alloc.take();
            let cells_here: Vec<(u32, usize)> = (s..e).map(|i| (children[i], dividers[i])).collect();
            level.push((cells_here, children[e], page));
            next_children.push(page);
        }
        dividers = ups.iter().map(|&u| dividers[u]).collect();
        children = next_children;
        levels.push(level);
    }
    let root = children[0];
    phases.push((format!("layout ({} leaves, {} interior levels)", leaves.len(), levels.len()), t.elapsed().as_secs_f64()));
    // 4. Leaf pages serialized in parallel.
    let t = Instant::now();
    let chunks = workers * 4;
    let serialized: Vec<std::sync::Mutex<Vec<Vec<u8>>>> = (0..chunks).map(|_| std::sync::Mutex::new(Vec::new())).collect();
    bucket::parallel(chunks, workers, |c, _| {
        let (a, b) = (leaves.len() * c / chunks, leaves.len() * (c + 1) / chunks);
        let pages: Vec<Vec<u8>> = leaves[a..b]
            .iter()
            .map(|&(s, e)| leaf_page(&cells[s..e].iter().map(|v| &v[..]).collect::<Vec<_>>()))
            .collect();
        *serialized[c].lock().unwrap() = pages;
        Ok(())
    })?;
    let mut pages: Vec<(u32, Vec<u8>)> = leaf_pages.iter().copied().zip(serialized.into_iter().flat_map(|m| m.into_inner().unwrap())).collect();
    for level in &levels {
        for (cs, right, page) in level {
            let refs: Vec<(u32, &[u8])> = cs.iter().map(|&(child, item)| (child, &cells[item][..])).collect();
            pages.push((*page, interior_page(&refs, *right)));
        }
    }
    pages.sort_unstable_by_key(|(p, _)| *p);
    phases.push((format!("pages serialized ({} pages)", pages.len()), t.elapsed().as_secs_f64()));
    // 5. Written through sqlite_dbpage, in one transaction, and registered.
    let t = Instant::now();
    conn.execute_batch("BEGIN")?;
    {
        let mut ins = conn.prepare("INSERT INTO sqlite_dbpage(pgno, data) VALUES (?1, ?2)")?;
        for (p, data) in &pages {
            ins.execute((*p, &data[..]))?;
        }
        // sqlite_dbpage grows the file through the pager but leaves the header's page count (offset 28), which
        // SQLite trusts while its version-valid-for matches; set it to the last page written.
        let mut first_page: Vec<u8> = conn.query_row("SELECT data FROM sqlite_dbpage WHERE pgno = 1", [], |r| r.get(0))?;
        let last = pages.last().unwrap().0;
        first_page[28..32].copy_from_slice(&last.to_be_bytes());
        ins.execute((1u32, &first_page[..]))?;
    }
    conn.execute_batch("COMMIT")?;
    let count: u32 = conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    println!(
        "  pages {}..={} written, root {root}, page_count before {first}, after {count}",
        pages.first().unwrap().0,
        pages.last().unwrap().0
    );
    phases.push(("pages written through sqlite_dbpage".into(), t.elapsed().as_secs_f64()));
    let t = Instant::now();
    conn.execute_batch("PRAGMA writable_schema = ON; BEGIN;")?;
    conn.execute(
        "INSERT INTO sqlite_schema(type, name, tbl_name, rootpage, sql) VALUES ('index', 'links_name', 'links', ?1, ?2)",
        (root, "CREATE INDEX links_name ON links(folder_id, name)"),
    )?;
    let v: i64 = conn.query_row("PRAGMA schema_version", [], |r| r.get(0))?;
    conn.execute_batch(&format!("PRAGMA schema_version = {}; COMMIT; PRAGMA writable_schema = OFF;", v + 1))?;
    drop(conn);
    std::fs::OpenOptions::new().write(true).open(&path)?.sync_all()?;
    phases.push(("registered, sync".into(), t.elapsed().as_secs_f64()));
    phases.push(("page writer wall (keys to sync)".into(), wall.elapsed().as_secs_f64()));
    Ok((path, phases))
}

/// W's checks: lookups through links_name for sampled records, and per-folder counts through it.
pub fn check_links_name(path: &Path, ds: &Dataset) -> Res<Vec<(String, f64)>> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let plan: Vec<String> = conn
        .prepare("EXPLAIN QUERY PLAN SELECT id FROM links WHERE folder_id = 5 AND name = x'00'")?
        .query_map([], |r| r.get(3))?
        .collect::<Result<_, _>>()?;
    println!("  plan: {}", plan.join(" | "));
    let mut out = Vec::new();
    let samples = util::sample(ds.n, 2_000, 7);
    let t = Instant::now();
    let mut st = conn.prepare("SELECT id FROM links INDEXED BY links_name WHERE folder_id = ?1 AND name = ?2")?;
    for &i in &samples {
        let r = &ds.records(i, i + 1)[0];
        let id: i64 = st.query_row((r.folder as i64, &r.name[..]), |row| row.get(0))?;
        assert_eq!(id, r.file_id);
    }
    out.push(("lookup by (folder, name) (us)".into(), t.elapsed().as_secs_f64() * 1e6 / samples.len() as f64));
    let folders: Vec<u32> = util::sample(ds.folder_count() as u64 - 1, 1_000, 3).into_iter().map(|x| x as u32 + 2).collect();
    let mut st = conn.prepare("SELECT count(*) FROM links INDEXED BY links_name WHERE folder_id = ?1")?;
    let t = Instant::now();
    for &id in &folders {
        let n: i64 = st.query_row([id as i64], |r| r.get(0))?;
        assert_eq!(n as u64, ds.folders[id as usize - 1].files);
    }
    out.push(("folder count through links_name (us)".into(), t.elapsed().as_secs_f64() * 1e6 / folders.len() as f64));
    let total: i64 = conn.query_row("SELECT count(*) FROM links INDEXED BY links_name", [], |r| r.get(0))?;
    assert_eq!(total as u64, ds.n);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_match_sqlite() {
        for (v, want) in [(0u64, vec![0u8]), (127, vec![0x7f]), (128, vec![0x81, 0x00]), (16383, vec![0xff, 0x7f]), (16384, vec![0x81, 0x80, 0x00])] {
            let mut b = Vec::new();
            varint(&mut b, v);
            assert_eq!(b, want, "{v}");
        }
    }

    #[test]
    fn layout_never_leaves_an_empty_page() {
        for n in 1..400 {
            let sizes = vec![300; n];
            let (pages, dividers) = layout(&sizes, 8);
            assert_eq!(dividers.len() + 1, pages.len());
            let stored: usize = pages.iter().map(|(s, e)| e - s).sum();
            assert_eq!(stored + dividers.len(), n);
            assert!(pages.iter().all(|(s, e)| e > s));
        }
    }
}
