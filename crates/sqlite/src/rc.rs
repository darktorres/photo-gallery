//! SQLite's result codes as the errors the crate's calls return. A leaf, so that the calls in the root and in each module
//! read it without depending on each other.

use std::ffi::c_int;

use rusqlite::ffi;

/// The SQLite result code `rc` as the error a failed call returns; `SQLITE_OK` is `Ok`.
pub(crate) fn result(rc: c_int) -> rusqlite::Result<()> {
    if rc == ffi::SQLITE_OK { Ok(()) } else { Err(rusqlite::Error::SqliteFailure(ffi::Error::new(rc), None)) }
}
