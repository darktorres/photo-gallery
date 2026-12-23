//! The cxx-qt bridge of [`crate::deadline`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

/// The deadline timer's C++ calls (cpp/deadline.cpp).
#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("pg-desktop-shared/cpp/deadline.h");
        /// The Qt object the timer is a child of: the shell's QObject, which `owner` points to.
        type QObject = cxx_qt::QObject;
        /// Fire the timer of `owner` in `ms` milliseconds, replacing any pending arm.
        ///
        /// # Safety
        ///
        /// `owner` must be the shell's QObject, alive, and the call must be made on the GUI thread.
        #[namespace = "pg"]
        unsafe fn deadline_arm(owner: *mut QObject, ms: i32);
        /// Cancel the pending arm of the timer of `owner`, if any.
        ///
        /// # Safety
        ///
        /// As for [`deadline_arm`].
        #[namespace = "pg"]
        unsafe fn deadline_disarm(owner: *mut QObject);
        /// The monotonic clock's reading in milliseconds, which the controller's deadlines are on.
        #[namespace = "pg"]
        fn deadline_now_ms() -> i64;
    }
}
