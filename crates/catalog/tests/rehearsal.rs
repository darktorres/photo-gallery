//! A rehearsal of the catalog's upgrade on a copy of a real catalog, and of a folder's removal on that copy. It needs a
//! catalog, named by `PG_REHEARSAL_CATALOG`, and the original is never opened for writing (the test copies it first). Run
//! it with:
//!
//!     $env:PG_REHEARSAL_CATALOG = 'D:\...\catalog.sqlite'
//!     cargo test -p pg-catalog --test rehearsal --locked -- --ignored --nocapture
//!
//! It prints the sizes and the times it took, and fails when a row is lost, a foreign key breaks, a sequence falls behind
//! its table's highest id, a rebuild's old file isn't kept, or the catalog has no library folder to remove. A catalog the
//! upgrade can't migrate in place is rebuilt, and the rebuild's first difference and what it carried are printed. A
//! migration keeps a copy of the old file only when it rewrites the user's rows; the copies kept are printed.

use std::path::{Path, PathBuf};
use std::time::Instant;

use pg_catalog::{Catalog, Versions};
use pg_model::bytes::ByteUnits;
use pg_model::removal::Begun;
use rusqlite::{Connection, OpenFlags};

/// The row count of every table in the file, read without changing it.
fn counts(path: &Path) -> rusqlite::Result<Vec<(String, i64)>> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    names
        .into_iter()
        .map(|name| -> rusqlite::Result<(String, i64)> {
            let n: i64 = conn.query_row(&format!("SELECT count(*) FROM \"{name}\""), [], |r| r.get(0))?;
            Ok((name, n))
        })
        .collect()
}

/// The rows of the `files` table in the file.
fn files_count(path: &Path) -> rusqlite::Result<i64> {
    let counted = counts(path)?;
    counted.into_iter().find(|(t, _)| t == "files").map(|(_, n)| n).ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// The file's size in whole mebibytes.
fn mebibytes(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len() / u64::MIB)
}

/// The id high-water marks of the `AUTOINCREMENT` tables (`sqlite_sequence`), read without changing the file.
fn sequences(path: &Path) -> rusqlite::Result<Vec<(String, i64)>> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut stmt = conn.prepare("SELECT name, seq FROM sqlite_sequence ORDER BY name")?;
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
}

/// What is wrong with the file at `path` after the upgrade or the removal, each failure named with `label` (none when the
/// file is whole): the whole file (`integrity_check`, with the catalog's functions, which its name index is on), the
/// foreign keys, the sequences, the auto-vacuum and the one-time VACUUM. Read without changing the file.
fn failures(path: &Path, label: &str) -> rusqlite::Result<Vec<String>> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    pg_query::register_functions(&conn, pg_platform::native::PATH_RULES)?;
    let mut found = Vec::new();
    let problems: Vec<String> =
        conn.prepare("PRAGMA integrity_check")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    if problems != ["ok"] {
        found.push(format!("{label}: integrity_check: {problems:?}"));
    }
    let broken: Vec<String> = conn
        .prepare("PRAGMA foreign_key_check")?
        .query_map([], |r| Ok(format!("{}:{}", r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if !broken.is_empty() {
        found.push(format!("{label}: foreign keys broken: {broken:?}"));
    }
    for table in ["files", "folders", "roots"] {
        let (seq, max): (Option<i64>, Option<i64>) = conn.query_row(
            &format!("SELECT (SELECT seq FROM sqlite_sequence WHERE name = '{table}'), (SELECT max(id) FROM {table})"),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (seq, max) = (seq.unwrap_or(0), max.unwrap_or(0));
        if seq < max {
            found.push(format!("{label}: {table}'s sequence {seq} is behind its highest id {max}"));
        }
    }
    let auto_vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
    if auto_vacuum != 2 {
        found.push(format!("{label}: incremental auto-vacuum is off: {auto_vacuum}"));
    }
    let owed: Option<i64> = conn.query_row("SELECT value FROM meta WHERE key = 'vacuum_owed'", [], |r| r.get(0)).ok();
    if owed.unwrap_or(0) != 0 {
        found.push(format!("{label}: the one-time VACUUM is not done"));
    }
    Ok(found)
}

/// The old file as the upgrade kept it: a rebuild keeps `catalog.sqlite.replaced`, and a migration that rewrites the user's
/// rows `catalog.sqlite.pre-v<N>.bak`.
fn kept_copies(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let paths = std::fs::read_dir(dir)?.map(|e| e.map(|e| e.path())).collect::<std::io::Result<Vec<PathBuf>>>()?;
    Ok(paths
        .into_iter()
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            match p.extension().and_then(|e| e.to_str()) {
                Some("bak") => name.contains(".pre-v"),
                Some("replaced") => true,
                _ => false,
            }
        })
        .collect())
}

#[test]
#[ignore = "a rehearsal: PG_REHEARSAL_CATALOG names a real catalog (see the module's doc)"]
fn the_upgrade_and_a_removal_keep_every_row_and_leave_the_catalog_clean() {
    let source = std::env::var_os(pg_testkit::inputs::REHEARSAL_CATALOG)
        .expect("PG_REHEARSAL_CATALOG names the catalog to rehearse on");
    let source = PathBuf::from(source);
    let dir = pg_testkit::run_folder("scratch_catalog", "upgrade").unwrap();
    let copy = dir.join("catalog.sqlite");
    let copied = std::fs::copy(&source, &copy).unwrap();
    eprintln!("rehearsal copy: {} ({} MiB, {copied} bytes)", copy.display(), mebibytes(&copy));

    let before = counts(&copy).unwrap();
    let sequences_before = sequences(&copy).unwrap();
    eprintln!("tables before: {}", before.len());
    let source_version: i64 = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();

    let started = Instant::now();
    let catalog = Catalog::prepare(&copy, Versions::current(), pg_platform::native::PATH_RULES)
        .unwrap_or_else(|e| panic!("the upgrade runs: {e}"));
    eprintln!("upgrade:{:.2?}, file now {} MiB", started.elapsed(), mebibytes(&copy));
    if let Some(rebuilt) = catalog.rebuilt() {
        eprintln!("REBUILT: first difference: {}", rebuilt.why);
        match &rebuilt.carried {
            pg_model::notice::Carried::Rows { files, folders } => {
                eprintln!("  carried {files} files, {folders} folders")
            }
            pg_model::notice::Carried::Nothing { reason } => eprintln!("  carried NOTHING: {reason}"),
        }
        eprintln!("  old file kept at {}", rebuilt.kept.display());
    }
    let rebuilt = catalog.rebuilt().is_some();
    drop(catalog);

    let problems = failures(&copy, "after the upgrade").unwrap();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    let after = counts(&copy).unwrap();
    // The user's data must come through exactly; a table the upgrade writes rows into (its own `meta` keys, a migration's
    // notes) may grow, and no table may lose a row. Every change is printed.
    const EXACT: &[&str] = &["files", "folders", "roots", "ratings", "verdicts", "fixes", "file_writes", "scans"];
    let mut lost = Vec::new();
    for (table, n) in &before {
        match after.iter().find(|(t, _)| t == table) {
            Some((_, m)) if m == n => {}
            Some((_, m)) => {
                eprintln!("{table}: {n} rows before, {m} after");
                if *m < *n || EXACT.contains(&table.as_str()) {
                    lost.push(format!("{table}: {n} rows before, {m} after"));
                }
            }
            None => lost.push(format!("{table}: gone")),
        }
    }
    assert!(lost.is_empty(), "the upgrade lost or changed rows:\n{}", lost.join("\n"));
    // The ids are never reissued: each sequence the old file had is the new one's, exactly (a carry restores it).
    let sequences_after = sequences(&copy).unwrap();
    for (table, seq) in &sequences_before {
        let now = sequences_after.iter().find(|(t, _)| t == table).map(|(_, s)| *s);
        assert_eq!(now, Some(*seq), "{table}'s sequence after the upgrade");
    }
    let added: Vec<&str> =
        after.iter().map(|(t, _)| t.as_str()).filter(|t| !before.iter().any(|(b, _)| b == t)).collect();
    eprintln!("tables added by the upgrade: {added:?}");

    // A catalog already at this build's schema is not upgraded, so no copy of the old file is made for it.
    // Compared with the version the upgrade left, not with a number written here: the test outlives each schema change.
    let now_version: i64 = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    let kept = kept_copies(&dir).unwrap();
    assert!(!rebuilt || !kept.is_empty(), "a rebuild keeps the old file beside the catalog");
    if source_version < now_version {
        eprintln!("upgraded from schema {source_version} to {now_version}");
    } else {
        eprintln!("already at schema {source_version}: nothing upgraded, no copy kept");
    }
    for k in &kept {
        eprintln!("kept: {} ({} MiB)", k.display(), mebibytes(k));
    }

    // A folder's removal on the upgraded copy: the library's first folder goes, for good.
    let catalog = Catalog::prepare(&copy, Versions::current(), pg_platform::native::PATH_RULES).unwrap();
    // The hidden folders no library folder covers (an older build's removals) get their markers, as the app does on start.
    let started = Instant::now();
    let adopted = catalog.adopt_hidden_folders().unwrap();
    eprintln!("adopted {adopted} hidden folders in {:.2?}", started.elapsed());
    let roots = catalog.roots().unwrap();
    eprintln!("library folders: {}", roots.len());
    let Some(root) = roots.first() else {
        panic!("the catalog has no library folder, so the removal cannot be rehearsed");
    };
    let files_before = files_count(&copy).unwrap();
    let started = Instant::now();
    let begun = catalog.begin_removal(root.id, &root.location).unwrap();
    assert!(matches!(begun, Begun::Started { .. }), "the removal begins: {begun:?}");
    let hidden = catalog.hide_pages(&root.location).unwrap();
    eprintln!("hidden pages: {hidden}");
    let driven = catalog.drive_removals(&mut |_| true).unwrap();
    let folder = pg_platform::native::PATH_RULES.display_location(&root.location);
    eprintln!(
        "removal of {folder}: {} files deleted, {} deferred, in {:.2?}",
        driven.files,
        driven.deferred,
        started.elapsed()
    );
    let started = Instant::now();
    catalog.shrink().unwrap();
    eprintln!("shrink: {:.2?}, file now {} MiB", started.elapsed(), mebibytes(&copy));
    drop(catalog);

    let problems = failures(&copy, "after the removal").unwrap();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    let files_after = files_count(&copy).unwrap();
    assert_eq!(
        u64::try_from(files_before - files_after).unwrap(),
        driven.files,
        "the rows that went are the rows the removal counted"
    );
}
