//! The environment variables the app sets for Qt as it starts, before any thread of its own: the writes of the environment
//! that the Rust side makes. [`prepare`] is called first by the desktop's `run`.
//!
//! Windows needs none of them here. Its video decoding depends on the graphics device, so it is chosen later, through Qt
//! (`pg-desktop-media`'s `gpu_device`): a write of the environment is safe beside other threads there.

#![expect(unsafe_code, reason = "the environment writes, which are sound only while no other thread runs")]

/// Sets what Qt reads from the environment later: the audio backend where PipeWire cannot start
/// ([`crate::audio::pipewire_context_fails`]), and off Windows Qt Multimedia's lists of devices to decode and encode on. A
/// variable the user set is kept. Returns whether PulseAudio was chosen because PipeWire cannot start, for the caller to log:
/// there is no log yet.
///
/// # Safety
/// No other thread may be running, nor reading or writing the environment: call it first thing, before the app starts
/// its threads.
pub unsafe fn prepare() -> bool {
    let no_pipewire = pg_env::process("QT_AUDIO_BACKEND").is_none() && crate::audio::pipewire_context_fails();
    if no_pipewire {
        // SAFETY: the caller's contract above: no other thread is running.
        unsafe { set("QT_AUDIO_BACKEND", "pulseaudio") };
    }
    if !cfg!(windows) {
        // An empty list (Qt documents it as ","): none. Without a list Qt probes every kind of device FFmpeg knows, on the
        // GUI thread, when the first player is made. No GPU decoder is looked for off Windows, and nothing is encoded.
        for list in ["QT_FFMPEG_DECODING_HW_DEVICE_TYPES", "QT_FFMPEG_ENCODING_HW_DEVICE_TYPES"] {
            if pg_env::process(list).is_none() {
                // SAFETY: as above.
                unsafe { set(list, ",") };
            }
        }
    }
    no_pipewire
}

/// Sets `name` in the process's environment to `value`.
///
/// # Safety
/// No other thread may be running, nor reading or writing the environment, while this runs.
unsafe fn set(name: &str, value: &str) {
    // SAFETY: the caller's contract above: no other thread is running.
    unsafe { std::env::set_var(name, value) };
}
