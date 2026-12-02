//! A SQLite database file's lifecycle, shared by the catalog and the thumbnail cache, each of which keeps its own policy
//! (the catalog migrates, rebuilds and carries its rows; the cache starts over):
//! - the shape of a file, compared with the shape a build creates ([`Schema`], [`canonical`], [`Difference`]);
//! - what a file is before anything is written to it, and whose it is ([`judge_conn`], [`Found`], [`Damage`], [`Expected`]);
//! - the lock that orders the processes changing a file's layout, and the holds on an open file ([`Lock`], [`Live`]);
//! - moving a file aside, replacing it and deleting it, with its sidecars ([`move_aside`], [`replace_database`],
//!   [`remove_database`]);
//! - the merge of the write-ahead log into the file, and the busy timeout every connection sets ([`merge_wal`],
//!   [`BUSY_TIMEOUT`]);
//! - the progress handler every connection installs, with the cancel check and the statement ticks ([`install_progress`]);
//! - the page cache a connection holds, read through SQLite's C API, the one `unsafe` call of the crate ([`cache_used`]).

#![deny(unsafe_code)]

mod cache;
mod copy;
mod judge;
mod lock;
mod progress;
mod remove;
mod schema;
mod wal;
mod write_tag;

pub use cache::{cache_used, connection_id};
pub use copy::open_copy_wal;
pub use judge::{Damage, Expected, Found, judge_conn};
pub use lock::{BUSY_TIMEOUT, Live, Lock};
#[cfg(feature = "instrumented")]
pub use progress::progress_calls;
pub use progress::{install_progress, wal_high_water};
pub use remove::{move_aside, remove_database, replace_database};
pub use schema::{Difference, Schema, application_id, canonical, user_version};
pub use wal::{Merge, merge_wal};
#[cfg(feature = "instrumented")]
pub use write_tag::missing_writes_by_tag;
pub use write_tag::{WriteTag, execute_write, guard_writes, write_tag};
