//! The cxx-qt bridge of [`crate::animation`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::animation_state::{AnimationPlayerRust, ResultAnimationPlayerRust};

/// The `AnimationPlayer` and `ResultAnimationPlayer` QObjects (the `pg.gallery.media` module), and the C++ types they use.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtMultimedia/QVideoSink>);
        /// The video sink the frames go to: a `VideoOutput`'s (`frame_sink_bridge`).
        type QVideoSink = crate::bridges::frame_sink_bridge::ffi::QVideoSink;
        include!(<QtMultimedia/QMediaPlayer>);
        /// The video viewer's media player, whose error is read (`video_player_bridge`).
        type QMediaPlayer = crate::bridges::video_player_bridge::ffi::QMediaPlayer;
        include!("cxx-qt-lib/qstring.h");
        /// A Qt string (QML's `string`).
        type QString = cxx_qt_lib::QString;
        include!("pg-desktop-media/cpp/player_error.h");
        /// The kind of `player`'s error (cpp/player_error.cpp): 0 none, 1 open, 2 format, 3 any other failure. Null is none.
        ///
        /// # Safety
        /// `player` is a live `QMediaPlayer` or null.
        #[namespace = "pg"]
        unsafe fn player_error_kind(player: *mut QMediaPlayer) -> i32;
    }

    extern "RustQt" {
        /// An animated GIF, APNG or WebP played from the catalog into a `VideoOutput`'s sink (`setSink`), looping.
        #[qobject]
        #[qml_element]
        /// The catalog's file played (its id, a `real` as QML holds file ids); 0 stops. The file's path is the catalog's
        /// (`Catalogs::file_path`).
        #[qproperty(f64, file_id, cxx_name = "fileId", READ, WRITE = set_file_id_and_play, NOTIFY, FINAL)]
        /// False pauses.
        #[qproperty(bool, playing, READ, WRITE = set_playing_and_apply, NOTIFY, FINAL)]
        /// The height the frames are shown at, in pixels (a taller file is scaled to it); 0 for the file's own size. A
        /// library cell plays at its thumbnail's height.
        #[qproperty(i32, height, READ, WRITE = set_height_and_restart, NOTIFY, FINAL)]
        /// Why the animation can't be played (the file can't be found, read or decoded): empty when it can. Shown in the HUD.
        #[qproperty(QString, player_error, cxx_name = "playerError", READ, NOTIFY, FINAL)]
        type AnimationPlayer = super::AnimationPlayerRust;
    }

    impl cxx_qt::Threading for AnimationPlayer {}

    unsafe extern "RustQt" {
        /// Plays the catalog file `file_id` from its start (0 stops it): see `fileId`.
        fn set_file_id_and_play(self: Pin<&mut AnimationPlayer>, file_id: f64);
        /// Plays or pauses the animation: see `playing`.
        fn set_playing_and_apply(self: Pin<&mut AnimationPlayer>, playing: bool);
        /// Restarts the playback at `height`: see `height`.
        fn set_height_and_restart(self: Pin<&mut AnimationPlayer>, height: i32);

        /// Plays the file again from its start, as it is now: the viewer asks for it when the file's drive comes back (the
        /// file was unreadable while it was away). QML can't do it through `fileId` or `height`: those return early when
        /// unchanged.
        #[qinvokable]
        fn restart(self: Pin<&mut AnimationPlayer>);

        /// Where the frames go: a `VideoOutput`'s `videoSink`.
        #[qinvokable]
        #[cxx_name = "setSink"]
        unsafe fn set_sink(self: Pin<&mut AnimationPlayer>, sink: *mut QVideoSink);

        /// The kind of a media player's error, for the viewer's words: 0 none, 1 the file couldn't be opened, 2 its format
        /// isn't supported, 3 any other failure. QML can't compare the player's error enum, so C++ maps it. `player` is the
        /// viewer's video `MediaPlayer`; the animation player does not play it.
        ///
        /// # Safety
        /// `player` is a live `QMediaPlayer` or null (from QML: a `MediaPlayer`).
        #[qinvokable]
        #[cxx_name = "playerErrorKind"]
        unsafe fn player_error_kind_of(self: &AnimationPlayer, player: *mut QMediaPlayer) -> i32;
    }

    extern "RustQt" {
        /// A Yandex search result's original, an animation played into a `VideoOutput`'s sink (`setSink`).
        #[qobject]
        #[qml_element]
        /// One result of the Yandex search, played from the search's kept download (its `image://yandex/<id>/original`
        /// URL; empty for none). The file is never waited for: a result not kept yet shows nothing.
        #[qproperty(QString, url, READ, WRITE = set_url_and_play, NOTIFY, FINAL)]
        /// The height the frames are shown at, in pixels (a taller file is scaled to it); 0 for the file's own size. A tile
        /// plays at its row's height.
        #[qproperty(i32, height, READ, WRITE = set_height_and_play, NOTIFY, FINAL)]
        /// Why the result can't be played (its file is not kept, or it decodes no frames). Empty when it can.
        #[qproperty(QString, player_error, cxx_name = "playerError", READ, NOTIFY, FINAL)]
        type ResultAnimationPlayer = super::ResultAnimationPlayerRust;
    }

    impl cxx_qt::Threading for ResultAnimationPlayer {}

    unsafe extern "RustQt" {
        /// Plays the result's original from its start: see `url`.
        fn set_url_and_play(self: Pin<&mut ResultAnimationPlayer>, url: QString);
        /// Restarts the result's playback at `height`: see `height`.
        fn set_height_and_play(self: Pin<&mut ResultAnimationPlayer>, height: i32);

        /// Where the frames go: a `VideoOutput`'s `videoSink`.
        #[qinvokable]
        #[cxx_name = "setSink"]
        unsafe fn set_sink(self: Pin<&mut ResultAnimationPlayer>, sink: *mut QVideoSink);
    }
}
