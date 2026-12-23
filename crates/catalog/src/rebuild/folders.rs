//! The copy's folders, made from the carried rows before anything that names a folder is copied (the copy's `copy:keys`,
//! `copy:merge` and `copy:tree` steps, in that order):
//!
//! - **keys** ([`keys_page`]): each folder's location key and merged folder, from its own stored place, one page of
//!   [`super::BATCH_ROWS`] folders per transaction, resumable at the page. The key of a row is its own, so the step reads
//!   no other row: no lookup by key, and no write to a table but `folders` and `mfolders`.
//! - **merge** ([`merge_same_keys`]): the folders that now share a key (the same place under another case, when the key
//!   algorithm changed) are one: each such group is kept as its lowest id, and the others are deleted, each recorded in
//!   `rebuild_folder_map` (`dropped` to `kept`). One grouped read of the table finds them all.
//! - **tree** (`tree::link_carried_page`, once the key index is made): each row's parent and name, a page per
//!   transaction, as the keys.
//!
//! The tables that name a folder are copied after these steps (`DEFERRED`): each row's folder is read through the map as
//! it is copied ([`carried_folder`]), and a row whose folder was not carried is left out, or keeps no folder
//! ([`FOLDER_NAMERS`]). So no step here touches the links, or any table whose size grows with the files: the folders' steps
//! cost what the folders do, and each link is written once, with its final folder and merged folder.

use rusqlite::{Transaction, params};

use pg_dbfile::{any_rows, expect_rows};
use pg_model::rules::PathRules;

use crate::error::Result;
use crate::tree;

/// How a carried table names a folder: what its row is when its folder was merged into another, or was not carried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Names {
    /// The row needs its folder: it takes the kept folder of a merge, and it is not carried when its folder is not.
    Required,
    /// One row per folder (the column is unique): as `Required`, and of the rows that come to name one kept folder, the
    /// kept folder's own row is carried, else the merged rows' row of the least key (as `tree::merge_folder` keeps the kept
    /// row's, and moves a dropped row only to a folder that has none).
    Unique,
    /// The column may be NULL: it takes the kept folder of a merge, and NULL when its folder was not carried.
    Optional,
}

/// Every carried column that names a folder row (the test `every_column_that_names_a_folder_is_listed` holds the schema to
/// it), and how its row is carried.
pub(super) const FOLDER_NAMERS: &[(&str, &str, Names)] = &[
    ("links", "folder_id", Names::Required),
    ("scans", "folder_id", Names::Required),
    ("roots", "folder_id", Names::Unique),
    ("root_removals", "folder_id", Names::Unique),
    ("write_parked_roots", "folder_id", Names::Unique),
    ("write_parked_folders", "folder_id", Names::Unique),
    ("folder_failures", "folder_id", Names::Unique),
    ("file_writes", "parked_folder", Names::Optional),
];

/// The column of `table` that names a folder, and how its rows are carried, if it has one ([`FOLDER_NAMERS`]).
pub(super) fn folder_namer(table: &str) -> Option<(&'static str, Names)> {
    FOLDER_NAMERS.iter().find(|(t, _, _)| *t == table).map(|&(_, column, names)| (column, names))
}

/// The folder the carried row's `column` names, as the copy made the folders: the kept folder when the named one was merged
/// into it, else the named one. The carried row is the source table's, aliased `s`.
pub(super) fn carried_folder(column: &str) -> String {
    format!("coalesce((SELECT kept FROM main.rebuild_folder_map WHERE dropped = s.{column}), s.{column})")
}

/// The value the column `column` of a [`FOLDER_NAMERS`] table is copied as: the carried folder ([`carried_folder`]), or
/// for an `Optional` column NULL when that folder was not carried.
pub(super) fn folder_value(column: &str, names: Names) -> String {
    let folder = carried_folder(column);
    match names {
        Names::Required | Names::Unique => folder,
        Names::Optional => format!("(SELECT id FROM main.folders WHERE id = {folder})"),
    }
}

/// The rows of `table` (aliased `s`, its key the one column `key`) the copy carries for its folder column `column`: a row
/// whose folder was carried, and for a `Unique` column one row per kept folder ([`Names::Unique`]). `None` for an
/// `Optional` column, which leaves no row out.
pub(super) fn folder_filter(table: &str, column: &str, names: Names, key: &str) -> Option<String> {
    let folder = carried_folder(column);
    let carried = format!("EXISTS (SELECT 1 FROM main.folders WHERE id = {folder})");
    match names {
        Names::Optional => None,
        Names::Required => Some(carried),
        // A row of a folder no merge dropped is its own folder's one row. A row of a dropped folder is carried when the kept
        // folder has no row of its own, and no other dropped folder of the same kept one has a row of a lesser key.
        Names::Unique => Some(format!(
            "{carried} AND (s.{column} NOT IN (SELECT dropped FROM main.rebuild_folder_map) \
             OR (NOT EXISTS (SELECT 1 FROM carried.{table} o WHERE o.{column} = {folder}) \
             AND NOT EXISTS (SELECT 1 FROM main.rebuild_folder_map m JOIN carried.{table} o ON o.{column} = m.dropped \
             WHERE m.kept = {folder} AND o.{key} < s.{key})))"
        )),
    }
}

/// One page of the keys step: the folders after id `after`, at most `batch` of them in id order, each take the key of
/// their location and their merged folder (made when there is none), read from their own stored place. A row whose place
/// does not read under the rules keeps its placeholders: the tree step drops it. Returns the page's last id, or `None`
/// when no folder is after `after`.
pub(super) fn keys_page(tx: &Transaction<'_>, rules: PathRules, after: i64, batch: i64) -> Result<Option<i64>> {
    let page: Vec<(i64, i64, Vec<u8>)> = tx
        .prepare_cached(
            "SELECT f.id, v.serial, f.path FROM folders f JOIN volumes v ON v.id = f.volume
             WHERE f.id > ?1 ORDER BY f.id LIMIT ?2",
        )?
        .query_map(params![after, batch], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let last = page.last().map(|&(id, _, _)| id);
    for (id, serial, path) in page {
        let Some(location) = rules.parse_location(serial.cast_unsigned(), &path) else { continue };
        let values = tree::values(rules, &location);
        let mid = tree::merged_folder(tx, &values.merged)?;
        let updated = tx
            .prepare_cached("UPDATE folders SET path_key = ?1, mid = ?2 WHERE id = ?3")?
            .execute(params![values.path_key, mid, id])?;
        expect_rows(updated, 1, format_args!("the folder {id}"))?;
    }
    Ok(last)
}

/// The merge step: the folders that share a key are one, kept as the group's lowest id. Each other row of the group is
/// recorded in `rebuild_folder_map` and deleted (nothing names a folder yet: the tables that do are copied after, through
/// the map). Returns the rows merged.
pub(super) fn merge_same_keys(tx: &Transaction<'_>) -> Result<u64> {
    any_rows(tx.execute(
        "INSERT INTO rebuild_folder_map(dropped, kept)
         SELECT f.id, d.kept FROM folders f
           JOIN (SELECT path_key, min(id) AS kept FROM folders GROUP BY path_key HAVING count(*) > 1) d
             ON d.path_key = f.path_key
          WHERE f.id <> d.kept",
        [],
    )?);
    {
        let mut merged = tx.prepare("SELECT dropped, kept FROM rebuild_folder_map ORDER BY dropped")?;
        let mut rows = merged.query([])?;
        while let Some(row) = rows.next()? {
            let (dropped, kept): (i64, i64) = (row.get(0)?, row.get(1)?);
            tracing::warn!(folder = dropped, kept, "the same folder under another case; merged into it");
        }
    }
    let merged = tx.execute("DELETE FROM folders WHERE id IN (SELECT dropped FROM rebuild_folder_map)", [])?;
    Ok(u64::try_from(merged).unwrap_or(u64::MAX))
}

/// The merged folders no folder is in once the tree is made: the copy's placeholder, and the merged folder of a row that
/// was merged or dropped. One read of the folders' merged folders.
pub(super) fn drop_unused_merged(tx: &Transaction<'_>) -> Result<()> {
    any_rows(tx.execute("DELETE FROM mfolders WHERE id NOT IN (SELECT mid FROM folders)", [])?);
    Ok(())
}
