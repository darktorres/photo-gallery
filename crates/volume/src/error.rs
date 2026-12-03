//! What a parse can fail with, and its result type.

/// What a parse can fail with. Every variant names the structure, so a failure in a sweep can be reported as the
/// record or block it came from; none of them is a missing file (the plan's rule: a structure that can't be read goes on
/// the unknown list).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// A field or a region runs past the end of the bytes it is in.
    #[error("{what} at {at} (+{len}) runs past the end ({size} bytes)")]
    Truncated {
        /// The structure or field.
        what: &'static str,
        /// Its offset.
        at: usize,
        /// Its length.
        len: usize,
        /// The length of the bytes it is in.
        size: usize,
    },
    /// The block does not start with the magic its kind has (`FILE`, `NTFS    `).
    #[error("{what}: not the expected signature")]
    Magic {
        /// The structure.
        what: &'static str,
    },
    /// An update sequence fixup does not match: the block was torn (written in part) or is not a block of this kind.
    #[error("fixup mismatch in the sector at {offset}")]
    Fixup {
        /// The offset of the sector whose last two bytes do not match the update sequence number.
        offset: usize,
    },
    /// A value is out of its range, or two values disagree.
    #[error("{what}")]
    Malformed {
        /// What is wrong.
        what: &'static str,
    },
}

/// The result of a parse.
pub type Result<T> = std::result::Result<T, Error>;
