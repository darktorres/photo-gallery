//! A file looked up: by id (its path, its folder, whether it is gone, what a queued write or a crop needs of it), by
//! path, or under a folder; and the catalog's counts (`status`). Methods of `Catalog`.

use std::collections::BTreeMap;
use std::rc::Rc;

use rusqlite::types::{Type, Value};
use rusqlite::{OptionalExtension, params};

use pg_model::format::Format;
use pg_model::ids::{FileId, FileIdentity, FileStamp};
use pg_model::location::Location;
use pg_model::media::Kind;
use pg_model::name::Name;
use pg_model::orientation::Orientation;
use pg_model::path::PathArena;
use pg_model::turns::Turns;

use crate::core::Catalog;
use crate::current::{CURRENT_BATCH, CURRENT_ROWS, IS_CURRENT, query_current};
use crate::error::Result;
use crate::types::{CatalogCounts, CropGap, CropSource, Listed, WriteTarget, stored_location, under_params};

/// The folder of the link a file is read through (`file_link!`), its volume's serial and its stored place, by the file's
/// id (`f.id`); the caller adds the condition.
const FOLDER_OF_FILE: &str = concat!(
    "SELECT v.serial, fo.path FROM files f JOIN links l ON l.id = ",
    file_link!("f"),
    " JOIN folders fo ON fo.id = l.folder_id JOIN volumes v ON v.id = fo.volume"
);

impl Catalog {
    /// Whether the file is still as it was listed, with no write of the app's into it in progress: only then is what
    /// a pass read from it kept. Otherwise it is left as it is, due again (a changed file is stale; a file whose
    /// metadata the app is rewriting may be read part-written).
    pub fn is_current(&self, id: FileId, listed: &Listed) -> Result<bool> {
        let mut stmt = self.conn.prepare_cached(IS_CURRENT)?;
        query_current(&mut stmt, id, listed)
    }

    /// [`Catalog::is_current`] for each of `files`, in their order: one read per `CURRENT_BATCH` of them, not one per
    /// file. The thumbnails' writer checks a batch of its results this way, on the thread that stores them.
    pub fn currents(&self, files: &[(FileId, Listed)]) -> Result<Vec<bool>> {
        let mut out = Vec::with_capacity(files.len());
        let mut stmt = self.conn.prepare_cached(CURRENT_ROWS)?;
        for batch in files.chunks(CURRENT_BATCH) {
            let ids: Vec<Value> = batch.iter().map(|(id, _)| Value::Integer(id.get())).collect();
            let rows: BTreeMap<i64, (u64, i64, Turns, i64)> = stmt
                .query_map([Rc::new(ids)], |r| {
                    Ok((r.get(0)?, (r.get(1)?, r.get(2)?, Turns::of(r.get(3)?), r.get(4)?)))
                })?
                .collect::<rusqlite::Result<_>>()?;
            out.extend(batch.iter().map(|(id, listed)| {
                rows.get(&id.get()).is_some_and(|&(size, mtime, turns, content_gen)| {
                    size == listed.size
                        && mtime == listed.mtime
                        && turns == listed.turns
                        && content_gen == listed.content_gen
                })
            }));
        }
        Ok(out)
    }

    /// Whether the file can't be written: it is missing from the catalog, or no longer listed.
    pub fn file_gone(&self, file_id: FileId) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT coalesce((SELECT missing FROM files WHERE id = ?1), 1)",
            [file_id.get()],
            |r| r.get(0),
        )?)
    }

    /// The folder the file is in, as the catalog has it (the folder of the link it is read through, `file_link!`); `None`
    /// if there is no such file. A failed query is an error, and so is a stored folder place that does not read (a
    /// damaged row), which is not the same as no folder.
    pub fn file_folder(&self, file_id: FileId) -> Result<Option<Location>> {
        self.folder_of_file(file_id, "")
    }

    /// The folder the file is in while the library shows it (present); `None` for a file gone, or missing.
    pub fn present_file_folder(&self, file_id: FileId) -> Result<Option<Location>> {
        self.folder_of_file(file_id, " AND f.missing = 0")
    }

    /// The folder of the link file `file_id` is read through, with `and` added to the statement's condition.
    fn folder_of_file(&self, file_id: FileId, and: &str) -> Result<Option<Location>> {
        let row: Option<(i64, Vec<u8>)> = self
            .conn
            .query_row(&format!("{FOLDER_OF_FILE} WHERE f.id = ?1{and}"), [file_id.get()], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        row.map(|(serial, bytes)| stored_location(self.rules, serial, &bytes)).transpose()
    }

    /// Where a file is: the folder and name of the link it is read through (`file_link!`), exact. `None` when the catalog
    /// has no such file.
    pub fn file_location(&self, file_id: FileId) -> Result<Option<Location>> {
        let row: Option<(i64, Vec<u8>, Vec<u8>)> = self
            .conn
            .query_row(
                concat!(
                    "SELECT v.serial, fo.path, l.name FROM files f JOIN links l ON l.id = ",
                    file_link!("f"),
                    " JOIN folders fo ON fo.id = l.folder_id JOIN volumes v ON v.id = fo.volume WHERE f.id = ?1"
                ),
                [file_id.get()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        row.map(|(serial, folder, name)| self.file_location_of(serial, &folder, &name)).transpose()
    }

    /// The stamp of a file: its identity, size and mtime, as the catalog holds them. `None` for an unknown file, and for a
    /// displaced row (no identity: `volume` is NULL).
    pub fn stamp_of(&self, file_id: FileId) -> Result<Option<FileStamp>> {
        let row: Option<(i64, i64, i64, i64)> = self
            .conn
            .query_row(
                "SELECT v.serial, f.file_ref, f.size, f.mtime FROM files f JOIN volumes v ON v.id = f.volume
                 WHERE f.id = ?1",
                [file_id.get()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        Ok(row.map(|(volume, file_ref, size, mtime)| FileStamp {
            identity: FileIdentity::new(volume.cast_unsigned(), file_ref.cast_unsigned()),
            size,
            mtime,
        }))
    }

    /// The file a stamp names, if it is still that file in the catalog: a row with the same identity, size and mtime that
    /// isn't missing. A different file that reuses the identity has other bytes or a later time, so it is not matched.
    /// Ids are not used, so a rebuilt or a new catalog finds the file by what it is.
    pub fn find_by_stamp(&self, stamp: FileStamp) -> Result<Option<FileId>> {
        let id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM files WHERE volume = (SELECT id FROM volumes WHERE serial = ?1) AND file_ref = ?2
                   AND size = ?3 AND mtime = ?4 AND missing = 0",
                params![
                    crate::convert::identity_to_sql(stamp.identity.volume),
                    crate::convert::identity_to_sql(stamp.identity.file_index),
                    stamp.size,
                    stamp.mtime,
                ],
                |r| r.get(0),
            )
            .optional()?;
        Ok(id.map(FileId::new))
    }

    /// A file's location from its folder's (its volume's serial and its stored place) and its name's bytes.
    pub(crate) fn file_location_of(&self, serial: i64, folder: &[u8], name: &[u8]) -> Result<Location> {
        Ok(stored_location(self.rules, serial, folder)?.child(&Name::from_raw(name)))
    }

    /// What a queued write needs of its file: its location, its analyzed format, and its kind, each read at the row (a
    /// format or a kind that doesn't read is a damaged row, and an error).
    pub fn write_target(&self, file_id: FileId) -> Result<WriteTarget> {
        let (serial, folder, name, format, kind): (i64, Vec<u8>, Vec<u8>, Option<Format>, Kind) = self.conn.query_row(
            concat!(
                "SELECT v.serial, fo.path, l.name, a.format, f.kind FROM files f JOIN links l ON l.id = ",
                file_link!("f"),
                " JOIN folders fo ON fo.id = l.folder_id JOIN volumes v ON v.id = fo.volume
                 LEFT JOIN analysis a ON a.file_id = f.id WHERE f.id = ?1"
            ),
            [file_id.get()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, crate::types::format_at(r, 3)?, crate::types::kind_at(r, 4)?)),
        )?;
        Ok(WriteTarget { location: self.file_location_of(serial, &folder, &name)?, format, kind })
    }

    /// The present file at a location (on Windows: any case, as NTFS compares names). Ties (one name in two spellings in
    /// one folder, a case-sensitive folder) give the lowest id.
    pub fn file_by_location(&self, file: &Location) -> Result<Option<FileId>> {
        let Some((folder, name)) = file.split_last() else { return Ok(None) };
        // The present links of the folder's merged key (every volume's copy of it) whose name has this name's key (equal
        // under the rules: `links_mn`), by their file's id; then the one in this location's folder by the rules (the same
        // volume).
        let mut stmt = self.conn.prepare_cached(
            "SELECT l.file_id, v.serial, fo.path FROM links l INDEXED BY links_mn JOIN folders fo ON fo.id = l.folder_id
               JOIN volumes v ON v.id = fo.volume
             WHERE l.mid = (SELECT id FROM mfolders WHERE key = ?1) AND l.missing = 0
               AND path_name_key(l.name) = ?2
             ORDER BY l.file_id",
        )?;
        let rows = stmt.query_map(params![self.rules.folder_key(folder.parts()), self.rules.name_key(&name)], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?))
        })?;
        for row in rows {
            let (id, serial, stored_folder) = row?;
            // A damaged folder row is an error, as `file_folder` makes it: a file that may be the one is not skipped.
            if self.rules.same_location(&stored_location(self.rules, serial, &stored_folder)?, &folder) {
                return Ok(Some(FileId::new(id)));
            }
        }
        Ok(None)
    }

    /// The present files in a folder and its subfolders.
    pub fn files_under(&self, folder: &Location) -> Result<Vec<FileId>> {
        let mut stmt = self.conn.prepare(concat!(
            "SELECT DISTINCT file_id FROM links WHERE missing = 0 AND folder_id IN (",
            under_root!(),
            ")"
        ))?;
        let under = under_params(self.rules, folder);
        let ids: Vec<i64> =
            stmt.query_map(params![under.key, under.upper], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(ids.into_iter().map(FileId::new).collect())
    }

    /// What cropping a file's borders off needs: its borders as found in the file as it was analyzed (`size`,
    /// `mtime`: the caller checks the file is still that one), its path added to `paths`. `None` when it has none to
    /// crop: none found, marked as not a border, rejected (a verdict of reject: the list may be older than the verdict,
    /// so this is checked here), or not looked for in the file as it is.
    ///
    /// Gated (D32) on the import's and the borders' steps: its flags (`pending`, `borders_due`) are read as they stand.
    pub fn crop_source(&self, file_id: FileId, paths: &mut PathArena) -> Result<Option<CropSource>> {
        self.gate(crate::upgrade::Need::Crops)?;
        Ok(self
            .conn
            .prepare_cached(concat!(
                "SELECT (SELECT path FROM folders WHERE id = l.folder_id), l.name, f.size, f.mtime,
                        a.format, a.orientation, a.width, a.height, a.cut_left, a.cut_top, a.cut_right, a.cut_bottom,
                        (SELECT v.serial FROM folders fo JOIN volumes v ON v.id = fo.volume WHERE fo.id = l.folder_id)
                 FROM files f JOIN analysis a ON a.file_id = f.id",
                work_link!(),
                "WHERE f.id = ?1 AND f.missing = 0 AND f.pending = 0 AND f.borders_due = 0
                   AND a.size = f.size AND a.mtime = f.mtime AND a.content_gen = f.content_gen
                   AND a.cut_left + a.cut_top + a.cut_right + a.cut_bottom > 0
                   AND NOT EXISTS(SELECT 1 FROM border_marks WHERE file_id = f.id)
                   AND NOT EXISTS(SELECT 1 FROM verdicts WHERE file_id = f.id AND verdict = 1)"
            ))?
            .query_row([file_id.get()], |r| {
                let (orientation, w, h): (Orientation, u32, u32) =
                    (Orientation::from_tag(r.get(5)?), r.get(6)?, r.get(7)?);
                let (width, height) = if orientation.swaps_axes() { (h, w) } else { (w, h) };
                let code = r.get_ref(4)?.as_i64()?;
                let format = Format::from_code(code).ok_or_else(|| {
                    rusqlite::Error::FromSqlConversionFailure(
                        4,
                        Type::Integer,
                        format!("unknown image format code {code}").into(),
                    )
                })?;
                let (folder, name) = (r.get_ref(0)?.as_blob()?, r.get_ref(1)?.as_blob()?);
                let sep = self.rules.sep_byte();
                Ok(CropSource {
                    volume: r.get::<_, i64>(12)?.cast_unsigned(),
                    place: paths.push_parts(&[folder, &[sep], name]),
                    size: r.get(2)?,
                    mtime: r.get(3)?,
                    format,
                    width,
                    height,
                    cut: [r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?],
                })
            })
            .optional()?)
    }

    /// Why file `file_id` has no crop source ([`Catalog::crop_source`] gives none): whether it is missing, or its row no
    /// longer matches the analysis its borders were found on. A file with nothing to crop is neither.
    pub fn crop_gap(&self, file_id: FileId) -> Result<CropGap> {
        let row: Option<(bool, bool)> = self
            .conn
            .query_row(
                "SELECT f.missing <> 0, a.file_id IS NOT NULL AND (a.size <> f.size OR a.mtime <> f.mtime)
                 FROM files f LEFT JOIN analysis a ON a.file_id = f.id WHERE f.id = ?1",
                [file_id.get()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((missing, changed)) => CropGap { missing, changed },
            None => CropGap { missing: true, changed: false },
        })
    }

    /// The counts, read from the counts row in one snapshot (`counts.rs`, D22), so they agree with each other while a scan
    /// writes. The pairs are the one count still made by a query: their bands (D22) are not made yet.
    ///
    /// **Known gap during an Upgrade (BOUNDED_MEMORY_PLAN 2.5, D8).** `pending` is the count of the stored flag `pending = 1`
    /// (`counts_files_updated`). While the import's Pass A runs, a file it finds stale is set to 2, not 1, and a 2 is not
    /// counted; Pass B makes it 1 and the count follows. So the line under-reports the import queue until Pass B has run. The
    /// exact count is `pending_now!` per file (`query/src/exact.rs`), a test of every file row, not one row read, so it is not
    /// made here: the counts row stays exact for the stored flags, and the gap closes when Pass B lands.
    pub fn status(&self) -> Result<CatalogCounts> {
        let snapshot = self.conn.unchecked_transaction()?;
        let row = crate::counts::read(&snapshot)?;
        Ok(CatalogCounts {
            files: row.present,
            missing: row.files.saturating_sub(row.present),
            analyzed: row.analyzed,
            failed: row.failed,
            pending: row.pending,
            pdq_pairs: snapshot.query_row("SELECT count(*) FROM present_pdq_pairs", [], |r| r.get::<_, u64>(0))?,
            queued_writes: row.writes,
            failed_writes: row.writes_failed,
        })
    }

    /// The counts as they were before the counts row (2.6): each a query over the catalog's tables. SQLite picks an index
    /// where one covers a query (the indexes are in `baseline.sql`). A count SQL returns negative is an error (rusqlite's
    /// checked `u64` read). The oracle the tests check `status` against.
    #[cfg(test)]
    pub(crate) fn old_status(&self) -> Result<CatalogCounts> {
        // One read snapshot: the counts agree with each other while a scan writes.
        let snapshot = self.conn.unchecked_transaction()?;
        let one = |sql: &str| -> Result<u64> { Ok(snapshot.query_row(sql, [], |r| r.get(0))?) };
        let files = one("SELECT count(*) FROM files WHERE missing = 0")?;
        let failed = one("SELECT count(*) FROM analysis a CROSS JOIN files f
             WHERE a.error IS NOT NULL AND f.id = a.file_id AND f.missing = 0")?;
        Ok(CatalogCounts {
            files,
            missing: one("SELECT count(*) FROM files WHERE missing <> 0")?,
            // Present files with an analysis that isn't a failure, current or not: the one count that reads them all.
            analyzed: one(
                "SELECT count(*) FROM analysis a JOIN files f ON f.id = a.file_id WHERE f.missing = 0 AND a.error IS NULL",
            )?,
            failed,
            pending: one("SELECT count(*) FROM files WHERE missing = 0 AND pending = 1")?,
            pdq_pairs: one("SELECT count(*) FROM present_pdq_pairs")?,
            queued_writes: one("SELECT count(*) FROM file_writes")?,
            failed_writes: one("SELECT count(*) FROM file_writes WHERE error IS NOT NULL")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::one_file;
    use pg_model::rules::PathRules;
    use pg_model::turns::Turns;

    /// `currents` is `is_current` over a batch, in order: as listed, another size, another rotation, an absent file, and
    /// a batch longer than a read. A write in progress makes a file not current, whatever its listing.
    #[test]
    fn currents_is_is_current_over_a_batch() {
        let (c, _) = one_file(PathRules::Windows);
        let id = FileId::new(1);
        let listed = |size: u64, rotation: u8| Listed { size, mtime: 100, turns: Turns::new(rotation), content_gen: 1 };
        let files = [(id, listed(10, 0)), (id, listed(11, 0)), (id, listed(10, 1)), (FileId::new(9), listed(10, 0))];
        let want: Vec<bool> = files.iter().map(|(f, l)| c.is_current(*f, l).unwrap()).collect();
        assert_eq!(c.currents(&files).unwrap(), want);
        assert_eq!(want, [true, false, false, false]);

        let long: Vec<(FileId, Listed)> =
            (0..2 * CURRENT_BATCH + 1).map(|i| (id, listed(if i % 2 == 0 { 10 } else { 11 }, 0))).collect();
        let answers = c.currents(&long).unwrap();
        assert_eq!(answers.len(), long.len());
        assert!(answers.iter().enumerate().all(|(i, &current)| current == (i % 2 == 0)), "{answers:?}");

        assert_eq!(
            c.conn
                .execute(
                    "INSERT INTO file_writes(file_id, kind, value, queued, temp_volume, temp, temp_value)
                     VALUES (1, 'rotation', 1, 0, (SELECT min(id) FROM volumes), x'00', 1)",
                    [],
                )
                .unwrap(),
            1
        );
        assert_eq!(c.currents(&files[..1]).unwrap(), [false]);
        assert!(!c.is_current(id, &listed(10, 0)).unwrap());
    }
}

#[cfg(test)]
mod stamp_tests {
    use super::*;
    use crate::test_support::one_file;
    use pg_model::ids::FileStamp;
    use pg_model::rules::PathRules;

    /// The one test file: identity (volume 1, file reference 1), 10 bytes, modified at 100.
    fn the_file() -> FileStamp {
        FileStamp { identity: FileIdentity::new(1, 1), size: 10, mtime: 100 }
    }

    #[test]
    fn a_stamp_names_its_file_while_it_is_still_that_file() {
        let (c, _) = one_file(PathRules::Windows);
        assert_eq!(c.stamp_of(FileId::new(1)).unwrap(), Some(the_file()));
        assert_eq!(c.find_by_stamp(the_file()).unwrap(), Some(FileId::new(1)));
    }

    #[test]
    fn a_reused_identity_is_a_different_file() {
        let (c, _) = one_file(PathRules::Windows);
        assert_eq!(c.find_by_stamp(FileStamp { size: 11, ..the_file() }).unwrap(), None, "other bytes");
        assert_eq!(c.find_by_stamp(FileStamp { mtime: 101, ..the_file() }).unwrap(), None, "a later time");
    }

    #[test]
    fn a_renamed_file_keeps_its_stamp() {
        let (c, _) = one_file(PathRules::Windows);
        assert_eq!(c.conn.execute("UPDATE links SET name = ?1 WHERE file_id = 1", [&b"renamed.jpg"[..]]).unwrap(), 1);
        assert_eq!(c.find_by_stamp(the_file()).unwrap(), Some(FileId::new(1)));
    }

    #[test]
    fn a_missing_file_is_not_selected() {
        let (c, _) = one_file(PathRules::Windows);
        assert_eq!(c.conn.execute("UPDATE links SET missing = 1 WHERE file_id = 1", []).unwrap(), 1);
        assert_eq!(c.find_by_stamp(the_file()).unwrap(), None);
    }

    #[test]
    fn a_displaced_row_has_no_stamp() {
        let (c, _) = one_file(PathRules::Windows);
        c.conn
            .execute_batch(
                "UPDATE links SET missing = 1 WHERE file_id = 1;
                 UPDATE files SET volume = NULL, file_ref = NULL WHERE id = 1;",
            )
            .unwrap();
        assert_eq!(c.stamp_of(FileId::new(1)).unwrap(), None);
        assert_eq!(c.find_by_stamp(the_file()).unwrap(), None);
    }

    #[test]
    fn a_stamp_finds_its_file_by_identity_whatever_its_row_id() {
        // The same file, with file reference 2, is row 1 here: a stamp that names it finds row 1, not an id it had before.
        let (c, _) = one_file(PathRules::Windows);
        assert_eq!(c.conn.execute("UPDATE files SET file_ref = 2 WHERE id = 1", []).unwrap(), 1);
        assert_eq!(
            c.find_by_stamp(FileStamp { identity: FileIdentity::new(1, 2), size: 10, mtime: 100 }).unwrap(),
            Some(FileId::new(1))
        );
    }
}
