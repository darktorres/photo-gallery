//! The folder tree (`docs/plans/NTFS_MFT_SCAN_PLAN.md`, Catalog, "Folders are one tree per volume"). Every place the catalog
//! names is a `folders` row, and a row's parent is the row of the place above it, up to the volume's root (the one row with
//! no parent, whose place is empty). A directory's identity is a `directories` row, which a folder row names
//! (`folders.directory_id`).
//!
//! This module holds the rules the rows keep, so every writer applies the same ones:
//!
//! - a row's values are derived from its location ([`values`]): its name and name key, its `path` (the parts joined) and
//!   its `path_key` (the location's key), and its merged folder. Nothing else writes them;
//! - [`ensure_place`] makes the rows a place's chain lacks, top down, and returns the place's row;
//! - [`merge_folder`] is the one merge: two rows that are one place become one, with what names either moved to the kept
//!   row, its children re-parented and merged by name down the subtree (the re-keys of `lifecycle.rs` and `upgrade.rs`
//!   and a move's target use it);
//! - [`prune_chain`] deletes a row that nothing names any more, and the rows above it while they are left with nothing,
//!   so a folder the library no longer needs goes with its chain, and one another place needs stays;
//! - [`move_folder`] moves a folder row to the place its directory now is (a rename or a move found by the walk), and
//!   re-keys the rows under it;
//! - [`name_directory`] gives a row its directory's identity.
//!
//! A row goes only when nothing names it: its children, its links, and the rows of the library, the removals, the parked
//! writes, the scans and the failure ledger that name a folder. The foreign keys say so too (no cascade on them), and
//! [`prune_chain`] checks it first, so the rows that are left are the ones something needs. The row a folder has in
//! `folder_roots` is no such thing: it says which root the folder is under, its triggers keep it through a move or a merge,
//! and it goes with the folder.
//!
//! A move is within one volume: a directory listed at a place on another volume is a second listing, not a move.

use pg_dbfile::{any_rows, expect_rows};
use pg_model::ids::FileIdentity;
use pg_model::location::Location;
use pg_model::name::Name;
use pg_model::num::count_u64;
use pg_model::rules::PathRules;
use rusqlite::{Connection, OptionalExtension, params};

use crate::convert::identity_to_sql;
use crate::error::{Error, Result};
use crate::types::volume_id;

/// The id of the merged folder whose key is `key` (`mfolders`), made if there is none: a folder's row takes it, and so do
/// its links (`links.mid`). The writers take it too (`writers::ScanWriter`).
pub(crate) fn merged_folder(tx: &Connection, key: &[u8]) -> Result<i64> {
    let found: Option<i64> =
        tx.prepare_cached("SELECT id FROM mfolders WHERE key = ?1")?.query_row([key], |r| r.get(0)).optional()?;
    match found {
        Some(id) => Ok(id),
        None => Ok(tx
            .prepare_cached("INSERT INTO mfolders(key) VALUES (?1) RETURNING id")?
            .query_row([key], |r| r.get(0))?),
    }
}

/// The values a folder row holds for its place, all derived from the location.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Values {
    /// The place's last part (empty at the volume's root).
    pub(crate) name: Vec<u8>,
    /// The name's key under the rules (empty at the root).
    pub(crate) name_key: Vec<u8>,
    /// The place's parts joined by the separator (`folders.path`).
    pub(crate) path: Vec<u8>,
    /// The location's key (`folders.path_key`).
    pub(crate) path_key: Vec<u8>,
    /// The merged folder's key (`mfolders.key`), which the row's `mid` names.
    pub(crate) merged: Vec<u8>,
}

/// The values of the row of `loc` under `rules`.
pub(crate) fn values(rules: PathRules, loc: &Location) -> Values {
    let parts = loc.parts();
    let (name, name_key) = match parts.last() {
        Some(last) => (last.as_bytes().to_vec(), rules.name_key(last)),
        None => (Vec::new(), Vec::new()),
    };
    Values {
        name,
        name_key,
        path: rules.join_parts(parts),
        path_key: rules.location_key(loc),
        merged: rules.folder_key(parts),
    }
}

/// The row of `loc`, if it has one: its id and its merged folder.
pub(crate) fn row_of(conn: &Connection, rules: PathRules, loc: &Location) -> Result<Option<(i64, i64)>> {
    let key = rules.location_key(loc);
    Ok(conn
        .prepare_cached("SELECT id, mid FROM folders WHERE path_key = ?1")?
        .query_row([key], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}

/// The row of `loc`, made with its chain if the tree lacks it: the rows from the volume's root down to `loc`, each one
/// made when the tree lacks it. Returns the row's id and its merged folder.
pub(crate) fn ensure_place(conn: &Connection, rules: PathRules, loc: &Location) -> Result<(i64, i64)> {
    if let Some(found) = row_of(conn, rules, loc)? {
        return Ok(found);
    }
    let mut parent: Option<i64> = None;
    let mut found = (0, 0);
    for here in chain(loc) {
        found = match row_of(conn, rules, &here)? {
            Some(row) => row,
            None => insert_row(conn, rules, None, &here, parent)?,
        };
        parent = Some(found.0);
    }
    Ok(found)
}

/// The places of `loc`'s chain, from the volume's root down to `loc` itself.
fn chain(loc: &Location) -> impl Iterator<Item = Location> + '_ {
    let root = Location::volume_root(loc.volume());
    std::iter::once(root.clone()).chain(loc.parts().iter().scan(root, |here, name| {
        *here = here.child(name);
        Some(here.clone())
    }))
}

/// Inserts the row of `loc` under `parent` (`None` at a volume's root): its values derived from the location, and its
/// merged folder made if there is none. The row's id is `id`, or the next one when it is `None`. Returns the row's id and
/// its merged folder.
pub(crate) fn insert_row(
    conn: &Connection,
    rules: PathRules,
    id: Option<i64>,
    loc: &Location,
    parent: Option<i64>,
) -> Result<(i64, i64)> {
    let v = values(rules, loc);
    let mid = merged_folder(conn, &v.merged)?;
    let volume = volume_id(conn, loc.volume())?;
    let id = conn
        .prepare_cached(
            "INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) RETURNING id",
        )?
        .query_row(params![id, parent, v.name, v.name_key, volume, v.path, v.path_key, mid], |r| r.get(0))?;
    Ok((id, mid))
}

/// The location of folder row `id`: its volume's serial and its place.
pub(crate) fn location_of(conn: &Connection, rules: PathRules, id: i64) -> Result<Location> {
    let (serial, path): (i64, Vec<u8>) = conn
        .prepare_cached("SELECT v.serial, f.path FROM folders f JOIN volumes v ON v.id = f.volume WHERE f.id = ?1")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    crate::types::stored_location(rules, serial, &path)
}

/// The directory identity `identity` names, made if there is none (`directories`), on the volume `identity` is on.
pub(crate) fn directory_of(conn: &Connection, identity: FileIdentity) -> Result<i64> {
    let volume = volume_id(conn, identity.volume)?;
    let file_ref = identity_to_sql(identity.file_index);
    let existing: Option<i64> = conn
        .prepare_cached("SELECT id FROM directories WHERE volume = ?1 AND file_ref = ?2")?
        .query_row(params![volume, file_ref], |r| r.get(0))
        .optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }
    // Made here, so a row there already is a conflict: the unique key (volume, file_ref) must hold, and an error says so.
    Ok(conn
        .prepare_cached("INSERT INTO directories(volume, file_ref) VALUES (?1, ?2) RETURNING id")?
        .query_row(params![volume, file_ref], |r| r.get(0))?)
}

/// Names row `folder` with the directory `identity` is (`folders.directory_id`). A row with another directory's identity
/// is changed to this one (the other directory goes when no row names it).
pub(crate) fn name_directory(conn: &Connection, folder: i64, identity: FileIdentity) -> Result<()> {
    let directory = directory_of(conn, identity)?;
    // No row changes when it already names this directory: the usual case for a folder the scan has seen before.
    any_rows(
        conn.prepare_cached("UPDATE folders SET directory_id = ?2 WHERE id = ?1 AND directory_id IS NOT ?2")?
            .execute(params![folder, directory])?,
    );
    Ok(())
}

/// The tables with one row per folder, that name it: a row moves to the kept folder when the kept one has none, and
/// otherwise the dropped folder's row goes (the kept one's is the one that stays).
const UNIQUE_NAMERS: [&str; 5] =
    ["roots", "root_removals", "write_parked_roots", "write_parked_folders", "folder_failures"];

/// The tables that name a folder and may name it more than once: their rows move to the kept folder.
const MANY_NAMERS: [&str; 1] = ["scans"];

/// Merges row `drop` into `keep`, which are one place (the same location, or a name that now folds into one, or a move's
/// target): the links of `drop` move to `keep` (with its merged folder), the rows that name `drop` move to `keep` (a
/// table with one row per folder keeps the kept row's), and its children move to `keep`, a child whose name `keep` has
/// too merged into that one, down the subtree. Then `drop` is deleted. The lane totals follow the files
/// (`root_sets::across_a_move`). Returns the links moved, those of the children merged down the subtree included.
pub(crate) fn merge_folder(conn: &Connection, rules: PathRules, keep: i64, drop: i64) -> Result<u64> {
    crate::root_sets::across_a_move(conn, &[keep, drop], || merge_rows(conn, rules, keep, drop))
}

/// [`merge_folder`]'s rows, for a caller that keeps the lane totals across its whole change.
fn merge_rows(conn: &Connection, rules: PathRules, keep: i64, drop: i64) -> Result<u64> {
    let mut moved = count_u64(
        conn.prepare_cached(
            "UPDATE links SET folder_id = ?1, mid = (SELECT mid FROM folders WHERE id = ?1) WHERE folder_id = ?2",
        )?
        .execute(params![keep, drop])?,
    );
    for table in MANY_NAMERS {
        any_rows(
            conn.execute(&format!("UPDATE {table} SET folder_id = ?1 WHERE folder_id = ?2"), params![keep, drop])?,
        );
    }
    for table in UNIQUE_NAMERS {
        // The kept row names its place already: the dropped one's row goes with the drop.
        any_rows(conn.execute(
            &format!(
                "UPDATE {table} SET folder_id = ?1 WHERE folder_id = ?2
                 AND NOT EXISTS (SELECT 1 FROM {table} WHERE folder_id = ?1)"
            ),
            params![keep, drop],
        )?);
        any_rows(conn.execute(&format!("DELETE FROM {table} WHERE folder_id = ?1"), [drop])?);
    }
    any_rows(conn.execute("UPDATE file_writes SET parked_folder = ?1 WHERE parked_folder = ?2", params![keep, drop])?);
    let children: Vec<(i64, Vec<u8>, Vec<u8>)> = conn
        .prepare_cached("SELECT id, name, name_key FROM folders WHERE parent_id = ?1 ORDER BY id")?
        .query_map([drop], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    // A child moved under `keep` takes its place: its values are derived from the new place (`rekey`), with the rows under
    // it, so the tree's paths keep holding (`verify_tree`).
    let keep_at = location_of(conn, rules, keep)?;
    for (child, name, name_key) in children {
        let kept_child: Option<i64> = conn
            .prepare_cached("SELECT id FROM folders WHERE parent_id = ?1 AND name_key = ?2")?
            .query_row(params![keep, name_key], |r| r.get(0))
            .optional()?;
        match kept_child {
            Some(kept) => {
                moved = moved.saturating_add(merge_rows(conn, rules, kept, child)?);
            }
            None => {
                let reparented = conn
                    .prepare_cached("UPDATE folders SET parent_id = ?1 WHERE id = ?2")?
                    .execute(params![keep, child])?;
                expect_rows(reparented, 1, format_args!("the child folder {child}, moved under folder {keep}"))?;
                rekey(conn, rules, child, &keep_at.child(&Name::from_raw(&name)))?;
            }
        }
    }
    let deleted = conn.prepare_cached("DELETE FROM folders WHERE id = ?1")?.execute([drop])?;
    expect_rows(deleted, 1, format_args!("the folder {drop}, merged into folder {keep}"))?;
    Ok(moved)
}

/// The SQL condition that a folder row (aliased `folders`) is named by nothing: no child, no link, and no row of the
/// library, the removals, the parked writes, the scans, the failure ledger or the parked folders names it.
pub(crate) const UNNAMED: &str = "NOT EXISTS (SELECT 1 FROM folders c WHERE c.parent_id = folders.id)
    AND NOT EXISTS (SELECT 1 FROM links WHERE folder_id = folders.id)
    AND NOT EXISTS (SELECT 1 FROM roots WHERE folder_id = folders.id)
    AND NOT EXISTS (SELECT 1 FROM root_removals WHERE folder_id = folders.id)
    AND NOT EXISTS (SELECT 1 FROM write_parked_roots WHERE folder_id = folders.id)
    AND NOT EXISTS (SELECT 1 FROM write_parked_folders WHERE folder_id = folders.id)
    AND NOT EXISTS (SELECT 1 FROM scans WHERE folder_id = folders.id)
    AND NOT EXISTS (SELECT 1 FROM folder_failures WHERE folder_id = folders.id)
    AND NOT EXISTS (SELECT 1 FROM file_writes WHERE parked_folder = folders.id)";

/// Deletes row `folder` if nothing names it, then each row above it that is left with nothing (a volume's root goes too
/// when nothing is under it). The merged folders left with no row are the caller's to delete.
pub(crate) fn prune_chain(conn: &Connection, folder: i64) -> Result<()> {
    let mut at = Some(folder);
    while let Some(id) = at {
        let parent: Option<i64> =
            conn.prepare_cached("SELECT parent_id FROM folders WHERE id = ?1")?.query_row([id], |r| r.get(0))?;
        let deleted =
            conn.prepare_cached(&format!("DELETE FROM folders WHERE id = ?1 AND {UNNAMED}"))?.execute([id])?;
        if deleted == 0 {
            break;
        }
        at = parent;
    }
    Ok(())
}

/// Moves row `old` to the place `new`, the place its directory is at now (a folder renamed or moved, found by the walk).
/// A row already at `new` (a stale one) is merged into `old` first ([`merge_folder`]); the parent of `new` is made if the
/// tree lacks it; `old` takes the new parent and name, and the rows under it take their derived values. Returns the
/// row's id, which is `old`. `old` and `new` must be on one volume. A folder cannot move into its own subtree (that would
/// make the row its own ancestor): such a move is refused before anything is written.
pub(crate) fn move_folder(conn: &Connection, rules: PathRules, old: i64, new: &Location) -> Result<(i64, i64)> {
    let from = location_of(conn, rules, old)?;
    if from.volume() == new.volume()
        && rules.is_under(new.place(), from.place())
        && !rules.same(new.place(), from.place())
    {
        return Err(Error::Invalid(format!(
            "the folder {} cannot move into itself, to {}",
            rules.display_location(&from),
            rules.display_location(new)
        )));
    }
    // The files under `old`, and under a row it takes the place of, may change their root sets (LANE_TOTALS_PLAN D17).
    let stale = row_of(conn, rules, new)?.map(|(id, _)| id).filter(|&id| id != old);
    let folders: Vec<i64> = std::iter::once(old).chain(stale).collect();
    crate::root_sets::across_a_move(conn, &folders, || {
        if let Some(stale) = stale {
            let links = merge_rows(conn, rules, old, stale)?;
            tracing::debug!(old, stale, links, "a stale row at the new place is merged into the moving folder");
        }
        let (parent, _) = ensure_place(conn, rules, &parent_of(new))?;
        let v = values(rules, new);
        let moved = conn
            .prepare_cached("UPDATE folders SET parent_id = ?2, name = ?3, name_key = ?4 WHERE id = ?1")?
            .execute(params![old, parent, v.name, v.name_key])?;
        expect_rows(moved, 1, format_args!("the moved folder {old}"))?;
        rekey(conn, rules, old, new)?;
        Ok((old, merged_folder(conn, &v.merged)?))
    })
}

/// The derived values of row `id` and of every row under it, for the place `loc` the row is at.
fn rekey(conn: &Connection, rules: PathRules, id: i64, loc: &Location) -> Result<()> {
    let v = values(rules, loc);
    let mid = merged_folder(conn, &v.merged)?;
    let updated = conn
        .prepare_cached(
            "UPDATE folders SET name = ?2, name_key = ?3, path = ?4, path_key = ?5, mid = ?6 WHERE id = ?1",
        )?
        .execute(params![id, v.name, v.name_key, v.path, v.path_key, mid])?;
    expect_rows(updated, 1, format_args!("the values of folder {id}"))?;
    let children: Vec<(i64, Vec<u8>)> = conn
        .prepare_cached("SELECT id, name FROM folders WHERE parent_id = ?1 ORDER BY id")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (child, name) in children {
        rekey(conn, rules, child, &loc.child(&Name::from_raw(&name)))?;
    }
    Ok(())
}

/// The rows of `loc` and of the places above it take the spelling `loc` has, as the walk that found it spells the folder
/// now: a folder's case on disk can change, and the tree shows the disk's. The chain is walked from the volume's root down,
/// so each row's `path` is its parent's (already spelled) and its name: a row whose stored path is another is rekeyed
/// ([`rekey`], which takes the rows below it along). The keys do not change with the spelling (the Windows rules fold
/// case), so every row keeps its id and its merged folder: what [`row_of`] or [`ensure_place`] read of it still holds.
pub(crate) fn respell(conn: &Connection, rules: PathRules, loc: &Location) -> Result<()> {
    for here in chain(loc) {
        if let Some((id, _)) = row_of(conn, rules, &here)? {
            respell_row(conn, rules, id, &here)?;
        }
    }
    Ok(())
}

/// The row of `loc` with the spelling `loc` has: made with its chain if the tree lacks it ([`ensure_place`]), and the rows
/// it has already respelled ([`respell`]). Returns the row's id and its merged folder.
pub(crate) fn ensure_spelled(conn: &Connection, rules: PathRules, loc: &Location) -> Result<(i64, i64)> {
    let row = ensure_place(conn, rules, loc)?;
    respell(conn, rules, loc)?;
    Ok(row)
}

/// The row `id`, of the place `loc`, takes the spelling of `loc` when its own path is another (see [`respell`]).
fn respell_row(conn: &Connection, rules: PathRules, id: i64, loc: &Location) -> Result<()> {
    let stored: Vec<u8> = conn.query_row("SELECT path FROM folders WHERE id = ?1", [id], |r| r.get(0))?;
    if stored == values(rules, loc).path {
        return Ok(());
    }
    rekey(conn, rules, id, loc)
}

/// Links the folder rows a rebuild's copy carried, the rows after id `after`, at most `batch` of them in id order: each
/// row's name and parent, from its own place. The copy gave every row placeholders (`carry_columns`: a volume's root its
/// NULL parent and empty name, any other row itself as its parent, unique to it, until this links it), and the keys step
/// made the path keys and their index, so a row's parent is the row of its parent place, found by its key, and made with
/// its chain when the old layout had no row for that place ([`ensure_place`]). A row made so is linked as it is made, and
/// linking it again when a later page reaches it changes nothing. A row whose stored place does not read under the rules
/// is dropped (the copy carries no link of it: the links are copied after, `rebuild::DEFERRED`). Returns the page's last
/// id, or `None` when no row is after `after`.
pub(crate) fn link_carried_page(conn: &Connection, rules: PathRules, after: i64, batch: i64) -> Result<Option<i64>> {
    let page: Vec<(i64, i64, Vec<u8>)> = conn
        .prepare_cached(
            "SELECT f.id, v.serial, f.path FROM folders f JOIN volumes v ON v.id = f.volume
             WHERE f.id > ?1 ORDER BY f.id LIMIT ?2",
        )?
        .query_map(params![after, batch], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let last = page.last().map(|&(id, _, _)| id);
    for (id, serial, path) in page {
        if path.is_empty() {
            // A volume's root: no parent, and its name is the empty one the copy gave it.
            continue;
        }
        let Some(loc) = rules.parse_location(serial.cast_unsigned(), &path) else {
            tracing::warn!(folder = id, "a carried folder's place doesn't parse under the path rules; not carried");
            let dropped = conn.prepare_cached("DELETE FROM folders WHERE id = ?1")?.execute([id])?;
            expect_rows(dropped, 1, format_args!("the carried folder {id}, whose place doesn't parse"))?;
            continue;
        };
        let v = values(rules, &loc);
        let (parent, _) = ensure_place(conn, rules, &parent_of(&loc))?;
        let linked = conn
            .prepare_cached("UPDATE folders SET parent_id = ?1, name = ?2, name_key = ?3 WHERE id = ?4")?
            .execute(params![parent, v.name, v.name_key, id])?;
        expect_rows(linked, 1, format_args!("the carried folder {id}"))?;
    }
    Ok(last)
}

/// [`link_carried_page`] over every row, in pages of `batch` (the rebuild oracle's whole pass).
#[cfg(test)]
pub(crate) fn link_carried(conn: &Connection, rules: PathRules, batch: i64) -> Result<()> {
    let mut after = 0;
    while let Some(last) = link_carried_page(conn, rules, after, batch)? {
        after = last;
    }
    Ok(())
}

/// The place above `loc` (a place that is not a volume's root).
fn parent_of(loc: &Location) -> Location {
    loc.split_last().map_or_else(|| Location::volume_root(loc.volume()), |(parent, _)| parent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::fixtures::spelled;
    use crate::test_support::{p, rooted};
    use pg_model::ids::FileIdentity;
    use pg_model::rules::PathRules;

    fn directories(c: &crate::Catalog) -> i64 {
        c.conn.query_row("SELECT count(*) FROM directories", [], |r| r.get(0)).unwrap()
    }

    /// A directory that two folders name (a directory listed at two places) is kept by the one that stays: its row goes
    /// with the last folder naming it.
    #[test]
    fn a_directory_goes_with_its_last_folder() {
        let rules = PathRules::Windows;
        let c = rooted(rules);
        let identity = FileIdentity { volume: 1, file_index: 7 };
        let a = ensure_place(&c.conn, rules, &p(rules, r"D:\r\a")).unwrap().0;
        let b = ensure_place(&c.conn, rules, &p(rules, r"D:\r\b")).unwrap().0;
        name_directory(&c.conn, a, identity).unwrap();
        name_directory(&c.conn, b, identity).unwrap();
        assert_eq!(directories(&c), 1, "one directory, named by two folders");
        assert_eq!(c.conn.execute("DELETE FROM folders WHERE id = ?1", [a]).unwrap(), 1);
        assert_eq!(directories(&c), 1, "the other folder still names it");
        assert_eq!(c.conn.execute("DELETE FROM folders WHERE id = ?1", [b]).unwrap(), 1);
        assert_eq!(directories(&c), 0, "its last folder went with it");
    }

    /// A folder that names another directory leaves the first one (`folders_directory_moved`): the first row goes when no
    /// folder names it, and stays while one does.
    #[test]
    fn a_directory_goes_when_its_last_folder_names_another() {
        let rules = PathRules::Windows;
        let c = rooted(rules);
        let first = FileIdentity { volume: 1, file_index: 7 };
        let second = FileIdentity { volume: 1, file_index: 8 };
        let a = ensure_place(&c.conn, rules, &p(rules, r"D:\r\a")).unwrap().0;
        let b = ensure_place(&c.conn, rules, &p(rules, r"D:\r\b")).unwrap().0;
        name_directory(&c.conn, a, first).unwrap();
        name_directory(&c.conn, b, first).unwrap();
        name_directory(&c.conn, a, second).unwrap();
        assert_eq!(directories(&c), 2, "b still names the first directory");
        name_directory(&c.conn, b, second).unwrap();
        assert_eq!(directories(&c), 1, "no folder names the first directory any more");
    }

    /// A folder added beside rows that exist shares their parent and is no parent of them: the rows keep their parent, one row
    /// is added, and no ancestor is made again.
    #[test]
    fn a_folder_added_beside_earlier_rows_shares_their_parent() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let c = rooted(rules);
            let a = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a"))).unwrap().0;
            let root = row_of(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r"))).unwrap().unwrap().0;
            let rows: i64 = c.conn.query_row("SELECT count(*) FROM folders", [], |r| r.get(0)).unwrap();
            let b = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\b"))).unwrap().0;
            let parent = |id: i64| -> i64 {
                c.conn.query_row("SELECT parent_id FROM folders WHERE id = ?1", [id], |r| r.get(0)).unwrap()
            };
            assert_eq!(parent(a), root, "the earlier row keeps its parent");
            assert_eq!(parent(b), root, "the new folder shares that parent");
            let after: i64 = c.conn.query_row("SELECT count(*) FROM folders", [], |r| r.get(0)).unwrap();
            assert_eq!(after, rows + 1, "one row is added and no ancestor is made again");
        }
    }

    /// Enters `place` as a walk of the folder `scan` names would, with the directory `identity` and `holds` as the disk's
    /// answer. Returns the folder's row.
    fn enter_at(
        c: &mut crate::Catalog,
        scan: pg_model::ids::ScanId,
        rules: PathRules,
        place: &str,
        identity: FileIdentity,
        holds: bool,
    ) -> i64 {
        let tx = c.tx().unwrap();
        let mut writer = tx.scan_writer(scan, &p(rules, &spelled(rules, r"D:\r"))).unwrap();
        let folder = writer.enter(&p(rules, &spelled(rules, place)), Some(identity), &mut |_, _| holds).unwrap();
        drop(writer);
        tx.commit().unwrap();
        folder.id.get()
    }

    /// A directory found at another place moves its row, when the place it was at no longer holds it; while that place
    /// still holds it, the found place is a second listing of it, with a row of its own, and both name the one directory.
    #[test]
    fn a_directory_found_at_another_place_moves_only_when_its_old_place_lets_go() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let identity = FileIdentity::new(1, 42);
            let mut moved = rooted(rules);
            let scan = crate::test_support::begin(&mut moved, &p(rules, &spelled(rules, r"D:\r")));
            let old = enter_at(&mut moved, scan, rules, r"D:\r\old", identity, true);
            let again = enter_at(&mut moved, scan, rules, r"D:\r\new", identity, false);
            assert_eq!(again, old, "the old place let go, so its row is the directory's, moved");
            assert_eq!(row_of(&moved.conn, rules, &p(rules, &spelled(rules, r"D:\r\old"))).unwrap(), None);
            assert_eq!(
                row_of(&moved.conn, rules, &p(rules, &spelled(rules, r"D:\r\new"))).unwrap().map(|r| r.0),
                Some(old)
            );

            let mut listed = rooted(rules);
            let scan = crate::test_support::begin(&mut listed, &p(rules, &spelled(rules, r"D:\r")));
            let first = enter_at(&mut listed, scan, rules, r"D:\r\old", identity, true);
            let second = enter_at(&mut listed, scan, rules, r"D:\r\new", identity, true);
            assert_ne!(first, second, "the old place still holds it: the found place is a row of its own");
            assert_eq!(directories(&listed), 1, "both rows name the one directory");
        }
    }

    /// A place under a root another walk holds the lease of is not checked, and counts as still holding the directory
    /// (`leased_by_other`): the directory found at a new place is a row of its own, and the leased place's row stays.
    #[test]
    fn a_directory_found_at_a_place_another_walk_leases_is_not_moved_from_it() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let identity = FileIdentity::new(1, 42);
            let mut c = rooted(rules);
            let scan = crate::test_support::begin(&mut c, &p(rules, &spelled(rules, r"D:\r")));
            let old = enter_at(&mut c, scan, rules, r"D:\r\old", identity, true);
            let other =
                crate::roots::open_walk(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\old")), "another walk");
            assert_ne!(other.unwrap(), scan, "another walk holds its own scan");
            let mut asked = 0;
            let tx = c.tx().unwrap();
            let mut writer = tx.scan_writer(scan, &p(rules, &spelled(rules, r"D:\r"))).unwrap();
            let new = writer
                .enter(&p(rules, &spelled(rules, r"D:\r\new")), Some(identity), &mut |_, _| {
                    asked += 1;
                    false
                })
                .unwrap();
            drop(writer);
            tx.commit().unwrap();
            assert_ne!(new.id.get(), old, "the leased place still counts as holding the directory: a row of its own");
            assert_eq!(asked, 0, "a place under another walk's lease is not asked");
            assert_eq!(
                row_of(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\old"))).unwrap().map(|r| r.0),
                Some(old),
                "the leased place keeps its row"
            );
        }
    }

    /// A place on another volume is not checked, and counts as still holding the directory (`enter`): a directory entered
    /// on another volume (a junction into it, say) is a row of its own, and the place on the first volume is not asked.
    #[test]
    fn a_directory_entered_on_another_volume_is_not_moved_from_a_place_on_the_first() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let identity = FileIdentity::new(1, 42);
            let mut c = rooted(rules);
            let scan = crate::test_support::begin(&mut c, &p(rules, &spelled(rules, r"D:\r")));
            let old = enter_at(&mut c, scan, rules, r"D:\r\old", identity, true);
            let here = p(rules, &spelled(rules, r"D:\r\new"));
            let elsewhere = pg_model::location::Location::new(here.volume() + 1, here.parts().to_vec());
            let mut asked = 0;
            let tx = c.tx().unwrap();
            let mut writer = tx.scan_writer(scan, &p(rules, &spelled(rules, r"D:\r"))).unwrap();
            let new = writer
                .enter(&elsewhere, Some(identity), &mut |_, _| {
                    asked += 1;
                    false
                })
                .unwrap();
            drop(writer);
            tx.commit().unwrap();
            assert_ne!(new.id.get(), old, "the place on the first volume counts as holding the directory");
            assert_eq!(asked, 0, "a place on another volume is not asked");
        }
    }

    /// A folder moves to another place with its row kept: the row takes the new parent and name, and the rows below it
    /// take the paths the new place makes.
    #[test]
    fn a_moved_folder_keeps_its_row_and_the_rows_below_follow() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let c = rooted(rules);
            let a = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a"))).unwrap().0;
            let below = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a\b"))).unwrap().0;
            let (id, _) = move_folder(&c.conn, rules, a, &p(rules, &spelled(rules, r"D:\r\t\m"))).unwrap();
            assert_eq!(id, a);
            assert_eq!(
                row_of(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a"))).unwrap(),
                None,
                "the old place is empty"
            );
            let moved = |text: &str| row_of(&c.conn, rules, &p(rules, &spelled(rules, text))).unwrap().map(|r| r.0);
            assert_eq!(moved(r"D:\r\t\m"), Some(a));
            assert_eq!(moved(r"D:\r\t\m\b"), Some(below), "the row below follows the new place");
        }
    }

    /// A folder cannot move into its own subtree: the move is refused, and nothing is written for it.
    #[test]
    fn a_folder_cannot_move_into_its_own_subtree() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let c = rooted(rules);
            let a = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a"))).unwrap().0;
            let inside = p(rules, &spelled(rules, r"D:\r\a\x"));
            assert!(move_folder(&c.conn, rules, a, &inside).is_err());
            assert_eq!(row_of(&c.conn, rules, &inside).unwrap(), None, "nothing was made for the refused place");
            assert_eq!(row_of(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a"))).unwrap().map(|r| r.0), Some(a));
        }
    }

    /// Merging a folder into another merges their children of one name down the subtree, and moves the others across.
    #[test]
    fn merging_folders_merges_children_of_one_name_down_the_subtree() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let c = rooted(rules);
            let row = |text: &str| row_of(&c.conn, rules, &p(rules, &spelled(rules, text))).unwrap().map(|r| r.0);
            let keep = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\k"))).unwrap().0;
            let kept_x = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\k\x\y"))).unwrap().0;
            let drop = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\d"))).unwrap().0;
            let kept_x_row = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\k\x"))).unwrap().0;
            let dropped_x = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\d\x\z"))).unwrap().0;
            let dropped_w = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\d\w"))).unwrap().0;
            assert_eq!(merge_folder(&c.conn, rules, keep, drop).unwrap(), 0, "no file is in either folder");
            assert_eq!(row(r"D:\r\d"), None, "the dropped row is gone");
            assert_eq!(row(r"D:\r\d\x"), None, "the dropped child of one name is gone with its row");
            assert_eq!(row(r"D:\r\k\w"), Some(dropped_w), "a child only the dropped row had moves across");
            assert_eq!(row(r"D:\r\k\x"), Some(kept_x_row), "the children of one name are one row: the kept one");
            assert_eq!(row(r"D:\r\k\x\z"), Some(dropped_x), "the dropped child's child moves under the kept child");
            assert_eq!(row(r"D:\r\k\x\y"), Some(kept_x), "the kept child's own child stays");
        }
    }

    /// A folder added above rows that already exist takes them as its children: the ancestors are found, not made again.
    #[test]
    fn a_folder_added_above_earlier_rows_is_their_parent() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let c = rooted(rules);
            let deep = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a\b"))).unwrap().0;
            let a = row_of(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a"))).unwrap().unwrap().0;
            let rows: i64 = c.conn.query_row("SELECT count(*) FROM folders", [], |r| r.get(0)).unwrap();
            let above = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a"))).unwrap().0;
            assert_eq!(above, a, "the existing row is found");
            let parent: i64 =
                c.conn.query_row("SELECT parent_id FROM folders WHERE id = ?1", [deep], |r| r.get(0)).unwrap();
            assert_eq!(parent, a, "the row below keeps its parent");
            assert_eq!(c.conn.query_row::<i64, _, _>("SELECT count(*) FROM folders", [], |r| r.get(0)).unwrap(), rows);
        }
    }

    /// Pruning a folder takes the rows above it while nothing needs them: a row with a sibling stays, and a root's row
    /// stays (the library names it).
    #[test]
    fn pruning_a_folder_takes_only_the_rows_above_it_that_nothing_needs() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let c = rooted(rules);
            let row = |text: &str| row_of(&c.conn, rules, &p(rules, &spelled(rules, text))).unwrap().map(|r| r.0);
            let deep = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a\b"))).unwrap().0;
            let sibling = ensure_place(&c.conn, rules, &p(rules, &spelled(rules, r"D:\r\a\c"))).unwrap().0;
            prune_chain(&c.conn, deep).unwrap();
            assert_eq!(row(r"D:\r\a\b"), None);
            assert!(row(r"D:\r\a").is_some(), "the parent stays while its sibling needs it");
            prune_chain(&c.conn, sibling).unwrap();
            assert_eq!((row(r"D:\r\a\c"), row(r"D:\r\a")), (None, None), "the sibling and its parent go");
            assert!(row(r"D:\r").is_some(), "the library's folder is named by its root");
        }
    }

    /// A folder whose case changes on disk takes the walk's spelling, with the rows below it (their stored paths hold the
    /// spelling above): the keys do not change, so the rows stay the same rows.
    #[test]
    fn a_folder_takes_the_spelling_the_walk_sees() {
        let rules = PathRules::Windows;
        let c = rooted(rules);
        let lower = ensure_place(&c.conn, rules, &p(rules, r"D:\r\a\b")).unwrap();
        let key_before: Vec<u8> =
            c.conn.query_row("SELECT path_key FROM folders WHERE id = ?1", [lower.0], |r| r.get(0)).unwrap();
        let row = ensure_place(&c.conn, rules, &p(rules, r"D:\r\a")).unwrap();
        assert_eq!(ensure_spelled(&c.conn, rules, &p(rules, r"D:\R\A")).unwrap(), row, "the same row");
        assert_eq!(
            row_of(&c.conn, rules, &p(rules, r"D:\r\a")).unwrap(),
            Some(row),
            "the row keeps its id and its merged folder"
        );
        let stored = |id: i64| -> (Vec<u8>, Vec<u8>) {
            c.conn
                .query_row("SELECT name, path FROM folders WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
        };
        let r = row_of(&c.conn, rules, &p(rules, r"D:\R")).unwrap().unwrap().0;
        assert_eq!(stored(r), (b"R".to_vec(), b"R".to_vec()), "the places above it take the spelling too");
        let a = row_of(&c.conn, rules, &p(rules, r"D:\R\A")).unwrap().unwrap().0;
        assert_eq!(stored(a), (b"A".to_vec(), b"R\\A".to_vec()));
        let (name, path) = stored(lower.0);
        assert_eq!((name, path), (b"b".to_vec(), b"R\\A\\b".to_vec()), "the rows below it follow");
        let key_after: Vec<u8> =
            c.conn.query_row("SELECT path_key FROM folders WHERE id = ?1", [lower.0], |r| r.get(0)).unwrap();
        assert_eq!(key_before, key_after, "the key is the same under the Windows rules");
    }
}
