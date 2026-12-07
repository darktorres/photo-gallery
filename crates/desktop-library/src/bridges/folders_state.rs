//! The state of the `FolderModel` QObject: the bridge's backing struct (the folder tree's model state).

use pg_client::revision::Revisions;
use pg_desktop_core::mount_events::Registration;

/// The tree's read state. Loading: no tree is shown yet (only "All" is there, no read has come in). Ready: a tree is shown and
/// current. Stale: a tree is shown and a reload is under way (the tree is kept until the new one comes in). Failed: the first
/// read failed, so no tree is shown and the window says so. A failed reload keeps the tree shown (it is stale, not failed).
#[derive(Default)]
pub struct FolderRust {
    /// Failed: the first read failed and no tree is shown (`failed`, the QML's error state, and no row is highlighted).
    pub failed: bool,
    /// The tree reads: the latest one asked for is the one that applies; older ones arriving are dropped.
    pub revisions: Revisions,
    /// The tree has been shown once: its first arrival opens the folders above the listed one (`tree_loaded`).
    pub shown: bool,
    /// The drive names' registration: a change of the mount table re-renders the rows' drives. Made at the first reload, and
    /// dropped with the model.
    pub drives: Option<Registration>,
}
