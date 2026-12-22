//! The catalog file's locks and open holds, the path rules it was made under, and the version marks that
//! `Catalog::prepare` checks and sets. The rebuild is `rebuild`'s, the work lists `work`'s. Uses `types`, `error`,
//! `progress` (the free space check), `transaction` and `ledger` (the failures' relisting); its SQL macros are from `sql`.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Transaction};

use pg_model::bytes::ByteUnits;
use pg_model::num::count_u64;
use pg_model::rules::PathRules;
use pg_platform::volume::Space;
use pg_span::Counts;

use crate::core::Catalog;
use crate::error::{Error, Result};
use crate::interrupt::interruptible;
use crate::progress::FreeSpace;
use crate::transaction::{checkpoint_truncate, write_transaction};
use crate::types::{SWEEP_BATCH, Versions, rules_name};
#[cfg(test)]
use crate::types::{TAKEN_ZONE_QUERY, key_version_text};
#[cfg(test)]
use pg_model::media::Ext;
use pg_model::progress::{PreparePhase, PrepareWatch};

/// Why the paths of the catalog on `conn` don't read as paths under `rules` (`meta.path_rules`): they were stored under
/// other rules, or before the rules were recorded. `None` when they were stored under these. Opening refuses such a
/// catalog ([`check_rules`]); a rebuild carries none of its rows (`rebuild::rebuild`).
pub(crate) fn rules_mismatch(conn: &Connection, rules: PathRules) -> rusqlite::Result<Option<String>> {
    let found: Option<String> =
        conn.query_row("SELECT value FROM meta WHERE key = 'path_rules'", [], |r| r.get(0)).optional()?;
    Ok(match found.as_deref() {
        Some(name) if name == rules_name(rules) => None,
        Some(name) => Some(format!("made with the {name} path rules")),
        None => Some("made before its path rules were recorded".to_string()),
    })
}

/// Refuse a catalog whose paths were stored under other rules than these ([`rules_mismatch`]): its bytes don't read as
/// paths under these. `Catalog::prepare` has already made sure the schema is this build's,
/// which includes the rules row, so a missing row can only be refused here, as a file this build can't read.
pub(crate) fn check_rules(conn: &Connection, path: &Path, rules: PathRules) -> Result<()> {
    match rules_mismatch(conn, rules)? {
        None => Ok(()),
        Some(detail) => Err(Error::Refused {
            path: path.display().to_string(),
            reason: Box::new(pg_model::refusal::CatalogRefusal::PathRules { detail, wanted: rules_name(rules) }),
        }),
    }
}

/// The lock `Catalog::prepare` holds on the catalog (`pg_dbfile::Lock`): two processes preparing one catalog do it one
/// after the other, and the second finds the first's catalog current, since it judges the file only once it holds the lock.
/// It waits however long the first takes, says so to `watch` ([`PreparePhase::Wait`]), and is stopped by it. It is not
/// taken for `:memory:`.
pub(crate) fn take_lock(path: &Path, watch: &dyn PrepareWatch) -> Result<pg_dbfile::Lock> {
    let mut waited = false;
    let taken = pg_dbfile::Lock::take_while(path, || {
        if !std::mem::replace(&mut waited, true) {
            watch.phase(PreparePhase::Wait);
        }
        !watch.stopped()
    });
    if waited && matches!(taken, Ok(Some(_))) {
        watch.phase(PreparePhase::Check);
    }
    match taken {
        Ok(Some(lock)) => Ok(lock),
        Ok(None) => Err(Error::Cancelled),
        // The lock file is made beside the catalog, so a folder that can't be written refuses it by name.
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(refuse_read_only(path)),
        Err(e) => Err(Error::step(format!("catalog {}: its lock file", path.display()), e)),
    }
}

/// The refusal of a catalog that can't be written (its folder or file is read-only, or permission is denied). Nothing has
/// been changed.
pub(crate) fn refuse_read_only(path: &Path) -> Error {
    Error::Refused { path: path.display().to_string(), reason: Box::new(pg_model::refusal::CatalogRefusal::ReadOnly) }
}

/// The exclusive hold on the catalog file (`pg_dbfile::Live`), when no other process or connection holds it. It doesn't
/// wait: `None` is the answer when one does.
pub(crate) fn try_exclusive(path: &Path) -> Result<Option<pg_dbfile::Live>> {
    pg_dbfile::Live::exclusive(path).map_err(|e| Error::step(format!("catalog {}: its open marker", path.display()), e))
}

/// The refusal of a change to a catalog that another program or connection has open. Nothing has been moved.
pub(crate) fn in_use(path: &Path) -> Error {
    Error::Refused { path: path.display().to_string(), reason: Box::new(pg_model::refusal::CatalogRefusal::InUse) }
}

/// The shared hold a catalog keeps while it is open (`pg_dbfile::Live`). It waits a bounded time for a change in progress
/// to finish, and fails if that change does not finish in time.
pub(crate) fn take_shared(path: &Path) -> Result<pg_dbfile::Live> {
    pg_dbfile::Live::shared(path)
        .map_err(|e| Error::step(format!("catalog {}: its open marker", path.display()), e))?
        .ok_or_else(|| Error::Held { path: path.display().to_string(), what: "another program is changing it" })
}

/// Which way an integer mark moved, against this build's: `Raised` when the catalog's mark is older (or missing), `Same`
/// when it is this build's. A newer mark is refused before any mark is set ([`newer_mark`], by `prepare`), so none is
/// set back here: a newer one seen by [`direction`] is `Same`, and nothing is written for it.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkChange {
    Same,
    Raised,
}

/// The direction of a stored integer mark (`None`: not there) against `current`.
#[cfg(test)]
fn direction(stored: Option<i64>, current: i64) -> MarkChange {
    match stored {
        Some(stored) if stored >= current => MarkChange::Same,
        _ => MarkChange::Raised,
    }
}

/// An integer mark of the catalog that is above this build's: a later build made or changed the file. `prepare` refuses
/// such a catalog, as it refuses a newer schema, before anything is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NewerMark {
    /// The `meta` key of the mark.
    pub(crate) name: &'static str,
    /// The stored value, and this build's.
    pub(crate) found: i64,
    pub(crate) current: i64,
}

/// The first of the integer marks (`meta`) that is above this build's `versions`, if any. A mark that is not there, or a
/// file that the marks cannot be read from, has none.
pub(crate) fn newer_mark(conn: &Connection, versions: Versions) -> Option<NewerMark> {
    let marks = [
        ("import_version", versions.import),
        ("borders_version", versions.borders),
        ("pairing_version", versions.pairing),
        ("thumbs_version", versions.thumbs),
    ];
    marks.into_iter().find_map(|(name, current)| {
        let found: i64 =
            conn.query_row("SELECT value FROM meta WHERE key = ?1", [name], |r| r.get(0)).optional().ok().flatten()?;
        (found > current).then_some(NewerMark { name, found, current })
    })
}

/// The stored value of the `meta` row `key`, or `None` when there is no row for it.
#[cfg(test)]
fn stored_mark<T: rusqlite::types::FromSql>(conn: &Connection, key: &str) -> Result<Option<T>> {
    match conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)) {
        Ok(value) => Ok(Some(value)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Write the `meta` row `key` as `value`, made when there is none.
#[cfg(test)]
fn write_mark<T: rusqlite::ToSql>(conn: &Connection, key: &str, value: &T) -> Result<()> {
    let written = conn.execute(
        "INSERT INTO meta(key, value) VALUES (?2, ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![value, key],
    )?;
    crate::error::one_row(written, "a meta mark")
}

/// Set the integer mark `key` to `current` and, when it moved, make the rows follow it: `recompute` runs in the same
/// transaction. Checked before and again inside one immediate write transaction, as [`set_mark`] is.
#[cfg(test)]
fn set_mark_i64(
    conn: &Connection,
    key: &str,
    current: i64,
    recompute: impl FnOnce(&Transaction) -> Result<()>,
) -> Result<MarkChange> {
    let first = direction(stored_mark(conn, key)?, current);
    if first == MarkChange::Same {
        return Ok(first);
    }
    let tx = write_transaction(conn)?;
    let change = direction(stored_mark(&tx, key)?, current);
    if change != MarkChange::Same {
        write_mark(&tx, key, &current)?;
        recompute(&tx)?;
    }
    tx.commit()?;
    Ok(change)
}

/// Make `files.pending` mean this build's IMPORT_VERSION: when the catalog's `meta.import_version` is older (a new
/// catalog, or a build that analyzes differently), every file's is computed again, and every file's `seq` moves on, so
/// the thumbnail pass looks at all of them once. A newer one is refused before this runs ([`newer_mark`]). Checked and
/// set in one write transaction.
#[cfg(test)]
pub(crate) fn set_import_version(conn: &Connection, current: i64) -> Result<MarkChange> {
    set_mark_i64(conn, "import_version", current, |tx| {
        Ok(tx.execute_batch(concat!(
            "UPDATE files SET pending = ",
            stale!(),
            "; ",
            next_seq!(),
            "; UPDATE files SET seq = ",
            seq!(),
            ";"
        ))?)
    })
}

/// Set the mark `key` of `meta` to `current`, and when it was another, make the rows follow it (`recompute`): checked
/// before and again inside one immediate write transaction, so two processes opening the catalog at once do it once.
#[cfg(test)]
fn set_mark<T>(
    conn: &Connection,
    key: &str,
    current: &T,
    recompute: impl FnOnce(&Transaction) -> Result<()>,
) -> Result<()>
where
    T: rusqlite::types::FromSql + rusqlite::ToSql + PartialEq,
{
    // A mark that is not there (a catalog from before it existed) is another value: it is set, and the rows follow.
    if stored_mark::<T>(conn, key)?.as_ref() == Some(current) {
        return Ok(());
    }
    let tx = write_transaction(conn)?;
    if stored_mark::<T>(&tx, key)?.as_ref() != Some(current) {
        write_mark(&tx, key, current)?;
        recompute(&tx)?;
    }
    Ok(tx.commit()?)
}

/// The value of the `meta` row `key`, or `None` when it is not there (or the table is not readable).
pub(crate) fn meta_text(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).ok()
}

/// Advances the run (`meta.run`, D11) by one. Called once per start that prepares the catalog (`open::prepare`, after the
/// version marks), never by a plain open: the unreadable marks of an earlier run stop counting when the run moves on, and
/// a rebuild carries the number, so the next prepare advances it once more. Nothing else is written. The row is the v5
/// migration's seed: a catalog below v5 has none, and this advances nothing there, rather than adding a row its layout
/// does not have (which would make the file differ from its own version's layout).
///
/// It is also the commit a list's pool needs (GRID_LOAD_PLAN LD23): a log with no commit since the file was opened has no
/// state SQLite can name for other connections to read at (`ListPool`), and a clean close leaves the log empty. The keeper
/// that made it stays open as long as the app, so the log keeps one.
pub(crate) fn begin_run(conn: &Connection) -> Result<()> {
    conn.execute_batch("UPDATE meta SET value = value + 1 WHERE key = 'run';")?;
    Ok(())
}

impl crate::core::Catalog {
    /// The run the catalog is in (`meta.run`): the unreadable marks of this run count, and an earlier run's do not
    /// (`root_sets`' marks are read only when their run is this one).
    pub fn run(&self) -> crate::error::Result<i64> {
        Ok(self.conn.query_row("SELECT value FROM meta WHERE key = 'run'", [], |r| r.get(0))?)
    }

    /// The disks whose lanes the user paused (D-L27), by the disk identity the platform crate names them with, as stored.
    pub fn paused_disks(&self) -> crate::error::Result<Vec<String>> {
        let mut stmt = self.conn.prepare_cached("SELECT disk FROM paused_disks ORDER BY disk")?;
        let disks = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(disks)
    }

    /// Pauses (`paused`) or resumes the lanes of `disk` (D-L27). Resuming a disk that is not paused changes nothing.
    pub fn set_disk_paused(&mut self, disk: &str, paused: bool) -> crate::error::Result<()> {
        // Zero rows is normal here (pausing a paused disk, resuming one that is not paused): the count is logged.
        let changed = if paused {
            self.conn.execute("INSERT OR IGNORE INTO paused_disks(disk) VALUES (?1)", [disk])?
        } else {
            self.conn.execute("DELETE FROM paused_disks WHERE disk = ?1", [disk])?
        };
        tracing::debug!(disk, paused, changed, "the disk's pause is set");
        Ok(())
    }
}

/// The placeholder a row's key holds while [`recompute_keys`] moves the keys of the rows that change: unique to the row
/// (its id, in a namespace of its own), so no two rows hold it at once and the unique key can't be violated mid-pass.
#[cfg(test)]
fn placeholder(namespace: u8, id: i64) -> Vec<u8> {
    std::iter::once(namespace).chain(id.to_be_bytes()).collect()
}

/// The folders' keys follow this build's key algorithm, in full, in the caller's transaction: the Upgrade's keys step run to
/// its end, paged (`upgrade::recompute_keys_all`). The rebuild's copy did this before it made its folders ahead of the
/// links (`rebuild::folders`); its oracle still does. The name index is the caller's to rebuild.
#[cfg(test)]
pub(crate) fn recompute_keys(tx: &Transaction<'_>, rules: PathRules) -> Result<()> {
    crate::upgrade::recompute_keys_all(tx, rules)
}

/// The whole-table recompute of the keys, as it was (the oracle of the Upgrade's keys step, and of [`recompute_keys`]).
/// Make the stored keys of the folders, the merged folders and the folder ledger follow this build's key algorithm (the
/// `key_version` mark changed, or a carried catalog's rows are made): each folder's `path_key` and merged key from its
/// path, then folders that now share a `path_key` merged ([`merge_folder`]: the lowest id is kept), each folder moved to
/// the merged folder of its key (made when there is none; its files follow, `ON UPDATE CASCADE`), the merged folders no
/// folder has deleted, and the folder ledger's keys likewise (a folder's failure is one row, the lowest id kept). Only
/// the rows whose key changed are written. A row whose path doesn't parse under the catalog's rules keeps its keys,
/// which is logged, not an error. The links hold no key: their name index (`links_mn`, on the name key's function) is
/// rebuilt by the caller that changed the algorithm ([`set_key_version`]).
///
/// Paths stored outside the folder rows are not re-keyed: a queued write's temp file (`file_writes.temp`), the paths in
/// a notice's JSON (`notices.data`), and the `folder` column of the `thumb_sources` view, which names the survivor's
/// spelling for a merged folder's files. Nothing looks a folder up by one of them: a link's folder is its `folder_id`.
#[cfg(test)]
pub(crate) fn recompute_keys_oracle(tx: &Transaction<'_>, rules: PathRules) -> Result<()> {
    // Each folder's keys from its own stored path, in id order: the placeholders first (a row whose key changes gets a
    // placeholder for its path key and for its name key, so no row holds a key another row is about to take), then the
    // finals, where a folder that now shares a path key with a lower one is merged into it (`tree::merge_folder`).
    // (id, volume serial, stored path, stored path key, stored name key)
    type StoredFolder = (i64, i64, Vec<u8>, Vec<u8>, Vec<u8>);
    let folders: Vec<StoredFolder> = tx
        .prepare(
            "SELECT fo.id, v.serial, fo.path, fo.path_key, fo.name_key FROM folders fo
               JOIN volumes v ON v.id = fo.volume ORDER BY fo.id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut places = Vec::with_capacity(folders.len());
    for (id, serial, path, stored_key, stored_name) in folders {
        pg_span::tick();
        // A place that doesn't parse under the rules keeps its keys (logged, not an error).
        let Some(location) = rules.parse_location(serial.cast_unsigned(), &path) else {
            tracing::warn!(folder = id, "a folder's path doesn't parse under the path rules; its keys are kept");
            continue;
        };
        let name_key = location.parts().last().map_or_else(Vec::new, |name| rules.name_key(name));
        places.push((id, location, stored_key, stored_name, name_key));
    }
    for (id, location, stored_key, stored_name, name_key) in &places {
        pg_span::tick();
        let key = rules.location_key(location);
        if key != *stored_key {
            let set = tx.execute(
                "UPDATE folders SET path_key = ?1 WHERE id = ?2",
                rusqlite::params![placeholder(0xFE, *id), id],
            )?;
            crate::error::one_row(set, "a folder's path key")?;
        }
        if *name_key != *stored_name {
            let set = tx.execute(
                "UPDATE folders SET name_key = ?1 WHERE id = ?2",
                rusqlite::params![placeholder(0xFD, *id), id],
            )?;
            crate::error::one_row(set, "a folder's name key")?;
        }
    }
    for (id, location, _, _, name_key) in &places {
        pg_span::tick();
        let key = rules.location_key(location);
        let holder: Option<i64> = tx
            .query_row("SELECT id FROM folders WHERE path_key = ?1 AND id <> ?2", rusqlite::params![key, id], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(holder) = holder {
            let (keep, drop) = if holder < *id { (holder, *id) } else { (*id, holder) };
            let links = crate::tree::merge_folder(tx, rules, keep, drop)?;
            tracing::warn!(folder = drop, kept = keep, links, "the same folder under another case; merged into it");
            if drop == *id {
                continue;
            }
        }
        let mid = crate::tree::merged_folder(tx, &rules.folder_key(location.parts()))?;
        let set = tx.execute(
            "UPDATE folders SET path_key = ?1, name_key = ?2, mid = ?3 WHERE id = ?4",
            rusqlite::params![key, name_key, mid, id],
        )?;
        crate::error::one_row(set, "a folder's keys and merged id")?;
        // A folder with no links, or whose links are already on its merged id, moves none: zero is normal here.
        let moved =
            tx.execute("UPDATE links SET mid = ?1 WHERE folder_id = ?2 AND mid <> ?1", rusqlite::params![mid, id])?;
        tracing::debug!(folder = id, links = moved, "the folder's links follow its merged id");
    }
    // The merged folders no folder is in any more: a key of the old algorithm, or a merged folder's last folder merged.
    tx.execute_batch("DELETE FROM mfolders WHERE id NOT IN (SELECT mid FROM folders);")?;
    Ok(())
}

/// Set the catalog's `key_version` mark to this build's, and recompute the keys when it was another ([`recompute_keys`]),
/// with the name index (`links_mn`): its entries are the name key function's values, which the algorithm changed, so it
/// is rebuilt from the rows by this build's function (on the connection's registration, `schema::register`).
#[cfg(test)]
#[expect(dead_code, reason = "the key_version mark's writer (CATALOG_SIZE_PLAN); no caller yet, see the ledger")]
pub(crate) fn set_key_version(conn: &Connection, rules: PathRules) -> Result<()> {
    set_mark(conn, "key_version", &key_version_text(), |tx| {
        recompute_keys_oracle(tx, rules)?;
        Ok(tx.execute_batch("REINDEX links_mn")?)
    })
}

/// The free space a migration that keeps a copy needs, in multiples of the catalog file's size: the copy aside
/// (`rebuild::back_up`) and the migration's WAL, which rewrites at most every page once (it is checkpointed after the
/// commit, before a `VACUUM`).
const MIGRATION_ROOM: u64 = 2;
/// The free bytes a migration that keeps no copy needs (`schema::Migration::keeps_copy`), whatever the catalog's size: the
/// pages of its new objects and of the schema's own table, in the WAL and then in the file. The objects are empty but for
/// version 7's `folder_roots`, one row of two ids for each folder (about 12 bytes): the room is a round number that holds it
/// twice over for 10 million folders.
pub(crate) const ADDITIVE_ROOM: u64 = 256 * u64::MIB;
/// The free space a `VACUUM` needs on the catalog's volume, in multiples of the file's size: it writes the whole new file
/// through the WAL.
const VACUUM_ROOM: u64 = 1;
/// The free space a `VACUUM` needs on the temporary files' volume, in the same multiples: it first makes the new file as a
/// temporary one. With both on one volume the two needs add up.
const VACUUM_TEMP_ROOM: u64 = 1;

/// Whether `free` bytes leave room for `times` the catalog file's `len`. An unknown size or free space (`None`) goes
/// ahead, as a write that then fails fails as any other does: a size that can't be read is not a file of zero bytes.
fn has_room(len: Option<u64>, free: Option<u64>, times: u64) -> bool {
    match (len, free) {
        (Some(len), Some(free)) => free >= len.saturating_mul(times),
        _ => true,
    }
}

/// Whether a `VACUUM` of a catalog of `len` bytes has room: `catalog` and `temp` are the space of the volumes of the
/// catalog and of the temporary files. Two volumes of one size are taken for one, whose needs add up: at worst a little
/// more is asked for than each of the two needs, never less.
fn vacuum_has_room(len: Option<u64>, catalog: Option<Space>, temp: Option<Space>) -> bool {
    if let (Some(catalog), Some(temp)) = (catalog, temp)
        && catalog.total == temp.total
    {
        return has_room(len, Some(catalog.free.min(temp.free)), VACUUM_ROOM + VACUUM_TEMP_ROOM);
    }
    has_room(len, catalog.map(|s| s.free), VACUUM_ROOM) && has_room(len, temp.map(|s| s.free), VACUUM_TEMP_ROOM)
}

/// The folder of SQLite's temporary files, when its volume is another than that of the catalog at `path` (told apart as
/// [`vacuum_has_room`] does). `None` when the two can't be read.
pub(crate) fn temp_on_another_volume(path: &Path) -> Option<std::path::PathBuf> {
    let temp = pg_platform::sqlite::temp_folder();
    let (catalog, other) = (pg_platform::volume::space(folder_of(path))?, pg_platform::volume::space(&temp)?);
    (catalog.total != other.total).then_some(temp)
}

/// The folder whose volume holds the catalog file at `path`.
fn folder_of(path: &Path) -> &Path {
    path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."))
}

/// The catalog file's size (`None` when its metadata can't be read).
fn file_len(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|m| m.len())
}

/// The free bytes of the volume holding the catalog file at `path` (`None` when they can't be read).
fn volume_free(path: &Path) -> Option<u64> {
    pg_platform::volume::space(folder_of(path)).map(|s| s.free)
}

/// Refuse a migration of the catalog at `path` when its volume has no room for it: [`MIGRATION_ROOM`] for one that keeps
/// a copy of the catalog (`keeps_copy`), else [`ADDITIVE_ROOM`]. Asked before anything is written, so the catalog is left
/// as it is, and the error says how much is needed and where. A size or a free space that can't be read goes ahead
/// ([`has_room`]). `free_space`, when given, reports the volume's free bytes in its place (a test's room).
pub(crate) fn ensure_room_to_migrate(path: &Path, keeps_copy: bool, free_space: Option<&FreeSpace<'_>>) -> Result<()> {
    let needed =
        if keeps_copy { file_len(path).map(|len| len.saturating_mul(MIGRATION_ROOM)) } else { Some(ADDITIVE_ROOM) };
    let free = match free_space {
        None => volume_free(path),
        Some(space) => space(folder_of(path)),
    };
    let (Some(needed), Some(free)) = (needed, free) else { return Ok(()) };
    if free >= needed {
        return Ok(());
    }
    let mb = |bytes: u64| bytes.div_ceil(1_000_000);
    Err(Error::MigrationRoom { path: path.display().to_string(), needed: mb(needed), free: mb(free) })
}

/// What the warnings of a `VACUUM` that didn't run say about its retry.
const RETRY_AT_START: &str = "it is tried again at the next start";

/// The `VACUUM` left owed (`meta.vacuum_owed`, set when a file is made without incremental auto-vacuum: a rebuild owes
/// none, since it makes its file with it), after its commit: the WAL is merged first, the file is rewritten without its
/// free pages, and the WAL is merged again, then the mark is cleared. Not run without room for it ([`vacuum_has_room`]),
/// and a `VACUUM` that fails (busy, the disk filled) fails nothing: the catalog is whole either way, so it is logged and
/// the mark kept, for the next start. `path` is `None` for an in-memory catalog. The checkpoints and the `VACUUM` are
/// reported to `watch` as they start. A stop interrupts the `VACUUM` in its first half, while it makes the temporary file
/// (the copy back into the catalog runs to its end), is returned, and leaves the mark.
pub(crate) fn vacuum_if_owed(
    conn: &Connection,
    path: Option<&Path>,
    exclusive: bool,
    watch: &dyn PrepareWatch,
) -> Result<()> {
    let owed: i64 = conn.query_row("SELECT value FROM meta WHERE key = 'vacuum_owed'", [], |r| r.get(0))?;
    if owed == 0 {
        return Ok(());
    }
    // Without the exclusive hold the mark stays, for the start that has it: the `VACUUM` writes the whole file.
    if !exclusive {
        return Ok(());
    }
    if let Some(path) = path
        && !vacuum_has_room(
            file_len(path),
            pg_platform::volume::space(folder_of(path)),
            pg_platform::volume::space(&pg_platform::sqlite::temp_folder()),
        )
    {
        tracing::warn!(path = %path.display(), "no room to compact it after its migration; {RETRY_AT_START}");
        return Ok(());
    }
    // Incremental auto-vacuum: set first, a `VACUUM` is what makes it take effect on a file that has pages.
    let compacted = (|| -> Result<()> {
        conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")?;
        watch.phase(PreparePhase::Checkpoint);
        checkpoint_truncate(conn)?;
        watch.phase(PreparePhase::Vacuum);
        pg_span::note("VACUUM after the migration");
        {
            // The whole file is written by it, which the progress handler does not step through: named for the watchdog.
            let _statement = pg_span::in_statement("VACUUM");
            interruptible(conn, &|| watch.stopped(), || Ok(conn.execute_batch("VACUUM;")?))?;
        }
        watch.phase(PreparePhase::Checkpoint);
        checkpoint_truncate(conn)
    })();
    match compacted {
        Err(e) if e.is_stop() && watch.stopped() => Err(e),
        Ok(()) => {
            // The mark read above is the one row this clears.
            let cleared = conn.execute("UPDATE meta SET value = 0 WHERE key = 'vacuum_owed'", [])?;
            crate::error::one_row(cleared, "the vacuum mark")?;
            Ok(())
        }
        Err(e) => {
            let name = path.map_or_else(|| ":memory:".to_string(), |p| p.display().to_string());
            let detail = format!("{e:#}");
            tracing::warn!(catalog = %name, error = %detail, "compacting it after its migration failed; {RETRY_AT_START}");
            Ok(())
        }
    }
}

/// Mark missing the present files whose extension this build doesn't hold (`media::Ext::of`; a build that held more
/// recorded them). The scan records only the extensions it holds, so they never come back, and
/// every read of the catalog (the grid, an entry, the tree, the facets, the status) leaves them out as it leaves out
/// any missing file, where one such row would fail the grid's list. A queued write on one is dropped as any write on
/// a missing file is. At `Catalog::prepare`, and only when `meta.held_exts` is another build's set: like
/// [`set_import_version`], one [`set_mark`], so a start of the same build reads no file. A scan's writes stamp the set
/// of the build that made them ([`stamp_held_exts`]), so the rows a build with more extensions records after this one
/// started are looked at again at this build's next start.
#[cfg(test)]
pub(crate) fn mark_unheld_missing(conn: &Connection) -> Result<()> {
    set_mark(conn, "held_exts", &pg_model::media::held_exts(), |tx| {
        // The codes stored (`Ext::code`): a later build's table is this one's with more after it, so a code past this
        // build's is an extension it doesn't hold.
        let exts: Vec<i64> = tx
            .prepare("SELECT DISTINCT ext FROM links WHERE missing = 0")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut mark = tx.prepare("UPDATE links SET missing = 1 WHERE ext = ?1 AND missing = 0")?;
        let mut marked = 0;
        for ext in exts.iter().filter(|&&ext| Ext::from_code(ext).is_none()) {
            marked += mark.execute([ext])?;
        }
        tracing::debug!(marked, "the links of the extensions this build doesn't hold are marked missing");
        Ok(())
    })
}

/// Stamp `meta.held_exts` with this build's set, in the transaction of a write that records or revives files (the
/// scan's [`crate::writers::ScanWriter`], the pairing after a scan): the rows it writes are of the extensions this build holds,
/// so a build that holds fewer looks for them at its next start (`mark_unheld_missing`). Writes nothing when the set
/// is this build's already.
pub(crate) fn stamp_held_exts(tx: &Connection) -> Result<()> {
    // Zero rows when the set is this build's already: the normal case for every write after the first.
    let stamped = tx
        .prepare_cached("UPDATE meta SET value = ?1 WHERE key = 'held_exts' AND value IS NOT ?1")?
        .execute([pg_model::media::held_exts()])?;
    tracing::debug!(stamped, "the held extensions are stamped");
    Ok(())
}

/// Make `files.borders_due` mean this build's detector: when the catalog's `meta.borders_version` is another, every file
/// whose analysis can have borders is due. Like [`set_import_version`], one [`set_mark`].
#[cfg(test)]
pub(crate) fn set_borders_version(conn: &Connection, current: i64) -> Result<MarkChange> {
    // A change recomputes: a borders detection of another version is not this build's (a newer one is refused before this).
    set_mark_i64(conn, "borders_version", current, |tx| {
        tx.execute_batch(concat!(
            "UPDATE files SET borders_due = coalesce((SELECT 1 FROM analysis WHERE file_id = files.id AND ",
            has_borders!(),
            "), 0)"
        ))?;
        // Every file is looked at again by the new detector: what the old one failed on is not known to fail.
        tx.execute_batch("DELETE FROM file_failures WHERE pass = 'borders';")?;
        Ok(())
    })
}

/// Make the pairs this build's: when the catalog's `meta.pairing_version` is another, every eligible analysis is due again
/// (the pairing pass makes all of them) and the pairs go, with the changes stamped so the views read them again. A newer
/// one is refused before this runs ([`newer_mark`]).
#[cfg(test)]
pub(crate) fn set_pairing_version(conn: &Connection, current: i64) -> Result<MarkChange> {
    set_mark_i64(conn, "pairing_version", current, |tx| owe_pairs_again(tx).map(|_| ()))
}

/// Every eligible analysis (orientation hashes and a reliable quality) owes its pairs again, and the pairs go, with the
/// change stamped so the views read them again. Returns how many analyses owe their pairs now. The pairing version's
/// change makes it (`set_pairing_version`), and `Catalog::pairs_again` does too.
pub(crate) fn owe_pairs_again(tx: &Transaction) -> Result<u64> {
    // Only the rows not owed already are written: an analysis that owes its pairs keeps its row.
    let newly = tx.execute(
        "INSERT OR IGNORE INTO pairs_owed(file_id)
         SELECT file_id FROM analysis WHERE pdq_dihedral IS NOT NULL AND pdq_quality >= ?1",
        [pg_model::pdq::MIN_QUALITY],
    )?;
    tracing::debug!(newly, "analyses newly owe their pairs");
    tx.execute_batch("DELETE FROM pdq_pairs;")?;
    tx.execute_batch(next_seq!())?;
    Ok(tx.query_row("SELECT count(*) FROM pairs_owed", [], |r| r.get(0))?)
}

/// Make the thumbnails' failure ledger this build's: when the catalog's `meta.thumbs_version` is another
/// (`pg_model::versions::THUMBS_VERSION`, a decoder that may take what the old one failed on), the files whose thumbnail panicked
/// are listed again for the pass (the others are, by the pass's own rule), and the rows go: the next pass records what
/// still fails. The cache's checkpoint holds the panicked files back too, and keeps a mark of its own
/// (`pg_thumbcache::ThumbCache::open`). Like [`set_import_version`], one [`set_mark`]. `relist` does the listing: the
/// caller passes `ledger::failure::relist_thumbs_panics`, so this module does not depend on the ledger.
#[cfg(test)]
pub(crate) fn set_thumbs_version(
    conn: &Connection,
    current: i64,
    relist: impl FnOnce(&Transaction) -> Result<()>,
) -> Result<MarkChange> {
    set_mark_i64(conn, "thumbs_version", current, relist)
}

/// Make `analysis.taken` follow this system's zone: when `meta.taken_zone` is another fingerprint (the zone changed,
/// or the catalog was made under another), every UTC-sourced `taken` is computed again from its `taken_utc` instant.
/// Like [`set_import_version`], one [`set_mark`]. The stored instants are what make this possible: the wall
/// clock alone would lose the instant of a repeated hour.
#[cfg(test)]
pub(crate) fn set_taken_zone(conn: &Connection) -> Result<()> {
    let current: String = conn.query_row(TAKEN_ZONE_QUERY, [], |r| r.get(0))?;
    set_mark(conn, "taken_zone", &current, |tx| {
        Ok(tx.execute_batch(
            "UPDATE analysis SET taken = unixepoch(taken_utc, 'unixepoch', 'localtime') WHERE taken_utc IS NOT NULL",
        )?)
    })
}

/// The rows `files_log` may hold before a prune runs (3.7, `LOG_KEEP`), and the rows a prune leaves (`LOG_PRUNED_TO`): a log
/// over the first is pruned, oldest first, down to the second.
pub(crate) const LOG_KEEP: i64 = 1_000_000;
/// The rows a prune of `files_log` leaves (see [`LOG_KEEP`]).
pub(crate) const LOG_PRUNED_TO: i64 = 512_000;

impl Catalog {
    /// Prunes the oldest rows of `files_log` (3.7): once it holds more than `LOG_KEEP`, it is cut down to
    /// `LOG_PRUNED_TO`, in pages of `SWEEP_BATCH` rows, each page a write transaction of its own. The newest seq a page
    /// deletes is `meta.log_horizon` (see `prune_log`). Returns the rows deleted.
    ///
    /// The Scans pass of the library runs it after each complete walk (`crates/library/src/passes.rs`). The grid's log reader
    /// (7.1) is not built yet, so nothing reads the log's older rows.
    pub fn prune_files_log(&self) -> Result<u64> {
        prune_log(&self.conn, LOG_KEEP, LOG_PRUNED_TO, SWEEP_BATCH)
    }
}

/// [`Catalog::prune_files_log`] with its numbers: a log of more than `keep` rows loses its oldest rows down to `to`, in pages
/// of `page` rows, each page one write transaction. Each page moves `meta.log_horizon` to the newest seq it deleted (the
/// largest seen, so it never moves back), so a client whose list is at a number at or above the horizon has every change
/// after that number in the log: a change older than the horizon may have left the log. Returns the rows deleted.
///
/// The log is never counted whole (D-9: a `count(*)` walks every page of the table in one step that no progress tick
/// sees, and the table can hold far more than `keep` rows after a large removal). Two seeks from its newest end decide
/// instead, each walking at most `keep` rows, stepped and named: whether a row older than the newest `keep` is there (the
/// prune is owed), and the seq of the newest row that goes (the one just older than the newest `to`). The pages then
/// delete from the oldest row up to that seq, so the work is bounded by `keep` plus the rows deleted, not by the table.
///
/// The span `scan.prune_log` covers it, with `items` the rows deleted (live, a page at a time), `owed` whether a prune
/// was owed, and `pages` the pages deleted.
fn prune_log(conn: &Connection, keep: i64, to: i64, page: usize) -> Result<u64> {
    let span = pg_span::pg_span!(
        tracing::Level::INFO,
        "scan.prune_log",
        owed = tracing::field::Empty,
        pages = tracing::field::Empty
    );
    let _entered = span.enter();
    let live = pg_span::live(&span);
    // The row just older than the newest `keep`: when there is one, the log holds more than `keep` rows.
    let over_keep: Option<i64> = {
        let _statement = pg_span::in_statement("scan.prune_log.over_keep");
        conn.query_row("SELECT seq FROM files_log ORDER BY seq DESC LIMIT 1 OFFSET ?1", [keep.max(0)], |r| r.get(0))
            .optional()?
    };
    // `Span::record` returns the span it was called on, so the record chains into `items`: nothing is pruned yet.
    span.record("owed", over_keep.is_some()).items(0);
    if over_keep.is_none() {
        return Ok(0);
    }
    // The newest row that goes: the one just older than the newest `to`, which stay.
    let last: Option<i64> = {
        let _statement = pg_span::in_statement("scan.prune_log.cut");
        conn.query_row("SELECT seq FROM files_log ORDER BY seq DESC LIMIT 1 OFFSET ?1", [to.max(0)], |r| r.get(0))
            .optional()?
    };
    let Some(last) = last else {
        span.items(0);
        return Ok(0);
    };
    let page = i64::try_from(page).unwrap_or(i64::MAX).max(1);
    let mut pruned: u64 = 0;
    let mut pages: u64 = 0;
    loop {
        let tx = write_transaction(conn)?;
        // The oldest rows up to the cut, a page of them: the page's newest seq is the largest, and every row at or below it
        // is one of them.
        let newest: Option<i64> = {
            let _statement = pg_span::in_statement("scan.prune_log.page");
            tx.query_row(
                "SELECT max(seq) FROM (SELECT seq FROM files_log WHERE seq <= ?1 ORDER BY seq LIMIT ?2)",
                [last, page],
                |r| r.get(0),
            )?
        };
        let Some(newest) = newest else { break };
        let deleted = {
            let _statement = pg_span::in_statement("scan.prune_log.delete");
            tx.execute("DELETE FROM files_log WHERE seq <= ?1", [newest])?
        };
        // The baseline seeds the horizon: the one row this moves.
        let horizon = tx.execute("UPDATE meta SET value = max(value, ?1) WHERE key = 'log_horizon'", [newest])?;
        crate::error::one_row(horizon, "the log horizon")?;
        tx.commit()?;
        pruned += count_u64(deleted);
        pages += 1;
        live.items(count_u64(deleted));
        pg_span::tick();
        if newest >= last {
            break;
        }
    }
    span.record("pages", pages).items(pruned);
    Ok(pruned)
}

#[cfg(test)]
mod log_prune_tests {
    use super::*;
    use crate::test_support::rooted;
    use pg_model::rules::PathRules;

    /// A log of the seqs `1..=n`, each a removal of link 1.
    fn log_of(conn: &Connection, n: i64) {
        let inserted = conn
            .execute(
                "WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < ?1)
                 INSERT INTO files_log(seq, link_id, kind) SELECT i, 1, 'removed' FROM k",
                [n],
            )
            .unwrap();
        assert_eq!(inserted, usize::try_from(n).unwrap());
    }

    fn horizon(conn: &Connection) -> i64 {
        conn.query_row("SELECT value FROM meta WHERE key = 'log_horizon'", [], |r| r.get(0)).unwrap()
    }

    fn seqs(conn: &Connection) -> Vec<i64> {
        conn.prepare("SELECT seq FROM files_log ORDER BY seq")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// A log at or under its keep is not touched, and the horizon stays where it was seeded.
    #[test]
    fn a_log_at_or_under_keep_is_not_pruned() {
        let c = rooted(PathRules::Posix);
        assert_eq!(horizon(&c.conn), 0, "seeded at 0");
        log_of(&c.conn, 10);
        assert_eq!(prune_log(&c.conn, 10, 5, 3).unwrap(), 0);
        assert_eq!(seqs(&c.conn).len(), 10);
        assert_eq!(horizon(&c.conn), 0);
    }

    /// A log over its keep loses its oldest rows, a page at a time, down to its target; the horizon is the newest seq deleted,
    /// and the rows left are the newest, unchanged.
    #[test]
    fn a_log_over_keep_is_pruned_oldest_first_to_its_target() {
        let c = rooted(PathRules::Posix);
        log_of(&c.conn, 25);
        assert_eq!(prune_log(&c.conn, 20, 12, 4).unwrap(), 13, "25 rows down to 12");
        assert_eq!(seqs(&c.conn), (14..=25).collect::<Vec<i64>>());
        assert_eq!(horizon(&c.conn), 13, "a client at 13 or above has every change after it");
        // A later prune under the keep does nothing, and the horizon does not move back.
        assert_eq!(prune_log(&c.conn, 20, 12, 4).unwrap(), 0);
        assert_eq!(horizon(&c.conn), 13);
    }

    /// A log with gaps in its seqs (the change numbers its rows took are shared with every other change) is pruned by its
    /// rows, not by its seqs: the newest `to` rows stay, whatever their numbers.
    #[test]
    fn a_log_with_gaps_keeps_its_newest_rows() {
        let c = rooted(PathRules::Posix);
        let inserted = c
            .conn
            .execute(
                "WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < 30)
                 INSERT INTO files_log(seq, link_id, kind) SELECT i * 10, 1, 'removed' FROM k",
                [],
            )
            .unwrap();
        assert_eq!(inserted, 30);
        assert_eq!(prune_log(&c.conn, 20, 5, 7).unwrap(), 25);
        assert_eq!(seqs(&c.conn), (26..=30).map(|i| i * 10).collect::<Vec<i64>>());
        assert_eq!(horizon(&c.conn), 250);
    }

    /// The prune is the span `scan.prune_log`: whether a prune was owed, the pages and the rows it deleted; a log at or
    /// under its keep records the span with nothing owed.
    #[test]
    fn a_prune_is_recorded_as_its_span() {
        let c = rooted(PathRules::Posix);
        log_of(&c.conn, 25);
        let ((), records) = pg_testkit::capture(|| {
            assert_eq!(prune_log(&c.conn, 20, 12, 4).unwrap(), 13);
            assert_eq!(prune_log(&c.conn, 20, 12, 4).unwrap(), 0);
        });
        // The capture takes every thread's records, so this test's prune is found by its count (no other test prunes 13
        // rows while it runs); a prune that owed nothing can be any test's, and one is this test's.
        let prunes: Vec<_> =
            records.iter().filter(|r| r.kind == pg_testkit::Kind::Close && r.name == "scan.prune_log").collect();
        // The rows deleted are a counter, an event of its own (`Span::items`), not a field of the span's close.
        let counted = records.iter().any(|r| {
            r.kind == pg_testkit::Kind::Event && r.target == pg_span::COUNT_TARGET && r.field("items") == Some("13")
        });
        assert!(counted, "the owed prune's rows: {prunes:?}");
        let owed = prunes.iter().find(|r| r.field("owed") == Some("true")).expect("the owed prune's span");
        assert_eq!(owed.field("pages"), Some("4"), "pages of 4, 4, 4 and 1 rows");
        assert!(prunes.iter().any(|r| r.field("owed") == Some("false")), "the prune under its keep: {prunes:?}");
    }
}

#[cfg(test)]
mod key_version_tests {
    use pg_model::ids::{FileId, FolderId};
    use pg_model::rules::PathRules;
    use pg_platform::native::PATH_RULES;
    use rusqlite::{Connection, params};

    use crate::browse::fixtures::spelled;
    use crate::core::Catalog;
    use crate::fixture::{File, insert, state};
    use crate::test_support::versions;
    use crate::types::key_version_text;

    /// Seeds the `key_version` mark into a file a test made by hand, as an earlier layout (its rows are the test's): a file
    /// without the mark is refused as one that predates it, so the test that means to carry its rows seeds it. The
    /// mark is this build's, so the carry copies it and no key is recomputed.
    pub(crate) fn seed_key_version(path: &std::path::Path) {
        let seeded = Connection::open(path)
            .unwrap()
            .execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('key_version', ?1)", [key_version_text()])
            .unwrap();
        assert_eq!(seeded, 1);
    }

    /// The stored keys: each folder's path key and its merged folder's key, by id, then each link's merged folder's key
    /// (which the link's `mid` names), by id.
    fn keys_of(c: &Catalog) -> Vec<Vec<u8>> {
        let column = |sql: &str| -> Vec<Vec<u8>> {
            c.conn.prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        let folders = column("SELECT fo.path_key FROM folders fo ORDER BY fo.id");
        let merged = column("SELECT m.key FROM folders fo JOIN mfolders m ON m.id = fo.mid ORDER BY fo.id");
        let links = column("SELECT m.key FROM links l JOIN mfolders m ON m.id = l.mid ORDER BY l.id");
        folders.into_iter().chain(merged).chain(links).collect()
    }

    /// A catalog at `name` with one folder and two files, and the keys they were stored with.
    fn catalog_with_files(name: &str) -> (std::path::PathBuf, Vec<Vec<u8>>) {
        let dir = pg_testkit::run_folder("scratch_catalog", name).unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, versions(), PATH_RULES).unwrap();
        state::add_scan(&c, 1, "D:\\p").unwrap();
        state::add_folder(&c, 1, "D:\\p").unwrap();
        insert(
            &c,
            &[
                File::new(FileId::new(1), FolderId::new(1), "a.jpg", 1, 5),
                File::new(FileId::new(2), FolderId::new(1), "b.jpg", 1, 5),
            ],
        )
        .unwrap();
        let keys = keys_of(&c);
        drop(c);
        (path, keys)
    }

    /// A later build's integer mark is refused by this build, as a newer schema is: the catalog is not changed, and the
    /// mark stays the later build's.
    #[test]
    fn a_newer_import_mark_is_refused_and_the_catalog_is_left_as_it_was() {
        use pg_model::refusal::CatalogRefusal as Refusal;
        use pg_model::versions::IMPORT_VERSION;
        let dir = pg_testkit::run_folder("scratch_catalog", "newer-import").unwrap();
        let path = dir.join("catalog.sqlite");
        let newer = crate::types::Versions { import: IMPORT_VERSION + 1, ..versions() };
        drop(Catalog::prepare(&path, newer, PATH_RULES).unwrap());
        let err = Catalog::prepare(&path, versions(), PATH_RULES).err().expect("refused");
        let (_, reason) = err.refusal().expect("a typed refusal");
        assert!(matches!(reason, Refusal::NewerMark { mark: "import_version", .. }), "{reason:?}");
        let raw = Connection::open(&path).unwrap();
        let mark: i64 = raw.query_row("SELECT value FROM meta WHERE key = 'import_version'", [], |r| r.get(0)).unwrap();
        assert_eq!(mark, IMPORT_VERSION + 1, "the later build's mark is kept");
    }

    /// A later build's mark for a pass refuses this build's records of that pass, and not another pass's.
    #[test]
    fn a_later_pass_mark_refuses_this_builds_records_of_that_pass() {
        use pg_model::notice::FilePass;
        use pg_model::versions::{BORDERS_VERSION, THUMBS_VERSION};
        let (path, _) = catalog_with_files("pass-marks");
        let raw = Connection::open(&path).unwrap();
        let bumped = raw.execute("UPDATE meta SET value = ?1 WHERE key = 'thumbs_version'", [THUMBS_VERSION + 1]);
        assert_eq!(bumped.unwrap(), 1);
        assert!(!crate::writers::pass_mark_is_ours(&raw, FilePass::Thumbs).unwrap());
        assert!(crate::writers::pass_mark_is_ours(&raw, FilePass::Borders).unwrap());
        let bumped = raw.execute("UPDATE meta SET value = ?1 WHERE key = 'borders_version'", [BORDERS_VERSION + 1]);
        assert_eq!(bumped.unwrap(), 1);
        assert!(!crate::writers::pass_mark_is_ours(&raw, FilePass::Borders).unwrap());
    }

    /// Keys stored by another algorithm version (or toolchain) are recomputed when the catalog is prepared, and the mark
    /// is this build's afterwards.
    #[test]
    fn stale_keys_are_recomputed_when_the_mark_is_another() {
        let (path, keys) = catalog_with_files("another-mark");
        let raw = Connection::open(&path).unwrap();
        // The folder's path key and its merged folder's key as an older algorithm left them.
        raw.execute_batch(
            "UPDATE folders SET path_key = CAST('k' || id AS BLOB); UPDATE mfolders SET key = CAST('k' || id AS BLOB);
             UPDATE meta SET value = 'an older key algorithm' WHERE key = 'key_version';",
        )
        .unwrap();
        drop(raw);
        let c = Catalog::prepare(&path, versions(), PATH_RULES).unwrap();
        // The preparation only starts the keys step: its batches make the keys this build's.
        assert!(c.run_upgrades(&|| false).is_ok(), "the keys step runs");
        assert_eq!(keys_of(&c), keys, "the keys are this build's again");
        assert_eq!(super::meta_text(&c.conn, "key_version").as_deref(), Some(key_version_text().as_str()));
        let stale: i64 = c.conn.query_row("SELECT count(*) FROM mfolders WHERE key = x'00'", [], |r| r.get(0)).unwrap();
        assert_eq!(stale, 0, "the stale merged folder is gone with its last folder");
        let check: String = c.conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(check, "ok", "the name index is the rows' (rebuilt)");
    }

    /// A rebuild carries the rows, and the carry needs the mark to say which keys they have: a catalog without the mark
    /// whose schema differs from this build's is refused, with the file untouched.
    #[test]
    fn a_rebuild_of_a_catalog_without_the_mark_is_refused() {
        let (path, _) = catalog_with_files("refused");
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch("DROP INDEX analysis_failed; DELETE FROM meta WHERE key = 'key_version';").unwrap();
        drop(raw);
        let refused = Catalog::prepare(&path, versions(), PATH_RULES);
        let message = refused.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(message.contains("predates key_version"), "{message}");
        let raw = Connection::open(&path).unwrap();
        let indexes: i64 = raw
            .query_row("SELECT count(*) FROM sqlite_master WHERE name = 'analysis_failed'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(indexes, 0, "the file is as the refusal left it");
    }

    /// A large catalog whose folders' merged key is stale: the recompute moves the folders to the merged folder of their
    /// key, and their files with them (the cascade), and the name index is rebuilt. The files are found by name through
    /// the index afterwards. The wall clock is not asserted; the profile's budget gates it.
    #[test]
    fn a_large_catalog_has_its_stale_keys_recomputed() {
        const FILES: i64 = 200_000;
        let dir = pg_testkit::run_folder("scratch_catalog", "large").unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, versions(), PATH_RULES).unwrap();
        state::add_scan(&c, 1, &spelled(PATH_RULES, r"D:\p")).unwrap();
        state::add_folder(&c, 1, &spelled(PATH_RULES, r"D:\p")).unwrap();
        let tx = c.conn.unchecked_transaction().unwrap();
        tx.execute_batch("INSERT OR IGNORE INTO volumes(id, serial) VALUES (1, 1);").unwrap();
        {
            let jpg = pg_model::media::Ext::of("jpg").unwrap().code();
            let mut file = tx
                .prepare(
                    "INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, pending, seq, changed, content_gen)
                     VALUES (?1, 1, ?1, 0, 1, 1, 0, 1, 0, 0, 1)",
                )
                .unwrap();
            let mut link = tx
                .prepare(
                    "INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                     VALUES (?1, ?1, 1, (SELECT mid FROM folders WHERE id = 1), ?2, ?3, 1, 1, 0, 0)",
                )
                .unwrap();
            for n in 0..FILES {
                assert_eq!(file.execute([n + 1]).unwrap(), 1);
                assert_eq!(link.execute(params![n + 1, format!("f{n:06}.jpg").as_bytes(), jpg]).unwrap(), 1);
            }
        }
        tx.commit().unwrap();
        let folder_key: Vec<u8> = c
            .conn
            .query_row("SELECT m.key FROM folders fo JOIN mfolders m ON m.id = fo.mid WHERE fo.id = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        c.conn
            .execute_batch(
                "UPDATE mfolders SET key = CAST('k' || id AS BLOB);
                 UPDATE meta SET value = 'an older key algorithm' WHERE key = 'key_version';",
            )
            .unwrap();
        drop(c);
        let c = Catalog::prepare(&path, versions(), PATH_RULES).unwrap();
        assert!(c.run_upgrades(&|| false).is_ok(), "the keys step runs");
        let wrong: i64 = c
            .conn
            .query_row(
                "SELECT count(*) FROM links l JOIN mfolders m ON m.id = l.mid WHERE m.key <> ?1",
                [&folder_key],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(wrong, 0, "every link is in its folder's merged folder after the recompute");
        // The file is `f123456.jpg`. Windows compares names without case (NTFS), so the lookup spells it in capitals there;
        // POSIX compares the exact bytes, so it spells the name as stored. Each is spelled for the rules in use.
        let typed = if PATH_RULES == PathRules::Windows { r"D:\p\F123456.JPG" } else { r"D:\p\f123456.jpg" };
        let found =
            c.file_by_location(&crate::fixture::location(PATH_RULES, &spelled(PATH_RULES, typed)).unwrap()).unwrap();
        assert!(found.is_some(), "a file is found by its name key, through the rebuilt index");
        let check: String = c.conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(check, "ok");
    }
}

#[cfg(test)]
mod room_tests {
    use super::has_room;

    #[test]
    fn room_is_a_multiple_of_the_file_and_unknown_room_goes_ahead() {
        assert!(has_room(Some(100), Some(200), 2));
        assert!(!has_room(Some(100), Some(199), 2));
        assert!(has_room(Some(100), None, 2), "an unknown free space goes ahead");
        assert!(has_room(None, Some(0), 2), "a file whose size can't be read goes ahead, not as a file of zero bytes");
        assert!(has_room(Some(0), Some(0), 2), "a new file needs nothing");
        assert!(!has_room(Some(u64::MAX), Some(u64::MAX - 1), 1));
    }
}

#[cfg(test)]
mod tests {
    use super::set_taken_zone;
    use crate::browse::fixtures::{spelled, under_both_rules};
    use crate::fixture::{self, raw};
    use crate::role::Role;
    use crate::schema::{
        BASELINE, Hooks, MIGRATIONS, SchemaSet, bring_to, current_expected, current_version, mismatch,
    };
    use crate::test_support::*;
    use crate::types::TAKEN_ZONE_QUERY;
    use crate::types::rules_name;
    use crate::types::{Recorded, RootSet};
    use crate::work::pending_import_sql;
    use pg_model::notice::Carried;

    use crate::{Catalog, Result, ScannedFile};
    use pg_model::analysis::Taken;
    use pg_model::bytes::ByteUnits;
    use pg_model::ids::{FileId, FileIdentity, FolderId};
    use pg_model::media::Ext;
    use pg_model::name::Name;
    use pg_model::rules::PathRules;
    use pg_model::versions::IMPORT_VERSION;
    use pg_testkit::run_folder;
    use rusqlite::{Connection, params};
    use std::path::Path;

    /// Where this module's tests write (`PG_TEST_DIR` when it is set).
    const SCRATCH: &str = "scratch_catalog";

    /// The code a later build stores for an extension this one doesn't hold (`xyz`): past this build's table (`Ext::code`
    /// is a position in it, and a later build only appends).
    const LATER_EXT: i64 = 1000;

    /// A connection without the catalog's functions (another program's, or one that attaches the catalog) reads every
    /// table and view the readers outside the catalog read, a merged folder's files by the name index's `(mid, missing)`
    /// prefix among them, and passes `quick_check`; it can't write a file row, whose name index needs `path_name_key`.
    #[test]
    fn a_connection_without_the_functions_reads_and_is_refused_writes_of_files() {
        let dir = run_folder(SCRATCH, "no-functions").unwrap();
        let path = dir.join("catalog.sqlite");
        {
            let c = Catalog::prepare(&path, versions(), PathRules::Windows).unwrap();
            fixture::state::add_scan(&c, 1, r"D:\p").unwrap();
            fixture::state::add_folder(&c, 1, r"D:\p").unwrap();
            fixture::insert(&c, &[fixture::File::new(FileId::new(1), FolderId::new(1), "a.jpg", 1, 5)]).unwrap();
        }
        let bare = Connection::open(&path).unwrap();
        for sql in [
            "SELECT count(*) FROM files",
            "SELECT count(*) FROM thumb_sources",
            "SELECT count(*) FROM thumb_volumes",
            "SELECT count(*) FROM file_failures",
            "SELECT seq FROM thumb_clock",
            "SELECT count(*) FROM links INDEXED BY links_mn WHERE mid = 1 AND missing = 0",
        ] {
            let n: i64 = bare.query_row(sql, [], |r| r.get(0)).unwrap_or_else(|e| panic!("{sql}: {e}"));
            assert!(n >= 0, "{sql}");
        }
        let check: String = bare.query_row("PRAGMA quick_check", [], |r| r.get(0)).unwrap();
        assert_eq!(check, "ok");
        let refused = bare
            .execute(
                "INSERT INTO links(file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                 SELECT file_id, folder_id, mid, x'622e6a7067', ext, size, mtime, missing, changed FROM links",
                [],
            )
            .unwrap_err()
            .to_string();
        assert!(refused.contains("path_name_key"), "{refused}");
        drop(bare);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    /// `pairs_again` merges the WAL into the file, the writes made before it included, so the pass that follows does not
    /// merge it: the `-wal` holds them before the call (so the check is not met by an absent or empty log) and is empty
    /// once it returns.
    #[test]
    fn pairs_again_merges_its_wal_into_the_file() {
        let dir = run_folder(SCRATCH, "pairs-again-wal").unwrap();
        let path = dir.join("catalog.sqlite");
        let mut c = Catalog::prepare(&path, versions(), PathRules::Windows).unwrap();
        for i in 0..200 {
            let set = c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'taken_zone'", [format!("zone {i}")]);
            assert_eq!(set.unwrap(), 1);
        }
        assert!(c.wal_bytes().unwrap() > 0, "the writes are in the WAL");
        assert!(c.pairs_again().is_ok(), "the pairs are owed again");
        assert_eq!(c.wal_bytes().unwrap(), 0, "the WAL is still in the -wal file after `pairs_again`");
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    // The layout tests below read the file on disk through their own connection (`raw::on_disk`): what they check
    // is the layout, not the catalog's tables.
    /// A catalog that isn't there is an error to open, and opening it makes no marker beside where it would be.
    #[test]
    fn opening_a_catalog_that_is_not_there_makes_no_marker() {
        let dir = run_folder(SCRATCH, "not-there").unwrap();
        let path = dir.join("catalog.sqlite");
        assert!(Catalog::open(&path, pg_platform::native::PATH_RULES, Role::Keeper).is_err());
        assert!(!dir.join("catalog.sqlite.live").exists(), "no marker for a catalog that isn't there");
    }

    /// A catalog another connection has open is not moved aside: its rebuild is refused, with the file as it was, and it
    /// is rebuilt once that connection has closed. The edit to the file is made on a raw connection, which holds nothing.
    #[test]
    fn a_catalog_another_connection_has_open_is_not_moved_aside() {
        let dir = run_folder(SCRATCH, "open-elsewhere").unwrap();
        let path = dir.join("catalog.sqlite");
        let open = Catalog::prepare(&path, versions(), pg_platform::native::PATH_RULES).unwrap();
        let edited = Connection::open(&path).unwrap();
        edited.execute_batch("CREATE INDEX extra_names ON links(name);").unwrap();
        drop(edited);

        let err = Catalog::prepare(&path, versions(), pg_platform::native::PATH_RULES).err().expect("refused");
        assert!(format!("{err:#}").contains("has it open"), "{err:#}");
        assert!(path.exists(), "the catalog is where it was");
        assert!(!dir.join("catalog.sqlite.replaced").exists(), "nothing was moved aside");
        drop(open);

        let c = Catalog::prepare(&path, versions(), pg_platform::native::PATH_RULES).unwrap();
        assert!(c.rebuilt().is_some(), "moved aside once nothing has it open");
    }

    /// A table that was read and mounts no volume: what a layout with full paths is carried through when the test has no
    /// drives.
    fn no_drives(rules: PathRules) -> std::sync::Arc<pg_platform::mounts::MountTable> {
        std::sync::Arc::new(pg_platform::mounts::MountTable::empty(rules))
    }

    /// An earlier layout's full paths need the mount table as it was read: with none, or one nobody read, `prepare`
    /// refuses the layout before the old file is moved aside, and the catalog is left as it was. With one that was read,
    /// the layout is rebuilt.
    #[test]
    fn an_earlier_layout_without_a_read_table_is_refused_and_left_as_it_was() {
        let dir = run_folder(SCRATCH, "volumes-unknown").unwrap();
        let path = dir.join("catalog.sqlite");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(BEFORE_ORDER_KEY).unwrap();
        old.execute_batch(r"INSERT INTO roots VALUES ('D:\p', 1);").unwrap();
        drop(old);
        super::key_version_tests::seed_key_version(&path);
        let is_refusal = |r: crate::error::Result<Catalog>| {
            matches!(r, Err(crate::error::Error::Refused { reason, .. })
                if *reason == pg_model::refusal::CatalogRefusal::VolumesUnknown)
        };
        assert!(is_refusal(Catalog::prepare(&path, versions(), PathRules::Windows)), "no table at all");
        let unknown = std::sync::Arc::new(pg_platform::mounts::MountTable::unknown(PathRules::Windows));
        assert!(is_refusal(Catalog::preparing(&path, versions(), PathRules::Windows).mounts(unknown).run()));
        assert!(!dir.join("catalog.sqlite.replaced").exists(), "nothing was moved aside");
        let roots: i64 =
            Connection::open(&path).unwrap().query_row("SELECT count(*) FROM roots", [], |r| r.get(0)).unwrap();
        assert_eq!(roots, 1, "the old rows are as they were");
        let c = Catalog::preparing(&path, versions(), PathRules::Windows)
            .mounts(no_drives(PathRules::Windows))
            .run()
            .unwrap();
        assert!(c.rebuilt().is_some(), "with a table that was read, the earlier layout is rebuilt");
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    // Windows-only: the earlier layout is a Windows catalog, its rows are `D:\` paths recorded as `windows`.
    #[test]
    fn an_earlier_layout_is_moved_aside_and_a_new_catalog_is_made() {
        let dir = run_folder(SCRATCH, "move-aside").unwrap();
        let path = dir.join("catalog.sqlite");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(BEFORE_ORDER_KEY).unwrap();
        old.execute_batch(&format!(
            r"INSERT INTO scans VALUES (1, 'D:\p', 10, 20);
              INSERT INTO folders VALUES (1, 'D:\p'), (2, 'D:\p\Sub');
              INSERT INTO files VALUES (11, 7, 101, 1, 'B.jpg', 'jpg', 'image', 100, 5, 1, 0, 0),
                                       (12, 7, 102, 2, 'a.png', 'png', 'image', 200, 6, 1, 0, 1),
                                       (13, 7, 103, 1, 'new.jpg', 'jpg', 'image', 300, 7, 1, 0, 0),
                                       (14, 7, 104, 1, 'changed.jpg', 'jpg', 'image', 400, 8, 1, 0, 0);
              INSERT INTO analysis(file_id, version, size, mtime, analyzed, width, height)
                  VALUES (11, {IMPORT_VERSION}, 100, 5, 30, 640, 480), (12, {IMPORT_VERSION}, 200, 6, 30, 10, 20),
                         (14, {IMPORT_VERSION}, 399, 8, 30, 1, 1);
              INSERT INTO pdq_pairs VALUES (11, 12, 3, 0);
              INSERT INTO roots VALUES ('D:\p', 1);
              INSERT INTO ratings VALUES (11, 4, 40), (13, 1, 41);
              INSERT INTO file_ratings VALUES (11, 4);
              INSERT INTO file_writes(file_id, kind, value, queued) VALUES (12, 'rotation', 1, 50);
              INSERT INTO views VALUES ('best', 'p', 1, '{{}}', '{{}}');
              INSERT INTO session VALUES ('folder', 'p');"
        ))
        .unwrap();
        drop(old);

        super::key_version_tests::seed_key_version(&path);
        // The layout stores full paths, so it is carried through a table that was read (no drive here).
        let c = Catalog::preparing(&path, versions(), PathRules::Windows)
            .mounts(no_drives(PathRules::Windows))
            .run()
            .unwrap();
        let disk = raw::on_disk(&path);
        assert!(is_current(&disk).unwrap());
        let count = |conn: &Connection, table: &str| -> i64 {
            conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
        };
        // The old layout lacks a column the new one needs as NOT NULL (`analysis.rotation`; the files' codes, volumes and
        // merged folders are made by the carry): the copy fails as a whole, so nothing of the old rows is in the new
        // catalog (not even its folders), and the reason is said. The earlier one is kept whole, rows and all, beside it.
        let r = c.rebuilt().expect("moved aside");
        assert!(
            matches!(&r.carried, Carried::Nothing { reason: why } if why.starts_with("NOT NULL constraint failed")),
            "{:?}",
            r.carried
        );
        assert_eq!(count(&disk, "files"), 0);
        assert_eq!(count(&disk, "roots"), 0);
        assert!(c.roots().unwrap().is_empty());
        let moved = raw::on_disk(&dir.join("catalog.sqlite.replaced"));
        assert_eq!(count(&moved, "files"), 4);
        assert_eq!(count(&moved, "roots"), 1);
        drop(moved);
        drop(disk);
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    /// A catalog that differs from this build's schema only by an index it shouldn't have is rebuilt with its rows: the
    /// same files under the same ids, and the library folders.
    fn a_catalog_that_differs_keeps_its_rows(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("keeps-rows-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        crate::fixture::state::add_scan(&c, 1, &spelled(rules, r"D:\p")).unwrap();
        crate::fixture::state::add_folder(&c, 1, &spelled(rules, r"D:\p")).unwrap();
        crate::fixture::state::add_folder(&c, 2, &spelled(rules, r"D:\p\Sub")).unwrap();
        fixture::insert(
            &c,
            &[
                fixture::File::new(FileId::new(11), FolderId::new(1), "B.jpg", 100, 5),
                fixture::File::new(FileId::new(12), FolderId::new(2), "a.png", 200, 6),
            ],
        )
        .unwrap();
        assert!(c.add_root(&p(rules, r"D:\p")).unwrap());
        drop(c);
        let edited = Connection::open(&path).unwrap();
        edited.execute_batch("CREATE INDEX extra_names ON links(name);").unwrap();
        drop(edited);

        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        let r = c.rebuilt().expect("moved aside");
        assert!(r.why.contains("extra_names"), "{}", r.why);
        assert_eq!(r.carried, Carried::Rows { files: 2, folders: 1 });
        let disk = raw::on_disk(&path);
        assert!(is_current(&disk).unwrap());
        let names: Vec<(i64, String)> = disk
            .prepare("SELECT file_id, CAST(name AS TEXT) FROM links ORDER BY file_id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(names, [(11, "B.jpg".to_string()), (12, "a.png".to_string())]);
        assert_eq!(c.roots().unwrap().len(), 1);
        drop(disk);
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        a_catalog_that_differs_keeps_its_rows,
        a_catalog_that_differs_keeps_its_rows_windows,
        a_catalog_that_differs_keeps_its_rows_posix
    );

    /// Unix: a catalog in a folder whose name has no UTF-8 form is opened through its alias, and rebuilt with its rows
    /// carried (the old file is attached by name, as on Windows).
    #[cfg(unix)]
    #[test]
    fn a_catalog_in_a_folder_with_a_name_that_is_not_utf8_keeps_its_rows_on_unix() {
        use std::os::unix::ffi::OsStringExt;
        let base = run_folder(SCRATCH, "odd-folder-name").unwrap();
        let dir = base.join(std::ffi::OsString::from_vec(b"odd-\xFF".to_vec()));
        std::fs::create_dir_all(&dir).unwrap();
        let alias = pg_platform::sqlite::openable_folder(&dir, &base.join("aliases")).unwrap();
        assert_ne!(alias, dir, "SQLite can't name the folder: it is opened through an alias");
        let path = alias.join("catalog.sqlite");
        let rules = PathRules::Posix;
        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        crate::fixture::state::add_scan(&c, 1, "/p").unwrap();
        crate::fixture::state::add_folder(&c, 1, "/p").unwrap();
        fixture::insert(&c, &[fixture::File::new(FileId::new(11), FolderId::new(1), "B.jpg", 100, 5)]).unwrap();
        assert!(c.add_root(&p(rules, "/p")).unwrap());
        drop(c);
        let edited = Connection::open(&path).unwrap();
        edited.execute_batch("CREATE INDEX extra_names ON links(name);").unwrap();
        drop(edited);

        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        let r = c.rebuilt().expect("moved aside");
        assert_eq!(r.carried, Carried::Rows { files: 1, folders: 1 });
    }

    /// On Windows, a catalog in a folder whose name has no UTF-8 form is opened, and rebuilt with its rows carried (the
    /// carry attaches the old file by name), through the alias its caller opens it by (`pg_platform::sqlite::openable_folder`).
    #[cfg(windows)]
    #[test]
    fn a_catalog_in_a_folder_without_a_utf8_name_is_opened_and_carried_through_an_alias_on_windows() {
        let dir = run_folder(SCRATCH, "odd-folder").unwrap();
        let folder = dir.join(pg_platform::names::os_name(&pg_model::name::Name::from_raw(b"cat\xED\xA0\x80")));
        std::fs::create_dir_all(&folder).unwrap();
        let alias = pg_platform::sqlite::openable_folder(&folder, &dir.join("aliases")).unwrap();
        assert_ne!(alias, folder, "SQLite can't name the folder: it is opened through an alias");
        let path = alias.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), pg_platform::native::PATH_RULES).unwrap());
        drop(Catalog::open(&path, pg_platform::native::PATH_RULES, Role::Keeper).unwrap());
        // The layout of before the queued temps were bytes: the rebuild carries the old file's rows, attached by name.
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            r"DROP TABLE file_writes;
              CREATE TABLE file_writes(
                  file_id  INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
                  kind     TEXT NOT NULL CHECK (kind IN ('rating', 'rotation')),
                  value    INTEGER NOT NULL,
                  queued   INTEGER NOT NULL,
                  attempts INTEGER NOT NULL DEFAULT 0,
                  error    TEXT,
                  temp       TEXT,
                  temp_value INTEGER,
                  PRIMARY KEY(file_id, kind));",
        )
        .unwrap();
        drop(old);
        let c = Catalog::prepare(&path, versions(), pg_platform::native::PATH_RULES).unwrap();
        assert!(c.rebuilt().is_some(), "moved aside, and its rows carried");
        drop(c);
        assert!(folder.join("catalog.sqlite").exists());
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    /// Rows stored under other rules are not carried into a catalog of these: their paths don't read as its own.
    #[test]
    fn rows_of_other_rules_are_not_carried_over() {
        let dir = run_folder(SCRATCH, "folders-rules").unwrap();
        let path = dir.join("catalog.sqlite");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(BEFORE_ORDER_KEY).unwrap();
        old.execute_batch(r"INSERT INTO roots VALUES ('D:\p', 1);").unwrap();
        drop(old);
        super::key_version_tests::seed_key_version(&path);
        let c =
            Catalog::preparing(&path, versions(), PathRules::Posix).mounts(no_drives(PathRules::Posix)).run().unwrap();
        let r = c.rebuilt().expect("moved aside");
        assert_eq!(r.carried, Carried::Nothing { reason: "made with the windows path rules".to_string() });
        assert!(c.roots().unwrap().is_empty());
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    fn a_catalog_with_the_earlier_source_trigger_or_view_is_moved_aside(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("layout_source-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), rules).unwrap());
        let fresh = raw::on_disk(&path);
        assert!(is_current(&fresh).unwrap());
        // The same names and counts, the text before the size was added: the layout check must refuse it.
        let text = |name: &str| -> String {
            fresh.query_row("SELECT sql FROM sqlite_schema WHERE name = ?1", [name], |r| r.get(0)).unwrap()
        };
        let (trigger, view) = (text("files_source_changed"), text("thumb_sources"));
        let old_trigger = trigger.replace(", size, content_gen ON files", ", content_gen ON files").replace(
            "
    OR old.size IS NOT new.size",
            "",
        );
        let old_view = view.replace("f.size, f.seq", "f.seq");
        assert!(old_trigger != trigger && old_view != view);
        fresh
            .execute_batch(&format!(
                "DROP TRIGGER files_source_changed; {old_trigger}; DROP VIEW thumb_sources; {old_view};"
            ))
            .unwrap();
        drop(fresh);
        let earlier = raw::on_disk(&path);
        assert!(!is_current(&earlier).unwrap());
        drop(earlier);

        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        let disk = raw::on_disk(&path);
        assert!(is_current(&disk).unwrap());
        let current: String = disk
            .query_row(
                "SELECT group_concat(sql, ' ') FROM sqlite_schema WHERE name IN ('files_source_changed', 'thumb_sources')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(current.contains("old.size IS NOT new.size") && current.contains("f.size, f.seq"), "{current}");
        assert!(dir.join("catalog.sqlite.replaced").exists());
        drop(disk);
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        a_catalog_with_the_earlier_source_trigger_or_view_is_moved_aside,
        a_catalog_with_the_earlier_source_trigger_or_view_is_moved_aside_windows,
        a_catalog_with_the_earlier_source_trigger_or_view_is_moved_aside_posix
    );

    fn a_catalog_of_an_unknown_layout_is_kept_whole_and_a_second_one_takes_a_new_name(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("move-aside-twice-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        // Files without the columns the current layout needs.
        let old_layout = |path: &Path| {
            let conn = Connection::open(path).unwrap();
            // The key mark is seeded: a file without it is refused as one that predates it (the carry needs the mark).
            conn.execute_batch(&format!(
                "CREATE TABLE meta(key TEXT PRIMARY KEY, value ANY NOT NULL); INSERT INTO meta VALUES ('path_rules', '{}');
                 INSERT INTO meta VALUES ('key_version', '{}');
                 CREATE TABLE files(id INTEGER PRIMARY KEY, name TEXT); INSERT INTO files VALUES (1, 'x');
                 PRAGMA user_version = 1;",
                rules_name(rules),
                crate::types::key_version_text()
            ))
            .unwrap();
        };
        old_layout(&path);
        drop(Catalog::prepare(&path, versions(), rules).unwrap());
        let moved = raw::on_disk(&dir.join("catalog.sqlite.replaced"));
        assert_eq!(moved.query_row("SELECT name FROM files", [], |r| r.get::<_, String>(0)).unwrap(), "x");
        drop(moved);
        // Another one moved aside later keeps the first: the new catalog made in the first one's place goes first.
        for part in ["", "-wal", "-shm"] {
            let file = dir.join(format!("catalog.sqlite{part}"));
            // The side files are there only when SQLite made them: a missing one is not a removal to make.
            if file.exists() {
                std::fs::remove_file(&file).expect("the old catalog file is removed");
            }
        }
        old_layout(&path);
        drop(Catalog::prepare(&path, versions(), rules).unwrap());
        assert!(dir.join("catalog.sqlite.replaced.1").exists());
        assert!(dir.join("catalog.sqlite.replaced").exists());
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        a_catalog_of_an_unknown_layout_is_kept_whole_and_a_second_one_takes_a_new_name,
        a_catalog_of_an_unknown_layout_is_kept_whole_and_a_second_one_takes_a_new_name_windows,
        a_catalog_of_an_unknown_layout_is_kept_whole_and_a_second_one_takes_a_new_name_posix
    );

    fn an_earlier_layout_with_no_rules_recorded_is_rebuilt_not_refused(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("move-aside-no-rules-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        // An older build's catalog: no `path_rules` row, and the files without the current layout's columns.
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE meta(key TEXT PRIMARY KEY, value ANY NOT NULL);
                 CREATE TABLE files(id INTEGER PRIMARY KEY, name TEXT); INSERT INTO files VALUES (1, 'x');
                 PRAGMA user_version = 1;",
            )
            .unwrap();
        }
        super::key_version_tests::seed_key_version(&path);
        let c = Catalog::prepare(&path, versions(), rules).expect("rebuilt, not refused");
        drop(c);
        let moved = raw::on_disk(&dir.join("catalog.sqlite.replaced"));
        assert_eq!(moved.query_row("SELECT name FROM files", [], |r| r.get::<_, String>(0)).unwrap(), "x");
        drop(moved);
        // The new catalog records its rules, so it opens again.
        drop(Catalog::prepare(&path, versions(), rules).unwrap());
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        an_earlier_layout_with_no_rules_recorded_is_rebuilt_not_refused,
        an_earlier_layout_with_no_rules_recorded_is_rebuilt_not_refused_windows,
        an_earlier_layout_with_no_rules_recorded_is_rebuilt_not_refused_posix
    );

    fn catalogs_have_their_own_id(rules: PathRules) {
        let (a, b) = (
            Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap(),
            Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap(),
        );
        assert_eq!(a.catalog_id().unwrap().len(), 32);
        assert_ne!(a.catalog_id().unwrap(), b.catalog_id().unwrap());
    }

    under_both_rules!(catalogs_have_their_own_id, catalogs_have_their_own_id_windows, catalogs_have_their_own_id_posix);

    #[test]
    fn a_catalog_made_under_other_rules_is_refused() {
        let dir = run_folder(SCRATCH, "path-rules").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), PathRules::Windows).unwrap());
        // Another build's rules: its paths would read as other paths. The catalog is valid, so it is refused, not moved.
        let e = Catalog::open(&path, PathRules::Posix, Role::Keeper).err().expect("refused");
        assert!(matches!(e.refusal(), Some((_, pg_model::refusal::CatalogRefusal::PathRules { .. }))), "{e:?}");
        assert!(e.to_string().contains("on the platform that made it"), "{e}");
        let again = Catalog::prepare(&path, versions(), PathRules::Posix).err().expect("refused");
        assert!(matches!(again.refusal(), Some((_, pg_model::refusal::CatalogRefusal::PathRules { .. }))), "{again:?}");
        assert!(!dir.join("catalog.sqlite.replaced").exists());
        // Its rules row gone is not this build's schema: it is moved aside, and the new catalog is made.
        assert_eq!(raw::on_disk(&path).execute("DELETE FROM meta WHERE key = 'path_rules'", []).unwrap(), 1);
        assert!(Catalog::open(&path, PathRules::Windows, Role::Keeper).is_err());
        let c = Catalog::prepare(&path, versions(), PathRules::Windows).unwrap();
        assert!(c.rebuilt().is_some());
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    #[test]
    fn posix_paths_are_bytes_under_case_sensitive_rules() {
        let c = Catalog::prepare(Path::new(":memory:"), versions(), PathRules::Posix).unwrap();
        let rules = c.rules();
        crate::fixture::state::add_scan(&c, 1, "/photos").unwrap();
        crate::fixture::state::add_folder(&c, 1, "/photos").unwrap();
        crate::fixture::state::add_folder(&c, 2, "/photos/Pics").unwrap();
        crate::fixture::state::add_folder(&c, 3, "/photos/pics").unwrap();
        fixture::insert(
            &c,
            &[
                fixture::File::new(FileId::new(1), FolderId::new(1), "a.jpg", 10, 100),
                fixture::File::new(FileId::new(2), FolderId::new(2), "b.jpg", 10, 100),
                fixture::File::new(FileId::new(3), FolderId::new(3), "b.jpg", 10, 100),
            ],
        )
        .unwrap();
        let root = |text: &str| crate::fixture::location(rules, text).expect("a test path");
        assert!(c.add_root(&root("/photos")).unwrap());
        assert!(!c.add_root(&root("/photos/Pics")).unwrap(), "inside a root");
        assert!(c.add_root(&root("/Photos/x")).unwrap(), "case is significant on POSIX");
        assert_eq!(c.file_location(FileId::new(2)).unwrap().unwrap(), root("/photos/Pics/b.jpg"));
        // Folders that differ only in case are two folders, and their files are two files.
        assert_eq!(c.file_by_location(&root("/photos/Pics/b.jpg")).unwrap(), Some(FileId::new(2)));
        assert_eq!(c.file_by_location(&root("/photos/pics/b.jpg")).unwrap(), Some(FileId::new(3)));
        assert_eq!(c.files_under(&root("/photos/Pics")).unwrap().len(), 1);
    }

    /// Whether the catalog at `conn` is this build's schema at its version: the check [`Catalog::prepare`] makes.
    fn is_current(conn: &Connection) -> Result<bool> {
        Ok(mismatch(conn, current_expected()?)?.is_none())
    }

    /// Why the preparation moved the old catalog aside (`None` when it kept it).
    fn rebuilt_why(c: &Catalog) -> Option<String> {
        c.rebuilt().map(|r| r.why.clone())
    }

    /// A catalog prepared at `path`, then changed by `sql`, which is run on it as the file is (closed again).
    fn edited(rules: PathRules, path: &Path, sql: &str) {
        drop(Catalog::prepare(path, versions(), rules).unwrap());
        raw::on_disk(path).execute_batch(sql).unwrap();
    }

    fn preparing_a_catalog_again_rebuilds_nothing(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("prepare-twice-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), rules).unwrap());
        let again = Catalog::prepare(&path, versions(), rules).unwrap();
        assert!(again.rebuilt().is_none());
        drop(again);
        assert!(!dir.join("catalog.sqlite.replaced").exists());
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        preparing_a_catalog_again_rebuilds_nothing,
        preparing_a_catalog_again_rebuilds_nothing_windows,
        preparing_a_catalog_again_rebuilds_nothing_posix
    );

    fn a_changed_definition_with_the_same_names_is_moved_aside(rules: PathRules) {
        // The same object names: an added column, an index on other columns, an object this build doesn't make.
        for (name, sql, named) in [
            ("edited-column", "ALTER TABLE files ADD COLUMN extra INTEGER;", "files"),
            ("edited-index", "DROP INDEX files_seq; CREATE INDEX files_seq ON files(size);", "files_seq"),
            ("edited-table", "CREATE TABLE extra(x INTEGER);", "extra"),
        ] {
            let dir = run_folder(SCRATCH, &format!("{name}-{}", rules_name(rules))).unwrap();
            let path = dir.join("catalog.sqlite");
            edited(rules, &path, sql);
            let c = Catalog::prepare(&path, versions(), rules).unwrap();
            let why = rebuilt_why(&c).unwrap_or_else(|| panic!("{name}: not moved aside"));
            assert!(why.contains(named), "{name}: {why}");
            assert!(is_current(&raw::on_disk(&path)).unwrap());
            drop(c);
            pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
        }
    }

    under_both_rules!(
        a_changed_definition_with_the_same_names_is_moved_aside,
        a_changed_definition_with_the_same_names_is_moved_aside_windows,
        a_changed_definition_with_the_same_names_is_moved_aside_posix
    );

    fn a_comment_in_a_stored_definition_is_not_a_schema_change(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("comment-edit-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        // A catalog whose `files` table was written with a comment in it: the same schema.
        let commented = BASELINE.replacen("CREATE TABLE files(", "CREATE TABLE files( -- an added comment\n", 1);
        assert_ne!(commented, BASELINE);
        let conn = Connection::open(&path).unwrap();
        let set = SchemaSet { baseline: &commented, migrations: MIGRATIONS };
        bring_to(&conn, &set, rules, current_version().unwrap(), &Hooks::none()).unwrap();
        drop(conn);
        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        assert!(c.rebuilt().is_none(), "a comment moved the catalog aside");
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        a_comment_in_a_stored_definition_is_not_a_schema_change,
        a_comment_in_a_stored_definition_is_not_a_schema_change_windows,
        a_comment_in_a_stored_definition_is_not_a_schema_change_posix
    );

    /// A file whose extension this build doesn't hold (a build that held more recorded it) is marked missing when the
    /// catalog is prepared, so the grid lists the rest, and every count leaves it out.
    fn a_file_of_an_extension_not_held_is_missing_after_prepare(rules: PathRules) {
        use pg_model::query::{Query, Sort};

        let dir = run_folder(SCRATCH, &format!("unheld-ext-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        {
            let mut c = Catalog::prepare(&path, versions(), rules).unwrap();
            assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
            let scan = begin(&mut c, &p(rules, r"D:\x"));
            for (n, name) in ["a.jpg", "b.jpg"].into_iter().enumerate() {
                let tx = c.tx().unwrap();
                let mut writer = tx.scan_writer(scan, &p(rules, r"D:\x")).unwrap();
                let folder = writer.folder(&p(rules, r"D:\x")).unwrap();
                let file = ScannedFile {
                    identity: FileIdentity::new(1, 10 + u64::try_from(n).unwrap()),
                    name: &Name::from(name),
                    ext: Ext::of_name(name).unwrap(),
                    size: 10,
                    mtime: 100,
                    created: None,
                    prior: None,
                };
                let recorded = writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap();
                assert_eq!(recorded, Recorded::Changed, "a new file");
                drop(writer);
                tx.commit().unwrap();
            }
            // What a build that holds `xyz` leaves: its row (its code, past this build's table), and its set in the mark
            // (its scan stamped it).
            let sql = "UPDATE links SET ext = ?2 WHERE name = ?1";
            assert_eq!(c.conn.execute(sql, params![b"b.jpg".to_vec(), LATER_EXT]).unwrap(), 1);
            assert_eq!(c.conn.execute("UPDATE meta SET value = 'jpg,xyz;mp4' WHERE key = 'held_exts'", []).unwrap(), 1);
        }
        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        assert!(c.run_upgrades(&|| false).is_ok(), "the keys step runs");
        let missing: (i64, i64) = c
            .conn
            .query_row(
                "SELECT l.missing, f.missing FROM links l JOIN files f ON f.id = l.file_id WHERE l.ext = ?1",
                [LATER_EXT],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(missing, (1, 1), "the link, and its file with it");
        let mark: String =
            c.conn.query_row("SELECT value FROM meta WHERE key = 'held_exts'", [], |r| r.get(0)).unwrap();
        assert_eq!(mark, pg_model::media::held_exts());
        let all = pg_model::rules::Merged::default();
        assert_eq!(c.list_grid(&all, true, &Query::default(), Sort::default()).unwrap().len(), 1);
        let status = c.status().unwrap();
        assert_eq!((status.files, status.missing), (1, 1));
        assert_eq!(c.folder_tree().unwrap().total(), 1);
        let counts = c.facets(&all, true, &Query::default()).unwrap();
        assert_eq!(counts.total, 1);
        assert!(counts.exts.iter().all(|(ext, _)| ext != "xyz"), "{:?}", counts.exts);
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        a_file_of_an_extension_not_held_is_missing_after_prepare,
        a_file_of_an_extension_not_held_is_missing_after_prepare_windows,
        a_file_of_an_extension_not_held_is_missing_after_prepare_posix
    );

    /// `prepare` looks for unheld extensions only when the mark is another build's set, and a scan's writes (its
    /// writer, and the pairing after it) stamp this build's: so a row another build records after this one started is
    /// looked at again at this build's next start, and a start after this build's own scan reads no file.
    fn the_unheld_extensions_are_looked_for_when_another_build_wrote(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("held-exts-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        let mark = |c: &Catalog| -> String {
            c.conn.query_row("SELECT value FROM meta WHERE key = 'held_exts'", [], |r| r.get(0)).unwrap()
        };
        let present = |c: &Catalog, name: &str| -> bool {
            let missing: i64 = c
                .conn
                .query_row("SELECT missing FROM links WHERE name = ?1", [name.as_bytes().to_vec()], |r| r.get(0))
                .unwrap();
            missing == 0
        };
        let other = "jpg,xyz;mp4";
        let mut c = Catalog::prepare(&path, versions(), rules).unwrap();
        assert_eq!(mark(&c), pg_model::media::held_exts(), "a new catalog's first start looks, and marks");
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        // A walk whose new rows the pairing decides, so the pairing writes (a settling walk's leaves it nothing to do).
        let scan = begin_unsettled(&mut c, &p(rules, r"D:\x"));
        for (n, name) in ["a.jpg", "b.jpg"].into_iter().enumerate() {
            // Each batch of the scan runs while the other build's set is the mark: its writer stamps this build's.
            assert_eq!(c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'held_exts'", [other]).unwrap(), 1);
            let tx = c.tx().unwrap();
            let mut writer = tx.scan_writer(scan, &p(rules, r"D:\x")).unwrap();
            let folder = writer.folder(&p(rules, r"D:\x")).unwrap();
            let file = ScannedFile {
                identity: FileIdentity::new(1, 10 + u64::try_from(n).unwrap()),
                name: &Name::from(name),
                ext: Ext::of_name(name).unwrap(),
                size: 10,
                mtime: 100,
                created: None,
                prior: None,
            };
            let recorded = writer.record_file(&folder, &file, &mut crate::test_support::left).unwrap();
            assert_eq!(recorded, Recorded::Changed, "a new file");
            drop(writer);
            tx.commit().unwrap();
            assert_eq!(mark(&c), pg_model::media::held_exts(), "the scan's writer stamps the mark");
        }
        // The pairing after the scan stamps it too (its rebinds revive rows).
        assert_eq!(c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'held_exts'", [other]).unwrap(), 1);
        let coverage = crate::pair::Coverage { complete: true, skipped: &[] };
        assert!(lease(&mut c, scan, &p(rules, r"D:\x")).pair_after_scan(coverage).is_ok(), "the pairing ran");
        assert_eq!(mark(&c), pg_model::media::held_exts(), "the pairing after the scan stamps the mark");
        // The other build records a row of an extension this one doesn't hold, and stamps its set.
        let sql = "UPDATE links SET ext = ?2 WHERE name = ?1";
        assert_eq!(c.conn.execute(sql, params![b"b.jpg".to_vec(), LATER_EXT]).unwrap(), 1);
        assert_eq!(c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'held_exts'", [other]).unwrap(), 1);
        drop(c);
        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        assert!(c.run_upgrades(&|| false).is_ok(), "the keys step runs");
        assert!(!present(&c, "b.jpg") && present(&c, "a.jpg"), "another build's set: looked for, and marked missing");
        assert_eq!(mark(&c), pg_model::media::held_exts());
        // With this build's set as the mark, a start reads no file: a row it doesn't hold is left as it is.
        let relabelled = c
            .conn
            .execute("UPDATE links SET ext = ?2, missing = 0 WHERE name = ?1", params![b"a.jpg".to_vec(), LATER_EXT])
            .unwrap();
        assert_eq!(relabelled, 1);
        drop(c);
        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        assert!(present(&c, "a.jpg"), "this build's set: not looked for");
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        the_unheld_extensions_are_looked_for_when_another_build_wrote,
        the_unheld_extensions_are_looked_for_when_another_build_wrote_windows,
        the_unheld_extensions_are_looked_for_when_another_build_wrote_posix
    );

    fn a_database_that_is_not_a_catalog_is_moved_aside_not_built_on(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("foreign-database-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE notes(x INTEGER); INSERT INTO notes VALUES (5);").unwrap();
        }
        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        let why = rebuilt_why(&c).expect("moved aside");
        assert!(why.contains("not this file's owner's"), "{why}");
        let kept = raw::on_disk(&dir.join("catalog.sqlite.replaced"));
        assert_eq!(kept.query_row("SELECT x FROM notes", [], |r| r.get::<_, i64>(0)).unwrap(), 5);
        drop(kept);
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        a_database_that_is_not_a_catalog_is_moved_aside_not_built_on,
        a_database_that_is_not_a_catalog_is_moved_aside_not_built_on_windows,
        a_database_that_is_not_a_catalog_is_moved_aside_not_built_on_posix
    );

    fn a_file_that_is_not_a_database_is_moved_aside_unread(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("not-a-database-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        std::fs::write(&path, vec![b'x'; 8192]).unwrap();
        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        assert_eq!(rebuilt_why(&c).as_deref(), Some("not a catalog"));
        assert_eq!(std::fs::read(dir.join("catalog.sqlite.replaced")).unwrap(), vec![b'x'; 8192]);
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        a_file_that_is_not_a_database_is_moved_aside_unread,
        a_file_that_is_not_a_database_is_moved_aside_unread_windows,
        a_file_that_is_not_a_database_is_moved_aside_unread_posix
    );

    fn the_same_schema_under_another_application_id_is_moved_aside(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("application-id-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), rules).unwrap());
        raw::on_disk(&path).pragma_update(None, "application_id", 7).unwrap();
        let c = Catalog::prepare(&path, versions(), rules).unwrap();
        assert_eq!(rebuilt_why(&c).as_deref(), Some("application id 7, not this file's owner's"));
        drop(c);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        the_same_schema_under_another_application_id_is_moved_aside,
        the_same_schema_under_another_application_id_is_moved_aside_windows,
        the_same_schema_under_another_application_id_is_moved_aside_posix
    );

    fn open_refuses_a_catalog_changed_after_it_was_prepared(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("changed-after-prepare-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), rules).unwrap());
        raw::on_disk(&path).execute_batch("CREATE TABLE extra(x INTEGER);").unwrap();
        let e = Catalog::open(&path, rules, Role::Keeper).err().expect("refused");
        assert!(e.to_string().contains("extra"), "{e}");
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        open_refuses_a_catalog_changed_after_it_was_prepared,
        open_refuses_a_catalog_changed_after_it_was_prepared_windows,
        open_refuses_a_catalog_changed_after_it_was_prepared_posix
    );

    fn two_preparations_of_one_catalog_move_it_aside_once(rules: PathRules) {
        let dir = run_folder(SCRATCH, &format!("concurrent-prepare-{}", rules_name(rules))).unwrap();
        let path = dir.join("catalog.sqlite");
        std::fs::write(&path, vec![b'x'; 8192]).unwrap();
        #[expect(
            clippy::needless_collect,
            reason = "both preparations are spawned before the first join, so they run at once"
        )]
        let threads: Vec<_> = (0..2)
            .map(|_| {
                let path = path.clone();
                std::thread::spawn(move || Catalog::prepare(&path, versions(), rules).map(|c| c.rebuilt().is_some()))
            })
            .collect();
        let moved: Vec<bool> = threads.into_iter().map(|t| t.join().unwrap().unwrap()).collect();
        assert_eq!(moved.iter().filter(|m| **m).count(), 1, "{moved:?}");
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    under_both_rules!(
        two_preparations_of_one_catalog_move_it_aside_once,
        two_preparations_of_one_catalog_move_it_aside_once_windows,
        two_preparations_of_one_catalog_move_it_aside_once_posix
    );

    fn a_memory_catalog_takes_no_lock_file(rules: PathRules) {
        let c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        assert!(c.rebuilt().is_none());
        assert!(!Path::new(":memory:.lock").exists());
    }

    under_both_rules!(
        a_memory_catalog_takes_no_lock_file,
        a_memory_catalog_takes_no_lock_file_windows,
        a_memory_catalog_takes_no_lock_file_posix
    );

    /// A fingerprint in the real format (`TAKEN_ZONE_QUERY`: four offsets in seconds) that no zone has: every offset is past
    /// the widest real one, 14 hours (50400 s).
    const NO_ZONE: &str = "-99999,-99999,-99999,-99999";

    fn a_changed_zone_computes_utc_taken_times_again_from_their_instants(rules: PathRules) {
        let (mut c, _) = one_file(rules);
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let item = next_work(&c);
        let instant = 1_714_557_600;
        store_taken(&mut c, &item, Some(Taken::Utc(instant)));

        // A `taken` left from another zone, and a fingerprint no zone has (a UTC system's own is "0,0,0,0", so a
        // numeric stand-in could match it and hide the change): the next prepare recomputes it.
        assert_eq!(c.conn.execute("UPDATE analysis SET taken = 0 WHERE file_id = 1", []).unwrap(), 1);
        assert_eq!(c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'taken_zone'", [NO_ZONE]).unwrap(), 1);
        set_taken_zone(&c.conn).unwrap();
        assert_eq!(taken_columns(&c), (Some(local_of(&c, instant)), Some(instant)));
        let current: String = c.conn.query_row(TAKEN_ZONE_QUERY, [], |r| r.get(0)).unwrap();
        let stored: String =
            c.conn.query_row("SELECT value FROM meta WHERE key = 'taken_zone'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, current);
        assert_eq!(current.split(',').count(), 4);
    }

    under_both_rules!(
        a_changed_zone_computes_utc_taken_times_again_from_their_instants,
        a_changed_zone_computes_utc_taken_times_again_from_their_instants_windows,
        a_changed_zone_computes_utc_taken_times_again_from_their_instants_posix
    );

    fn a_camera_clock_is_not_changed_by_a_changed_zone(rules: PathRules) {
        let (mut c, _) = one_file(rules);
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let item = next_work(&c);
        store_taken(&mut c, &item, Some(Taken::Wall(1_700_000_000)));
        assert_eq!(c.conn.execute("UPDATE meta SET value = ?1 WHERE key = 'taken_zone'", [NO_ZONE]).unwrap(), 1);
        set_taken_zone(&c.conn).unwrap();
        assert_eq!(taken_columns(&c), (Some(1_700_000_000), None));
    }

    under_both_rules!(
        a_camera_clock_is_not_changed_by_a_changed_zone,
        a_camera_clock_is_not_changed_by_a_changed_zone_windows,
        a_camera_clock_is_not_changed_by_a_changed_zone_posix
    );

    fn prepare_records_the_zone_its_utc_times_were_computed_with(rules: PathRules) {
        let c = Catalog::prepare(Path::new(":memory:"), versions(), rules).unwrap();
        let current: String = c.conn.query_row(TAKEN_ZONE_QUERY, [], |r| r.get(0)).unwrap();
        let stored: String =
            c.conn.query_row("SELECT value FROM meta WHERE key = 'taken_zone'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, current);
    }

    under_both_rules!(
        prepare_records_the_zone_its_utc_times_were_computed_with,
        prepare_records_the_zone_its_utc_times_were_computed_with_windows,
        prepare_records_the_zone_its_utc_times_were_computed_with_posix
    );

    fn a_new_import_version_redoes_everything(rules: PathRules) {
        let (mut c, _) = one_file(rules);
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let item = next_work(&c);
        analyzed(&mut c, &item);
        // As an older build left it: its import version, and analyses made by it.
        raw::older_import_version(&c);
        let (pending, seq) = state(&c, item.id);
        assert!(!pending, "current for that build");
        raw::start_import_version(&c);
        let (pending, after) = state(&c, item.id);
        assert!(pending && after > seq);
        // Done once.
        raw::start_import_version(&c);
        assert_eq!(raw::file_seq(&c, item.id), after);
    }

    under_both_rules!(
        a_new_import_version_redoes_everything,
        a_new_import_version_redoes_everything_windows,
        a_new_import_version_redoes_everything_posix
    );

    fn a_round_with_nothing_to_import_reads_one_index(rules: PathRules) {
        let (c, _) = one_file(rules);
        // The import's list is the roots' files: the fixture's folder is the root.
        assert!(c.add_root(&p(rules, r"D:\x")).unwrap());
        let plan = raw::query_plan(&c, &pending_import_sql(&RootSet::new(&all_roots(&c))), []);
        assert!(plan.contains("USING INDEX files_to_import") && !plan.contains("TEMP B-TREE"), "{plan}");
        // The Retry of the import's failures reads them from their partial index, not from every analysis.
        let retry = raw::query_plan(&c, crate::ledger::IMPORT_RETRY, []);
        assert!(retry.contains("analysis_failed"), "{retry}");
    }

    under_both_rules!(
        a_round_with_nothing_to_import_reads_one_index,
        a_round_with_nothing_to_import_reads_one_index_windows,
        a_round_with_nothing_to_import_reads_one_index_posix
    );

    /// A migration that keeps no copy needs the same little room whatever the catalog's size; one that keeps a copy needs
    /// twice the file.
    #[test]
    fn a_migration_needs_twice_the_file_only_to_keep_a_copy() {
        let dir = run_folder(SCRATCH, "migration-room").unwrap();
        let path = dir.join("catalog.sqlite");
        let len: u64 = 64 * u64::MIB;
        std::fs::File::create(&path).unwrap().set_len(len).unwrap();
        let fits = |keeps_copy: bool, free: u64| {
            super::ensure_room_to_migrate(&path, keeps_copy, Some(&move |_: &std::path::Path| Some(free))).is_ok()
        };
        assert!(fits(true, 2 * len) && !fits(true, 2 * len - 1));
        assert!(fits(false, super::ADDITIVE_ROOM) && !fits(false, super::ADDITIVE_ROOM - 1));
        assert!(
            super::ensure_room_to_migrate(&path, false, Some(&|_: &std::path::Path| None)).is_ok(),
            "unknown space"
        );
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }

    /// A `VACUUM` makes the new file as a temporary one and then writes it through the catalog's log: each volume has room
    /// for its part, and one volume for both.
    #[test]
    fn a_vacuum_needs_room_for_its_temporary_file_and_its_log() {
        let space = |total, free| Some(pg_platform::volume::Space { total, free });
        let has_room = |catalog, temp| super::vacuum_has_room(Some(100), catalog, temp);
        assert!(has_room(space(1000, 200), space(1000, 200)), "one volume, room for both");
        assert!(!has_room(space(1000, 199), space(1000, 199)), "one volume, room for one");
        assert!(!has_room(space(1000, 200), space(1000, 199)), "the free bytes moved between the two reads of it");
        assert!(has_room(space(1000, 100), space(500, 100)), "two volumes, each with room for its part");
        assert!(!has_room(space(1000, 100), space(500, 99)), "no room for the temporary file");
        assert!(!has_room(space(1000, 99), space(500, 100)), "no room for the log");
        assert!(has_room(None, None), "unknown space goes ahead");
        assert!(!has_room(space(1000, 99), None), "a known volume is asked all the same");
    }

    /// A `VACUUM` that can't run (another connection reads) fails nothing: the mark stays, and the next start runs it.
    #[test]
    fn a_vacuum_that_fails_leaves_the_mark_for_the_next_start() {
        let rules = pg_platform::native::PATH_RULES;
        let dir = run_folder(SCRATCH, "vacuum-fails").unwrap();
        let path = dir.join("catalog.sqlite");
        drop(Catalog::prepare(&path, versions(), rules).unwrap());
        let conn = raw::on_disk(&path);
        conn.execute_batch("PRAGMA busy_timeout = 0; UPDATE meta SET value = 1 WHERE key = 'vacuum_owed';").unwrap();
        let reader = raw::on_disk(&path);
        reader.execute_batch("BEGIN; SELECT count(*) FROM files;").unwrap();
        // A write lock the VACUUM can't get while the reader's snapshot is open.
        conn.execute_batch("BEGIN IMMEDIATE;").unwrap();
        let other = raw::on_disk(&path);
        other.execute_batch("PRAGMA busy_timeout = 0;").unwrap();
        super::vacuum_if_owed(&other, Some(&path), true, &crate::progress::UNWATCHED).unwrap();
        let owed: i64 = other.query_row("SELECT value FROM meta WHERE key = 'vacuum_owed'", [], |r| r.get(0)).unwrap();
        assert_eq!(owed, 1, "kept for the next start");
        conn.execute_batch("COMMIT;").unwrap();
        reader.execute_batch("COMMIT;").unwrap();
        drop((conn, reader));
        super::vacuum_if_owed(&other, Some(&path), true, &crate::progress::UNWATCHED).unwrap();
        let owed: i64 = other.query_row("SELECT value FROM meta WHERE key = 'vacuum_owed'", [], |r| r.get(0)).unwrap();
        assert_eq!(owed, 0, "done once nothing holds the file");
        drop(other);
        pg_testkit::remove_app_folder(&dir).expect("the scratch folder is removed");
    }
}
