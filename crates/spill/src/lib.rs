//! The disk-backed working storage of the passes: an external sort, a spill queue and stack, a paged file, the block codec
//! for walk frames, the reorder buffer of ordered results, and the scratch root with its disk reservations. Every working
//! set is a fixed constant (a sort's buffer, a segment's handle, a codec block); what grows with the library lives in files.
//!
//! The root holds only the modules and the names it re-exports: every item lives in its own module, and a module refers to
//! the module that defines a name, never to the root, so the module graph has no cycle through the root.

#![forbid(unsafe_code)]

pub mod codec;
pub mod extsort;
pub mod paged;
pub mod reorder;
pub mod scratch;
mod spill;

mod claim;
mod dir;
mod error;
pub mod owner;
mod record;

pub use dir::SpillDir;
pub use error::{Error, Result};
pub use record::MAX_RECORD;
pub use spill::{Mark, SpillQueue, SpillStack};
