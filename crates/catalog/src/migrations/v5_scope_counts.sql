-- Version 4 to 5: the lane totals' counts, kept by triggers (docs/plans/LANE_TOTALS_PLAN.md, D11, D12, D15, D17 to D21, D-L27).
--
-- Three new columns on `files` are the unreadable marks of the passes (D11, D15, D21): each is the run number (`meta.run`)
-- the mark was made in, and a mark counts only in that run. D20: a change of a file's content clears its marks
-- (`scope_files_clear_marks`); a run start clears nothing.
--
-- `root_sets` holds one row per distinct set of roots that a file's present links reach (D17). A file is counted once
-- in each set it reaches, so a lane's total is the sum of the rows whose set contains one of the lane's roots (D18). The
-- key `roots` is the set's root ids, ascending and comma-separated (`2,9,10`); NULL is no set (no present link under a
-- root), and such a file is in no row. `present` counts the files of the set, `pending` the pending ones, `borders_due` the
-- files whose borders are due and whose thumbnail did not fail (D19: the list's predicate, `thumbs_not_failed!`), and the
-- marks: `marks` counts the pending files whose mark is `marks_run`, and `borders_marks` the borders-due files whose mark
-- is `borders_marks_run`. A count of an earlier run is ignored when it is read (a reader takes `marks` only when
-- `marks_run` is `meta.run`), so a new run needs no reset write (D11).
--
-- The contribution of a file to its set is a function of the file's state (pending, borders_due, the marks, the thumbnail
-- failure) and of its set. Every trigger moves a file's contribution in two steps, the state and the set before the
-- change out and the state and the set after it in, so the sums agree whatever order nested triggers run in. A BEFORE
-- trigger reads the row before it changes, and an AFTER trigger the row after.
--
-- Root membership changes are not in these triggers: `root_sets::remap` rewrites the keys in the same transaction as the
-- roots change (a removal, or an add that replaces roots), after the roots row has changed. The backfill that fills
-- `root_sets` from the rows is `root_sets::backfill`, a Rust step of this migration, and the rebuild's derive calls the
-- same function.

ALTER TABLE files ADD COLUMN unreadable_run INTEGER;
ALTER TABLE files ADD COLUMN borders_unreadable_run INTEGER;
ALTER TABLE files ADD COLUMN hashes_unreadable_run INTEGER;
INSERT INTO meta(key, value) VALUES ('run', 0);

-- The disks whose lanes the user paused (D-L27). A disk is the text the platform crate names it by, stored as given.
CREATE TABLE paused_disks(disk TEXT PRIMARY KEY) WITHOUT ROWID;

-- The root of each folder: the nearest folder on its walk up, itself first, that is a root's folder. Roots never nest,
-- so at most one. Derived from the tree and `roots`; nothing stores it.
CREATE VIEW folder_roots AS
SELECT f.id AS folder_id,
    (WITH RECURSIVE up(id) AS (
        SELECT f.id
        UNION ALL
        SELECT p.parent_id FROM up JOIN folders p ON p.id = up.id WHERE p.parent_id IS NOT NULL)
     SELECT r.id FROM up JOIN roots r ON r.folder_id = up.id) AS root
FROM folders f;

-- A file's contribution, read from the row it is in: the BEFORE triggers of `files` see the row before its change, the
-- AFTER triggers the row after it. `be` is the borders count's predicate (the list's: pending 0, borders due, and no
-- thumbnail failure for the file's current size, mtime and rotation: the `thumbs_not_failed!` predicate, D19).
CREATE VIEW scope_state AS
SELECT f.id AS file_id,
    (f.pending = 1) AS p,
    (f.pending = 0 AND f.borders_due = 1 AND NOT EXISTS (
        SELECT 1 FROM file_failures x WHERE x.file_id = f.id AND x.pass = 'thumbs' AND x.retry = 0
            AND x.size = f.size AND x.mtime = f.mtime AND x.rotation = f.turns)) AS be,
    f.unreadable_run AS u,
    f.borders_unreadable_run AS bu
FROM files f;

CREATE TABLE root_sets(
    roots             TEXT PRIMARY KEY,
    present           INTEGER NOT NULL DEFAULT 0,
    pending           INTEGER NOT NULL DEFAULT 0,
    borders_due       INTEGER NOT NULL DEFAULT 0,
    marks             INTEGER NOT NULL DEFAULT 0,
    marks_run         INTEGER NOT NULL DEFAULT 0,
    borders_marks     INTEGER NOT NULL DEFAULT 0,
    borders_marks_run INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

-- A link's presence: the link's file gains or loses the set of its present links (BEFORE, so the file's state is the state
-- before this write; the file's own triggers, which run after the row is written, move the rest, see the header).
-- `SETOF(f, x)` is the set of file f's present links' roots, not counting link x; `SETOF+(f, x, r)` adds root r.
-- Inline, since a trigger cannot call a function:
--   SETOF(f, x):   (SELECT group_concat(root, ',') FROM (SELECT root FROM (SELECT DISTINCT fr.root AS root
--                    FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
--                    WHERE l.file_id = f AND l.missing = 0 AND l.id <> x AND fr.root IS NOT NULL) ORDER BY root))
--   SETOF+(f, x, r): the same with `UNION SELECT r WHERE r IS NOT NULL` in the inner select.

CREATE TRIGGER scope_links_inserted BEFORE INSERT ON links
WHEN new.missing = 0
    AND (SELECT root FROM folder_roots WHERE folder_id = new.folder_id) IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM links o JOIN folder_roots ofr ON ofr.folder_id = o.folder_id
                    WHERE o.file_id = new.file_id AND o.missing = 0
                      AND ofr.root = (SELECT root FROM folder_roots WHERE folder_id = new.folder_id))
BEGIN
    UPDATE root_sets SET
        present = root_sets.present - 1,
        pending = root_sets.pending - s.p,
        borders_due = root_sets.borders_due - s.be,
        borders_marks = root_sets.borders_marks - (s.be AND s.bu IS root_sets.borders_marks_run),
        marks = root_sets.marks - (s.p AND s.u IS root_sets.marks_run)
    FROM scope_state s
    WHERE s.file_id = new.file_id
      AND root_sets.roots = (SELECT group_concat(root, ',') FROM (SELECT root FROM (
            SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = new.file_id AND l.missing = 0 AND fr.root IS NOT NULL) ORDER BY root));
    INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
    SELECT (SELECT group_concat(root, ',') FROM (SELECT root FROM (
                SELECT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = new.file_id AND l.missing = 0 AND fr.root IS NOT NULL
                UNION SELECT (SELECT root FROM folder_roots WHERE folder_id = new.folder_id)
                WHERE (SELECT root FROM folder_roots WHERE folder_id = new.folder_id) IS NOT NULL) ORDER BY root)),
        1, s.p, s.be,
        (s.p AND s.u IS NOT NULL), coalesce(s.u, 0) * (s.p AND s.u IS NOT NULL),
        (s.be AND s.bu IS NOT NULL), coalesce(s.bu, 0) * (s.be AND s.bu IS NOT NULL)
    FROM scope_state s
    WHERE s.file_id = new.file_id
    ON CONFLICT(roots) DO UPDATE SET
        present = root_sets.present + excluded.present,
        pending = root_sets.pending + excluded.pending,
        borders_due = root_sets.borders_due + excluded.borders_due,
        marks = CASE WHEN excluded.marks_run > root_sets.marks_run THEN excluded.marks
                     WHEN excluded.marks_run = root_sets.marks_run THEN root_sets.marks + excluded.marks
                     ELSE root_sets.marks END,
        marks_run = max(root_sets.marks_run, excluded.marks_run),
        borders_marks = CASE WHEN excluded.borders_marks_run > root_sets.borders_marks_run THEN excluded.borders_marks
                             WHEN excluded.borders_marks_run = root_sets.borders_marks_run
                                 THEN root_sets.borders_marks + excluded.borders_marks
                             ELSE root_sets.borders_marks END,
        borders_marks_run = max(root_sets.borders_marks_run, excluded.borders_marks_run);
END;

CREATE TRIGGER scope_links_deleted BEFORE DELETE ON links
WHEN old.missing = 0 AND EXISTS (SELECT 1 FROM files WHERE id = old.file_id)
    AND (SELECT root FROM folder_roots WHERE folder_id = old.folder_id) IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM links o JOIN folder_roots ofr ON ofr.folder_id = o.folder_id
                    WHERE o.file_id = old.file_id AND o.missing = 0 AND o.id <> old.id
                      AND ofr.root = (SELECT root FROM folder_roots WHERE folder_id = old.folder_id))
BEGIN
    UPDATE root_sets SET
        present = root_sets.present - 1,
        pending = root_sets.pending - s.p,
        borders_due = root_sets.borders_due - s.be,
        borders_marks = root_sets.borders_marks - (s.be AND s.bu IS root_sets.borders_marks_run),
        marks = root_sets.marks - (s.p AND s.u IS root_sets.marks_run)
    FROM scope_state s
    WHERE s.file_id = old.file_id
      AND root_sets.roots = (SELECT group_concat(root, ',') FROM (SELECT root FROM (
            SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.file_id AND l.missing = 0 AND fr.root IS NOT NULL) ORDER BY root));
    INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
    SELECT (SELECT group_concat(root, ',') FROM (SELECT root FROM (
                SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = old.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root IS NOT NULL) ORDER BY root)),
        1, s.p, s.be,
        (s.p AND s.u IS NOT NULL), coalesce(s.u, 0) * (s.p AND s.u IS NOT NULL),
        (s.be AND s.bu IS NOT NULL), coalesce(s.bu, 0) * (s.be AND s.bu IS NOT NULL)
    FROM scope_state s
    WHERE s.file_id = old.file_id
      AND (SELECT group_concat(root, ',') FROM (SELECT root FROM (
                SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = old.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root IS NOT NULL) ORDER BY root)) IS NOT NULL
    ON CONFLICT(roots) DO UPDATE SET
        present = root_sets.present + excluded.present,
        pending = root_sets.pending + excluded.pending,
        borders_due = root_sets.borders_due + excluded.borders_due,
        marks = CASE WHEN excluded.marks_run > root_sets.marks_run THEN excluded.marks
                     WHEN excluded.marks_run = root_sets.marks_run THEN root_sets.marks + excluded.marks
                     ELSE root_sets.marks END,
        marks_run = max(root_sets.marks_run, excluded.marks_run),
        borders_marks = CASE WHEN excluded.borders_marks_run > root_sets.borders_marks_run THEN excluded.borders_marks
                             WHEN excluded.borders_marks_run = root_sets.borders_marks_run
                                 THEN root_sets.borders_marks + excluded.borders_marks
                             ELSE root_sets.borders_marks END,
        borders_marks_run = max(root_sets.borders_marks_run, excluded.borders_marks_run);
END;

-- A link's update (its presence, folder or file): the old link leaves its file's set (the link is excluded by id from
-- "the other links"), then the new one joins its file's set. Both steps read the file's state as it is before the update.
CREATE TRIGGER scope_links_moved BEFORE UPDATE OF missing, folder_id, file_id ON links
WHEN old.missing IS NOT new.missing OR old.folder_id IS NOT new.folder_id OR old.file_id IS NOT new.file_id
BEGIN
    -- The old link leaves: from SETOF(old file, -1) to SETOF(old file, old id).
    UPDATE root_sets SET
        present = root_sets.present - 1,
        pending = root_sets.pending - s.p,
        borders_due = root_sets.borders_due - s.be,
        borders_marks = root_sets.borders_marks - (s.be AND s.bu IS root_sets.borders_marks_run),
        marks = root_sets.marks - (s.p AND s.u IS root_sets.marks_run)
    FROM scope_state s
    WHERE s.file_id = old.file_id
      AND old.missing = 0 AND (SELECT root FROM folder_roots WHERE folder_id = old.folder_id) IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM links o JOIN folder_roots ofr ON ofr.folder_id = o.folder_id
                      WHERE o.file_id = old.file_id AND o.missing = 0 AND o.id <> old.id
                        AND ofr.root = (SELECT root FROM folder_roots WHERE folder_id = old.folder_id))
      AND root_sets.roots = (SELECT group_concat(root, ',') FROM (SELECT root FROM (
            SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.file_id AND l.missing = 0 AND fr.root IS NOT NULL) ORDER BY root));
    INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
    SELECT (SELECT group_concat(root, ',') FROM (SELECT root FROM (
                SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = old.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root IS NOT NULL) ORDER BY root)),
        1, s.p, s.be,
        (s.p AND s.u IS NOT NULL), coalesce(s.u, 0) * (s.p AND s.u IS NOT NULL),
        (s.be AND s.bu IS NOT NULL), coalesce(s.bu, 0) * (s.be AND s.bu IS NOT NULL)
    FROM scope_state s
    WHERE s.file_id = old.file_id
      AND old.missing = 0 AND (SELECT root FROM folder_roots WHERE folder_id = old.folder_id) IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM links o JOIN folder_roots ofr ON ofr.folder_id = o.folder_id
                      WHERE o.file_id = old.file_id AND o.missing = 0 AND o.id <> old.id
                        AND ofr.root = (SELECT root FROM folder_roots WHERE folder_id = old.folder_id))
      AND (SELECT group_concat(root, ',') FROM (SELECT root FROM (
                SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = old.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root IS NOT NULL) ORDER BY root)) IS NOT NULL
    ON CONFLICT(roots) DO UPDATE SET
        present = root_sets.present + excluded.present,
        pending = root_sets.pending + excluded.pending,
        borders_due = root_sets.borders_due + excluded.borders_due,
        marks = CASE WHEN excluded.marks_run > root_sets.marks_run THEN excluded.marks
                     WHEN excluded.marks_run = root_sets.marks_run THEN root_sets.marks + excluded.marks
                     ELSE root_sets.marks END,
        marks_run = max(root_sets.marks_run, excluded.marks_run),
        borders_marks = CASE WHEN excluded.borders_marks_run > root_sets.borders_marks_run THEN excluded.borders_marks
                             WHEN excluded.borders_marks_run = root_sets.borders_marks_run
                                 THEN root_sets.borders_marks + excluded.borders_marks
                             ELSE root_sets.borders_marks END,
        borders_marks_run = max(root_sets.borders_marks_run, excluded.borders_marks_run);

    -- The new link joins: from SETOF(new file, old id) to SETOF+(new file, old id, new root).
    UPDATE root_sets SET
        present = root_sets.present - 1,
        pending = root_sets.pending - s.p,
        borders_due = root_sets.borders_due - s.be,
        borders_marks = root_sets.borders_marks - (s.be AND s.bu IS root_sets.borders_marks_run),
        marks = root_sets.marks - (s.p AND s.u IS root_sets.marks_run)
    FROM scope_state s
    WHERE s.file_id = new.file_id
      AND new.missing = 0 AND (SELECT root FROM folder_roots WHERE folder_id = new.folder_id) IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM links o JOIN folder_roots ofr ON ofr.folder_id = o.folder_id
                      WHERE o.file_id = new.file_id AND o.missing = 0 AND o.id <> old.id
                        AND ofr.root = (SELECT root FROM folder_roots WHERE folder_id = new.folder_id))
      AND root_sets.roots = (SELECT group_concat(root, ',') FROM (SELECT root FROM (
            SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = new.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root IS NOT NULL) ORDER BY root));
    INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
    SELECT (SELECT group_concat(root, ',') FROM (SELECT root FROM (
                SELECT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = new.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root IS NOT NULL
                UNION SELECT (SELECT root FROM folder_roots WHERE folder_id = new.folder_id)
                WHERE (SELECT root FROM folder_roots WHERE folder_id = new.folder_id) IS NOT NULL) ORDER BY root)),
        1, s.p, s.be,
        (s.p AND s.u IS NOT NULL), coalesce(s.u, 0) * (s.p AND s.u IS NOT NULL),
        (s.be AND s.bu IS NOT NULL), coalesce(s.bu, 0) * (s.be AND s.bu IS NOT NULL)
    FROM scope_state s
    WHERE s.file_id = new.file_id
      AND new.missing = 0 AND (SELECT root FROM folder_roots WHERE folder_id = new.folder_id) IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM links o JOIN folder_roots ofr ON ofr.folder_id = o.folder_id
                      WHERE o.file_id = new.file_id AND o.missing = 0 AND o.id <> old.id
                        AND ofr.root = (SELECT root FROM folder_roots WHERE folder_id = new.folder_id))
    ON CONFLICT(roots) DO UPDATE SET
        present = root_sets.present + excluded.present,
        pending = root_sets.pending + excluded.pending,
        borders_due = root_sets.borders_due + excluded.borders_due,
        marks = CASE WHEN excluded.marks_run > root_sets.marks_run THEN excluded.marks
                     WHEN excluded.marks_run = root_sets.marks_run THEN root_sets.marks + excluded.marks
                     ELSE root_sets.marks END,
        marks_run = max(root_sets.marks_run, excluded.marks_run),
        borders_marks = CASE WHEN excluded.borders_marks_run > root_sets.borders_marks_run THEN excluded.borders_marks
                             WHEN excluded.borders_marks_run = root_sets.borders_marks_run
                                 THEN root_sets.borders_marks + excluded.borders_marks
                             ELSE root_sets.borders_marks END,
        borders_marks_run = max(root_sets.borders_marks_run, excluded.borders_marks_run);
END;

-- A file's state changes (BEFORE: its contribution leaves, at its set now). The set does not change with the state, so the
-- set is SETOF(file, none).
CREATE TRIGGER scope_files_before_change BEFORE UPDATE OF pending, borders_due, unreadable_run, borders_unreadable_run, size, mtime, turns ON files
WHEN old.pending IS NOT new.pending OR old.borders_due IS NOT new.borders_due
    OR old.unreadable_run IS NOT new.unreadable_run OR old.borders_unreadable_run IS NOT new.borders_unreadable_run
    OR old.size IS NOT new.size OR old.mtime IS NOT new.mtime OR old.turns IS NOT new.turns
BEGIN
    UPDATE root_sets SET
        present = root_sets.present - 1,
        pending = root_sets.pending - s.p,
        borders_due = root_sets.borders_due - s.be,
        borders_marks = root_sets.borders_marks - (s.be AND s.bu IS root_sets.borders_marks_run),
        marks = root_sets.marks - (s.p AND s.u IS root_sets.marks_run)
    FROM scope_state s
    WHERE s.file_id = old.id
      AND root_sets.roots = (SELECT group_concat(root, ',') FROM (SELECT root FROM (
            SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.id AND l.missing = 0 AND fr.root IS NOT NULL) ORDER BY root));
END;

CREATE TRIGGER scope_files_after_change AFTER UPDATE OF pending, borders_due, unreadable_run, borders_unreadable_run, size, mtime, turns ON files
WHEN old.pending IS NOT new.pending OR old.borders_due IS NOT new.borders_due
    OR old.unreadable_run IS NOT new.unreadable_run OR old.borders_unreadable_run IS NOT new.borders_unreadable_run
    OR old.size IS NOT new.size OR old.mtime IS NOT new.mtime OR old.turns IS NOT new.turns
BEGIN
    INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
    SELECT (SELECT group_concat(root, ',') FROM (SELECT root FROM (
                SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = new.id AND l.missing = 0 AND fr.root IS NOT NULL) ORDER BY root)),
        1, s.p, s.be,
        (s.p AND s.u IS NOT NULL), coalesce(s.u, 0) * (s.p AND s.u IS NOT NULL),
        (s.be AND s.bu IS NOT NULL), coalesce(s.bu, 0) * (s.be AND s.bu IS NOT NULL)
    FROM scope_state s
    WHERE s.file_id = new.id
      AND (SELECT group_concat(root, ',') FROM (SELECT root FROM (
                SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = new.id AND l.missing = 0 AND fr.root IS NOT NULL) ORDER BY root)) IS NOT NULL
    ON CONFLICT(roots) DO UPDATE SET
        present = root_sets.present + excluded.present,
        pending = root_sets.pending + excluded.pending,
        borders_due = root_sets.borders_due + excluded.borders_due,
        marks = CASE WHEN excluded.marks_run > root_sets.marks_run THEN excluded.marks
                     WHEN excluded.marks_run = root_sets.marks_run THEN root_sets.marks + excluded.marks
                     ELSE root_sets.marks END,
        marks_run = max(root_sets.marks_run, excluded.marks_run),
        borders_marks = CASE WHEN excluded.borders_marks_run > root_sets.borders_marks_run THEN excluded.borders_marks
                             WHEN excluded.borders_marks_run = root_sets.borders_marks_run
                                 THEN root_sets.borders_marks + excluded.borders_marks
                             ELSE root_sets.borders_marks END,
        borders_marks_run = max(root_sets.borders_marks_run, excluded.borders_marks_run);
END;

-- A file's delete (BEFORE, so its links and its thumbnail row are still there). The cascade that removes the links
-- runs after the row is gone, and `scope_links_deleted` skips them.
CREATE TRIGGER scope_files_deleted BEFORE DELETE ON files
BEGIN
    UPDATE root_sets SET
        present = root_sets.present - 1,
        pending = root_sets.pending - s.p,
        borders_due = root_sets.borders_due - s.be,
        borders_marks = root_sets.borders_marks - (s.be AND s.bu IS root_sets.borders_marks_run),
        marks = root_sets.marks - (s.p AND s.u IS root_sets.marks_run)
    FROM scope_state s
    WHERE s.file_id = old.id
      AND root_sets.roots = (SELECT group_concat(root, ',') FROM (SELECT root FROM (
            SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.id AND l.missing = 0 AND fr.root IS NOT NULL) ORDER BY root));
END;

-- D20: a change of the file's content clears its marks. This is a BEFORE trigger whose nested update of the marks runs its
-- own pair (`scope_files_before_change` subtracts the marked contribution, `scope_files_after_change` adds it back with no
-- mark), before the outer change's BEFORE trigger subtracts the contribution. That order is required: SQLite fires BEFORE
-- triggers of one event in REVERSE creation order, so this trigger is created after `scope_files_before_change` (the file
-- order above) and fires first. If it fired second, the contribution would be subtracted twice. A run start clears nothing.
CREATE TRIGGER scope_files_clear_marks BEFORE UPDATE OF size, mtime, turns, kind, content_gen ON files
WHEN (old.size IS NOT new.size OR old.mtime IS NOT new.mtime OR old.turns IS NOT new.turns
      OR old.kind IS NOT new.kind OR old.content_gen IS NOT new.content_gen)
    AND (old.unreadable_run IS NOT NULL OR old.borders_unreadable_run IS NOT NULL OR old.hashes_unreadable_run IS NOT NULL)
BEGIN
    UPDATE files SET unreadable_run = NULL, borders_unreadable_run = NULL, hashes_unreadable_run = NULL WHERE id = old.id;
END;

-- The thumbnail failure rows (D19): a row that makes a due file's thumbnail failed takes the file out of the borders count
-- of its set, and a row that goes puts it back. The file's state is the current row's, and the row is the old or new one.
CREATE TRIGGER scope_thumbs_inserted AFTER INSERT ON file_failures WHEN new.pass = 'thumbs' AND new.retry = 0
BEGIN
    UPDATE root_sets SET
        borders_due = root_sets.borders_due - 1,
        borders_marks = root_sets.borders_marks - (f.borders_unreadable_run IS NOT NULL AND f.borders_unreadable_run IS root_sets.borders_marks_run)
    FROM files f
    WHERE f.id = new.file_id AND f.pending = 0 AND f.borders_due = 1
      AND f.size = new.size AND f.mtime = new.mtime AND f.turns = new.rotation
      AND root_sets.roots = (SELECT group_concat(root, ',') FROM (SELECT root FROM (
            SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = new.file_id AND l.missing = 0 AND fr.root IS NOT NULL) ORDER BY root));
END;

CREATE TRIGGER scope_thumbs_deleted AFTER DELETE ON file_failures WHEN old.pass = 'thumbs' AND old.retry = 0
BEGIN
    UPDATE root_sets SET
        borders_due = root_sets.borders_due + 1,
        borders_marks = root_sets.borders_marks + (f.borders_unreadable_run IS NOT NULL AND f.borders_unreadable_run IS root_sets.borders_marks_run)
    FROM files f
    WHERE f.id = old.file_id AND f.pending = 0 AND f.borders_due = 1
      AND f.size = old.size AND f.mtime = old.mtime AND f.turns = old.rotation
      AND root_sets.roots = (SELECT group_concat(root, ',') FROM (SELECT root FROM (
            SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.file_id AND l.missing = 0 AND fr.root IS NOT NULL) ORDER BY root));
END;

-- An update of a thumbnail row: its old row leaves, its new row comes (each as above, for its own file).
CREATE TRIGGER scope_thumbs_updated AFTER UPDATE ON file_failures
WHEN (old.pass = 'thumbs' AND old.retry = 0 OR new.pass = 'thumbs' AND new.retry = 0)
    AND (old.pass IS NOT new.pass OR old.retry IS NOT new.retry OR old.size IS NOT new.size
         OR old.mtime IS NOT new.mtime OR old.rotation IS NOT new.rotation OR old.file_id IS NOT new.file_id)
BEGIN
    UPDATE root_sets SET
        borders_due = root_sets.borders_due + 1,
        borders_marks = root_sets.borders_marks + (f.borders_unreadable_run IS NOT NULL AND f.borders_unreadable_run IS root_sets.borders_marks_run)
    FROM files f
    WHERE old.pass = 'thumbs' AND old.retry = 0
      AND f.id = old.file_id AND f.pending = 0 AND f.borders_due = 1
      AND f.size = old.size AND f.mtime = old.mtime AND f.turns = old.rotation
      AND root_sets.roots = (SELECT group_concat(root, ',') FROM (SELECT root FROM (
            SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.file_id AND l.missing = 0 AND fr.root IS NOT NULL) ORDER BY root));
    UPDATE root_sets SET
        borders_due = root_sets.borders_due - 1,
        borders_marks = root_sets.borders_marks - (f.borders_unreadable_run IS NOT NULL AND f.borders_unreadable_run IS root_sets.borders_marks_run)
    FROM files f
    WHERE new.pass = 'thumbs' AND new.retry = 0
      AND f.id = new.file_id AND f.pending = 0 AND f.borders_due = 1
      AND f.size = new.size AND f.mtime = new.mtime AND f.turns = new.rotation
      AND root_sets.roots = (SELECT group_concat(root, ',') FROM (SELECT root FROM (
            SELECT DISTINCT fr.root AS root FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = new.file_id AND l.missing = 0 AND fr.root IS NOT NULL) ORDER BY root));
END;

