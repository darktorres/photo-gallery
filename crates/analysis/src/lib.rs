//! What the import computes from a file: its kind, size, orientation, frames and dates from the header and the
//! container (no decode), and the duplicate hashes, the border detector and the PDQ hasher the later passes use. No
//! catalog and no file writes here, and no UI.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

pub mod analyze;
pub mod borders;
pub mod pdq;

/// What the import's analysis of a file couldn't do: the codec refused the bytes, the video couldn't be read, a file
/// was of no format the import takes, or a size didn't fit its 4 bytes.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The pixel codec refused the bytes (see `pg_codec::Error`).
    #[error(transparent)]
    Codec(#[from] pg_codec::Error),
    /// A video couldn't be read (see `pg_video::Error`).
    #[error(transparent)]
    Video(#[from] pg_video::Error),
    /// A file of no format the import takes, or a picture the detector can't read, with the words that say which.
    #[error("{0}")]
    Invalid(&'static str),
    /// A file that couldn't be read: its path, and the I/O error under it.
    #[error("reading {}", path.display())]
    Read {
        /// The file that couldn't be read.
        path: std::path::PathBuf,
        /// The I/O error under the read.
        #[source]
        source: std::io::Error,
    },
    /// A side of a picture over `u32::MAX`, which the hash and the detection take as 4 bytes.
    #[error("{what}")]
    Size {
        /// The side that is too large, in words.
        what: &'static str,
        /// The conversion's error.
        #[source]
        source: std::num::TryFromIntError,
    },
}

/// The analysis's result.
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// Whether the file couldn't be read this time (an I/O failure, of the file or of its video), not that its bytes don't
    /// decode: a file read again later may be fine.
    pub fn is_unreadable(&self) -> bool {
        matches!(self, Error::Read { .. }) || matches!(self, Error::Video(video) if video.is_unreadable())
    }
}

/// Converts a side of a picture, as `what` names it, into the 4 bytes the hash and the detection take.
pub(crate) fn side(n: usize, what: &'static str) -> Result<u32> {
    u32::try_from(n).map_err(|source| Error::Size { what, source })
}

impl Error {
    /// The class this failure is counted under in the log: the step that refused the file.
    pub(crate) fn class(&self) -> &'static str {
        match self {
            Error::Codec(_) => "codec",
            Error::Video(_) if self.is_unreadable() => "read",
            Error::Video(_) => "video",
            Error::Invalid(_) => "invalid",
            Error::Read { .. } => "read",
            Error::Size { .. } => "size",
        }
    }
}

/// The failures counted for the process, by class. A leaf has no pass to count in, so the count is the process's: the
/// warn is at the 1st, 10th, 100th... of each class, and the pass that calls the analysis counts its own.
static FAILURES: Mutex<BTreeMap<&'static str, u64>> = Mutex::new(BTreeMap::new());

/// Counts one failure of `class` and logs it: a trace, or a warn at the class's 1st, 10th, 100th... (`error`: its text).
pub(crate) fn count_failure(class: &'static str, error: &dyn std::fmt::Display) {
    let count = {
        let mut counts = FAILURES.lock().unwrap_or_else(PoisonError::into_inner);
        let count = counts.entry(class).or_default();
        *count = count.saturating_add(1);
        *count
    };
    if count.checked_ilog10().is_some_and(|exp| 10u64.pow(exp) == count) {
        tracing::warn!(class, count, error = %error, "analysis.failed");
    } else {
        tracing::trace!(class, count, error = %error, "analysis.failed");
    }
}
