//! What a statement's row count means to its caller: a number it must be ([`expect_rows`]), or any number
//! ([`any_rows`]). The caller runs the statement, as it holds it, builds it or tags it.
//!
//! Both are for `INSERT`, `UPDATE` and `DELETE`. SQLite leaves the count of the last of those in place after any other
//! statement, so a count read after a `CREATE`, a `PRAGMA` or a `BEGIN` says nothing.

use std::fmt;

/// A statement changed another number of rows than the caller's own state allows: a row it has just read or made is not
/// there, or there is more than one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrongRowCount {
    /// The rows, in words.
    what: String,
    /// How many changed.
    changed: usize,
    /// How many had to.
    expected: usize,
}

impl fmt::Display for WrongRowCount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let WrongRowCount { what, changed, expected } = self;
        write!(f, "{what}: {changed} rows changed, {expected} expected")
    }
}

impl std::error::Error for WrongRowCount {}

/// Checks that a statement changed the `expected` rows; `changed` is its count, and `what` names the rows in the error.
///
/// Not for a statement that may rightly change none: a delete another connection may have made first, or an insert that
/// leaves a row that is there.
pub fn expect_rows(changed: usize, expected: usize, what: impl fmt::Display) -> Result<(), WrongRowCount> {
    if changed == expected {
        return Ok(());
    }
    Err(WrongRowCount { what: what.to_string(), changed, expected })
}

/// Takes the count of a statement for which any number of rows is right: `any_rows(statement.execute(params)?)`.
pub const fn any_rows(_changed: usize) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_count_names_the_rows_and_both_numbers() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE t(id INTEGER PRIMARY KEY); INSERT INTO t VALUES (1), (2);").unwrap();
        let delete = |id: i64| conn.execute("DELETE FROM t WHERE id = ?1", [id]).unwrap();
        assert_eq!(expect_rows(delete(1), 1, "the row t 1"), Ok(()));
        let again = expect_rows(delete(1), 1, format_args!("the row t {}", 1)).unwrap_err();
        assert_eq!(again.to_string(), "the row t 1: 0 rows changed, 1 expected");
        any_rows(delete(1));
    }
}
