//! The catalog's SQL macros. A macro is a fragment that more than one statement uses, so every statement stays a
//! constant (`concat!`), none made at run time. `lib.rs` declares this module first, with `#[macro_use]`: `macro_rules!`
//! is textually scoped, so the modules declared after it can use these.

/// Whether the `files` row being written needs its analysis (re)done: no analysis made from it as it is now (at
/// `meta.import_version` or later, from the same size, mtime, catalog rotation and kind). A failure counts as made:
/// the user's Retry marks those pending (`Catalog::retry_failures`). Inside `UPDATE files … WHERE id = …`.
macro_rules! stale {
    () => {
        "NOT EXISTS (SELECT 1 FROM analysis a WHERE a.file_id = files.id
        AND a.version >= (SELECT value FROM meta WHERE key = 'import_version')
        AND a.size = files.size AND a.mtime = files.mtime AND a.rotation = files.turns AND a.kind = files.kind
        AND a.content_gen = files.content_gen)"
    };
}

/// The next number of the change sequence, for `files.seq`: `next_seq!()` first, then `seq = seq!()`.
macro_rules! next_seq {
    () => {
        "UPDATE meta SET value = value + 1 WHERE key = 'seq'"
    };
}

macro_rules! seq {
    () => {
        "(SELECT value FROM meta WHERE key = 'seq')"
    };
}

/// The files of a pass's failure ledger (`?1`, the pass's code), `$which` narrowing the rows, are listed again by the
/// pass: their `seq` moves on to the number `next_seq!()` took, past the pass's checkpoint (`files.seq` triggers neither
/// the ledger's trigger nor `files_source_changed`). The rows are then deleted by the caller.
macro_rules! failures_relisted {
    ($which:literal) => {
        concat!(
            "UPDATE files SET seq = ",
            seq!(),
            " WHERE id IN (SELECT file_id FROM file_failures WHERE pass = ?1",
            $which,
            ")"
        )
    };
}

/// The analyses borders are looked for in: still images that decoded and are big enough (detection::MIN_SIDE).
macro_rules! has_borders {
    () => {
        concat!(
            "error IS NULL AND kind = ",
            pg_model::kind_image!(),
            " AND frames <= 1 AND min(width, height) >= ",
            pg_model::min_side!()
        )
    };
}

/// The folders equal to the root or below it, as a `WHERE` condition on `folders`: the keys from ?1 (the root's `path_key`)
/// up to ?2 (the least key above its subtree, or NULL when there is none: the POSIX root's subtree is every folder). The
/// bounds are made by `under_params`, and a folder's key is a prefix of its subfolders' keys, so the range is the subtree
/// exactly. A paged read adds its own keyset condition and order to it (`keyset::KeySeek`).
macro_rules! under_range {
    () => {
        "path_key >= ?1 AND (?2 IS NULL OR path_key < ?2)"
    };
}

/// Folders equal to the root or below it: `under_range!` as a whole statement, the ids.
macro_rules! under_root {
    () => {
        concat!("SELECT id FROM folders WHERE ", under_range!())
    };
}

/// The link `l`'s folder, `lf`, when it is the root or below it: a join on the folder's id with `under_range!` on its
/// key, tested per row through the folder's primary key. A statement run once per page or once per row tests the subtree
/// this way, not with `l.folder_id IN (under_root!())`: SQLite builds an `IN` list again on every run of its statement
/// (the plan's `LIST SUBQUERY`), so each run would read every folder of the root, and the pairing, which runs its page
/// query twice a page, would cost pages × folders (`docs/plans/FAST_FIRST_IMPORT_PLAN.md`, Results). `CROSS JOIN` keeps
/// the folder after the link in the loop order. The statement selects `lf.path_key` where it needs the folder's key.
macro_rules! link_folder_under_root {
    () => {
        "CROSS JOIN folders lf ON lf.id = l.folder_id AND lf.path_key >= ?1 AND (?2 IS NULL OR lf.path_key < ?2)"
    };
}

/// No thumbnail failure is recorded for the `files` alias `$file` at its current size, mtime and turns: the Thumbs
/// pass does not list such a file again until it changes or Retry clears its row. Inside a `WHERE`. This is the one
/// predicate of that rule: the thumbnail pass's work (`Catalog::thumb_candidates`) and the other passes' lists use it.
macro_rules! thumbs_not_failed {
    ($file:literal) => {
        concat!(
            "NOT EXISTS (SELECT 1 FROM file_failures x WHERE x.file_id = ",
            $file,
            ".id AND x.pass = '",
            pg_model::pass_thumbs!(),
            "' AND x.retry = 0 AND x.size = ",
            $file,
            ".size AND x.mtime = ",
            $file,
            ".mtime AND x.rotation = ",
            $file,
            ".turns)"
        )
    };
}

/// The data a row can hold that a pairing would lose: a rotation, a rating, the file's own rating, a verdict, a fix
/// mark, an analysis or a queued write. Inside a statement over `files`. A verdict and a fix mark are the user's, so a
/// pairing keeps the row they are on.
macro_rules! has_children {
    () => {
        "(files.turns <> 0 OR EXISTS (SELECT 1 FROM ratings WHERE file_id = files.id)
          OR EXISTS (SELECT 1 FROM file_ratings WHERE file_id = files.id)
          OR EXISTS (SELECT 1 FROM verdicts WHERE file_id = files.id)
          OR EXISTS (SELECT 1 FROM fixes WHERE file_id = files.id)
          OR EXISTS (SELECT 1 FROM analysis WHERE file_id = files.id)
          OR EXISTS (SELECT 1 FROM file_writes WHERE file_id = files.id))"
    };
}

/// What a `WorkItem` is read from, with `f` the file and `l` its link (`file_link!`): the link's folder id and name,
/// which `work_list` makes its path from.
macro_rules! work_columns {
    () => {
        "f.id, l.folder_id, l.name, f.size, f.mtime, f.turns, f.kind, f.content_gen"
    };
}

/// A `FolderRow`'s columns (`roots::folder_row_at`), with `l` the link and `f` its file.
macro_rules! folder_row_columns {
    () => {
        "l.id, f.id, f.unpaired, l.missing, l.name, l.ext, f.kind, l.size, l.mtime, l.mid, f.created"
    };
}

/// The join of a file's link (`file_link!`) as `l`, for the statements that read `work_columns!`.
macro_rules! work_link {
    () => {
        concat!(" JOIN links l ON l.id = ", file_link!("f"), " ")
    };
}

/// `Catalog::pending_import`'s query, with the volume and the record number for its order.
#[cfg(test)]
macro_rules! pending_files {
    () => {
        // `missing = 0 AND pending = 1` written out: the index's condition, and the index named (with no statistics the
        // planner would take `files_present_order`, a scan of every present file, for an empty import).
        concat!(
            "SELECT ",
            work_columns!(),
            ", f.volume AS volume, f.file_ref & 0xFFFFFFFFFFFF AS record
             FROM files f INDEXED BY files_to_import",
            work_link!(),
            "WHERE f.missing = 0 AND f.pending = 1"
        )
    };
}

/// No write of the app's into file `?1` (or, as `not_being_written!(files)`, the `files` row written) is in progress (`file_writes.temp`, set once the complete new content is
/// beside the file and the file is open for the copy, before the file is rewritten in place, and cleared in the
/// transaction that records the result; a copy that keeps failing keeps it): what was read from it is what the
/// catalog says, not a part-written file.
macro_rules! not_being_written {
    () => {
        "NOT EXISTS(SELECT 1 FROM file_writes WHERE file_id = ?1 AND temp IS NOT NULL)"
    };
    // The same rule for the `files` row a statement is writing (the scan's upsert, whose `?1` is the volume).
    (files) => {
        "NOT EXISTS(SELECT 1 FROM file_writes WHERE file_id = files.id AND temp IS NOT NULL)"
    };
    // The same rule for the file of the `links` row a statement is writing (the scan's link writes).
    (links) => {
        "NOT EXISTS(SELECT 1 FROM file_writes WHERE file_id = links.file_id AND temp IS NOT NULL)"
    };
}

/// The link a file is read and written through, as a scalar subquery on the `files` alias `$f`: its first present link
/// by id, else its first missing one (`links_file` serves it). A file reads and writes through any present link; this is
/// the one every reader takes, so they agree.
macro_rules! file_link {
    ($f:literal) => {
        concat!("(SELECT id FROM links WHERE file_id = ", $f, ".id ORDER BY missing, id LIMIT 1)")
    };
}

/// A file is present and not pending: the rule its owed work (pairs, hashes, placeholders) waits on. `$alias` is the
/// file's table alias in the statement.
macro_rules! present_ready {
    ($alias:ident) => {
        concat!(stringify!($alias), ".missing = 0 AND ", stringify!($alias), ".pending = 0")
    };
}

/// The row of `files` that the walk has not seen: `files.id` is not in its set (`temp.scan_seen`). A correlated lookup of
/// the set's key: a `NOT IN` over the set would be materialised again for each statement a batch runs.
macro_rules! not_seen {
    () => {
        "NOT EXISTS (SELECT 1 FROM temp.scan_seen s WHERE s.id = files.id)"
    };
    // The row of `links` the walk has not seen (`temp.scan_seen_links`).
    (links) => {
        "NOT EXISTS (SELECT 1 FROM temp.scan_seen_links s WHERE s.id = links.id)"
    };
}

/// The most Events (keyless notices) the inbox keeps: past it, the `notices_uid` trigger deletes the oldest, read ones
/// first, at each insert. One source for the trigger's text and `inbox::KEPT_EVENTS`.
macro_rules! kept_events {
    () => {
        1000
    };
}

/// The ledger's rows the inbox shows: those of files that are present, and for the import also not pending
/// (`file_failures.hidden`, kept by `file_failures_hidden`). Written out as the literal the partial index
/// `file_failures_live` is made with, since SQLite uses a partial index only when the query repeats its condition.
macro_rules! live_failures {
    () => {
        "hidden = 0"
    };
}
