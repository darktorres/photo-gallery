//! What a video couldn't be read, probed or shown for.

use std::path::PathBuf;

use pg_platform::file::ReadFailed;

/// What a video couldn't be read, probed or shown for. A file that can't be read is [`Error::Unreadable`], which the
/// render and the import tell apart from a video that doesn't decode (the file may be readable later).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file couldn't be read: its open, its size, or a read or seek of it that failed (an offline drive, a file in
    /// use, a file gone). FFmpeg's own report of such a failure is not kept: the read's error is.
    #[error("reading {}", path.display())]
    Unreadable {
        /// The file that couldn't be read.
        path: PathBuf,
        /// The I/O error of the read.
        #[source]
        source: ReadFailed,
    },
    /// FFmpeg couldn't be loaded: the library is missing, or its message says what it looked for.
    #[error("{0}")]
    Library(String),
    /// A video the stream of which can't be used: no video stream, no decoder, no picture size, no frame.
    #[error("{0}")]
    Stream(String),
    /// A call of FFmpeg, or an allocation, that failed: its message is what failed.
    #[error("{0}")]
    Ffmpeg(String),
}

/// The result of a video call.
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// Whether the file couldn't be read this time (not that its bytes don't decode): the file may be read again later.
    pub fn is_unreadable(&self) -> bool {
        matches!(self, Error::Unreadable { .. })
    }

    /// The class this failure is counted under in the log.
    pub(crate) fn class(&self) -> &'static str {
        match self {
            Error::Unreadable { .. } => "video_unreadable",
            Error::Library(_) => "video_library",
            Error::Stream(_) => "video_stream",
            Error::Ffmpeg(_) => "video_ffmpeg",
        }
    }

    /// A stream that can't be used, as `message`.
    pub(crate) fn stream(message: impl Into<String>) -> Error {
        Error::Stream(message.into())
    }

    /// A failed call of FFmpeg, as `message`.
    pub(crate) fn ffmpeg(message: impl Into<String>) -> Error {
        Error::Ffmpeg(message.into())
    }
}
