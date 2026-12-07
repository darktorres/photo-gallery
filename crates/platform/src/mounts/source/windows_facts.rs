//! The rules of the Windows source that need no system call, so they are compiled and tested on every platform: how an event's
//! data is read (bounded by the size the system gave, and by the field the event's arm needs), the case-insensitive identity
//! of a device link, the reconcile of the registrations against the listed links, the bounded retry of an arrival with no key,
//! and the terminal failure of an access-denied registration. The system calls (`CM_*`, `CreateFileW`) live in
//! `windows.rs` and feed these.

use std::collections::BTreeSet;

/// Where the device-handle arm's `EventGuid` ends: `CM_NOTIFY_EVENT_DATA` is 8 bytes of header (`FilterType`, `Reserved`) and
/// then the union, and the GUID is the union's first 16 bytes.
const CUSTOM_GUID_END: usize = 24;
/// Where its `DataSize` field is (after `NameOffset`, which is never read).
const CUSTOM_DATA_SIZE_AT: usize = 28;
/// Where its `Data` starts.
const CUSTOM_DATA_AT: usize = 32;

/// How many times an arrival whose volume key is not mapped yet is looked for again before the source gives up on it (the
/// mount manager makes the `Volume{GUID}` link after the arrival, so the first look is often too early).
pub(super) const KEYLESS_ATTEMPTS: u32 = 6;

/// `ERROR_ACCESS_DENIED`: a registration the system refuses for the caller's rights is not retried.
const ACCESS_DENIED: i32 = 5;

/// The event bytes the system gave, bounded by `size` (the system's own count of them). Never reads past either.
fn bounded(event: &[u8], size: u32) -> &[u8] {
    let size = usize::try_from(size).unwrap_or(usize::MAX);
    event.get(..size.min(event.len())).unwrap_or_default()
}

/// The identity of a device link: case-insensitive (the system's spelling of it may differ between the list and the event).
pub(super) fn link_key(link: &str) -> String {
    link.to_ascii_lowercase()
}

/// The event GUID and the data of a device-handle event. The data is `DataSize` bytes at offset 32, trusted only up to what
/// the size holds (`min(DataSize, size - 32)`). `NameOffset` is never read: the name is stale by the time the event is
/// handled, and the key comes from the registration. `None` when the size does not reach `DataSize`.
pub(super) fn custom_event(event: &[u8], size: u32) -> Option<(&[u8], &[u8])> {
    let bytes = bounded(event, size);
    let guid = bytes.get(8..CUSTOM_GUID_END)?;
    let declared = bytes.get(CUSTOM_DATA_SIZE_AT..CUSTOM_DATA_AT)?;
    let declared = usize::try_from(u32::from_le_bytes(declared.try_into().ok()?)).unwrap_or(usize::MAX);
    let data = bytes.get(CUSTOM_DATA_AT..)?;
    Some((guid, data.get(..declared.min(data.len())).unwrap_or_default()))
}

/// The links to register and the keys to unregister, when the listed links are the truth: a listed link that is not
/// registered is registered (once per key, the first spelling kept), and a registered key that is not listed is
/// unregistered. Both sides are compared by [`link_key`].
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Reconciled {
    /// The links to register, in the order listed.
    pub register: Vec<String>,
    /// The keys to unregister.
    pub unregister: Vec<String>,
}

/// Reconciles `registered` (keys) against `listed` (links).
pub(super) fn reconcile(registered: &BTreeSet<String>, listed: &[String]) -> Reconciled {
    let mut seen = BTreeSet::new();
    let mut register = Vec::new();
    for link in listed {
        let key = link_key(link);
        if !registered.contains(&key) && seen.insert(key) {
            register.push(link.clone());
        }
    }
    let listed_keys: BTreeSet<String> = listed.iter().map(|link| link_key(link)).collect();
    let unregister = registered.iter().filter(|key| !listed_keys.contains(*key)).cloned().collect();
    Reconciled { register, unregister }
}

/// Whether an arrival whose key is still unmapped is looked for again: `attempts` looks have been made so far.
pub(super) fn keyless_retry_due(attempts: u32) -> bool {
    attempts < KEYLESS_ATTEMPTS
}

/// The volume a device is, by its physical device name (`\Device\HarddiskVolumeN`), among the DOS names
/// `(Volume{GUID} path, device target)`. A hint: device numbers are reused, so the caller also relists.
pub(super) fn volume_of(pdo: &str, dos: &[(String, String)]) -> Option<String> {
    dos.iter().find(|(_, target)| target.eq_ignore_ascii_case(pdo)).map(|(guid, _)| guid.clone())
}

/// Whether a registration failure (its OS error, when it has one) is final for its link: an access-denied link is degraded
/// and logged once, and is not retried. Every other failure is retried with the shared backoff.
pub(super) fn is_terminal(os_error: Option<i32>) -> bool {
    os_error == Some(ACCESS_DENIED)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lays out a device-handle event: the header, the event GUID, `NameOffset` (set to garbage: it must be ignored), the
    /// declared `DataSize`, and then `data`.
    fn custom_event_bytes(data_size: u32, data: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0u8; 8];
        bytes.extend_from_slice(&[0xAB; 16]);
        bytes.extend_from_slice(&(-1i32).to_le_bytes());
        bytes.extend_from_slice(&data_size.to_le_bytes());
        bytes.extend_from_slice(data);
        bytes
    }

    #[test]
    fn a_link_key_ignores_the_case_of_the_link() {
        assert_eq!(link_key(r"\\?\STORAGE#Volume#A"), link_key(r"\\?\storage#volume#a"));
    }

    #[test]
    fn custom_data_is_trusted_up_to_the_size_and_the_declared_length() {
        let event = custom_event_bytes(4, &[1, 2, 3, 4, 5, 6]);
        let (guid, data) = custom_event(&event, u32::try_from(event.len()).unwrap()).unwrap();
        assert_eq!(guid, &[0xAB; 16]);
        assert_eq!(data, &[1, 2, 3, 4], "DataSize says 4: the rest is not read");
    }

    #[test]
    fn a_declared_length_larger_than_the_buffer_is_cut_to_the_buffer() {
        let event = custom_event_bytes(1000, &[9, 9]);
        let (_, data) = custom_event(&event, u32::try_from(event.len()).unwrap()).unwrap();
        assert_eq!(data, &[9, 9]);
    }

    #[test]
    fn a_size_that_stops_before_the_data_gives_no_data_and_a_size_below_the_header_gives_nothing() {
        let event = custom_event_bytes(2, &[7, 7]);
        assert!(custom_event(&event, 31).is_none(), "DataSize itself is cut off");
        assert!(custom_event(&event, 20).is_none(), "the event GUID is cut off");
        let (_, data) = custom_event(&event, 32).unwrap();
        assert!(data.is_empty(), "the size reaches the data offset, and no data is in it");
    }

    #[test]
    fn a_size_below_the_whole_struct_is_still_read_for_the_fields_it_holds() {
        // `size_of::<CM_NOTIFY_EVENT_DATA>()` is 36 by padding: a short but valid event (of 34 bytes) must still be read.
        let event = custom_event_bytes(2, &[5, 6, 7]);
        let (_, data) = custom_event(&event, 34).unwrap();
        assert_eq!(data, &[5, 6]);
    }

    #[test]
    fn name_offset_is_never_read() {
        let event = custom_event_bytes(0, &[]);
        let mut other = event.clone();
        other[24..28].copy_from_slice(&1000i32.to_le_bytes());
        let size = u32::try_from(event.len()).unwrap();
        assert_eq!(custom_event(&event, size), custom_event(&other, size));
    }

    #[test]
    fn reconcile_registers_new_links_and_unregisters_gone_ones_case_insensitively() {
        let registered: BTreeSet<String> = [link_key("\\\\?\\A"), link_key("\\\\?\\B")].into_iter().collect();
        let listed = vec!["\\\\?\\a".to_string(), "\\\\?\\C".to_string()];
        let out = reconcile(&registered, &listed);
        assert_eq!(out.register, vec!["\\\\?\\C".to_string()], "A is held under any case; C is new");
        assert_eq!(out.unregister, vec![link_key("\\\\?\\B")]);
    }

    #[test]
    fn reconcile_registers_a_link_listed_twice_once() {
        let out = reconcile(&BTreeSet::new(), &["X".to_string(), "x".to_string()]);
        assert_eq!(out.register, vec!["X".to_string()], "the first spelling is kept");
    }

    #[test]
    fn an_arrival_is_looked_for_six_times_at_most() {
        assert!((0..KEYLESS_ATTEMPTS).all(keyless_retry_due));
        assert!(!keyless_retry_due(KEYLESS_ATTEMPTS));
    }

    #[test]
    fn a_device_is_a_volume_by_its_physical_name_whatever_its_case() {
        let dos = vec![
            ("\\\\?\\Volume{1}\\".to_string(), "\\Device\\HarddiskVolume3".to_string()),
            ("\\\\?\\Volume{2}\\".to_string(), "\\Device\\HarddiskVolume4".to_string()),
        ];
        assert_eq!(volume_of("\\device\\harddiskvolume4", &dos).as_deref(), Some("\\\\?\\Volume{2}\\"));
        assert_eq!(volume_of("\\Device\\HarddiskVolume9", &dos), None, "no DOS name for it yet");
    }

    #[test]
    fn only_access_denied_is_terminal() {
        assert!(is_terminal(Some(ACCESS_DENIED)));
        assert!(!is_terminal(Some(2)));
        assert!(!is_terminal(None));
    }
}
