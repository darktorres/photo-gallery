//! The mounts' own threads and the watchdog: the hooks the app installs, through which the listing, the identity reads
//! and the platform's mount-events helper register themselves and mark their waits. A leaf of `mounts`: the reader and
//! the sources call these from here, and `mounts` re-exports what the app sets, so its paths do not change.

/// What the mounts' own threads tell the watchdog, installed by the app ([`set_thread_hooks`]). This crate cannot call
/// `pg-span` (which depends on it), so the threads it starts (the listing, the identity reads, the platform's
/// mount-events helper) go through these: each registers itself when it starts, says what it is on, and marks its waits.
/// Before they are set (a command, a test), each hook is a no-op.
#[derive(Clone, Copy)]
pub struct ThreadHooks {
    /// Called first on each thread the mounts start: registers the thread with the watchdog (`pg_span::tick`).
    pub started: fn(),
    /// Says what the calling thread is on now (`pg_span::note`).
    pub note: fn(&str),
    /// Marks a wait of the calling thread with its reason until the returned guard drops (`pg_span::idle_for`).
    pub idle: fn(&'static str) -> Box<dyn std::any::Any>,
}

/// The hooks the app installed, if it did.
static THREAD_HOOKS: std::sync::OnceLock<ThreadHooks> = std::sync::OnceLock::new();

/// Installs the mounts' thread hooks (see [`ThreadHooks`]). The first call stays; later ones are ignored.
pub fn set_thread_hooks(hooks: ThreadHooks) {
    if THREAD_HOOKS.set(hooks).is_err() {
        // An app that opens again in this process installs the same hooks, so the first set stays; the later
        // one is traced.
        tracing::trace!("mounts.thread_hooks: already set, the first hooks stay");
    }
}

/// A thread the mounts started is running: registered with the watchdog, with `note` as what it is on.
pub(crate) fn thread_started(note: &str) {
    if let Some(hooks) = THREAD_HOOKS.get() {
        (hooks.started)();
        (hooks.note)(note);
    }
}

/// Marks a wait of the calling thread for `reason` until the guard drops (nothing before the hooks are set).
pub(crate) fn idle_for(reason: &'static str) -> Option<Box<dyn std::any::Any>> {
    THREAD_HOOKS.get().map(|hooks| (hooks.idle)(reason))
}

/// Milliseconds of `d`, saturated, for the records.
pub(crate) fn millis(d: std::time::Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}
