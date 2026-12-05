//! The cxx-qt bridges of the media crate, and the state their QObjects hold. Each `<name>_bridge` is the bridge of
//! `crate::<name>`, and each `<name>_state` is the state that bridge's QObject holds (the struct its generated code names
//! in a public interface, so it is `pub` and lives here with it). The bridge files sit in one directory because
//! cxx-qt-build takes one directory per QML module (build.rs lists them); the allow its generated code needs is on this
//! module, in `lib.rs`.

pub mod animation_bridge;
pub mod animation_state;
pub mod frame_sink_bridge;
pub mod gpu_device_bridge;
pub mod video_player_bridge;
pub mod video_source_bridge;
pub mod video_source_state;
