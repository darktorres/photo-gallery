//! The window's media plumbing: the animation player (`animation`), the video player's source and device (`video_source`,
//! `video_player`), the frame sink an animation plays into (`frame_sink`), and the GPU device that Qt Quick and Qt
//! Multimedia share (`gpu_device`). The `pg.gallery.media` QML module holds their QObject types, which have no QML files.

pub mod animation;
// The cxx-qt and cxx bridges and the state they hold. cxx-qt-build takes one directory per QML module (src/bridges/), and
// its generated code writes `unsafe` on every item, so the allow covers that module and nothing written by hand.
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of each bridge")]
pub mod bridges;
pub mod frame_sink;
pub mod gpu_device;
pub mod video_player;
pub mod video_source;
