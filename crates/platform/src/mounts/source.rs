//! The leaf of the mount watch: what a source reports, and how a volume instance is keyed for its identity cache. It imports
//! nothing from the table, the reader or the holder, so each of them can name it. The Windows source (device arrivals and
//! removals) and the Linux source (the mount table's changes) produce [`Event`]s through a [`Sink`].

use std::io;
use std::sync::Arc;

#[cfg(any(windows, test))]
mod windows_facts;
#[cfg(any(windows, test))]
mod windows_watch;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
mod linux;

/// The identity-cache key of one volume instance: an opaque, ordered byte key. Built only by [`ReadKey::volume_guid`]
/// (Windows) and [`ReadKey::mount`] (Linux), so the two kinds never compare equal.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReadKey(Vec<u8>);

impl ReadKey {
    /// The key of a Windows volume by its GUID path (`\\?\Volume{...}\`), ASCII-lowercased, so the case of a path does not
    /// split one volume into two keys.
    pub fn volume_guid(guid_path: &str) -> ReadKey {
        let mut bytes = b"guid".to_vec();
        push_field(&mut bytes, guid_path.to_ascii_lowercase().as_bytes());
        ReadKey(bytes)
    }

    /// The key of a Linux mount from its `mountinfo` fields: its mount id, its device, its root, its mount point, its file
    /// system type and its source. Each field is length-prefixed, so no two different mounts read the same bytes.
    pub fn mount(id: &[u8], device: &[u8], root: &[u8], point: &[u8], fstype: &[u8], source: &[u8]) -> ReadKey {
        let mut bytes = b"mount".to_vec();
        for field in [id, device, root, point, fstype, source] {
            push_field(&mut bytes, field);
        }
        ReadKey(bytes)
    }
}

/// Appends `field` to `bytes` with its length in front, as four big-endian bytes.
fn push_field(bytes: &mut Vec<u8>, field: &[u8]) {
    let len = u32::try_from(field.len()).unwrap_or(u32::MAX);
    bytes.extend_from_slice(&len.to_be_bytes());
    bytes.extend_from_slice(field);
}

/// What a source saw happen to the volumes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    /// A device arrived (Windows: a volume interface).
    Arrival,
    /// A device went away.
    Removal,
    /// A volume was renamed (its label or its mount points changed).
    NameChange,
    /// A volume was mounted.
    Mount,
    /// A volume was dismounted.
    Dismount,
    /// The mount table changed (Linux: the mountinfo file was written).
    Change,
    /// A volume's encryption state changed (Windows: full-volume encryption).
    Fve,
    /// The machine resumed from sleep: every volume may have changed.
    Resume,
}

/// One event from a source. `key` is the volume the event is about, or `None` when the source could not name it yet (a
/// volume whose link is not made): the reader then relists only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// What happened.
    pub kind: EventKind,
    /// The volume it happened to, when the source can name it.
    pub key: Option<ReadKey>,
}

/// Where a source sends its events. Called from the source's own thread, so it must not block.
pub type Sink = Arc<dyn Fn(Event) + Send + Sync>;

/// A source of volume events: it reports each change through the sink it is given, until the watch is stopped.
pub trait MountSource: Send {
    /// Starts reporting to `sink`. An error when the source can't watch at all (the app then has only its own relists).
    fn watch(&self, sink: Sink) -> io::Result<Box<dyn Watching>>;
}

/// A running watch. [`Watching::stop`] ends it and is idempotent; dropping it stops it too.
pub trait Watching: Send {
    /// Ends the watch. `true` when it ended now, `false` when it had already ended.
    fn stop(&mut self) -> bool;

    /// Whether the watch is running with less than it was asked for (a registration failed and is not retried yet).
    fn degraded(&self) -> bool;
}

/// The system's source of volume events: the platform's (device registrations on Windows, the mount table's poll on Linux),
/// or one that cannot watch at all where the platform has none (its `watch` is `Unsupported`, and the drives are read when
/// asked for).
#[must_use]
pub fn system_source() -> Box<dyn MountSource> {
    #[cfg(windows)]
    {
        Box::new(windows::Source)
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::Source)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Box::new(Unsupported)
    }
}

/// The source of a platform with no volume events.
#[cfg(not(any(windows, target_os = "linux")))]
struct Unsupported;

#[cfg(not(any(windows, target_os = "linux")))]
impl MountSource for Unsupported {
    fn watch(&self, _sink: Sink) -> io::Result<Box<dyn Watching>> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guid_key_ignores_the_case_of_its_path() {
        assert_eq!(
            ReadKey::volume_guid(r"\\?\Volume{ABC}\"),
            ReadKey::volume_guid(r"\\?\volume{abc}\"),
            "one volume, one key"
        );
    }

    #[test]
    fn fields_are_length_prefixed_so_no_two_mounts_share_a_key() {
        let a = ReadKey::mount(b"1", b"8:1", b"/", b"/mnt", b"ext4", b"/dev/sda1");
        let b = ReadKey::mount(b"1", b"8:1", b"/", b"/mnt", b"ext4", b"/dev/sda1");
        assert_eq!(a, b);
        // "ab" + "c" must not read as "a" + "bc": the lengths keep the boundary.
        assert_ne!(ReadKey::mount(b"ab", b"c", b"", b"", b"", b""), ReadKey::mount(b"a", b"bc", b"", b"", b"", b""));
        assert_ne!(a, ReadKey::volume_guid("1"), "a Linux mount and a Windows volume never share a key");
    }
}
