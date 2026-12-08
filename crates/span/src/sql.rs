//! The SQL statement profile (F11, Q8): one call per finished statement, from `pg-dbfile`'s `trace_v2` profile hook,
//! totalled as a nested tally per statement in the nearest scope.
//!
//! A statement's tally is named `sql:` and its normalised text: whitespace collapsed, string and number literals and
//! numbered parameters replaced by `?`, and a run of `?` in a list (`?, ?, ?`) folded into one, so a statement whose
//! text varies only by its literals or its list length is one tally. A text over [`MAX_KEY`] characters is cut and
//! ends with `…#` and a hash of the whole normalised text, so two long statements that share a start stay apart. The
//! names are interned once each, so they are bounded by the program's distinct statements.
//!
//! The hook gives the statement's text as SQLite holds it, at the same address for every run of a prepared statement;
//! a per-thread cache keyed by that address (and checked against the text) finds the name with no allocation.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::time::Duration;

use crate::names;
use crate::tally::{Class, here_add};

/// Characters a statement's tally name keeps before it is cut (see the module notes).
pub const MAX_KEY: usize = 160;

/// Characters kept before the hash when a name is cut.
const CUT_AT: usize = 140;

/// Slots in the per-thread cache.
const SLOTS: usize = 64;

/// One cached statement: the text's address, the text, and its tally name.
struct Entry {
    addr: usize,
    raw: Box<str>,
    name: &'static str,
}

thread_local! {
    static CACHE: RefCell<[Option<Entry>; SLOTS]> = const { RefCell::new([const { None }; SLOTS]) };
}

/// Adds one finished statement: `sql` took `dur` and returned (or changed) `rows` rows. A nested tally named by the
/// normalised statement, in the nearest scope above the calling thread's current span; nothing but movement when there
/// is none.
pub fn sql_stat(sql: &str, dur: Duration, rows: u64) {
    here_add(Class::nested(statement_name(sql)), Some(dur), rows, None);
}

/// The tally name of `sql`, from the cache or made and interned.
fn statement_name(sql: &str) -> &'static str {
    let addr = sql.as_ptr().addr();
    let slot = (addr ^ (addr >> 9) ^ sql.len()) % SLOTS;
    let cached = CACHE
        .try_with(|cache| {
            let cache = cache.try_borrow().ok()?;
            let entry = cache.get(slot)?.as_ref()?;
            (entry.addr == addr && *entry.raw == *sql).then_some(entry.name)
        })
        .ok()
        .flatten();
    if let Some(name) = cached {
        return name;
    }
    let name = names::leak(normalise(sql));
    let _ = CACHE.try_with(|cache| {
        if let Ok(mut cache) = cache.try_borrow_mut()
            && let Some(entry) = cache.get_mut(slot)
        {
            *entry = Some(Entry { addr, raw: sql.into(), name });
        }
    });
    name
}

/// The tally name of a statement's text (see the module notes).
pub(crate) fn normalise(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len().min(MAX_KEY) + 8);
    out.push_str("sql:");
    let prefix = out.len();
    let mut chars = sql.chars().peekable();
    let mut space = false;
    let mut after_word = false;
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            space = true;
            after_word = false;
            continue;
        }
        if space && out.len() > prefix {
            out.push(' ');
        }
        space = false;
        match c {
            '\'' => {
                // A string literal, with '' as an escaped quote.
                while let Some(inner) = chars.next() {
                    if inner == '\'' {
                        if chars.peek() == Some(&'\'') {
                            chars.next();
                        } else {
                            break;
                        }
                    }
                }
                out.push('?');
                after_word = false;
            }
            '?' => {
                while chars.peek().is_some_and(char::is_ascii_digit) {
                    chars.next();
                }
                out.push('?');
                after_word = false;
            }
            c if c.is_ascii_digit() && !after_word => {
                while chars.peek().is_some_and(|d| d.is_ascii_alphanumeric() || *d == '.') {
                    chars.next();
                }
                out.push('?');
                after_word = false;
            }
            c => {
                out.push(c);
                after_word = c.is_alphanumeric() || c == '_';
            }
        }
    }
    loop {
        let folded = out.replace("?, ?", "?").replace("?,?", "?");
        if folded == out {
            break;
        }
        out = folded;
    }
    if out.chars().count() > MAX_KEY {
        let cut = out.char_indices().nth(CUT_AT).map_or(out.len(), |(index, _)| index);
        let hash = fnv1a(out.as_bytes());
        out.truncate(cut);
        let _ = write!(out, "…#{hash:016x}");
    }
    out
}

/// FNV-1a, 64-bit: a fixed hash, so a statement's name is the same in every run.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_whitespace_and_lists_fold() {
        assert_eq!(
            normalise("SELECT id\n  FROM files   WHERE folder = ?1 AND name = 'a''b' LIMIT 4096"),
            "sql:SELECT id FROM files WHERE folder = ? AND name = ? LIMIT ?"
        );
        assert_eq!(normalise("DELETE FROM t WHERE id IN (?, ?, ?,?)"), "sql:DELETE FROM t WHERE id IN (?)");
        assert_eq!(normalise("SELECT t1.x FROM t1"), "sql:SELECT t1.x FROM t1", "digits in a name stay");
        assert_eq!(normalise("SELECT 1.5e3"), "sql:SELECT ?");
    }

    #[test]
    fn a_long_statement_is_cut_but_stays_distinct() {
        let long_a = format!("SELECT {} FROM a", "x, ".repeat(100));
        let long_b = format!("SELECT {} FROM b", "x, ".repeat(100));
        let a = normalise(&long_a);
        let b = normalise(&long_b);
        assert_ne!(a, b);
        assert!(a.chars().count() <= MAX_KEY, "{a}");
        assert!(a.contains("…#"));
    }

    #[test]
    fn a_statement_is_named_once_and_found_again() {
        let sql = String::from("SELECT  a FROM b WHERE c = ?");
        let first = statement_name(&sql);
        assert_eq!(first, "sql:SELECT a FROM b WHERE c = ?");
        assert!(std::ptr::eq(statement_name(&sql), first), "the cache returns the interned name");
        let other = String::from("SELECT a FROM b WHERE c = 5");
        assert!(std::ptr::eq(statement_name(&other), first), "the same statement with another literal");
    }
}
