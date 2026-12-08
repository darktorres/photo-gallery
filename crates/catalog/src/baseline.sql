-- The catalog's schema: every table, index, view and trigger, then the rows creation seeds in `meta`. Plain SQL: the
-- shared SQL macros (`sql.rs`) are expanded in it. `bring_to` adds the `path_rules` row, the application id and the
-- version. Before the first release this file is edited in place; after it, it is frozen and each change is a migration.
-- `vacuum_owed` is 0 here: `bring_to` sets it when the file has no incremental auto-vacuum.

-- tables
-- AUTOINCREMENT: an id is never handed out again, not even one freed by a removal of the newest scan. A lease is matched
-- by its id (`scan_leases`), so a reused id would let a walk whose folder was removed pass for the next walk's lease.
-- A folder's location is its volume (volumes.id) and its place on the volume: the bytes of a path with no anchor (Name
-- bytes, PathRules::join), so no drive letter is stored (pg_model::location). Its key (`path_key`) is the location's,
-- PathRules::location_key: the volume's serial leads it, so a key is one volume's and a subtree is one range of keys.
CREATE TABLE scans(
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    folder_id INTEGER NOT NULL REFERENCES folders(id),   -- the walked folder: its volume and place (the tree)
    started   INTEGER NOT NULL,                          -- Unix seconds
    finished  INTEGER
);

CREATE TABLE analysis(
    file_id     INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    version     INTEGER NOT NULL,  -- pg_model::versions::IMPORT_VERSION
    size        INTEGER NOT NULL,  -- the file as analyzed
    mtime       INTEGER NOT NULL,
    rotation    INTEGER NOT NULL,  -- files.turns it was decoded with
    kind        INTEGER NOT NULL,  -- files.kind it was analyzed as (media::Kind::code)
    content_gen INTEGER NOT NULL,  -- files.content_gen it was made from
    analyzed    INTEGER NOT NULL,  -- Unix seconds
    error       TEXT,              -- set when the file couldn't be read or decoded; the rest is then NULL
    file_hash   BLOB,              -- tier 0a: BLAKE3 of the bytes
    pixel_hash  BLOB,              -- tier 0b: XXH3-128 of the upright decoded pixels
    format      INTEGER,           -- an image's format::Format::code; NULL for a video
    codec       TEXT,              -- a video's codec, as FFmpeg names it; NULL for an image
    orientation INTEGER,
    -- The file's own EXIF orientation as its tag holds it, without the catalog turns (`files.turns`): what a turn written
    -- into the file leaves there (`queue::write_done`), exact at every write. The composed `orientation` above is this
    -- with the catalog turns the analysis was made at. NULL in a catalog carried over from a schema that lacks it.
    exif_orientation INTEGER,
    width       INTEGER,           -- upright, full size
    height      INTEGER,
    pdq_quality INTEGER,
    pdq_dihedral BLOB,             -- tier 1: the 4 orientations' hashes, 32 bytes each (128 bytes per row; the first is pdq's), for pairs
    frames      INTEGER,           -- frames in the file: > 1 is an animated image (or a video)
    -- When it was taken, as wall-clock time (no time zone) in Unix seconds: the frame every date filter and sort
    -- compares in. A camera's own clock is taken as it is; a UTC instant (a video's creation time) is converted to
    -- the local wall clock of this system's zone (`taken_zone`), so it is also kept below, as the instant.
    taken       INTEGER,
    -- The UTC instant `taken` was converted from (a video's creation time), NULL for a camera's wall clock. `taken` is
    -- computed from it again when the system's zone changes (`set_taken_zone`), so no zone is lost at import.
    taken_utc   INTEGER,
    duration_ms INTEGER,           -- videos
    poster_ms   INTEGER,           -- videos: where the frame for the ThumbHash and the thumbnails is
    -- Borders (borders::detect) on the stored pixels, found after the import by a pass of their own: what a crop
    -- cuts from the left, top, right and bottom (detection::Detection::cut), all 0 for none. NULL until looked for,
    -- and where they aren't (videos, animated and tiny images, failures). Whether they are to be looked for is
    -- `files.borders_due`.
    cut_left    INTEGER,
    cut_top     INTEGER,
    cut_right   INTEGER,
    cut_bottom  INTEGER
);

CREATE TABLE border_sides(
    file_id  INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    pass     INTEGER NOT NULL,  -- the peeling round (nested borders come later)
    edge     INTEGER NOT NULL CHECK (edge BETWEEN 0 AND 3),   -- detection::Edge::code
    kind     INTEGER NOT NULL CHECK (kind BETWEEN 0 AND 1),   -- detection::Kind::code
    class    INTEGER NOT NULL CHECK (class BETWEEN 0 AND 3),  -- detection::Class::code
    depth    INTEGER NOT NULL,  -- stored pixels from the edge of what earlier rounds left
    color    INTEGER,           -- solid: 0xRRGGBB at the edge
    straight REAL NOT NULL,
    dev      REAL,              -- solid and measured: flatness
    drift    REAL,
    rejected INTEGER,           -- detection::Reason::code; NULL: accepted
    PRIMARY KEY(file_id, pass, edge)
) WITHOUT ROWID;

CREATE TABLE border_marks(
    file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    marked  INTEGER NOT NULL  -- Unix seconds
);

CREATE TABLE pdq_pairs(
    a        INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,  -- a < b
    b        INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    distance INTEGER NOT NULL,  -- dihedral variant of the newer file that matched (pdq::hash_rgb_dihedral)
    PRIMARY KEY(a, b)
) WITHOUT ROWID;

CREATE TABLE ratings(
    file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    rating  INTEGER NOT NULL CHECK (rating BETWEEN 1 AND 5),
    updated INTEGER NOT NULL  -- Unix seconds
);

CREATE TABLE file_ratings(
    file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    value   INTEGER NOT NULL CHECK (value BETWEEN 1 AND 5)  -- unrated is no row
);

CREATE TABLE verdicts(
    file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    verdict INTEGER NOT NULL CHECK (verdict BETWEEN 1 AND 3),  -- verdict::Verdict::code: 1 reject, 2 maybe, 3 pick
    updated INTEGER NOT NULL  -- Unix seconds
);

CREATE TABLE fixes(
    file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    marked  INTEGER NOT NULL  -- Unix seconds; the file needs work (the fix mark), no row when it does not
);

CREATE TABLE views(
    name      TEXT PRIMARY KEY,
    folder    BLOB NOT NULL,     -- the merged folder's parts, joined (PathRules::join_merged); empty = all folders
    recursive INTEGER NOT NULL,
    query     TEXT NOT NULL,     -- query::Query as JSON
    sort      TEXT NOT NULL      -- query::Sort as JSON
);

CREATE TABLE meta(
    key   TEXT PRIMARY KEY,
    value ANY NOT NULL
);

CREATE TABLE notices(
    id        INTEGER PRIMARY KEY,
    uid       INTEGER NOT NULL DEFAULT 0,
    key       TEXT UNIQUE,
    part      TEXT,
    root      INTEGER REFERENCES roots(id) ON DELETE CASCADE,
    level     INTEGER NOT NULL,   -- 0 info, 1 warning, 2 error
    source    TEXT NOT NULL,      -- Source::key
    kind      TEXT NOT NULL,      -- Notice::code
    data      TEXT NOT NULL,      -- the notice, JSON
    count     INTEGER NOT NULL DEFAULT 1,
    created   INTEGER NOT NULL,
    updated   INTEGER NOT NULL,
    read      INTEGER,
    dismissed INTEGER,
    rev       INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE file_failures(
    id         INTEGER PRIMARY KEY,
    file_id    INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    pass       TEXT NOT NULL,      -- FilePass::key
    mtime      INTEGER NOT NULL,   -- the file as it failed
    size       INTEGER NOT NULL,
    rotation   INTEGER NOT NULL,
    error      TEXT NOT NULL,
    retry      INTEGER NOT NULL,
    serial     INTEGER NOT NULL DEFAULT 0,
    first_seen INTEGER NOT NULL,   -- Unix seconds
    hidden     INTEGER NOT NULL DEFAULT 0,
    UNIQUE(file_id, pass)
);

CREATE TABLE ledger_ack(
    kind      TEXT PRIMARY KEY,   -- LedgerKind::key (a pass's key, or the scans' folders)
    seen_to   INTEGER NOT NULL,   -- a serial (the import's: files.seq)
    read      INTEGER,
    dismissed_to INTEGER
);

CREATE TABLE session(
    id        INTEGER PRIMARY KEY CHECK (id = 1),
    folder    BLOB NOT NULL,     -- as views.folder
    recursive INTEGER NOT NULL,
    query     TEXT NOT NULL,     -- query::Query as JSON
    sort      TEXT NOT NULL      -- query::Sort as JSON
);

CREATE TABLE file_writes(
    file_id  INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    kind     TEXT NOT NULL CHECK (kind IN ('rating', 'rotation')),
    value    INTEGER NOT NULL,  -- write::Write::stored: a rating's stars, or quarter turns
    queued   INTEGER NOT NULL,  -- Unix seconds
    attempts INTEGER NOT NULL DEFAULT 0,
    error    TEXT,
    -- The temp's location (its volume, volumes.id, and its place), set and cleared together.
    temp_volume INTEGER REFERENCES volumes(id),
    temp       BLOB,
    temp_value INTEGER,
    -- What the temp was made against (queue::TempRecord), set with `temp` and cleared with it: the BLAKE3 of its bytes,
    -- and the original's size and mtime before the copy. NULL for a temp recorded without them (a carried row): recovery
    -- can't check such a copy, so the file is told as possibly incomplete (`Notice::WriteCopyLost`).
    temp_hash    BLOB,
    before_size  INTEGER,
    before_mtime INTEGER,
    -- The folder the write is parked under (step 4.3 sets it); NULL: not parked. No foreign key yet: its index is below.
    parked_folder INTEGER,
    PRIMARY KEY(file_id, kind),
    CHECK (CASE kind WHEN 'rating' THEN value BETWEEN 0 AND 5 AND coalesce(temp_value BETWEEN 0 AND 5, 1)
                ELSE value BETWEEN 0 AND 3 AND coalesce(temp_value BETWEEN 0 AND 3, 1) END),
    CHECK ((temp IS NULL) = (temp_volume IS NULL))
);

CREATE TABLE folder_failures(
    id         INTEGER PRIMARY KEY,
    root       INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    -- The folder the walk failed on: one row per folder (its place is the folder's, in the tree).
    folder_id  INTEGER NOT NULL UNIQUE REFERENCES folders(id),
    -- 'unreadable' | 'mount-refused' | 'refused'. A reparse folder is no row: the walk does not fail on it, so its skip
    -- reaches the sweep through the walk's own skip list (`temp.scan_skips`, roots.rs), not through this table.
    reason     TEXT NOT NULL,
    error      TEXT NOT NULL,
    walk       INTEGER NOT NULL,       -- the scans row of the walk that last saw it
    serial     INTEGER NOT NULL DEFAULT 0,
    first_seen INTEGER NOT NULL        -- Unix seconds
);

CREATE TABLE scan_leases(
    id        INTEGER PRIMARY KEY,     -- the walk's scans row; -1 for the upgrade's lease (`kind = 'upgrade'`, D16)
    volume    INTEGER REFERENCES volumes(id), -- the folder it walks: the volume and place of scans.folder_id (none for the upgrade)
    root      BLOB NOT NULL,           -- the place (empty for the upgrade)
    holder    TEXT NOT NULL,           -- who walks it, for the refusal's words
    heartbeat INTEGER NOT NULL,        -- Unix seconds: renewed with each batch the walk writes
    kind      TEXT NOT NULL DEFAULT 'scan' CHECK (kind IN ('scan', 'upgrade'))
);

CREATE TABLE pairs_owed(
    file_id INTEGER PRIMARY KEY REFERENCES analysis(file_id) ON DELETE CASCADE
);

CREATE TABLE hashes_owed(
    file_id INTEGER PRIMARY KEY REFERENCES analysis(file_id) ON DELETE CASCADE
);

CREATE TABLE placeholders(
    file_id  INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    size     INTEGER NOT NULL,
    mtime    INTEGER NOT NULL,
    rotation INTEGER NOT NULL,
    version  INTEGER NOT NULL,
    hash     BLOB NOT NULL
);

-- A folder being taken out of the library: the removal's marker, which stays until its folders and files are gone.
CREATE TABLE root_removals(
    id        INTEGER PRIMARY KEY,
    folder_id INTEGER NOT NULL UNIQUE REFERENCES folders(id),   -- the library folder's place in the tree
    started   INTEGER NOT NULL,   -- Unix seconds
    deferred  INTEGER NOT NULL DEFAULT 0,
    -- The hide and delete steps' watermark (3.4); no step reads it yet.
    cursor    INTEGER NOT NULL DEFAULT 0
);

-- A library folder: the folder row of its place (its volume and place are the folder's). The same root is under whatever
-- letter or mount folder the volume has now: nothing here names a letter.
CREATE TABLE roots(
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    folder_id INTEGER NOT NULL UNIQUE REFERENCES folders(id),
    added     INTEGER NOT NULL
);

-- The write-back queue's parked roots and folders (step 4.3 uses them; `file_writes.parked_folder` names a parked folder).
-- `recheck_at` is when the root is probed again (0: now; i64::MAX: parked until its drive is connected; queue/park.rs);
-- `state` is its state, whose values the queue defines.
CREATE TABLE write_parked_roots(
    root_id    INTEGER PRIMARY KEY REFERENCES roots(id) ON DELETE CASCADE,
    folder_id  INTEGER NOT NULL UNIQUE REFERENCES folders(id),
    recheck_at INTEGER NOT NULL,
    state      INTEGER NOT NULL
);

-- A folder parked under its root: probed again at `recheck_at` (the same values as the root's).
CREATE TABLE write_parked_folders(
    folder_id  INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
    root_id    INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    recheck_at INTEGER NOT NULL
);

-- The library folders whose scan was asked for and is not yet complete (a folder added, or rescanned): a request made
-- before the app quits is walked at the next start. A complete walk of the folder removes its row; a removed folder's row
-- goes with it.
CREATE TABLE scan_requests(root INTEGER PRIMARY KEY REFERENCES roots(id) ON DELETE CASCADE);

-- The temp files of discarded writes that could not be deleted then (a file in use): the discard drops their rows, so
-- these are what remains of them. The app deletes them at its next start, and a deleted one leaves the table.
CREATE TABLE temp_leftovers(
    volume INTEGER NOT NULL REFERENCES volumes(id),
    path   BLOB NOT NULL,
    PRIMARY KEY(volume, path)
);

-- The volumes the library's folders and files are on, interned: a row holds the id (one byte for a small catalog), not
-- the 64-bit serial. The serial is the volume's identity (pg_model::location::Location::volume, stored signed); a row is
-- made the first time a location or a file of the volume is written, and kept. Reads that hand a volume out map the id
-- back to its serial. `label` and `guid_path` are the volume's as the mount table last read them (empty before), which
-- name it while it is offline.
CREATE TABLE volumes(
    id        INTEGER PRIMARY KEY,
    serial    INTEGER NOT NULL UNIQUE,
    label     TEXT NOT NULL DEFAULT '',
    guid_path TEXT NOT NULL DEFAULT ''
);

-- One row per merged folder key (pg_model::rules::PathRules::folder_key: the place's parts, each by its name key), so
-- every volume's copy of a folder is one row, and its files interleave by name. The grid orders by (key, the name key,
-- the id). Not AUTOINCREMENT: nothing keeps an id of it, and a row with no folder is deleted with its last folder.
CREATE TABLE mfolders(id INTEGER PRIMARY KEY, key BLOB NOT NULL UNIQUE);

-- The folder tree: one row per place a folder is at, one tree per volume from the volume's root (the row with the empty
-- place, which alone has no parent). A place's row is its parent's row and its name, so `parent_id`, `name` and `name_key`
-- are the truth (`name_key`: the name under the path rules, case-folded on Windows, so siblings that differ only in case
-- are one row). The derived `path` (the place's parts joined by the separator, '' at the root) and `path_key` (the
-- location's key: the volume's serial, then the place's key, pg_model::rules::PathRules::location_key) follow from the
-- chain; `folders_path_key` is unique on the key, which leads with the volume's serial. `mid` is its merged folder
-- (mfolders). `directory_id` is the identity of the directory the place is (`directories`), NULL until a scan reads it.
-- `present` is the count of this folder's present links (`links.missing = 0`), kept exact by the `folders_present_*`
-- triggers. The tree's rules: a child is unique by its parent and name key, and the root is exactly the row without a
-- parent. A row goes only when nothing names it (its children, links and the rows that name a folder; see
-- `crates/catalog/src/tree.rs`).
CREATE TABLE folders(
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    parent_id    INTEGER REFERENCES folders(id),   -- NULL: the volume's root
    name         BLOB NOT NULL,                    -- the place's last part ('' at the root)
    name_key     BLOB NOT NULL,                    -- its name key ('' at the root)
    volume       INTEGER NOT NULL REFERENCES volumes(id),
    path         BLOB NOT NULL,                    -- the place's parts joined ('' at the root)
    path_key     BLOB NOT NULL,                    -- the location's key
    mid          INTEGER NOT NULL REFERENCES mfolders(id),
    directory_id INTEGER REFERENCES directories(id),
    present      INTEGER NOT NULL DEFAULT 0,
    UNIQUE(id, mid),
    UNIQUE(parent_id, name_key),
    CHECK ((parent_id IS NULL) = (path = X'')),
    CHECK ((parent_id IS NULL) = (name = X''))
);

-- A directory's identity, as a file's is `files`: one row per directory on a volume, by its file reference. The
-- folder rows of the places the directory is listed at name it (`folders.directory_id`). A link followed to a directory
-- lists it at a second place, so one directory can have several folder rows, and the volume of the place can differ from
-- the directory's. The row goes with its last folder row (`folders_directory_*` below). Its state (what a walk read of
-- it) is added with the walk that reads it.
CREATE TABLE directories(
    id       INTEGER PRIMARY KEY,
    volume   INTEGER NOT NULL REFERENCES volumes(id),
    file_ref INTEGER NOT NULL,
    UNIQUE(volume, file_ref)
);

-- A file: its identity (volume: volumes.id), its kind as a code (media::Kind::code), and the per-file state. Its names
-- are its links (`links`, below): a file is in a folder through a link, and has one for each of its hard links the scans
-- found. Its `size` and `mtime` are those of its present link with the greatest (mtime, size), and it is `missing` when no
-- link of it is present: the `links_file_*` triggers keep both, and no writer sets them on a file with links.
-- turns_queued counts the quarter turns queued for it in all: `queue_rotation` adds each press's turns in the same
-- transaction that queues them, and no write lowers it. A grid read takes it with the file's pending turns, so the read
-- says which queued turns it holds.
-- The identity (volume, file_ref) is unique by the named index `files_identity`.
-- `pending`: 0 imported and current, 1 to import (the import's queue, `files_to_import`), 2 stale since an Upgrade Pass A
-- (D8, 2.5). Every test that a file is not ready is `pending <> 0`; `pending = 0` is the ready test.
-- `borders_due`: 1 when the borders are to be looked for in this file, by this build's detector (the import sets it;
-- `Catalog::prepare` too when `meta.borders_version` differs); 0 otherwise; 2 is reserved for the Upgrade pass (2.5) and
-- nothing sets it yet. Its partial index is `files_borders_due`.
CREATE TABLE files(
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    volume        INTEGER REFERENCES volumes(id),
    file_ref      INTEGER,
    created       INTEGER,
    kind          INTEGER NOT NULL CHECK (kind IN (0, 1)),
    size          INTEGER NOT NULL,
    mtime         INTEGER NOT NULL,
    missing       INTEGER NOT NULL DEFAULT 0,
    turns         INTEGER NOT NULL DEFAULT 0,
    -- No default on the four the writer computes for each row it inserts: an INSERT that leaves one out fails instead
    -- of storing a wrong stamp.
    pending       INTEGER NOT NULL,
    seq           INTEGER NOT NULL,
    changed       INTEGER NOT NULL,
    -- The file's content generation: up by one at each change of its size or mtime (`links_file_*`) and at each write
    -- of the app's into it (`queue::file_rewritten`, `borders::borders_cut`). An analysis and a thumbnail are of one
    -- generation (`analysis.content_gen`, the thumbnail cache's `Source`), so a rewrite that keeps the mtime still
    -- makes them stale.
    content_gen   INTEGER NOT NULL,
    unpaired      INTEGER NOT NULL DEFAULT 0,
    turns_queued  INTEGER NOT NULL DEFAULT 0,
    borders_due   INTEGER NOT NULL DEFAULT 0,
    -- A row with no volume has no identity: it is a displaced row, and it is missing (the writers' DISPLACE sets both).
    CHECK (volume IS NOT NULL OR missing = 1)
);

-- A file's name: the folder and merged folder it is reached in (the composite key makes the database keep mid equal to
-- its folder's, and a folder's re-key carries to its links: ON UPDATE CASCADE), its exact name, and its extension as a
-- code (media::Ext::code). A grid entry is a present link. `size`, `mtime` and `created` are the values the link's source
-- gave (a listing's copy for the walk, the file record's for the MFT read): two links of one file can differ, and the
-- file takes its values from them (`links_file_*`). A link not seen by a complete scan is deleted when its file has
-- another present link, and kept as missing when it was the file's last (`ScanLease::mark_missing`): a missing file's
-- last place is what the pairing matches it by. `changed` is the link's change number: a grid entry's change number is
-- the greater of its link's and its file's.
CREATE TABLE links(
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    file_id   INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    folder_id INTEGER NOT NULL,
    mid       INTEGER NOT NULL,
    name      BLOB NOT NULL,
    ext       INTEGER NOT NULL,
    size      INTEGER NOT NULL,
    mtime     INTEGER NOT NULL,
    created   INTEGER,
    missing   INTEGER NOT NULL,
    changed   INTEGER NOT NULL,
    FOREIGN KEY(folder_id, mid) REFERENCES folders(id, mid) ON UPDATE CASCADE
);

-- Each removal and rename of a grid entry (a link), at the change number it made (RV-0529). A client that kept its list
-- as of an older number reads these to learn of an entry that left its list. Pruned at the end of each Scans pass once it
-- holds more than `LOG_KEEP` rows, down to the newest `LOG_PRUNED_TO` (`lifecycle::prune_files_log`, plan §3.7): a
-- client whose number is older than the oldest kept row reloads its list.
CREATE TABLE files_log(
    seq      INTEGER PRIMARY KEY,
    link_id  INTEGER NOT NULL,
    kind     TEXT NOT NULL CHECK (kind IN ('removed', 'renamed'))
);

-- The duplicate runs (D27): per hash, `total` is the analyses holding it and `present` the ones whose file is present, with
-- `present_xor` the XOR of those files' ids, so a run of one present file is that file (found in O(1)). Kind 0 is an
-- analysis's `file_hash`, kind 1 its `pixel_hash`. The triggers below are the only writers. SQLite has no XOR operator:
-- `x ^ y` is written `(x | y) - (x & y)`, exact for the ids. Derived, not carried: the rebuild recomputes it (step 2.2;
-- `rebuild::NOT_CARRIED` lists it).
CREATE TABLE hash_runs(
    kind        INTEGER NOT NULL,
    hash        BLOB NOT NULL,
    total       INTEGER NOT NULL,
    present     INTEGER NOT NULL,
    present_xor INTEGER NOT NULL,
    PRIMARY KEY(kind, hash)
) WITHOUT ROWID;

-- The placeholders pass's marks (D-6): a volume whose present files a complete pass checked through change number
-- `through`, at placeholder version `version`. The next pass reads only the volume's files changed since
-- (`cursors::changes_page`). A table of its own, not `meta` rows: `meta`'s keys are the schema's. Derived, not carried: a
-- rebuild drops the marks (`rebuild::NOT_CARRIED`), and the next pass walks each volume once more.
CREATE TABLE placeholder_marks(
    volume  INTEGER PRIMARY KEY REFERENCES volumes(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    through INTEGER NOT NULL
);

-- indexes
-- The hash indexes hold only the hashed rows: a row with no hash (not hashed yet, a video's pixel hash) is never looked
-- up by it, and an `x = ?` term implies `x IS NOT NULL`, so the lookups use them as they are.
CREATE INDEX analysis_file_hash ON analysis(file_hash) WHERE file_hash IS NOT NULL;

CREATE INDEX analysis_pixel_hash ON analysis(pixel_hash) WHERE pixel_hash IS NOT NULL;

CREATE INDEX analysis_failed ON analysis(file_id) WHERE error IS NOT NULL;

-- The identity of a file, unique (a displaced row has none: its volume is NULL, and NULLs are distinct). A named index in
-- place of the UNIQUE constraint, so the rebuild can drop and recreate it (D24).
CREATE UNIQUE INDEX files_identity ON files(volume, file_ref);

-- One row per folder (D24: a named index in place of the UNIQUE constraint).
CREATE UNIQUE INDEX folders_path_key ON folders(path_key);

CREATE INDEX border_sides_class ON border_sides(class, file_id) WHERE rejected IS NULL;

CREATE INDEX pdq_pairs_b ON pdq_pairs(b);

-- The rejected files, for the one check that asks whether any exists (the hidden count's guard).
CREATE INDEX verdicts_rejected ON verdicts(file_id) WHERE verdict = 1;

CREATE INDEX notices_live ON notices(dismissed, updated DESC);

CREATE INDEX notices_root ON notices(root);

CREATE INDEX file_failures_serial ON file_failures(pass, serial);

-- `file_writes_next` is dropped (write-back follow-up A): the queue reads `file_writes_ready`, and no query names the old one.

-- The write queue's ready rows, its failed rows and its parked rows (partial, so each serves only its own rows).
CREATE INDEX file_writes_ready ON file_writes((temp IS NULL), attempts, queued)
    WHERE attempts < 5 AND parked_folder IS NULL;

CREATE INDEX file_writes_failed ON file_writes(queued, file_id, kind) WHERE error IS NOT NULL;

CREATE INDEX file_writes_parked ON file_writes(parked_folder) WHERE parked_folder IS NOT NULL;

CREATE INDEX write_parked_folders_root ON write_parked_folders(root_id, recheck_at);

CREATE INDEX notices_kind_root ON notices(kind, root);

CREATE INDEX file_failures_live ON file_failures(pass, serial) WHERE hidden = 0;

CREATE INDEX folder_failures_serial ON folder_failures(serial);

CREATE INDEX folder_failures_root ON folder_failures(root);

CREATE INDEX folders_mid ON folders(mid);

-- A directory's places: the folders that name it (its identity is kept while one does). Not unique: a directory can be
-- listed at several places.
CREATE INDEX folders_directory ON folders(directory_id) WHERE directory_id IS NOT NULL;

-- The grid's order (both directions) and the name lookups: a merged folder's links by their name key (the registered
-- function path_name_key, the rules' name key), present and missing apart.
CREATE INDEX links_mn ON links(mid, missing, path_name_key(name));

-- A folder's links, present and missing apart; its leading (folder_id, mid) is the composite foreign key's child index.
CREATE INDEX links_fm ON links(folder_id, mid, missing);

-- A folder's names by their exact bytes (an NTFS folder can hold two names that differ only in case). Not unique: a file
-- that replaced another under the same name has its link there while the other's stays until the walk's sweep, which the
-- pairing's replacement tier reads (`REPLACED_BY`).
CREATE INDEX links_name ON links(folder_id, name);

-- A file's links, present first, then by id: the link a file is read and written through (`file_link!`) is the first.
CREATE INDEX links_file ON links(file_id, missing);

CREATE INDEX files_seq ON files(seq);

-- The import's queue: `pending = 1` only (2 is the Upgrade's stale mark, not the import's, §2.1).
CREATE INDEX files_to_import ON files(volume, file_ref & 0xFFFFFFFFFFFF) WHERE missing = 0 AND pending = 1;

-- The present files in the (volume, place) walk's order (the query's condition is the index's, so the planner uses it).
CREATE INDEX files_present_order ON files(volume, file_ref & 0xFFFFFFFFFFFF) WHERE missing = 0;

-- The files whose borders are due: the borders pass's list, in the same order as `files_to_import`.
CREATE INDEX files_borders_due ON files(volume, file_ref & 0xFFFFFFFFFFFF)
    WHERE missing = 0 AND pending = 0 AND borders_due = 1;

-- The unpaired rows, for the `unpaired_with_data` count (3.2): few, so the count joins them to the root's folders
-- through their links.
CREATE INDEX files_unpaired ON files(id) WHERE unpaired = 1;

-- views
CREATE VIEW thumb_clock AS SELECT value AS seq FROM meta WHERE key = 'seq';

-- volume is the serial (a present file has one: a displaced row is missing). A filter on it seeks the volume by its
-- serial, then its files by the identity index; `+volume` leaves the planner on another index (`files_seq`). The folder
-- (its volume's serial and its place) and name are the file's first present link's (`file_link!`), the one a file is
-- read through. The folder's volume is its library folder's, which differs from the file's under a followed link.
CREATE VIEW thumb_sources AS
    SELECT f.id, v.serial AS volume, f.file_ref, l.folder_id,
           (SELECT fv.serial FROM folders fo JOIN volumes fv ON fv.id = fo.volume WHERE fo.id = l.folder_id)
               AS folder_volume,
           (SELECT path FROM folders WHERE id = l.folder_id) AS folder,
           l.name, f.mtime, f.turns, f.size, f.seq,
           CASE WHEN f.kind = 1 THEN coalesce((SELECT poster_ms FROM analysis WHERE file_id = f.id), 0)
           END AS poster_ms,
           f.content_gen
    FROM files f JOIN volumes v ON v.id = f.volume
        JOIN links l ON l.id = (SELECT id FROM links WHERE file_id = f.id ORDER BY missing, id LIMIT 1)
    WHERE f.missing = 0
      AND EXISTS (SELECT 1 FROM analysis WHERE file_id = f.id AND error IS NULL AND mtime = f.mtime
                  AND content_gen = f.content_gen);

-- The thumbnail cache reads the catalog through these views only (`pg_thumbcache`'s reader, with `thumb_clock` and
-- `thumb_sources` above): the id high-water mark (the ids are never reissued), the ids that exist, and the volumes the
-- catalog holds files on (their serials: one probe of the identity index a volume).
CREATE VIEW thumb_high_water AS SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name = 'files'), 0) AS high;

CREATE VIEW thumb_file_ids AS SELECT id FROM files;

CREATE VIEW thumb_volumes AS
    SELECT v.serial AS volume FROM volumes v WHERE EXISTS (SELECT 1 FROM files f WHERE f.volume = v.id);

CREATE VIEW present_pdq_pairs AS
    SELECT p.* FROM pdq_pairs p JOIN files fa ON fa.id = p.a JOIN files fb ON fb.id = p.b
    WHERE fa.missing = 0 AND fb.missing = 0;

-- triggers
CREATE TRIGGER analysis_changed AFTER UPDATE OF version, size, mtime, rotation, kind, content_gen, error, poster_ms
ON analysis
WHEN old.version IS NOT new.version OR old.size IS NOT new.size OR old.mtime IS NOT new.mtime
    OR old.rotation IS NOT new.rotation OR old.kind IS NOT new.kind OR old.content_gen IS NOT new.content_gen
    OR old.error IS NOT new.error OR old.poster_ms IS NOT new.poster_ms
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET pending = NOT EXISTS (SELECT 1 FROM analysis a WHERE a.file_id = files.id
        AND a.version >= (SELECT value FROM meta WHERE key = 'import_version')
        AND a.size = files.size AND a.mtime = files.mtime AND a.rotation = files.turns AND a.kind = files.kind
        AND a.content_gen = files.content_gen), seq = (SELECT value FROM meta WHERE key = 'seq'), changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

-- The file's borders go with its analysis (D7): what the borders pass had to look for in it is not due any more.
CREATE TRIGGER analysis_removed AFTER DELETE ON analysis BEGIN
    UPDATE files SET pending = 1, borders_due = 0 WHERE id = old.file_id;
END;

CREATE TRIGGER ratings_stamp_insert AFTER INSERT ON ratings BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER ratings_stamp_update AFTER UPDATE ON ratings BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER ratings_stamp_delete AFTER DELETE ON ratings BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = old.file_id;
END;

CREATE TRIGGER border_marks_stamp_insert AFTER INSERT ON border_marks BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER border_marks_stamp_delete AFTER DELETE ON border_marks BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = old.file_id;
END;

CREATE TRIGGER verdicts_stamp_insert AFTER INSERT ON verdicts BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER verdicts_stamp_update AFTER UPDATE ON verdicts
WHEN old.verdict IS NOT new.verdict
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER verdicts_stamp_delete AFTER DELETE ON verdicts BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = old.file_id;
END;

CREATE TRIGGER fixes_stamp_insert AFTER INSERT ON fixes BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER fixes_stamp_delete AFTER DELETE ON fixes BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = old.file_id;
END;

CREATE TRIGGER analysis_removed_stamp AFTER DELETE ON analysis BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = old.file_id;
END;

CREATE TRIGGER border_sides_stamp_insert AFTER INSERT ON border_sides BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER border_sides_stamp_delete AFTER DELETE ON border_sides BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = old.file_id;
END;

CREATE TRIGGER file_failures_stamp AFTER INSERT ON file_failures BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE file_failures SET serial = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.id;
END;

CREATE TRIGGER file_writes_stamp_insert AFTER INSERT ON file_writes BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER file_writes_stamp_update AFTER UPDATE ON file_writes BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER file_writes_stamp_delete AFTER DELETE ON file_writes BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = old.file_id;
END;

CREATE TRIGGER notices_uid AFTER INSERT ON notices BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE notices SET uid = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.id;
    DELETE FROM notices WHERE new.key IS NULL AND id IN (
        SELECT id FROM notices WHERE key IS NULL AND id <> new.id ORDER BY read IS NULL, uid
        LIMIT max(0, (SELECT count(*) FROM notices WHERE key IS NULL) - 1000));
END;

CREATE TRIGGER analysis_import_rewritten AFTER UPDATE OF size, mtime, rotation ON analysis WHEN new.error IS NOT NULL
BEGIN
    UPDATE file_failures SET size = new.size, mtime = new.mtime, rotation = new.rotation
    WHERE file_id = new.file_id AND pass = 'import';
END;

CREATE TRIGGER analysis_import_removed AFTER DELETE ON analysis BEGIN
    DELETE FROM file_failures WHERE file_id = old.file_id AND pass = 'import';
END;

CREATE TRIGGER folder_failures_stamp AFTER INSERT ON folder_failures BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE folder_failures SET serial = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.id;
END;

CREATE TRIGGER analysis_import AFTER INSERT ON analysis
WHEN new.error IS NOT NULL OR EXISTS (SELECT 1 FROM file_failures WHERE file_id = new.file_id AND pass = 'import')
BEGIN
    DELETE FROM file_failures WHERE file_id = new.file_id AND pass = 'import'
        AND (new.error IS NULL OR mtime IS NOT new.mtime OR size IS NOT new.size OR rotation IS NOT new.rotation);
    INSERT INTO file_failures(file_id, pass, mtime, size, rotation, error, retry, first_seen, hidden)
        SELECT new.file_id, 'import', new.mtime, new.size, new.rotation, new.error, 0, new.analyzed,
               (f.missing <> 0 OR f.pending <> 0)
        FROM files f WHERE new.error IS NOT NULL AND f.id = new.file_id
        ON CONFLICT(file_id, pass) DO UPDATE SET error = excluded.error, hidden = excluded.hidden
        WHERE file_failures.error IS NOT excluded.error OR file_failures.hidden IS NOT excluded.hidden;
END;

CREATE TRIGGER analysis_pairing_added AFTER INSERT ON analysis BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'pairing_epoch';
END;

CREATE TRIGGER analysis_pairing_removed AFTER DELETE ON analysis WHEN old.pdq_dihedral IS NOT NULL BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'pairing_epoch';
END;

CREATE TRIGGER analysis_pairing_changed AFTER UPDATE OF file_id, pdq_dihedral, pdq_quality ON analysis
WHEN old.file_id IS NOT new.file_id OR old.pdq_dihedral IS NOT new.pdq_dihedral OR old.pdq_quality IS NOT new.pdq_quality
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'pairing_epoch';
END;

CREATE TRIGGER placeholders_stamp_insert AFTER INSERT ON placeholders BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER placeholders_stamp_update AFTER UPDATE OF hash, size, mtime, rotation, version ON placeholders
WHEN old.hash IS NOT new.hash OR old.size IS NOT new.size OR old.mtime IS NOT new.mtime
    OR old.rotation IS NOT new.rotation OR old.version IS NOT new.version
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER placeholders_stamp_delete AFTER DELETE ON placeholders BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = old.file_id;
END;

CREATE TRIGGER analysis_cut_stamp AFTER UPDATE OF cut_left, cut_top, cut_right, cut_bottom, width, height ON analysis
WHEN old.cut_left IS NOT new.cut_left OR old.cut_top IS NOT new.cut_top OR old.cut_right IS NOT new.cut_right
    OR old.cut_bottom IS NOT new.cut_bottom OR old.width IS NOT new.width OR old.height IS NOT new.height
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

-- The listing's columns the grid and the query read (RV-0529): a change to one of them moves the file in the change feed
-- (`files.changed`), with a change that writes the same value stamping nothing.
CREATE TRIGGER analysis_listing_changed AFTER UPDATE OF orientation, taken, frames, duration_ms ON analysis
WHEN old.orientation IS NOT new.orientation OR old.taken IS NOT new.taken OR old.frames IS NOT new.frames
    OR old.duration_ms IS NOT new.duration_ms
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.file_id;
END;

CREATE TRIGGER files_listing_changed AFTER UPDATE OF created, kind ON files
WHEN old.created IS NOT new.created OR old.kind IS NOT new.kind
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.id;
END;

-- A link's place, name, extension or presence changed: the entry moves in the change feed (`links.changed`), and a new
-- place or name is logged as the entry's rename.
CREATE TRIGGER links_listing_changed AFTER UPDATE OF name, folder_id, mid, ext, missing ON links
WHEN old.name IS NOT new.name OR old.folder_id IS NOT new.folder_id OR old.mid IS NOT new.mid
    OR old.ext IS NOT new.ext OR old.missing IS NOT new.missing
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE links SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.id;
    INSERT INTO files_log (seq, link_id, kind)
        SELECT (SELECT value FROM meta WHERE key = 'seq'), new.id, 'renamed'
        WHERE old.name IS NOT new.name OR old.folder_id IS NOT new.folder_id OR old.mid IS NOT new.mid;
END;

-- A link's delete (its own, or its file's, through the cascade) is the entry's removal.
CREATE TRIGGER links_removed_log AFTER DELETE ON links
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    INSERT INTO files_log (seq, link_id, kind) VALUES ((SELECT value FROM meta WHERE key = 'seq'), old.id, 'removed');
END;

-- A file's values from its links (`links_file_*`): its `missing` is whether no link of it is present, and its `size` and
-- `mtime` are those of its present link with the greatest (mtime, size), a rule that does not depend on the order the
-- links were written in. A file with no present link keeps the values it had. Each write is guarded, so a write that
-- changes nothing stamps nothing (`files_source_changed` and the rest fire only on a change). A change of the file's
-- values is a new content generation (`content_gen`).
CREATE TRIGGER links_file_inserted AFTER INSERT ON links BEGIN
    UPDATE files SET missing = 0 WHERE id = new.file_id AND missing <> 0 AND new.missing = 0;
    UPDATE files SET (size, mtime) = (SELECT size, mtime FROM links WHERE file_id = new.file_id AND missing = 0
                                      ORDER BY mtime DESC, size DESC LIMIT 1),
        content_gen = content_gen + 1
    WHERE id = new.file_id AND new.missing = 0
      AND (size, mtime) IS NOT (SELECT size, mtime FROM links WHERE file_id = new.file_id AND missing = 0
                                ORDER BY mtime DESC, size DESC LIMIT 1);
END;

CREATE TRIGGER links_file_updated AFTER UPDATE OF size, mtime, missing, file_id ON links
WHEN old.size IS NOT new.size OR old.mtime IS NOT new.mtime OR old.missing IS NOT new.missing
    OR old.file_id IS NOT new.file_id
BEGIN
    UPDATE files SET missing = NOT EXISTS (SELECT 1 FROM links WHERE file_id = files.id AND missing = 0)
    WHERE id IN (old.file_id, new.file_id)
      AND missing IS NOT (NOT EXISTS (SELECT 1 FROM links WHERE file_id = files.id AND missing = 0));
    UPDATE files SET (size, mtime) = (SELECT size, mtime FROM links WHERE file_id = files.id AND missing = 0
                                      ORDER BY mtime DESC, size DESC LIMIT 1),
        content_gen = content_gen + 1
    WHERE id IN (old.file_id, new.file_id)
      AND EXISTS (SELECT 1 FROM links WHERE file_id = files.id AND missing = 0)
      AND (size, mtime) IS NOT (SELECT size, mtime FROM links WHERE file_id = files.id AND missing = 0
                                ORDER BY mtime DESC, size DESC LIMIT 1);
END;

CREATE TRIGGER links_file_deleted AFTER DELETE ON links WHEN old.missing = 0 BEGIN
    UPDATE files SET missing = 1
    WHERE id = old.file_id AND missing = 0 AND NOT EXISTS (SELECT 1 FROM links WHERE file_id = old.file_id AND missing = 0);
    UPDATE files SET (size, mtime) = (SELECT size, mtime FROM links WHERE file_id = files.id AND missing = 0
                                      ORDER BY mtime DESC, size DESC LIMIT 1),
        content_gen = content_gen + 1
    WHERE id = old.file_id
      AND EXISTS (SELECT 1 FROM links WHERE file_id = files.id AND missing = 0)
      AND (size, mtime) IS NOT (SELECT size, mtime FROM links WHERE file_id = files.id AND missing = 0
                                ORDER BY mtime DESC, size DESC LIMIT 1);
END;

CREATE TRIGGER files_pending_changed AFTER UPDATE OF size, mtime, turns, kind, content_gen ON files
WHEN old.size IS NOT new.size OR old.mtime IS NOT new.mtime OR old.turns IS NOT new.turns
    OR old.kind IS NOT new.kind OR old.content_gen IS NOT new.content_gen
BEGIN
    UPDATE files SET pending = NOT EXISTS (SELECT 1 FROM analysis a WHERE a.file_id = files.id
        AND a.version >= (SELECT value FROM meta WHERE key = 'import_version')
        AND a.size = files.size AND a.mtime = files.mtime AND a.rotation = files.turns AND a.kind = files.kind
        AND a.content_gen = files.content_gen) WHERE id = new.id;
END;

CREATE TRIGGER file_failures_hidden AFTER UPDATE OF pending, missing ON files
WHEN old.pending IS NOT new.pending OR old.missing IS NOT new.missing
BEGIN
    UPDATE file_failures SET hidden = (new.missing <> 0 OR (pass = 'import' AND new.pending <> 0))
    WHERE file_id = new.id AND hidden IS NOT (new.missing <> 0 OR (pass = 'import' AND new.pending <> 0));
END;

CREATE TRIGGER file_failures_stale AFTER UPDATE OF mtime, size, turns, content_gen ON files
WHEN old.mtime IS NOT new.mtime OR old.size IS NOT new.size OR old.turns IS NOT new.turns
    OR old.content_gen IS NOT new.content_gen
BEGIN
    DELETE FROM file_failures WHERE file_id = new.id AND pass <> 'import';
END;

CREATE TRIGGER files_source_changed AFTER UPDATE OF mtime, turns, missing, size, content_gen ON files
WHEN old.mtime IS NOT new.mtime OR old.turns IS NOT new.turns OR old.missing IS NOT new.missing
    OR old.size IS NOT new.size OR old.content_gen IS NOT new.content_gen
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET seq = (SELECT value FROM meta WHERE key = 'seq'), changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.id;
END;

-- D8: a file that becomes due (`pending` from 0 to 1 or 2) is stamped as changed at a new change number. Writers set
-- `pending` only; this is the stamp of it. (Upgrade Pass A suppresses it, through `counts.bulk`, from 2.5.)
CREATE TRIGGER files_pending_stamp AFTER UPDATE OF pending ON files
WHEN old.pending = 0 AND new.pending <> 0
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq'), seq = (SELECT value FROM meta WHERE key = 'seq')
    WHERE id = new.id;
END;

-- `folders.present` (2.1): each link's own contribution to its folder's count of present links, moved by its insert, its
-- change of presence or folder, and its delete. The folder's own re-key does not touch it (the links keep their folder id).
CREATE TRIGGER folders_present_insert AFTER INSERT ON links WHEN new.missing = 0 BEGIN
    UPDATE folders SET present = present + 1 WHERE id = new.folder_id;
END;

CREATE TRIGGER folders_present_move AFTER UPDATE OF missing, folder_id ON links
WHEN old.missing IS NOT new.missing OR old.folder_id IS NOT new.folder_id
BEGIN
    UPDATE folders SET present = present - 1 WHERE id = old.folder_id AND old.missing = 0;
    UPDATE folders SET present = present + 1 WHERE id = new.folder_id AND new.missing = 0;
END;

CREATE TRIGGER folders_present_delete AFTER DELETE ON links WHEN old.missing = 0 BEGIN
    UPDATE folders SET present = present - 1 WHERE id = old.folder_id;
END;

-- A directory's identity goes with its last folder row: a folder that stops naming it (a delete, or its directory_id
-- moved) takes the directory out when nothing else names it.
CREATE TRIGGER folders_directory_deleted AFTER DELETE ON folders WHEN old.directory_id IS NOT NULL BEGIN
    DELETE FROM directories WHERE id = old.directory_id
        AND NOT EXISTS (SELECT 1 FROM folders WHERE directory_id = old.directory_id);
END;

CREATE TRIGGER folders_directory_moved AFTER UPDATE OF directory_id ON folders
    WHEN old.directory_id IS NOT NULL AND old.directory_id IS NOT new.directory_id BEGIN
    DELETE FROM directories WHERE id = old.directory_id
        AND NOT EXISTS (SELECT 1 FROM folders WHERE directory_id = old.directory_id);
END;

-- `hash_runs` (D27, 2.1; the layout is above). A contribution is one analysis's hash of one kind: `total` +1, and
-- `present` and `present_xor` by its file's presence. The connection's `recursive_triggers` is off (its default, and no
-- setting turns it on), so an `INSERT OR REPLACE` on analysis deletes the old row without firing its DELETE trigger: the
-- BEFORE INSERT triggers take the old row's contribution out before the replacement. `hash_runs_analysis_deleted` skips a
-- row whose file is already gone: a file's delete takes its analyses' contributions in `hash_runs_file_deleted` (a BEFORE
-- trigger, so before the cascade removes the analyses).
CREATE TRIGGER hash_runs_analysis_insert_file AFTER INSERT ON analysis WHEN new.file_hash IS NOT NULL
BEGIN
    INSERT INTO hash_runs(kind, hash, total, present, present_xor)
        SELECT 0, new.file_hash, 1, f.missing = 0, f.id * (f.missing = 0) FROM files f WHERE f.id = new.file_id
    ON CONFLICT(kind, hash) DO UPDATE SET total = total + 1, present = present + excluded.present,
        present_xor = (present_xor | excluded.present_xor) - (present_xor & excluded.present_xor);
END;

CREATE TRIGGER hash_runs_analysis_insert_pixel AFTER INSERT ON analysis WHEN new.pixel_hash IS NOT NULL
BEGIN
    INSERT INTO hash_runs(kind, hash, total, present, present_xor)
        SELECT 1, new.pixel_hash, 1, f.missing = 0, f.id * (f.missing = 0) FROM files f WHERE f.id = new.file_id
    ON CONFLICT(kind, hash) DO UPDATE SET total = total + 1, present = present + excluded.present,
        present_xor = (present_xor | excluded.present_xor) - (present_xor & excluded.present_xor);
END;

CREATE TRIGGER hash_runs_analysis_replace_file BEFORE INSERT ON analysis
WHEN EXISTS (SELECT 1 FROM analysis WHERE file_id = new.file_id AND file_hash IS NOT NULL)
BEGIN
    UPDATE hash_runs SET total = total - 1,
        present = present - (SELECT f.missing = 0 FROM files f WHERE f.id = new.file_id),
        present_xor = (present_xor | (new.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = new.file_id)))
            - (present_xor & (new.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = new.file_id)))
    WHERE kind = 0 AND hash = (SELECT file_hash FROM analysis WHERE file_id = new.file_id);
    DELETE FROM hash_runs WHERE kind = 0 AND total = 0 AND hash = (SELECT file_hash FROM analysis WHERE file_id = new.file_id);
END;

CREATE TRIGGER hash_runs_analysis_replace_pixel BEFORE INSERT ON analysis
WHEN EXISTS (SELECT 1 FROM analysis WHERE file_id = new.file_id AND pixel_hash IS NOT NULL)
BEGIN
    UPDATE hash_runs SET total = total - 1,
        present = present - (SELECT f.missing = 0 FROM files f WHERE f.id = new.file_id),
        present_xor = (present_xor | (new.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = new.file_id)))
            - (present_xor & (new.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = new.file_id)))
    WHERE kind = 1 AND hash = (SELECT pixel_hash FROM analysis WHERE file_id = new.file_id);
    DELETE FROM hash_runs WHERE kind = 1 AND total = 0 AND hash = (SELECT pixel_hash FROM analysis WHERE file_id = new.file_id);
END;

-- A direct delete of an analysis (its file still there: the WHEN). The cascade from a file's delete is skipped here.
CREATE TRIGGER hash_runs_analysis_deleted AFTER DELETE ON analysis
WHEN EXISTS (SELECT 1 FROM files WHERE id = old.file_id)
BEGIN
    UPDATE hash_runs SET total = total - 1,
        present = present - (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id),
        present_xor = (present_xor | (old.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id)))
            - (present_xor & (old.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id)))
    WHERE kind = 0 AND hash = old.file_hash;
    DELETE FROM hash_runs WHERE kind = 0 AND total = 0 AND hash = old.file_hash;
    UPDATE hash_runs SET total = total - 1,
        present = present - (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id),
        present_xor = (present_xor | (old.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id)))
            - (present_xor & (old.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id)))
    WHERE kind = 1 AND hash = old.pixel_hash;
    DELETE FROM hash_runs WHERE kind = 1 AND total = 0 AND hash = old.pixel_hash;
END;

-- An analysis's hash, or the file it belongs to, changed: the old contribution goes, the new one is made.
CREATE TRIGGER hash_runs_analysis_moved_file AFTER UPDATE OF file_hash, file_id ON analysis
WHEN old.file_hash IS NOT new.file_hash OR old.file_id IS NOT new.file_id
BEGIN
    UPDATE hash_runs SET total = total - 1,
        present = present - (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id),
        present_xor = (present_xor | (old.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id)))
            - (present_xor & (old.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id)))
    WHERE kind = 0 AND hash = old.file_hash;
    DELETE FROM hash_runs WHERE kind = 0 AND total = 0 AND hash = old.file_hash;
    INSERT INTO hash_runs(kind, hash, total, present, present_xor)
        SELECT 0, new.file_hash, 1, f.missing = 0, f.id * (f.missing = 0) FROM files f
        WHERE f.id = new.file_id AND new.file_hash IS NOT NULL
    ON CONFLICT(kind, hash) DO UPDATE SET total = total + 1, present = present + excluded.present,
        present_xor = (present_xor | excluded.present_xor) - (present_xor & excluded.present_xor);
END;

CREATE TRIGGER hash_runs_analysis_moved_pixel AFTER UPDATE OF pixel_hash, file_id ON analysis
WHEN old.pixel_hash IS NOT new.pixel_hash OR old.file_id IS NOT new.file_id
BEGIN
    UPDATE hash_runs SET total = total - 1,
        present = present - (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id),
        present_xor = (present_xor | (old.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id)))
            - (present_xor & (old.file_id * (SELECT f.missing = 0 FROM files f WHERE f.id = old.file_id)))
    WHERE kind = 1 AND hash = old.pixel_hash;
    DELETE FROM hash_runs WHERE kind = 1 AND total = 0 AND hash = old.pixel_hash;
    INSERT INTO hash_runs(kind, hash, total, present, present_xor)
        SELECT 1, new.pixel_hash, 1, f.missing = 0, f.id * (f.missing = 0) FROM files f
        WHERE f.id = new.file_id AND new.pixel_hash IS NOT NULL
    ON CONFLICT(kind, hash) DO UPDATE SET total = total + 1, present = present + excluded.present,
        present_xor = (present_xor | excluded.present_xor) - (present_xor & excluded.present_xor);
END;

-- A file's delete takes its analysis's contributions, before the cascade removes the analysis (see above).
CREATE TRIGGER hash_runs_file_deleted BEFORE DELETE ON files
BEGIN
    UPDATE hash_runs SET total = total - 1, present = present - (old.missing = 0),
        present_xor = (present_xor | (old.id * (old.missing = 0))) - (present_xor & (old.id * (old.missing = 0)))
    WHERE kind = 0 AND hash = (SELECT file_hash FROM analysis WHERE file_id = old.id);
    DELETE FROM hash_runs WHERE kind = 0 AND total = 0 AND hash = (SELECT file_hash FROM analysis WHERE file_id = old.id);
    UPDATE hash_runs SET total = total - 1, present = present - (old.missing = 0),
        present_xor = (present_xor | (old.id * (old.missing = 0))) - (present_xor & (old.id * (old.missing = 0)))
    WHERE kind = 1 AND hash = (SELECT pixel_hash FROM analysis WHERE file_id = old.id);
    DELETE FROM hash_runs WHERE kind = 1 AND total = 0 AND hash = (SELECT pixel_hash FROM analysis WHERE file_id = old.id);
END;

-- A file that goes missing or present again flips its contributions' presence (and its bit of each XOR).
CREATE TRIGGER hash_runs_file_missing AFTER UPDATE OF missing ON files
WHEN old.missing IS NOT new.missing
BEGIN
    UPDATE hash_runs SET present = present + ((new.missing = 0) - (old.missing = 0)),
        present_xor = (present_xor | new.id) - (present_xor & new.id)
    WHERE kind = 0 AND hash = (SELECT file_hash FROM analysis WHERE file_id = new.id);
    UPDATE hash_runs SET present = present + ((new.missing = 0) - (old.missing = 0)),
        present_xor = (present_xor | new.id) - (present_xor & new.id)
    WHERE kind = 1 AND hash = (SELECT pixel_hash FROM analysis WHERE file_id = new.id);
END;

-- counts (2.6, D22): the one row of the catalog's counts, kept exact by the triggers after it. Each family has its own
-- cursor: a row whose key is below the family's cursor is counted, and the triggers adjust the row for it; a row at or
-- above the cursor is not counted yet (`counts.rs`'s recount steps count it when the cursor passes its key). 2^62 (idle)
-- is every key. The keys are files.id (the files family), analysis.file_id (analysis), file_writes.file_id (writes) and
-- file_failures.file_id (retry). Each column's meaning is the status's (`Catalog::status`) and the work totals' (`work.rs`):
-- files = every file row; present = missing = 0; pending = present and pending = 1; borders_due = present, pending = 0 and
-- borders_due = 1; analyzed and failed = the present files whose analysis has no error and has one; failed_retryable = the
-- import's failure rows the pass tries again by itself (retry <> 0, not hidden); writes = the write queue's rows;
-- writes_failed = those with an error; writes_left = those with attempts < 5 (queue::MAX_ATTEMPTS) that aren't failing
-- without a temp (`queue::left_to_write`). The 5 is MAX_ATTEMPTS: a test pins the two together.
-- `bulk` is the Upgrade's flag (2.5), set inside its transaction; nothing sets it yet and no trigger reads it.
-- The PDQ band and identity counters of D22 are not here yet: their tables don't exist.
CREATE TABLE counts(
    id               INTEGER PRIMARY KEY CHECK (id = 1),
    files            INTEGER NOT NULL DEFAULT 0,
    present          INTEGER NOT NULL DEFAULT 0,
    pending          INTEGER NOT NULL DEFAULT 0,
    borders_due      INTEGER NOT NULL DEFAULT 0,
    analyzed         INTEGER NOT NULL DEFAULT 0,
    failed           INTEGER NOT NULL DEFAULT 0,
    failed_retryable INTEGER NOT NULL DEFAULT 0,
    writes           INTEGER NOT NULL DEFAULT 0,
    writes_failed    INTEGER NOT NULL DEFAULT 0,
    writes_left      INTEGER NOT NULL DEFAULT 0,
    cur_files        INTEGER NOT NULL DEFAULT 4611686018427387904,
    cur_analysis     INTEGER NOT NULL DEFAULT 4611686018427387904,
    cur_writes       INTEGER NOT NULL DEFAULT 4611686018427387904,
    cur_retry        INTEGER NOT NULL DEFAULT 4611686018427387904,
    bulk             INTEGER NOT NULL DEFAULT 0
);

-- The files family. A file's delete is a BEFORE trigger, so it subtracts first; its analyses (the cascade's) are subtracted
-- here too, and the analysis triggers skip a row whose file is gone.
CREATE TRIGGER counts_files_inserted AFTER INSERT ON files BEGIN
    UPDATE counts SET files = files + 1,
        present = present + (new.missing = 0),
        pending = pending + (new.missing = 0 AND new.pending = 1),
        borders_due = borders_due + (new.missing = 0 AND new.pending = 0 AND new.borders_due = 1)
    WHERE id = 1 AND new.id < cur_files;
END;

CREATE TRIGGER counts_files_updated AFTER UPDATE OF missing, pending, borders_due ON files
WHEN old.missing IS NOT new.missing OR old.pending IS NOT new.pending OR old.borders_due IS NOT new.borders_due
BEGIN
    UPDATE counts SET
        present = present - (old.missing = 0) + (new.missing = 0),
        pending = pending - (old.missing = 0 AND old.pending = 1) + (new.missing = 0 AND new.pending = 1),
        borders_due = borders_due - (old.missing = 0 AND old.pending = 0 AND old.borders_due = 1)
            + (new.missing = 0 AND new.pending = 0 AND new.borders_due = 1)
    WHERE id = 1 AND new.id < cur_files;
END;

CREATE TRIGGER counts_files_deleted BEFORE DELETE ON files BEGIN
    UPDATE counts SET
        files = files - (old.id < cur_files),
        present = present - (old.id < cur_files AND old.missing = 0),
        pending = pending - (old.id < cur_files AND old.missing = 0 AND old.pending = 1),
        borders_due = borders_due - (old.id < cur_files AND old.missing = 0 AND old.pending = 0 AND old.borders_due = 1),
        analyzed = analyzed - (old.id < cur_analysis AND old.missing = 0)
            * (SELECT count(*) FROM analysis WHERE file_id = old.id AND error IS NULL),
        failed = failed - (old.id < cur_analysis AND old.missing = 0)
            * (SELECT count(*) FROM analysis WHERE file_id = old.id AND error IS NOT NULL)
    WHERE id = 1;
END;

-- The analysis family: an analysis counts for its file's presence. `INSERT OR REPLACE` deletes the old row without its
-- DELETE trigger (`recursive_triggers` is off), so `counts_analysis_replaced` takes the old row out before the insert.
CREATE TRIGGER counts_analysis_inserted AFTER INSERT ON analysis BEGIN
    UPDATE counts SET
        analyzed = analyzed + (new.error IS NULL) * coalesce((SELECT missing = 0 FROM files WHERE id = new.file_id), 0),
        failed = failed + (new.error IS NOT NULL) * coalesce((SELECT missing = 0 FROM files WHERE id = new.file_id), 0)
    WHERE id = 1 AND new.file_id < cur_analysis;
END;

CREATE TRIGGER counts_analysis_replaced BEFORE INSERT ON analysis
WHEN EXISTS (SELECT 1 FROM analysis WHERE file_id = new.file_id)
BEGIN
    UPDATE counts SET
        analyzed = analyzed - coalesce((SELECT missing = 0 FROM files WHERE id = new.file_id), 0)
            * (SELECT count(*) FROM analysis WHERE file_id = new.file_id AND error IS NULL),
        failed = failed - coalesce((SELECT missing = 0 FROM files WHERE id = new.file_id), 0)
            * (SELECT count(*) FROM analysis WHERE file_id = new.file_id AND error IS NOT NULL)
    WHERE id = 1 AND new.file_id < cur_analysis;
END;

CREATE TRIGGER counts_analysis_updated AFTER UPDATE OF error, file_id ON analysis
WHEN old.error IS NOT new.error OR old.file_id IS NOT new.file_id
BEGIN
    UPDATE counts SET
        analyzed = analyzed
            - (old.file_id < cur_analysis) * (old.error IS NULL) * coalesce((SELECT missing = 0 FROM files WHERE id = old.file_id), 0)
            + (new.file_id < cur_analysis) * (new.error IS NULL) * coalesce((SELECT missing = 0 FROM files WHERE id = new.file_id), 0),
        failed = failed
            - (old.file_id < cur_analysis) * (old.error IS NOT NULL) * coalesce((SELECT missing = 0 FROM files WHERE id = old.file_id), 0)
            + (new.file_id < cur_analysis) * (new.error IS NOT NULL) * coalesce((SELECT missing = 0 FROM files WHERE id = new.file_id), 0)
    WHERE id = 1;
END;

-- A direct delete (its file still there). The cascade from a file's delete is skipped: `counts_files_deleted` took it.
CREATE TRIGGER counts_analysis_deleted AFTER DELETE ON analysis
WHEN EXISTS (SELECT 1 FROM files WHERE id = old.file_id)
BEGIN
    UPDATE counts SET
        analyzed = analyzed - (old.file_id < cur_analysis) * (old.error IS NULL)
            * coalesce((SELECT missing = 0 FROM files WHERE id = old.file_id), 0),
        failed = failed - (old.file_id < cur_analysis) * (old.error IS NOT NULL)
            * coalesce((SELECT missing = 0 FROM files WHERE id = old.file_id), 0)
    WHERE id = 1;
END;

CREATE TRIGGER counts_analysis_missing AFTER UPDATE OF missing ON files
WHEN old.missing IS NOT new.missing
BEGIN
    UPDATE counts SET
        analyzed = analyzed + ((new.missing = 0) - (old.missing = 0))
            * (SELECT count(*) FROM analysis WHERE file_id = new.id AND error IS NULL),
        failed = failed + ((new.missing = 0) - (old.missing = 0))
            * (SELECT count(*) FROM analysis WHERE file_id = new.id AND error IS NOT NULL)
    WHERE id = 1 AND new.id < cur_analysis;
END;

-- The write queue's family. Its cascade (a file's delete) needs no order: nothing here depends on the file's presence.
CREATE TRIGGER counts_writes_inserted AFTER INSERT ON file_writes BEGIN
    UPDATE counts SET
        writes = writes + 1,
        writes_failed = writes_failed + (new.error IS NOT NULL),
        writes_left = writes_left + (new.attempts < 5 AND (new.error IS NULL OR new.temp IS NOT NULL))
    WHERE id = 1 AND new.file_id < cur_writes;
END;

CREATE TRIGGER counts_writes_updated AFTER UPDATE OF attempts, error, temp, file_id ON file_writes
WHEN old.attempts IS NOT new.attempts OR old.error IS NOT new.error OR old.temp IS NOT new.temp OR old.file_id IS NOT new.file_id
BEGIN
    UPDATE counts SET
        writes = writes - (old.file_id < cur_writes) + (new.file_id < cur_writes),
        writes_failed = writes_failed - (old.file_id < cur_writes) * (old.error IS NOT NULL)
            + (new.file_id < cur_writes) * (new.error IS NOT NULL),
        writes_left = writes_left
            - (old.file_id < cur_writes) * (old.attempts < 5 AND (old.error IS NULL OR old.temp IS NOT NULL))
            + (new.file_id < cur_writes) * (new.attempts < 5 AND (new.error IS NULL OR new.temp IS NOT NULL))
    WHERE id = 1;
END;

CREATE TRIGGER counts_writes_deleted AFTER DELETE ON file_writes BEGIN
    UPDATE counts SET
        writes = writes - (old.file_id < cur_writes),
        writes_failed = writes_failed - (old.file_id < cur_writes) * (old.error IS NOT NULL),
        writes_left = writes_left - (old.file_id < cur_writes) * (old.attempts < 5 AND (old.error IS NULL OR old.temp IS NOT NULL))
    WHERE id = 1;
END;

-- The retry family: the import's failure rows that the pass tries again by itself (none yet: the import stores retry 0).
CREATE TRIGGER counts_retry_inserted AFTER INSERT ON file_failures BEGIN
    UPDATE counts SET failed_retryable = failed_retryable + (new.pass = 'import' AND new.retry <> 0 AND new.hidden = 0)
    WHERE id = 1 AND new.file_id < cur_retry;
END;

CREATE TRIGGER counts_retry_updated AFTER UPDATE OF pass, retry, hidden, file_id ON file_failures
WHEN old.pass IS NOT new.pass OR old.retry IS NOT new.retry OR old.hidden IS NOT new.hidden OR old.file_id IS NOT new.file_id
BEGIN
    UPDATE counts SET failed_retryable = failed_retryable
        - (old.file_id < cur_retry) * (old.pass = 'import' AND old.retry <> 0 AND old.hidden = 0)
        + (new.file_id < cur_retry) * (new.pass = 'import' AND new.retry <> 0 AND new.hidden = 0)
    WHERE id = 1;
END;

CREATE TRIGGER counts_retry_deleted AFTER DELETE ON file_failures BEGIN
    UPDATE counts SET failed_retryable = failed_retryable
        - (old.file_id < cur_retry) * (old.pass = 'import' AND old.retry <> 0 AND old.hidden = 0)
    WHERE id = 1;
END;

-- seeds
INSERT INTO meta(key, value) VALUES ('borders_version', 0);
INSERT INTO meta(key, value) VALUES ('catalog_id', lower(hex(randomblob(16))));
INSERT INTO meta(key, value) VALUES ('held_exts', '');
INSERT INTO meta(key, value) VALUES ('import_version', 0);
-- The newest `files_log` seq a prune has deleted (3.7, `Catalog::prune_files_log`): a client whose list is at a number at or
-- above it has every change after that number in the log. 0 until the first prune.
INSERT INTO meta(key, value) VALUES ('log_horizon', 0);
INSERT INTO meta(key, value) VALUES ('pairing_epoch', 0);
INSERT INTO meta(key, value) VALUES ('pairing_version', 1);
INSERT INTO meta(key, value) VALUES ('seq', 0);
-- How many Retries of a pass's failed files have been made (`relist_failures`): a pass's failures found before one are
-- not recorded after it (`Catalog::record_failures_since`).
INSERT INTO meta(key, value) VALUES ('failure_retries', 0);
INSERT INTO meta(key, value) VALUES ('taken_zone', '');
INSERT INTO meta(key, value) VALUES ('thumbs_version', 0);
INSERT INTO meta(key, value) VALUES ('vacuum_owed', 0);
INSERT INTO meta(key, value) VALUES ('written_by', '');
-- The counts row of the empty catalog: every count 0, every family idle (2^62). `counts` is not a meta key, so its seed
-- stands on its own.
INSERT INTO counts(id, files, present, pending, borders_due, analyzed, failed, failed_retryable, writes, writes_failed,
    writes_left, cur_files, cur_analysis, cur_writes, cur_retry, bulk)
VALUES (1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4611686018427387904, 4611686018427387904, 4611686018427387904,
    4611686018427387904, 0);

-- ---------------------------------------------------------------------------------------------------------------------
-- Duplicate-status stamps (6.5, D27). A present file is a duplicate by its hash when its run's `present` is 2 or more
-- (`query`'s `hash_run`). So within a run, a present file's status flips only at the crossings 1 -> 2 (the one present
-- file, and the one that came present, both become duplicates) and 2 -> 1 (the one left is no longer one). Both are
-- found in O(1): a run of one present file has it as `present_xor`. Each stamps `files.changed` on those files, as the
-- other stamps do. A missing file's status flips at 0 <-> 1 and is not stamped: the lists show present files only, and a
-- file that comes back is stamped by its own change (`files_source_changed`). A crossing inside one statement (a
-- re-analysis's remove-then-add) can stamp a partner whose status ends as it was: a stamp is a superset of the flips.
-- The pairs (PDQ) are not stamped here: their stamps come with `pdq_near` (5.0).
CREATE TRIGGER hash_runs_status_up AFTER UPDATE OF present ON hash_runs
WHEN old.present = 1 AND new.present = 2
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq')
    WHERE id IN (old.present_xor, (old.present_xor | new.present_xor) - (old.present_xor & new.present_xor));
END;

CREATE TRIGGER hash_runs_status_down AFTER UPDATE OF present ON hash_runs
WHEN old.present = 2 AND new.present = 1
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.present_xor;
END;

-- ---------------------------------------------------------------------------------------------------------------------
-- The borders' snapshot stamp (plan 4.2, D6). A file whose borders become due (`borders_due` from 0 to 1) is stamped as
-- changed at a new change number, as `files_pending_stamp` stamps a file that becomes due. So a borders row that became
-- due after a cursor's start (S0) carries a change number past S0, and the cursor skips it (cursors.rs): the borders
-- total is then exact. A row already due (`borders_due` 1 before the write) is not stamped again.
CREATE TRIGGER files_borders_stamp AFTER UPDATE OF borders_due ON files
WHEN old.borders_due IS NOT 1 AND new.borders_due = 1
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET seq = (SELECT value FROM meta WHERE key = 'seq'), changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.id;
END;

-- ---------------------------------------------------------------------------------------------------------------------
-- write-back follow-ups (outbox and allowlist worker)

-- The roots due for a probe (`DUE_ROOTS`: due at or before the time, or past the horizon, `ORDER BY recheck_at, root_id`)
-- are read by their recheck time
-- (write-back follow-up C).
CREATE INDEX write_parked_roots_recheck ON write_parked_roots(recheck_at);

-- A file that goes missing or present again, or whose link moves to another folder or is new, unparks its queued writes
-- (write-back follow-up B). A job parked on its old folder is offered at once; if its folder is away, the write parks it
-- again (`park_write`), on the folder of the file's link as it is now.
CREATE TRIGGER files_unpark_writes AFTER UPDATE OF missing ON files
WHEN old.missing IS NOT new.missing
BEGIN
    UPDATE file_writes SET parked_folder = NULL WHERE file_id = new.id AND parked_folder IS NOT NULL;
END;

CREATE TRIGGER links_unpark_writes AFTER UPDATE OF folder_id ON links
WHEN old.folder_id IS NOT new.folder_id
BEGIN
    UPDATE file_writes SET parked_folder = NULL WHERE file_id = new.file_id AND parked_folder IS NOT NULL;
END;

CREATE TRIGGER links_unpark_writes_new AFTER INSERT ON links
BEGIN
    UPDATE file_writes SET parked_folder = NULL WHERE file_id = new.file_id AND parked_folder IS NOT NULL;
END;

-- ---------------------------------------------------------------------------------------------------------------------
-- The Upgrade (BOUNDED_MEMORY_PLAN 2.5, D8, D20), appended as a section of its own.
--
-- The two stamps below stand down while an Upgrade pass runs: its Pass A and B set `counts.bulk` inside their transaction
-- (`upgrade.rs`), and nothing else sets it. Each is the trigger above with the `bulk` condition added, as a DROP and a CREATE.
DROP TRIGGER files_pending_stamp;
CREATE TRIGGER files_pending_stamp AFTER UPDATE OF pending ON files
WHEN old.pending = 0 AND new.pending <> 0 AND (SELECT bulk FROM counts WHERE id = 1) = 0
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET changed = (SELECT value FROM meta WHERE key = 'seq'), seq = (SELECT value FROM meta WHERE key = 'seq')
    WHERE id = new.id;
END;

DROP TRIGGER files_borders_stamp;
CREATE TRIGGER files_borders_stamp AFTER UPDATE OF borders_due ON files
WHEN old.borders_due IS NOT 1 AND new.borders_due = 1 AND (SELECT bulk FROM counts WHERE id = 1) = 0
BEGIN
    UPDATE meta SET value = value + 1 WHERE key = 'seq';
    UPDATE files SET seq = (SELECT value FROM meta WHERE key = 'seq'), changed = (SELECT value FROM meta WHERE key = 'seq') WHERE id = new.id;
END;

-- The Upgrade's step keys (`upgrade.rs`): 2^62 when the step is not due, else `phase << 48 | cursor`. The preparation sets
-- a step's key to 0 when its mark changes and the catalog has rows (else it stays 2^62). Seeded here and never added or
-- deleted at run time.
INSERT INTO meta(key, value) VALUES ('upgrade_import', 4611686018427387904);
INSERT INTO meta(key, value) VALUES ('upgrade_borders', 4611686018427387904);
INSERT INTO meta(key, value) VALUES ('upgrade_taken', 4611686018427387904);
INSERT INTO meta(key, value) VALUES ('upgrade_pairing', 4611686018427387904);
INSERT INTO meta(key, value) VALUES ('upgrade_keys', 4611686018427387904);
INSERT INTO meta(key, value) VALUES ('upgrade_thumbs', 4611686018427387904);
INSERT INTO meta(key, value) VALUES ('upgrade_held', 4611686018427387904);
-- The Upgrade's lease between app instances (D16, in `meta` for now, see `upgrade.rs`): `holder epoch`, '' when free.
-- Bumped by the preparation when the import mark changes (D20): the thumbnail pass's epoch.
INSERT INTO meta(key, value) VALUES ('thumb_epoch', 0);
