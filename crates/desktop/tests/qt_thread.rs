//! A thread that Qt makes calls into Rust: its span and its events reach the run file under the thread's own label
//! (`tid N`, since a Qt thread has no Rust name), with the span context around them, and nothing panics. The C++ seam
//! is cpp/qt_thread_test.cpp, compiled into this crate's library; `use pg_desktop as _` keeps the library linked here.
//! One scenario per test binary, since the pipeline's install is process-wide.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

use pg_desktop as _;
use pg_log::pipeline::{Attach, attach, install, path, read, shutdown};

#[expect(unsafe_code, reason = "the test seam (cpp/qt_thread_test.cpp) runs a QThread that calls the callback")]
unsafe extern "C" {
    fn pg_qt_test_run_thread(callback: extern "C" fn(*mut c_void), context: *mut c_void);
}

/// The callback the Qt thread runs: it stores the thread's OS id in the slot it is given, then logs the way any Rust
/// code does, inside a span.
#[expect(unsafe_code, reason = "reads the slot the test passed through the C seam")]
extern "C" fn on_qt_thread(context: *mut c_void) {
    // SAFETY: the test passes a pointer to a live `AtomicU64`; the join in `pg_qt_test_run_thread` keeps it alive for the
    // whole call, and the callback is the only user of it until then.
    let slot = unsafe { &*context.cast::<AtomicU64>() };
    slot.store(pg_platform::process::current_thread_id(), Ordering::SeqCst);
    // The target is `pg_*`: the pipeline's floor drops a span of any other target (this module's path is `qt_thread`), and
    // `pg_span!` takes no target. A span without counters is `tracing`'s macro, as the span crate's docs say.
    let span = tracing::info_span!(target: "pg_qt_thread_test", "qt.callback", pass = "qt_thread_test");
    let _entered = span.enter();
    tracing::info!(target: "pg_qt_thread_test", marker = "q4c1", "hello from a Qt thread");
}

#[test]
#[expect(unsafe_code, reason = "calls the C seam that runs the QThread")]
fn a_qt_thread_calling_into_rust_logs_into_the_run_file() {
    let home = pg_testkit::run_folder("pg_desktop_tests", "qt-thread").unwrap();
    install("qt thread test", Attach::Now);
    attach(&home).unwrap();
    let main_tid = pg_platform::process::current_thread_id();

    let slot = AtomicU64::new(0);
    let context = std::ptr::from_ref(&slot).cast::<c_void>().cast_mut();
    // SAFETY: `pg_qt_test_run_thread` joins the thread before it returns, so `slot` and `on_qt_thread` outlive the
    // callback, and the callback's only argument is `slot`.
    unsafe { pg_qt_test_run_thread(on_qt_thread, context) };
    let qt_tid = slot.load(Ordering::SeqCst);

    let run = path().expect("the run file exists once attached");
    shutdown();
    let records = read::parse_lines(&std::fs::read(&run).unwrap());

    assert_ne!(qt_tid, 0, "the Qt thread ran the callback");
    assert_ne!(qt_tid, main_tid, "the callback ran on the Qt thread, not the test's thread");
    let label = format!("tid {qt_tid}");

    let begin = records
        .iter()
        .find(|r| r["kind"] == "begin" && r["msg"] == "qt.callback")
        .expect("the span's begin record is in the file");
    assert_eq!(begin["tid"], qt_tid, "the span was entered on the Qt thread: {begin}");
    assert_eq!(begin["thread"].as_str(), Some(label.as_str()), "the span's thread label: {begin}");

    let event = records
        .iter()
        .find(|r| r["kind"] == "event" && r["fields"]["marker"] == "q4c1")
        .expect("the event logged from the Qt thread is in the file");
    assert_eq!(event["target"], "pg_qt_thread_test");
    assert_eq!(event["msg"], "hello from a Qt thread");
    assert_eq!(event["tid"], qt_tid, "the event carries the Qt thread's id: {event}");
    assert_eq!(event["thread"].as_str(), Some(label.as_str()), "the event's thread label: {event}");
    let span_path: Vec<&str> = event["span"].as_array().into_iter().flatten().filter_map(|s| s.as_str()).collect();
    assert_eq!(span_path, ["qt.callback"], "the event is attributed to the span it was logged in");
}
