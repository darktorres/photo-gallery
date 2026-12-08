//! The platform's source of volume events: the Windows source (device arrivals and removals) or the Linux source (the mount
//! table's changes), chosen by [`system_source`]. The events, the keys and the traits are in [`types`]: the children import
//! them from there, so no child names this module.

#[cfg(not(any(windows, target_os = "linux")))]
use std::io;

mod types;

pub use types::{Event, EventKind, MountSource, ReadKey, Sink, Watching};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;
#[cfg(any(windows, test))]
mod windows_facts;
#[cfg(any(windows, test))]
mod windows_watch;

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
