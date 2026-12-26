//! SQLite's process-wide settings (`sqlite3_config`), which take effect only before SQLite initializes: at the process's
//! first connection, which initializes it. [`configure_sqlite`] is called at every place a production connection opens
//! (the catalog's, the thumbnail cache's, this crate's), and applies them once a process; a later call does nothing.
//!
//! The one setting: a statement's journal is kept in memory up to [`STMT_JOURNAL_MEMORY`] bytes before it goes to a temp
//! file (`SQLITE_CONFIG_STMTJRNL_SPILL`; SQLite's default is 64 KiB). A statement that writes many rows with triggers or
//! foreign keys, a walk's batch `INSERT … SELECT`, keeps each page it first changes in its statement journal, so that it can
//! roll back alone; with temporary storage on disk (the catalog's rule: no `temp_store = MEMORY`, whose temp tables grow
//! with the library), each page went to a temp file through a write call (J in `docs/reference/FIRST_IMPORT.md`: 10.5 s of a 5M
//! first import's CPU). A statement journal is bounded by its statement's writes, which a batch bounds, not by the library,
//! so a fixed threshold keeps that rule: past it, the journal spills to its temp file as before.

#![expect(unsafe_code, reason = "sqlite3_config, the C API's process-wide settings, which rusqlite does not wrap")]

use std::ffi::c_int;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

use pg_model::bytes::ByteUnits;
use rusqlite::ffi;

/// The bytes of a statement's journal kept in memory before it spills to its temp file.
pub const STMT_JOURNAL_MEMORY: c_int = 32 * c_int::MIB;

/// Whether SQLite took the settings. Set once, inside [`configure_sqlite`]'s one application.
static TAKEN: AtomicBool = AtomicBool::new(false);

/// Applies SQLite's process-wide settings (the module's docs), once a process. SQLite refuses them once it has
/// initialized, which means that a connection was opened before the first call: logged there, and the process goes on
/// with SQLite's own settings.
pub fn configure_sqlite() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: `sqlite3_config` takes the option and its one `int` argument; it changes nothing and returns
        // SQLITE_MISUSE once SQLite has initialized. The `Once` makes this the process's one call.
        let rc = unsafe { ffi::sqlite3_config(ffi::SQLITE_CONFIG_STMTJRNL_SPILL, STMT_JOURNAL_MEMORY) };
        if rc == ffi::SQLITE_OK {
            TAKEN.store(true, Ordering::Release);
        } else {
            tracing::warn!(rc, "a connection opened before SQLite's settings: a statement journal spills at 64 KiB");
        }
    });
}

/// Whether SQLite took the settings of [`configure_sqlite`]: `false` before its first call, and when it was refused.
pub fn sqlite_configured() -> bool {
    TAKEN.load(Ordering::Acquire)
}
