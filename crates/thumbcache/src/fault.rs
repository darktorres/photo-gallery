//! Where the tests of the crates that fill the cache ask it to fail (the `fault` feature): its file is changed so that its
//! stores, its forgets or its reads are refused, as a full disk, a locked file or a damaged one would refuse them, or so
//! that one file's rows don't read. The pass gets the cache's own error back.

use std::path::Path;

/// From now on, every thumbnail the cache in `cache_file` is asked to keep is refused. The trigger is in that file
/// alone, so a test that asks for it touches no other cache.
pub fn refuse_stores(cache_file: &Path) -> rusqlite::Result<()> {
    rusqlite::Connection::open(cache_file)?.execute_batch(
        "CREATE TRIGGER refuse_data BEFORE INSERT ON data
         BEGIN SELECT RAISE(ABORT, 'the cache refuses the thumbnail'); END;",
    )?;
    Ok(())
}

/// From now on, no thumbnail the cache in `cache_file` holds can be dropped, until [`allow_forgets`]: each delete of an
/// entry is refused, as [`refuse_stores`] refuses each store.
pub fn refuse_forgets(cache_file: &Path) -> rusqlite::Result<()> {
    rusqlite::Connection::open(cache_file)?.execute_batch(
        "CREATE TRIGGER refuse_forgets BEFORE DELETE ON entries
         BEGIN SELECT RAISE(ABORT, 'the cache refuses to forget'); END;",
    )
}

/// Undoes [`refuse_forgets`] on `cache_file`.
pub fn allow_forgets(cache_file: &Path) -> rusqlite::Result<()> {
    rusqlite::Connection::open(cache_file)?.execute_batch("DROP TRIGGER refuse_forgets")
}

/// From now on, every read of the cache in `cache_file` fails: its `data` table is gone, so a thumbnail is not there to
/// read. A test of the reader's fallback asks for it (the owner's file alone is opened; no other crate opens the cache).
pub fn break_reads(cache_file: &Path) -> rusqlite::Result<()> {
    rusqlite::Connection::open(cache_file)?.execute_batch("DROP TABLE data")
}

/// The marks of the cache in `cache_file` (`checked`: how far each height was looked at) are away until [`mend_marks`]: a
/// pass can't read where to start, as one couldn't from a damaged file.
pub fn break_marks(cache_file: &Path) -> rusqlite::Result<()> {
    rusqlite::Connection::open(cache_file)?.execute_batch("ALTER TABLE checked RENAME TO checked_away")
}

/// Undoes [`break_marks`] on `cache_file`.
pub fn mend_marks(cache_file: &Path) -> rusqlite::Result<()> {
    rusqlite::Connection::open(cache_file)?.execute_batch("ALTER TABLE checked_away RENAME TO checked")
}

/// The JPEG of every thumbnail of file `file_id` in `cache_file` is a value its column doesn't hold (a text): the rows are
/// there and don't read. Returns how many.
pub fn spoil_jpegs(cache_file: &Path, file_id: i64) -> rusqlite::Result<usize> {
    rusqlite::Connection::open(cache_file)?
        .execute("UPDATE data SET jpeg = 'text' WHERE id IN (SELECT id FROM entries WHERE file_id = ?1)", [file_id])
}

/// The time every entry of file `file_id` in `cache_file` was made from is a value its column doesn't hold (a text).
/// Returns how many.
pub fn spoil_times(cache_file: &Path, file_id: i64) -> rusqlite::Result<usize> {
    rusqlite::Connection::open(cache_file)?
        .execute("UPDATE entries SET mtime = 'text' WHERE file_id = ?1", [file_id])
}

/// Undoes [`refuse_stores`] on `cache_file`.
pub fn allow_stores(cache_file: &Path) -> rusqlite::Result<()> {
    rusqlite::Connection::open(cache_file)?.execute_batch("DROP TRIGGER refuse_data")?;
    Ok(())
}
