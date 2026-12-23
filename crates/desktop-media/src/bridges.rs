//! The cxx-qt bridges of the media crate, and the state their QObjects hold. Each `<name>_bridge` is the bridge of
//! `crate::<name>`, and each `<name>_state` is the state that bridge's QObject holds (the struct its generated code names
//! in a public interface, so it is `pub` and lives here with it). The bridge files sit in one directory because
//! cxx-qt-build takes one directory per QML module (build.rs lists them).
//!
//! What a bridge's generated code needs expected is on that bridge's line here, since the macro takes no `expect` on
//! the module it is written on. The states, written by hand, are not covered.

#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod animation_bridge;
pub mod animation_state;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod frame_sink_bridge;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod gpu_device_bridge;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod video_player_bridge;
#[expect(unsafe_code, reason = "cxx-qt generates the unsafe FFI glue of the bridge")]
pub mod video_source_bridge;
pub mod video_source_state;
