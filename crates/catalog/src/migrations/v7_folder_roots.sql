-- Version 6 to 7: each folder's library root is stored, so counting a new link into the lane totals climbs no tree.
--
-- Versions 5 and 6 found a folder's root by `folder_roots`, a view that walked up the tree at every read. The trigger of a
-- new link (`scope_links_inserted`) read it at least twice, which made a first import less than half as fast (1 million
-- files: 40,000 files a second before version 5, 14,500 after it).
--
-- 1. `folder_roots` is a table of the same name and columns, so what reads the view reads the table. It holds the folders
--    that are a root or under one: a folder with no row has no root, which `(SELECT root FROM folder_roots WHERE folder_id = x)`
--    and a join give as before. Roots never nest; where they did, a folder's root is the nearest, as the view had it.
--
--    Its triggers keep it exact at every statement, in the middle of a folder's move or merge too: a row depends on `folders`
--    and `roots` alone, and each change of either makes the rows of the subtree it is about again. A folder that is deleted
--    takes its row along (the foreign key). `root_sets` is not theirs: the files' sets follow a move or a change of roots
--    by `root_sets::across_a_move` and `root_sets::remap`, as before.
--
-- 2. A file's first present link has a trigger of its own, `scope_links_first`. Such a file is in no set yet, so nothing
--    leaves a row, and its new set is the one root. `scope_links_inserted` keeps the links after it, unchanged.
DROP VIEW folder_roots;

CREATE TABLE folder_roots(
    folder_id INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE ON UPDATE CASCADE,
    root      INTEGER NOT NULL
);

INSERT INTO folder_roots(folder_id, root)
SELECT id, root FROM (
    WITH RECURSIVE sub(id, root) AS (
        SELECT folder_id, id FROM roots
        UNION
        SELECT c.id, sub.root FROM sub JOIN folders c ON c.parent_id = sub.id
        WHERE NOT EXISTS (SELECT 1 FROM roots r WHERE r.folder_id = c.id))
    SELECT id, root FROM sub);

-- A new folder is under its parent's root. (One that is a root itself becomes it with its row of `roots`, after this.)
CREATE TRIGGER folder_roots_folder_added AFTER INSERT ON folders BEGIN
    INSERT INTO folder_roots(folder_id, root) SELECT new.id, root FROM folder_roots WHERE folder_id = new.parent_id;
END;

-- The triggers below make the rows of one subtree again: all of them go, and those with a root come back. The subtree's top
-- has its own root or its parent's, and each folder below it its own or that of the folder above it.
CREATE TRIGGER folder_roots_folder_moved AFTER UPDATE OF id, parent_id ON folders
WHEN old.id IS NOT new.id OR old.parent_id IS NOT new.parent_id
BEGIN
    DELETE FROM folder_roots WHERE folder_id IN (
        WITH RECURSIVE sub(id) AS (
            SELECT new.id UNION SELECT c.id FROM sub JOIN folders c ON c.parent_id = sub.id)
        SELECT id FROM sub);
    INSERT INTO folder_roots(folder_id, root)
    SELECT id, root FROM (
        WITH RECURSIVE sub(id, root) AS (
            SELECT new.id, coalesce((SELECT r.id FROM roots r WHERE r.folder_id = new.id),
                                    (SELECT p.root FROM folder_roots p WHERE p.folder_id = new.parent_id))
            UNION
            SELECT c.id, coalesce((SELECT r.id FROM roots r WHERE r.folder_id = c.id), sub.root)
            FROM sub JOIN folders c ON c.parent_id = sub.id)
        SELECT id, root FROM sub WHERE root IS NOT NULL);
END;

CREATE TRIGGER folder_roots_root_added AFTER INSERT ON roots BEGIN
    DELETE FROM folder_roots WHERE folder_id IN (
        WITH RECURSIVE sub(id) AS (
            SELECT new.folder_id UNION SELECT c.id FROM sub JOIN folders c ON c.parent_id = sub.id)
        SELECT id FROM sub);
    INSERT INTO folder_roots(folder_id, root)
    SELECT id, root FROM (
        WITH RECURSIVE sub(id, root) AS (
            SELECT new.folder_id, new.id
            UNION
            SELECT c.id, coalesce((SELECT r.id FROM roots r WHERE r.folder_id = c.id), sub.root)
            FROM sub JOIN folders c ON c.parent_id = sub.id)
        SELECT id, root FROM sub);
END;

CREATE TRIGGER folder_roots_root_removed AFTER DELETE ON roots BEGIN
    DELETE FROM folder_roots WHERE folder_id IN (
        WITH RECURSIVE sub(id) AS (
            SELECT old.folder_id UNION SELECT c.id FROM sub JOIN folders c ON c.parent_id = sub.id)
        SELECT id FROM sub);
    INSERT INTO folder_roots(folder_id, root)
    SELECT id, root FROM (
        WITH RECURSIVE sub(id, root) AS (
            SELECT f.id, (SELECT p.root FROM folder_roots p WHERE p.folder_id = f.parent_id)
            FROM folders f WHERE f.id = old.folder_id
            UNION
            SELECT c.id, coalesce((SELECT r.id FROM roots r WHERE r.folder_id = c.id), sub.root)
            FROM sub JOIN folders c ON c.parent_id = sub.id)
        SELECT id, root FROM sub WHERE root IS NOT NULL);
END;

-- A root that takes another folder (a merge re-points it): it leaves the one, then comes to the other.
CREATE TRIGGER folder_roots_root_moved AFTER UPDATE OF id, folder_id ON roots
WHEN old.id IS NOT new.id OR old.folder_id IS NOT new.folder_id
BEGIN
    DELETE FROM folder_roots WHERE folder_id IN (
        WITH RECURSIVE sub(id) AS (
            SELECT old.folder_id UNION SELECT new.folder_id
            UNION SELECT c.id FROM sub JOIN folders c ON c.parent_id = sub.id)
        SELECT id FROM sub);
    INSERT INTO folder_roots(folder_id, root)
    SELECT id, root FROM (
        WITH RECURSIVE sub(id, root) AS (
            SELECT f.id, (SELECT p.root FROM folder_roots p WHERE p.folder_id = f.parent_id)
            FROM folders f WHERE f.id = old.folder_id AND f.id IS NOT new.folder_id
            UNION
            SELECT c.id, coalesce((SELECT r.id FROM roots r WHERE r.folder_id = c.id), sub.root)
            FROM sub JOIN folders c ON c.parent_id = sub.id)
        SELECT id, root FROM sub WHERE root IS NOT NULL);
    INSERT OR REPLACE INTO folder_roots(folder_id, root)
    SELECT id, root FROM (
        WITH RECURSIVE sub(id, root) AS (
            SELECT new.folder_id, new.id
            UNION
            SELECT c.id, coalesce((SELECT r.id FROM roots r WHERE r.folder_id = c.id), sub.root)
            FROM sub JOIN folders c ON c.parent_id = sub.id)
        SELECT id, root FROM sub);
END;

DROP TRIGGER scope_links_inserted;

CREATE TRIGGER scope_links_first BEFORE INSERT ON links
WHEN new.missing = 0 AND NOT EXISTS (SELECT 1 FROM links WHERE file_id = new.file_id AND missing = 0)
BEGIN
    INSERT INTO root_sets(roots, present, pending, borders_due, marks, marks_run, borders_marks, borders_marks_run)
    SELECT CAST(fr.root AS TEXT),
        1, s.p, s.be,
        (s.p AND s.u IS NOT NULL), coalesce(s.u, 0) * (s.p AND s.u IS NOT NULL),
        (s.be AND s.bu IS NOT NULL), coalesce(s.bu, 0) * (s.be AND s.bu IS NOT NULL)
    FROM folder_roots fr CROSS JOIN scope_state s
    WHERE fr.folder_id = new.folder_id AND s.file_id = new.file_id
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

CREATE TRIGGER scope_links_inserted BEFORE INSERT ON links
WHEN new.missing = 0
    AND EXISTS (SELECT 1 FROM links WHERE file_id = new.file_id AND missing = 0)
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
