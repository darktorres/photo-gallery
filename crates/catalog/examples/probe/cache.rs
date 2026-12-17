//! The pass's page cache, from the environment.

use pg_model::bytes::ByteUnits;

use crate::context::Context;
use crate::result::Result;

/// The pass's page cache in bytes, from `PG_PROBE_CACHE_KIB`, which gives it in KiB: the pairing pass's `CACHE`
/// (pg-import). The probe does not import it, since the catalog's dev graph cannot name pg-import. There is no default: a
/// probe that guesses the value measures a different pass, so the variable must name the one the measurement used.
pub(crate) fn pass_cache() -> Result<u64> {
    let kib: u64 = pg_testkit::inputs::number(pg_testkit::inputs::PROBE_CACHE_KIB)?
        .context("PG_PROBE_CACHE_KIB is unset: set it to the pairing pass's cache in KiB (pg-import's CACHE)")?;
    Ok(kib * u64::KIB)
}
