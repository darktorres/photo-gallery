//! What a database file is before anything is written to it: new, this build's, of another layout, another program's,
//! or damaged. Reading only: a file that is not the owner's gets no pragma and no write. The owner decides what to do
//! with what it finds (the catalog migrates or rebuilds, the cache starts over), and may look closer at a file found
//! [`Found::Differs`] (an earlier layout's version, the rows it keeps).

use std::sync::OnceLock;

use rusqlite::Connection;

use crate::schema::{Difference, Schema, application_id};

/// Why SQLite finds a file damaged: not a database at all, or a database whose pages don't hold together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Damage {
    /// `NotADatabase`: the file's header is not SQLite's.
    NotADatabase,
    /// `DatabaseCorrupt`: SQLite's account of what doesn't hold together.
    Corrupt(String),
}

impl Damage {
    /// The damage `e` reports, if its code is one of SQLite's for that. Any other failure (busy, no permission, a full
    /// disk) is not the file's fault: `None`, and it stays an error.
    pub fn of(e: &rusqlite::Error) -> Option<Damage> {
        match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::NotADatabase) => Some(Damage::NotADatabase),
            Some(rusqlite::ErrorCode::DatabaseCorrupt) => Some(Damage::Corrupt(e.to_string())),
            _ => None,
        }
    }

    /// [`Damage::of`] for the first SQLite error in `e`'s chain.
    pub fn in_chain(e: &(dyn std::error::Error + 'static)) -> Option<Damage> {
        let mut cause = Some(e);
        while let Some(e) = cause {
            if let Some(found) = e.downcast_ref::<rusqlite::Error>().and_then(Damage::of) {
                return Some(found);
            }
            cause = e.source();
        }
        None
    }
}

impl std::fmt::Display for Damage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Damage::NotADatabase => write!(f, "it is not a database"),
            Damage::Corrupt(why) => write!(f, "it is damaged ({why})"),
        }
    }
}

/// The schema a build makes, built once, lazily, in memory: `make_layout` makes the layout in an empty database, and
/// `seeds` are the `(table, column)` whose keys are compared ([`Schema::read`]). The owner makes its files with the same
/// `make_layout`, so the file and the expectation can't disagree.
///
/// `E` is the owner's error, so a step of its layout that fails says which one, in the owner's own words.
pub struct Expected<E> {
    make_layout: fn(&Connection) -> Result<(), E>,
    seeds: &'static [(&'static str, &'static str)],
    schema: OnceLock<Schema>,
}

impl<E: From<rusqlite::Error>> Expected<E> {
    /// The expected layout: how to make it in a new file, and the seeded rows the layout starts with.
    pub const fn new(
        make_layout: fn(&Connection) -> Result<(), E>,
        seeds: &'static [(&'static str, &'static str)],
    ) -> Expected<E> {
        Expected { make_layout, seeds, schema: OnceLock::new() }
    }

    /// The schema, made the first time it is asked for.
    pub fn schema(&self) -> Result<&Schema, E> {
        if let Some(schema) = self.schema.get() {
            return Ok(schema);
        }
        crate::config::configure_sqlite();
        let conn = Connection::open_in_memory()?;
        (self.make_layout)(&conn)?;
        let schema = Schema::read(&conn, self.seeds)?;
        Ok(self.schema.get_or_init(|| schema))
    }

    /// The keys compared with the file's.
    pub fn seeds(&self) -> &'static [(&'static str, &'static str)] {
        self.seeds
    }
}

/// What a database file is, against what its owner makes. Only the owner's application id makes a file the owner's: a
/// file with objects and any other id (none, 0, included) is another program's, and is left to its owner to refuse or
/// move aside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// No file, or one with no objects.
    New,
    /// The owner's layout, as this build makes it.
    Usable,
    /// The owner's application id, another layout: the first difference.
    Differs(Difference),
    /// A database whose application id is not the owner's: another program's, or one that set none.
    Foreign {
        /// The application id the file has (0 for none).
        application_id: i64,
    },
}

impl std::fmt::Display for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Found::New => f.write_str("no objects"),
            Found::Usable => f.write_str("this build's layout"),
            Found::Differs(difference) => std::fmt::Display::fmt(difference, f),
            Found::Foreign { application_id } => {
                write!(f, "application id {application_id}, not this file's owner's")
            }
        }
    }
}

/// What the open database `conn` is, against `want` (the owner's expected schema, with its seeded `seeds`), for an owner
/// whose files carry `owner`. The reads only: a file that is not the owner's gets no write. A read SQLite fails as damage
/// is the error [`Damage::of`] names. The owner decides what to do with each answer.
pub fn judge_conn(conn: &Connection, seeds: &[(&str, &str)], want: &Schema, owner: i64) -> rusqlite::Result<Found> {
    let found = judge(conn, seeds, want, owner)?;
    tracing::trace!(verdict = ?found, owner, "database file judged");
    Ok(found)
}

/// [`judge_conn`]'s reads and verdict, without the trace of the verdict.
fn judge(conn: &Connection, seeds: &[(&str, &str)], want: &Schema, owner: i64) -> rusqlite::Result<Found> {
    let found = Schema::read(conn, seeds)?;
    if found.is_empty() {
        return Ok(Found::New);
    }
    let id = application_id(conn)?;
    if id != owner {
        return Ok(Found::Foreign { application_id: id });
    }
    Ok(match found.difference(want) {
        Some(difference) => Found::Differs(difference),
        None => Found::Usable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: i64 = 0x5445_5354;

    fn layout(conn: &Connection) -> rusqlite::Result<()> {
        conn.execute_batch("CREATE TABLE t(a INTEGER);")?;
        conn.pragma_update(None, "application_id", ID)
    }

    static EXPECTED: Expected<rusqlite::Error> = Expected::new(layout, &[]);

    fn found(sql: &str) -> Found {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(sql).unwrap();
        judge_conn(&conn, &[], EXPECTED.schema().unwrap(), ID).unwrap()
    }

    #[test]
    fn a_file_is_new_usable_another_layout_or_another_programs() {
        assert_eq!(found(""), Found::New);
        assert_eq!(found(&format!("CREATE TABLE t(a INTEGER); PRAGMA application_id = {ID};")), Found::Usable);
        assert!(matches!(found(&format!("CREATE TABLE t(b TEXT); PRAGMA application_id = {ID};")), Found::Differs(_)));
        assert_eq!(found("CREATE TABLE t(a INTEGER);"), Found::Foreign { application_id: 0 }, "unmarked is not ours");
        assert_eq!(
            found("CREATE TABLE t(a INTEGER); PRAGMA application_id = 7;"),
            Found::Foreign { application_id: 7 }
        );
        assert_eq!(found("CREATE TABLE t(a INTEGER);").to_string(), "application id 0, not this file's owner's");
    }

    #[test]
    fn a_file_that_is_not_a_database_is_damaged() {
        let dir = pg_testkit::run_folder("scratch_dbfile", "dbfile-judge").unwrap();
        let path = dir.join("not-a-db.sqlite");
        std::fs::write(&path, vec![b'x'; 8192]).unwrap();
        let conn = Connection::open(&path).unwrap();
        let e = judge_conn(&conn, &[], EXPECTED.schema().unwrap(), ID).unwrap_err();
        assert_eq!(Damage::of(&e), Some(Damage::NotADatabase));
        drop(conn);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
