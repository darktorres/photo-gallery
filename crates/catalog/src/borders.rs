//! A file's border sides as detection found them (`border_sides`), and the user's mark that they are not a border
//! (`set_border_mark`, the review). Methods of `Catalog`. The sides are read by the read side's `border_sides_on`
//! (`browse::read`), which the details read in their snapshot.

use pg_model::detection::{self, Detection};
use pg_model::ids::FileId;
use pg_model::verdict::Verdict;
use rusqlite::params;

use crate::core::Catalog;
use crate::current::{IS_CURRENT, query_current};
use crate::error::one_row;
use crate::error::{Error, Result};
use crate::types::{DELETE_FIX, DELETE_VERDICT, SET_FIX, SET_VERDICT};
use crate::work::work_item;
use crate::writers::BordersWriter;

impl Catalog {
    /// Whether a file is in the library now: its row is there and not hidden. A pass checks it before it writes the file.
    pub fn is_present(&self, file_id: FileId) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE id = ?1 AND missing = 0)",
            [file_id.get()],
            |r| r.get(0),
        )?)
    }

    /// A file's borders were cut off in its original (`pg_crop::cut`), which now has the (size, mtime) `after`. The cut is
    /// exact, so the file has no borders left: its detection is stored as none now, with no mark (the review's). Its
    /// analysis was made of the uncut pixels, and its size and mtime no longer match the file's, so the next import
    /// analyzes it again, and the borders pass looks at the cut file once more.
    pub fn borders_cut(&self, file_id: FileId, after: (u64, i64)) -> Result<()> {
        let tx = crate::transaction::write_transaction(&self.conn)?;
        // A file removed from the library since its cut was made (absent, or hidden for a removal) has nothing to record:
        // that is not a failure of anything the user still has.
        let present: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM files WHERE id = ?1 AND missing = 0)", [file_id.get()], |r| {
                r.get(0)
            })?;
        if !present {
            return Ok(());
        }
        // The cut is new content: the file is a content generation up, whatever its mtime says. The file was found present
        // above, in this transaction, so it has generations to step.
        if crate::queue::rewrite_links(&tx, file_id, after)?.is_none() {
            return Err(Error::NotInCatalog { id: file_id.get() });
        }
        // The file as it is now, which the detection is stored for, and the stored size its analysis has (a detection of
        // none has no cut, whatever that size is).
        let item = work_item(&tx, file_id)?.ok_or(Error::NotInCatalog { id: file_id.get() })?;
        let (width, height): (u32, u32) =
            tx.query_row("SELECT width, height FROM analysis WHERE file_id = ?1", [file_id.get()], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        // The store is refused for a file with a write of the app's in progress: the cut is then not recorded, and
        // the import sees the file changed.
        if !query_current(&mut tx.prepare(IS_CURRENT)?, file_id, &item.listed())? {
            return Err(Error::BeingWritten { id: file_id.get() });
        }
        if !BordersWriter::new(&tx)?.store_borders(&item, None, Some(&Detection::none(width, height)))? {
            return Err(Error::OtherBuildsBorders { id: file_id.get() });
        }
        tx.commit()?;
        Ok(())
    }

    /// The sides detection found in a file, as the catalog keeps them. The keys are read in place. A file with more
    /// than detection finds (`detection::MAX_SIDES`) can only be in a damaged catalog: an error.
    pub fn border_sides(&self, file_id: FileId) -> Result<detection::Sides> {
        crate::browse::read::border_sides_on(&self.conn, file_id)
    }

    /// Mark a file's borders as not a border, or take the mark back (the review).
    pub fn set_border_mark(&self, file_id: FileId, marked: bool) -> Result<()> {
        let tx = crate::transaction::durable_transaction(&self.conn)?;
        if marked {
            // A replace always writes exactly one row.
            one_row(
                tx.prepare_cached("INSERT OR REPLACE INTO border_marks(file_id, marked) VALUES (?1, unixepoch())")?
                    .execute([file_id.get()])?,
                "a border mark",
            )?;
        } else {
            // Clearing a mark that is not there is a normal outcome (the review may repeat), so zero rows is not an error.
            let removed = tx.prepare_cached("DELETE FROM border_marks WHERE file_id = ?1")?.execute([file_id.get()])?;
            tracing::debug!(file = file_id.get(), removed, "border.mark.clear");
        }
        tx.commit()?;
        Ok(())
    }

    /// Give a file its verdict (`Some`), or clear it (`None`). The catalog keeps the verdict alone: nothing is queued
    /// for the file, and a set to the verdict the file has changes nothing. The file is the one id, so every link of a
    /// hard-linked photo shares it.
    pub fn set_verdict(&self, file_id: FileId, verdict: Option<Verdict>) -> Result<()> {
        let tx = crate::transaction::durable_transaction(&self.conn)?;
        // Zero rows is a normal outcome here: a set to the verdict the file already has, or a clear of no verdict.
        let changed = match verdict {
            Some(verdict) => tx.prepare_cached(SET_VERDICT)?.execute(params![file_id.get(), verdict.code()])?,
            None => tx.prepare_cached(DELETE_VERDICT)?.execute([file_id.get()])?,
        };
        tracing::debug!(file = file_id.get(), changed, "border.verdict.set");
        tx.commit()?;
        Ok(())
    }

    /// Mark a file as needing work (`true`), or take the mark back (`false`). Like the verdict, the catalog keeps it
    /// alone, and nothing is queued for the file.
    pub fn set_fix(&self, file_id: FileId, marked: bool) -> Result<()> {
        let tx = crate::transaction::durable_transaction(&self.conn)?;
        // Zero rows is a normal outcome here: a repeat set changes nothing (`ON CONFLICT DO NOTHING`), and a clear of a
        // file with no mark deletes nothing.
        let changed = if marked {
            tx.prepare_cached(SET_FIX)?.execute([file_id.get()])?
        } else {
            tx.prepare_cached(DELETE_FIX)?.execute([file_id.get()])?
        };
        tracing::debug!(file = file_id.get(), marked, changed, "border.fix.set");
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::fixtures::{library, under_both_rules};
    use crate::fixture::raw;
    use crate::test_support::changed_since;
    use pg_model::rules::PathRules;

    /// The queued writes of the catalog: a verdict and a fix mark queue none.
    fn queued_writes(c: &Catalog) -> i64 {
        c.conn.query_row("SELECT count(*) FROM file_writes", [], |r| r.get(0)).unwrap()
    }

    under_both_rules!(
        a_verdict_and_a_fix_mark_are_set_and_cleared_and_queue_nothing,
        a_verdict_and_a_fix_mark_are_set_and_cleared_and_queue_nothing_windows,
        a_verdict_and_a_fix_mark_are_set_and_cleared_and_queue_nothing_posix
    );

    fn a_verdict_and_a_fix_mark_are_set_and_cleared_and_queue_nothing(rules: PathRules) {
        let c = library(rules);
        assert_eq!(raw::verdict(&c, 2), None);
        c.set_verdict(FileId::new(2), Some(Verdict::Maybe)).unwrap();
        assert_eq!(raw::verdict(&c, 2), Some(Verdict::Maybe));
        c.set_verdict(FileId::new(2), None).unwrap();
        assert_eq!(raw::verdict(&c, 2), None, "clearing deletes the row");
        c.set_fix(FileId::new(2), true).unwrap();
        assert!(raw::fix_marked(&c, 2));
        c.set_fix(FileId::new(2), false).unwrap();
        assert!(!raw::fix_marked(&c, 2));
        assert_eq!(queued_writes(&c), 0, "neither edit queues a write for the file");
    }

    under_both_rules!(
        a_repeat_of_a_verdict_or_a_fix_mark_stamps_nothing,
        a_repeat_of_a_verdict_or_a_fix_mark_stamps_nothing_windows,
        a_repeat_of_a_verdict_or_a_fix_mark_stamps_nothing_posix
    );

    fn a_repeat_of_a_verdict_or_a_fix_mark_stamps_nothing(rules: PathRules) {
        let c = library(rules);
        // File 1 is a pick marked to fix in the library: setting either again changes nothing, its time included.
        let (_, now) = changed_since(&c, 0);
        let stamped: i64 =
            c.conn.query_row("SELECT updated FROM verdicts WHERE file_id = 1", [], |r| r.get(0)).unwrap();
        c.set_verdict(FileId::new(1), Some(Verdict::Pick)).unwrap();
        c.set_fix(FileId::new(1), true).unwrap();
        assert_eq!(changed_since(&c, now), (vec![], now));
        let again: i64 = c.conn.query_row("SELECT updated FROM verdicts WHERE file_id = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(again, stamped, "a repeat keeps the time of the verdict");
        // Clearing what file 2 does not have, and unmarking it, stamp nothing either.
        c.set_verdict(FileId::new(2), None).unwrap();
        c.set_fix(FileId::new(2), false).unwrap();
        assert_eq!(changed_since(&c, now), (vec![], now));
    }

    under_both_rules!(
        a_verdict_or_a_fix_mark_on_a_file_not_in_the_catalog_is_refused,
        a_verdict_or_a_fix_mark_on_a_file_not_in_the_catalog_is_refused_windows,
        a_verdict_or_a_fix_mark_on_a_file_not_in_the_catalog_is_refused_posix
    );

    /// A write for a file the catalog does not have fails on its foreign key, as a rating's does. Clearing there is
    /// nothing to do, and succeeds.
    fn a_verdict_or_a_fix_mark_on_a_file_not_in_the_catalog_is_refused(rules: PathRules) {
        let c = library(rules);
        assert!(c.set_verdict(FileId::new(999), Some(Verdict::Pick)).is_err());
        assert!(c.set_fix(FileId::new(999), true).is_err());
        assert!(c.set_verdict(FileId::new(999), None).is_ok());
        assert!(c.set_fix(FileId::new(999), false).is_ok());
    }

    under_both_rules!(
        a_file_rejected_after_its_borders_were_found_is_not_cropped,
        a_file_rejected_after_its_borders_were_found_is_not_cropped_windows,
        a_file_rejected_after_its_borders_were_found_is_not_cropped_posix
    );

    /// The list may still hold a file rejected since, so the crop reads the verdict itself: a rejected file has no crop
    /// source and is no gap (nothing to crop, as a marked file has none), while a maybe is cropped as before.
    fn a_file_rejected_after_its_borders_were_found_is_not_cropped(rules: PathRules) {
        let c = library(rules);
        assert_eq!(
            c.conn
                .execute(
                    "UPDATE analysis SET orientation = 1, cut_left = 1, cut_top = 2, cut_right = 3, cut_bottom = 4 WHERE file_id = 1",
                    [],
                )
                .unwrap(),
            1
        );
        let mut paths = pg_model::path::PathArena::default();
        c.set_verdict(FileId::new(1), Some(Verdict::Maybe)).unwrap();
        assert!(c.crop_source(FileId::new(1), &mut paths).unwrap().is_some(), "a maybe is cropped");
        c.set_verdict(FileId::new(1), Some(Verdict::Reject)).unwrap();
        assert!(c.crop_source(FileId::new(1), &mut paths).unwrap().is_none(), "a rejected file is not rewritten");
        let gap = c.crop_gap(FileId::new(1)).unwrap();
        assert!(!gap.missing && !gap.changed, "a rejected file is nothing to crop, not a gap");
    }
}
