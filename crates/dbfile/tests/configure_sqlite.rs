//! SQLite's process-wide settings take effect when they come before the first connection (`pg_dbfile::configure_sqlite`).
//! A test of its own, in a process of its own: the unit tests' process opens connections in any order.

/// The settings are applied before any connection opens, a second call reports the same, and a connection then opens and
/// runs as usual.
#[test]
fn the_settings_take_effect_before_the_first_connection() {
    assert!(pg_dbfile::configure_sqlite(), "applied before SQLite initialized");
    assert!(pg_dbfile::configure_sqlite(), "applied once, reported again");
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let one: i64 = conn.query_row("SELECT 1", [], |r| r.get(0)).unwrap();
    assert_eq!(one, 1);
}
