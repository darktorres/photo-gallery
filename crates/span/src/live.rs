//! Live span counters (F5): `items`, `bytes`, `failed` and `total` a span's workers add to while it runs, which the
//! watchdog reads in every snapshot. [`Counts`](crate::Counts) sets a span's counters at the end of a step, as events
//! the subscriber reads at close; a [`Live`] add is visible while the span runs, which is why the rates show during it.
//!
//! The counters live in the span's extensions as an `Arc` of [`LiveCounts`]. The subscriber inserts one at each span's
//! creation and keeps a clone, so its watchdog reads them by span number with [`LiveCounts::snapshot`]; [`live`] finds
//! that one (or, under a subscriber that inserts none, inserts one itself). At close the subscriber takes, for each
//! counter, the larger of the live value and the one set through `Counts`.
//!
//! The threads of a span add to its counters under one lock: an add is per folder or per batch, not per entry, and a
//! per-entry loop sums locally and adds once per batch, so the lock is taken rarely and held for an add of a few words.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tracing_subscriber::registry::{LookupSpan, Registry};

/// A span's live counters, shared by the span's extensions, the subscriber's table and every [`Live`] handle.
#[derive(Debug, Default)]
pub struct LiveCounts {
    totals: Mutex<LiveTotals>,
}

/// The values behind a [`LiveCounts`]' lock.
#[derive(Debug, Default)]
struct LiveTotals {
    items: u64,
    bytes: u64,
    failed: u64,
    /// `None` until a total is added (a total of 0 is a real total).
    total: Option<u64>,
}

/// A reading of a span's live counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LiveSnapshot {
    /// Items processed so far.
    pub items: u64,
    /// Bytes processed so far.
    pub bytes: u64,
    /// Items failed so far.
    pub failed: u64,
    /// The total declared so far, if any part of it was.
    pub total: Option<u64>,
}

impl LiveCounts {
    /// The counters now.
    pub fn snapshot(&self) -> LiveSnapshot {
        let totals = self.lock();
        LiveSnapshot { items: totals.items, bytes: totals.bytes, failed: totals.failed, total: totals.total }
    }

    /// Runs `add` on the counters under the lock.
    fn update(&self, add: impl FnOnce(&mut LiveTotals)) {
        add(&mut self.lock());
    }

    fn lock(&self) -> MutexGuard<'_, LiveTotals> {
        self.totals.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A handle on a span's live counters. Inert for a disabled span (or one no registry holds).
#[derive(Debug, Clone, Default)]
pub struct Live {
    counts: Option<Arc<LiveCounts>>,
}

/// The live counters of `span` (see the module notes).
pub fn live(span: &tracing::Span) -> Live {
    let counts = span
        .with_subscriber(|(id, dispatch)| {
            let registry = dispatch.downcast_ref::<Registry>()?;
            let span_ref = registry.span(id)?;
            let mut extensions = span_ref.extensions_mut();
            if let Some(counts) = extensions.get_mut::<Arc<LiveCounts>>() {
                return Some(Arc::clone(counts));
            }
            let counts = Arc::new(LiveCounts::default());
            extensions.insert(Arc::clone(&counts));
            Some(counts)
        })
        .flatten();
    Live { counts }
}

impl Live {
    /// Adds `n` items processed.
    pub fn items(&self, n: u64) {
        if let Some(counts) = &self.counts {
            counts.update(|totals| totals.items = totals.items.saturating_add(n));
        }
    }

    /// Adds `n` bytes processed.
    pub fn bytes(&self, n: u64) {
        if let Some(counts) = &self.counts {
            counts.update(|totals| totals.bytes = totals.bytes.saturating_add(n));
        }
    }

    /// Adds `n` items failed.
    pub fn failed(&self, n: u64) {
        if let Some(counts) = &self.counts {
            counts.update(|totals| totals.failed = totals.failed.saturating_add(n));
        }
    }

    /// Adds `n` to the span's total (what it will process): a span that learns its total in parts (one per root) adds
    /// each part.
    pub fn total(&self, n: u64) {
        if let Some(counts) = &self.counts {
            counts.update(|totals| totals.total = Some(totals.total.unwrap_or(0).saturating_add(n)));
        }
    }

    /// The counters now, or `None` when the handle is inert.
    pub fn snapshot(&self) -> Option<LiveSnapshot> {
        self.counts.as_ref().map(|counts| counts.snapshot())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    #[test]
    fn adds_reach_the_counters_in_the_spans_extensions() {
        let subscriber = tracing_subscriber::registry();
        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!("live.test");
            let a = live(&span);
            let b = live(&span);
            a.items(3);
            b.items(4);
            a.bytes(10);
            b.failed(1);
            assert_eq!(a.snapshot().and_then(|s| s.total), None, "no total until one is added");
            b.total(0);
            let read = a.snapshot().unwrap();
            assert_eq!(read, LiveSnapshot { items: 7, bytes: 10, failed: 1, total: Some(0) });
            let shared = span.with_subscriber(|(id, dispatch)| {
                let registry = dispatch.downcast_ref::<Registry>()?;
                let span_ref = registry.span(id)?;
                span_ref.extensions().get::<Arc<LiveCounts>>().map(|c| c.snapshot())
            });
            assert_eq!(shared.flatten().map(|s| s.items), Some(7), "the subscriber reads the same counters");
        });
    }

    #[test]
    fn a_disabled_span_is_inert() {
        let subscriber = tracing_subscriber::registry().with(tracing_subscriber::filter::LevelFilter::INFO);
        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::debug_span!("live.test.disabled");
            let counts = live(&span);
            counts.items(5);
            assert_eq!(counts.snapshot(), None);
        });
    }
}
