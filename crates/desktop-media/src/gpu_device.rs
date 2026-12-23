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
//!
//! **Off Windows** there is no device of ours, and the decoding lists don't depend on one: they are set as the app starts,
//! before any thread (`pg_platform::qt_env`), since a write of the environment there races every thread that reads it.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::bridges::gpu_device_bridge::ffi;

#[expect(unsafe_code, reason = "the SAFETY comment below: the device is handed between threads, one user at a time")]
#[expect(
    clippy::non_send_fields_in_send_ty,
    reason = "the SAFETY comment below: the device is handed between threads, one user at a time"
)]
// SAFETY: the device is free-threaded; its immediate context is used by one thread at a time (made on the
// "gpu-device" thread, then handed to the GUI thread, which hands it to the render thread).
unsafe impl Send for ffi::GpuDevice {}

/// How long the window waits for the device once its QML is loaded. Making one takes about 0.3 s, most of it while the QML
/// loads; a driver that takes longer than this is stuck, or close to it.
const DEVICE_WAIT: Duration = Duration::from_secs(2);

/// The device (or a test's own `T`), being made on the "gpu-device" thread since `began`.
pub struct Making<T = cxx::UniquePtr<ffi::GpuDevice>> {
    made: mpsc::Receiver<T>,
    began: Instant,
}

/// [`ffi::make_gpu_device`] on its own thread, while the catalog opens and the QML loads: [`Making::finish`] takes it before
/// the window is shown and before Qt Multimedia is first used (the viewer's media Loader, Viewer.qml).
pub fn make_in_background() -> Making {
    start(ffi::make_gpu_device)
}

impl Making {
    /// The device, waited for no longer than `DEVICE_WAIT`. A device that isn't there by then, or that couldn't be made, is
    /// an empty one: Qt Quick makes its own, and videos decode on the CPU in this run. The wait is logged by name, since a
    /// driver that keeps this thread probably keeps Qt's renderer too, and the log then says where the start stopped.
    #[must_use]
    pub fn finish(self) -> cxx::UniquePtr<ffi::GpuDevice> {
        self.within(DEVICE_WAIT).unwrap_or_else(ffi::no_gpu_device)
    }
}

/// Starts `make` on the "gpu-device" thread. A thread that can't be started, or a panic in it, leaves nothing to receive. A
/// panic is logged, not shown in a box the startup would wait for.
fn start<T: Send + 'static>(make: impl FnOnce() -> T + Send + 'static) -> Making<T> {
    let (done, made) = mpsc::channel();
    let began = Instant::now();
    let started = std::thread::Builder::new().name("gpu-device".into()).spawn(move || {
        let Ok(device) = pg_desktop_core::panic_log::recovered(make) else { return };
        // Nobody waits for it any more: it is let go here.
        if done.send(device).is_err() {
            tracing::warn!(
                after_ms = millis(began),
                "gpu.device_late: the graphics device came after the window gave it up"
            );
        }
    });
    if let Err(e) = started {
        pg_platform::diag::failure("gpu_thread_not_started", &e.to_string());
    }
    Making { made, began }
}

impl<T> Making<T> {
    /// What was made, if it is there within `limit`.
    fn within(self, limit: Duration) -> Option<T> {
        // The window's thread waits for another by design: parked for the watchdog, with what it waits for as its note.
        let _parked = pg_span::parked_for("gpu_device");
        pg_span::note("waiting for the graphics device");
        match self.made.recv_timeout(limit) {
            Ok(device) => {
                tracing::debug!(after_ms = millis(self.began), "gpu.device_ready");
                Some(device)
            }
            Err(why) => {
                tracing::warn!(
                    after_ms = millis(self.began),
                    reason = %why,
                    "gpu.device_missing: the graphics device isn't ready; Qt makes its own, and videos decode on the CPU"
                );
                None
            }
        }
    }
}

/// The milliseconds since `began`, for the records.
fn millis(began: Instant) -> u64 {
    u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device that never comes holds the window for the limit and no longer; one that is made is handed over; one whose
    /// making panics is missing at once.
    #[test]
    fn a_device_that_never_comes_is_given_up() {
        let (release, hold) = mpsc::channel::<()>();
        let (tell, told) = mpsc::channel();
        let stuck = start(move || {
            tell.send(hold.recv()).unwrap();
            1
        });
        let began = Instant::now();
        assert_eq!(stuck.within(Duration::from_millis(100)), None);
        assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
        drop(release);
        assert_eq!(told.recv_timeout(Duration::from_secs(20)), Ok(Err(mpsc::RecvError)), "it was held until now");
        assert_eq!(start(|| 2).within(Duration::from_secs(20)), Some(2));
        let broken = start(|| -> i32 { panic!("the driver broke") });
        assert_eq!(broken.within(Duration::from_secs(20)), None);
    }
}
