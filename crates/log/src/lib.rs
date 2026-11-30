//! The app's logging pipeline, the subscriber side: the crates that do the work emit through `tracing` and `pg-span`, and
//! this crate writes what they emit.
//!
//! Each process (the window or the command line) installs the pipeline once (`pipeline::install`). It holds the records
//! until its run file can be made, then writes each record as one strict JSON line to `<home>/logs/<start>-<pid>.log`,
//! one file per run. Its verbosity is the `PG_LOG` directives (read through the platform's environment), which a session
//! can change with `pipeline::set_filter`. A watchdog thread reads the live spans once a second and records why a span
//! has stopped moving. A panic is recorded by the pipeline's own hook, which then calls the callback the UI registered
//! (`pipeline::on_panic`).
//!
//! The readers of a run file (`pipeline::read`, `pipeline::summary`) need no subscriber and no running process. The
//! record's fields, its size limits and the rules for what a record may hold are in `pipeline::record` and
//! `pipeline::file`.

#![forbid(unsafe_code)]

pub mod pipeline;
