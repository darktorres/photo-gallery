//! The bounds of a stored security descriptor: whether its parts all lie inside it, before the Windows calls read it
//! (`super::windows`). Built on Windows, and in the tests, which run it on every platform.

#![cfg_attr(
    not(any(windows, test)),
    expect(dead_code, reason = "the bounds check is the Windows access check's; elsewhere only the tests call it")
)]

/// Whether `sd` is a self-relative security descriptor whose parts all lie inside it: the header, the owner and group
/// SIDs, and each ACL's header and declared size. This is what makes the Windows calls on it read only its own bytes (they
/// trust its offsets and the ACL sizes; `IsValidSecurityDescriptor` then checks the ACEs within each ACL). The Windows
/// module is its only caller outside the tests.
pub(super) fn descriptor_in_bounds(sd: &[u8]) -> bool {
    let (Some(control), Some(owner), Some(group), Some(sacl), Some(dacl)) =
        (u16_at(sd, 2), u32_at(sd, 4), u32_at(sd, 8), u32_at(sd, 12), u32_at(sd, 16))
    else {
        return false;
    };
    if sd.first() != Some(&1) || control & 0x8000 == 0 {
        return false;
    }
    sid_in_bounds(sd, owner)
        && sid_in_bounds(sd, group)
        && acl_in_bounds(sd, sacl, control & 0x10 != 0)
        && acl_in_bounds(sd, dacl, control & 0x4 != 0)
}

/// The little-endian `u16` at `at`, when it lies inside `sd`.
fn u16_at(sd: &[u8], at: usize) -> Option<u16> {
    sd.get(at..at + 2).and_then(|b| b.try_into().ok()).map(u16::from_le_bytes)
}

/// The little-endian `u32` at `at`, when it lies inside `sd`.
fn u32_at(sd: &[u8], at: usize) -> Option<u32> {
    sd.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes)
}

/// Whether the SID at `offset` lies inside `sd`: revision 1, its sub-authority count (at most 15), the 6-byte authority,
/// then 4 bytes per sub-authority. An offset of 0 is no SID, which is in bounds.
fn sid_in_bounds(sd: &[u8], offset: u32) -> bool {
    let Ok(at) = usize::try_from(offset) else { return false };
    if at == 0 {
        return true;
    }
    match sd.get(at + 1) {
        Some(&n) if n <= 15 => sd.get(at) == Some(&1) && at + 8 + 4 * usize::from(n) <= sd.len(),
        _ => false,
    }
}

/// Whether the ACL at `offset` lies inside `sd`, when the descriptor declares it present: its header's declared size is
/// at least the 8 bytes of the header, and the ACL ends inside `sd`. An absent ACL (offset 0, or not present) is in bounds.
fn acl_in_bounds(sd: &[u8], offset: u32, present: bool) -> bool {
    let Ok(at) = usize::try_from(offset) else { return false };
    if !present || at == 0 {
        return true;
    }
    match u16_at(sd, at + 2) {
        Some(size) => usize::from(size) >= 8 && at + usize::from(size) <= sd.len(),
        None => false,
    }
}
