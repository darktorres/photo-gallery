//! The pass's page cache, from the environment.

use crate::context::Context;
use crate::result::Result;

/// The pass's page cache in KiB, from `PG_PROBE_CACHE_KIB`: the pairing pass's `CACHE_KIB` (pg-import). The probe does not
/// import it, since the catalog's dev graph cannot name pg-import. There is no default: a probe that guesses the value
/// measures a different pass, so the variable must name the one the measurement used.
pub(crate) fn cache_kib() -> Result<u32> {
    pg_testkit::inputs::number(pg_testkit::inputs::PROBE_CACHE_KIB)?
        .context("PG_PROBE_CACHE_KIB is unset: set it to the pairing pass's cache in KiB (pg-import's CACHE_KIB)")
}
