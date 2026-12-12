//! The name order on a real catalog, measured: an index rebuilt in SQLite against the same sort done in RAM, and the grid
//! for one folder in both (`docs/plans/CATALOG_SIZE_PLAN.md`, D1; `name_order_probe` has the synthetic numbers).
//! Run on a COPY of the catalog: `sqlite` builds and rebuilds indexes in it, and `grid` reads it through the app's own
//! `Catalog`. The copy is the caller's; nothing here opens the live catalog for writing.
//!
//! - `ram <db> <locale>`: every present link's name read into memory (one flat buffer and its offsets), then sorted twice:
//!   by the upcase key (`PathRules::Windows::name_key`, the catalog's order) and by the locale key (`LCMapStringEx`, with
//!   `NORM_IGNORECASE` and `SORT_DIGITSASNUMBERS`). Each phase: key time, sort time, peak working set.
//! - `sqlite <db> <locale> <rebuild locale>`: `links_mn` (the catalog's name index) dropped and built again, then the
//!   locale index `links_locale` built, then `REINDEX links_locale` after the locale changes. Each: time, the WAL
//!   checkpoint after it (`wal_autocheckpoint` is off in the catalog's settings, so the WAL is written and checkpointed
//!   here), and the index's pages from `dbstat` when this SQLite has it.
//! - `grid <db> <locale> <mid|top>`: one merged folder (`top`: the one with the most links): `Catalog::list_grid` (the app's
//!   grid, upcase order), then the same links ordered by SQL on the upcase index and on the locale index, then read and
//!   sorted in RAM by the locale key. `links_locale` must exist (`sqlite` builds it) and be built under `<locale>`.
//!
//! The name bytes are passed to `LCMapStringEx` as UTF-16 (`from_utf8_lossy`): an unpaired surrogate becomes U+FFFD there.

#[cfg(not(windows))]
fn main() {
    eprintln!("catalog_order_probe measures Windows' collation: run it on Windows");
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    probe::run()
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "the probe calls Windows' collation and memory-counter APIs, which are unsafe FFI")]
mod probe {
    use std::error::Error;
    use std::path::Path;
    use std::ptr::{null, null_mut};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use pg_catalog::{Catalog, Role};
    use pg_model::name::Name;
    use pg_model::query::{Query, Sort};
    use pg_model::rules::{Merged, PathRules};
    use rusqlite::functions::FunctionFlags;
    use rusqlite::{Connection, params};
    use windows_sys::Win32::Globalization::{
        GetUserDefaultLocaleName, LCMAP_SORTKEY, LCMapStringEx, NORM_IGNORECASE, SORT_DIGITSASNUMBERS,
    };
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    /// A locale for the calls: `None` is the user's default.
    type Locale = Option<Vec<u16>>;

    /// The locale the `locale_key` function sorts by.
    static ACTIVE: Mutex<Locale> = Mutex::new(None);

    const KEY_FLAGS: u32 = LCMAP_SORTKEY | NORM_IGNORECASE | SORT_DIGITSASNUMBERS;

    fn locale_of(name: &str) -> Locale {
        Some(name.encode_utf16().chain([0]).collect())
    }

    fn locale_ptr(locale: &Locale) -> *const u16 {
        locale.as_ref().map_or(null(), |w| w.as_ptr())
    }

    fn ms(d: Duration) -> f64 {
        d.as_secs_f64() * 1000.0
    }

    fn user_locale() -> String {
        let mut buf = [0u16; 85];
        let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 1 {
            return "unknown".into();
        }
        String::from_utf16_lossy(&buf[..n as usize - 1])
    }

    /// The working set's peak so far, in MiB: `PeakWorkingSetSize` of this process.
    fn peak_mib() -> f64 {
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
        counters.PeakWorkingSetSize as f64 / (1024.0 * 1024.0)
    }

    /// The sort key of `text` in `locale`, appended to `out` (`LCMapStringEx`: sized, then filled; sizes are bytes).
    fn sort_key(locale: &Locale, text: &[u16], out: &mut Vec<u8>) -> std::io::Result<()> {
        out.clear();
        // An empty name is an empty key: a volume's root folder is named '', and LCMapStringEx refuses an empty source.
        if text.is_empty() {
            return Ok(());
        }
        let (src, len) = (text.as_ptr(), text.len() as i32);
        let bytes = unsafe { LCMapStringEx(locale_ptr(locale), KEY_FLAGS, src, len, null_mut(), 0, null(), null(), 0) };
        if bytes <= 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut units = vec![0u16; (bytes as usize).div_ceil(2)];
        let written = unsafe {
            LCMapStringEx(locale_ptr(locale), KEY_FLAGS, src, len, units.as_mut_ptr(), bytes, null(), null(), 0)
        };
        if written <= 0 {
            return Err(std::io::Error::last_os_error());
        }
        out.extend(units.iter().flat_map(|u| u.to_le_bytes()).take(written as usize));
        Ok(())
    }

    /// The locale key as a function of a stored name, for the SQL indexes and reads.
    fn register_locale_key(conn: &Connection) -> rusqlite::Result<()> {
        let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
        conn.create_scalar_function("locale_key", 1, flags, |ctx| {
            let bytes: Vec<u8> = ctx.get(0)?;
            let text: Vec<u16> = String::from_utf8_lossy(&bytes).encode_utf16().collect();
            let locale = ACTIVE.lock().expect("the active locale").clone();
            let mut key = Vec::new();
            sort_key(&locale, &text, &mut key).map_err(|e| rusqlite::Error::UserFunctionError(Box::new(e)))?;
            Ok(key)
        })
    }

    /// The bytes of item `i` of a flat buffer whose items end at `ends[i]`.
    fn item<'a>(bytes: &'a [u8], ends: &[u64], i: usize) -> &'a [u8] {
        let start = if i == 0 { 0 } else { ends[i - 1] as usize };
        &bytes[start..ends[i] as usize]
    }

    fn report(label: &str, phase: &str, t: Duration) {
        println!("  {label} {phase}: {:.0} ms", ms(t));
    }

    /// `ram`: every present name in memory, sorted by the upcase key, then by the locale key.
    fn ram(db: &str, locale: &Locale) -> Result<(), Box<dyn Error>> {
        let conn = pg_catalog::fixture::open_read_only(db, PathRules::Windows, 65_536)?;
        println!("ram: user locale {}", user_locale());
        let (count, total): (i64, i64) =
            conn.query_row("SELECT count(*), sum(length(name)) FROM links WHERE missing = 0", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let n = count as usize;
        println!("  {n} names, {:.1} GiB of name bytes", total as f64 / (1u64 << 30) as f64);

        let started = Instant::now();
        let mut bytes: Vec<u8> = Vec::with_capacity(total as usize);
        let mut ends: Vec<u64> = Vec::with_capacity(n);
        {
            let mut stmt = conn.prepare("SELECT name FROM links WHERE missing = 0")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                bytes.extend_from_slice(row.get_ref(0)?.as_blob()?);
                ends.push(bytes.len() as u64);
            }
        }
        report("names read", "read", started.elapsed());
        println!("  peak working set after the read: {:.0} MiB", peak_mib());

        // The upcase key, in RAM: the keys in one flat buffer, then the indices sorted by them.
        let started = Instant::now();
        let mut ukeys: Vec<u8> = Vec::with_capacity(bytes.len() + n * 2);
        let mut uends: Vec<u64> = Vec::with_capacity(n);
        for i in 0..n {
            ukeys.extend_from_slice(&PathRules::Windows.name_key(&Name::from_raw(item(&bytes, &ends, i))));
            uends.push(ukeys.len() as u64);
        }
        let ukey_time = started.elapsed();
        let started = Instant::now();
        let mut order: Vec<u32> = (0..n as u32).collect();
        order.sort_unstable_by(|&a, &b| item(&ukeys, &uends, a as usize).cmp(item(&ukeys, &uends, b as usize)));
        report("upcase", "keys", ukey_time);
        report("upcase", "sort", started.elapsed());
        println!("  peak working set after the upcase sort: {:.0} MiB", peak_mib());
        drop((ukeys, uends, order));

        // The locale key, in RAM: the same, with `LCMapStringEx`.
        let started = Instant::now();
        let mut lkeys: Vec<u8> = Vec::with_capacity(bytes.len() * 2);
        let mut lends: Vec<u64> = Vec::with_capacity(n);
        let (mut text, mut key) = (Vec::new(), Vec::new());
        for i in 0..n {
            text.clear();
            text.extend(String::from_utf8_lossy(item(&bytes, &ends, i)).encode_utf16());
            sort_key(locale, &text, &mut key)?;
            lkeys.extend_from_slice(&key);
            lends.push(lkeys.len() as u64);
        }
        let lkey_time = started.elapsed();
        let started = Instant::now();
        let mut order: Vec<u32> = (0..n as u32).collect();
        order.sort_unstable_by(|&a, &b| item(&lkeys, &lends, a as usize).cmp(item(&lkeys, &lends, b as usize)));
        report("locale", "keys", lkey_time);
        report("locale", "sort", started.elapsed());
        println!(
            "  locale keys: {:.1} GiB; peak working set after the locale sort: {:.0} MiB",
            lkeys.len() as f64 / (1u64 << 30) as f64,
            peak_mib()
        );
        Ok(())
    }

    /// `sqlite`: the catalog's name index and the locale index built on the copy, and the locale index rebuilt.
    fn sqlite(db: &str, locale: &Locale, rebuild: &Locale) -> Result<(), Box<dyn Error>> {
        let conn = pg_catalog::fixture::open_raw(Path::new(db), PathRules::Windows)?;
        register_locale_key(&conn)?;
        *ACTIVE.lock().expect("the active locale") = locale.clone();
        let step = |label: &str, sql: &str| -> Result<(), Box<dyn Error>> {
            let started = Instant::now();
            conn.execute_batch(sql)?;
            let built = started.elapsed();
            let started = Instant::now();
            conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
            let checkpoint = started.elapsed();
            let size: String = conn
                .query_row(
                    "SELECT printf('%.1f MiB', sum(pgsize) / 1048576.0) FROM dbstat WHERE name = ?1",
                    params![label],
                    |r| r.get(0),
                )
                .unwrap_or_else(|_| "dbstat unavailable".into());
            println!("  {label}: built {:.0} ms, checkpoint {:.0} ms, {size}", ms(built), ms(checkpoint));
            Ok(())
        };
        println!("sqlite: links rows {}", conn.query_row("SELECT count(*) FROM links", [], |r| r.get::<_, i64>(0))?);
        step("links_mn", "DROP INDEX links_mn; CREATE INDEX links_mn ON links(mid, missing, path_name_key(name));")?;
        step("links_locale", "CREATE INDEX links_locale ON links(mid, missing, locale_key(name));")?;
        *ACTIVE.lock().expect("the active locale") = rebuild.clone();
        let started = Instant::now();
        conn.execute_batch("REINDEX links_locale;")?;
        println!("  links_locale rebuilt under the other locale (REINDEX): {:.0} ms", ms(started.elapsed()));
        Ok(())
    }

    /// `grid`: one merged folder's list, by the app's grid and by SQL and RAM on the same links.
    fn grid(db: &str, locale: &Locale, mid: &str) -> Result<(), Box<dyn Error>> {
        *ACTIVE.lock().expect("the active locale") = locale.clone();
        // The app refuses a catalog whose schema is not its build's, so the locale index is out while the app lists.
        let write = pg_catalog::fixture::open_raw(Path::new(db), PathRules::Windows)?;
        register_locale_key(&write)?;
        write.execute_batch("DROP INDEX IF EXISTS links_locale;")?;
        drop(write);
        let conn = pg_catalog::fixture::open_read_only(db, PathRules::Windows, 262_144)?;
        register_locale_key(&conn)?;
        let mid: i64 = if mid == "top" {
            conn.query_row(
                "SELECT mid FROM links WHERE missing = 0 GROUP BY mid ORDER BY count(*) DESC LIMIT 1",
                [],
                |r| r.get(0),
            )?
        } else {
            mid.parse()?
        };
        let (path, links): (Vec<u8>, i64) = conn.query_row(
            "SELECT (SELECT path FROM folders WHERE mid = ?1 LIMIT 1), (SELECT count(*) FROM links WHERE mid = ?1 AND missing = 0)",
            [mid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let folder: Merged = PathRules::Windows.parse_merged(&path).ok_or("the folder's stored path does not parse")?;
        println!("grid: merged folder {mid} ({} parts), {links} present links", folder.parts().len());

        // The app's grid: the catalog's own list, in its own connection.
        let catalog = Catalog::open(Path::new(db), PathRules::Windows, Role::Grid)?;
        let started = Instant::now();
        let entries = catalog.list_grid(&folder, false, &Query::default(), Sort::default())?;
        println!("  app list_grid (upcase order): {:.0} ms, {} entries", ms(started.elapsed()), entries.len());
        drop(entries);
        drop(catalog);
        drop(conn);
        // The locale index again, built as `sqlite` built it, for the SQL reads below.
        let write = pg_catalog::fixture::open_raw(Path::new(db), PathRules::Windows)?;
        register_locale_key(&write)?;
        let started = Instant::now();
        write.execute_batch("CREATE INDEX links_locale ON links(mid, missing, locale_key(name));")?;
        println!("  links_locale rebuilt for this run: {:.0} ms", ms(started.elapsed()));
        drop(write);
        let conn = pg_catalog::fixture::open_read_only(db, PathRules::Windows, 262_144)?;
        register_locale_key(&conn)?;

        // The same links ordered by SQL: the upcase index, then the locale index.
        for (label, order) in
            [("SQL upcase index", "path_name_key(l.name)"), ("SQL locale index", "locale_key(l.name)")]
        {
            let sql = format!("SELECT l.id FROM links l WHERE l.mid = ?1 AND l.missing = 0 ORDER BY {order}");
            let started = Instant::now();
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([mid])?;
            let mut n = 0u64;
            while rows.next()?.is_some() {
                n += 1;
            }
            println!("  {label}: {:.0} ms, {n} links", ms(started.elapsed()));
        }

        // RAM: the same links read in id order, then keyed and sorted by the locale key.
        let started = Instant::now();
        let mut bytes = Vec::new();
        let mut ends: Vec<u64> = Vec::new();
        {
            let mut stmt = conn.prepare("SELECT name FROM links WHERE mid = ?1 AND missing = 0")?;
            let mut rows = stmt.query([mid])?;
            while let Some(row) = rows.next()? {
                bytes.extend_from_slice(row.get_ref(0)?.as_blob()?);
                ends.push(bytes.len() as u64);
            }
        }
        let read = started.elapsed();
        let started = Instant::now();
        let mut lkeys = Vec::new();
        let mut lends: Vec<u64> = Vec::with_capacity(ends.len());
        let (mut text, mut key) = (Vec::new(), Vec::new());
        for i in 0..ends.len() {
            text.clear();
            text.extend(String::from_utf8_lossy(item(&bytes, &ends, i)).encode_utf16());
            sort_key(locale, &text, &mut key)?;
            lkeys.extend_from_slice(&key);
            lends.push(lkeys.len() as u64);
        }
        let keys = started.elapsed();
        let started = Instant::now();
        let mut order: Vec<u32> = (0..ends.len() as u32).collect();
        order.sort_unstable_by(|&a, &b| item(&lkeys, &lends, a as usize).cmp(item(&lkeys, &lends, b as usize)));
        println!(
            "  RAM: read {:.0} ms, locale keys {:.0} ms, sort {:.0} ms (total {:.0} ms), {} links",
            ms(read),
            ms(keys),
            ms(started.elapsed()),
            ms(read + keys + started.elapsed()),
            order.len(),
        );
        Ok(())
    }

    /// `tree`: the folder tree of the copy, read in one query, each folder's locale key, the folders sorted by (parent,
    /// locale key), and the pre-order walk the client makes over the result. Read-only.
    fn tree(db: &str, locale: &Locale) -> Result<(), Box<dyn Error>> {
        let conn = pg_catalog::fixture::open_read_only(db, PathRules::Windows, 65_536)?;
        println!("tree: user locale {}", user_locale());
        let started = Instant::now();
        let mut rows: Vec<(i64, i64, Vec<u8>)> = Vec::new();
        {
            let mut stmt = conn.prepare("SELECT id, COALESCE(parent_id, 0), name FROM folders")?;
            let mut q = stmt.query([])?;
            while let Some(row) = q.next()? {
                rows.push((row.get(0)?, row.get(1)?, row.get(2)?));
            }
        }
        let read = started.elapsed();
        let n = rows.len();

        let started = Instant::now();
        let mut keys: Vec<u8> = Vec::new();
        let mut ends: Vec<u64> = Vec::with_capacity(n);
        let (mut text, mut key) = (Vec::new(), Vec::new());
        for (_, _, name) in &rows {
            text.clear();
            text.extend(String::from_utf8_lossy(name).encode_utf16());
            sort_key(locale, &text, &mut key)?;
            keys.extend_from_slice(&key);
            ends.push(keys.len() as u64);
        }
        let keyed = started.elapsed();

        let started = Instant::now();
        let mut order: Vec<u32> = (0..n as u32).collect();
        order.sort_unstable_by(|&a, &b| {
            let (a, b) = (a as usize, b as usize);
            rows[a].1.cmp(&rows[b].1).then_with(|| item(&keys, &ends, a).cmp(item(&keys, &ends, b)))
        });
        let sorted = started.elapsed();

        // Each parent's children are one run of `order`: the walk starts at the root (parent 0) and goes down.
        let started = Instant::now();
        let mut runs: std::collections::HashMap<i64, (usize, usize)> = std::collections::HashMap::new();
        let mut i = 0;
        while i < n {
            let parent = rows[order[i] as usize].1;
            let mut j = i;
            while j < n && rows[order[j] as usize].1 == parent {
                j += 1;
            }
            runs.insert(parent, (i, j));
            i = j;
        }
        let widest = runs.values().map(|&(a, b)| b - a).max().unwrap_or(0);
        let mut walked = 0usize;
        let mut stack: Vec<usize> = Vec::new();
        if let Some(&(a, b)) = runs.get(&0) {
            stack.extend(order[a..b].iter().rev().map(|&k| k as usize));
        }
        while let Some(k) = stack.pop() {
            walked += 1;
            if let Some(&(a, b)) = runs.get(&rows[k].0) {
                stack.extend(order[a..b].iter().rev().map(|&c| c as usize));
            }
        }
        let walk = started.elapsed();

        println!("  {n} folders read in {:.0} ms", ms(read));
        println!("  locale keys: {:.0} ms, {:.1} MiB", ms(keyed), keys.len() as f64 / (1u64 << 20) as f64);
        println!("  sibling sort by (parent, locale key): {:.0} ms", ms(sorted));
        println!(
            "  pre-order walk: {:.0} ms, {walked} of {n} folders reached, {} parents with children, widest {widest}",
            ms(walk),
            runs.len()
        );
        println!("  client-side total (keys + sort + walk, no read): {:.0} ms", ms(keyed + sorted + walk));
        println!("  peak working set: {:.0} MiB", peak_mib());
        Ok(())
    }

    pub(crate) fn run() -> Result<(), Box<dyn Error>> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        println!("catalog_order_probe {args:?}");
        match args.as_slice() {
            ["ram", db, loc] => ram(db, &locale_of(loc)),
            ["sqlite", db, loc, rebuild] => sqlite(db, &locale_of(loc), &locale_of(rebuild)),
            ["grid", db, loc, mid] => grid(db, &locale_of(loc), mid),
            ["tree", db, loc] => tree(db, &locale_of(loc)),
            _ => Err("usage: catalog_order_probe ram <db> <locale> | sqlite <db> <locale> <rebuild locale> | grid <db> <locale> <mid|top>".into()),
        }
    }
}
