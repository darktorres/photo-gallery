//! The viewer's fit outcomes, on their way from an image provider's thread to the gallery's model. A fit is made off the
//! Qt thread, so the outcome is reported through a sink the model installs (`set_sink`) and that delivers it to the Qt
//! thread itself. With no sink set the outcome is dropped: nothing shows it.

use std::sync::{Arc, Mutex, PoisonError};

use pg_model::ids::FileId;

/// A fit of the viewer's picture, as its outcome goes to the sink: the file the fit was for, and the code the model
/// shows (`GalleryModel.viewedFitError`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FitOutcome {
    /// The file the fit was for.
    pub file: FileId,
    /// 0 when the fit worked; else the failure's code (`fit_code`): 1 the original is unavailable, 2 it doesn't decode, 3 it
    /// was being rewritten past the wait.
    pub code: i32,
}

/// Where the outcomes go: a sink that may be called from any thread.
pub type Sink = Arc<dyn Fn(FitOutcome) + Send + Sync>;

/// The sink set now (`set_sink`): `None` until the gallery's model is made, and again after it is dropped.
static SINK: Mutex<Option<Sink>> = Mutex::new(None);

/// Sets the sink the outcomes go to, or clears it with `None`. The model sets one when it is made and clears it when it is
/// dropped; a live reload drops the old model before it makes the new one.
pub fn set_sink(sink: Option<Sink>) {
    *SINK.lock().unwrap_or_else(PoisonError::into_inner) = sink;
}

/// Reports a fit's outcome to the sink set now. The sink runs outside the lock, so it may set or clear the sink itself.
pub fn report(outcome: FitOutcome) {
    let sink = SINK.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(sink) = sink {
        sink(outcome);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// One test for the whole sink: the sink is process-wide, so tests that set it would race each other.
    #[test]
    fn reports_go_to_the_sink_set_and_are_dropped_after_it_is_cleared() {
        let got: Arc<Mutex<Vec<FitOutcome>>> = Arc::default();
        let seen = Arc::clone(&got);
        set_sink(Some(Arc::new(move |o| {
            seen.lock().unwrap_or_else(PoisonError::into_inner).push(o);
        })));
        let first = FitOutcome { file: FileId::new(7), code: 0 };
        let second = FitOutcome { file: FileId::new(8), code: 2 };
        report(first);
        // From another thread too: a provider's fit reports off the Qt thread.
        let joined = std::thread::spawn(move || report(second)).join();
        assert!(joined.is_ok(), "the reporting thread panicked");
        set_sink(None);
        report(FitOutcome { file: FileId::new(9), code: 1 });
        assert_eq!(*got.lock().unwrap_or_else(PoisonError::into_inner), vec![first, second]);
    }
}
