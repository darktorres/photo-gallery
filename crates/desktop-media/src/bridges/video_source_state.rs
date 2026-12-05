//! The state of the `VideoSource` QObject: the bridge's backing struct (the player's device).

use cxx::UniquePtr;
use pg_client::revision::Revisions;

use crate::bridges::video_player_bridge::ffi::VideoPlayer;

/// The player's device, and the revision of the last `play` asked for: a file's path that arrives after a newer play (or a
/// stop) is dropped.
pub struct VideoSourceRust {
    /// Null until `attach`.
    pub player: UniquePtr<VideoPlayer>,
    /// The revision of the last `play` (and of a `stop`): a path that arrives for an older one is dropped.
    pub plays: Revisions,
}

impl Default for VideoSourceRust {
    fn default() -> Self {
        Self { player: UniquePtr::null(), plays: Revisions::default() }
    }
}
