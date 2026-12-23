//! The cxx-qt bridge of [`crate::video_player`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

/// The video player's source device: its C++ type and calls (cpp/video_source.h). No QObject.
#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!(<QtMultimedia/QMediaPlayer>);
        /// The video viewer's media player (QML's `MediaPlayer`).
        type QMediaPlayer;

        include!("pg-desktop-media/cpp/video_source.h");
        /// One player's source: the device a `QMediaPlayer` plays a file from (cpp/video_source.h).
        #[namespace = "pg"]
        type VideoPlayer;
        /// The source of `player` (a live `QMediaPlayer`, or null: the source keeps a weak reference to it).
        ///
        /// # Safety
        ///
        /// `player` is a live `QMediaPlayer` or null. The C++ side keeps only a weak reference to it.
        #[namespace = "pg"]
        unsafe fn new_video_player(player: *mut QMediaPlayer) -> UniquePtr<VideoPlayer>;
        /// Plays the file open at `handle` (`pg_platform::file::player_handle`: a `HANDLE` on Windows, a descriptor on
        /// Unix), which the player then owns and closes. A negative `handle` is a file that could not be opened: the
        /// player reports that as its error. `ext` is the file's extension, ASCII.
        #[namespace = "pg"]
        fn play_file(self: Pin<&mut VideoPlayer>, handle: i64, ext: &str);
        /// Clears the player's source, then releases the device.
        #[namespace = "pg"]
        fn clear(self: Pin<&mut VideoPlayer>);
    }
}
