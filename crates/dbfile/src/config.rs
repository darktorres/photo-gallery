//! SQLite's process-wide settings (`sqlite3_config`), which take effect only before SQLite initializes: at the process's
//! first connection, which initializes it. [`configure_sqlite`] is called at every place a production connection opens
//! (the catalog's, the thumbnail cache's, this crate's): the first call applies the settings, and a later call with the
//! same settings is logged at `debug!`. [`try_configure_sqlite`] is the fallible form, for settings other than these.
//!
//! The one setting: a statement's journal is kept in memory up to [`STMT_JOURNAL_MEMORY`] bytes before it goes to a temp
//! file (`SQLITE_CONFIG_STMTJRNL_SPILL`; SQLite's default is 64 KiB). A statement that writes many rows with triggers or
//! foreign keys, a walk's batch `INSERT … SELECT`, keeps each page it first changes in its statement journal, so that it can
//! roll back alone; with temporary storage on disk (the catalog's rule: no `temp_store = MEMORY`, whose temp tables grow
//! with the library), each page went to a temp file through a write call (FAST_FIRST_IMPORT_PLAN step J: 10.5 s of a 5M
//! first import's CPU). A statement journal is bounded by its statement's writes, which a batch bounds, not by the library,
//! so a fixed threshold keeps that rule: past it, the journal spills to its temp file as before.

#![expect(unsafe_code, reason = "sqlite3_config, the C API's process-wide settings, which rusqlite does not wrap")]

use std::ffi::c_int;
use std::fmt;
use std::sync::OnceLock;

use pg_model::bytes::ByteUnits;
use rusqlite::ffi;

/// The bytes of a statement's journal kept in memory before it spills to its temp file.
pub const STMT_JOURNAL_MEMORY: c_int = 32 * c_int::MIB;

/// SQLite's process-wide settings, as the values `sqlite3_config` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SqliteSettings {
    /// The bytes of a statement's journal kept in memory before it spills (`SQLITE_CONFIG_STMTJRNL_SPILL`).
    pub stmt_journal_spill: c_int,
}

/// The settings every production connection's process applies ([`configure_sqlite`]).
pub const SQLITE_SETTINGS: SqliteSettings = SqliteSettings { stmt_journal_spill: STMT_JOURNAL_MEMORY };

/// Why [`try_configure_sqlite`] left the process without the settings it was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    /// SQLite had initialized already (a connection opened first), and refused the settings with the code `rc`.
    Refused {
        /// The result code `sqlite3_config` returned.
        rc: c_int,
    },
    /// The process has other settings applied: the ones its first application took.
    Conflict {
        /// The settings the process applied first.
        applied: SqliteSettings,
        /// The settings that were asked for and not applied.
        requested: SqliteSettings,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Refused { rc } => {
                write!(f, "SQLite refused its settings (code {rc}): it had initialized already")
            }
            ConfigError::Conflict { applied, requested } => write!(
                f,
                "the process's SQLite statement journal spill is {}, not {}",
                applied.stmt_journal_spill, requested.stmt_journal_spill
            ),
        }
    }
}

impl std::error::Error for ConfigError {}

/// The outcome of the process's first application: the settings SQLite took, or the code it refused them with.
static APPLIED: OnceLock<Result<SqliteSettings, c_int>> = OnceLock::new();

/// Applies `settings` as the process's SQLite settings, once a process. The first call applies them; a later call with
/// the same settings returns `Ok` and logs at `debug!`. Errors: SQLite refused the settings (a connection opened
/// first), or other settings were applied first.
pub fn try_configure_sqlite(settings: SqliteSettings) -> Result<(), ConfigError> {
    let mut applying = false;
    let outcome = APPLIED.get_or_init(|| {
        applying = true;
        // SAFETY: `sqlite3_config` takes the option and its one `int` argument; it changes nothing and returns
        // SQLITE_MISUSE once SQLite has initialized. The `OnceLock` makes this the process's one call.
        let rc = unsafe { ffi::sqlite3_config(ffi::SQLITE_CONFIG_STMTJRNL_SPILL, settings.stmt_journal_spill) };
        if rc == ffi::SQLITE_OK { Ok(settings) } else { Err(rc) }
    });
    match *outcome {
        Ok(applied) if applied == settings => {
            if !applying {
                tracing::debug!(?settings, "SQLite's process-wide settings are applied already");
            }
            Ok(())
        }
        Ok(applied) => Err(ConfigError::Conflict { applied, requested: settings }),
        Err(rc) => Err(ConfigError::Refused { rc }),
    }
}

/// Applies SQLite's process-wide settings ([`SQLITE_SETTINGS`], the module's docs), once a process. Not applied when a
/// connection opened first: SQLite refuses them, logged at `debug!`. Other settings applied first are logged at
/// `warn!`.
pub fn configure_sqlite() {
    if let Err(e) = try_configure_sqlite(SQLITE_SETTINGS) {
        match e {
            ConfigError::Refused { .. } => tracing::debug!(error = %e, "a statement journal spills at 64 KiB"),
            ConfigError::Conflict { .. } => tracing::warn!(error = %e, "the first settings of the process are kept"),
        }
    }
}
