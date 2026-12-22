//! A sort served for any folder by one index: the library cut into ranges of its name order, and the index by range, then
//! value, then link. A folder with all below it is a run of whole ranges and a part of one at each end; its order is the
//! merge of theirs.
//!
//! `build` writes a scratch file with the modified time of every present link of a real catalog (its range, time, id and
//! merged folder's id; no name or path). The catalog is only read. `open` times the scratch file's reads, each from the
//! drive (the file's cache is dropped before), and the read of the photos' own rows from the catalog.

use std::collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use rusqlite::OptionalExtension;

use super::chunks::{Plan, drop_cache};
use super::*;

const PAGE_ROWS: usize = 200;
/// A day, in the catalog's file times (100 ns).
const DAY: i64 = 864_000_000_000;

pub(super) fn build(probe: &Probe, scratch: &str, workers: usize) -> Result<()> {
    let plan = Plan::new(probe)?;
    if std::path::Path::new(scratch).exists() {
        return Err(format!("{scratch} exists").into());
    }
    let mut out = Connection::open(scratch)?;
    pg_dbfile::set_cache_size(&out, 64 * u64::MIB)?;
    out.execute_batch(
        "PRAGMA page_size = 4096; PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;
         CREATE TABLE s(range INTEGER, time INTEGER, link INTEGER, mid INTEGER, PRIMARY KEY(range, time, link)) WITHOUT ROWID;
         CREATE TABLE c(range INTEGER, day INTEGER, n INTEGER, PRIMARY KEY(range, day)) WITHOUT ROWID;",
    )?;
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    let (send, receive) = mpsc::sync_channel::<(usize, Vec<(i64, i64, i64)>)>(8);
    let (rows, days) = std::thread::scope(|s| -> Result<(usize, usize)> {
        let readers: Vec<_> = (0..workers)
            .map(|_| {
                let (send, next, plan) = (send.clone(), &next, &plan);
                s.spawn(move || -> Result<()> {
                    let conn = probe.open(16 * u64::MIB)?;
                    let file = std::fs::File::open(&probe.file)?;
                    loop {
                        let n = next.fetch_add(1, Ordering::Relaxed);
                        let Some(chunk) = plan.chunks.get(n) else { return Ok(()) };
                        plan.read_ahead(&conn, &file, chunk, false)?;
                        let mut found = Vec::new();
                        chunk.read(&conn, "l.mtime, l.id, l.mid", "", |r| {
                            found.push((r.get(0)?, r.get(1)?, r.get(2)?));
                            Ok(())
                        })?;
                        found.sort_unstable();
                        if send.send((n, found)).is_err() {
                            return Ok(());
                        }
                    }
                })
            })
            .collect();
        drop(send);
        let tx = out.transaction()?;
        let (mut rows, mut days, mut waiting, mut due) = (0, 0, BTreeMap::new(), 0);
        {
            let mut entry = tx.prepare("INSERT INTO s VALUES (?1, ?2, ?3, ?4)")?;
            let mut count = tx.prepare("INSERT INTO c VALUES (?1, ?2, ?3)")?;
            for (n, found) in receive {
                if waiting.insert(n, found).is_some() {
                    return Err(format!("range {n} came twice").into());
                }
                while let Some(found) = waiting.remove(&due) {
                    let mut day = (i64::MIN, 0_i64);
                    for (time, link, mid) in &found {
                        one(entry.execute((i64::try_from(due)?, time, link, mid))?)?;
                        let of = time.div_euclid(DAY);
                        if of != day.0 {
                            if day.1 > 0 {
                                one(count.execute((i64::try_from(due)?, day.0, day.1))?)?;
                                days += 1;
                            }
                            day = (of, 0);
                        }
                        day.1 += 1;
                    }
                    if day.1 > 0 {
                        one(count.execute((i64::try_from(due)?, day.0, day.1))?)?;
                        days += 1;
                    }
                    rows += found.len();
                    due += 1;
                }
            }
        }
        tx.commit()?;
        for r in readers {
            r.join().map_err(|_| "a reader panicked")??;
        }
        Ok((rows, days))
    })?;
    let bytes = std::fs::metadata(scratch)?.len();
    say!(
        "built: {} ranges, {rows} photos of {} in {:.0} s; {:.2} GB, {:.1} bytes a photo; {days} counts of a day in a range",
        plan.chunks.len(),
        plan.rows,
        start.elapsed().as_secs_f64(),
        bytes as f64 / 1e9,
        bytes as f64 / rows as f64
    );
    Ok(())
}

/// A folder with all below it: its places in the name order of the folders, first and last.
#[derive(Clone, Copy)]
pub(super) struct Scope {
    pub(super) first: usize,
    pub(super) last: usize,
    pub(super) rows: usize,
}

/// The library's folders as scopes.
pub(super) struct Folders {
    pub(super) scopes: BTreeMap<i64, Scope>,
    parent: BTreeMap<i64, i64>,
}

impl Folders {
    pub(super) fn read(probe: &Probe, plan: &Plan) -> Result<Folders> {
        let conn = probe.open(8 * u64::MIB)?;
        let parent: BTreeMap<i64, i64> = conn
            .prepare("SELECT f.mid, p.mid FROM folders f JOIN folders p ON p.id = f.parent_id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut scopes: BTreeMap<i64, (Scope, usize)> = BTreeMap::new();
        for (at, (mid, _, present)) in plan.folders.iter().enumerate() {
            let mut of = Some(*mid);
            while let Some(m) = of {
                let (scope, folders) = scopes.entry(m).or_insert((Scope { first: at, last: at, rows: 0 }, 0));
                scope.last = at;
                scope.rows += present;
                *folders += 1;
                of = parent.get(&m).copied();
            }
        }
        // What the design stands on: the folders below one are together in the name order, with none of another's between.
        let apart = scopes.values().filter(|(s, folders)| s.last - s.first + 1 != *folders).count();
        say!("{} folders; those whose subfolders are not one run of the name order: {apart}", scopes.len());
        Ok(Folders { scopes: scopes.into_iter().map(|(m, (s, _))| (m, s)).collect(), parent })
    }

    /// A folder above a random photo (or its own), at a random height, with at least `least` photos.
    pub(super) fn some(&self, plan: &Plan, starts: &[usize], least: usize, rng: &mut Rng) -> Scope {
        loop {
            let photo = rng.below(plan.rows);
            let at = starts.partition_point(|s| *s <= photo) - 1;
            let mut up = vec![plan.folders[at].0];
            while let Some(p) = up.last().and_then(|m| self.parent.get(m)) {
                up.push(*p);
            }
            let scope = self.scopes[&up[rng.below(up.len())]];
            if scope.rows >= least {
                return scope;
            }
        }
    }
}

/// One range's photos still to come, the newest first.
struct Cursor {
    range: i64,
    ahead: VecDeque<(i64, i64)>,
    /// Whether all of them are in `ahead`.
    ended: bool,
}

/// A folder's photos in the sort's order.
struct Merge {
    cursors: Vec<Cursor>,
    heap: BinaryHeap<((i64, i64), usize)>,
    whole: usize,
    sifted: usize,
}

const NEXT: &str =
    "SELECT time, link FROM s WHERE range = ?1 AND (time, link) < (?2, ?3) ORDER BY time DESC, link DESC LIMIT ?4";

fn next_of(conn: &Connection, range: i64, from: (i64, i64), n: usize) -> Result<VecDeque<(i64, i64)>> {
    Ok(conn
        .prepare_cached(NEXT)?
        .query_map((range, from.0, from.1, i64::try_from(n)?), |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

impl Merge {
    /// The photos of `scope` older than `from`, found over `conns`.
    fn open(conns: &mut [Connection], plan: &Plan, scope: Scope, from: (i64, i64)) -> Result<Merge> {
        let (mut whole, mut parts) = (Vec::new(), Vec::new());
        let a = plan.chunks.partition_point(|c| c.folders.1 < scope.first);
        for (n, c) in plan.chunks.iter().enumerate().skip(a).take_while(|(_, c)| c.folders.0 <= scope.last) {
            let range = i64::try_from(n)?;
            if c.folders.0 >= scope.first && c.folders.1 <= scope.last { whole.push(range) } else { parts.push(range) }
        }
        let next = AtomicUsize::new(0);
        let mids: BTreeSet<i64> = if parts.is_empty() {
            BTreeSet::new()
        } else {
            plan.folders[scope.first..=scope.last].iter().map(|f| f.0).collect()
        };
        let (whole, parts, mids) = (&whole, &parts, &mids);
        let found = std::thread::scope(|s| {
            let all: Vec<_> = conns
                .iter_mut()
                .map(|conn| {
                    let next = &next;
                    s.spawn(move || -> Result<(Vec<Cursor>, usize)> {
                        let (mut cursors, mut sifted) = (Vec::new(), 0);
                        loop {
                            let n = next.fetch_add(1, Ordering::Relaxed);
                            if let Some(&range) = parts.get(n) {
                                let mut ahead = VecDeque::new();
                                let mut stmt = conn.prepare_cached(
                                    "SELECT time, link, mid FROM s WHERE range = ?1 AND (time, link) < (?2, ?3) ORDER BY time DESC, link DESC",
                                )?;
                                let mut rows = stmt.query((range, from.0, from.1))?;
                                while let Some(r) = rows.next()? {
                                    sifted += 1;
                                    if mids.contains(&r.get(2)?) {
                                        ahead.push_back((r.get(0)?, r.get(1)?));
                                    }
                                }
                                cursors.push(Cursor { range, ahead, ended: true });
                            } else if let Some(&range) = whole.get(n - parts.len()) {
                                let ahead = next_of(conn, range, from, 4)?;
                                cursors.push(Cursor { range, ended: ahead.len() < 4, ahead });
                            } else {
                                return Ok((cursors, sifted));
                            }
                        }
                    })
                })
                .collect();
            all.into_iter().map(|t| t.join().map_err(|_| "a reader panicked")?).collect::<Result<Vec<_>>>()
        })?;
        let sifted = found.iter().map(|(_, n)| n).sum();
        let cursors: Vec<Cursor> = found.into_iter().flat_map(|(c, _)| c).collect();
        let heap = cursors.iter().enumerate().filter_map(|(n, c)| c.ahead.front().map(|p| (*p, n))).collect();
        Ok(Merge { cursors, heap, whole: whole.len(), sifted })
    }

    fn page(&mut self, conn: &Connection) -> Result<Vec<(i64, i64)>> {
        let mut page = Vec::with_capacity(PAGE_ROWS);
        while page.len() < PAGE_ROWS {
            let Some((photo, n)) = self.heap.pop() else { break };
            page.push(photo);
            let cursor = &mut self.cursors[n];
            if cursor.ahead.pop_front() != Some(photo) {
                return Err("a cursor's first photo is not the one at the top of the heap".into());
            }
            if cursor.ahead.is_empty() && !cursor.ended {
                cursor.ahead = next_of(conn, cursor.range, photo, 64)?;
                cursor.ended = cursor.ahead.len() < 64;
            }
            if let Some(next) = cursor.ahead.front() {
                self.heap.push((*next, n));
            }
        }
        Ok(page)
    }
}

/// The count of a statement that writes one row of the probe's own tables: any other count means the probe did not file
/// the photo it read.
fn one(changed: usize) -> Result<()> {
    if changed == 1 { Ok(()) } else { Err(format!("{changed} rows changed where one was written").into()) }
}

/// The photos' own rows from the catalog, shared among `conns`: the time taken in milliseconds, and the XOR over the rows
/// of each row's columns that are integers (a checksum that shows the rows were read).
fn details(conns: &mut [Connection], page: &[(i64, i64)]) -> Result<(f64, i64)> {
    let mut links: Vec<i64> = page.iter().map(|p| p.1).collect();
    links.sort_unstable();
    let (columns, joins) = built(STAGES.len());
    let sql = format!("SELECT {columns} FROM links l{joins} WHERE l.id = ?1");
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    let checksum = std::thread::scope(|s| {
        let all: Vec<_> = conns
            .iter_mut()
            .map(|conn| {
                let (next, links, sql) = (&next, &links, &sql);
                s.spawn(move || -> Result<i64> {
                    let mut stmt = conn.prepare_cached(sql)?;
                    let mut checksum = 0_i64;
                    while let Some(link) = links.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let part: i64 = stmt.query_row([link], |r| {
                            (0..24).try_fold(0, |v, i| Ok(v ^ i64::from(matches!(r.get_ref(i)?, ValueRef::Integer(1)))))
                        })?;
                        checksum ^= part;
                    }
                    Ok(checksum)
                })
            })
            .collect();
        all.into_iter().try_fold(0_i64, |sum, t| -> Result<i64> {
            let part = t.join().map_err(|_| "a reader panicked")??;
            Ok(sum ^ part)
        })
    })?;
    Ok((start.elapsed().as_secs_f64() * 1e3, checksum))
}

pub(super) fn spread(what: &str, mut v: Vec<f64>) -> Result<()> {
    if v.is_empty() {
        return Ok(());
    }
    v.sort_by(f64::total_cmp);
    let at = |p: usize| v[(v.len() * p / 100).min(v.len() - 1)];
    say!(
        "{what:<62} half under {:7.1}, 95% under {:7.1}, most {:7.1} ms ({})",
        at(50),
        at(95),
        v[v.len() - 1],
        v.len()
    );
    Ok(())
}

pub(super) fn open(probe: &Probe, scratch: &str, tries: usize, rng: &mut Rng) -> Result<()> {
    const END: (i64, i64) = (i64::MAX, i64::MAX);
    let plan = Plan::new(probe)?;
    let folders = Folders::read(probe, &plan)?;
    let mut starts = Vec::with_capacity(plan.folders.len());
    let mut rows = 0;
    for (.., present) in &plan.folders {
        starts.push(rows);
        rows += present;
    }
    let conns = |n: usize| -> Result<Vec<Connection>> {
        (0..n)
            .map(|_| {
                let conn = Connection::open_with_flags(scratch, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                pg_dbfile::set_cache_size(&conn, 8 * u64::MIB)?;
                Ok(conn)
            })
            .collect()
    };
    let cold = |n: usize| -> Result<Vec<Connection>> {
        drop_cache(scratch)?;
        conns(n)
    };
    chunks::purge(scratch)?;
    let mut catalog = (0..8).map(|_| probe.open(8 * u64::MIB)).collect::<Result<Vec<_>>>()?;

    // Right before fast: the first page of some folders against reading the folder and sorting it.
    let (mut same, mut plain) = (0, Vec::new());
    for _ in 0..20 {
        let scope = loop {
            let s = folders.some(&plan, &starts, 1000, rng);
            if s.rows < 400_000 {
                break s;
            }
        };
        let start = Instant::now();
        let mut all: Vec<(i64, i64)> = Vec::with_capacity(scope.rows);
        let mut stmt = catalog[0].prepare_cached(
            "SELECT l.mtime, l.id FROM links l INDEXED BY links_mn WHERE l.mid = ?1 AND l.missing = 0",
        )?;
        for (mid, ..) in &plan.folders[scope.first..=scope.last] {
            let mut rows = stmt.query([mid])?;
            while let Some(r) = rows.next()? {
                all.push((r.get(0)?, r.get(1)?));
            }
        }
        all.sort_unstable_by(|a, b| b.cmp(a));
        plain.push(start.elapsed().as_secs_f64() * 1e6 / scope.rows as f64);
        let mut conns = conns(8)?;
        let mut merge = Merge::open(&mut conns, &plan, scope, END)?;
        let mut got = merge.page(&conns[0])?;
        got.extend(merge.page(&conns[0])?);
        same += usize::from(got == all[..got.len().min(all.len())] && got.len() == all.len().min(2 * PAGE_ROWS));
    }
    plain.sort_by(f64::total_cmp);
    say!(
        "the first 400 photos are those of reading the folder and sorting it: {same} of 20 folders; that read: {:.1} us a photo",
        plain[10]
    );

    let all = folders.scopes.values().copied().max_by_key(|s| s.rows).ok_or("no folders")?;
    for n in [1, 4, 8] {
        let mut took = Vec::new();
        for _ in 0..5 {
            let mut conns = cold(n)?;
            let start = Instant::now();
            let mut merge = Merge::open(&mut conns, &plan, all, END)?;
            if merge.page(&conns[0])?.is_empty() {
                return Err("the whole library's newest page is empty".into());
            }
            took.push(start.elapsed().as_secs_f64() * 1e3);
        }
        spread(&format!("whole library, the newest 200 found, {n} connections"), took)?;
    }
    let mut conns8 = conns(8)?;
    // The warm-up is the timed loop's own step, so it checks the same page.
    if Merge::open(&mut conns8, &plan, all, END)?.page(&conns8[0])?.is_empty() {
        return Err("the whole library's newest page is empty".into());
    }
    let mut took = Vec::new();
    for _ in 0..20 {
        let start = Instant::now();
        if Merge::open(&mut conns8, &plan, all, END)?.page(&conns8[0])?.is_empty() {
            return Err("the whole library's newest page is empty".into());
        }
        took.push(start.elapsed().as_secs_f64() * 1e3);
    }
    spread("whole library again, in memory", took)?;

    // Folders of every size: find the newest 200, then read their rows.
    let mut by_size: BTreeMap<usize, (Vec<f64>, Vec<f64>)> = BTreeMap::new();
    let (mut one, mut most_sifted, mut worst) = (Vec::new(), 0, (0.0, 0, 0, 0));
    let mut checksum = 0_i64;
    for n in 0..tries {
        let scope = folders.some(&plan, &starts, 2, rng);
        let mut conns = cold(8)?;
        let start = Instant::now();
        let mut merge = Merge::open(&mut conns, &plan, scope, END)?;
        let page = merge.page(&conns[0])?;
        let found = start.elapsed().as_secs_f64() * 1e3;
        most_sifted = most_sifted.max(merge.sifted);
        if found > worst.0 {
            worst = (found, scope.rows, merge.whole, merge.sifted);
        }
        let class = match scope.rows {
            0..10_000 => 10_000,
            10_000..100_000 => 100_000,
            100_000..1_000_000 => 1_000_000,
            1_000_000..10_000_000 => 10_000_000,
            _ => usize::MAX,
        };
        let read = if n % 4 == 0 {
            let (ms, sum) = details(&mut catalog[..1], &page)?;
            checksum ^= sum;
            one.push(ms);
            None
        } else {
            let (ms, sum) = details(&mut catalog, &page)?;
            checksum ^= sum;
            Some(ms)
        };
        let (finds, reads) = by_size.entry(class).or_default();
        finds.push(found);
        reads.extend(read);
    }
    for (class, (finds, reads)) in by_size {
        let name = if class == usize::MAX { "10 million or more".into() } else { format!("under {class}") };
        spread(&format!("folder of {name}: the newest 200 found"), finds)?;
        spread("    and their rows read from the catalog, 8 connections", reads)?;
    }
    spread("    their rows over 1 connection, any folder", one)?;
    say!(
        "slowest to find: {:.0} ms, a folder of {} photos, {} whole ranges, {} entries sifted; most sifted {most_sifted}",
        worst.0,
        worst.1,
        worst.2,
        worst.3
    );

    // On from there, and to a random date.
    let (mut next, mut rows, mut jumps, mut jump_rows) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for _ in 0..10 {
        let scope = folders.some(&plan, &starts, 1_000_000, rng);
        let photo = rng.below(plan.rows);
        let chunk = i64::try_from(rng.below(plan.chunks.len()))?;
        let mut conns = cold(8)?;
        let date: i64 = conns[0].query_row(
            "SELECT time FROM s WHERE range = ?1 ORDER BY time LIMIT 1 OFFSET ?2",
            (chunk, i64::try_from(photo % 40_000)?),
            |r| r.get(0),
        )?;
        drop(conns);
        conns = cold(8)?;
        let start = Instant::now();
        let mut merge = Merge::open(&mut conns, &plan, scope, (date, i64::MAX))?;
        let page = merge.page(&conns[0])?;
        jumps.push(start.elapsed().as_secs_f64() * 1e3);
        let (ms, sum) = details(&mut catalog, &page)?;
        checksum ^= sum;
        jump_rows.push(ms);
        for _ in 0..40 {
            let start = Instant::now();
            let page = merge.page(&conns[0])?;
            next.push(start.elapsed().as_secs_f64() * 1e3);
            let (ms, sum) = details(&mut catalog, &page)?;
            checksum ^= sum;
            rows.push(ms);
        }
    }
    spread("jump to a random date in a folder of a million or more", jumps)?;
    spread("    and the rows there, 8 connections", jump_rows)?;
    spread("the next 200 found, scrolling on", next)?;
    spread("    and their rows, 8 connections", rows)?;
    say!("checksum of the photos' rows read (the XOR of their columns): {checksum:x}");

    // The scrollbar: how many photos each day has in a folder, from the counts.
    let (mut took, mut days) = (Vec::new(), 0);
    for n in 0..20 {
        let scope = if n == 0 { all } else { folders.some(&plan, &starts, 100_000, rng) };
        let conns = cold(1)?;
        let a = plan.chunks.partition_point(|c| c.folders.1 < scope.first);
        let b = plan.chunks.partition_point(|c| c.folders.0 <= scope.last);
        let start = Instant::now();
        let found: Vec<(i64, i64)> = conns[0]
            .prepare("SELECT day, sum(n) FROM c WHERE range >= ?1 AND range < ?2 GROUP BY day ORDER BY day")?
            .query_map((i64::try_from(a)?, i64::try_from(b)?), |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let ms = start.elapsed().as_secs_f64() * 1e3;
        if n == 0 {
            days = found.len();
            say!("the scrollbar's counts, whole library: {ms:.0} ms, {days} days");
        } else {
            took.push(ms);
        }
    }
    if std::hint::black_box(days) == 0 {
        return Err("the scrollbar's counts found no days".into());
    }
    spread("the scrollbar's counts, folders of 100,000 or more", took)
}

/// What keeping the index costs: photos added to a few folders, and photos all over changed, each in transactions of
/// 10,000 as a scan's are.
pub(super) fn upkeep(scratch: &str, rng: &mut Rng) -> Result<()> {
    let conn = Connection::open(scratch)?;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL")?;
    pg_dbfile::set_cache_size(&conn, 8 * u64::MIB)?;
    let ranges: i64 = conn.query_row("SELECT max(range) + 1 FROM s", [], |r| r.get(0))?;
    let mut link = 1_i64 << 40;
    for (what, folders) in [("added, 100,000 to each of 2 ranges", 2), ("added, 2,000 to each of 100 ranges", 100)] {
        let start = Instant::now();
        let mut n = 0;
        for _ in 0..folders {
            let range = i64::try_from(rng.below(usize::try_from(ranges)?))?;
            let (low, high): (i64, i64) =
                conn.query_row("SELECT min(time), max(time) FROM s WHERE range = ?1", [range], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            let each: u32 = 200_000 / folders;
            for batch in 0..each.div_ceil(10_000) {
                conn.execute_batch("BEGIN IMMEDIATE")?;
                {
                    // Scoped so that the statement is finished before the commit.
                    let mut add = conn.prepare_cached("INSERT INTO s VALUES (?1, ?2, ?3, 0)")?;
                    for _ in 0..(each - batch * 10_000).min(10_000) {
                        link += 1;
                        let time = low + i64::try_from(rng.below(usize::try_from(high - low + 1)?))?;
                        one(add.execute((range, time, link))?)?;
                        n += 1;
                    }
                }
                conn.execute_batch("COMMIT")?;
            }
        }
        say!("{what}: {:.1} us a photo", start.elapsed().as_secs_f64() * 1e6 / f64::from(n));
    }
    let mut some = Vec::new();
    for _ in 0..50_000 {
        let range = i64::try_from(rng.below(usize::try_from(ranges)?))?;
        some.push(range);
    }
    let mut picked = Vec::new();
    for range in &some {
        // No photo at or after the date is a normal outcome (no row); any other error stops the run.
        let found = conn
            .prepare_cached("SELECT time, link, mid FROM s WHERE range = ?1 AND time >= ?2 ORDER BY time LIMIT 1")?
            .query_row((range, 132_000_000_000_000_000 + i64::try_from(rng.below(2_000_000_000_000_000))?), |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
            })
            .optional()?;
        picked.push(found.map(|p| (*range, p)));
    }
    let picked: Vec<_> = picked.into_iter().flatten().collect();
    let conn = {
        drop(conn);
        drop_cache(scratch)?;
        let conn = Connection::open(scratch)?;
        conn.execute_batch("PRAGMA synchronous = NORMAL")?;
        pg_dbfile::set_cache_size(&conn, 8 * u64::MIB)?;
        conn
    };
    let start = Instant::now();
    for batch in picked.chunks(10_000) {
        conn.execute_batch("BEGIN IMMEDIATE")?;
        for (range, (time, link, mid)) in batch {
            let removed = conn
                .prepare_cached("DELETE FROM s WHERE range = ?1 AND time = ?2 AND link = ?3")?
                .execute((range, time, link))?;
            one(removed)?;
            let time = 132_000_000_000_000_000 + i64::try_from(rng.below(2_000_000_000_000_000))?;
            let added = conn
                .prepare_cached("INSERT OR IGNORE INTO s VALUES (?1, ?2, ?3, ?4)")?
                .execute((range, time, link, mid))?;
            one(added)?;
        }
        conn.execute_batch("COMMIT")?;
    }
    say!(
        "changed, {} photos all over the library, from the drive: {:.0} us a photo",
        picked.len(),
        start.elapsed().as_secs_f64() * 1e6 / picked.len() as f64
    );
    Ok(())
}
