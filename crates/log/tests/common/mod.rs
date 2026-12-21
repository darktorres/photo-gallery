//! What the integration tests share. Each test binary is one scenario (the pipeline's install is process-wide), and reads the
//! fallback folder through these helpers. A binary that declares this module uses every helper in it.

mod fallback;

pub(crate) use fallback::fallback_records_with;
