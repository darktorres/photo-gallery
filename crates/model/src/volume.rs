//! A volume's state as the grid shows it: the legend of the items that live on it. An item carries only its volume's id,
//! so a drive that comes or goes changes this one list and no row. The mount table's own status
//! (`pg_platform::mounts::Status`) is the source; this is the one shape the model and QML share, with the code QML reads.

/// Where a volume is, as an item on it sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VolumeState {
    /// Mounted: its items can be opened.
    #[default]
    Online,
    /// Not mounted: its drive is not connected.
    Offline,
    /// Not mounted, and known to the catalog, but its mount cannot be read (locked or unreadable).
    Unavailable,
    /// Not known: the drives have not been read yet (the app's first moments). Nothing is said of it; what fails to open
    /// meanwhile is asked for again once they are.
    Unread,
}

impl VolumeState {
    /// The state's code for QML: 0 online, 1 offline, 2 unavailable, 3 unread.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            VolumeState::Online => 0,
            VolumeState::Offline => 1,
            VolumeState::Unavailable => 2,
            VolumeState::Unread => 3,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codes_are_the_qml_codes() {
        assert_eq!(VolumeState::Online.code(), 0);
        assert_eq!(VolumeState::Offline.code(), 1);
        assert_eq!(VolumeState::Unavailable.code(), 2);
        assert_eq!(VolumeState::Unread.code(), 3);
        assert_eq!(VolumeState::default(), VolumeState::Online, "a volume reads online until the table says otherwise");
    }
}
