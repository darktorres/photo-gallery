//! The video player's source (`VideoSource`): the file a video plays from, handed to Qt's player as a device. The file
//! is the catalog's `disk_path` of it, which `video_player` opens and hands over open. Only the GUI thread touches it.

use crate::bridges::video_player_bridge::ffi::VideoPlayer;
use crate::bridges::video_source_state::VideoSourceRust;
use crate::video_player;
use pg_desktop_core::rows::file_id_of;

use crate::bridges::video_source_bridge::qobject;

use core::pin::Pin;
use std::path::PathBuf;

use cxx_qt::{CxxQtType, Threading};
use pg_client::revision::Ticket;
use pg_model::ids::FileId;

/// The player, when one is attached.
fn player_of(rust: &mut VideoSourceRust) -> Option<Pin<&mut VideoPlayer>> {
    if rust.player.is_null() { None } else { Some(rust.player.pin_mut()) }
}

impl qobject::VideoSource {
    /// # Safety
    /// As `bridges::video_player_bridge::ffi::new_video_player`: `player` is a live `QMediaPlayer` or null.
    #[expect(unsafe_code, reason = "FFI: attaches the Qt media player the caller keeps alive")]
    pub unsafe fn attach(mut self: Pin<&mut Self>, player: *mut qobject::QMediaPlayer) {
        // SAFETY: the caller's contract; the C++ side keeps only a weak reference to the player.
        let player = unsafe { crate::bridges::video_player_bridge::ffi::new_video_player(player) };
        self.as_mut().rust_mut().get_mut().player = player;
    }

    /// Plays the catalog file `file_id` (none clears the player). The file's path is read on the point lane, and the video
    /// starts when it arrives, unless a newer play or a stop was asked for since.
    pub fn play(mut self: Pin<&mut Self>, file_id: f64) {
        let ticket = self.as_mut().rust_mut().get_mut().plays.issue();
        let Some(file) = file_id_of(file_id) else {
            if let Some(player) = player_of(self.as_mut().rust_mut().get_mut()) {
                player.clear();
            }
            return;
        };
        let video = self.qt_thread();
        pg_desktop_core::app::get().point().file_path(file, move |path| {
            pg_desktop_core::pump::deliver(&video, move |video| video.played(ticket, file, path));
        });
    }

    /// A play's path, read: the video plays from it. A failed read is the player's failure to play, as it is for a file it
    /// can't open (the HUD shows that). A play that a newer one or a stop has superseded is dropped.
    fn played(mut self: Pin<&mut Self>, ticket: Ticket, file: FileId, path: pg_app::Result<PathBuf>) {
        if !self.rust().plays.is_latest(ticket) {
            return;
        }
        let Some(player) = player_of(self.as_mut().rust_mut().get_mut()) else { return };
        match path {
            Ok(path) => video_player::play_path(player, &path),
            Err(err) => {
                tracing::warn!("file {}: {err:#}", file.get());
                video_player::play_missing(player);
            }
        }
    }

    /// Stops the video: a play still reading its path is dropped, and the player's source is cleared.
    pub fn stop(mut self: Pin<&mut Self>) {
        // A play still reading its path is dropped: the player is cleared now.
        self.as_mut().rust_mut().get_mut().plays.supersede();
        if let Some(player) = player_of(self.as_mut().rust_mut().get_mut()) {
            player.clear();
        }
    }
}
