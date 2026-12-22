//! SQLite's process-wide settings take effect when they come before the first connection (`pg_dbfile::configure_sqlite`).
//! A test of its own, in a process of its own: the unit tests' process opens connections in any order.

use pg_dbfile::{ConfigError, SQLITE_SETTINGS, SqliteSettings, configure_sqlite, try_configure_sqlite};

/// The settings are applied before any connection opens, a second call with them is `Ok` again, other settings are
/// refused as a conflict, and a connection then opens and runs as usual.
#[test]
fn the_settings_take_effect_before_the_first_connection() {
    assert_eq!(try_configure_sqlite(SQLITE_SETTINGS), Ok(()), "applied before SQLite initialized");
    assert_eq!(try_configure_sqlite(SQLITE_SETTINGS), Ok(()), "applied once, reported again");
    let other = SqliteSettings { stmt_journal_spill: 1 };
    assert_eq!(
        try_configure_sqlite(other),
        Err(ConfigError::Conflict { applied: SQLITE_SETTINGS, requested: other }),
        "other settings are not applied over the first ones"
    );
    configure_sqlite();
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let one: i64 = conn.query_row("SELECT 1", [], |r| r.get(0)).unwrap();
    assert_eq!(one, 1);
}
