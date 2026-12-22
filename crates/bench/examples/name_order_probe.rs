//! The name order, measured before deciding whether the folder tree and the grid sort by the user's Windows locale
//! (`docs/plans/CATALOG_SIZE_PLAN.md`, D1: the stored key is the upcase order today).
//! `cargo run --release -p pg-bench --example name_order_probe -- <names> <run folder> [locale=NAME]...`.
//!
//! The names are synthetic and deterministic: a word and a number (`img9`, `Holiday 12.jpg`), two words, or random
//! characters from letters, digits, `_`, `-`, space, `.` and accents. Measured on this machine:
//! - the catalog's key (`PathRules::Windows`, the upcase order): its cost and its sort;
//! - for each locale (the user's default, then each `locale=NAME`): `LCMapStringEx` sort keys with `NORM_IGNORECASE` and
//!   `SORT_DIGITSASNUMBERS`, their cost and size, their sort, the `CompareStringEx` comparator's sort with the same
//!   flags, and how the two agree;
//! - the proxy for Explorer's order, `StrCmpLogicalW`: the adjacent pairs of each order that it puts the other way round
//!   (0 means the order is the one it sorts by). It compares in the thread's locale, so there is one such number per run;
//! - in a SQLite file in the run folder: an index on the upcase key and one on the locale key, each built and timed, its
//!   size in pages, and the locale key's index rebuilt (`REINDEX`) after the function's locale changes: the stamp-change
//!   case the plan would have to pay for.
//!
//! Nothing here touches a real catalog or a volume: the file is `name_order_probe.db` in the run folder.

#[cfg(not(windows))]
#[expect(clippy::print_stderr, reason = "off Windows the example only says where to run it")]
fn main() {
    eprintln!("name_order_probe measures Windows' collation: run it on Windows");
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    windows_probe::run()
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "the probe calls Windows' collation and shell comparison, which are unsafe FFI")]
mod windows_probe {
    use std::cell::Cell;
    use std::cmp::Ordering;
    use std::error::Error;
    use std::path::PathBuf;
    use std::ptr::{null, null_mut};
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use std::time::{Duration, Instant};

    use pg_model::bytes::ByteUnits;
    use pg_model::name::Name;
    use pg_model::rules::PathRules;
    use rusqlite::functions::FunctionFlags;
    use rusqlite::{Connection, params};
    use windows_sys::Win32::Globalization::{
        CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN, CompareStringEx, GetUserDefaultLocaleName, LCMAP_SORTKEY,
        LCMapStringEx, NORM_IGNORECASE, SORT_DIGITSASNUMBERS,
    };
    use windows_sys::Win32::UI::Shell::StrCmpLogicalW;

    /// The probe's output: stdout, through its own handle, as a measurement tool prints its report.
    macro_rules! say {
        ($($arg:tt)*) => {{
            use std::io::Write as _;
            writeln!(std::io::stdout().lock(), $($arg)*)
        }};
    }

    /// A locale: `None` is the user's default, which the null locale name stands for in these calls.
    type Locale = Option<Vec<u16>>;

    /// The locale the SQLite functions sort by. A `REINDEX` after it changes is the stamp-change case.
    static ACTIVE: Mutex<Locale> = Mutex::new(None);

    /// The active locale, read or set. A poisoned lock still holds its value, which is all the probe reads from it.
    fn active() -> MutexGuard<'static, Locale> {
        ACTIVE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    const KEY_FLAGS: u32 = LCMAP_SORTKEY | NORM_IGNORECASE | SORT_DIGITSASNUMBERS;
    const COMPARE_FLAGS: u32 = NORM_IGNORECASE | SORT_DIGITSASNUMBERS;

    fn locale_of(name: &str) -> Vec<u16> {
        name.encode_utf16().chain([0]).collect()
    }

    fn locale_ptr(locale: &Locale) -> *const u16 {
        locale.as_ref().map_or(null(), |w| w.as_ptr())
    }

    fn last_error() -> std::io::Error {
        std::io::Error::last_os_error()
    }

    fn ms(d: Duration) -> f64 {
        d.as_secs_f64() * 1000.0
    }

    fn user_locale() -> String {
        let mut buf = [0u16; 85];
        let Ok(cap) = i32::try_from(buf.len()) else {
            return "unknown".into();
        };
        // SAFETY: `buf` has `cap` u16 units, the count the call is given.
        let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), cap) };
        let Ok(n) = usize::try_from(n) else {
            return "unknown".into();
        };
        if n <= 1 {
            return "unknown".into();
        }
        String::from_utf16_lossy(buf.get(..n - 1).unwrap_or_default())
    }

    /// The sort key of `text` in `locale`, into `out`: `LCMapStringEx` sizes it, then fills it. For a sort key the sizes
    /// are bytes, and the buffer is UTF-16 units.
    fn sort_key(locale: &Locale, text: &[u16], out: &mut Vec<u8>) -> std::io::Result<()> {
        let len = i32::try_from(text.len()).map_err(std::io::Error::other)?;
        let src = text.as_ptr();
        // SAFETY: `locale_ptr` gives a valid locale name or null, and `src` points at `len` units of `text`, which lives
        // across the call. A null destination makes the call size the key only.
        let bytes = unsafe { LCMapStringEx(locale_ptr(locale), KEY_FLAGS, src, len, null_mut(), 0, null(), null(), 0) };
        if bytes <= 0 {
            return Err(last_error());
        }
        let size = usize::try_from(bytes).map_err(std::io::Error::other)?;
        let mut units = vec![0u16; size.div_ceil(2)];
        // SAFETY: as above, and `units` holds `size.div_ceil(2)` u16 units, so `bytes` bytes fit in it.
        let written = unsafe {
            LCMapStringEx(locale_ptr(locale), KEY_FLAGS, src, len, units.as_mut_ptr(), bytes, null(), null(), 0)
        };
        if written <= 0 {
            return Err(last_error());
        }
        let count = usize::try_from(written).map_err(std::io::Error::other)?;
        out.clear();
        out.extend(units.iter().flat_map(|u| u.to_le_bytes()).take(count));
        Ok(())
    }

    /// `CompareStringEx` in `locale` with the key's flags. Takes text without its terminator.
    fn compare(locale: &Locale, a: &[u16], b: &[u16]) -> std::io::Result<Ordering> {
        let a_len = i32::try_from(a.len()).map_err(std::io::Error::other)?;
        let b_len = i32::try_from(b.len()).map_err(std::io::Error::other)?;
        // SAFETY: `a` and `b` are passed with their lengths, so the call reads only their units; the locale is as
        // `locale_ptr` gives it.
        let r = unsafe {
            CompareStringEx(locale_ptr(locale), COMPARE_FLAGS, a.as_ptr(), a_len, b.as_ptr(), b_len, null(), null(), 0)
        };
        match r {
            CSTR_LESS_THAN => Ok(Ordering::Less),
            CSTR_EQUAL => Ok(Ordering::Equal),
            CSTR_GREATER_THAN => Ok(Ordering::Greater),
            _ => Err(last_error()),
        }
    }

    /// `StrCmpLogicalW`, the shell's comparison of digit runs as numbers, which Explorer's name sort is reported to use.
    /// It compares in the thread's locale. Takes text with its terminator.
    fn explorer(a: &[u16], b: &[u16]) -> Ordering {
        // SAFETY: the callers pass both texts with their terminators, so the call stops at them.
        unsafe { StrCmpLogicalW(a.as_ptr(), b.as_ptr()) }.cmp(&0)
    }

    /// The adjacent pairs of `order` (indices into `terminated`) that `StrCmpLogicalW` puts the other way round: 0 for an
    /// order it sorts by. The orders are permutations of the names, so every index is one of them.
    fn inversions(order: &[usize], terminated: &[Vec<u16>]) -> usize {
        let mut found = 0usize;
        for pair in order.windows(2) {
            if let [a, b] = *pair
                && let (Some(x), Some(y)) = (terminated.get(a), terminated.get(b))
                && explorer(x, y) == Ordering::Greater
            {
                found += 1;
            }
        }
        found
    }

    /// The adjacent pairs of `order` (indices into `text`) that `compare` in `locale` puts the other way round.
    fn disagreements(locale: &Locale, order: &[usize], text: &[Vec<u16>]) -> std::io::Result<usize> {
        let mut found = 0usize;
        for pair in order.windows(2) {
            if let [a, b] = *pair
                && let (Some(x), Some(y)) = (text.get(a), text.get(b))
                && compare(locale, x, y)? == Ordering::Greater
            {
                found += 1;
            }
        }
        Ok(found)
    }

    /// A xorshift generator: the same names on every run.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    /// One item of `items`, picked by the generator.
    fn pick<T: Copy>(rng: &mut Rng, items: &[T]) -> Result<T, Box<dyn Error>> {
        if items.is_empty() {
            return Err("pick: no items to pick from".into());
        }
        let i = usize::try_from(rng.below(u64::try_from(items.len())?))?;
        items.get(i).copied().ok_or_else(|| "pick: the index is past the items".into())
    }

    const WORDS: &[&str] = &[
        "Holiday",
        "holiday",
        "Zoë",
        "Ärger",
        "_archive",
        "_Old",
        "Ångström",
        "apple",
        "Zebra",
        "beta",
        "Éclair",
        "naïve",
        "[misc]",
        "~temp",
        "Ωmega",
        "straße",
        "Photos",
        "photos",
        "IMG",
        "img",
        "DSC",
        "dsc",
        "-draft",
        "copy",
        "Copy",
        "ß",
        "a.b",
        "x y",
        "Ünïcode",
        "ñandú",
        "ǅ",
    ];
    const CHARS: &[char] = &['a', 'B', 'c', 'D', 'e', '_', '-', ' ', '0', '1', '9', 'é', 'Ö', '.'];
    const SUFFIXES: &[&str] = &["", ".jpg", ".JPG", "_c.png"];

    /// `count` names, deterministic: a word and a number, two words, or random characters.
    fn names(count: usize) -> Result<Vec<String>, Box<dyn Error>> {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let name = match rng.below(10) {
                0..=6 => {
                    let word = pick(&mut rng, WORDS)?;
                    format!("{word} {}{}", rng.below(400), pick(&mut rng, SUFFIXES)?)
                }
                7..=8 => format!("{} {}", pick(&mut rng, WORDS)?, pick(&mut rng, WORDS)?),
                _ => {
                    let len = 1 + rng.below(9);
                    (0..len).map(|_| pick(&mut rng, CHARS)).collect::<Result<String, _>>()?
                }
            };
            out.push(name);
        }
        Ok(out)
    }

    fn pages(conn: &Connection) -> rusqlite::Result<i64> {
        conn.query_row("PRAGMA page_count", [], |r| r.get(0))
    }

    pub(crate) fn run() -> Result<(), Box<dyn Error>> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let (Some(count), Some(folder)) = (args.first().and_then(|s| s.parse::<usize>().ok()), args.get(1)) else {
            return Err("usage: name_order_probe <names> <run folder> [locale=NAME]...".into());
        };
        let folder = PathBuf::from(folder);
        let mut locales: Vec<(String, Locale)> = vec![(format!("user default ({})", user_locale()), None)];
        for arg in args.iter().skip(2) {
            let name = arg.strip_prefix("locale=").ok_or("a later argument must be locale=NAME")?;
            locales.push((name.to_string(), Some(locale_of(name))));
        }

        let names = names(count)?;
        let text: Vec<Vec<u16>> = names.iter().map(|s| s.encode_utf16().collect()).collect();
        let terminated: Vec<Vec<u16>> = text.iter().map(|t| t.iter().copied().chain([0]).collect()).collect();
        say!("{count} synthetic names; user locale {}", user_locale())?;

        // The catalog's key today.
        let started = Instant::now();
        let upcase: Vec<Vec<u8>> = names.iter().map(|s| PathRules::Windows.name_key(&Name::from(s.as_str()))).collect();
        let upcase_key_time = started.elapsed();
        let mut upcase_order: Vec<usize> = (0..count).collect();
        let started = Instant::now();
        upcase_order.sort_by(|&a, &b| upcase.get(a).cmp(&upcase.get(b)));
        let upcase_sort_time = started.elapsed();
        say!(
            "catalog key (upcase): key {:.1} us/name, sort {:.0} ms, Explorer-proxy inversions {}",
            upcase_key_time.as_secs_f64() * 1e6 / pg_model::num::count(count),
            ms(upcase_sort_time),
            inversions(&upcase_order, &terminated),
        )?;

        for (label, locale) in &locales {
            let mut keys: Vec<Vec<u8>> = Vec::with_capacity(count);
            let mut buf = Vec::new();
            let started = Instant::now();
            for t in &text {
                sort_key(locale, t, &mut buf)?;
                keys.push(buf.clone());
            }
            let key_time = started.elapsed();
            let key_bytes: usize = keys.iter().map(Vec::len).sum();
            let mean_bytes = pg_model::num::count(key_bytes) / pg_model::num::count(count);

            let mut by_key: Vec<usize> = (0..count).collect();
            let started = Instant::now();
            by_key.sort_by(|&a, &b| keys.get(a).cmp(&keys.get(b)));
            let key_sort_time = started.elapsed();

            let comparisons = Cell::new(0u64);
            let failed: Cell<Option<std::io::Error>> = Cell::new(None);
            let mut by_compare: Vec<usize> = (0..count).collect();
            let started = Instant::now();
            by_compare.sort_by(|&a, &b| {
                comparisons.set(comparisons.get() + 1);
                match (text.get(a), text.get(b)) {
                    (Some(x), Some(y)) => compare(locale, x, y).unwrap_or_else(|e| {
                        failed.set(Some(e));
                        Ordering::Equal
                    }),
                    _ => Ordering::Equal,
                }
            });
            let compare_sort_time = started.elapsed();
            if let Some(e) = failed.take() {
                return Err(e.into());
            }

            let agreement = disagreements(locale, &by_key, &text)?;
            say!(
                "{label}: key {:.1} us/name, {:.1} bytes mean, key sort {:.0} ms; comparator sort {:.0} ms ({} comparisons); \
                 key vs comparator adjacent disagreements {agreement}; Explorer-proxy inversions: key order {}, \
                 comparator order {}",
                key_time.as_secs_f64() * 1e6 / pg_model::num::count(count),
                mean_bytes,
                ms(key_sort_time),
                ms(compare_sort_time),
                comparisons.get(),
                inversions(&by_key, &terminated),
                inversions(&by_compare, &terminated),
            )?;
        }

        // SQLite: the indexes a catalog would hold, built and timed. The first locale builds the locale index; the second
        // (or the same one) is the locale it is rebuilt under.
        let build_locale = locales.first().ok_or("no locale")?.1.clone();
        let rebuild_locale = locales.get(1).map_or_else(|| build_locale.clone(), |l| l.1.clone());
        let db_path = folder.join("name_order_probe.db");
        if db_path.exists() {
            std::fs::remove_file(&db_path)?;
        }
        let mut conn = Connection::open(&db_path)?;
        let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
        conn.create_scalar_function("upcase_key", 1, flags, |ctx| {
            let bytes: Vec<u8> = ctx.get(0)?;
            Ok(PathRules::Windows.name_key(&Name::from(String::from_utf8_lossy(&bytes).as_ref())))
        })?;
        conn.create_scalar_function("locale_key", 1, flags, |ctx| {
            let bytes: Vec<u8> = ctx.get(0)?;
            let text: Vec<u16> = String::from_utf8_lossy(&bytes).encode_utf16().collect();
            let locale = active().clone();
            let mut key = Vec::new();
            sort_key(&locale, &text, &mut key).map_err(|e| rusqlite::Error::UserFunctionError(Box::new(e)))?;
            Ok(key)
        })?;
        conn.execute_batch(
            "CREATE TABLE files (id INTEGER PRIMARY KEY, name BLOB NOT NULL, mid INTEGER NOT NULL, missing INTEGER NOT NULL);",
        )?;
        let tx = conn.transaction()?;
        {
            let mut insert = tx.prepare("INSERT INTO files (name, mid, missing) VALUES (?1, ?2, 0)")?;
            for (i, name) in names.iter().enumerate() {
                if insert.execute(params![name.as_bytes(), i64::try_from(i % 50)?])? != 1 {
                    return Err(format!("the file {i} was not inserted").into());
                }
            }
        }
        tx.commit()?;
        let page_size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
        let mib = |pages: i64| pg_model::num::signed(pages) * pg_model::num::signed(page_size) / f64::MIB;

        let base = pages(&conn)?;
        let started = Instant::now();
        conn.execute_batch("CREATE INDEX ix_upcase ON files (mid, missing, upcase_key(name));")?;
        let upcase_build = started.elapsed();
        let upcase_mib = mib(pages(&conn)? - base);
        conn.execute_batch("DROP INDEX ix_upcase; VACUUM;")?;

        *active() = build_locale;
        let base = pages(&conn)?;
        let started = Instant::now();
        conn.execute_batch("CREATE INDEX ix_locale ON files (mid, missing, locale_key(name));")?;
        let locale_build = started.elapsed();
        let locale_mib = mib(pages(&conn)? - base);

        *active() = rebuild_locale;
        let started = Instant::now();
        conn.execute_batch("REINDEX ix_locale;")?;
        let reindex = started.elapsed();

        let plan: String = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT id FROM files WHERE mid = ?1 AND missing = 0 ORDER BY locale_key(name)",
            )?
            .query_map([3], |r| r.get::<_, String>(3))?
            .collect::<Result<Vec<_>, _>>()?
            .join("; ");
        say!(
            "SQLite ({count} rows, page {page_size} B): upcase index built in {:.0} ms, {upcase_mib:.1} MiB; \
             locale index built in {:.0} ms, {locale_mib:.1} MiB; locale index REINDEX after the locale changes in {:.0} ms",
            ms(upcase_build),
            ms(locale_build),
            ms(reindex),
        )?;
        say!("plan for the per-folder ordered read: {plan}")?;
        say!("database kept at {}", db_path.display())?;
        Ok(())
    }
}
