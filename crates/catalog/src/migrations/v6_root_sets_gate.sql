-- Version 5 to 6: the lane totals are counted after the catalog opens, and their keys are in one order (STARTUP_PLAN 2.1).
--
-- 1. The gate. Version 5 counted every file into `root_sets` before the catalog opened, under the exclusive hold, so its
--    triggers never met a file that was not counted yet. Now the Upgrade's last step counts them in batches while the
--    catalog is in use (`root_sets::fill`), and the triggers leave the files it has not reached alone.
--
--    `meta.upgrade_root_sets` is both the step's progress and the gate: the files with an id below it are counted and kept
--    by the triggers, and the others are counted when the step reaches them. 2^62 (`counts::IDLE`) is "all counted": above
--    every file id, so the files made later are counted by the triggers as they are made. A batch counts its files and moves
--    the key in one write transaction, so every other writer sees each file as either counted or not.
--
-- 2. The order of a key. A set's key is its root ids in ascending order, and version 5's triggers built it by a scan of `roots`
--    that was taken to be in id order. It was not: SQLite scans the index of `roots.folder_id`, which is narrower, so the
--    ids came in the order of the roots' folders. Where the two orders differ, a trigger wrote `2,1` where the count and a root
--    change (`root_sets::remap`) write `1,2`, and the files in both roots were taken out of one row and added to another.
--    `NOT INDEXED` makes the scan one of the table, which is in id order.
--
-- So no count of version 5 can be trusted to be exact, and the files are counted again. (Its keys step merged folders without
-- following their files' sets, too.) A catalog with no file owes nothing.
DELETE FROM root_sets;
INSERT INTO meta(key, value) VALUES ('upgrade_root_sets',
    CASE WHEN EXISTS (SELECT 1 FROM files) THEN 0 ELSE 4611686018427387904 END);
DELETE FROM meta WHERE key IN ('root_sets_owed', 'root_sets_after', 'root_sets_done');

-- A file's contribution, counted or not: what the count itself reads. Version 5's `scope_state`, under another name.
CREATE VIEW file_scope_state AS
SELECT f.id AS file_id,
    (f.pending = 1) AS p,
    (f.pending = 0 AND f.borders_due = 1 AND NOT EXISTS (
        SELECT 1 FROM file_failures x WHERE x.file_id = f.id AND x.pass = 'thumbs' AND x.retry = 0
            AND x.size = f.size AND x.mtime = f.mtime AND x.rotation = f.turns)) AS be,
    f.unreadable_run AS u,
    f.borders_unreadable_run AS bu
FROM files f;

-- The same, of the counted files only: what the link and file triggers read, so each does nothing for a file at or past the
-- gate. The triggers of the thumbnail failures read `files` directly, and hold the gate themselves.
DROP VIEW scope_state;
CREATE VIEW scope_state AS
SELECT file_id, p, be, u, bu FROM file_scope_state
WHERE file_id < (SELECT value FROM meta WHERE key = 'upgrade_root_sets');

-- The triggers of version 5 (its comments say what each does and why), made again in its order with the pinned scan. The
-- order matters: SQLite fires the BEFORE triggers of one event in reverse creation order, and `scope_files_clear_marks` must
-- fire before `scope_files_before_change`.
DROP TRIGGER scope_links_inserted;
DROP TRIGGER scope_links_deleted;
DROP TRIGGER scope_links_moved;
DROP TRIGGER scope_files_before_change;
DROP TRIGGER scope_files_after_change;
DROP TRIGGER scope_files_deleted;
DROP TRIGGER scope_files_clear_marks;
DROP TRIGGER scope_thumbs_inserted;
DROP TRIGGER scope_thumbs_deleted;
DROP TRIGGER scope_thumbs_updated;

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
      AND root_sets.roots = (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
            SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = new.file_id AND l.missing = 0 AND fr.root = r.id));
    INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
    SELECT (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED
            WHERE r.id = (SELECT root FROM folder_roots WHERE folder_id = new.folder_id)
               OR EXISTS (SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                          WHERE l.file_id = new.file_id AND l.missing = 0 AND fr.root = r.id)),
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
      AND root_sets.roots = (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
            SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.file_id AND l.missing = 0 AND fr.root = r.id));
    INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
    SELECT (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
                SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = old.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root = r.id)),
        1, s.p, s.be,
        (s.p AND s.u IS NOT NULL), coalesce(s.u, 0) * (s.p AND s.u IS NOT NULL),
        (s.be AND s.bu IS NOT NULL), coalesce(s.bu, 0) * (s.be AND s.bu IS NOT NULL)
    FROM scope_state s
    WHERE s.file_id = old.file_id
      AND (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
                SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = old.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root = r.id)) IS NOT NULL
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

CREATE TRIGGER scope_links_moved BEFORE UPDATE OF missing, folder_id, file_id ON links
WHEN old.missing IS NOT new.missing OR old.folder_id IS NOT new.folder_id OR old.file_id IS NOT new.file_id
BEGIN
    -- The old link leaves its file's set.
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
      AND root_sets.roots = (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
            SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.file_id AND l.missing = 0 AND fr.root = r.id));
    INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
    SELECT (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
                SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = old.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root = r.id)),
        1, s.p, s.be,
        (s.p AND s.u IS NOT NULL), coalesce(s.u, 0) * (s.p AND s.u IS NOT NULL),
        (s.be AND s.bu IS NOT NULL), coalesce(s.bu, 0) * (s.be AND s.bu IS NOT NULL)
    FROM scope_state s
    WHERE s.file_id = old.file_id
      AND old.missing = 0 AND (SELECT root FROM folder_roots WHERE folder_id = old.folder_id) IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM links o JOIN folder_roots ofr ON ofr.folder_id = o.folder_id
                      WHERE o.file_id = old.file_id AND o.missing = 0 AND o.id <> old.id
                        AND ofr.root = (SELECT root FROM folder_roots WHERE folder_id = old.folder_id))
      AND (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
                SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = old.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root = r.id)) IS NOT NULL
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

    -- The new link joins its file's set.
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
      AND root_sets.roots = (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
            SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = new.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root = r.id));
    INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
    SELECT (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED
            WHERE r.id = (SELECT root FROM folder_roots WHERE folder_id = new.folder_id)
               OR EXISTS (SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                          WHERE l.file_id = new.file_id AND l.missing = 0 AND l.id <> old.id AND fr.root = r.id)),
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
      AND root_sets.roots = (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
            SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.id AND l.missing = 0 AND fr.root = r.id));
END;

CREATE TRIGGER scope_files_after_change AFTER UPDATE OF pending, borders_due, unreadable_run, borders_unreadable_run, size, mtime, turns ON files
WHEN old.pending IS NOT new.pending OR old.borders_due IS NOT new.borders_due
    OR old.unreadable_run IS NOT new.unreadable_run OR old.borders_unreadable_run IS NOT new.borders_unreadable_run
    OR old.size IS NOT new.size OR old.mtime IS NOT new.mtime OR old.turns IS NOT new.turns
BEGIN
    INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
    SELECT (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
                SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = new.id AND l.missing = 0 AND fr.root = r.id)),
        1, s.p, s.be,
        (s.p AND s.u IS NOT NULL), coalesce(s.u, 0) * (s.p AND s.u IS NOT NULL),
        (s.be AND s.bu IS NOT NULL), coalesce(s.bu, 0) * (s.be AND s.bu IS NOT NULL)
    FROM scope_state s
    WHERE s.file_id = new.id
      AND (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
                SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
                WHERE l.file_id = new.id AND l.missing = 0 AND fr.root = r.id)) IS NOT NULL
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
      AND root_sets.roots = (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
            SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.id AND l.missing = 0 AND fr.root = r.id));
END;

CREATE TRIGGER scope_files_clear_marks BEFORE UPDATE OF size, mtime, turns, kind, content_gen ON files
WHEN (old.size IS NOT new.size OR old.mtime IS NOT new.mtime OR old.turns IS NOT new.turns
      OR old.kind IS NOT new.kind OR old.content_gen IS NOT new.content_gen)
    AND (old.unreadable_run IS NOT NULL OR old.borders_unreadable_run IS NOT NULL OR old.hashes_unreadable_run IS NOT NULL)
BEGIN
    UPDATE files SET unreadable_run = NULL, borders_unreadable_run = NULL, hashes_unreadable_run = NULL WHERE id = old.id;
END;

CREATE TRIGGER scope_thumbs_inserted AFTER INSERT ON file_failures WHEN new.pass = 'thumbs' AND new.retry = 0
BEGIN
    UPDATE root_sets SET
        borders_due = root_sets.borders_due - 1,
        borders_marks = root_sets.borders_marks - (f.borders_unreadable_run IS NOT NULL AND f.borders_unreadable_run IS root_sets.borders_marks_run)
    FROM files f
    WHERE f.id = new.file_id AND f.id < (SELECT value FROM meta WHERE key = 'upgrade_root_sets')
      AND f.pending = 0 AND f.borders_due = 1
      AND f.size = new.size AND f.mtime = new.mtime AND f.turns = new.rotation
      AND root_sets.roots = (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
            SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = new.file_id AND l.missing = 0 AND fr.root = r.id));
END;

CREATE TRIGGER scope_thumbs_deleted AFTER DELETE ON file_failures WHEN old.pass = 'thumbs' AND old.retry = 0
BEGIN
    UPDATE root_sets SET
        borders_due = root_sets.borders_due + 1,
        borders_marks = root_sets.borders_marks + (f.borders_unreadable_run IS NOT NULL AND f.borders_unreadable_run IS root_sets.borders_marks_run)
    FROM files f
    WHERE f.id = old.file_id AND f.id < (SELECT value FROM meta WHERE key = 'upgrade_root_sets')
      AND f.pending = 0 AND f.borders_due = 1
      AND f.size = old.size AND f.mtime = old.mtime AND f.turns = old.rotation
      AND root_sets.roots = (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
            SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.file_id AND l.missing = 0 AND fr.root = r.id));
END;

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
      AND f.id = old.file_id AND f.id < (SELECT value FROM meta WHERE key = 'upgrade_root_sets')
      AND f.pending = 0 AND f.borders_due = 1
      AND f.size = old.size AND f.mtime = old.mtime AND f.turns = old.rotation
      AND root_sets.roots = (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
            SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = old.file_id AND l.missing = 0 AND fr.root = r.id));
    UPDATE root_sets SET
        borders_due = root_sets.borders_due - 1,
        borders_marks = root_sets.borders_marks - (f.borders_unreadable_run IS NOT NULL AND f.borders_unreadable_run IS root_sets.borders_marks_run)
    FROM files f
    WHERE new.pass = 'thumbs' AND new.retry = 0
      AND f.id = new.file_id AND f.id < (SELECT value FROM meta WHERE key = 'upgrade_root_sets')
      AND f.pending = 0 AND f.borders_due = 1
      AND f.size = new.size AND f.mtime = new.mtime AND f.turns = new.rotation
      AND root_sets.roots = (SELECT group_concat(r.id, ',') FROM roots r NOT INDEXED WHERE EXISTS (
            SELECT 1 FROM links l JOIN folder_roots fr ON fr.folder_id = l.folder_id
            WHERE l.file_id = new.file_id AND l.missing = 0 AND fr.root = r.id));
END;
