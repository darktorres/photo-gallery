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
//!
//! A statement's time is its run only: the profile times a run from its first step, after any recompile. A statement
//! that SQLite compiled again before a run ([`sql_reprepared`]: its schema changed, or a value bound to it may change its
//! plan)
//! is counted in a flow named `sql.reprepare:` and the same normalised text. Each recompile parses and plans the
//! statement again, which can cost more than its run; the catalog's connections turn on the query planner stability
//! guarantee so that a bound value never asks for one (`pg_dbfile::install_progress`), so a count here is a schema change
//! or a regression.

use std::cell::RefCell;
use std::time::Duration;

use crate::names;
use crate::tally::{Class, here_add};

/// Characters a statement's tally name keeps before it is cut (see the module notes).
pub const MAX_KEY: usize = 160;

/// Characters kept before the hash when a name is cut.
const CUT_AT: usize = 140;

/// Slots in the per-thread cache.
const SLOTS: usize = 64;

/// One cached statement: the text's address, the text, its tally name, and its recompile flow's name once one was counted.
struct Entry {
    addr: usize,
    raw: Box<str>,
    name: &'static str,
    reprepare: Option<&'static str>,
}

/// The prefix of a statement's recompile flow, in place of the statement tally's `sql:`.
const REPREPARE_PREFIX: &str = "sql.reprepare:";

thread_local! {
    static CACHE: RefCell<[Option<Entry>; SLOTS]> = const { RefCell::new([const { None }; SLOTS]) };
}

/// Adds one finished statement: `sql` took `dur` and returned (or changed) `rows` rows. A nested tally named by the
/// normalised statement, in the nearest scope above the calling thread's current span; nothing but movement when there
/// is none.
pub fn sql_stat(sql: &str, dur: Duration, rows: u64) {
    here_add(Class::nested(statement_name(sql)), Some(dur), rows, None);
}

/// Adds `times` recompiles of `sql` before a run (see the module notes): a flow named `sql.reprepare:` and the statement's
/// normalised text, in the nearest scope above the calling thread's current span. Nothing for 0.
pub fn sql_reprepared(sql: &str, times: u64) {
    if times > 0 {
        here_add(Class::flow(reprepare_name(sql)), None, times, None);
    }
}

/// The cache slot of the statement whose text is `sql`.
fn slot_of(sql: &str) -> usize {
    let addr = sql.as_ptr().addr();
    (addr ^ (addr >> 9) ^ sql.len()) % SLOTS
}

/// Runs `f` on the cache's entry for `sql` if the cache holds it (its address and its text), else gives `None`.
fn cached<T>(sql: &str, f: impl FnOnce(&mut Entry) -> T) -> Option<T> {
    let addr = sql.as_ptr().addr();
    CACHE
        .try_with(|cache| {
            let mut cache = cache.try_borrow_mut().ok()?;
            let entry = cache.get_mut(slot_of(sql))?.as_mut()?;
            (entry.addr == addr && *entry.raw == *sql).then(|| f(entry))
        })
        .ok()
        .flatten()
}

/// The tally name of `sql`, from the cache or made and interned.
fn statement_name(sql: &str) -> &'static str {
    if let Some(name) = cached(sql, |entry| entry.name) {
        return name;
    }
    let name = names::leak(normalise(sql));
    // A thread at teardown keeps no cache: the name is then made again on its next statement.
    CACHE
        .try_with(|cache| {
            if let Ok(mut cache) = cache.try_borrow_mut()
                && let Some(entry) = cache.get_mut(slot_of(sql))
            {
                *entry = Some(Entry { addr: sql.as_ptr().addr(), raw: sql.into(), name, reprepare: None });
            }
        })
        .unwrap_or_default();
    name
}

/// The recompile flow's name of `sql` (`sql.reprepare:` and the statement's normalised text), from the cache or made and
/// interned.
fn reprepare_name(sql: &str) -> &'static str {
    let named =
        |name: &'static str| names::leak(format!("{REPREPARE_PREFIX}{}", name.strip_prefix("sql:").unwrap_or(name)));
    if let Some(name) = cached(sql, |entry| *entry.reprepare.get_or_insert_with(|| named(entry.name))) {
        return name;
    }
    let name = named(statement_name(sql));
    // Whether the entry is still cached is not needed: when it is not (it was evicted), the next recompile names it again.
    cached(sql, |entry| entry.reprepare = Some(name)).unwrap_or_default();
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
                    if inner == '\'' && chars.next_if_eq(&'\'').is_none() {
                        break;
                    }
                }
                out.push('?');
                after_word = false;
            }
            '?' => {
                while chars.next_if(char::is_ascii_digit).is_some() {}
                out.push('?');
                after_word = false;
            }
            c if c.is_ascii_digit() && !after_word => {
                while chars.next_if(|d| d.is_ascii_alphanumeric() || *d == '.').is_some() {}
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
        out.push_str(&format!("…#{hash:016x}"));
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

    #[test]
    fn a_recompile_flow_is_named_after_its_statement() {
        let sql = String::from("SELECT  d FROM e WHERE f = ?2");
        let first = reprepare_name(&sql);
        assert_eq!(first, "sql.reprepare:SELECT d FROM e WHERE f = ?");
        assert!(std::ptr::eq(reprepare_name(&sql), first), "the cache keeps the name");
        assert_eq!(statement_name(&sql), "sql:SELECT d FROM e WHERE f = ?", "the statement's own name is unchanged");
    }
}
