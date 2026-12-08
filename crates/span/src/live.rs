//! Live span counters (F5): `items`, `bytes`, `failed` and `total` a span's workers add to while it runs, which the
//! watchdog reads in every snapshot. [`Counts`](crate::Counts) sets a span's counters through `span.record`, which goes
//! through the subscriber's table and is too costly to call often, so emitters used to set them only at close and the
//! live rates showed 0; a [`Live`] add is one relaxed atomic add.
//!
//! The counters live in the span's extensions as an `Arc<`[`LiveCounts`]`>`. The subscriber inserts one at each span's
//! creation and keeps a clone, so its watchdog reads them by span number with [`LiveCounts::snapshot`]; [`live`] finds
//! that one (or, under a subscriber that inserts none, inserts one itself). At close the subscriber takes, for each
//! counter, the larger of the live value and the one set through `Counts`.
//!
//! Each add is an atomic add on a cache line the span's threads share: right for per-folder and per-batch adds. A
//! per-entry loop sums locally and adds once per batch.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use tracing_subscriber::registry::{LookupSpan, Registry};

/// A span's live counters, shared by the span's extensions, the subscriber's table and every [`Live`] handle.
#[derive(Debug, Default)]
pub struct LiveCounts {
    items: AtomicU64,
    bytes: AtomicU64,
    failed: AtomicU64,
    total: AtomicU64,
    /// Whether any `total` was added (a total of 0 is a real total).
    has_total: AtomicBool,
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
        LiveSnapshot {
            items: self.items.load(Ordering::Relaxed),
            bytes: self.bytes.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
            total: self.has_total.load(Ordering::Relaxed).then(|| self.total.load(Ordering::Relaxed)),
        }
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
            counts.items.fetch_add(n, Ordering::Relaxed);
        }
    }

    /// Adds `n` bytes processed.
    pub fn bytes(&self, n: u64) {
        if let Some(counts) = &self.counts {
            counts.bytes.fetch_add(n, Ordering::Relaxed);
        }
    }

    /// Adds `n` items failed.
    pub fn failed(&self, n: u64) {
        if let Some(counts) = &self.counts {
            counts.failed.fetch_add(n, Ordering::Relaxed);
        }
    }

    /// Adds `n` to the span's total (what it will process): a span that learns its total in parts (one per root) adds
    /// each part.
    pub fn total(&self, n: u64) {
        if let Some(counts) = &self.counts {
            counts.total.fetch_add(n, Ordering::Relaxed);
            counts.has_total.store(true, Ordering::Relaxed);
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
