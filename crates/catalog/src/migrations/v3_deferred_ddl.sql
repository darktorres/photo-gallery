-- Version 2 to 3: the objects a walk set aside (FAST_FIRST_IMPORT_PLAN step 1). A new table, empty.

-- The indexes a first import's walk dropped for its run, to be made again after it (`deferred::set_aside`): the walk
-- `scan` that set each aside, and the statement that makes it (`sqlite_schema.sql`, as the schema had it). A listed object
-- missing from the file is not drift (`schema::mismatch`). The walk makes them again when it ends; `Catalog::prepare`
-- makes them when that walk's lease is gone (a crash). Not carried: a rebuild makes every object (`rebuild::NOT_CARRIED`).
CREATE TABLE deferred_ddl(
    name TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    sql  TEXT NOT NULL,
    scan INTEGER NOT NULL
);
