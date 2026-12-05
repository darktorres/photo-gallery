//! The app's one D3D11 device (cpp/gpu_device.cpp): Qt Quick renders with it, and Qt's player decodes on the GPU
//! only if the GPU's decoder for AV1 is found on it. Making a device costs ~0.9 G instructions (callgrind) here, most of it the
//! driver's loader; before, the decoder lookup and Qt Quick each made one (PROFILING "The start, to ready").
//!
//! **Rendering.** The window is declared `visible: false` and shown by [`ffi::show_windows`], which first hands Qt
//! the device, unless Qt would make a different one: another backend (`QSG_RHI_BACKEND`), another adapter
//! (`QT_D3D_ADAPTER_INDEX`), the debug layer, a software device, or `PG_SHARED_DEVICE=0`. Once Qt's renderer is up
//! the hand-over is forgotten, so after a lost device (a driver reset) Qt makes its own instead of reusing the dead
//! one. `QSG_INFO=1` prints "Using imported device"; `QT_LOGGING_RULES="pg.gpu.info=true"` says what was decided.
//!
//! **Decoding.** Qt picks a GPU decoder for any codec once it can create a D3D11 device, and falls back to the CPU
//! only when the decoder fails to open. FFmpeg's own AV1 decoder decodes only on the GPU. On a GPU without AV1
//! decoding it opens fine, then fails every frame, so AV1 videos would stay on their poster. (H.264, HEVC, VP8 and
//! VP9 fall back to the CPU by themselves.) Qt reads `QT_FFMPEG_DECODING_HW_DEVICE_TYPES` once for every codec, so
//! on such a GPU the player decodes everything on the CPU: AV1 through dav1d; on one with AV1 decoding, through
//! D3D11. `PG_FORCE_AV1=1` takes the GPU branch on any GPU, for testing.
//!
//! Both of Qt's lists are always set, the encoders' to none: without a list Qt probes every kind of device FFmpeg
//! knows (CUDA, QSV, Vulkan…), 1.4 s on the GUI thread when the first player is made. A value
//! set by the user is kept.

use crate::bridges::gpu_device_bridge::ffi;

// SAFETY: the device is free-threaded; its immediate context is used by one thread at a time (made on the
// "gpu-device" thread, then handed to the GUI thread, which hands it to the render thread).
#[expect(unsafe_code, reason = "the SAFETY comment above: the device is handed between threads, one user at a time")]
unsafe impl Send for ffi::GpuDevice {}

/// [`ffi::make_gpu_device`] on its own thread, while the catalog opens and the QML loads: join the handle before
/// the window is shown and before Qt Multimedia is first used (the viewer's media Loader, Viewer.qml). An error when
/// the thread can't be made: the caller then makes the device itself.
pub fn make_in_background() -> std::io::Result<std::thread::JoinHandle<Option<cxx::UniquePtr<ffi::GpuDevice>>>> {
    // A panic here is recovered by the caller (it makes the device itself, `None`), so it is logged, not shown in a box
    // the startup would wait for.
    std::thread::Builder::new()
        .name("gpu-device".into())
        .spawn(|| pg_desktop_core::panic_log::recovered(ffi::make_gpu_device).ok())
}
