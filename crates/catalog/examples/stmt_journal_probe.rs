//! What the scan's per-file writes cost, and which get a statement journal: `stmt_journal_probe [variant]` runs one
//! variant (or, with none, each in turn) and prints, per variant, its rows, its wall time, and its connection's lookaside
//! counters. For callgrind, run one variant per process and collect its timed part only (`valgrind --tool=callgrind
//! --toggle-collect='stmt_journal_probe::timed_part' target/release/examples/stmt_journal_probe a`). The build turns
//! SQLite's memory statistics off (the rusqlite fork's `photo-gallery-defaults`); `PG_PROBE_MEMSTAT=1` turns them on
//! before any connection opens, to measure with them.
//!
//! Each variant makes a fresh catalog (`Catalog::prepare`, so the schema and its triggers are the app's), opens it through
//! `pg_catalog::fixture::open_raw` (the catalog's connection settings), sets only the page cache (256 MiB here, the
//! catalog's 8 MiB) and the automatic checkpoint, which the probe leaves at SQLite's default (the catalog turns it off),
//! then adds the rows the writes need (two scans rows, 80 folders), changes the schema or the settings as the variant
//! says, then writes 4,000 new files in one `BEGIN IMMEDIATE` transaction as `pg_scan::write_batch` does: with
//! `ScanWriter`'s statements prepared and held, its `known` lookup before each write, and one change number for the
//! batch. A new file is two rows, its `files` row and its link (`links`), as the writer writes them; the set-based
//! variants stage the batch in a temporary table and write each table with one `INSERT … SELECT … RETURNING`, the shape
//! the writer has (`docs/reference/CATALOG_MODEL.md`). The rows are those of the scan probe's library
//! (`folder-NN/IMG_NN_MMMM.jpg` under `/bench-lib`), in their folders' merged folders as the writer makes them, with
//! made-up identities (one interned volume), sizes and times. A link seen by a walk is marked in the walk's sets
//! (`temp.scan_seen` for its file, `temp.scan_seen_links` for the link), as the writer marks it.

use std::io::Write as _;
use std::time::Instant;

#[macro_use]
#[path = "probe/ensure.rs"]
mod ensure;
#[path = "probe/context.rs"]
mod context;
#[path = "probe/result.rs"]
mod result;
#[path = "probe/variants.rs"]
mod variants;

use context::Context;
use pg_catalog::{Catalog, Versions};
use pg_model::bytes::ByteUnits;
use pg_model::media::Ext;
use pg_platform::native::PATH_RULES;
use result::Result;
use rusqlite::{Connection, Statement, ffi, params};
use variants::chosen;

/// The page cache the probe gives each connection, in bytes, in place of the catalog's 8 MiB.
const PROBE_CACHE: u64 = 256 * u64::MIB;

const FOLDERS: usize = 80;
const PER_FOLDER: usize = 50;
const ROOT: &str = "/bench-lib";
/// The files' volume serial; the rows hold its interned id (`Ctx::volume`).
const SERIAL: i64 = 2049;

/// The writer's new file (`ScanWriter`'s `new_file`): unpaired, pending, and changed at the batch's number (`?7`).
const NEW_FILE: &str =
    "INSERT INTO files(volume, file_ref, created, kind, size, mtime, unpaired, pending, seq, changed, content_gen)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 1, ?7, ?7, 1) RETURNING id";
/// A new link of the file `?1`, as the scan's writer makes it. The probe reads no id back, so the statement returns none.
const NEW_LINK: &str = "INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, created, missing, changed)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9)";
/// The writer's `known` lookup (`ScanWriter`'s `known`), with the root's range bound as no bound (`?3`, `?4`).
const KNOWN: &str = "SELECT f.id, f.created, f.missing, f.unpaired, f.kind = ?5,
        EXISTS (SELECT 1 FROM links o JOIN folders d ON d.id = o.folder_id
                WHERE o.file_id = f.id AND o.missing = 0
                  AND d.path_key >= ?3 AND (?4 IS NULL OR d.path_key < ?4)),
        l.id, (l.missing = 0 AND l.ext = ?8 AND l.size = ?9 AND l.mtime = ?10 AND l.mid = ?11)
     FROM files f
     LEFT JOIN links l ON l.id = (SELECT id FROM links WHERE file_id = f.id AND folder_id = ?6 AND name = ?7
                                  ORDER BY missing LIMIT 1)
     WHERE f.volume = (SELECT id FROM volumes WHERE serial = ?1) AND f.file_ref = ?2";
/// The writer's changed link (`writers.rs`'s `CHANGED_LINK`), guarded by the link's size and mtime as listed (`?7`, `?8`).
const CHANGED_LINK: &str =
    "UPDATE links SET ext = ?2, mid = ?3, size = ?4, mtime = ?5, created = coalesce(created, ?6),
        missing = 0
     WHERE id = ?1 AND size IS ?7 AND mtime IS ?8
       AND NOT EXISTS(SELECT 1 FROM file_writes WHERE file_id = links.file_id AND temp IS NOT NULL)";
/// The walk's seen sets, as the scan makes them (`roots.rs`'s `ensure_seen`), and the set-based variants' staging table:
/// the batch's new files in listing order (`n`), each with its folder and name.
const TEMP_TABLES: &str =
    "CREATE TEMP TABLE IF NOT EXISTS scan_seen(id INTEGER PRIMARY KEY, unpaired INTEGER NOT NULL);
     CREATE INDEX IF NOT EXISTS temp.scan_seen_unpaired ON scan_seen(id) WHERE unpaired = 1;
     CREATE TEMP TABLE IF NOT EXISTS scan_seen_links(id INTEGER PRIMARY KEY);
     CREATE TEMP TABLE IF NOT EXISTS stage(n INTEGER PRIMARY KEY, file_ref INTEGER NOT NULL, folder_id INTEGER NOT NULL,
         mid INTEGER NOT NULL, name BLOB NOT NULL, ext INTEGER NOT NULL, kind INTEGER NOT NULL, size INTEGER NOT NULL,
         mtime INTEGER NOT NULL);";
/// The batch's one change number (`writers.rs`'s `BUMP_SEQ`).
const BUMP: &str = "UPDATE meta SET value = value + 1 WHERE key = 'seq' RETURNING value";
/// The rest of `ScanWriter`'s statements, prepared and held through the batch as the writer holds them.
const HELD: [&str; 9] = [
    "SELECT id, path, mid FROM folders WHERE path_key = ?1",
    "INSERT INTO folders(path, path_key, mid) VALUES (?1, ?2, ?3) RETURNING id",
    "UPDATE folders SET path = ?2 WHERE id = ?1",
    "SELECT id, unpaired FROM files WHERE volume = (SELECT id FROM volumes WHERE serial = ?1) AND file_ref = ?2",
    "INSERT OR IGNORE INTO temp.scan_seen(id, unpaired) VALUES (?1, ?2)",
    "INSERT OR IGNORE INTO temp.scan_seen_links(id) VALUES (?1)",
    "UPDATE files SET created = ?2 WHERE id = ?1 AND created IS NULL",
    "UPDATE files SET kind = ?2 WHERE id = ?1 AND kind <> ?2",
    "SELECT id FROM volumes WHERE serial = ?1",
];
/// The indexes on `files` and `links` a variant can drop (the identity's unique index can't be).
const INDEXES: [&str; 9] = [
    "links_mn",
    "links_fm",
    "links_name",
    "links_file",
    "files_seq",
    "files_to_import",
    "files_present_order",
    "files_borders_due",
    "files_unpaired",
];

#[derive(Clone)]
struct File {
    folder: usize,
    file_ref: i64,
    name: Vec<u8>,
    ext: i64,
    kind: i64,
    size: i64,
    mtime: i64,
}

struct Ctx {
    files: Vec<File>,
    /// Each folder's id and merged folder.
    folders: Vec<(i64, i64)>,
    /// The files' interned volume.
    volume: i64,
}

/// What a variant takes out of the schema before its timed part.
#[derive(Clone, Copy)]
enum Removed {
    Nothing,
    /// Every trigger on `files` and on `links`.
    Triggers,
    /// This index.
    Index(&'static str),
}

/// The timed part.
#[derive(Clone, Copy)]
enum Action {
    /// The writer's: each new file's `known` lookup, then its file and its link, two INSERTs per file.
    PerFile,
    /// The batch staged (one temporary row per file, after its `known` lookup), then one INSERT of the files and one of
    /// the links, each for the whole batch.
    Set,
    /// Every link changed (one more byte), as the writer writes it: the `known` lookup, then the guarded UPDATE.
    Changed,
    /// Every link marked seen with its file, two set inserts per file, or two for the batch.
    Seen,
    SeenSet,
}

struct Variant {
    key: String,
    about: String,
    fk: bool,
    removed: Removed,
    /// The batch written first by the writer's path, untimed (for the paths that need existing rows).
    prefill: bool,
    /// Lookaside slot size and count, set as the connection opens.
    lookaside: Option<(i32, i32)>,
    action: Action,
}

fn variants() -> Vec<Variant> {
    let v = |key: &str, about: &str, fk, removed, prefill, action| Variant {
        key: key.to_owned(),
        about: about.to_owned(),
        fk,
        removed,
        prefill,
        lookaside: None,
        action,
    };
    let mut all = vec![
        v("a", "file and link per file (the writer's)", true, Removed::Nothing, false, Action::PerFile),
        v("b", "as a, every files and links trigger dropped", true, Removed::Triggers, false, Action::PerFile),
        v("b2", "as b, foreign keys off", false, Removed::Triggers, false, Action::PerFile),
        v("k", "staged, one insert per table for the batch, triggers kept", true, Removed::Nothing, false, Action::Set),
        v("k2", "as k, every files and links trigger dropped", true, Removed::Triggers, false, Action::Set),
        v("i", "changed links, the guarded update", true, Removed::Nothing, true, Action::Changed),
        v("e", "seen marks (rescan)", true, Removed::Nothing, true, Action::Seen),
        v("e2", "seen marks, foreign keys off", false, Removed::Nothing, true, Action::Seen),
        v("e3", "one seen mark per set for the batch", true, Removed::Nothing, true, Action::SeenSet),
    ];
    for index in INDEXES {
        all.push(v(
            &format!("x-{index}"),
            &format!("as a, without {index}"),
            true,
            Removed::Index(index),
            false,
            Action::PerFile,
        ));
    }
    for (base, action) in [("a", Action::PerFile), ("k", Action::Set)] {
        for count in [200, 500, 1000] {
            let mut variant = v(
                &format!("la-{base}-{count}"),
                &format!("as {base}, lookaside 1200 x {count}"),
                true,
                Removed::Nothing,
                false,
                action,
            );
            variant.lookaside = Some((1200, count));
            all.push(variant);
        }
    }
    all
}

#[expect(unsafe_code, reason = "the SQLite C API's own configuration call, made before SQLite starts")]
fn main() -> Result<()> {
    // The build has the statistics off; an on spelling (`1`) turns them on, an unknown spelling is an error.
    if pg_testkit::inputs::flag(pg_testkit::inputs::PROBE_MEMSTAT)? == Some(true) {
        // SAFETY: called before any connection opens or SQLite initializes (the first statement of main), with the
        // option's one int argument.
        let rc = unsafe { ffi::sqlite3_config(ffi::SQLITE_CONFIG_MEMSTATUS, 1) };
        ensure!(rc == ffi::SQLITE_OK, "sqlite3_config(MEMSTATUS) returned {rc}");
    }
    let dir = pg_testkit::run_folder("scratch_catalog", "stmt-journal-probe")?;
    let files = library()?;
    let all = variants();
    let keys: Vec<String> = all.iter().map(|v| v.key.clone()).collect();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let named: Vec<&str> = args.iter().map(String::as_str).collect();
    let wanted = chosen(&named, &keys)?;
    for (i, variant) in all.into_iter().enumerate() {
        if !wanted.contains(&&variant.key) {
            continue;
        }
        run(&dir.join(format!("v{i}.sqlite")), &variant, &files)?;
    }
    Ok(())
}

#[expect(unsafe_code, reason = "the SQLite C API, called through the probe's own FFI declarations")]
fn run(path: &std::path::Path, variant: &Variant, files: &[File]) -> Result<()> {
    std::mem::drop(Catalog::prepare(path, Versions::current(), PATH_RULES)?);
    // The catalog's own opener: its connection settings, and its functions (the name index is on one of them, which every
    // write of a link calls).
    let conn = pg_catalog::fixture::open_raw(path, PATH_RULES)?;
    if let Some((size, count)) = variant.lookaside {
        // SAFETY: the handle is this open connection's, used on this thread and not closed here; no statement is
        // outstanding, so no lookaside slot is in use; the buffer argument is null, so SQLite allocates the slots itself.
        let rc = unsafe {
            ffi::sqlite3_db_config(
                conn.handle(),
                ffi::SQLITE_DBCONFIG_LOOKASIDE,
                std::ptr::null_mut::<std::ffi::c_void>(),
                size,
                count,
            )
        };
        ensure!(rc == ffi::SQLITE_OK, "sqlite3_db_config(LOOKASIDE) returned {rc}");
    }
    // The probe's own page cache, and the automatic checkpoint at SQLite's default (1000 pages): the catalog turns it off.
    pg_dbfile::set_cache_size(&conn, PROBE_CACHE)?;
    conn.pragma_update(None, "wal_autocheckpoint", 1000)?;
    let ctx = setup(&conn, files)?;
    if variant.prefill {
        timed_rows(&conn, &ctx, Action::PerFile)?;
    }
    remove(&conn, variant.removed)?;
    if !variant.fk {
        conn.execute_batch("PRAGMA foreign_keys = OFF")?;
    }
    // The counters since the connection opened, the setup's: this read also starts the timed part's count.
    let [setup_hit, setup_size, setup_full, setup_used] = lookaside(&conn)?;
    writeln!(
        std::io::stdout(),
        "{}\tsetup\tlookaside hits {setup_hit}, misses for size {setup_size}, misses with \
         slots full {setup_full}, slots used at most {setup_used}",
        variant.key
    )?;
    let start = Instant::now();
    timed_part(&conn, &ctx, variant.action)?;
    let millis = start.elapsed().as_millis();
    let [hit, size, full, used] = lookaside(&conn)?;
    let (files, links): (i64, i64) =
        conn.query_row("SELECT (SELECT count(*) FROM files), (SELECT count(*) FROM links)", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    writeln!(
        std::io::stdout(),
        "{}\t{}\t{files} files, {links} links\t{millis} ms\tlookaside hits {hit}, misses for size {size}, misses with \
         slots full {full}, slots used at most {used}",
        variant.key,
        variant.about
    )?;
    Ok(())
}

fn remove(conn: &Connection, removed: Removed) -> Result<()> {
    match removed {
        Removed::Nothing => {}
        Removed::Index(index) => conn.execute_batch(&format!("DROP INDEX {index}"))?,
        Removed::Triggers => {
            let names: Vec<String> = conn
                .prepare("SELECT name FROM sqlite_schema WHERE type = 'trigger' AND tbl_name IN ('files', 'links')")?
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            ensure!(!names.is_empty(), "no trigger on files or links");
            for n in names {
                conn.execute_batch(&format!("DROP TRIGGER \"{n}\""))?;
            }
        }
    }
    Ok(())
}

/// The scan probe's library as rows: 80 folders of 50 files, in walk order.
fn library() -> Result<Vec<File>> {
    let mut files = Vec::with_capacity(FOLDERS * PER_FOLDER);
    for f in 1..=FOLDERS {
        for n in 1..=PER_FOLDER {
            let text = format!("IMG_{f:02}_{n:04}.jpg");
            let ext = Ext::of_name_bytes(text.as_bytes()).context("the extension")?;
            let index = i64::try_from(files.len())?;
            files.push(File {
                folder: f - 1,
                file_ref: 100_000 + index,
                name: text.into_bytes(),
                ext: ext.code(),
                kind: ext.kind().code(),
                size: 1_000 + index,
                mtime: 133_000_000_000_000_000 + index,
            });
        }
    }
    Ok(files)
}

/// The files' volume, the folders' rows (each in its own merged folder), the walk's seen sets and the staging table,
/// untimed.
fn setup(conn: &Connection, files: &[File]) -> Result<Ctx> {
    conn.execute_batch(TEMP_TABLES)?;
    let volume = conn.query_row("INSERT INTO volumes(serial) VALUES (?1) RETURNING id", [SERIAL], |r| r.get(0))?;
    let mut folders = Vec::with_capacity(FOLDERS);
    for f in 1..=FOLDERS {
        let folder = PATH_RULES.parse(&format!("{ROOT}/folder-{f:02}")).context("the folder path")?;
        let mid: i64 = conn.query_row(
            "INSERT INTO mfolders(key) VALUES (?1) RETURNING id",
            [PATH_RULES.folder_key(&folder.parts)],
            |r| r.get(0),
        )?;
        let id: i64 = conn.query_row(
            "INSERT INTO folders(path, path_key, mid) VALUES (?1, ?2, ?3) RETURNING id",
            params![PATH_RULES.join(&folder), PATH_RULES.path_key(&folder), mid],
            |r| r.get(0),
        )?;
        folders.push((id, mid));
    }
    Ok(Ctx { files: files.to_vec(), folders, volume })
}

#[inline(never)]
fn timed_part(conn: &Connection, ctx: &Ctx, action: Action) -> Result<()> {
    timed_rows(conn, ctx, action)
}

/// One batch, in one write transaction, with the writer's other statements held.
fn timed_rows(conn: &Connection, ctx: &Ctx, action: Action) -> Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let held: Vec<Statement<'_>> = HELD.iter().map(|s| conn.prepare(s)).collect::<rusqlite::Result<_>>()?;
    match action {
        Action::PerFile => {
            let change: i64 = conn.query_row(BUMP, [], |r| r.get(0))?;
            let mut known = conn.prepare(KNOWN)?;
            let mut new_file = conn.prepare(NEW_FILE)?;
            let mut new_link = conn.prepare(NEW_LINK)?;
            let none: Option<i64> = None;
            for f in &ctx.files {
                let (folder_id, mid) = *ctx.folders.get(f.folder).context("the file's folder")?;
                ensure!(lookup(&mut known, ctx, f, false)?.is_none(), "the known lookup of {} found a row", f.file_ref);
                let file: i64 = new_file
                    .query_row(params![ctx.volume, f.file_ref, none, f.kind, f.size, f.mtime, change], |r| r.get(0))?;
                let linked =
                    new_link.execute(params![file, folder_id, mid, f.name, f.ext, f.size, f.mtime, none, change])?;
                ensure!(linked == 1, "the new link of {} is one row", f.file_ref);
            }
        }
        Action::Set => {
            let change: i64 = conn.query_row(BUMP, [], |r| r.get(0))?;
            let mut known = conn.prepare(KNOWN)?;
            let mut stage = conn.prepare(
                "INSERT INTO temp.stage(file_ref, folder_id, mid, name, ext, kind, size, mtime)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            let mut staged = 0_usize;
            for f in &ctx.files {
                let (folder_id, mid) = *ctx.folders.get(f.folder).context("the file's folder")?;
                ensure!(lookup(&mut known, ctx, f, false)?.is_none(), "the known lookup of {} found a row", f.file_ref);
                staged += stage.execute(params![f.file_ref, folder_id, mid, f.name, f.ext, f.kind, f.size, f.mtime])?;
            }
            ensure!(staged == ctx.files.len(), "{staged} files staged, not {}", ctx.files.len());
            let files: Vec<i64> = conn
                .prepare(
                    "INSERT INTO files(volume, file_ref, created, kind, size, mtime, unpaired, pending, seq, changed,
                                       content_gen)
                     SELECT ?1, file_ref, NULL, kind, size, mtime, 1, 1, ?2, ?2, 1 FROM temp.stage WHERE true ORDER BY n
                     RETURNING id",
                )?
                .query_map(params![ctx.volume, change], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            ensure!(files.len() == ctx.files.len(), "{} files written", files.len());
            let links: Vec<i64> = conn
                .prepare(
                    "INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, created, missing, changed)
                     SELECT f.id, s.folder_id, s.mid, s.name, s.ext, s.size, s.mtime, NULL, 0, ?2
                     FROM temp.stage s JOIN files f ON f.volume = ?1 AND f.file_ref = s.file_ref ORDER BY s.n
                     RETURNING id",
                )?
                .query_map(params![ctx.volume, change], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            ensure!(links.len() == ctx.files.len(), "{} links written", links.len());
            let cleared = conn.execute("DELETE FROM temp.stage", [])?;
            ensure!(cleared == staged, "{cleared} staged files cleared, not the {staged} staged");
        }
        Action::Changed => {
            let mut known = conn.prepare(KNOWN)?;
            let mut changed = conn.prepare(CHANGED_LINK)?;
            let none: Option<i64> = None;
            for f in &ctx.files {
                let (_, mid) = *ctx.folders.get(f.folder).context("the file's folder")?;
                let link = lookup(&mut known, ctx, f, true)?.context("the known lookup found no link")?;
                let n = changed.execute(params![link, f.ext, mid, f.size + 1, f.mtime, none, f.size, f.mtime])?;
                ensure!(n == 1, "{n} links written");
            }
        }
        Action::Seen => {
            let mut seen = conn.prepare("INSERT OR IGNORE INTO temp.scan_seen(id, unpaired) VALUES (?1, 0)")?;
            let mut seen_link = conn.prepare("INSERT OR IGNORE INTO temp.scan_seen_links(id) VALUES (?1)")?;
            for (link, file) in links(conn)? {
                ensure!(seen.execute([file])? == 1, "one file seen");
                ensure!(seen_link.execute([link])? == 1, "one link seen");
            }
        }
        Action::SeenSet => {
            let rows = links(conn)?;
            let (links, files): (Vec<i64>, Vec<i64>) = rows.into_iter().unzip();
            let n = conn.execute(
                "INSERT OR IGNORE INTO temp.scan_seen(id, unpaired) SELECT value, 0 FROM json_each(?1)",
                [serde_json::to_string(&files)?],
            )?;
            ensure!(n == ctx.files.len(), "{n} files seen");
            let n = conn.execute(
                "INSERT OR IGNORE INTO temp.scan_seen_links(id) SELECT value FROM json_each(?1)",
                [serde_json::to_string(&links)?],
            )?;
            ensure!(n == ctx.files.len(), "{n} links seen");
        }
    }
    drop(held);
    conn.execute_batch("COMMIT")?;
    Ok(())
}

/// The `known` lookup of `f`, as the writer makes it before each write: the file's link at the listed folder and name
/// (`None` when the file is not known). The file is known exactly when `exists`.
fn lookup(known: &mut Statement<'_>, ctx: &Ctx, f: &File, exists: bool) -> Result<Option<i64>> {
    let (folder_id, mid) = *ctx.folders.get(f.folder).context("the file's folder")?;
    let no_bound: Option<Vec<u8>> = None;
    let row: Option<Option<i64>> = known
        .query(params![
            SERIAL,
            f.file_ref,
            b"".to_vec(),
            no_bound,
            f.kind,
            folder_id,
            f.name,
            f.ext,
            f.size,
            f.mtime,
            mid
        ])?
        .next()?
        .map(|r| r.get(6))
        .transpose()?;
    ensure!(row.is_some() == exists, "the known lookup of {} found {row:?}", f.file_ref);
    Ok(row.flatten())
}

/// Every link with its file, by the link's id.
fn links(conn: &Connection) -> Result<Vec<(i64, i64)>> {
    Ok(conn
        .prepare("SELECT id, file_id FROM links ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

/// The connection's lookaside counters since the last call (each read resets it): hits, misses because the
/// allocation was larger than a slot, misses because every slot was taken, and the most slots in use.
#[expect(unsafe_code, reason = "the SQLite C API, called through the probe's own FFI declarations")]
fn lookaside(conn: &Connection) -> Result<[i32; 4]> {
    let ops = [
        ffi::SQLITE_DBSTATUS_LOOKASIDE_HIT,
        ffi::SQLITE_DBSTATUS_LOOKASIDE_MISS_SIZE,
        ffi::SQLITE_DBSTATUS_LOOKASIDE_MISS_FULL,
        ffi::SQLITE_DBSTATUS_LOOKASIDE_USED,
    ];
    let mut out = [0; 4];
    for (slot, op) in out.iter_mut().zip(ops) {
        let (mut current, mut highwater) = (0, 0);
        // SAFETY: the handle is this open connection's, used on this thread and not closed here; the two out
        // pointers are to locals that outlive the call.
        let rc = unsafe { ffi::sqlite3_db_status(conn.handle(), op, &raw mut current, &raw mut highwater, 1) };
        ensure!(rc == ffi::SQLITE_OK, "sqlite3_db_status({op}) returned {rc}");
        *slot = highwater;
    }
    Ok(out)
}
