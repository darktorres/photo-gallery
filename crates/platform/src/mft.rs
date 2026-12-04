//! The MFT read's operating system side (`docs/plans/NTFS_MFT_SCAN_PLAN.md`, The MFT read): a raw volume handle for
//! unbuffered reads ([`VolumeReader`]) into a sector-aligned buffer ([`AlignedBuf`]), the flush that makes the records
//! on disk current ([`flush`]), and the access check of a stored security descriptor against the unelevated user's
//! token ([`AccessChecker`]). The parsing of what is read is `pg-volume`'s.
//!
//! Windows only: elsewhere every call is `Unsupported` (the MFT read is NTFS's), except the buffer, which is portable.

#![cfg_attr(windows, expect(unsafe_code, reason = "FFI: the token and access check calls"))]

mod buffer;
mod descriptor;
#[cfg(not(windows))]
mod other;
#[cfg(windows)]
mod windows;

pub use buffer::{ALIGN, AlignedBuf};

/// The access the walk's open of a folder asks for, which the access check of a folder's descriptor tests: list the
/// folder (`FILE_LIST_DIRECTORY`), with what `CreateFileW` adds to every open (`SYNCHRONIZE`, `FILE_READ_ATTRIBUTES`).
pub const LIST_FOLDER: u32 = 0x1 | 0x10_0000 | 0x80;

#[cfg(windows)]
pub use windows::{AccessChecker, VolumeReader, flush};

#[cfg(not(windows))]
pub use other::{AccessChecker, VolumeReader, flush};

#[cfg(test)]
mod tests {
    use super::descriptor::descriptor_in_bounds;
    use super::*;

    /// A self-relative descriptor: owner and group the SID S-1-5-18, and a DACL with one ACE granting `mask` to S-1-1-0
    /// (Everyone).
    fn descriptor(mask: u32) -> Vec<u8> {
        let sid_system = [1u8, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
        let sid_everyone = [1u8, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        let mut ace = vec![0u8, 0, 20, 0];
        ace.extend(mask.to_le_bytes());
        ace.extend(sid_everyone);
        let mut acl = vec![2u8, 0, 28, 0, 1, 0, 0, 0];
        acl.extend(ace);
        let mut sd = vec![1u8, 0, 0x04, 0x80];
        let owner = 20u32;
        let group = owner + 12;
        let dacl = group + 12;
        for v in [owner, group, 0, dacl] {
            sd.extend(v.to_le_bytes());
        }
        sd.extend(sid_system);
        sd.extend(sid_system);
        sd.extend(acl);
        sd
    }

    #[test]
    fn a_descriptor_is_checked_for_bounds() {
        let sd = descriptor(0x1F_01FF);
        assert!(descriptor_in_bounds(&sd));
        assert!(!descriptor_in_bounds(&sd[..sd.len() - 1]), "the DACL's declared size runs past the end");
        let mut bad = sd.clone();
        bad[4] = 200;
        assert!(!descriptor_in_bounds(&bad), "the owner past the end");
        let mut absolute = sd.clone();
        absolute[3] = 0;
        assert!(!descriptor_in_bounds(&absolute), "not self-relative");
        assert!(!descriptor_in_bounds(&[]));
    }

    #[test]
    fn an_aligned_buffer() {
        let mut b = AlignedBuf::new(2 * ALIGN).unwrap();
        assert_eq!(b.bytes().len(), 2 * ALIGN);
        assert_eq!(b.bytes().as_ptr().align_offset(ALIGN), 0);
        b.bytes_mut()[0] = 7;
        assert_eq!(b.bytes()[0], 7);
        assert!(AlignedBuf::new(100).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn the_access_check_grants_and_denies_by_the_descriptor() {
        let checker = AccessChecker::unelevated().unwrap();
        assert!(checker.granted(&descriptor(0x1F_01FF), LIST_FOLDER).unwrap(), "Everyone has full control");
        assert!(!checker.granted(&descriptor(0x2), LIST_FOLDER).unwrap(), "Everyone may only add files");
        assert!(checker.granted(&[1, 0, 4], LIST_FOLDER).is_err());
    }
}
