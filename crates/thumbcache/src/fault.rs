//! Where the tests of the crates that fill the cache ask it to refuse its stores (the `fault` feature): the cache's file
//! gets a trigger that aborts every thumbnail write, as a full disk or a locked file would, so the pass gets the store's
//! error back.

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

/// From now on, every read of the cache in `cache_file` fails: its `data` table is gone, so a thumbnail is not there to
/// read. A test of the reader's fallback asks for it (the owner's file alone is opened; no other crate opens the cache).
pub fn break_reads(cache_file: &Path) -> rusqlite::Result<()> {
    rusqlite::Connection::open(cache_file)?.execute_batch("DROP TABLE data")
}

/// Undoes [`refuse_stores`] on `cache_file`.
pub fn allow_stores(cache_file: &Path) -> rusqlite::Result<()> {
    rusqlite::Connection::open(cache_file)?.execute_batch("DROP TRIGGER refuse_data")?;
    Ok(())
}
