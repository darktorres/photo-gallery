//! What a list shows of its read: the rows the last read gave, a read asked for since over rows that are kept, nothing yet,
//! or a read that failed. A listing is `Ok(rows)` or `Failed(error)`: a read that fails never becomes an empty list, and the
//! window shows the failure as an error. The rows a read gave are kept only as stale, while a newer read is under way. Qt-free:
//! the desktop's models hold one each (the UI review's "Listing state").

/// The state of a read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Read<T, E> {
    /// Nothing has come in yet, and there are no rows to keep.
    #[default]
    Pending,
    /// The last read gave `T`, and nothing has changed since it was asked for.
    Ready(T),
    /// The last read gave `T`, but a newer read has been asked for since: `T` is kept until that one comes in, and is not
    /// shown as current.
    Stale(T),
    /// The last read failed with `E`.
    Failed(E),
}

impl<T, E> Read<T, E> {
    /// A newer read is asked for. The rows the last read gave are kept as stale; a failure (which has no rows to keep)
    /// and nothing yet are pending.
    #[must_use]
    pub fn ask(self) -> Self {
        match self {
            Read::Ready(value) | Read::Stale(value) => Read::Stale(value),
            Read::Pending | Read::Failed(_) => Read::Pending,
        }
    }

    /// The rows the last read gave, current or kept as stale; `None` while nothing has come in and after a failure.
    pub fn value(&self) -> Option<&T> {
        match self {
            Read::Ready(value) | Read::Stale(value) => Some(value),
            Read::Pending | Read::Failed(_) => None,
        }
    }

    /// Whether the rows shown are the current read's: a read came in, and no newer one has been asked for since.
    pub fn is_ready(&self) -> bool {
        matches!(self, Read::Ready(_))
    }

    /// Whether the read is not in yet, so what shows (if anything) is not the current one: pending or stale.
    pub fn is_pending(&self) -> bool {
        matches!(self, Read::Pending | Read::Stale(_))
    }

    /// The failure of the last read, if it failed.
    pub fn failure(&self) -> Option<&E> {
        match self {
            Read::Failed(error) => Some(error),
            Read::Pending | Read::Ready(_) | Read::Stale(_) => None,
        }
    }
}

impl<T, E> From<Result<T, E>> for Read<T, E> {
    /// A read that came in: its rows are current, or its failure is what shows.
    fn from(result: Result<T, E>) -> Self {
        match result {
            Ok(value) => Read::Ready(value),
            Err(error) => Read::Failed(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{vec, vec::Vec};

    type Rows = Read<Vec<u8>, &'static str>;

    #[test]
    fn a_read_that_comes_in_is_current_or_failed() {
        assert_eq!(Rows::from(Ok(vec![1])), Read::Ready(vec![1]));
        assert_eq!(Rows::from(Err("gone")), Read::Failed("gone"));
        assert!(Rows::from(Ok(vec![])).is_ready());
        assert!(!Rows::from(Err("gone")).is_ready());
    }

    #[test]
    fn a_newer_read_keeps_the_rows_as_stale_and_a_failure_has_none_to_keep() {
        assert_eq!(Rows::Ready(vec![1]).ask(), Rows::Stale(vec![1]));
        assert_eq!(Rows::Stale(vec![1]).ask(), Rows::Stale(vec![1]));
        assert_eq!(Rows::Failed("gone").ask(), Rows::Pending, "the failure is about the read before");
        assert_eq!(Rows::Pending.ask(), Rows::Pending);
    }

    #[test]
    fn only_a_current_or_stale_read_has_rows_to_show() {
        assert_eq!(Rows::Ready(vec![1]).value(), Some(&vec![1]));
        assert_eq!(Rows::Stale(vec![1]).value(), Some(&vec![1]));
        assert_eq!(Rows::Pending.value(), None);
        assert_eq!(Rows::Failed("gone").value(), None, "a failed listing is never an empty one");
    }

    #[test]
    fn pending_and_stale_are_not_yet_the_current_read() {
        assert!(Rows::Pending.is_pending());
        assert!(Rows::Stale(vec![1]).is_pending());
        assert!(!Rows::Ready(vec![1]).is_pending());
        assert!(!Rows::Failed("gone").is_pending());
        assert_eq!(Rows::Failed("gone").failure(), Some(&"gone"));
        assert_eq!(Rows::Ready(vec![1]).failure(), None);
    }

    #[test]
    fn a_clear_is_pending_and_keeps_nothing() {
        // A reset, as a cleared query is: the rows of the old read are not kept for the new one.
        let cleared: Rows = Rows::Pending;
        assert_eq!(cleared.value(), None);
    }
}
