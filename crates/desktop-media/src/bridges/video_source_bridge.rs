//! The cxx-qt bridge of [`crate::video_source`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::video_source_state::VideoSourceRust;

/// The `VideoSource` QObject (the `pg.gallery.media` module), and the C++ type its bridge names.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtMultimedia/QMediaPlayer>);
        /// The video viewer's media player (`video_player_bridge`).
        type QMediaPlayer = crate::bridges::video_player_bridge::ffi::QMediaPlayer;
    }

    extern "RustQt" {
        /// The video of a catalog file, played on the `MediaPlayer` it is attached to.
        #[qobject]
        #[qml_element]
        type VideoSource = super::VideoSourceRust;
    }

    impl cxx_qt::Threading for VideoSource {}

    unsafe extern "RustQt" {
        /// The player the video plays on (QML's `MediaPlayer`). Called once, when the source is made.
        ///
        /// # Safety
        /// `player` is a live `QMediaPlayer` or null (see `new_video_player`).
        #[qinvokable]
        unsafe fn attach(self: Pin<&mut VideoSource>, player: *mut QMediaPlayer);

        /// Plays the video of the catalog's file `file_id` (a real, as QML holds file ids) from the start. A file the
        /// catalog doesn't have clears the player instead.
        #[qinvokable]
        fn play(self: Pin<&mut VideoSource>, file_id: f64);

        /// Stops the video: the player's source is cleared.
        #[qinvokable]
        fn stop(self: Pin<&mut VideoSource>);
    }
}
