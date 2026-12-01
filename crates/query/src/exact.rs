//! The exact readers of the Upgrade's flags (BOUNDED_MEMORY_PLAN 2.5, D20). A version change does not rewrite the flags it
//! moves at once: the Upgrade's steps rewrite them in id order, a batch at a time, so until a step has passed a row, the row's
//! stored flag is the old one. A reader asks the flag through these macros instead, and gets the value a full recompute
//! would give at this instant: a row below the step's cursor has its stored flag (the step has set it), and a row at or
//! above it has the value the step would set (computed from the row's analysis, at the current version).
//!
//! Each macro is a SQL fragment (`concat!`), so every statement that uses one stays a constant. The cursors are read in the
//! statement's own read transaction (a scalar `meta` subquery, uncorrelated, so SQLite evaluates it once per statement).
//! The step keys are the Upgrade's (`pg_catalog`'s `upgrade` module): a key holds `phase << 48 | cursor`, and `2^62` when
//! the step is not due. A key past its first phase means the whole first phase is done, so its cursor is `2^62`.
//!
//! The macros are exported, so the catalog's readers and this crate's share them (the catalog depends on this crate).

/// The cursor of an Upgrade step's first phase, as a SQL expression: the rows with an id below it have been passed by
/// that phase. `$key` is the step's `meta` key (a literal). A key at a later phase, or at `2^62`, passes every row.
#[macro_export]
macro_rules! upgrade_cursor {
    ($key:literal) => {
        concat!(
            "(SELECT CASE WHEN value >= 281474976710656 THEN 4611686018427387904 ELSE value END FROM meta WHERE key = '",
            $key,
            "')"
        )
    };
}

/// Whether a file row (the alias `$f`, a literal) would need its analysis again at the current import version: the
/// condition `files.pending` takes when it is computed (no analysis at this version, from this size, mtime, turns and
/// kind). The subquery's alias is `sa`, so it does not clash with a caller's `a`. A `NOT EXISTS`, so 1 when stale.
#[macro_export]
macro_rules! stale_of {
    ($f:literal) => {
        concat!(
            "NOT EXISTS (SELECT 1 FROM analysis sa WHERE sa.file_id = ",
            $f,
            ".id AND sa.version >= (SELECT value FROM meta WHERE key = 'import_version')",
            " AND sa.size = ",
            $f,
            ".size AND sa.mtime = ",
            $f,
            ".mtime AND sa.rotation = ",
            $f,
            ".turns AND sa.kind = ",
            $f,
            ".kind)"
        )
    };
}

/// `files.pending <> 0` as it is at this instant, for the file row `$f` (a literal alias): the stored flag for a row the
/// import-version step has passed (`upgrade_import`), else `stale_of!`. 1 when the file is not ready (stale, or due), 0
/// when it is ready. Every test that a file is not ready is this, never the stored flag (D8).
#[macro_export]
macro_rules! pending_now {
    ($f:literal) => {
        concat!(
            "(CASE WHEN ",
            $f,
            ".id < ",
            $crate::upgrade_cursor!("upgrade_import"),
            " THEN ",
            $f,
            ".pending <> 0 ELSE ",
            $crate::stale_of!($f),
            " END)"
        )
    };
}

/// `analysis.taken` as it is at this instant, for the analysis row `$a` (a literal alias): the stored value for an analysis
/// the taken step has passed (`upgrade_taken`, by `file_id`), else the value the step gives it: the instant's wall clock in
/// this system's zone when it was stored as a UTC instant (`taken_utc`), else the stored wall clock. Exact under the zone
/// the step's fingerprint names; a zone change restarts the step, so its passed rows are never read under another zone.
#[macro_export]
macro_rules! taken_now {
    ($a:literal) => {
        concat!(
            "(CASE WHEN ",
            $a,
            ".file_id < ",
            $crate::upgrade_cursor!("upgrade_taken"),
            " THEN ",
            $a,
            ".taken ELSE (CASE WHEN ",
            $a,
            ".taken_utc IS NOT NULL THEN unixepoch(",
            $a,
            ".taken_utc, 'unixepoch', 'localtime') ELSE ",
            $a,
            ".taken END) END)"
        )
    };
}
