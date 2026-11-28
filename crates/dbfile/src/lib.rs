//! A SQLite database file's lifecycle, shared by the catalog and the thumbnail cache, each of which keeps its own policy
//! (the catalog migrates, rebuilds and carries its rows; the cache starts over):
//! - the shape of a file, compared with the shape a build creates ([`Schema`], [`canonical`], [`Difference`]);
//! - what a file is before anything is written to it, and whose it is ([`judge_conn`], [`Found`], [`Damage`], [`Expected`]);
//! - the lock that orders the processes changing a file's layout, and the holds on an open file ([`Lock`], [`Live`]);
//! - moving a file aside, replacing it and deleting it, with its sidecars ([`move_aside`], [`replace_database`],
//!   [`remove_database`]);
//! - the merge of the write-ahead log into the file, and the busy timeout every connection sets ([`merge_wal`],
//!   [`BUSY_TIMEOUT`]).

#![forbid(unsafe_code)]

use std::time::Duration;

mod copy;
mod judge;
mod lock;
mod remove;
mod schema;
mod wal;

/// How long a connection to a database file waits for another connection's lock before it fails with "database is
/// locked": the busy timeout every connection sets (the catalog's `apply_settings` and read-only open, the cache's writer
/// and readers). The file lock's retries ([`Lock`], [`Live`]) are derived from it.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

pub use copy::open_copy_wal;
pub use judge::{Damage, Expected, Found, judge_conn};
pub use lock::{Live, Lock};
pub use remove::{move_aside, remove_database, replace_database};
pub use schema::{Difference, Schema, application_id, canonical, user_version};
pub use wal::{Merge, merge_wal};
