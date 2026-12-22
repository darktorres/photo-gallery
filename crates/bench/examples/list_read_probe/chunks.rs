//! The list cut into chunks that don't depend on each other, so that it can be read by several workers, with each chunk's
//! pages read ahead in blocks. A chunk is a run of folders or a run of names in one large folder: about 100,000 rows. The
//! chunks in order are the list in order, so they are also the ranges of `docs/plans/PAGED_GRID_PLAN.md`.
//!
//! Reading ahead only puts pages into Windows' file cache: every row still comes from SQLite.

use std::os::windows::fs::OpenOptionsExt;

use super::*;

/// The rows of a chunk: the environment's `RANGE_ROWS`, or 100,000.
pub(super) fn range_rows() -> Result<usize> {
    Ok(std::env::var("RANGE_ROWS").map_or(Ok(100_000), |s| s.replace('_', "").parse())?)
}
/// `FILE_FLAG_NO_BUFFERING`: the read goes to the drive, past Windows' file cache.
const NO_BUFFERING: u32 = 0x2000_0000;
/// The pages of one read at most (1 MB), and how far apart two pages may be to go in one read (64 KB).
const BLOCK: u32 = 256;
const GAP: u32 = 16;

enum Span {
    Folders { from: Vec<u8>, to: Option<Vec<u8>> },
    Names { mid: i64, from: Vec<u8>, to: Option<Vec<u8>> },
}

pub(super) struct Chunk {
    span: Span,
    /// The leaves of `links_mn` it lies in: first and last, for each folder.
    pub(super) leaves: Vec<(usize, usize)>,
    /// Its first folder and its last, by their places in `Plan::folders`.
    pub(super) folders: (usize, usize),
}

impl Chunk {
    /// The chunk's present links in the list's order: `columns` of them and of what `joins` joins to them.
    pub(super) fn read(
        &self,
        conn: &Connection,
        columns: &str,
        joins: &str,
        mut row: impl FnMut(&rusqlite::Row) -> Result<()>,
    ) -> Result<()> {
        let (of, order, upper) = match &self.span {
            Span::Folders { to, .. } => ("mf.key >= ?1", "mf.key, ", to.as_ref().map(|_| " AND mf.key < ?2")),
            Span::Names { to, .. } => (
                "path_name_key(l.name) >= ?1 AND mf.id = ?3",
                "",
                to.as_ref().map(|_| " AND path_name_key(l.name) < ?2"),
            ),
        };
        let upper = upper.unwrap_or(" AND ?2 IS NULL");
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {columns} FROM {NAMED}{joins} WHERE l.missing = 0 AND {of}{upper}
             ORDER BY {order}path_name_key(l.name), l.id"
        ))?;
        {
            // Scoped so that the rows, which borrow the statement, are finished before its status is read.
            let mut rows = match &self.span {
                Span::Folders { from, to } => stmt.query((from, to))?,
                Span::Names { mid, from, to } => stmt.query((from, to, mid))?,
            };
            while let Some(r) = rows.next()? {
                row(r)?;
            }
        }
        if stmt.get_status(StatementStatus::Sort) != 0 {
            return Err("the statement sorted: it is not the list's plan".into());
        }
        Ok(())
    }

    /// The links of one merged folder of the chunk, in name order and from the name index alone, until `more` says no.
    pub(super) fn names_in(&self, conn: &Connection, mid: i64, mut more: impl FnMut(i64) -> bool) -> Result<()> {
        const NAMES: &str = "SELECT l.id FROM links l INDEXED BY links_mn WHERE l.mid = ?1 AND l.missing = 0";
        const ORDER: &str = " ORDER BY path_name_key(l.name), l.id";
        let (from, to) = match &self.span {
            Span::Folders { .. } => (None, None),
            Span::Names { from, to, .. } => (Some(from), to.as_ref()),
        };
        let test = match (from, to) {
            (Some(_), Some(_)) => " AND path_name_key(l.name) >= ?2 AND path_name_key(l.name) < ?3",
            (Some(_), None) => " AND path_name_key(l.name) >= ?2 AND ?3 IS NULL",
            _ => " AND ?2 IS NULL AND ?3 IS NULL",
        };
        let mut stmt = conn.prepare_cached(&format!("{NAMES}{test}{ORDER}"))?;
        let mut rows = stmt.query((mid, from, to))?;
        while let Some(r) = rows.next()? {
            if !more(r.get(0)?) {
                break;
            }
        }
        Ok(())
    }
}

pub(super) struct Plan {
    pub(super) chunks: Vec<Chunk>,
    /// The leaves of the list's four trees, each with the greatest key it can hold.
    pub(super) index: Vec<(i64, u32)>,
    pub(super) links: Vec<(i64, u32)>,
    pub(super) files: Vec<(i64, u32)>,
    pub(super) analysis: Vec<(i64, u32)>,
    /// The merged folders in the list's order: each one's id, key and present links.
    pub(super) folders: Vec<(i64, Vec<u8>, usize)>,
    /// The list's rows by the folders' own counts.
    pub(super) rows: usize,
}

/// The first column of an index's record, an integer.
fn first_column(record: &[u8]) -> i64 {
    let (header, h) = varint(record);
    let (kind, _) = varint(&record[h..]);
    let from = usize::try_from(header).unwrap_or(0);
    let len = match kind {
        9 => return 1,
        1..=4 => usize::try_from(kind).unwrap_or(0),
        5 => 6,
        6 => 8,
        _ => 0,
    };
    record[from..from + len].iter().fold(0, |v, &b| v << 8 | i64::from(b))
}

/// The leaves of `links_mn`, each with the merged folder of the entry above it: the greatest folder it can hold.
fn index_leaves(file: &std::fs::File, conn: &Connection) -> Result<Vec<(i64, u32)>> {
    let root: u32 = conn.query_row("SELECT rootpage FROM sqlite_schema WHERE name = 'links_mn'", [], |r| r.get(0))?;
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
                    let at = usize::from(u16::from_be_bytes([page[12 + 2 * i], page[13 + 2 * i]])) + 4;
                    first_column(&page[at + varint(&page[at..]).1..])
                } else {
                    upper
                };
                next.push((key, child));
            }
        }
        level = next;
    }
}

impl Plan {
    pub(super) fn new(probe: &Probe) -> Result<Plan> {
        let each = range_rows()?;
        let start = Instant::now();
        let conn = probe.open(64 * u64::MIB)?;
        let file = std::fs::File::open(&probe.file)?;
        let index = index_leaves(&file, &conn)?;
        let links = keyed_leaves(&file, &conn, "links")?;
        let files = keyed_leaves(&file, &conn, "files")?;
        let analysis = keyed_leaves(&file, &conn, "analysis")?;
        let pages = start.elapsed();
        let folders: Vec<(i64, Vec<u8>, usize)> = conn
            .prepare(
                "SELECT mf.id, mf.key, sum(fo.present) FROM mfolders mf CROSS JOIN folders fo INDEXED BY folders_mid ON fo.mid = mf.id
                 GROUP BY mf.key ORDER BY mf.key",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut chunks = Vec::new();
        /// The chunk being filled: its first folder's key, its leaves, its rows, and its first folder's place.
        type Filling = (Vec<u8>, Vec<(usize, usize)>, usize, usize);
        let mut open: Option<Filling> = None;
        let mut page = vec![0_u8; PAGE];
        for (place, (mid, key, present)) in folders.iter().enumerate() {
            let lo = index.partition_point(|(upper, _)| upper < mid);
            let hi = index.partition_point(|(upper, _)| upper <= mid).min(index.len() - 1);
            let full = open.as_ref().is_some_and(|(_, _, rows, _)| *rows >= each);
            if (full || *present > each * 3 / 2)
                && let Some((from, leaves, _, first)) = open.take()
            {
                chunks.push(Chunk {
                    span: Span::Folders { from, to: Some(key.clone()) },
                    leaves,
                    folders: (first, place - 1),
                });
            }
            if *present > each * 3 / 2 {
                let step = (each * (hi - lo + 1) / present).max(1);
                let (mut from, mut first) = (Vec::new(), lo);
                for at in (lo + step..hi).step_by(step) {
                    page_at(&file, index[at].1, &mut page)?;
                    let (of, missing, name): (i64, i64, Vec<u8>) = conn.query_row(
                        "SELECT mid, missing, path_name_key(name) FROM links WHERE id = ?1",
                        [first_rowid(&page)],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )?;
                    // The missing names come after the present ones, and what is left goes in the last chunk.
                    if of != *mid || missing != 0 {
                        break;
                    }
                    if name > from {
                        let span = Span::Names { mid: *mid, from, to: Some(name.clone()) };
                        chunks.push(Chunk { span, leaves: vec![(first, at)], folders: (place, place) });
                        (from, first) = (name, at);
                    }
                }
                chunks.push(Chunk {
                    span: Span::Names { mid: *mid, from, to: None },
                    leaves: vec![(first, hi.min(first + 2 * step))],
                    folders: (place, place),
                });
            } else {
                let (_, leaves, rows, _) = open.get_or_insert_with(|| (key.clone(), Vec::new(), 0, place));
                if *present > 0 {
                    leaves.push((lo, hi));
                }
                *rows += present;
            }
        }
        if let Some((from, leaves, _, first)) = open {
            chunks.push(Chunk { span: Span::Folders { from, to: None }, leaves, folders: (first, folders.len() - 1) });
        }
        let rows = folders.iter().map(|(.., present)| present).sum();
        say!(
            "plan: {} chunks of {rows} rows, {} folders; page maps {:.1} s, folders and cuts {:.1} s",
            chunks.len(),
            folders.len(),
            pages.as_secs_f64(),
            start.elapsed().saturating_sub(pages).as_secs_f64()
        );
        Ok(Plan { chunks, index, links, files, analysis, folders, rows })
    }

    /// Reads ahead what `chunk`'s rows are read from: its part of the name index, its links, and (`joined`) their files
    /// and analyses.
    pub(super) fn read_ahead(
        &self,
        conn: &Connection,
        file: &std::fs::File,
        chunk: &Chunk,
        joined: bool,
    ) -> Result<()> {
        fetch(file, chunk.leaves.iter().flat_map(|&(a, b)| &self.index[a..=b]).map(|l| l.1).collect())?;
        let ids_of = |column: &str| -> Result<Vec<i64>> {
            let mut ids = Vec::new();
            chunk.read(conn, column, "", |r| {
                ids.push(r.get(0)?);
                Ok(())
            })?;
            Ok(ids)
        };
        fetch(file, leaves_of(&self.links, &ids_of("l.id")?))?;
        if joined {
            let ids = ids_of("l.file_id")?;
            let mut pages = leaves_of(&self.files, &ids);
            pages.extend(leaves_of(&self.analysis, &ids));
            fetch(file, pages)?;
        }
        Ok(())
    }
}

/// Reads `pages` into Windows' file cache, in the file's order and in blocks.
fn fetch(file: &std::fs::File, mut pages: Vec<u32>) -> Result<()> {
    pages.sort_unstable();
    pages.dedup();
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for p in pages {
        match runs.last_mut() {
            Some((from, to)) if p - *to <= GAP && p - *from < BLOCK => *to = p,
            _ => runs.push((p, p)),
        }
    }
    let mut block = vec![0_u8; BLOCK as usize * PAGE];
    for (a, b) in runs {
        page_at(file, a, &mut block[..(b - a + 1) as usize * PAGE])?;
    }
    Ok(())
}

/// Drops what Windows' file cache holds of `path`: opening it past the cache does, when no one else has it open.
pub(super) fn drop_cache(path: &str) -> Result<()> {
    // The open is the effect: the handle is closed at once, and closing it is what lets the cache go.
    drop(std::fs::OpenOptions::new().read(true).custom_flags(NO_BUFFERING).open(path)?);
    Ok(())
}

/// [`drop_cache`], and says the time of a page after it, read through the cache.
pub(super) fn purge(path: &str) -> Result<()> {
    drop_cache(path)?;
    let file = std::fs::File::open(path)?;
    let pages = u32::try_from(file.metadata()?.len() / PAGE as u64)?;
    let mut page = vec![0_u8; PAGE];
    let start = Instant::now();
    for n in 1..=200 {
        page_at(&file, n * (pages / 201), &mut page)?;
    }
    say!("purged: 200 pages over the file then take {:.0} us each", start.elapsed().as_secs_f64() * 1e6 / 200.0);
    Ok(())
}
