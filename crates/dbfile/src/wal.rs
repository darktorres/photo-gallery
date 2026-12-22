//! The checkpoints of a database's write-ahead log, read one way for every owner: SQLite reports a checkpoint that a
//! reader's pages kept from finishing as a result row, not as an error, so the row is the answer. [`checkpoint`] runs one
//! and returns the row with the log's size around it; [`merge_wal`] is the merge of the whole log into the file.

use std::time::{Duration, Instant};

use rusqlite::Connection;

use crate::progress::note_checkpoint;

/// The outcome of [`merge_wal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Merge {
    /// The whole log is in the file, and the log is empty.
    Complete,
    /// A reader kept the merge from finishing: the log is not merged. The file is whole regardless (its changes stay in the
    /// log, which the next merge takes).
    Busy,
}

/// How a checkpoint treats the connections in its way: SQLite's `wal_checkpoint` modes, of those the owners run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckpointMode {
    /// Moves the frames no reader needs, without waiting for anyone.
    Passive,
    /// Waits (the busy timeout) for the writers, moves every frame, then waits for the readers so the next writer starts
    /// the log over.
    Restart,
    /// As `Restart`, and truncates the log file to nothing.
    Truncate,
}

impl CheckpointMode {
    /// The mode's name in the records (`passive`, `restart`, `truncate`).
    pub const fn key(self) -> &'static str {
        match self {
            CheckpointMode::Passive => "passive",
            CheckpointMode::Restart => "restart",
            CheckpointMode::Truncate => "truncate",
        }
    }

    /// The statement that runs it.
    const fn sql(self) -> &'static str {
        match self {
            CheckpointMode::Passive => "PRAGMA wal_checkpoint(PASSIVE)",
            CheckpointMode::Restart => "PRAGMA wal_checkpoint(RESTART)",
            CheckpointMode::Truncate => "PRAGMA wal_checkpoint(TRUNCATE)",
        }
    }

    /// The statement's name while it runs (`pg_span::in_statement`): the thread's note, and the watchdog's.
    const fn statement(self) -> &'static str {
        match self {
            CheckpointMode::Passive => "wal_checkpoint(passive)",
            CheckpointMode::Restart => "wal_checkpoint(restart)",
            CheckpointMode::Truncate => "wal_checkpoint(truncate)",
        }
    }
}

/// What one checkpoint did: SQLite's result row, the log file's size before and after it, and its time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    /// The mode it ran in.
    pub mode: CheckpointMode,
    /// It could not finish: a connection in its way kept it from moving every frame (for `Restart` and `Truncate`, from
    /// waiting out the readers too). Not an error: the frames left are moved by a later checkpoint.
    pub busy: bool,
    /// The frames in the log when it ran; -1 when the database is not in WAL mode.
    pub log_frames: i64,
    /// The frames of the log that are in the file once it ran; -1 when the database is not in WAL mode.
    pub ckpt_frames: i64,
    /// The log file's size before it ran, in bytes (0 with no log file, or in memory).
    pub wal_bytes_before: u64,
    /// The log file's size after it ran, in bytes.
    pub wal_bytes_after: u64,
    /// How long it ran.
    pub time: Duration,
}

impl Checkpoint {
    /// The frames it left in the log: those no checkpoint has moved into the file yet.
    pub fn frames_left(&self) -> u64 {
        u64::try_from(self.log_frames.saturating_sub(self.ckpt_frames)).unwrap_or(0)
    }
}

/// Runs a checkpoint of `conn`'s database in `mode`, as the named statement `wal_checkpoint(<mode>)` on the calling
/// thread, and returns what it did. The file's log marks are updated from its row ([`crate::wal_lag_frames`]). The error
/// is SQLite's failure to run it; a checkpoint that did not finish is `busy`, not an error.
pub fn checkpoint(conn: &Connection, mode: CheckpointMode) -> rusqlite::Result<Checkpoint> {
    let wal_bytes_before = wal_bytes(conn);
    let began = Instant::now();
    let (busy, log_frames, ckpt_frames) = {
        let _statement = pg_span::in_statement(mode.statement());
        conn.query_row(mode.sql(), [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))?
    };
    let time = began.elapsed();
    if let Some(path) = conn.path().filter(|p| !p.is_empty()) {
        note_checkpoint(path, log_frames, ckpt_frames);
    }
    Ok(Checkpoint {
        mode,
        busy: busy != 0,
        log_frames,
        ckpt_frames,
        wal_bytes_before,
        wal_bytes_after: wal_bytes(conn),
        time,
    })
}

/// The size of `conn`'s write-ahead log file in bytes: 0 for an in-memory database, and for a log file that is not there.
pub fn wal_bytes(conn: &Connection) -> u64 {
    let Some(path) = conn.path().filter(|p| !p.is_empty()) else { return 0 };
    std::fs::metadata(format!("{path}-wal")).map_or(0, |m| m.len())
}

/// Merges the whole write-ahead log of `conn`'s database into its file and empties the log (`wal_checkpoint(TRUNCATE)`,
/// through [`checkpoint`]). The error is SQLite's failure to run it; a merge that did not finish is [`Merge::Busy`].
pub fn merge_wal(conn: &Connection) -> rusqlite::Result<Merge> {
    Ok(if checkpoint(conn, CheckpointMode::Truncate)?.busy { Merge::Busy } else { Merge::Complete })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAL file with a table, through a connection with the hooks every connection installs.
    fn wal_file(name: &str) -> (std::path::PathBuf, Connection) {
        let dir = pg_testkit::run_folder("scratch_dbfile", name).unwrap();
        let path = dir.join("wal.sqlite");
        let mut conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        crate::install_progress(&mut conn, None).unwrap();
        crate::set_wal_autocheckpoint(&conn, 0);
        conn.execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1), (2), (3);").unwrap();
        (path, conn)
    }

    /// A checkpoint returns SQLite's row: with nobody in the way, every frame of the log is moved, and the log's frames are
    /// those the commits left. The lag the commits made is gone once it ran.
    #[test]
    fn a_checkpoint_returns_its_row_and_clears_the_lag() {
        let (path, conn) = wal_file("checkpoint-row");
        let key = path.to_str().unwrap().to_owned();
        assert!(wal_lag_frames_of(&key) > 0, "the commits left frames no checkpoint moved");
        let done = checkpoint(&conn, CheckpointMode::Passive).unwrap();
        assert_eq!(done.mode, CheckpointMode::Passive);
        assert!(!done.busy);
        assert!(done.log_frames > 0, "{done:?}");
        assert_eq!(done.ckpt_frames, done.log_frames, "nobody in the way: every frame moved");
        assert_eq!(done.frames_left(), 0);
        assert!(done.wal_bytes_before > 0, "{done:?}");
        assert_eq!(wal_lag_frames_of(&key), 0, "the checkpoint moved what the commits left");
        assert_eq!(conn.execute("INSERT INTO t VALUES (4)", []).unwrap(), 1);
        assert!(wal_lag_frames_of(&key) > 0, "a commit after it is owed again");
        let merged = checkpoint(&conn, CheckpointMode::Truncate).unwrap();
        assert!(!merged.busy);
        assert_eq!(merged.wal_bytes_after, 0, "a truncate empties the log file: {merged:?}");
    }

    /// A reader's snapshot keeps the frames written after it: the checkpoint is not an error, it says what it left.
    #[test]
    fn a_reader_in_the_way_leaves_frames_and_says_so() {
        let (path, conn) = wal_file("checkpoint-reader");
        let reader = Connection::open(&path).unwrap();
        reader.execute_batch("BEGIN; SELECT count(*) FROM t;").unwrap();
        for i in 0..50 {
            assert_eq!(conn.execute("INSERT INTO t VALUES (?1)", [i]).unwrap(), 1);
        }
        let done = checkpoint(&conn, CheckpointMode::Passive).unwrap();
        assert!(done.frames_left() > 0, "the frames after the reader's snapshot stay: {done:?}");
        assert!(wal_lag_frames_of(path.to_str().unwrap()) > 0);
        reader.execute_batch("COMMIT").unwrap();
        assert_eq!(merge_wal(&conn).unwrap(), Merge::Complete);
    }

    /// An in-memory database has no log: its checkpoint runs and reports none.
    #[test]
    fn an_in_memory_database_has_no_log() {
        let conn = Connection::open_in_memory().unwrap();
        let done = checkpoint(&conn, CheckpointMode::Passive).unwrap();
        assert_eq!((done.wal_bytes_before, done.wal_bytes_after), (0, 0));
        assert_eq!(wal_bytes(&conn), 0);
    }

    fn wal_lag_frames_of(path: &str) -> u32 {
        crate::wal_lag_frames(path)
    }
}
