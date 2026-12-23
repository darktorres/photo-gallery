//! A SQLite database file's lifecycle, shared by the catalog and the thumbnail cache, each of which keeps its own policy
//! (the catalog migrates, rebuilds and carries its rows; the cache starts over):
//! - the shape of a file, compared with the shape a build creates ([`Schema`], [`canonical`], [`Difference`]);
//! - what a file is before anything is written to it, and whose it is ([`judge_conn`], [`Found`], [`Damage`], [`Expected`]);
//! - the lock that orders the processes changing a file's layout, and the holds on an open file ([`Lock`], [`Live`]);
//! - moving a file aside, replacing it and deleting it, with its sidecars ([`move_aside`], [`replace_database`],
//!   [`remove_database`], [`aside_files`]);
//! - the checkpoints of the write-ahead log, with their result rows, and the busy timeout every connection sets
//!   ([`checkpoint`], [`merge_wal`], [`BUSY_TIMEOUT`]);
//! - the progress handler every connection installs, with the cancel check, the statement ticks, the statement profile
//!   (each finished statement's time and rows, for `pg_span::sql_stat`) and the log marks ([`install_progress`],
//!   [`wal_lag_frames`]);
//! - what a statement's row count means to its caller: a number it must be, or any ([`expect_rows`], [`any_rows`]);
//! - the write-lock holder a write transaction names for the watchdog ([`WriteHolder`]);
//! - a connection's page cache: its size, in bytes ([`set_cache_size`], [`cache_size`]), and what it holds, read through
//!   SQLite's C API ([`cache_used`]);
//! - SQLite's process-wide settings, applied before the first connection opens ([`configure_sqlite`]). With the statement
//!   profile's trace callback (`profile`), these are the crate's `unsafe` code.

#![deny(unsafe_code)]

mod cache;
mod config;
mod copy;
mod holder;
mod judge;
mod lock;
mod profile;
mod progress;
mod remove;
mod rows;
mod schema;
mod wal;
mod write_tag;

pub use cache::{cache_size, cache_used, connection_id, set_attached_cache_size, set_cache_size};
pub use config::{STMT_JOURNAL_MEMORY, configure_sqlite, sqlite_configured};
pub use copy::open_copy_wal;
pub use holder::WriteHolder;
pub use judge::{Damage, Expected, Found, judge_conn};
pub use lock::{BUSY_TIMEOUT, Live, Lock};
pub use progress::{
    DEFAULT_WAL_AUTOCHECKPOINT, install_progress, set_wal_autocheckpoint, wal_high_water, wal_lag_frames,
};
pub use remove::{aside_files, move_aside, remove_database, replace_database};
pub use rows::{WrongRowCount, any_rows, expect_rows};
pub use schema::{Difference, Schema, application_id, canonical, user_version};
pub use wal::{Checkpoint, CheckpointMode, Merge, checkpoint, merge_wal, wal_bytes};
#[cfg(feature = "instrumented")]
pub use write_tag::missing_writes_by_tag;
pub use write_tag::{WriteTag, execute_write, guard_writes, write_tag};
