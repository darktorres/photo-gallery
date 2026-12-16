//! The operating system behind portable functions. Win32 calls are made here, and only here: each function has the
//! Windows behaviour the app relies on, and a portable one elsewhere, so the library crates above it build on both.

pub mod append;
pub mod args;
pub mod audio;
pub mod backoff;
pub mod clock;
pub mod collate;
pub mod diag;
pub mod dir;
pub mod dirs;
pub mod dll;
pub mod drive;
pub mod file;
pub mod live;
pub mod message;
pub mod mft;
pub mod mounts;
pub mod names;
pub mod native;
pub mod picker;
pub mod priority;
pub mod process;
pub mod qt_env;
pub mod readers;
pub mod sampler;
pub mod sqlite;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod volume;
