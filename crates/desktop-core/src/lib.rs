//! The desktop's plumbing below its area crates: the one `pg_app::App` the window holds ([`app`]), and the row numbers
//! QML and the models trade ([`rows`]). Nothing here names a bridge or a QML module.

#![forbid(unsafe_code)]

pub mod alert;
pub mod app;
pub mod fit;
pub mod ledgers;
pub mod list_diff;
pub mod log_place;
pub mod mount_events;
pub mod opening;
pub mod panic_log;
pub mod pump;
pub mod rows;
pub mod worker;
