//! A panic inside a layer's callback is recorded once: the hook writes its record without emitting a `tracing` event, so the
//! callback's unwinding does not write it again. One scenario per test binary, since the pipeline's install is process-wide.

#![expect(clippy::panic, reason = "the scenario is a panic inside a layer callback: the panic is the test's subject")]

use pg_log::pipeline::{Attach, attach, install_with_stderr, path, read, shutdown};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

/// A stderr layer that panics on one target's events, so the panic happens inside a layer callback.
struct Bomb;

impl<S: tracing::Subscriber> Layer<S> for Bomb {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        if event.metadata().target() == "pg_bomb_test" {
            std::panic::panic_any("a layer panicked");
        }
    }
}

#[test]
fn a_panic_inside_a_layer_callback_is_recorded_once() {
    let home = pg_platform::testing::run_folder("pg_log_tests", "panic-in-layer").unwrap();
    install_with_stderr("panic-in-layer test", Attach::Now, Some(Bomb));
    attach(&home).unwrap();
    let run = path().expect("the run file exists once attached");

    let caught = std::panic::catch_unwind(|| tracing::info!(target: "pg_bomb_test", "bomb"));
    assert!(caught.is_err(), "the layer's panic reached the caller");
    shutdown();

    let records = read::parse_lines(&std::fs::read(&run).unwrap());
    let panics = records.iter().filter(|r| r["msg"] == "panic").count();
    assert_eq!(panics, 1, "one panic record, not one per layer or callback");
}
