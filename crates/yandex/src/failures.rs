//! The failures a client or a fetcher has met, counted per class. The first failure of a class is a `warn`, so a run
//! of the same one (a captcha on every picture) is one line; every failure is a `trace` with its running count. A class
//! names what failed, never the message it came with: a transport error's text can carry the address it failed on, and
//! an address's query carries the search.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::types::YandexError;

/// The failures one client or fetcher has met, by class. The classes are the error kinds, the reasons an answer
/// can lack and the HTTP status codes, so the table is bounded by those and not by how many pictures were searched.
#[derive(Debug, Default)]
pub(crate) struct Failures {
    counts: Mutex<BTreeMap<String, u64>>,
}

impl Failures {
    /// `result`, with its failure counted: a `trace` for each, and a `warn` for the first of its class. `what` names
    /// the request the result is for.
    pub(crate) fn note<T>(&self, what: &'static str, result: Result<T, YandexError>) -> Result<T, YandexError> {
        if let Err(error) = &result {
            let class = class(error);
            let count = {
                let mut counts = self.lock();
                let slot = counts.entry(class.clone()).or_insert(0);
                *slot = slot.saturating_add(1);
                *slot
            };
            tracing::trace!(what, class = %class, count, "Yandex request failed");
            if count == 1 {
                tracing::warn!(what, class = %class, "Yandex request failed: the first of its class");
            }
        }
        result
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, u64>> {
        // A thread that panicked while counting leaves the counts as they were, and the next failure is still counted.
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The class of a failure: what it is, never what it says.
fn class(error: &YandexError) -> String {
    match error {
        YandexError::Captcha => "captcha".to_string(),
        YandexError::Status(status) => format!("status {status}"),
        YandexError::FileStatus(status) => format!("file status {status}"),
        YandexError::Transport(_) => "transport".to_string(),
        YandexError::Unexpected(reason) => format!("unexpected {reason:?}"),
    }
}
