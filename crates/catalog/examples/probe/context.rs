//! `Context`: the words of a failure, for `?` on a call or a missing value.

use crate::result::Result;

/// The words of a failure: `words: error` for a failed call, the words alone for a missing value.
pub(crate) trait Context<T> {
    fn context(self, words: &str) -> Result<T>;
}

impl<T, E: std::fmt::Display> Context<T> for std::result::Result<T, E> {
    fn context(self, words: &str) -> Result<T> {
        self.map_err(|e| format!("{words}: {e}").into())
    }
}

impl<T> Context<T> for Option<T> {
    fn context(self, words: &str) -> Result<T> {
        self.ok_or_else(|| words.into())
    }
}
