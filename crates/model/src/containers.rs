//! Changes to a map, a set, a queue or an `Option` whose answer the caller does not want, each under a name that says what
//! happens to the value that was there. The standard calls return that value, or whether there was one; here it is
//! dropped, in one place. A caller that wants the answer uses the standard call.

use alloc::collections::btree_map::{Entry, VacantEntry};
use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use core::borrow::Borrow;

/// Changes to a map that return nothing.
pub trait MapExt<K, V> {
    /// Sets the value of `key`, in place of any value it had.
    fn put(&mut self, key: K, value: V);

    /// Sets the value of a `key` that is new by construction (a ticket, a piece read once). A key that was there is a
    /// mistake in the program: a debug build stops, and a release build takes the new value, as [`MapExt::put`] does.
    #[track_caller]
    fn put_new(&mut self, key: K, value: V);

    /// Sets the value of `key` when it has none, and leaves the value it has otherwise.
    fn keep_first(&mut self, key: K, value: V);

    /// Removes `key`, if it is there.
    fn forget<Q: Ord + ?Sized>(&mut self, key: &Q)
    where
        K: Borrow<Q>;
}

impl<K: Ord, V> MapExt<K, V> for BTreeMap<K, V> {
    fn put(&mut self, key: K, value: V) {
        drop(self.insert(key, value));
    }

    fn put_new(&mut self, key: K, value: V) {
        let was = self.insert(key, value);
        debug_assert!(was.is_none(), "a key that must be new was already in the map");
    }

    fn keep_first(&mut self, key: K, value: V) {
        if let Entry::Vacant(slot) = self.entry(key) {
            slot.fill(value);
        }
    }

    fn forget<Q: Ord + ?Sized>(&mut self, key: &Q)
    where
        K: Borrow<Q>,
    {
        drop(self.remove(key));
    }
}

/// The insert of a map's vacant entry, which returns nothing.
pub trait VacantExt<V> {
    /// Gives the entry its value.
    fn fill(self, value: V);
}

impl<K: Ord, V> VacantExt<V> for VacantEntry<'_, K, V> {
    fn fill(self, value: V) {
        /// Ends the borrow of a value that needs nothing more.
        fn done<T: ?Sized>(_: &mut T) {}
        done(self.insert(value));
    }
}

/// Changes to a set that return nothing.
pub trait SetExt<T> {
    /// Puts `value` in the set, in place of an equal one.
    fn put(&mut self, value: T);

    /// Puts in a `value` that is new by construction. One that was there is a mistake in the program: a debug build stops,
    /// and a release build goes on, as [`SetExt::put`] does.
    #[track_caller]
    fn put_new(&mut self, value: T);

    /// Removes `value`, if it is there.
    fn forget<Q: Ord + ?Sized>(&mut self, value: &Q)
    where
        T: Borrow<Q>;
}

impl<T: Ord> SetExt<T> for BTreeSet<T> {
    fn put(&mut self, value: T) {
        drop(self.replace(value));
    }

    fn put_new(&mut self, value: T) {
        let was = self.replace(value);
        debug_assert!(was.is_none(), "a value that must be new was already in the set");
    }

    fn forget<Q: Ord + ?Sized>(&mut self, value: &Q)
    where
        T: Borrow<Q>,
    {
        drop(self.take(value));
    }
}

/// Changes to a queue that return nothing.
pub trait QueueExt<T> {
    /// Drops the first item, if there is one.
    fn drop_front(&mut self);

    /// Puts `value` last and keeps only the last `keep` items. The oldest leave first, so the queue never holds more than
    /// `keep`.
    fn push_last(&mut self, value: T, keep: usize);
}

impl<T> QueueExt<T> for VecDeque<T> {
    fn drop_front(&mut self) {
        drop(self.pop_front());
    }

    fn push_last(&mut self, value: T, keep: usize) {
        let Some(before) = keep.checked_sub(1) else {
            self.clear();
            return;
        };
        while self.len() > before {
            self.drop_front();
        }
        self.push_back(value);
    }
}

/// The change to an `Option` that keeps the value it has.
pub trait OptionExt<T> {
    /// Sets the value when there is none, and leaves the value there is otherwise.
    fn keep_first(&mut self, value: T);
}

impl<T> OptionExt<T> for Option<T> {
    fn keep_first(&mut self, value: T) {
        if self.is_none() {
            *self = Some(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::String;
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn a_map_puts_keeps_the_first_and_forgets() {
        let mut map = BTreeMap::new();
        map.put_new(String::from("a"), 1);
        map.put(String::from("a"), 2);
        map.keep_first(String::from("a"), 3);
        map.keep_first(String::from("b"), 4);
        assert_eq!(map.iter().map(|(k, v)| (k.as_str(), *v)).collect::<Vec<_>>(), [("a", 2), ("b", 4)]);
        map.forget("a");
        map.forget("none");
        assert_eq!(map.len(), 1);
    }

    #[test]
    fn a_set_puts_and_forgets() {
        let mut set = BTreeSet::new();
        set.put_new(String::from("a"));
        set.put(String::from("a"));
        assert_eq!(set.len(), 1);
        set.forget("none");
        set.forget("a");
        assert!(set.is_empty());
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "already in the map")]
    fn a_repeated_new_key_stops_a_debug_build() {
        let mut map = BTreeMap::from([(1, "a")]);
        map.put_new(1, "b");
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "already in the set")]
    fn a_repeated_new_value_stops_a_debug_build() {
        let mut set = BTreeSet::from([1]);
        set.put_new(1);
    }

    #[test]
    fn a_queue_keeps_its_last_items() {
        let mut queue = VecDeque::new();
        for n in 1..=5 {
            queue.push_last(n, 3);
        }
        assert_eq!(queue, [3, 4, 5]);
        queue.push_last(6, 1);
        assert_eq!(queue, [6]);
        queue.drop_front();
        queue.drop_front();
        assert!(queue.is_empty());
        queue.push_last(7, 0);
        assert!(queue.is_empty(), "a queue that keeps nothing takes nothing");
    }

    #[test]
    fn an_option_keeps_its_first_value() {
        let mut first = None;
        first.keep_first(1);
        first.keep_first(2);
        assert_eq!(first, Some(1));
    }
}
