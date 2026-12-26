-- Version 3 to 4: the triggers that keep a file's values from its links, and those that unpark its queued writes, cost
-- the same per row whatever the file's links (T in `docs/reference/FIRST_IMPORT.md`). Their rules are unchanged; no row
-- changes.
--
-- A file's (size, mtime) is that of its present link with the greatest (mtime, size). It was read as
-- `ORDER BY mtime DESC, size DESC LIMIT 1`, which `links_file (file_id, missing)` can't give in order, so each read sorted
-- in a temporary B-tree, two of them for each link a walk inserts (a first import's largest single cost, 6.3 µs a link).
-- It is read here as two aggregates over the same index range: the greatest mtime, then the greatest size among the
-- present links at that mtime. The same pair, with no sort; every column is NOT NULL, so `max` meets no NULL.
--
-- The unparking `UPDATE`s write `parked_folder`, which `file_writes`' partial indexes test, so SQLite updates in two
-- passes through a temporary table even when no row matches, which is nearly always. Each now runs only when the file has
-- a parked write (`WHEN EXISTS`, a seek into the table's `(file_id, kind)` key).

DROP TRIGGER links_file_inserted;
CREATE TRIGGER links_file_inserted AFTER INSERT ON links BEGIN
    UPDATE files SET missing = 0 WHERE id = new.file_id AND missing <> 0 AND new.missing = 0;
    UPDATE files SET (size, mtime) = (
            SELECT max(size), mtime FROM links WHERE file_id = new.file_id AND missing = 0
                AND mtime = (SELECT max(mtime) FROM links WHERE file_id = new.file_id AND missing = 0)),
        content_gen = content_gen + 1
    WHERE id = new.file_id AND new.missing = 0
      AND (size, mtime) IS NOT (
            SELECT max(size), mtime FROM links WHERE file_id = new.file_id AND missing = 0
                AND mtime = (SELECT max(mtime) FROM links WHERE file_id = new.file_id AND missing = 0));
END;

DROP TRIGGER links_file_updated;
CREATE TRIGGER links_file_updated AFTER UPDATE OF size, mtime, missing, file_id ON links
WHEN old.size IS NOT new.size OR old.mtime IS NOT new.mtime OR old.missing IS NOT new.missing
    OR old.file_id IS NOT new.file_id
BEGIN
    UPDATE files SET missing = NOT EXISTS (SELECT 1 FROM links WHERE file_id = files.id AND missing = 0)
    WHERE id IN (old.file_id, new.file_id)
      AND missing IS NOT (NOT EXISTS (SELECT 1 FROM links WHERE file_id = files.id AND missing = 0));
    UPDATE files SET (size, mtime) = (
            SELECT max(size), mtime FROM links WHERE file_id = files.id AND missing = 0
                AND mtime = (SELECT max(mtime) FROM links WHERE file_id = files.id AND missing = 0)),
        content_gen = content_gen + 1
    WHERE id IN (old.file_id, new.file_id)
      AND EXISTS (SELECT 1 FROM links WHERE file_id = files.id AND missing = 0)
      AND (size, mtime) IS NOT (
            SELECT max(size), mtime FROM links WHERE file_id = files.id AND missing = 0
                AND mtime = (SELECT max(mtime) FROM links WHERE file_id = files.id AND missing = 0));
END;

DROP TRIGGER links_file_deleted;
CREATE TRIGGER links_file_deleted AFTER DELETE ON links WHEN old.missing = 0 BEGIN
    UPDATE files SET missing = 1
    WHERE id = old.file_id AND missing = 0 AND NOT EXISTS (SELECT 1 FROM links WHERE file_id = old.file_id AND missing = 0);
    UPDATE files SET (size, mtime) = (
            SELECT max(size), mtime FROM links WHERE file_id = files.id AND missing = 0
                AND mtime = (SELECT max(mtime) FROM links WHERE file_id = files.id AND missing = 0)),
        content_gen = content_gen + 1
    WHERE id = old.file_id
      AND EXISTS (SELECT 1 FROM links WHERE file_id = files.id AND missing = 0)
      AND (size, mtime) IS NOT (
            SELECT max(size), mtime FROM links WHERE file_id = files.id AND missing = 0
                AND mtime = (SELECT max(mtime) FROM links WHERE file_id = files.id AND missing = 0));
END;

DROP TRIGGER files_unpark_writes;
CREATE TRIGGER files_unpark_writes AFTER UPDATE OF missing ON files
WHEN old.missing IS NOT new.missing
    AND EXISTS (SELECT 1 FROM file_writes WHERE file_id = new.id AND parked_folder IS NOT NULL)
BEGIN
    UPDATE file_writes SET parked_folder = NULL WHERE file_id = new.id AND parked_folder IS NOT NULL;
END;

DROP TRIGGER links_unpark_writes;
CREATE TRIGGER links_unpark_writes AFTER UPDATE OF folder_id ON links
WHEN old.folder_id IS NOT new.folder_id
    AND EXISTS (SELECT 1 FROM file_writes WHERE file_id = new.file_id AND parked_folder IS NOT NULL)
BEGIN
    UPDATE file_writes SET parked_folder = NULL WHERE file_id = new.file_id AND parked_folder IS NOT NULL;
END;

DROP TRIGGER links_unpark_writes_new;
CREATE TRIGGER links_unpark_writes_new AFTER INSERT ON links
WHEN EXISTS (SELECT 1 FROM file_writes WHERE file_id = new.file_id AND parked_folder IS NOT NULL)
BEGIN
    UPDATE file_writes SET parked_folder = NULL WHERE file_id = new.file_id AND parked_folder IS NOT NULL;
END;
