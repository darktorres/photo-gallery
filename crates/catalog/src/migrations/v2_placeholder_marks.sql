-- Version 1 to 2: the placeholders pass's marks (D-6). A new table, empty: a volume with no mark is walked once by the
-- next placeholders pass, which marks it, so a migrated catalog needs no row made here.

-- The placeholders pass's marks: a volume whose present files a complete pass checked through change number `through`,
-- at placeholder version `version`. The next pass reads only the volume's files changed since (`cursors::changes_page`).
-- A table of its own, not `meta` rows: `meta`'s keys are the schema's. Derived, not carried: a rebuild drops the marks
-- (`rebuild::NOT_CARRIED`), and the next pass walks each volume once more.
CREATE TABLE placeholder_marks(
    volume  INTEGER PRIMARY KEY REFERENCES volumes(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    through INTEGER NOT NULL
);
