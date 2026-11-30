//! Panics in the app. A GUI program has no console, so the default hook's message goes nowhere: a panic on the
//! UI thread or in an image provider (where it aborts: it can't unwind into Qt) closes the window without a word.
//! The log's panic hook (`pg_log`, which owns the process's one hook) writes the panic's record, with its message, location
//! and backtrace, to the run's file. This module registers the window's callback with it: a panic that ends the process
//! also shows a box with where the log is. A panic that the background work catches is only logged: its caller reports
//! it, and the app goes on.
//!
//! Crashes that aren't panics (an access violation in Qt or libjpeg-turbo) still end without a trace: that needs
//! a minidump writer, which isn't here yet.

use std::cell::Cell;
use std::panic::AssertUnwindSafe;

use crate::alert;

thread_local! {
    /// Set while [`recovered`] runs its closure on this thread.
    static RECOVERING: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f`, catching a panic the caller recovers from: its message is logged, and no box is shown (a box would block the
/// thread, and the startup that waits for it, though the caller carries on without the panicked work).
pub(crate) fn recovered<T>(f: impl FnOnce() -> T) -> std::thread::Result<T> {
    let outer = RECOVERING.with(|c| c.replace(true));
    let result = std::panic::catch_unwind(AssertUnwindSafe(f));
    RECOVERING.with(|c| c.set(outer));
    result
}

/// Registers the window's callback with the log's panic hook: a panic that ends the process shows a box. Called once, at
/// the start (the first registration is the one kept).
pub(crate) fn install() {
    pg_log::pipeline::on_panic(show_box);
}

/// The callback the hook calls with a panic's message, after the panic's record is written. It runs on the panicking
/// thread, so the thread's name is that thread's.
fn show_box(message: &str, _backtrace: &str) {
    let caught = pg_app::panic_caught() || RECOVERING.with(Cell::get);
    if caught {
        return;
    }
    let thread = std::thread::current();
    let text = format!("thread '{}': {message}", thread.name().unwrap_or("unnamed"));
    let shown = pg_wording::internal_error(&text, &crate::log_place::log_location(), None);
    alert::error_box(&shown);
}
