//! Where a search or a save gets its Yandex calls, and why they fail. A leaf: its signatures use only `pg_yandex` types
//! and its own error, so the parent (`yandex`) and its children `images` and `replay` (which implements the trait for a
//! recorded session) depend on it, and it depends on none of them.

use pg_model::yandex::RequestError;
use pg_yandex::{OtherSize, Similar, Upload, YandexError};

/// Why a call of a search or a save failed: the client's error, or one of the app's own cases.
#[derive(Clone, Debug, thiserror::Error)]
pub enum SourceError {
    /// Yandex failed (see `YandexError`).
    #[error(transparent)]
    Yandex(#[from] YandexError),
    /// A result file that is not an image this app decodes (the reason is what failed).
    #[error("not an image this app can decode: {0}")]
    Undecodable(&'static str),
    /// A recorded session (`replay`) that can't answer: why.
    #[error("recorded Yandex session: {0}")]
    Recorded(String),
    /// The app is closing: a result file is not waited for, and none is fetched any more.
    #[error("the app is closing")]
    Closed,
    /// The search that held the result, or the save's files, is no longer shown.
    #[error("the search is no longer shown")]
    NoSearch,
    /// The result's file is one the user marked unavailable (`Search::mark`): the result is dead, as one that cannot be
    /// fetched is.
    #[error("marked unavailable")]
    Marked,
}

impl From<SourceError> for RequestError {
    /// The error as data, for the front ends to word.
    fn from(e: SourceError) -> Self {
        match e {
            SourceError::Yandex(e) => e.into(),
            SourceError::Undecodable(reason) => RequestError::Undecodable(reason.to_string()),
            SourceError::Recorded(error) => RequestError::Recorded(error),
            // A transfer cut short by the close: the transport's failure, as the request was ended.
            SourceError::Closed => RequestError::Transport("the app is closing".to_string()),
            SourceError::NoSearch => RequestError::NoSearch,
            // A marked result leaves the grid and is never asked for again by the front end, so its error is not worded.
            SourceError::Marked => RequestError::Undecodable("marked unavailable".to_string()),
        }
    }
}

/// Where a search or a save gets its Yandex calls: the real client, or a recorded session that stands in for it.
/// Each search makes its own, on its thread. A save makes none: it takes its files from the search on screen.
pub trait Source {
    /// Uploads `image`, and says what Yandex made of it.
    fn upload(&mut self, image: &[u8]) -> Result<Upload, SourceError>;
    /// The other sizes Yandex has for an upload.
    fn other_sizes(&mut self, up: &Upload) -> Result<Vec<OtherSize>, SourceError>;
    /// The similar images for an upload, up to `max_pages` pages.
    fn similar(&mut self, up: &Upload, max_pages: u32) -> Result<Similar, SourceError>;
}
