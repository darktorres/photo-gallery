//! Where the pairing pass's write goes, part by part: `pairs_write_probe <catalog.sqlite> <pairs.txt> [runs]
//! [variant...]` runs each variant (or those named) `runs` times (6 by default), in turn, and prints per variant the
//! median of its statements' time, its commits' time, and the WAL's size after it.
//!
//! The catalog is a copy of a real one (it is written to); `pairs.txt` is the pairs the pass makes on it, one
//! `a b distance` per line (`a < b`, by file id). Before each run of a variant, every picture owes its pairs and no pair
//! is stored (`pairs_owed` holds every analysis the pass pairs, `pdq_pairs` is empty), the WAL is checkpointed and
//! truncated, and a fresh connection is opened through `pg_catalog::fixture::open_raw`: the catalog's own settings (the
//! app's `wal_autocheckpoint = 0` included) and the pass's cache (`PG_PROBE_CACHE_KIB`), which the probe sets. The
//! pictures and their stored hashes are read as the pass's load reads them, untimed. Then the variant writes every
//! picture's pairs and marks it done, in transactions of `PG_PROBE_WRITE` owed pictures in file-id order, as `write_slice` does
//! (every picture owed, so a pair's owner is its `b`):
//!
//! - `today`: `PairsWriter`'s statements (each pair and each done guarded by its analyses' stored hashes);
//! - `bare`: the same writes with no guard;
//! - `reads`: the guards' reads alone (`SELECT pdq_dihedral IS ?2`), and no write;
//! - `reads-cached`: the same, with a cache that holds the whole catalog and every `analysis` page read into it first
//!   (untimed): what the reads cost without fetching the pages;
//! - `noop`: one `SELECT` of the statement's parameters per statement: the cost of a statement itself;
//! - `empty`: the transactions alone;
//! - `set`: the set-based guard: one read of the batch's owners and partners (`rarray`), compared here, the passing pairs
//!   inserted unguarded, and one delete of the passing owners (`rarray`);
//! - `set-read`, `set-delete`: that read alone, and that delete alone (every owner).

#[macro_use]
#[path = "probe/bail.rs"]
mod bail;
#[macro_use]
#[path = "probe/ensure.rs"]
mod ensure;
#[path = "probe/cache.rs"]
mod cache;
#[path = "probe/context.rs"]
mod context;
#[path = "probe/result.rs"]
mod result;
#[path = "probe/stats.rs"]
mod stats;
#[path = "probe/variants.rs"]
mod variants;
#[path = "probe/wal.rs"]
mod wal;

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use cache::pass_cache;
use context::Context;
use pg_model::bytes::ByteUnits;
use result::Result;
use rusqlite::types::Value;
use rusqlite::{Connection, params};
use stats::median;
use variants::chosen;
use wal::wal_of;

/// `PairsWriter`'s statements.
const PAIR: &str = "INSERT INTO pdq_pairs(a, b, distance)
     SELECT ?1, ?2, ?3
     WHERE (SELECT pdq_dihedral FROM analysis WHERE file_id = ?1) IS ?4
       AND (SELECT pdq_dihedral FROM analysis WHERE file_id = ?2) IS ?5
     ON CONFLICT(a, b) DO UPDATE SET distance = excluded.distance WHERE excluded.distance < pdq_pairs.distance";
const DONE: &str = "DELETE FROM pairs_owed
     WHERE file_id = ?1 AND (SELECT pdq_dihedral FROM analysis WHERE file_id = ?1) IS ?2";
const BARE_PAIR: &str = "INSERT INTO pdq_pairs(a, b, distance) VALUES (?1, ?2, ?3)
     ON CONFLICT(a, b) DO UPDATE SET distance = excluded.distance WHERE excluded.distance < pdq_pairs.distance";
const BARE_DONE: &str = "DELETE FROM pairs_owed WHERE file_id = ?1";
const READ: &str = "SELECT pdq_dihedral IS ?2 FROM analysis WHERE file_id = ?1";
const SET_READ: &str = "SELECT file_id, pdq_dihedral, pdq_quality FROM analysis WHERE file_id IN rarray(?1)";
const SET_DELETE: &str = "DELETE FROM pairs_owed WHERE file_id IN rarray(?1)";

const VARIANTS: [&str; 9] =
    ["today", "bare", "reads", "reads-cached", "noop", "empty", "set", "set-read", "set-delete"];

/// The owed pictures per write transaction, from `PG_PROBE_WRITE` (the pass's `WRITE`, pg-import); no default, as with
/// `pass_cache`.
fn write_batch() -> Result<usize> {
    std::env::var(pg_testkit::inputs::PROBE_WRITE)
        .context(
            "PG_PROBE_WRITE is unset: set it to the pairing pass's pictures per write transaction (pg-import's WRITE)",
        )?
        .parse()
        .context("PG_PROBE_WRITE is not a number of pictures")
}

/// A picture as the pass holds it: its file id, its stored hashes and quality, and the pairs it owns (the partner's
/// index, the distance).
struct Picture {
    id: i64,
    blob: Vec<u8>,
    quality: i64,
    owns: Vec<(usize, i64)>,
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(source), Some(pairs)) = (args.first(), args.get(1)) else {
        bail!("usage: pairs_write_probe <catalog.sqlite> <pairs.txt> [runs] [variant...]");
    };
    let runs: usize = args.get(2).map_or(Ok(6), |r| r.parse()).context("runs")?;
    let named: Vec<&str> = args.iter().skip(3).map(String::as_str).collect();
    let variants: Vec<&str> = chosen(&named, &VARIANTS)?.into_iter().copied().collect();
    let dir = pg_testkit::run_folder("scratch_catalog", "pairs-write-probe")?;
    let db = dir.join("catalog.sqlite");
    let size = std::fs::metadata(source).context("the catalog's size")?.len();
    let copied = std::fs::copy(source, &db).context("copy the catalog")?;
    ensure!(copied == size, "copied {copied} bytes of a {size}-byte catalog");
    // A WAL-mode catalog keeps its newest pages in its log until a checkpoint: the copy takes the log too.
    let log = wal_of(Path::new(source));
    if log.try_exists().context("check the catalog's log")? {
        let size = std::fs::metadata(&log).context("the catalog's log's size")?.len();
        let copied = std::fs::copy(&log, wal_of(&db)).context("copy the catalog's log")?;
        ensure!(copied == size, "copied {copied} bytes of a {size}-byte log");
    }

    let mut times: BTreeMap<&str, Vec<(Duration, Duration, u64)>> = BTreeMap::new();
    let mut plans_shown = false;
    for run in 0..runs {
        // Each run starts at another variant, so no variant always follows the same one.
        for k in 0..variants.len() {
            let Some(&variant) = variants.get((k + run) % variants.len()) else { continue };
            let owing = reset(&db)?;
            let conn = open(&db)?;
            if !plans_shown {
                show_plans(&conn)?;
                plans_shown = true;
            }
            let pictures = load(&conn, pairs)?;
            ensure!(pictures.len() == owing, "{owing} pictures owe their pairs, and the load reads {}", pictures.len());
            let (stmts, commits) = timed(&conn, &pictures, variant)?;
            let wal = std::fs::metadata(wal_of(&db)).map_or(0, |m| m.len());
            check(&conn, variant, &pictures)?;
            drop(conn);
            times.entry(variant).or_default().push((stmts, commits, wal));
        }
    }
    let mut out = std::io::stdout().lock();
    writeln!(out, "variant: statements, commits, total (ms), WAL after (MiB); median of {runs} runs")?;
    for variant in &variants {
        let Some(t) = times.get(variant) else { continue };
        let ms = |f: &dyn Fn(&(Duration, Duration, u64)) -> f64| median(t.iter().map(f).collect());
        let stmts = ms(&|x| x.0.as_secs_f64() * 1e3);
        let commits = ms(&|x| x.1.as_secs_f64() * 1e3);
        let total = ms(&|x| (x.0 + x.1).as_secs_f64() * 1e3);
        let wal = ms(&|x| pg_model::num::size(x.2) / f64::MIB);
        writeln!(out, "{variant}: {stmts:.1}, {commits:.1}, {total:.1}; WAL {wal:.1}")?;
    }
    drop(out);
    pg_testkit::remove_app_folder(&dir)?;
    Ok(())
}

/// A connection to the copy, through the catalog's own opener, with the pass's page cache (the one thing this probe sets).
fn open(db: &Path) -> Result<Connection> {
    let conn = pg_catalog::fixture::open_raw(db, pg_platform::native::PATH_RULES)
        .map_err(|e| format!("open the copy: {e}"))?;
    pg_dbfile::set_cache_size(&conn, pass_cache()?)?;
    rusqlite::vtab::array::load_module(&conn)?;
    Ok(conn)
}

/// Every picture owes its pairs, none is stored, and the WAL is empty; returns how many pictures owe.
fn reset(db: &Path) -> Result<usize> {
    let conn = open(db)?;
    conn.execute_batch("BEGIN IMMEDIATE; DELETE FROM pdq_pairs; DELETE FROM pairs_owed;")?;
    let owing = conn.execute(
        "INSERT INTO pairs_owed(file_id) SELECT a.file_id FROM analysis a CROSS JOIN files f
         WHERE f.id = a.file_id AND f.volume IS NOT NULL AND a.pdq_dihedral IS NOT NULL AND a.pdq_quality >= ?1
         ORDER BY a.file_id",
        [pg_model::pdq::MIN_QUALITY],
    )?;
    conn.execute_batch("COMMIT;")?;
    // The copy's log is merged into the file, so each variant starts from the same pages: a merge a reader kept from
    // finishing would leave them otherwise, so it is the probe's failure.
    ensure!(
        pg_dbfile::merge_wal(&conn)? == pg_dbfile::Merge::Complete,
        "the copy's WAL didn't merge: a reader holds it"
    );
    Ok(owing)
}

/// The set statements' plans: each id of the array a seek by key.
fn show_plans(conn: &Connection) -> Result<()> {
    let ids = Rc::new(vec![Value::Integer(1)]);
    for sql in [SET_READ, SET_DELETE] {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
        let plan: Vec<String> = stmt.query_map([&ids], |r| r.get::<_, String>(3))?.collect::<rusqlite::Result<_>>()?;
        let head: String = sql.split_whitespace().take(4).collect::<Vec<_>>().join(" ");
        writeln!(std::io::stdout(), "plan of {head}: {}", plan.join("; "))?;
    }
    Ok(())
}

/// The pictures in file-id order, as the pass's load reads them, with the pairs each owns (all owed: the pair's `b`).
fn load(conn: &Connection, pairs: &str) -> Result<Vec<Picture>> {
    let mut stmt = conn.prepare(
        "SELECT a.file_id, a.pdq_dihedral, a.pdq_quality FROM analysis a CROSS JOIN files f
         WHERE f.id = a.file_id AND f.volume IS NOT NULL AND a.pdq_dihedral IS NOT NULL AND a.pdq_quality >= ?1
         ORDER BY a.file_id",
    )?;
    let mut pictures: Vec<Picture> = stmt
        .query_map([pg_model::pdq::MIN_QUALITY], |r| {
            Ok(Picture { id: r.get(0)?, blob: r.get(1)?, quality: r.get(2)?, owns: Vec::new() })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let index = |pictures: &[Picture], id: i64| pictures.binary_search_by_key(&id, |p| p.id).ok();
    for line in std::fs::read_to_string(pairs)?.lines().filter(|l| !l.is_empty()) {
        let parts: Vec<i64> = line.split_whitespace().map(str::parse).collect::<std::result::Result<_, _>>()?;
        let &[a, b, distance] = parts.as_slice() else { bail!("a pair line that is not `a b distance`: {line}") };
        let (Some(ia), Some(ib)) = (index(&pictures, a), index(&pictures, b)) else { bail!("a pair of no picture") };
        pictures.get_mut(ib).context("b")?.owns.push((ia, distance));
    }
    Ok(pictures)
}

/// Runs `variant` over every picture: its statements' time and its commits' time.
fn timed(conn: &Connection, pictures: &[Picture], variant: &str) -> Result<(Duration, Duration)> {
    if variant == "reads-cached" {
        pg_dbfile::set_cache_size(conn, u64::GIB)?;
        conn.query_row("SELECT sum(length(pdq_dihedral)) FROM analysis", [], |_| Ok(()))?;
    }
    let (mut stmts, mut commits) = (Duration::ZERO, Duration::ZERO);
    // The pairs stored and the pictures marked done, as the statements report them.
    let (mut written, mut removed) = (0_usize, 0_usize);
    for batch in pictures.chunks(write_batch()?) {
        let writing = Instant::now();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        match variant {
            "today" | "bare" => {
                let bare = variant == "bare";
                let mut pair = conn.prepare(if bare { BARE_PAIR } else { PAIR })?;
                let mut done = conn.prepare(if bare { BARE_DONE } else { DONE })?;
                for p in batch {
                    for &(partner, distance) in &p.owns {
                        let a = pictures.get(partner).context("partner")?;
                        written += if bare {
                            pair.execute(params![a.id, p.id, distance])?
                        } else {
                            pair.execute(params![a.id, p.id, distance, a.blob, p.blob])?
                        };
                    }
                    removed += if bare { done.execute([p.id])? } else { done.execute(params![p.id, p.blob])? };
                }
            }
            "reads" | "reads-cached" => {
                let mut read = conn.prepare(READ)?;
                for p in batch {
                    for &(partner, _) in &p.owns {
                        let a = pictures.get(partner).context("partner")?;
                        let same = read.query_row(params![a.id, a.blob], |r| r.get::<_, bool>(0))?;
                        ensure!(same, "picture {} no longer holds its hash", a.id);
                        let same = read.query_row(params![p.id, p.blob], |r| r.get::<_, bool>(0))?;
                        ensure!(same, "picture {} no longer holds its hash", p.id);
                    }
                    let same = read.query_row(params![p.id, p.blob], |r| r.get::<_, bool>(0))?;
                    ensure!(same, "picture {} no longer holds its hash", p.id);
                }
            }
            "noop" => {
                let mut pair = conn.prepare("SELECT ?1, ?2, ?3, ?4, ?5")?;
                let mut done = conn.prepare("SELECT ?1, ?2")?;
                for p in batch {
                    for &(partner, distance) in &p.owns {
                        let a = pictures.get(partner).context("partner")?;
                        pair.query_row(params![a.id, p.id, distance, a.blob, p.blob], |_| Ok(()))?;
                    }
                    done.query_row(params![p.id, p.blob], |_| Ok(()))?;
                }
            }
            "empty" => {}
            "set" | "set-read" => {
                let (inserted, deleted) = set_guard(conn, pictures, batch, variant == "set")?;
                written += inserted;
                removed += deleted;
            }
            "set-delete" => {
                let owners = Rc::new(batch.iter().map(|p| Value::Integer(p.id)).collect::<Vec<_>>());
                removed += conn.prepare_cached(SET_DELETE)?.execute([owners])?;
            }
            other => bail!("no variant {other}"),
        }
        let committing = Instant::now();
        conn.execute_batch("COMMIT")?;
        commits += committing.elapsed();
        stmts += committing.duration_since(writing);
    }
    // What the variant should have stored and marked done: the writing variants store every pair and mark every
    // picture done; `set-delete` marks every picture done alone.
    let (want_written, want_removed): (usize, usize) = match variant {
        "today" | "bare" | "set" => (pictures.iter().map(|p| p.owns.len()).sum(), pictures.len()),
        "set-delete" => (0, pictures.len()),
        _ => (0, 0),
    };
    ensure!(
        (written, removed) == (want_written, want_removed),
        "{variant}: {written} pairs stored and {removed} pictures marked done, not {want_written} and {want_removed}"
    );
    Ok((stmts, commits))
}

/// The set-based guard of one batch: its owners' and partners' analyses read at once; a picture passes when its stored
/// hashes and quality are those it was paired from. With `write`, the pairs of two passing pictures are inserted and
/// the passing owners deleted from `pairs_owed`, in one statement each. Returns the pairs inserted and the owners
/// deleted (both zero without `write`).
fn set_guard(conn: &Connection, pictures: &[Picture], batch: &[Picture], write: bool) -> Result<(usize, usize)> {
    let mut ids: Vec<i64> = batch.iter().map(|p| p.id).collect();
    for p in batch {
        for &(partner, _) in &p.owns {
            ids.push(pictures.get(partner).context("partner")?.id);
        }
    }
    ids.sort_unstable();
    ids.dedup();
    let array = Rc::new(ids.iter().map(|&id| Value::Integer(id)).collect::<Vec<_>>());
    let mut passing: Vec<i64> = Vec::with_capacity(ids.len());
    {
        let mut read = conn.prepare_cached(SET_READ)?;
        let mut rows = read.query([array])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let Ok(at) = pictures.binary_search_by_key(&id, |p| p.id) else { continue };
            let p = pictures.get(at).context("picture")?;
            let blob = r.get_ref(1)?.as_blob_or_null()?;
            let quality: Option<i64> = r.get(2)?;
            if blob == Some(&p.blob[..]) && quality == Some(p.quality) {
                passing.push(id);
            }
        }
    }
    if !write {
        return Ok((0, 0));
    }
    passing.sort_unstable();
    let passes = |id: i64| passing.binary_search(&id).is_ok();
    let mut pair = conn.prepare_cached(BARE_PAIR)?;
    let mut owners = Vec::with_capacity(batch.len());
    let mut inserted = 0_usize;
    for p in batch {
        for &(partner, distance) in &p.owns {
            let a = pictures.get(partner).context("partner")?;
            if passes(a.id) && passes(p.id) {
                inserted += pair.execute(params![a.id, p.id, distance])?;
            }
        }
        if passes(p.id) {
            owners.push(Value::Integer(p.id));
        }
    }
    let deleted = conn.prepare_cached(SET_DELETE)?.execute([Rc::new(owners)])?;
    Ok((inserted, deleted))
}

/// The writing variants leave every pair stored and nothing owed; the others leave every picture owed.
fn check(conn: &Connection, variant: &str, pictures: &[Picture]) -> Result<()> {
    let count = |sql: &str| -> Result<usize> { Ok(conn.query_row(sql, [], |r| r.get(0))?) };
    let (owed, pairs) = (count("SELECT count(*) FROM pairs_owed")?, count("SELECT count(*) FROM pdq_pairs")?);
    let expected_pairs: usize = pictures.iter().map(|p| p.owns.len()).sum();
    let wrote = matches!(variant, "today" | "bare" | "set");
    let deleted = wrote || variant == "set-delete";
    let want = (if deleted { 0 } else { pictures.len() }, if wrote { expected_pairs } else { 0 });
    ensure!((owed, pairs) == want, "{variant}: {owed} owed and {pairs} pairs after it, not {want:?}");
    Ok(())
}
