//! The NTFS structures the MFT read parses (`docs/plans/NTFS_MFT_SCAN_PLAN.md`, The MFT read): the boot sector
//! ([`boot`]), the update sequence fixups of a multi-sector block ([`fixup`]), file records and their attributes
//! ([`record`]), run lists ([`runs`]), the security descriptors of `$Secure:$SDS` ([`sds`]), and the MFT as a reader
//! finds it on a volume ([`mft`]). No directory index is read: the MFT read takes every value from the file records.
//!
//! Everything here is a parser over bytes, in safe Rust: the input is untrusted data that an elevated process reads, so a
//! malformed structure is an [`Error`], never a panic, a hang or an allocation the input sizes. Nothing here opens a
//! volume: [`mft`] reads through the caller's [`mft::Device`].
//!
//! The root holds only the modules and the names it re-exports.

#![forbid(unsafe_code)]

pub mod boot;
mod bytes;
mod error;
pub mod fixup;
pub mod mft;
pub mod record;
pub mod runs;
pub mod sds;

#[cfg(test)]
mod mutation;
#[cfg(test)]
mod synth;

pub use error::{Error, Result};
