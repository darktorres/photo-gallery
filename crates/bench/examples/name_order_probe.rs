//! The name order, measured before deciding whether the folder tree and the grid sort by the user's Windows locale
//! (`docs/plans/CATALOG_SIZE_PLAN.md`, D1: the stored key is the upcase order today).
//! `cargo run --release -p pg-bench --example name_order_probe -- <names> <run folder> [locale=NAME]...`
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
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use pg_model::name::Name;
    use pg_model::rules::PathRules;
    use rusqlite::functions::FunctionFlags;
    use rusqlite::{Connection, params};
    use windows_sys::Win32::Globalization::{
        CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN, CompareStringEx, GetUserDefaultLocaleName, LCMAP_SORTKEY,
        LCMapStringEx, NORM_IGNORECASE, SORT_DIGITSASNUMBERS,
    };
    use windows_sys::Win32::UI::Shell::StrCmpLogicalW;

    /// A locale: `None` is the user's default, which the null locale name stands for in these calls.
    type Locale = Option<Vec<u16>>;

    /// The locale the SQLite functions sort by. A `REINDEX` after it changes is the stamp-change case.
    static ACTIVE: Mutex<Locale> = Mutex::new(None);

    const KEY_FLAGS: u32 = LCMAP_SORTKEY | NORM_IGNORECASE | SORT_DIGITSASNUMBERS;
    const COMPARE_FLAGS: u32 = NORM_IGNORECASE | SORT_DIGITSASNUMBERS;

    fn locale_of(name: &str) -> Locale {
        Some(name.encode_utf16().chain([0]).collect())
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
        let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 1 {
            return "unknown".into();
        }
        String::from_utf16_lossy(&buf[..n as usize - 1])
    }

    /// The sort key of `text` in `locale`, into `out`: `LCMapStringEx` sizes it, then fills it. For a sort key the sizes
    /// are bytes, and the buffer is UTF-16 units.
    fn sort_key(locale: &Locale, text: &[u16], out: &mut Vec<u8>) -> std::io::Result<()> {
        let (src, len) = (text.as_ptr(), text.len() as i32);
        let bytes = unsafe { LCMapStringEx(locale_ptr(locale), KEY_FLAGS, src, len, null_mut(), 0, null(), null(), 0) };
        if bytes <= 0 {
            return Err(last_error());
        }
        let mut units = vec![0u16; (bytes as usize).div_ceil(2)];
        let written = unsafe {
            LCMapStringEx(locale_ptr(locale), KEY_FLAGS, src, len, units.as_mut_ptr(), bytes, null(), null(), 0)
        };
        if written <= 0 {
            return Err(last_error());
        }
        out.clear();
        out.extend(units.iter().flat_map(|u| u.to_le_bytes()).take(written as usize));
        Ok(())
    }

    /// `CompareStringEx` in `locale` with the key's flags. Takes text without its terminator.
    fn compare(locale: &Locale, a: &[u16], b: &[u16]) -> std::io::Result<Ordering> {
        let r = unsafe {
            CompareStringEx(
                locale_ptr(locale),
                COMPARE_FLAGS,
                a.as_ptr(),
                a.len() as i32,
                b.as_ptr(),
                b.len() as i32,
                null(),
                null(),
                0,
            )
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
        unsafe { StrCmpLogicalW(a.as_ptr(), b.as_ptr()) }.cmp(&0)
    }

    /// The adjacent pairs of `order` that `StrCmpLogicalW` puts the other way round: 0 for an order it sorts by.
    fn inversions(order: &[usize], terminated: &[Vec<u16>]) -> usize {
        order.windows(2).filter(|p| explorer(&terminated[p[0]], &terminated[p[1]]) == Ordering::Greater).count()
    }

    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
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
    fn names(count: usize) -> Vec<String> {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        (0..count)
            .map(|_| match rng.below(10) {
                0..=6 => {
                    let word = WORDS[rng.below(WORDS.len())];
                    format!("{word} {}{}", rng.below(400), SUFFIXES[rng.below(SUFFIXES.len())])
                }
                7..=8 => format!("{} {}", WORDS[rng.below(WORDS.len())], WORDS[rng.below(WORDS.len())]),
                _ => (0..1 + rng.below(9)).map(|_| CHARS[rng.below(CHARS.len())]).collect(),
            })
            .collect()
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
        for arg in &args[2..] {
            let name = arg.strip_prefix("locale=").ok_or("a later argument must be locale=NAME")?;
            locales.push((name.to_string(), locale_of(name)));
        }

        let names = names(count);
        let text: Vec<Vec<u16>> = names.iter().map(|s| s.encode_utf16().collect()).collect();
        let terminated: Vec<Vec<u16>> = text.iter().map(|t| t.iter().copied().chain([0]).collect()).collect();
        println!("{count} synthetic names; user locale {}", user_locale());

        // The catalog's key today.
        let started = Instant::now();
        let upcase: Vec<Vec<u8>> = names.iter().map(|s| PathRules::Windows.name_key(&Name::from(s.as_str()))).collect();
        let upcase_key_time = started.elapsed();
        let mut upcase_order: Vec<usize> = (0..count).collect();
        let started = Instant::now();
        upcase_order.sort_by(|&a, &b| upcase[a].cmp(&upcase[b]));
        let upcase_sort_time = started.elapsed();
        println!(
            "catalog key (upcase): key {:.1} us/name, sort {:.0} ms, Explorer-proxy inversions {}",
            upcase_key_time.as_secs_f64() * 1e6 / count as f64,
            ms(upcase_sort_time),
            inversions(&upcase_order, &terminated),
        );

        for (label, locale) in &locales {
            let mut keys: Vec<Vec<u8>> = Vec::with_capacity(count);
            let mut buf = Vec::new();
            let started = Instant::now();
            for t in &text {
                sort_key(locale, t, &mut buf)?;
                keys.push(buf.clone());
            }
            let key_time = started.elapsed();
            let mean_bytes = keys.iter().map(Vec::len).sum::<usize>() as f64 / count as f64;

            let mut by_key: Vec<usize> = (0..count).collect();
            let started = Instant::now();
            by_key.sort_by(|&a, &b| keys[a].cmp(&keys[b]));
            let key_sort_time = started.elapsed();

            let comparisons = Cell::new(0u64);
            let mut by_compare: Vec<usize> = (0..count).collect();
            let started = Instant::now();
            by_compare.sort_by(|&a, &b| {
                comparisons.set(comparisons.get() + 1);
                compare(locale, &text[a], &text[b]).expect("CompareStringEx")
            });
            let compare_sort_time = started.elapsed();

            let disagreements = by_key
                .windows(2)
                .filter(|p| compare(locale, &text[p[0]], &text[p[1]]).expect("CompareStringEx") == Ordering::Greater)
                .count();
            println!(
                "{label}: key {:.1} us/name, {:.1} bytes mean, key sort {:.0} ms; comparator sort {:.0} ms ({} comparisons); \
                 key vs comparator adjacent disagreements {disagreements}; Explorer-proxy inversions: key order {}, \
                 comparator order {}",
                key_time.as_secs_f64() * 1e6 / count as f64,
                mean_bytes,
                ms(key_sort_time),
                ms(compare_sort_time),
                comparisons.get(),
                inversions(&by_key, &terminated),
                inversions(&by_compare, &terminated),
            );
        }

        // SQLite: the indexes a catalog would hold, built and timed. The first locale builds the locale index; the second
        // (or the same one) is the locale it is rebuilt under.
        let build_locale = locales[0].1.clone();
        let rebuild_locale = locales.get(1).map_or_else(|| build_locale.clone(), |l| l.1.clone());
        let db_path = folder.join("name_order_probe.db");
        let _ = std::fs::remove_file(&db_path);
        let mut conn = Connection::open(&db_path)?;
        let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
        conn.create_scalar_function("upcase_key", 1, flags, |ctx| {
            let bytes: Vec<u8> = ctx.get(0)?;
            Ok(PathRules::Windows.name_key(&Name::from(String::from_utf8_lossy(&bytes).as_ref())))
        })?;
        conn.create_scalar_function("locale_key", 1, flags, |ctx| {
            let bytes: Vec<u8> = ctx.get(0)?;
            let text: Vec<u16> = String::from_utf8_lossy(&bytes).encode_utf16().collect();
            let locale = ACTIVE.lock().expect("the active locale").clone();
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
                insert.execute(params![name.as_bytes(), (i % 50) as i64])?;
            }
        }
        tx.commit()?;
        let page_size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
        let mib = |pages: i64| pages as f64 * page_size as f64 / (1024.0 * 1024.0);

        let base = pages(&conn)?;
        let started = Instant::now();
        conn.execute_batch("CREATE INDEX ix_upcase ON files (mid, missing, upcase_key(name));")?;
        let upcase_build = started.elapsed();
        let upcase_mib = mib(pages(&conn)? - base);
        conn.execute_batch("DROP INDEX ix_upcase; VACUUM;")?;

        *ACTIVE.lock().expect("the active locale") = build_locale;
        let base = pages(&conn)?;
        let started = Instant::now();
        conn.execute_batch("CREATE INDEX ix_locale ON files (mid, missing, locale_key(name));")?;
        let locale_build = started.elapsed();
        let locale_mib = mib(pages(&conn)? - base);

        *ACTIVE.lock().expect("the active locale") = rebuild_locale;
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
        println!(
            "SQLite ({count} rows, page {page_size} B): upcase index built in {:.0} ms, {upcase_mib:.1} MiB; \
             locale index built in {:.0} ms, {locale_mib:.1} MiB; locale index REINDEX after the locale changes in {:.0} ms",
            ms(upcase_build),
            ms(locale_build),
            ms(reindex),
        );
        println!("plan for the per-folder ordered read: {plan}");
        println!("database kept at {}", db_path.display());
        Ok(())
    }
}
