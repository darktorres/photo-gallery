//! The cxx-qt bridge of [`crate::frame_sink`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

/// The frame sink's C++ types and calls (cpp/frame_sink.h). No QObject.
#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!(<QtMultimedia/QVideoSink>);
        /// A `VideoOutput`'s video sink (QML's `videoSink`), which the frames are presented to.
        type QVideoSink;

        include!("pg-desktop-media/cpp/frame_sink.h");
        /// The frames of one animation: presented from any thread, drawn on the sink's thread (cpp/frame_sink.h).
        #[namespace = "pg"]
        type FrameSink;
        /// A weak reference to a video sink, made and used on its thread.
        #[namespace = "pg"]
        type SinkRef;
        /// A weak reference to `sink`, which must be alive.
        ///
        /// # Safety
        ///
        /// `sink` must be a live `QVideoSink` (or null), used on the thread that owns it. The reference is weak: it does not keep the sink alive.
        #[namespace = "pg"]
        unsafe fn new_sink_ref(sink: *mut QVideoSink) -> UniquePtr<SinkRef>;
        /// The frame sink of `self`'s video sink.
        #[namespace = "pg"]
        fn frame_sink(self: &SinkRef) -> UniquePtr<FrameSink>;
        /// Any thread: queues the frame for the sink's thread.
        #[namespace = "pg"]
        fn present(self: &FrameSink, width: u32, height: u32, rgba: &[u8]);
        /// Any thread: frames still queued are dropped when they come up.
        #[namespace = "pg"]
        fn close(self: &FrameSink);
    }
}
