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

mod copy;
mod judge;
mod lock;
mod remove;
mod schema;
mod wal;

pub use copy::open_copy_wal;
pub use judge::{Damage, Expected, Found, judge_conn};
pub use lock::{BUSY_TIMEOUT, Live, Lock};
pub use remove::{move_aside, remove_database, replace_database};
pub use schema::{Difference, Schema, application_id, canonical, user_version};
pub use wal::{Merge, merge_wal};
