//! Startup stages, for measuring them. Each stage is a function with a plain C name, called when the app gets there:
//!
//! - Intel SDE counts the instructions between two of them, on every thread: `sde -icount -controller_default_start
//!   0 -control start:enter_func:pg_stage_main:bcast,stop:enter_func:pg_stage_ready:bcast -- gallery.exe …`.
//! - Each stage keeps the instant it was first reached. `report` emits them as one `startup` info event, with each stage's
//!   milliseconds since the process was created, once the window is ready.
//!
//! Otherwise a stage costs a call and one `Instant`. The tree and the list are marked each time one is shown; the first of
//! each is the start's. The library does not print: the record is the log's.

mod anchor;
mod sink;
mod stages;

pub use sink::{install, report};
pub use stages::*;

#[cfg(test)]
mod tests {
    use super::*;
    use pg_testkit::capture;

    /// The stages are kept by name, and the `startup` event carries the ones reached (the ready stage and the main stage here),
    /// not the others.
    #[test]
    fn startup_reports_the_stages_reached_by_their_names() {
        install();
        let ((), records) = capture(|| {
            pg_stage_main();
            pg_stage_ready();
            report();
        });
        assert!(stages::MAIN.get().is_some(), "the main stage is kept");
        let startup: Vec<_> = records
            .iter()
            .filter(|record| record.target.starts_with("pg_trace") && record.field("message") == Some("startup"))
            .collect();
        assert_eq!(startup.len(), 1, "one startup event: {records:?}");
        let event = startup[0];
        assert!(event.field("main_ms").is_some_and(|ms| ms.parse::<f64>().is_ok_and(|ms| ms >= 0.0)), "{event:?}");
        assert!(event.field("ready_ms").is_some(), "{event:?}");
        assert!(event.field("init_done_ms").is_none(), "a stage not reached is absent: {event:?}");
        // A stage first reached after `ready` is said on its own, once, by its name.
        let ((), records) = capture(|| {
            pg_stage_first_lane();
            pg_stage_first_lane();
        });
        let late: Vec<_> = records
            .iter()
            .filter(|record| record.target.starts_with("pg_trace") && record.field("message") == Some("startup.late"))
            .collect();
        assert_eq!(late.len(), 1, "one startup.late event: {records:?}");
        assert_eq!(late[0].field("stage"), Some("pg_stage_first_lane"), "{:?}", late[0]);
    }
}
