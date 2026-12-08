//! What the import computes from a file: its kind, size, orientation, frames and dates from the header and the
//! container (no decode), and the duplicate hashes, the border detector and the PDQ hasher the later passes use. No
//! catalog and no file writes here, and no UI.

#![forbid(unsafe_code)]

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
            Error::Codec(_) => "analysis_codec",
            Error::Video(_) if self.is_unreadable() => "analysis_read",
            Error::Video(_) => "analysis_video",
            Error::Invalid(_) => "analysis_invalid",
            Error::Read { .. } => "analysis_read",
            Error::Size { .. } => "analysis_size",
        }
    }
}

/// Counts one failure of `class` (`error`: its text) under the process's rule: the first of a class warns, the rest trace
/// with their count (`pg_platform::diag`). The warning carries the file it is about as its `unit`: the passes analyse each
/// file under its unit (`pg_span::Unit::File`), which the log's layer adds to every event of the thread.
pub(crate) fn count_failure(class: &'static str, error: &dyn std::fmt::Display) {
    pg_platform::diag::failure(class, &error.to_string());
}

/// A pass's failures of analysis, by class (the classes of `Error::class`): the pass's workers share one
/// ([`analyze::Analyzer::with_failures`]), and the pass reports its totals when it ends ([`Failures::log`]). The process's
/// own count (`pg_platform::diag`) is of every pass since the start; this is of one pass. Fixed counters: no growth.
#[derive(Debug, Default)]
pub struct Failures {
    codec: std::sync::atomic::AtomicU64,
    read: std::sync::atomic::AtomicU64,
    video: std::sync::atomic::AtomicU64,
    invalid: std::sync::atomic::AtomicU64,
    size: std::sync::atomic::AtomicU64,
}

impl Failures {
    /// Counts one failure of `error`'s class.
    pub(crate) fn add(&self, error: &Error) {
        let counter = match error.class() {
            "analysis_codec" => &self.codec,
            "analysis_read" => &self.read,
            "analysis_video" => &self.video,
            "analysis_invalid" => &self.invalid,
            _ => &self.size,
        };
        counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// The failures counted so far, in all.
    pub fn total(&self) -> u64 {
        [&self.codec, &self.read, &self.video, &self.invalid, &self.size]
            .iter()
            .map(|c| c.load(std::sync::atomic::Ordering::Relaxed))
            .fold(0, u64::saturating_add)
    }

    /// Logs the totals by class as one `info` event, `analysis.failures`, with the pass's name (`import`, `hashes`,
    /// `borders`) as its `pass`, when there was any; nothing for a pass with none.
    pub fn log(&self, pass: &'static str) {
        if self.total() == 0 {
            return;
        }
        let get = |c: &std::sync::atomic::AtomicU64| c.load(std::sync::atomic::Ordering::Relaxed);
        tracing::info!(
            pass,
            analysis_codec = get(&self.codec),
            analysis_read = get(&self.read),
            analysis_video = get(&self.video),
            analysis_invalid = get(&self.invalid),
            analysis_size = get(&self.size),
            "analysis.failures"
        );
    }
}
