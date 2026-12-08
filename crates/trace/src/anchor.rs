//! The anchor that turns a stage's instant into milliseconds since the process was created. It is taken at `install`,
//! before the stages the profilers measure, so the anchor's own cost is outside that window. A leaf: the report (`sink`)
//! and a late stage (`stages`) both read it.

use std::sync::OnceLock;
use std::time::Instant;

/// An instant, with the process's age in milliseconds at that same moment.
struct Anchor {
    at: Instant,
    age_ms: f64,
}

/// The anchor, taken on first use.
static ANCHOR: OnceLock<Anchor> = OnceLock::new();

/// The anchor, taken now if no one has taken it yet.
fn anchor() -> &'static Anchor {
    ANCHOR.get_or_init(|| Anchor { at: Instant::now(), age_ms: pg_platform::clock::process_age_ms() })
}

/// Takes the anchor now, if no one has taken it yet.
pub(crate) fn take() {
    let _ = anchor();
}

/// The milliseconds since the process was created at which a stage was first reached, or `None` if it has not been.
pub(crate) fn since_process(mark: &OnceLock<Instant>) -> Option<f64> {
    let instant = *mark.get()?;
    let anchor = anchor();
    let offset_ms = if instant >= anchor.at {
        instant.duration_since(anchor.at).as_secs_f64() * 1e3
    } else {
        -(anchor.at.duration_since(instant).as_secs_f64() * 1e3)
    };
    Some((anchor.age_ms + offset_ms).max(0.0))
}
