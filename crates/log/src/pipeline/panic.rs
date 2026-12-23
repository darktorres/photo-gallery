//! The panic hook. `pg-log` owns the process's one hook: it writes a `panic` record and then calls the callback the UI
//! registered with [`on_panic`], and it chains the hook that was there before (the default one prints to stderr).
//!
//! The record goes to the run file when there is one (under the writer mutex if it can be had within 200 ms, else through
//! the file's handle without it, because the thread that panicked may hold the mutex). Before attach, the record goes to
//! the fallback file marked `"fallback": true` (the hook waits for it for at most a second, as the process may end with the
//! panic), and it is not buffered, so the attach can't write it a second time. The
//! hook never emits a `tracing` event. A panic across an `extern "C"` boundary aborts the process after the hook runs, so
//! the record is the last thing written and there is no session end; the record path is tested on its own for that case.

use std::any::Any;
use std::backtrace::Backtrace;
use std::panic::PanicHookInfo;
use std::sync::OnceLock;
use std::time::Duration;

use super::file;
use super::record::{Kind, Level, Record};

/// How long a panic before the attach waits for its record to be in the fallback file.
const FALLBACK_WAIT: Duration = Duration::from_secs(1);

/// The callback the UI registers: called with the panic's message and its backtrace, after the record is written.
static CALLBACK: OnceLock<fn(&str, &str)> = OnceLock::new();

/// Registers the callback the panic hook calls with each panic's message and backtrace. The first registration stays:
/// the UI registers once, at its start.
pub fn on_panic(callback: fn(&str, &str)) {
    if CALLBACK.set(callback).is_err() {
        tracing::warn!("a panic callback is already registered: the first one stays");
    }
}

/// Installs the panic hook, chained to the hook that was set before it. Called once, at install.
pub(crate) fn install_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        hook(info);
        previous(info);
    }));
}

/// The hook body: writes the record, then calls the UI's callback. Nothing here can panic: a failed write is kept for
/// the watchdog and the driver to say (never an `eprintln!`, which panics when stderr refuses it), and the message and
/// the location are read without indexing.
fn hook(info: &PanicHookInfo<'_>) {
    let message = payload_text(info.payload());
    let location = info.location().map(|at| format!("{}:{}:{}", at.file(), at.line(), at.column())).unwrap_or_default();
    let backtrace = Backtrace::force_capture().to_string();
    let attached = file::run().is_some();
    let line = panic_record(&message, &location, &backtrace, !attached).to_line();
    if attached {
        file::write_panic_line(&line);
    } else {
        file::write_fallback(line);
        // The process may end with this panic, and the thread that writes the line with it.
        if !file::flush_fallback(FALLBACK_WAIT) {
            file::post_failure("a panic's record was not in the fallback file within its wait".to_string());
        }
    }
    if let Some(callback) = CALLBACK.get() {
        callback(&message, &backtrace);
    }
}

/// The text of a panic's payload: a `&str` or a `String` payload as it is, anything else as a fixed phrase.
fn payload_text(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with a payload that is not text".to_string()
    }
}

/// The `panic` record: the message, the location, the backtrace, and `fallback` when it goes to the fallback file.
pub(crate) fn panic_record(message: &str, location: &str, backtrace: &str, fallback: bool) -> Record {
    let mut record = Record::new(Kind::Event, Level::Error, "pg_log::panic", "panic");
    record.set("message", serde_json::json!(message));
    record.set("location", serde_json::json!(location));
    record.set("backtrace", serde_json::json!(backtrace));
    if fallback {
        record.set("fallback", serde_json::json!(true));
    }
    record
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(record: &Record) -> serde_json::Value {
        let line = record.to_line();
        let body = line.get(..line.len() - 1).unwrap_or_default();
        serde_json::from_slice(body).expect("a panic record is strict JSON on one line")
    }

    #[test]
    fn a_panic_record_is_one_error_line_with_the_message_location_and_backtrace() {
        let value = parsed(&panic_record("boom", "src/x.rs:3:9", "frame 1\nframe 2", false));
        assert_eq!(value["kind"], serde_json::json!("event"));
        assert_eq!(value["level"], serde_json::json!("error"));
        assert_eq!(value["msg"], serde_json::json!("panic"));
        assert_eq!(value["fields"]["message"], serde_json::json!("boom"));
        assert_eq!(value["fields"]["location"], serde_json::json!("src/x.rs:3:9"));
        assert!(value["fields"]["backtrace"].as_str().is_some_and(|b| b.contains("frame 2")));
        assert!(value["fields"].get("fallback").is_none(), "an attached panic is not marked as a fallback");
    }

    #[test]
    fn a_panic_before_attach_is_marked_so_it_is_not_written_twice() {
        let value = parsed(&panic_record("early", "", "", true));
        assert_eq!(value["fields"]["fallback"], serde_json::json!(true));
    }

    /// The record path, reached through an `extern "C"` function as a foreign caller reaches it: the hook cannot unwind out of
    /// such a function (the process aborts after the hook), so its record is made and written on this path, and the test
    /// checks the record that path produces. Returns whether the line is a `panic` record.
    extern "C" fn record_path_across_c() -> bool {
        let line = panic_record("across a C boundary", "ffi.rs:1:1", "", false).to_line();
        let body = line.get(..line.len().saturating_sub(1)).unwrap_or_default();
        serde_json::from_slice::<serde_json::Value>(body).is_ok_and(|value| value["msg"] == "panic")
    }

    #[test]
    fn the_record_path_produces_its_panic_record_across_an_extern_c_boundary() {
        assert!(record_path_across_c(), "the panic record is made through a C-ABI call");
    }

    #[test]
    fn the_payload_is_its_text_for_a_str_or_a_string_and_a_phrase_otherwise() {
        let text: Box<dyn Any + Send> = Box::new("static text");
        assert_eq!(payload_text(text.as_ref()), "static text");
        let owned: Box<dyn Any + Send> = Box::new(String::from("owned text"));
        assert_eq!(payload_text(owned.as_ref()), "owned text");
        let other: Box<dyn Any + Send> = Box::new(7u32);
        assert!(payload_text(other.as_ref()).contains("not text"));
    }
}
