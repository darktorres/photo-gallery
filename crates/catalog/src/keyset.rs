//! Keyset seeks: a list's rows strictly after its last row, found by the list's keys rather than by an offset, and read a
//! page at a time. The next page starts after the last row of the page before, so a page costs the same however far into
//! the list it is, and no page is kept once it has been read.
//!
//! **NULL order.** A NULL is the least value, as SQLite's `ORDER BY` sorts it: `ASC` puts the NULLs first and `DESC` puts
//! them last. A seek follows that order exactly, so its pages concatenate to what the `ORDER BY` returns, NULLs included.
//! The `ORDER BY` of a paged statement is built from the same keys ([`KeySeek::order_by`]), so the two cannot disagree.
//!
//! **One lower limit per column.** A seek is an OR of terms, one per key: the rows equal to the cursor on the keys before
//! a key and beyond it on that key. The first key also gets one inclusive limit when the cursor's value is not NULL
//! (`first >= ?`), which every row the seek returns satisfies, so the planner can start the index search at the cursor.
//! The terms say exactly which rows follow the cursor; the limit only narrows where the search starts.
//!
//! The keys must end in a unique key (the primary key, or a unique index's): with ties at the cursor, a page would repeat
//! or skip rows. The columns are the caller's constants, named in code, never input. The values are bound. The text
//! depends only on which cursor values are NULL, so there are at most 2^keys texts, and `prepare_cached` keeps each one.
//!
//! **The row-value form ([`KeySeek::row_page_statement`]).** `(k1, k2, ..) > (?, ?, ..)` is one comparison, which SQLite
//! serves as a single range on an index whose key columns are plain columns (after the statement's equalities). Over an
//! expression key it is not: measured on the walks' `file_ref & 0xFFFFFFFFFFFF`, the planner searches the volume alone
//! and scans it from its start on every page, while the OR form's first key is a range there. So the index walks use the
//! OR form ([`KeySeek::next_page`]). The row-value form is exact for ascending keys when the cursor's values are all non-NULL: a NULL is
//! the least value, so a row whose key is NULL where the cursor's is not comes before the cursor, and its comparison is
//! NULL or FALSE, never TRUE; a row after the cursor makes it TRUE at the first key that differs. A cursor with a NULL
//! value takes the OR form, which orders the NULLs. This is a property of the cursor's values, not of the table: the
//! walk's key columns are `files.volume` and `files.file_ref`, which are nullable (a displaced row has neither, and
//! `files_identity` allows NULLs), so a row with a NULL key is a row the row-value form must leave out, as it does.

// The callers (the work lists, step 4.1, and the walk's ends) come in later steps.
#![allow(dead_code)]

use rusqlite::types::Value;
use rusqlite::{Connection, Row, params_from_iter};

use crate::error::Result;

/// The order of one key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dir {
    /// Ascending: the NULLs first.
    Asc,
    /// Descending: the NULLs last.
    Desc,
}

/// One key of a list: a column of its statement, and its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    /// The column, as the statement names it (an expression of the statement's own tables, unambiguous in it).
    pub(crate) column: &'static str,
    /// Its order.
    pub(crate) dir: Dir,
}

/// The keys a list is ordered by, the first the most significant, the last unique.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeySeek {
    keys: Vec<Key>,
}

/// A seek's condition: its text, and the values it binds, numbered from the slot it was given. The NULL cursor values bind
/// nothing (the text tests them with `IS NULL`), so the slots are consecutive.
#[derive(Clone, Debug)]
pub(crate) struct Seek {
    /// The condition, with its placeholders (`?first`, `?first + 1`, and so on).
    pub(crate) sql: String,
    /// The values the placeholders take, in slot order.
    pub(crate) values: Vec<Value>,
}

impl KeySeek {
    /// A keyset over `keys`, in that order. Panics when there are none: a list needs an order.
    pub(crate) fn new(keys: Vec<Key>) -> KeySeek {
        assert!(!keys.is_empty(), "a keyset needs at least one key");
        KeySeek { keys }
    }

    /// The single-key form: a list ordered by one unique column.
    pub(crate) fn single(column: &'static str, dir: Dir) -> KeySeek {
        KeySeek::new(vec![Key { column, dir }])
    }

    /// The `ORDER BY` terms of the keys (without the keyword), which a statement with this seek must use.
    pub(crate) fn order_by(&self) -> String {
        let terms: Vec<String> = self
            .keys
            .iter()
            .map(|k| format!("{} {}", k.column, if k.dir == Dir::Asc { "ASC" } else { "DESC" }))
            .collect();
        terms.join(", ")
    }

    /// The condition for the rows strictly after `last` (one value per key, `Value::Null` for a NULL), its placeholders
    /// numbered from `first`. `None` is no cursor: the first page, with the condition `1`.
    pub(crate) fn seek(&self, last: Option<&[Value]>, first: usize) -> Seek {
        let Some(last) = last else {
            return Seek { sql: "1".to_string(), values: Vec::new() };
        };
        assert_eq!(last.len(), self.keys.len(), "a seek takes one value for each key");
        // The non-NULL values, in key order; `slot[i]` is the placeholder of key i's value, or None for a NULL.
        let mut values = Vec::new();
        let mut slot: Vec<Option<String>> = Vec::with_capacity(last.len());
        for value in last {
            if matches!(value, Value::Null) {
                slot.push(None);
            } else {
                values.push(value.clone());
                slot.push(Some(format!("?{}", first + values.len() - 1)));
            }
        }
        // One term per key: the rows equal to the cursor on the keys before it, and after it on this one. The order of a
        // NULL is the least (`Dir::Asc`: a value is after it; `Dir::Desc`: nothing is after it, and a value is followed
        // by the NULLs, which are after every value).
        let mut terms: Vec<String> = Vec::new();
        let mut equal: Vec<String> = Vec::new();
        for (key, placeholder) in self.keys.iter().zip(&slot) {
            let column = key.column;
            let after = match (key.dir, placeholder) {
                (Dir::Asc, None) => Some(format!("{column} IS NOT NULL")),
                (Dir::Asc, Some(p)) => Some(format!("{column} > {p}")),
                (Dir::Desc, None) => None,
                (Dir::Desc, Some(p)) => Some(format!("({column} < {p} OR {column} IS NULL)")),
            };
            if let Some(after) = after {
                let mut term = equal.clone();
                term.push(after);
                terms.push(format!("({})", term.join(" AND ")));
            }
            equal.push(match placeholder {
                Some(p) => format!("{column} = {p}"),
                None => format!("{column} IS NULL"),
            });
        }
        // The one lower limit: every term implies the first key is at least the cursor's value, when that is not NULL.
        let lower = match (self.keys[0].dir, &slot[0]) {
            (Dir::Asc, Some(p)) => Some(format!("{} >= {p}", self.keys[0].column)),
            _ => None,
        };
        let body = if terms.is_empty() { "0".to_string() } else { terms.join(" OR ") };
        let sql = match lower {
            Some(lower) => format!("({lower} AND ({body}))"),
            None => format!("({body})"),
        };
        Seek { sql, values }
    }

    /// The statement of the page after `last`: `select` (a `SELECT` whose first columns are the keys, in order, and which
    /// has no `WHERE`), then `WHERE (filter) AND <seek> ORDER BY <keys> LIMIT ?n`. `filter` takes `base`, bound first as
    /// `?1` to `?base.len()`. Returns the text and all the values to bind.
    pub(crate) fn page_statement(
        &self,
        select: &str,
        filter: &str,
        base: &[Value],
        last: Option<&[Value]>,
        limit: usize,
    ) -> (String, Vec<Value>) {
        let first = base.len() + 1;
        let seek = self.seek(last, first);
        let limit_slot = first + seek.values.len();
        let sql =
            format!("{select} WHERE ({filter}) AND {} ORDER BY {} LIMIT ?{limit_slot}", seek.sql, self.order_by());
        let mut values = base.to_vec();
        values.extend(seek.values);
        values.push(Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        (sql, values)
    }

    /// The statement of the page after `last` in the row-value form (the module's docs): `select`, then `WHERE (filter) AND
    /// (k1, k2, ..) > (?, ?, ..) ORDER BY <keys> LIMIT ?n`, with the same `base` and values as [`KeySeek::page_statement`].
    /// Every key is ascending, which the row comparison needs. A cursor with a NULL value has no row comparison (its
    /// NULLs are ordered by the OR form), so it takes the OR form. `None` is the first page, as in the OR form.
    pub(crate) fn row_page_statement(
        &self,
        select: &str,
        filter: &str,
        base: &[Value],
        last: Option<&[Value]>,
        limit: usize,
    ) -> (String, Vec<Value>) {
        let Some(last) = last.filter(|last| last.iter().all(|v| !matches!(v, Value::Null))) else {
            return self.page_statement(select, filter, base, last, limit);
        };
        assert!(self.keys.iter().all(|k| k.dir == Dir::Asc), "a row-value seek needs ascending keys");
        assert_eq!(last.len(), self.keys.len(), "a seek takes one value for each key");
        let first = base.len() + 1;
        let columns: Vec<&str> = self.keys.iter().map(|k| k.column).collect();
        let slots: Vec<String> = (0..last.len()).map(|i| format!("?{}", first + i)).collect();
        let limit_slot = first + last.len();
        let sql = format!(
            "{select} WHERE ({filter}) AND ({}) > ({}) ORDER BY {} LIMIT ?{limit_slot}",
            columns.join(", "),
            slots.join(", "),
            self.order_by()
        );
        let mut values = base.to_vec();
        values.extend(last.iter().cloned());
        values.push(Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        (sql, values)
    }

    /// Reads the page of at most `limit` rows after `last` (`None`: the first page). Each row comes as its key values (its
    /// first columns, which [`KeySeek::page_statement`] requires) and what `row` reads from it. The last row's key is the
    /// next page's `last`. An empty page is the end of the list.
    pub(crate) fn next_page<T>(
        &self,
        conn: &Connection,
        select: &str,
        filter: &str,
        base: &[Value],
        last: Option<&[Value]>,
        limit: usize,
        row: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<(Vec<Value>, T)>> {
        let (sql, values) = self.page_statement(select, filter, base, last, limit);
        self.read_page(conn, &sql, values, row)
    }

    /// [`KeySeek::next_page`] in the row-value form: the same rows, read by [`KeySeek::row_page_statement`]. The index walks
    /// do not use it over their expression key (the module's docs say why), only over plain columns.
    pub(crate) fn next_page_row<T>(
        &self,
        conn: &Connection,
        select: &str,
        filter: &str,
        base: &[Value],
        last: Option<&[Value]>,
        limit: usize,
        row: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<(Vec<Value>, T)>> {
        let (sql, values) = self.row_page_statement(select, filter, base, last, limit);
        self.read_page(conn, &sql, values, row)
    }

    /// Runs a page's statement and reads its rows: each row's key values (its first columns), then what `row` reads.
    fn read_page<T>(
        &self,
        conn: &Connection,
        sql: &str,
        values: Vec<Value>,
        mut row: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<(Vec<Value>, T)>> {
        let mut stmt = conn.prepare_cached(sql)?;
        let mut rows = stmt.query(params_from_iter(values.iter()))?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let key = (0..self.keys.len()).map(|i| r.get::<_, Value>(i)).collect::<rusqlite::Result<Vec<Value>>>()?;
            out.push((key, row(r)?));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    /// A table of 40 rows whose `a` and `b` hold NULLs, with ties, so every key's NULL and tie cases come up.
    fn table() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE t(id INTEGER PRIMARY KEY, a INTEGER, b INTEGER)").unwrap();
        for id in 1..=40i64 {
            let a = if id % 3 == 0 { None } else { Some(id % 4) };
            let b = if id % 5 == 0 { None } else { Some(id % 6) };
            conn.execute("INSERT INTO t(id, a, b) VALUES (?1, ?2, ?3)", params![id, a, b]).unwrap();
        }
        conn
    }

    /// Every page of `keys` over `select` and `filter`, read with `page` rows at a time, concatenated: the ids.
    fn drain(conn: &Connection, keys: &KeySeek, select: &str, filter: &str, base: &[Value], page: usize) -> Vec<i64> {
        let mut out = Vec::new();
        let mut last: Option<Vec<Value>> = None;
        loop {
            let rows =
                keys.next_page(conn, select, filter, base, last.as_deref(), page, |r| r.get::<_, i64>(2)).unwrap();
            let Some((key, _)) = rows.last() else { break };
            last = Some(key.clone());
            out.extend(rows.iter().map(|(_, id)| *id));
            assert!(out.len() <= 40, "a drain that yields more rows than the table holds");
        }
        out
    }

    fn oracle(conn: &Connection, sql: &str) -> Vec<i64> {
        let mut stmt = conn.prepare(sql).unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<Vec<i64>>>().unwrap()
    }

    fn three_keys() -> KeySeek {
        KeySeek::new(vec![
            Key { column: "a", dir: Dir::Asc },
            Key { column: "b", dir: Dir::Desc },
            Key { column: "id", dir: Dir::Asc },
        ])
    }

    #[test]
    fn drains_equal_order_by_at_every_page_size() {
        let conn = table();
        let keys = three_keys();
        let want = oracle(&conn, "SELECT id FROM t ORDER BY a ASC, b DESC, id ASC");
        assert_eq!(want.len(), 40);
        for page in [1, 2, 7, 1024] {
            assert_eq!(drain(&conn, &keys, "SELECT a, b, id FROM t", "1", &[], page), want, "page {page}");
        }
    }

    /// The row-value form drains equal to its `ORDER BY` at every page size, with the NULLs of `a` and `b` in the table: a
    /// cursor on a NULL takes the OR form, and a cursor on values takes the row comparison.
    #[test]
    fn the_row_form_drains_equal_to_order_by_for_ascending_keys() {
        let conn = table();
        let keys = KeySeek::new(vec![
            Key { column: "a", dir: Dir::Asc },
            Key { column: "b", dir: Dir::Asc },
            Key { column: "id", dir: Dir::Asc },
        ]);
        let want = oracle(&conn, "SELECT id FROM t ORDER BY a ASC, b ASC, id ASC");
        assert_eq!(want.len(), 40);
        for page in [1, 2, 7, 1024] {
            let mut out = Vec::new();
            let mut last: Option<Vec<Value>> = None;
            loop {
                let rows = keys
                    .next_page_row(&conn, "SELECT a, b, id FROM t", "1", &[], last.as_deref(), page, |r| {
                        r.get::<_, i64>(2)
                    })
                    .unwrap();
                let Some((key, _)) = rows.last() else { break };
                last = Some(key.clone());
                out.extend(rows.iter().map(|(_, id)| *id));
                assert!(out.len() <= 40, "a drain that yields more rows than the table holds");
            }
            assert_eq!(out, want, "page {page}");
        }
    }

    #[test]
    fn a_filter_with_its_own_parameter_drains_equal_to_its_order_by() {
        let conn = table();
        let keys = three_keys();
        let want = oracle(&conn, "SELECT id FROM t WHERE b > 2 ORDER BY a ASC, b DESC, id ASC");
        let base = [Value::Integer(2)];
        for page in [1, 2, 7, 1024] {
            assert_eq!(drain(&conn, &keys, "SELECT a, b, id FROM t", "b > ?1", &base, page), want, "page {page}");
        }
    }

    #[test]
    fn the_single_key_form_drains_equal_to_its_order_by() {
        let conn = table();
        let keys = KeySeek::single("id", Dir::Desc);
        let want = oracle(&conn, "SELECT id FROM t ORDER BY id DESC");
        for page in [1, 2, 7, 1024] {
            // The key (the first column) and the id (the third, which `drain` reads) are both in the page's rows.
            assert_eq!(drain(&conn, &keys, "SELECT id, 0, id FROM t", "1", &[], page), want, "page {page}");
        }
    }

    #[test]
    fn a_null_cursor_is_followed_by_the_other_nulls_and_then_every_value() {
        let conn = table();
        // The rows after (NULL, 3, 0) in (a ASC, b DESC, id ASC): every row with a value in a (NULL sorts first), and the
        // rows with a NULL a whose b is NULL or at most 3 (a row with b = 3 has an id above 0).
        let keys = three_keys();
        let cursor = [Value::Null, Value::Integer(3), Value::Integer(0)];
        let rows = keys
            .next_page(&conn, "SELECT a, b, id FROM t", "1", &[], Some(&cursor[..]), 1024, |r| r.get::<_, i64>(2))
            .unwrap();
        let ids: Vec<i64> = rows.iter().map(|(_, id)| *id).collect();
        let want =
            oracle(&conn, "SELECT id FROM t WHERE a IS NOT NULL OR b IS NULL OR b <= 3 ORDER BY a ASC, b DESC, id ASC");
        assert_eq!(ids, want);
    }

    #[test]
    fn the_seek_text_binds_the_values_and_tests_the_nulls_in_their_own_slots() {
        let keys = three_keys();
        let seek = keys.seek(None, 1);
        assert_eq!(seek.sql, "1");
        assert!(seek.values.is_empty());
        // Non-NULL values are bound, NULL ones are tested, and the placeholders are consecutive from the slot given.
        let cursor = [Value::Integer(1), Value::Null, Value::Integer(9)];
        let seek = keys.seek(Some(&cursor[..]), 4);
        assert_eq!(seek.values.len(), 2);
        assert!(seek.sql.contains("?4") && seek.sql.contains("?5") && !seek.sql.contains("?6"), "{}", seek.sql);
        assert!(seek.sql.contains("b IS NULL") && seek.sql.contains("a >= ?4"), "{}", seek.sql);
    }
}
