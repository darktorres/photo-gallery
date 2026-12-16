//! The window's one deadline timer: the glue to cpp/deadline.cpp. The shell arms it to the controller's next deadline
//! (`controller::deadlines`), on the GUI thread. The timer is a child of the shell's QObject, and when it fires it queues the
//! shell's `timeout` invokable, so the pauses run as an ordinary event and never inside another call of the shell.

use std::pin::Pin;

use cxx_qt::QObject;
use cxx_qt::casting::Upcast;

use crate::bridges::deadline_bridge::ffi;
use pg_desktop_core::rows::qt_int;

/// The shell's QObject, which the timer is a child of. The pointer lives as long as the shell, and only the shell's methods
/// (on the GUI thread) use it.
#[expect(unsafe_code, reason = "FFI: the shell's QObject pointer, which the timer is a child of")]
fn owner<S: Upcast<QObject>>(shell: Pin<&mut S>) -> *mut QObject {
    let mut base: Pin<&mut QObject> = shell.upcast_pin();
    // SAFETY: the pinned base is not moved out of; the pointer is only handed to the C++ timer, which the shell owns.
    core::ptr::from_mut(unsafe { base.as_mut().get_unchecked_mut() })
}

/// The monotonic clock the controller's deadlines are on, in milliseconds.
pub fn now_ms() -> u64 {
    // A plain read of the QElapsedTimer clock, on the GUI thread.
    let ms = ffi::deadline_now_ms();
    u64::try_from(ms).unwrap_or(0)
}

/// The delay Qt's timer takes for `ms`: an int, so a delay past it saturates. The shell re-arms when the timer fires, and
/// only due deadlines run, so an early fire of a delay this long is harmless.
fn timer_ms(ms: u64) -> i32 {
    qt_int(ms)
}

/// Fire the shell's timer in `ms` milliseconds, replacing any pending arm.
#[expect(unsafe_code, reason = "FFI: arms a Qt timer on the owner QObject, from the GUI thread")]
pub fn arm<S: Upcast<QObject>>(mut shell: Pin<&mut S>, ms: u64) {
    let owner = owner(shell.as_mut());
    // SAFETY: `owner` is the shell's QObject, alive while the shell's methods run, and these run on the GUI thread.
    unsafe { ffi::deadline_arm(owner, timer_ms(ms)) }
}

/// Cancel the shell's pending arm, if any.
#[expect(unsafe_code, reason = "FFI: disarms the Qt timer of the owner QObject, from the GUI thread")]
pub fn disarm<S: Upcast<QObject>>(mut shell: Pin<&mut S>) {
    let owner = owner(shell.as_mut());
    // SAFETY: as for `arm`.
    unsafe { ffi::deadline_disarm(owner) }
}

#[cfg(test)]
mod tests {
    use super::timer_ms;

    #[test]
    fn a_delay_is_an_int_and_a_longer_one_saturates() {
        assert_eq!(timer_ms(0), 0);
        assert_eq!(timer_ms(2_500), 2_500);
        assert_eq!(timer_ms(u64::from(u32::MAX)), i32::MAX);
        assert_eq!(timer_ms(u64::MAX), i32::MAX);
    }

    /// The C++ side reaches the shell by name: cpp/deadline.cpp invokes `timeout`, and cpp/screenshot.cpp reads the window's
    /// `shellCore` and `ready` and invokes `pending`. Each name is checked against its Rust or QML definition here, so a
    /// rename on either side fails the tests rather than failing silently at run time.
    #[test]
    fn the_names_the_cpp_side_reaches_by_string_exist() {
        let deadline = include_str!("../cpp/deadline.cpp");
        let screenshot = include_str!("../cpp/screenshot.cpp");
        let shell_bridge = include_str!("../../desktop/src/bridges/shell_bridge.rs");
        let main = include_str!("../../desktop/qml/Main.qml");
        let page = include_str!("../../desktop/qml/GalleryPage.qml");
        assert!(deadline.contains("\"timeout\""));
        assert!(shell_bridge.contains("fn timeout(self: Pin<&mut Shell>);"));
        assert!(screenshot.contains("\"pending\""));
        assert!(shell_bridge.contains("fn pending(self: &Shell) -> bool;"));
        assert!(screenshot.contains("\"shellCore\""));
        // The window has both names, and takes them from its page once there is one.
        assert!(main.contains("readonly property var shellCore: win.page ? win.page.shellCore : null"));
        assert!(page.contains("readonly property var shellCore: shell"));
        assert!(screenshot.contains("\"ready\""));
        assert!(main.contains("readonly property bool ready: win.page ? win.page.ready : "));
        assert!(page.contains("property bool ready: false"));
    }
}
