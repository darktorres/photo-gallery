//! The interned name table: every step, wait reason, trace name and SQL statement name the process uses, numbered once.
//!
//! The open-step stack and the trace stream store a name as its code (a `u32`), because an atomic cannot hold a `&str`
//! without unsafe code; the watchdog and the trace drain turn codes back into names through this table. The table is
//! append-only and holds each distinct name once, so it is bounded by the program's distinct names (its classes, its
//! reasons and its SQL statements), never by the library's size.
//!
//! A code is found through a per-thread direct-mapped cache keyed by the name's address and length, so the hot path (a
//! timer's push) is a few loads; only a miss takes the table's lock. Two literals that the compiler merged (one a prefix
//! of the other) share an address but not a length, so the key tells them apart; two copies of the same text at
//! different addresses get the same code from the table.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The table: the names in code order (code = index + 1; code 0 means "no name") and the index by text.
struct Table {
    /// The names, code - 1 being the index.
    names: Vec<&'static str>,
    /// The code of each name.
    codes: BTreeMap<&'static str, u32>,
}

/// The process's name table.
static TABLE: Mutex<Table> = Mutex::new(Table { names: Vec::new(), codes: BTreeMap::new() });

/// The owned names interned from text that is not `'static` (SQL statements): each distinct text is leaked once, so
/// the leak is bounded by the program's distinct statements.
static OWNED: Mutex<BTreeMap<String, &'static str>> = Mutex::new(BTreeMap::new());

/// The largest code a record can carry: the trace record packs a code into 24 bits. A table that ever grew past it
/// would give its later names this code ("too many names"), which no real program reaches.
pub(crate) const MAX_CODE: u32 = 0x00FF_FFFF;

/// Slots in the per-thread cache.
const CACHE_SLOTS: usize = 64;

/// One cache slot: the name's address, its length, and its code (0 for an empty slot).
type Slot = (usize, usize, u32);

thread_local! {
    /// This thread's cache of codes by name address and length.
    static CACHE: [Cell<Slot>; CACHE_SLOTS] = const { [const { Cell::new((0, 0, 0)) }; CACHE_SLOTS] };
}

/// The code of `name`, interning it on first use. Cheap on a hit (the per-thread cache); a miss takes the table's lock.
pub(crate) fn code(name: &'static str) -> u32 {
    let addr = name.as_ptr().addr();
    let len = name.len();
    let slot = (addr ^ (addr >> 7) ^ len.rotate_left(5)) % CACHE_SLOTS;
    let cached = CACHE.try_with(|cache| cache.get(slot).map(Cell::get)).ok().flatten();
    if let Some((a, l, code)) = cached
        && a == addr
        && l == len
        && code != 0
    {
        return code;
    }
    let code = intern(name);
    // A thread at teardown keeps no cache: the code is then looked up again on its next use.
    CACHE
        .try_with(|cache| {
            if let Some(cell) = cache.get(slot) {
                cell.set((addr, len, code));
            }
        })
        .unwrap_or_default();
    code
}

/// The code of `name` from the table, adding it when it is new.
fn intern(name: &'static str) -> u32 {
    let mut table = lock(&TABLE);
    if let Some(code) = table.codes.get(name) {
        return *code;
    }
    let code = u32::try_from(table.names.len()).map_or(MAX_CODE, |n| n.saturating_add(1).min(MAX_CODE));
    if code < MAX_CODE {
        table.names.push(name);
        *table.codes.entry(name).or_insert(code)
    } else {
        code
    }
}

/// A `'static` copy of `text`, made once per distinct text (the SQL statement names).
pub(crate) fn leak(text: String) -> &'static str {
    let mut owned = lock(&OWNED);
    if let Some(name) = owned.get(&text) {
        return name;
    }
    let name: &'static str = Box::leak(text.clone().into_boxed_str());
    owned.entry(text).or_insert(name)
}

/// The name of `code`, if it is one the table gave.
pub(crate) fn name(code: u32) -> Option<&'static str> {
    let index = usize::try_from(code.checked_sub(1)?).ok()?;
    lock(&TABLE).names.get(index).copied()
}

/// Every name with its code, in code order.
pub(crate) fn all() -> Vec<(u32, &'static str)> {
    lock(&TABLE)
        .names
        .iter()
        .enumerate()
        .filter_map(|(index, name)| Some((u32::try_from(index).ok()?.checked_add(1)?, *name)))
        .collect()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_keeps_its_code_and_reads_back() {
        let a = code("names.test.alpha");
        let b = code("names.test.beta");
        assert_ne!(a, b);
        assert_eq!(code("names.test.alpha"), a, "a second lookup is the cached code");
        assert_eq!(name(a), Some("names.test.alpha"));
        assert_eq!(name(0), None, "code 0 is no name");
        assert!(all().contains(&(b, "names.test.beta")));
    }

    #[test]
    fn a_prefix_that_shares_an_address_is_a_different_name() {
        let whole: &'static str = "names.test.prefix_and_more";
        let prefix: &'static str = whole.get(..17).unwrap_or_default();
        assert_ne!(code(whole), code(prefix));
        assert_eq!(name(code(prefix)), Some("names.test.prefix"));
    }

    #[test]
    fn equal_text_at_two_addresses_is_one_name() {
        let leaked = leak("names.test.owned".to_string());
        assert_eq!(code(leaked), code("names.test.owned"));
        assert!(std::ptr::eq(leak("names.test.owned".to_string()), leaked), "a text is leaked once");
    }
}
