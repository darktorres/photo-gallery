//! The write tags of the verification build (plan §1.2, 3.8). An `UPDATE` of `links.missing` (the stored flag: a file is
//! missing when none of its links is present) is allowed only inside a tagged scope, and each allowed write is counted under
//! its tag (the census of §8.2 reads the counts). `files.missing` is derived from the links by the catalog's triggers
//! (`links_file_*`): a write of it from a trigger is allowed, and any other is denied. In the app's build a tag is a no-op
//! and no authorizer is installed.
//!
//! SQLite runs an authorizer when a statement is compiled, not when it runs. A statement compiled under a tag and kept in a
//! statement cache is not checked again. So a tag must cover the compilation of each allowed statement (its prepare), and
//! the check is of the compilation: an allowed statement that stays cached is still allowed after its tag has gone.

#[cfg(feature = "instrumented")]
mod on {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::sync::{Mutex, PoisonError};

    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

    thread_local! {
        /// The tags this thread's scopes name, innermost last.
        static TAGS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }

    /// The allowed `links.missing` writes, by tag, since the process started.
    static CENSUS: Mutex<BTreeMap<&'static str, u64>> = Mutex::new(BTreeMap::new());

    /// A tagged scope: the `links.missing` writes made while it is kept are allowed, and counted under its tag.
    #[must_use = "a write tag holds only while it is kept"]
    pub struct WriteTag {
        tag: &'static str,
    }

    /// The tagged scope of `tag`, which lasts until the guard is dropped.
    pub fn write_tag(tag: &'static str) -> WriteTag {
        TAGS.with_borrow_mut(|tags| tags.push(tag));
        WriteTag { tag }
    }

    impl Drop for WriteTag {
        fn drop(&mut self) {
            TAGS.with_borrow_mut(|tags| {
                // The innermost scope of this tag ends: an outer one of the same tag keeps its place among the others.
                if let Some(at) = tags.iter().rposition(|tag| *tag == self.tag) {
                    let inner = tags.split_off(at);
                    tags.extend(inner.into_iter().skip(1));
                }
            });
        }
    }

    /// The authorizer of an instrumented connection: an `UPDATE` of `links.missing` outside every tagged scope is denied, and
    /// one inside is allowed and counted; an `UPDATE` of `files.missing` is allowed from a trigger (`accessor`, the trigger
    /// that makes the access) and denied from a statement. Every other action is allowed.
    pub(crate) fn authorize(ctx: AuthContext<'_>) -> Authorization {
        match ctx.action {
            AuthAction::Update { table_name: "files", column_name: "missing" } => {
                if ctx.accessor.is_some() {
                    Authorization::Allow
                } else {
                    Authorization::Deny
                }
            }
            AuthAction::Update { table_name: "links", column_name: "missing" } => {
                match TAGS.with_borrow(|tags| tags.last().copied()) {
                    Some(tag) => {
                        *CENSUS.lock().unwrap_or_else(PoisonError::into_inner).entry(tag).or_default() += 1;
                        Authorization::Allow
                    }
                    None => Authorization::Deny,
                }
            }
            _ => Authorization::Allow,
        }
    }

    /// The allowed `links.missing` writes by tag, since the process started (the census's count of each write site).
    pub fn missing_writes_by_tag() -> Vec<(&'static str, u64)> {
        CENSUS.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(tag, n)| (*tag, *n)).collect()
    }
}

#[cfg(feature = "instrumented")]
pub use on::{WriteTag, missing_writes_by_tag, write_tag};

/// Runs the write `sql` with `params` on `conn`. In the verification build the statement is compiled for each call, so the
/// authorizer checks it on every run; in the app it is kept in the statement cache.
#[cfg(feature = "instrumented")]
pub fn execute_write<P: rusqlite::Params>(
    conn: &rusqlite::Connection,
    sql: &str,
    params: P,
) -> rusqlite::Result<usize> {
    conn.execute(sql, params)
}

/// Runs the write `sql` with `params` on `conn`, from the statement cache.
#[cfg(not(feature = "instrumented"))]
pub fn execute_write<P: rusqlite::Params>(
    conn: &rusqlite::Connection,
    sql: &str,
    params: P,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(sql)?.execute(params)
}

/// Guards `conn` for the verification build: its `links.missing` writes are allowed only inside tagged scopes, and its
/// `files.missing` writes only from the triggers that derive them. A caller
/// guards the connections of the app; the source scan covers a test's own writes. Without the `instrumented` feature this
/// does nothing.
#[cfg(feature = "instrumented")]
pub fn guard_writes(conn: &mut rusqlite::Connection) -> rusqlite::Result<()> {
    conn.authorizer(Some(on::authorize))
}

/// Guards `conn` for the verification build: a no-op in this build.
#[cfg(not(feature = "instrumented"))]
pub fn guard_writes(_conn: &mut rusqlite::Connection) -> rusqlite::Result<()> {
    Ok(())
}

/// The tagged scope of a `links.missing` write site. Without the `instrumented` feature it is a no-op.
#[cfg(not(feature = "instrumented"))]
#[must_use = "a write tag holds only while it is kept"]
pub struct WriteTag;

/// The tagged scope of `tag`: a no-op in this build.
#[cfg(not(feature = "instrumented"))]
#[inline]
pub fn write_tag(_tag: &'static str) -> WriteTag {
    WriteTag
}

#[cfg(all(test, feature = "instrumented"))]
mod tests {
    use super::*;

    /// A file and its link, with the file's `missing` kept from the link's by a trigger, as the catalog keeps it.
    const LINKED: &str = "CREATE TABLE files(id INTEGER PRIMARY KEY, missing INTEGER NOT NULL DEFAULT 0, name TEXT);
         CREATE TABLE links(id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL, missing INTEGER NOT NULL DEFAULT 0);
         CREATE TRIGGER links_file_updated AFTER UPDATE OF missing ON links BEGIN
             UPDATE files SET missing = new.missing WHERE id = new.file_id;
         END;
         INSERT INTO files(id) VALUES (1), (2);
         INSERT INTO links(id, file_id) VALUES (1, 1), (2, 2);";

    /// An untagged `links.missing` write is denied, a tagged one is allowed and counted under its tag (and the file's
    /// `missing`, written by the trigger, is allowed with it), and a write of another column needs no tag.
    #[test]
    fn an_untagged_missing_write_is_denied_and_a_tagged_one_is_counted() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(LINKED).unwrap();
        guard_writes(&mut conn).unwrap();
        assert!(conn.execute("UPDATE links SET missing = 1", []).is_err(), "untagged: denied");
        {
            let _tag = write_tag("test.flip");
            assert_eq!(conn.execute("UPDATE links SET missing = 1", []).unwrap(), 2, "both links are written");
        }
        let missing: i64 = conn.query_row("SELECT sum(missing) FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(missing, 2, "the trigger's writes of the files' flag are allowed");
        let census = missing_writes_by_tag();
        assert!(census.iter().any(|(tag, n)| *tag == "test.flip" && *n >= 1), "{census:?}");
        assert_eq!(conn.execute("UPDATE files SET name = 'x'", []).unwrap(), 2, "both files are renamed");
    }

    /// A scope that ends leaves the scopes around it as they were: with the same tag outside and inside another, the
    /// write made after the inner one ends is the middle one's.
    #[test]
    fn an_ended_scope_leaves_the_one_around_it() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(LINKED).unwrap();
        guard_writes(&mut conn).unwrap();
        let _outer = write_tag("test.nested.same");
        let _middle = write_tag("test.nested.middle");
        drop(write_tag("test.nested.same"));
        assert_eq!(conn.execute("UPDATE links SET missing = 1 WHERE id = 1", []).unwrap(), 1);
        let census = missing_writes_by_tag();
        assert!(census.iter().any(|(tag, _)| *tag == "test.nested.middle"), "{census:?}");
        assert!(!census.iter().any(|(tag, _)| *tag == "test.nested.same"), "{census:?}");
    }

    /// The files' flag is the triggers' alone: a statement that writes it is denied, tagged or not.
    #[test]
    fn a_statement_never_writes_the_files_flag() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(LINKED).unwrap();
        guard_writes(&mut conn).unwrap();
        assert!(conn.execute("UPDATE files SET missing = 1", []).is_err(), "untagged: denied");
        let _tag = write_tag("test.files");
        assert!(conn.execute("UPDATE files SET missing = 1", []).is_err(), "tagged: denied too");
    }

    /// A tagged compile of a write is not a permission for later runs of its text: `execute_write` compiles each run, so an
    /// untagged run of the same text is denied.
    #[test]
    fn an_earlier_tagged_compile_grants_no_later_run() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(LINKED).unwrap();
        guard_writes(&mut conn).unwrap();
        let sql = "UPDATE links SET missing = 1 WHERE id = 1";
        {
            let _tag = write_tag("test.once");
            assert_eq!(execute_write(&conn, sql, []).unwrap(), 1, "the one link is written");
        }
        assert!(execute_write(&conn, sql, []).is_err(), "an untagged run of the same text is denied");
    }
}
