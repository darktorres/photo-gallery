//! The cost of a name's key (`docs/reference/NAMES.md`): what the name index's key function costs against an index of the exact
//! bytes. `name_index_probe <catalog.sqlite>` copies a catalog of this layout (a carried one) and, on the copy, times:
//!
//! - building each index: `links_mn(mid, missing, path_name_key(name))`, the catalog's, and `(mid, missing, name)`;
//! - 100,000 inserts of links with one of the two indexes on the table (the other dropped), in one transaction rolled
//!   back;
//! - 200,000 pinned name lookups through each, the pairing's shape (the key's probe with the exact name as the
//!   residual, or the exact name alone), cycling over the catalog's own names.
//!
//! The bar (the plan's): the function's index no more than twice the exact one's, for each. The copy is deleted at the
//! end; the source is only read.

use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

#[macro_use]
#[path = "probe/bail.rs"]
mod bail;
#[macro_use]
#[path = "probe/ensure.rs"]
mod ensure;
#[path = "probe/result.rs"]
mod result;
#[path = "probe/wal.rs"]
mod wal;

use pg_model::bytes::ByteUnits;
use pg_model::rules::PathRules;
use result::Result;
use rusqlite::{Connection, params};
use wal::wal_of;

const INSERTS: usize = 100_000;
const LOOKUPS: usize = 200_000;

/// The exact-bytes index the function's is compared with: the same columns, the name's bytes in the key's place.
const EXACT: &str = "CREATE INDEX probe_exact ON links(mid, missing, name)";
const KEYED: &str = "CREATE INDEX links_mn ON links(mid, missing, path_name_key(name))";

fn main() -> Result<()> {
    let Some(source) = std::env::args().nth(1) else { bail!("usage: name_index_probe <catalog.sqlite>") };
    let dir = pg_testkit::run_folder("scratch_catalog", "name-index-probe")?;
    let db = dir.join("catalog.sqlite");
    let size = std::fs::metadata(&source)?.len();
    let copied = std::fs::copy(&source, &db)?;
    ensure!(copied == size, "copied {copied} bytes of a {size}-byte catalog");
    // A WAL-mode catalog keeps its newest pages in its log until a checkpoint: the copy takes the log too.
    let log = wal_of(Path::new(&source));
    if log.try_exists()? {
        let size = std::fs::metadata(&log)?.len();
        let copied = std::fs::copy(&log, wal_of(&db))?;
        ensure!(copied == size, "copied {copied} bytes of a {size}-byte log");
    }
    // The catalog's own opener (its settings, its functions), for the rules the copy records. What this probe varies: the
    // page cache, and the foreign keys, which the catalog keeps on.
    let rules = rules_of(&Connection::open(&db)?)?;
    let conn = pg_catalog::fixture::open_raw(&db, rules)?;
    pg_dbfile::set_cache_size(&conn, 256 * u64::MIB)?;
    conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
    let mut out = std::io::stdout().lock();

    // The catalog's links in id order: the inserts copy them, the lookups pin them.
    let names: Vec<(i64, i64, Vec<u8>)> = conn
        .prepare("SELECT id, mid, name FROM links ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;

    // The builds, each on a table without the other.
    conn.execute_batch("DROP INDEX links_mn")?;
    let exact_build = timed(|| Ok(conn.execute_batch(EXACT)?))?;
    conn.execute_batch("DROP INDEX probe_exact")?;
    let keyed_build = timed(|| Ok(conn.execute_batch(KEYED)?))?;
    writeln!(out, "build: keyed {} ms, exact {} ms", ms(keyed_build), ms(exact_build))?;

    // The inserts, each with its index alone, alternated twice: the first run reads the source rows from disk, so each
    // index's better run is the one compared.
    let (mut keyed_inserts, mut exact_inserts) = (Duration::MAX, Duration::MAX);
    for _ in 0..2 {
        keyed_inserts = keyed_inserts.min(inserts(&conn, &names)?);
        conn.execute_batch(&format!("DROP INDEX links_mn; {EXACT}"))?;
        exact_inserts = exact_inserts.min(inserts(&conn, &names)?);
        conn.execute_batch(&format!("DROP INDEX probe_exact; {KEYED}"))?;
    }
    writeln!(out, "{INSERTS} inserts: keyed {} ms, exact {} ms", ms(keyed_inserts), ms(exact_inserts))?;

    // The lookups, with both indexes there, each pinned, each run twice (the better run).
    conn.execute_batch(EXACT)?;
    let keyed_sql = "SELECT id FROM links INDEXED BY links_mn WHERE mid = ?1 AND missing IN (0, 1)
         AND path_name_key(name) = path_name_key(?2) AND name = ?2 AND id <> ?3";
    let exact_sql = "SELECT id FROM links INDEXED BY probe_exact WHERE mid = ?1 AND missing IN (0, 1) AND name = ?2
         AND id <> ?3";
    let (mut keyed_lookups, mut exact_lookups) = (Duration::MAX, Duration::MAX);
    let (mut keyed_found, mut exact_found) = (0, 0);
    for _ in 0..2 {
        let (time, found) = lookups(&conn, keyed_sql, &names)?;
        (keyed_lookups, keyed_found) = (keyed_lookups.min(time), found);
        let (time, found) = lookups(&conn, exact_sql, &names)?;
        (exact_lookups, exact_found) = (exact_lookups.min(time), found);
    }
    writeln!(
        out,
        "{LOOKUPS} lookups: keyed {} ms ({keyed_found} other rows found), exact {} ms ({exact_found})",
        ms(keyed_lookups),
        ms(exact_lookups)
    )?;
    for (label, keyed, exact) in [
        ("build", keyed_build, exact_build),
        ("inserts", keyed_inserts, exact_inserts),
        ("lookups", keyed_lookups, exact_lookups),
    ] {
        let ratio = keyed.as_secs_f64() / exact.as_secs_f64().max(1e-9);
        writeln!(
            out,
            "{label}: {ratio:.2}x the exact index ({})",
            if ratio <= 2.0 { "within the bar" } else { "OVER the bar" }
        )?;
    }
    drop(out);
    drop(conn);
    pg_testkit::remove_app_folder(&dir)?;
    Ok(())
}

/// The rules the catalog records.
fn rules_of(conn: &Connection) -> Result<PathRules> {
    let name: String = conn.query_row("SELECT value FROM meta WHERE key = 'path_rules'", [], |r| r.get(0))?;
    Ok(if name == "posix" { PathRules::Posix } else { PathRules::Windows })
}

fn timed(f: impl FnOnce() -> Result<()>) -> Result<Duration> {
    let started = Instant::now();
    f()?;
    Ok(started.elapsed())
}

fn ms(d: Duration) -> u128 {
    d.as_millis()
}

/// `INSERTS` new links, each a copy of one of `links` (cycled in id order: its file, folder and codes) under a name no
/// link has, in one transaction that is rolled back. Every insert must store its row: the copies come from existing
/// links, so none is skipped.
fn inserts(conn: &Connection, links: &[(i64, i64, Vec<u8>)]) -> Result<Duration> {
    conn.execute_batch("BEGIN")?;
    let mut stored = 0_usize;
    let elapsed = timed(|| {
        let mut insert = conn.prepare(
            "INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, created, missing, changed)
             SELECT file_id, folder_id, mid, CAST(name || CAST(?1 AS TEXT) AS BLOB), ext, size, mtime, created, missing,
                 changed
             FROM links WHERE id = ?2",
        )?;
        for (n, (id, _, _)) in links.iter().cycle().take(INSERTS).enumerate() {
            stored += insert.execute(params![(1_i64 << 60) + i64::try_from(n)?, id])?;
        }
        Ok(())
    })?;
    ensure!(stored == INSERTS, "{stored} links inserted, not {INSERTS}");
    conn.execute_batch("ROLLBACK")?;
    Ok(elapsed)
}

/// `LOOKUPS` runs of `sql` over the catalog's own names, cycling: the time, and the rows found (another row of the same
/// name in the same merged folder; none in a library without such names).
fn lookups(conn: &Connection, sql: &str, names: &[(i64, i64, Vec<u8>)]) -> Result<(Duration, usize)> {
    let mut stmt = conn.prepare(sql)?;
    let mut found = 0_usize;
    let elapsed = timed(|| {
        for (id, mid, name) in names.iter().cycle().take(LOOKUPS) {
            let mut rows = stmt.query(params![mid, name, id])?;
            while rows.next()?.is_some() {
                found += 1;
            }
        }
        Ok(())
    })?;
    Ok((elapsed, found))
}
