//! The merge of a database's write-ahead log into its file, read one way for every owner: SQLite reports a merge that a
//! reader's pages kept from finishing as a result row, not as an error, so the row's busy column is the answer.

use rusqlite::Connection;

/// The outcome of [`merge_wal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Merge {
    /// The whole log is in the file, and the log is empty.
    Complete,
    /// A reader kept the merge from finishing: the log is not merged. The file is whole regardless (its changes stay in the
    /// log, which the next merge takes).
    Busy,
}

/// Merges the whole write-ahead log of `conn`'s database into its file and empties the log (`wal_checkpoint(TRUNCATE)`).
/// The error is SQLite's failure to run it; a merge that did not finish is [`Merge::Busy`].
pub fn merge_wal(conn: &Connection) -> rusqlite::Result<Merge> {
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    Ok(if busy == 0 { Merge::Complete } else { Merge::Busy })
}
