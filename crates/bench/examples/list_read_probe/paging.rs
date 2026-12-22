//! The grid read a page at a time from the catalog's own name index, with no list in memory: what it keeps, and what a
//! jump, a scroll and a large folder take. One connection with a small cache and prepared statements, as an app's reader
//! keeps them.

use super::*;

/// The rows of a page: more than a 4K window of small cells shows.
const ROWS: usize = 200;
/// A folder with more rows than this is jumped into from a mark (a name every so many rows).
const MARKED: usize = 16_384;
const EVERY: usize = 1024;

/// Where the list's folders begin: the only thing kept for the whole library.
struct Starts {
    /// Each folder with present links, in the list's order: the row it begins at, and its id.
    folders: Vec<(usize, i64)>,
    rows: usize,
}

impl Starts {
    fn read(conn: &Connection) -> Result<Starts> {
        let mut stmt = conn.prepare(
            "SELECT mf.id, sum(fo.present) FROM mfolders mf CROSS JOIN folders fo INDEXED BY folders_mid ON fo.mid = mf.id
             GROUP BY mf.key ORDER BY mf.key",
        )?;
        let (mut folders, mut rows) = (Vec::new(), 0);
        let mut read = stmt.query([])?;
        while let Some(r) = read.next()? {
            let present: usize = r.get(1)?;
            if present > 0 {
                folders.push((rows, r.get(0)?));
                rows += present;
            }
        }
        Ok(Starts { folders, rows })
    }

    /// The folder row `at` is in: its place among the folders, its id, the row in it, and its rows.
    fn folder_of(&self, at: usize) -> (usize, i64, usize, usize) {
        let n = self.folders.partition_point(|(start, _)| *start <= at) - 1;
        let (start, mid) = self.folders[n];
        let end = self.folders.get(n + 1).map_or(self.rows, |(start, _)| *start);
        (n, mid, at - start, end - start)
    }
}

struct Pager<'p> {
    conn: Connection,
    starts: &'p Starts,
    columns: String,
    joins: String,
}

/// A row's place: its folder, its name's key and its link.
#[derive(Clone)]
struct At {
    folder: usize,
    name: Vec<u8>,
    link: i64,
}

impl Pager<'_> {
    /// The name `skip` rows on from `from` in the folder `mid`, from the index alone.
    fn name_at(&self, mid: i64, from: &[u8], skip: usize) -> Result<Vec<u8>> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT path_name_key(l.name) FROM links l INDEXED BY links_mn
                 WHERE l.mid = ?1 AND l.missing = 0 AND path_name_key(l.name) >= ?2
                 ORDER BY path_name_key(l.name), l.id LIMIT 1 OFFSET ?3",
            )?
            .query_row((mid, from, i64::try_from(skip)?), |r| r.get(0))?)
    }

    /// The page of rows after `at` (or before it, the nearest first), with every column of the grid's entry, and the XOR of
    /// those columns over the page: a checksum that shows the reads were used.
    fn page(&self, at: &At, back: bool) -> Result<(Vec<(At, f64)>, i64)> {
        let (cmp, dir) = if back { ("<", "DESC") } else { (">", "ASC") };
        let sql = format!(
            "SELECT path_name_key(l.name), {} FROM links l INDEXED BY links_mn{}
             WHERE l.mid = ?1 AND l.missing = 0 AND path_name_key(l.name) {cmp}= ?2
               AND (path_name_key(l.name) {cmp} ?2 OR l.id {cmp} ?3) AND v.verdict IS NOT 1
             ORDER BY path_name_key(l.name) {dir}, l.id {dir} LIMIT ?4",
            self.columns, self.joins
        );
        let mut page: Vec<(At, f64)> = Vec::with_capacity(ROWS);
        let mut checksum = 0_i64;
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let (mut folder, mut name, mut link) = (at.folder, at.name.clone(), at.link);
        loop {
            {
                // Scoped so that the rows, which borrow the statement, are finished before its status is read.
                let mut rows =
                    stmt.query((self.starts.folders[folder].1, &name, link, i64::try_from(ROWS - page.len())?))?;
                while let Some(r) = rows.next()? {
                    let mut sum = 0;
                    for i in 2..24 {
                        if let ValueRef::Integer(n) = r.get_ref(i)? {
                            sum ^= n;
                        }
                    }
                    checksum ^= sum;
                    let (w, h): (Option<f64>, Option<f64>) = (r.get("width")?, r.get("height")?);
                    let aspect = match (w, h) {
                        (Some(w), Some(h)) if h > 0.0 => w / h,
                        _ => 1.0,
                    };
                    page.push((At { folder, name: r.get(0)?, link: r.get(1)? }, aspect));
                }
            }
            if stmt.get_status(StatementStatus::Sort) != 0 {
                return Err("the page sorted".into());
            }
            let next =
                if back { folder.checked_sub(1) } else { Some(folder + 1).filter(|n| *n < self.starts.folders.len()) };
            let (Some(next), true) = (next, page.len() < ROWS) else { return Ok((page, checksum)) };
            folder = next;
            // A key no name's is above or below.
            (name, link) = if back { (vec![0xff; 600], i64::MAX) } else { (Vec::new(), 0) };
        }
    }
}

/// The links a reader counted, and the folders whose own count differs: each one's id, its own count and the index's.
type Counted = (i64, Vec<(i64, i64, i64)>);

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1e3
}

fn spread(what: &str, mut v: Vec<f64>) -> Result<()> {
    if v.is_empty() {
        say!("{what:<58} none");
        return Ok(());
    }
    v.sort_by(f64::total_cmp);
    let at = |p: usize| v[(v.len() * p / 100).min(v.len() - 1)];
    say!(
        "{what:<58} half under {:7.1}, 95% under {:7.1}, 99% under {:7.1}, most {:8.1} ms ({})",
        at(50),
        at(95),
        at(99),
        v[v.len() - 1],
        v.len()
    );
    Ok(())
}

pub(super) fn paging(probe: &Probe, jumps: usize, rng: &mut Rng) -> Result<()> {
    let start = Instant::now();
    let conn = probe.open(8 * u64::MIB)?;
    let starts = Starts::read(&conn)?;
    say!(
        "the folders' starts: {} folders with files, {} rows, read in {:.2} s, {:.1} MB kept",
        starts.folders.len(),
        starts.rows,
        start.elapsed().as_secs_f64(),
        (starts.folders.len() * size_of::<(usize, i64)>()) as f64 / 1e6
    );
    let again = Instant::now();
    let read_again = Starts::read(&conn)?;
    say!("read again: {:.2} s", again.elapsed().as_secs_f64());
    if read_again.folders.len() != starts.folders.len() || read_again.rows != starts.rows {
        return Err("the folders' starts, read again, differ from the first read".into());
    }
    let sizes: Vec<usize> = (0..starts.folders.len()).map(|n| starts.folder_of(starts.folders[n].0).3).collect();
    for over in [1_000, 16_384, 100_000, 1_000_000] {
        let large: Vec<usize> = sizes.iter().copied().filter(|s| *s > over).collect();
        say!(
            "folders over {over}: {}, with {:.1}% of the rows",
            large.len(),
            100.0 * large.iter().sum::<usize>() as f64 / starts.rows as f64
        );
    }
    let (columns, joins) = built(STAGES.len());
    // `links l` is the statement's first table here, so the joins follow it as in the list's.
    let pager = Pager { conn, starts: &starts, columns, joins };

    // The marks of the largest folders: every 1,024th name, read from the index alone.
    let mut largest: Vec<usize> = (0..sizes.len()).filter(|n| sizes[*n] > MARKED).collect();
    largest.sort_unstable_by_key(|n| std::cmp::Reverse(sizes[*n]));
    let mut marks: std::collections::BTreeMap<usize, Vec<Vec<u8>>> = std::collections::BTreeMap::new();
    let (mut all, mut walked, mut kept) = (0.0, 0, 0);
    for (nth, &folder) in largest.iter().enumerate() {
        // The three largest, then a spread of the others.
        if nth >= 3 && nth % (largest.len() / 12).max(1) != 0 {
            continue;
        }
        let start = Instant::now();
        let mut names = Vec::new();
        let mut stmt = pager.conn.prepare_cached(
            "SELECT path_name_key(l.name) FROM links l INDEXED BY links_mn
             WHERE l.mid = ?1 AND l.missing = 0 ORDER BY path_name_key(l.name), l.id",
        )?;
        let mut rows = stmt.query([starts.folders[folder].1])?;
        let mut n = 0;
        while let Some(r) = rows.next()? {
            if n % EVERY == 0 {
                let name: Vec<u8> = r.get(0)?;
                kept += name.len() + size_of::<Vec<u8>>();
                names.push(name);
            }
            n += 1;
        }
        let took = start.elapsed().as_secs_f64();
        if nth < 3 {
            say!("marks of a folder of {n} files: {took:.1} s, {:.0} rows/s, {} marks", n as f64 / took, names.len());
        }
        (all, walked) = (all + took, walked + n);
        if marks.insert(folder, names).is_some() {
            return Err(format!("folder {folder} is marked twice").into());
        }
    }
    say!(
        "marks of {} folders of {}: {walked} rows in {all:.1} s, {:.2} MB kept",
        marks.len(),
        largest.len(),
        kept as f64 / 1e6
    );

    // Jumps to rows spread over the list: to the name, then its page.
    let (mut small, mut walk, mut marked) = (Vec::new(), Vec::new(), Vec::new());
    let mut means = Vec::new();
    let mut checksum = 0_i64;
    for _ in 0..jumps {
        let at = rng.below(starts.rows);
        let (folder, mid, row, rows) = starts.folder_of(at);
        let start = Instant::now();
        let name = match marks.get(&folder) {
            Some(names) => pager.name_at(mid, &names[row / EVERY], row % EVERY)?,
            // In a large folder with no marks the walk is over every row before: capped here, to bound the probe.
            None if rows > MARKED => pager.name_at(mid, &[], row.min(1_000_000))?,
            None => pager.name_at(mid, &[], row)?,
        };
        let (page, sum) = pager.page(&At { folder, name, link: 0 }, false)?;
        checksum ^= sum;
        let took = ms(start);
        means.push(page.iter().map(|(_, aspect)| aspect).sum::<f64>() / page.len().max(1) as f64);
        match (marks.contains_key(&folder), rows > MARKED) {
            (true, _) => marked.push(took),
            (_, true) => walk.push(took),
            _ => small.push(took),
        }
    }
    spread("jump, in a folder of up to 16,384", small)?;
    spread("jump, in a larger folder with marks", marked)?;
    spread("jump, in a larger folder without (walk capped at 1M rows)", walk)?;

    // Scrolling: 40 pages on from a random row, one after another, then 20 back from where it stood.
    let (mut on, mut back, mut read) = (Vec::new(), Vec::new(), 0);
    for _ in 0..jumps / 10 {
        let (folder, _, _, _) = starts.folder_of(rng.below(starts.rows));
        let first = At { folder, name: Vec::new(), link: 0 };
        let mut at = first.clone();
        for _ in 0..40 {
            let start = Instant::now();
            let (page, sum) = pager.page(&at, false)?;
            checksum ^= sum;
            on.push(ms(start));
            read += page.len();
            let Some((last, _)) = page.last() else { break };
            at = last.clone();
        }
        let mut at = first;
        for _ in 0..20 {
            let start = Instant::now();
            let (page, sum) = pager.page(&at, true)?;
            checksum ^= sum;
            back.push(ms(start));
            let Some((last, _)) = page.last() else { break };
            at = last.clone();
        }
    }
    let seconds = on.iter().sum::<f64>() / 1e3;
    spread("scroll on, a page of 200", on)?;
    spread("scroll back, a page of 200", back)?;
    say!("scrolling on without a pause: {:.0} rows/s", read as f64 / seconds);
    say!("checksum of the pages read (the XOR of their columns): {checksum:x}");

    // The height of the whole list from the mean shape of the pages looked at: how far a guess from them is off.
    let n = means.len() as f64;
    let mean = means.iter().sum::<f64>() / n;
    let sd = (means.iter().map(|m| (m - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    say!(
        "mean width over height, from {n} pages: {mean:.3}; a page's differs by {:.0}% (standard deviation), the mean of all by {:.1}%",
        100.0 * sd / mean,
        100.0 * sd / n.sqrt() / mean
    );
    say!("the connection's page cache: {:.1} MB", pg_dbfile::cache_used(&pager.conn)? as f64 / 1e6);
    Ok(())
}

/// Whether each folder's stored count is its present links, counted in the name index by `workers` connections; and the
/// list the session shows.
pub(super) fn counts(probe: &Probe, workers: usize) -> Result<()> {
    let conn = probe.open(8 * u64::MIB)?;
    let session: (Vec<u8>, i64, String, String) =
        conn.query_row("SELECT folder, recursive, query, sort FROM session WHERE id = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
    say!(
        "session: folder {:?}, recursive {}, query {}, sort {}",
        String::from_utf8_lossy(&session.0),
        session.1,
        session.2,
        session.3
    );
    let stored: Vec<(i64, i64)> = conn
        .prepare("SELECT mid, sum(present) FROM folders GROUP BY mid ORDER BY mid")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let next = std::sync::atomic::AtomicUsize::new(0);
    let start = Instant::now();
    let found = std::thread::scope(|s| {
        let all: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| -> Result<Counted> {
                    let conn = probe.open(16 * u64::MIB)?;
                    let mut count = conn.prepare(
                        "SELECT count(*) FROM links l INDEXED BY links_mn WHERE l.mid = ?1 AND l.missing = 0",
                    )?;
                    let (mut rows, mut wrong) = (0, Vec::new());
                    loop {
                        let from = next.fetch_add(64, std::sync::atomic::Ordering::Relaxed);
                        let Some(some) = stored.get(from..(from + 64).min(stored.len())).filter(|s| !s.is_empty())
                        else {
                            break;
                        };
                        for (mid, present) in some {
                            let n: i64 = count.query_row([mid], |r| r.get(0))?;
                            rows += n;
                            if n != *present {
                                wrong.push((*mid, *present, n));
                            }
                        }
                    }
                    Ok((rows, wrong))
                })
            })
            .collect();
        all.into_iter().map(|t| t.join().map_err(|_| "a counter panicked")?).collect::<Result<Vec<_>>>()
    })?;
    let rows: i64 = found.iter().map(|(n, _)| n).sum();
    let wrong: Vec<_> = found.into_iter().flat_map(|(_, w)| w).collect();
    say!(
        "stored {} present links, counted {rows}, in {:.0} s; folders whose counts differ: {} {:?}",
        stored.iter().map(|(_, n)| n).sum::<i64>(),
        start.elapsed().as_secs_f64(),
        wrong.len(),
        wrong.iter().take(5).collect::<Vec<_>>()
    );
    Ok(())
}

/// A sort's index, on a scratch catalog alone (it is written): its size and time, what it adds to a change of the files,
/// and the pages it serves.
pub(super) fn sorted(probe: &Probe, rng: &mut Rng) -> Result<()> {
    if !probe.file.contains("scratch") {
        return Err("only on a scratch catalog: the index is written to it".into());
    }
    let conn = pg_catalog::fixture::open_raw(std::path::Path::new(&probe.file), PathRules::Windows)?;
    let files: i64 = conn.query_row("SELECT count(*) FROM files", [], |r| r.get(0))?;
    let pages = || -> Result<i64> { Ok(conn.query_row("PRAGMA page_count", [], |r| r.get(0))?) };
    // One change of a file in thirty, rolled back: the update untimed (`touch`), and timed (`change`).
    let touch = || -> Result<()> {
        conn.execute_batch(
            "BEGIN IMMEDIATE; UPDATE files SET mtime = mtime + 864000000000 * (id % 4000) WHERE id % 30 = 7; ROLLBACK;",
        )?;
        Ok(())
    };
    let change = || -> Result<f64> {
        let start = Instant::now();
        touch()?;
        Ok(start.elapsed().as_secs_f64() * 1e6 / (files as f64 / 30.0))
    };
    conn.execute_batch("DROP INDEX IF EXISTS probe_mtime")?;
    // Times spread as a library's are, so the index's order is not the files'.
    conn.execute_batch("UPDATE files SET mtime = 130000000000000000 + (id * 2654435761 % 4000000007) * 800000")?;
    touch()?;
    let without = change()?;
    let (before, start) = (pages()?, Instant::now());
    conn.execute_batch("CREATE INDEX probe_mtime ON files(mtime)")?;
    say!(
        "index on the modified time of {files} files: {:.1} s, {:.1} bytes a file",
        start.elapsed().as_secs_f64(),
        (pages()? - before) as f64 * PAGE as f64 / files as f64
    );
    touch()?;
    say!("a change of one file's time: {without:.1} us without the index, {:.1} us with it", change()?);
    let (columns, joins) = built(STAGES.len());
    let joins = joins.replacen(" CROSS JOIN files f ON f.id = l.file_id", "", 1);
    let sql = format!(
        "SELECT {columns} FROM files f INDEXED BY probe_mtime CROSS JOIN links l INDEXED BY links_file ON l.file_id = f.id AND l.missing = 0{joins}
         WHERE f.mtime <= ?1 ORDER BY f.mtime DESC LIMIT {ROWS}"
    );
    let mut took = Vec::new();
    for _ in 0..500 {
        let at: i64 = conn.query_row(
            "SELECT mtime FROM files WHERE id >= ?1 LIMIT 1",
            [i64::try_from(rng.below(usize::try_from(files)?))?],
            |r| r.get(0),
        )?;
        let start = Instant::now();
        let mut kept = Vec::with_capacity(ROWS);
        take(&conn, &sql, [at], &mut kept)?;
        took.push(ms(start));
    }
    spread("a page of 200 by modified time, at a random time", took)
}

/// The files of one rating, found from the ratings and put in name order, against the list's filter.
pub(super) fn rated(probe: &Probe) -> Result<()> {
    let conn = probe.open(GRID_CACHE)?;
    let start = Instant::now();
    let counts: Vec<(i64, i64)> = conn
        .prepare("SELECT rating, count(*) FROM ratings GROUP BY rating ORDER BY rating")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    say!("ratings: {counts:?} counted in {:.2} s", start.elapsed().as_secs_f64());
    for (rating, _) in counts {
        let start = Instant::now();
        let mut found: Vec<(Vec<u8>, Vec<u8>, i64)> = conn
            .prepare(
                "SELECT mf.key, path_name_key(l.name), l.id FROM ratings r CROSS JOIN links l INDEXED BY links_file ON l.file_id = r.file_id
                 CROSS JOIN mfolders mf ON mf.id = l.mid WHERE r.rating = ?1 AND l.missing = 0",
            )?
            .query_map([rating], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        found.sort_unstable();
        say!(
            "rating {rating}: {} files found from the ratings, in name order: {:.2} s",
            found.len(),
            start.elapsed().as_secs_f64()
        );
    }
    Ok(())
}
