//! What a spill can fail with, and its result type.

use std::io;

use pg_platform::file::is_out_of_space;

use crate::owner::Owner;

/// What a spill can fail with. A claim the disk can't hold is [`Error::OutOfSpace`], refused before any work starts; a
/// write that runs out of room mid-work is [`Error::DiskFull`]. The caller then rolls back, and the state is the one a
/// crash would leave.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The scratch root can't hold the claim: `needed` bytes (the claim, with the headroom its priority keeps free) against
    /// `free` bytes not yet reserved. Nothing was written.
    #[error("out of disk space for {owner:?}: {needed} bytes needed, {free} free")]
    OutOfSpace {
        /// The owner that asked.
        owner: Owner,
        /// The bytes the claim needs, with the headroom its priority keeps free.
        needed: u64,
        /// The bytes not yet reserved.
        free: u64,
    },
    /// A write found the disk full.
    #[error("the disk is full")]
    DiskFull(#[source] io::Error),
    /// Any other I/O failure.
    #[error("an i/o error: {0}")]
    Io(#[source] io::Error),
    /// A record (or a name, for the codec) longer than its limit.
    #[error("a record of {len} is over the limit of {max}")]
    TooLarge {
        /// The length given.
        len: usize,
        /// The limit.
        max: usize,
    },
    /// Spill data that doesn't decode: a torn or altered file. `what` names the part that is wrong.
    #[error("corrupt spill data: {what}")]
    Corrupt {
        /// The part of the data that failed.
        what: &'static str,
    },
    /// A stack mark past the top: the stack was popped below the mark after it was taken.
    #[error("the stack was popped below this mark")]
    StaleMark,
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Error {
        if is_out_of_space(&error) { Error::DiskFull(error) } else { Error::Io(error) }
    }
}

/// The result of a spill's operation.
pub type Result<T> = std::result::Result<T, Error>;
