# Plan: shrink the catalog (495 MiB -> about 200 MiB on this library)

> Record: content as of commit `3ee33730`, 2026-11-28.
> Later edits: ae81cd80 (2026-12-07). `pending_for` was deleted in 3ee33730 itself, so where a line below describes it as present, that line is out of date; check each line against the tree.

## Status (2026-11-26)

Status table, added 2026-12-18 (the prose below is the 2026-11-26 record):

| Item | State | Where |
|---|---|---|
| Phases 1 and 2 (indexes, rebuild, `mfolders`, `volumes`) | Built | `d7c09621` |
| Links split (MFT plan step 1) | Built | `ae11be8c` |
| `files.content_gen` | Built | `7a607430` |
| Paged Upgrade and phased rebuild | Built | `8689275a` |
| D1 name order: equivalence key, then exact bytes, volume, file reference | Not built | `grid.rs:275` still orders by `mf.key, path_name_key(l.name), l.id` |
| D1 collision rule (same parent and name key, different identity: record, do not merge) | Not built | `UNIQUE(parent_id, name_key)` at `baseline.sql:326`; merge at `rebuild/folders.rs:121` |
| Verification step 6: benchmarks | Not built | |
| Verification step 7: Linux pass | Not built | |
| Verification step 8: docs (`files_changed`, `order_key`) | Not built | `SCAN_OPTIMIZATION_PLAN.md:1019` and `DECODE_ONCE_PLAN.md:860` still name `files_changed` |
| G3 re-measure on today's layout | Not built | Verification step 4 (`dbstat`) |

**Phases 1 and 2 are built** (uncommitted when this was written; committed the same day in d7c09621). Later commits built more on top, which this Status does not list: the MFT plan's step 1 (the files/links split, ae11be8c, 2026-12-03), `files.content_gen` (7a607430, 2026-12-03), and the bounded-memory plan's paged Upgrade and phased rebuild (8689275a, 2026-12-01), and the gates ran on a scratch copy of the owner's
catalog (715,152 files; a read-only `VACUUM INTO` copy, carried by this build's rebuild):

- **G1 passes.** `crates/catalog/examples/name_index_probe.rs`, release build, each side's better of two alternated runs
  (warm cache): the expression index against `(mid, missing, name)` takes 0.99x the time for 100,000 inserts and 1.23x
  for 200,000 pinned lookups (1.48 s against 1.21 s); its build was not slower. The bar was 2x.
- **G2 changed the table** (Gates, G2's result): NTFS's upcase is Unicode 5.1's, round-trip mappings only.
- **G3** (measured before the links split, ae11be8c, which changed this layout): the carried file was 192.7 MiB after its owed `VACUUM` (D6), from 426.3 MiB: `files` 72.7, `files_mn` 39.3,
  `analysis` 36.4, the identity index 12.3, `files_fm` 10.0, `files_seq` 8.2 (the files side 142.5, against about 149
  expected), `analysis_borders_due` 8.1, `hashes_owed` 5.5. The grid's, the count's and the pairing probe's plans are
  the pinned ones (the plan tests in `browse/read/tests.rs` and `pair.rs`); no sorter.
- **G4 passes.** `real_names_sort_and_scope_as_the_reference` on the carried copy: 68 adjacent pairs of the 715,152
  names changed order, every one a `_` now after the letters; the grid's SQL order equals the Rust sort; every folder
  in every scope agrees with the reference match.
- **The rehearsal** (`crates/catalog/tests/rehearsal.rs`, strengthened: `integrity_check` with the functions, exact
  sequences) passes on the copy: every row carried, the foreign keys whole, the upgrade 32 s in a debug build.

Still open: the Linux pass (Verification, step 7), the benchmarks (step 6: the bench data is regenerated under
`v1-windows-rules`), and the docs of Verification step 8 other than this one. What was built differs from the text
below in these points, each decided while building:

- **No version is bumped** (the rule, which covers every versioned thing before the first release except the catalog's schema, which is raised with each migration, is in
  `crates/model/src/versions.rs`). `KEY_ALGO_VERSION` is 1 (it was 2 before this plan) and the bench layouts stay `v1`.
  A catalog of the earlier keys still recomputes them: its `key_version` mark carried the toolchain's Unicode version,
  this build's carries the upcase table's hash. The bench data is made again under the same name
  (`bench_data.py --replace`), and `bench.py` replaces the container's copy when its stamp differs.
- **No `exts` table.** An extension's code is its position in `pg_model::media::EXTENSIONS`, a table that is only ever
  appended to (`Ext::code`, pinned by a test), so a later build's code past this build's table is an extension it
  doesn't hold (`lifecycle::mark_unheld_missing`). A table of names in the catalog would cost a join on every grid read
  for nothing a fixed list doesn't give; the SQL that shows a name uses the registered `pg_ext(code)`.
- **`analysis.codec`.** A video's codec was stored in `analysis.format`, which `format_at` then misread as an unknown image
  format (an existing bug). `format` is now an image's `Format::code` (NULL for a video), and `codec` a video's text.
- **The folder index is `links_fm (folder_id, mid, missing)`** on `links` (it was `files_fm` before the links split, ae11be8c), not `(folder_id, missing)`: its leading pair is the composite foreign
  key's child index, which SQLite needs to check a folder's update or delete without a scan.
- **The composite foreign key is `ON UPDATE CASCADE`**: a folder moved to another merged folder (`recompute_keys`)
  carries its links' `mid` in the same statement.
- **`path_name_key` is registered by `bring_to` too**, so every connection that makes the schema or migrates it has it;
  `schema::register` (`crates/catalog/src/schema.rs:396`, which `core.rs` imports) takes the rules, and `core::read_only` registers it on the readers. The Python tools register it
  through `tools/pgtools.py` (`register_catalog_functions`), `bench_data.py` before its `VACUUM INTO` (which remakes the
  indexes) as well as `grow_catalog.py`.
- **`thumb_sources` joins `volumes`** (its `volume` is the serial), so the thumbnail pass's volume filter seeks the serial
  and then the identity index; `+volume` keeps the since-checkpoint read on `files_seq`.
- **The carry's conversions are expressions** (`rebuild::converted`), one per retyped or new column, each reading both
  the old shape and this one, so one copy path serves the earlier layout and a drift of this one. `volumes` is made from
  the old serials when the old file has no such table; `mfolders` is one placeholder row the copied folders hold until
  the phased rebuild's `copy:keys` step sets each folder's key, before any link is copied (`crates/catalog/src/rebuild/folders.rs`; `recompute_keys` is test-only). An old extension name this build doesn't hold is stored as -1 and its
  file is missing.
- **`crates/model/tests/reference_keys.tsv` is kept as the record of the old keys**, not re-pinned: `rules_reference.rs`
  checks that the fold changed exactly for the characters the upcase table explains, and counts the order changes.
- **`stmt_journal_probe` is brought to this layout** (the writer's statements, the walk's seen set in place of
  `last_scan`), as Phase 1 asked.

The plan was written on 2026-11-19, against a catalog of schema v20 with a migration chain. The version of 2026-11-25
re-based it on the code of that day:

- **No migrations.** The chain was baked into one baseline (`crates/catalog/src/baseline.sql`, `BASELINE_SCHEMA = 1`,
  `MIGRATIONS` empty), and the baseline is edited in place until the first release (`RELEASED` empty,
  `crates/catalog/src/classify.rs`). There is no back-compat (`docs/plans/HEADLESS_SESSION_PLAN.md`, decisions). So
  "v21", "v22", `TO_21_...`, the `autoincrement.rs` rebuild pattern (the file is gone), `FOREIGN_KEYS_OFF_FROM` and the
  `pre-vN.bak` backup are all replaced by baseline edits. A catalog of the earlier layout takes `classify`'s
  `RebuildCarry`, whose carry converts its rows (D5). Superseded: `crates/catalog/src/baseline.sql` is frozen at version 1 (its header), and each later layout change is a migration (`crates/catalog/src/schema.rs`); `CATALOG_SCHEMA_VERSION` is 7 (`crates/model/src/versions.rs:67`).
- **The folder keys moved since.** `folders` is now `(path, path_key UNIQUE)`, with no `match_key` (`KEY_ALGO_VERSION = 1`,
  `crates/model/src/versions.rs`): `path_key` is the folder's identity, one row per spelling in any case under the
  Windows rules, and the drive-free key that `order_key` followed is now `mfolders.key`.
  The `key_version` mark and its recompute exist (`lifecycle::set_key_version`, `recompute_keys`, now test oracles; the mark is
  `KEY_ALGO_VERSION` plus the hash of the case-mapping table (`pg_model::upcase::TABLE_HASH`, `crates/catalog/src/types.rs:374-378`). This plan's `mfolders.key` is today's `match_key`, and its
  name key replaces the toolchain's case folding in all three keys (D1).
- **`files.rotation` is `files.turns`** now; the analysis keeps `rotation` (the turns it was decoded with).
- **The thumbnail cache no longer attaches the catalog** on its production path (`crates/thumbs/src/pending.rs` merges two
  streams). The legacy `pending_for` (`crates/thumbcache/src/reader.rs`) was the last to; 3ee33730 (2026-11-28) deleted it, so none does now, and
  `docs/plans/BOUNDED_MEMORY_PLAN.md` step 4.6 named the deletion; it is done.
- **Later decisions that change the target** (2026-11-25, `docs/plans/NTFS_MFT_SCAN_PLAN.md` Catalog, adopted by the
  user): **a row per link** (a `links` table takes each file's folder, name, ext and order key) and **volume-relative
  paths** (a `volumes` table; drive letters are never stored). The order was fixed (it has run: Phase 2 and the MFT plan's step 1, ae11be8c, are built, and so are the bounded-memory plan's Phase 2 pieces): this plan's Phase 2 lands first, then
  the MFT plan's step 1, then the bounded-memory plan's Phase 2 (its Q-N3). So Phase 2 below targets the `files` layout from before the links split, and
  the MFT plan's step 1 then moves `mid`, `name`, `ext` and `files_mn` to `links` (D7).
- **One `volumes` table for both plans** (D8): the interning of Phase 2, which the MFT plan's step 1 extends.
- **Two other plans touch this one's decisions:** the bounded-memory plan's ChangeFeed (step 7.1) reads `files.changed`
  in order, which D2's dropped index served; and the MFT plan's `content_gen`, which D4's staleness rule must absorb.
  Both are reconciled below.

The measurements below (Context, Expected result, Evidence) were taken on 2026-11-19 at schema v20. The layout they
measured is the same in every part this plan changes (the `files` columns and indexes, `analysis`), except the folder
keys, so they still stand; G3 re-measures the result.

## Context

The user's catalog (`D:\PhotoGallery\home\catalog\catalog.sqlite`, 495 MiB (519 MB), 715,051 files, 334 folders, 1 volume, schema v20
when measured, `path_rules = windows`) was analysed with `dbstat` (file 495.1 MiB; 155 pages are pointer-map pages because
`auto_vacuum = incremental`; `freelist_count` 0):

| Object                                          | MiB             | Note                                  |
|-------------------------------------------------|-----------------|---------------------------------------|
| `files` table                                   | 186.8           | 237 B/row; `order_key` is 117 B of it |
| `files_order` index                             | 104.1           | `order_key` again                     |
| `analysis` table                                | 56.6            | 56 B/row, 26 columns; 14 MiB unused   |
| `files_folder` (folder_id, name)                | 43.6            | duplicates the name                   |
| `UNIQUE(volume, file_ref)`                      | 25.2            |                                       |
| `files_ref`                                     | 16.2            |                                       |
| `analysis_borders_due`                          | 10.6            | transient (712,576 rows due)          |
| `files_changed` / `files_seq` / `files_present` | 9.3 / 9.3 / 8.4 |                                       |
| `analysis_file_hash` + `analysis_pixel_hash`    | 8.0 + 8.0       | index only NULLs today                |
| `hashes_owed`                                   | 7.1             | transient queue                       |
| unused space inside pages                       | about 75        |                                       |

When measured, `order_key` = folder key (lowercase folder path, 32.6 B, repeated per file) + `0x00` + lower(name) +
`0x00` + exact name. Today it is the folder's `match_key` plus the name in the same form.

**Constraints from the user:** churn and compatibility are not a concern; pick the most proper design. The software will
also run on Linux and maybe macOS, so name-equivalence rules follow `PathRules` (`crates/model/src/rules.rs`), never a
hardcode. Names are canonical WTF-8 bytes (`crates/model/src/name.rs`): an unpaired Windows surrogate or a Linux stray
byte is kept as bytes, and two names are equal exactly when their bytes are.

**Coming growth, not reducible here:** the hashes pass fills `file_hash` (32 B), `pixel_hash` (16 B) and `pdq_dihedral`
(128 B) per image. Simulated: `analysis` goes 43 -> 180 MiB, plus about 45 MiB of hash indexes and 30 MiB of
`placeholders`, minus the 18 MiB of transient queues.

## Design decisions

### D1. The name key: identity, equivalence and order are three things

- **Identity** is exact bytes, always (pairing, `replaced_by`, `unchanged`, `file_by_location`'s final check; it was `file_by_path` until 85ae532f).
- **Equivalence** (when two names are the same name) is the OS's, so it is `PathRules`'s: Windows = the NTFS upcase
  comparison; Posix = exact bytes (`IMG.jpg` and `img.jpg` are two files); macOS and ext4 casefold become new rules later.
- **Order** is the catalog's canonical name order: the byte order of the equivalence key, then the exact name bytes, the volume and the file reference, not the row id (decided 2026-12-07; not built yet: `grid.rs:278` still orders by `mf.key, path_name_key(l.name), l.id`). Locale-aware,
  natural-number order (ICU4X) is a presentation feature for the view layer, not part of storage and not in this plan.
  **Update (2026-12-11):** the folder tree shows siblings in the user's Windows collation (a display order, the upcase key
  still breaks ties). The grid stays in storage order; a locale-keyed grid index is deferred. See
  `docs/plans/FOLDER_NAME_ORDER_PLAN.md`.

**Mechanism: an expression index on a registered deterministic function.** `files.name` stays `BLOB` (exact bytes). A
function `path_name_key(name BLOB) -> BLOB`, built per `PathRules`, is registered on every catalog connection beside
`pg_query::register_functions` and the `rarray` module (`schema::register`, `crates/catalog/src/schema.rs:396`, with the connection's
rules passed in), with the deterministic flag. The index is `files_mn(mid, missing, path_name_key(name))`. As built, the name is `links.name` and the index is `links_mn ON links(mid, missing, path_name_key(name))`; `path_name_key` is registered inside `pg_query::register_functions` (`crates/query/src/lib.rs:526-528`). The key exists
only in the index; the table keeps the name once.

- **Windows key:** each UTF-16 unit mapped through an **embedded, versioned upcase table** generated from the Unicode
  data (BMP only, like `$UpCase`; supplementary letters are left as they are), then encoded as WTF-8. The table is not the
  running OS's `RtlUpcaseUnicodeChar` (`BOUNDED_MEMORY_PLAN.md` step 1.6, collation; it varies by Windows build and
  cannot run in the Linux CI), not the volume's `$UpCase` (not openable unprivileged, `BOUNDED_MEMORY_PLAN.md` §5), and
  not the toolchain's case folding that today's keys use (it moves with the Rust toolchain's Unicode version). The
  embedded table is deterministic across machines and testable on Linux. Its hash is the version stamp. The
  bounded-memory plan keeps the same table for its journal code (§1.6).
- **Order consequence:** the key's byte order is code-point order, which differs from NTFS's UTF-16-unit order only for
  supplementary letters against U+E000..U+FFFF. The catalog's order has to be deterministic and consistent with the
  equivalence, not equal to NTFS's. Visible difference from the lowercase key: upcase order puts `[ \ ] ^ _` after the
  letters, lowercase order puts them before.
- **Posix key:** the identity function (exact bytes). The index then holds the name bytes once, and the 65 MiB that a
  stored key would add on Posix rules never appears.
- **Folder keys use the same mapping.** `folders.path_key` and `mfolders.key` (which replaced `folders.match_key`) map each part through the rules' name key instead of today's lowercase, so a folder and a file are one
  name under the same rule NTFS applies. (This text first said `ς`/`σ` are one name on NTFS; gate G2 showed they are
  not: NTFS keeps only uppercase mappings that round-trip, and `Σ` lowercases to `σ`.) The keys stay stored byte keys
  (334 rows), so `prefix_upper_bound` subtree ranges work unchanged.
- **Collisions (decided 2026-12-07).** A collision at a place (the same parent and name key on the same volume, with a different directory identity) is recorded and not merged. Equal keys on different volumes are not a collision: they are different places, merged under the merged folder key (`mfolders`). A link needs no rule, since it is one name of one file.
- **Version stamp:** the `key_version` mark exists (`KEY_ALGO_VERSION`; `set_key_version` and `recompute_keys` are `#[cfg(test)]` oracles in
  `crates/catalog/src/lifecycle.rs`). Its value becomes the embedded table's hash plus a key-format number, in place of
  the toolchain's Unicode version. When it differs on open, the Upgrade's Keys step (`crates/catalog/src/upgrade.rs`, in paged batches) rewrites the folder keys, then
  `REINDEX links_mn` runs (`crates/catalog/src/upgrade.rs:612`), before any other use. SQLite treats an index built under a different function or collation as
  corrupt (ICU README, section 3.3). `recompute_keys` today holds every folder in RAM and runs in one transaction; the
  bounded-memory plan's step 2.5 pages it.
- **Connections without the function:** measured on SQLite 3.54.1: they read everything, also through `ATTACH` and the
  views, and a lookup that uses only the `(mid, missing)` prefix works; they cannot write the table, run
  `integrity_check` or `REINDEX` (`unknown function: path_name_key()`); `quick_check` passes. So: register it on every
  catalog connection (`Catalog` and `Reader`), on any thumbnail-cache connection that still attaches the catalog (only
  the legacy `pending_for`, which 3ee33730 deleted), and in the Python tools that write `files`
  (`tools/profiling/bench_data.py`, `tools/profiling/pairing/grow_catalog.py`). Add a test that opens the catalog without
  the function and checks that every statement a reader without it runs plans without a write to the index.
- **Equality in SQL:** the column is BINARY, so `name = ?` is exact bytes. The pairing name lookup (today
  `folder_id = ? AND name = ? AND id <> ?`, `crates/catalog/src/pair.rs`) becomes
  `INDEXED BY files_mn ... WHERE mid = ? AND missing = ? AND path_name_key(name) = ? AND name = ? AND id <> ?`: the index
  finds the equivalence class (case variants on Windows), the residual `name = ?` makes it exact. As built (on `links`, `pair.rs:868-892`) the lookup is `links l INDEXED BY links_mn`, `WHERE l.mid = ? AND l.missing IN (0, 1) AND path_name_key(l.name) = path_name_key(?) AND l.folder_id = ? AND l.name = ?`. `file_by_location`
  (`crates/catalog/src/lookup.rs`, documented case-insensitive on Windows, case-exact for the name today) becomes a probe
  on the key plus the rules' folder check.

**Rejected alternatives (each with its reason):**

- `NOCASE`/`lower()`: ASCII only (sqlite.org/datatype3.html, section 7). ICU extension: locale order (CLDR) rather than the
  filesystem's rule, an optional build, and an OS-provided ICU that changes silently invalidates the index.
  sqlean `text_nocase`: simple folding over the BMP only, an extension DLL on every connection, no WTF-8.
- A registered collation with `name` as `TEXT`: names with unpaired surrogates or stray bytes cannot be TEXT, and the fork's
  collation callback converts through `String::from_utf8_lossy` (`rusqlite .../src/collation.rs:79-83`), which would merge
  distinct names. A mixed TEXT/BLOB column was considered and not needed.
- A stored key column (with the sparse NULL trick): with upcase keys most names differ from their key, so it costs +31.8 MiB
  for the name part (measured: 110.3 vs 78.5 MiB) and doubles on Posix. It is the fallback if the gate G1 fails.
- Keeping the toolchain's case folding: its result moves with the Rust toolchain's Unicode version, so every toolchain
  update that changes Unicode recomputes every key (today's `key_version` rule), and it is a lowercase, not NTFS's upcase.

### D2. Drop the `files_changed` index (9.3 MiB; column and triggers stay)

No production SQL reads through it today: the one range read is a test helper (`test_support.rs`,
`WHERE changed > ?1 ORDER BY id`; as built, `WHERE max(l.changed, f.changed) > ?1 ORDER BY l.id` over `links` joined to `files`, `test_support.rs:234-238`), which becomes a scan. **DECIDED by the owner (2026-11-19): drop it now and recreate it
later in the plan that needs it.** This reverses `docs/plans/SCAN_OPTIMIZATION_PLAN.md` D1 ("keep it", decided
2026-11-15), whose reason was a planned resync reader.

Two plans now owe it back, whichever lands first:

- the web client: `docs/webclient/WEB_CLIENT_DESIGN.md` (the Delta request and the changes cursor) reads "rows with
  `changed` > S via the `files_changed` index". Measured on the real catalog: 0.07-0.12 ms with the index, about 310 ms as
  a full table scan;
- `docs/plans/BOUNDED_MEMORY_PLAN.md` step 7.1, the paged ChangeFeed over `(changed, id)`.

Each adds `CREATE INDEX files_changed ON files(changed)` (about 0.5 s to build on 715k rows, 8-9 MiB) to the baseline
with its change, and says so. Record that in both and update the wording (Verification, Docs).

### D3. The hash indexes become partial, not dropped

`WHERE col IS NOT NULL`. EXPLAIN-verified on SQLite 3.54.1: `file_hash = ?` (the trigger probes of
`docs/plans/DECODE_ONCE_PLAN.md` Phase 4) and `file_hash > ?` use the partial index with no `IS NOT NULL` term. The
bounded-memory plan's `hash_runs` triggers (its D27) probe the same way. Dropping them outright is a measured follow-up
after the hashes pass.

### D4. `analysis` keeps its own `size`/`mtime`/`rotation`/`kind`

A single `source_seq` would save 13.5 MiB (43.0 -> 29.5, measured) plus about 8 MiB once `placeholders` fills, but
staleness is deliberately a by-value comparison of the file's stat triple in every store that derives something from a
file: `analysis` (`stale!()`, `crates/catalog/src/sql.rs`, and the analysis triggers in `baseline.sql`), `placeholders`,
`file_failures`, and the thumbnail cache's own file (`thumbs.sqlite`, its `Source`). A revision counter would couple that
file to the catalog's counter (`files.seq` also moves for unrelated reasons), so the cache could no longer survive a
catalog rebuild on its own evidence, and moving only `analysis` would leave two staleness schemes.

**`content_gen` (2026-11-25).** The MFT plan adds `files.content_gen`, bumped by an external data-change reason from the
journal, so a rewrite that restores size and mtime is caught. It is added to the triple, not put in its place: the
stores compare (size, mtime, rotation or turns, kind, content_gen). As built (7a607430, 2026-12-03), `files.content_gen` goes up on each change of size or mtime (the `links_file_*` triggers) and on each write the app makes to the file, with no journal reason; `analysis` compares it, and so does the thumbnail cache's `Source` (mtime, rotation, content_gen; no size or kind); `placeholders` and `file_failures` have no column. A catalog carried by a rebuild keeps `content_gen`
verbatim, so the cache still survives the rebuild on its evidence. A catalog made again starts every file at 1: an old
cache entry then matches only when size, mtime and the generation all agree, which is the by-value rule's own case.
`docs/plans/NTFS_MFT_SCAN_PLAN.md` (content generation) says the same.

### D5. Landing: baseline edits, carried by the rebuild

- **Both phases are edits to `crates/catalog/src/baseline.sql`.** Phase 1 changes indexes only and can land on its own,
  at any time. Phase 2 lands before the MFT plan's step 1 and the bounded-memory plan's Phase 2 (their order, Status),
  so they write their statements against its layout.
- **A catalog of the earlier layout** takes `classify`'s `RebuildCarry`: a fresh catalog in the new layout, and the old
  rows carried into it. For Phase 1 the plain carry is enough (the tables keep their columns). For Phase 2 the carry must
  convert (Phase 2, Rebuild path): the same "converted tables" notion the MFT plan's step 1 needs for its split (its
  §5.7, "The carry", of the MFT plan, which was rewritten in ae81cd80 and has no item 8). It is built once, here.
- **What the other plans keep using:** the bounded-memory plan ranges over the folder key in steps 3.6 (now moot: the command line is gone), 4.1 and 7.4, which
  become `mfolders.key` ranges and `(mid, path_name_key(name))` probes. Its 2026-11-07 anchors, `unpaired_anchor` and
  removal masks are gone (its D9 and D34), so nothing else maps.

### D6. Compaction

A rebuild writes a fresh file, but not a compact one: the carry fills the indexes row by row (in id order, not key
order), and the key recompute moves every file's index entries. As built (8689275a), the indexes are set aside during the copy and made from their saved text afterwards, and the folder keys are made before any link is copied, so no index entries move. Measured on the owner's catalog (2026-11-26): 213.9 MiB
carried, 22.7 MiB of it unused inside pages; a `VACUUM` (3.6 s; it copies each index in key order) makes it 192.7 MiB
with 1.6 MiB unused. So a rebuild that carried rows sets `meta.vacuum_owed` (not as built: the copy keeps the new file's own mark, 0 with incremental auto-vacuum, and `bring_to` sets it only for a file made without incremental auto-vacuum), and the start's `lifecycle::vacuum_if_owed`
runs it (under the rebuild's exclusive hold, with `VACUUM_ROOM`; a failure keeps the mark for the next start, where a
failure inside the rebuild would carry nothing). `MIGRATION_ROOM` stays for what else sets it. After
the borders and hashes passes free their queues (10.6 + 7 MiB) and `analysis` grows (about 15 MiB unused), another
compaction is wanted: add an automatic trigger when free pages pass a threshold (no periodic trigger exists;
`Catalog::shrink` in `crates/catalog/src/removal.rs` only runs `incremental_vacuum` after removals).

### D7. With links, the name index moves (the MFT plan's step 1)

After this plan, the MFT plan's step 1 splits `files` into `files` (identity and per-file data) and `links` (folder, name,
ext, order). Under that split:

- `mid`, `name` and `ext` move to `links`, with the composite foreign key `(folder_id, mid) → folders(id, mid)`;
- `files_mn` becomes `links_mn(mid, path_name_key(name))` on `links` (as built, `links_mn(mid, missing, path_name_key(name))`: a link not seen is deleted only when its file has another present link, and the file's last link is kept as missing; `links_name(folder_id, name)` and `links_file(file_id, missing)` were added). A link row exists only while it is listed (an
  unseen link is deleted, and a file with no link is missing), so the plan's index needs no `missing` term (the built one keeps it);
- the pairing name lookup and `file_by_location` probe `links_mn`;
- `files_fm` (`folder_id, missing`) becomes the links' folder index;
- `files_identity`, `files_seq` and the partial work-list indexes stay on `files`.

Gate G3's figures then split between the two tables; the sum is about the same, since each name is still stored once.

### D8. One `volumes` table

Phase 2 interns the volume: `volumes(id INTEGER PRIMARY KEY, serial INTEGER NOT NULL UNIQUE)`, and `files.volume`
becomes its id. The MFT plan's step 1 extends this same table (`guid_path`, `label`, for the volume-relative paths and
offline volumes) instead of making its own keyed by serial. As built, `volumes` has `label` and `guid_path`, and `folders.volume` and `directories.volume` reference it too (`crates/catalog/src/baseline.sql:291-296, 318, 338`). The 64-bit serial stays the volume's identity
(`FileIdentity::volume: u64`, `crates/model/src/ids.rs`), and the catalog maps serial ↔ id at its edge: the work lists'
`VolumeSet` and the lanes (`crates/library/src/lanes.rs`) keep speaking serials. Clones still copy the serial, so the
duplicate-serial refusal stays.

## Gates: measure these before building Phase 2

- **G1. The Rust key function's cost.** Benchmark `CREATE INDEX`, 100,000 inserts and 200,000 pinned lookups of the real
  function (embedded table, WTF-8) against the exact-bytes index on the scratch copy of the real catalog. The earlier Python
  timings are unusable (per-statement overhead). Accept B when the overhead stays near the C `NOCASE` collation's measured
  +8% / +18% / +19% (for a function call it will be higher; the bar is no more than 2x the exact-bytes index). Otherwise fall
  back to the stored-key column.
- **G2. NTFS on this machine.** In a temp directory create `σ.txt` and `ς.txt` (does the second collide?), `𐐨.txt` and `𐐀.txt`
  (Deseret, supplementary), `İ.txt` and `i̇.txt`, and compare the answers with the embedded table and with
  `RtlUpcaseUnicodeChar`. This writes a few temporary files; run it at the start of implementation.

  **Result (2026-11-26, C:, Windows 10 19045, NTFS):** run over the whole BMP, not only these pairs. A file was made
  for every BMP character in one folder, in code-point order, and a refused create named the character it folds onto:
  973 characters fold. `σ`/`ς`, `𐐨`/`𐐀`, `İ`/`i̇`, `ß`/`ẞ`, `ı`/`I`, `ſ`/`S`, `µ`/`Μ` and `ǅ`/`Ǆ` are all two names.
  The table first generated (Unicode 15.1.0's simple uppercase, 1,190 pairs) folded 217 characters NTFS keeps apart.
  The rule that reproduces all 973 folds, and the character each folds onto, exactly is **Unicode 5.1.0's simple
  uppercase, kept only where the uppercase's simple lowercase is the character back** (973 pairs): a one-way mapping
  (`ς`, `ı`, `ſ`, `µ`, the titlecase digraphs, the Greek symbol forms) and every case pair added from 5.2 on (Latin
  Extended-C's later letters, Georgian Mtavruli, Cherokee small letters, Latin Extended-D) are their own uppercase. The
  table was regenerated so (`tools/gen_upcase.py`, with the rule in its doc). `RtlUpcaseUnicodeChar` was not compared:
  the volume's own answers are what names collide by. Another volume, formatted by another Windows, may carry another
  `$UpCase`; the library's volume (D:) was not probed, since the probe writes files to it.
- **G3. The full `files` side under B** on the scratch copy (the name part alone measured 78.5 MiB, identical to an
  exact-bytes index): expected about 149 MiB, against 156.7 MiB for the lowercase sparse stored key. Also EXPLAIN the grid
  (ascending and descending), the count and the pairing probe on the real data, with no `TEMP B-TREE`.
- **G4. The ordering differences list**: sort the real names by today's key and by the new key and list every position
  where they differ; they must all be of the punctuation, supplementary or `ς` kinds. (The test that lists them,
  `real_names_sort_and_scope_as_the_reference`, accepts a pair whose first differing characters are not both ASCII
  letters or digits, or one name in two cases.)

## Phase 1: indexes (-32 MiB repacked, -41 MiB on today's pages)

An edit to `crates/catalog/src/baseline.sql`; the indexes become:

```sql
CREATE INDEX analysis_file_hash  ON analysis(file_hash)  WHERE file_hash IS NOT NULL;
CREATE INDEX analysis_pixel_hash ON analysis(pixel_hash) WHERE pixel_hash IS NOT NULL;
-- files_ref and files_changed are removed.
```

- **Hash indexes** (-16 MiB now, and no index write per import row): readers are the duplicate counts in
  `crates/catalog/src/dups.rs` (which filter `IS NOT NULL`) and the grid's Duplicates filter (`crates/query/src/lib.rs`,
  the EXISTS forms); writers are the analysis store and the ledger's writes. Add an EXPLAIN pin for both filters and the
  trigger probes.
- **`files_ref`** (-16.2 MiB): keep `UNIQUE(volume, file_ref)`. Pairing tier 2 (`crates/catalog/src/pair.rs`, the two
  statements with `volume IS NOT NULL AND volume <> ? AND file_ref = ?`) would scan without it (311 ms for 2,000
  lookups, about 100x slower). Rewrite it to bind the unseen volumes (all volumes minus `seen`, read once with
  `seen_volumes`; `seen` only grows in a batch, so a stale list is a safe superset, and the Rust `!seen.contains(volume)`
  filter stays) as `volume IN rarray(?)`, as constant SQL, skipping the query when the list is empty. On Linux `volume`
  is a filesystem-UUID-derived id (`crates/platform/src/dir.rs`). Add a plan pin and a 2+ volume pairing test, and a
  tier-2 benchmark (none covers it today).
- **`files_changed`** (D2): change the "edited-index" case of the schema-difference test (`crates/catalog/src/lifecycle.rs`,
  `("edited-index", ...)`) to another index; fix `crates/catalog/examples/stmt_journal_probe.rs` and
  `crates/catalog/examples/pairs_load_probe.rs` where they name dropped indexes (and the long-gone `last_scan` and
  `files_fresh`); update the fixture comment and the `test_support.rs` helper. The trigger `files_changed` and the trigger
  tests are unaffected.
- **Carry:** none needed; the tables keep their columns, so a catalog of the earlier layout is carried plainly.

## Phase 2: rebuild `files` and `folders`, add `mfolders` and `volumes` (about -70 MiB more than an in-place design)

An edit to `baseline.sql`. The layout (today's columns, retyped and re-indexed):

```sql
CREATE TABLE volumes(id INTEGER PRIMARY KEY, serial INTEGER NOT NULL UNIQUE);   -- D8
CREATE TABLE exts(id INTEGER PRIMARY KEY, name BLOB NOT NULL UNIQUE);
CREATE TABLE mfolders(id INTEGER PRIMARY KEY, key BLOB NOT NULL UNIQUE);        -- one row per distinct match key
CREATE TABLE folders(id INTEGER PRIMARY KEY AUTOINCREMENT, path BLOB NOT NULL, path_key BLOB NOT NULL UNIQUE,
                     mid INTEGER NOT NULL REFERENCES mfolders(id), UNIQUE(id, mid));
CREATE TABLE files(id INTEGER PRIMARY KEY AUTOINCREMENT, volume INTEGER REFERENCES volumes(id), file_ref INTEGER,
  created INTEGER, folder_id INTEGER NOT NULL, mid INTEGER NOT NULL, name BLOB NOT NULL,        -- exact bytes
  ext INTEGER NOT NULL REFERENCES exts(id), kind INTEGER NOT NULL CHECK (kind IN (0, 1)), size INTEGER NOT NULL,
  mtime INTEGER NOT NULL, missing INTEGER NOT NULL DEFAULT 0, turns INTEGER NOT NULL DEFAULT 0,
  pending INTEGER NOT NULL DEFAULT 1, seq INTEGER NOT NULL DEFAULT 0, changed INTEGER NOT NULL DEFAULT 0,
  unpaired INTEGER NOT NULL DEFAULT 0,
  UNIQUE(volume, file_ref), FOREIGN KEY(folder_id, mid) REFERENCES folders(id, mid));
CREATE INDEX files_mn ON files(mid, missing, path_name_key(name));  -- grid order (both directions) and the pairing name lookup
CREATE INDEX files_fm ON files(folder_id, missing);                 -- replaces files_folder AND files_present
CREATE INDEX files_seq ON files(seq);                               -- files_to_import (partial) is kept as is
```

As built, the indexes differ from this block: `links_name(folder_id, name)` is the (folder, name) index that `files_fm` was meant to replace (ae11be8c); `files_present_order ON files(volume, file_ref & ...) WHERE missing = 0` serves present files (`crates/catalog/src/work.rs:455`); and `files_to_import` has other columns (`baseline.sql:503`).

- **Why each piece:** `mfolders` holds each match key once (folder rows with equal keys, `D:\x` and `E:\X`, share a
  `mid`, so files interleave by name across drives as today; on this catalog 334 keys, 1:1). It replaces
  `folders.match_key` and its index. The composite foreign key makes the database enforce `files.mid = folders.mid`, the
  denormalisation `files_mn` needs. `kind` 0/1 and `ext` as a small id cost 0-1 byte; `volume` is interned (D8).
  `mfolders` ids are not AUTOINCREMENT (nothing persists a `mid`); say so in the baseline's comment. `order_key` goes:
  the grid orders by `(mfolders.key, path_name_key(name), id)`.
- **Integer codes:** `kind` through the `kind_video!()`/`kind_image!()` macros (`crates/model/src/media.rs`), `stale!()`,
  the triggers that read it and the `thumb_sources` view (about 33 SQL references at the 2026-11-19 count); `ext` as an id
  from `exts` (not a Rust enum order, which would persist); `volume` through `volumes`, touching the work lists'
  `VolumeSet` statements (`crates/catalog/src/work.rs`), the thumbnail candidates, the lanes' volume reads and the scan
  writer. `analysis.kind`/`format` become integers too (measured -6.6 MiB for the table), and so do the enum text columns
  of tables that will grow: `border_sides` (`edge`, `kind`, `class`, `rejected`; 0 rows until the borders pass runs, so
  no size is measurable yet). Bounded or tiny tables (`notices`, `file_failures`, `file_writes`, `ledger_ack`) keep text.
  `pdq_pairs` is already `WITHOUT ROWID`.
- **Indexes removed:** `files_order`, `files_folder`, `files_present`, `folders_match_key` (and Phase 1's `files_ref`,
  `files_changed`). `files_to_import` and `analysis_failed` stay (pinned).
- **Key API** (`crates/model/src/rules.rs`, `name.rs`): replace `PathRules::order_key` by `PathRules::name_key(name, out)`
  (the per-rules key of D1; no leading `0x00`) and the function registration; the folder keys (`path_key`, `match_key`)
  map each part through it; `scope_keys` returns bounds on the folder key: recursive `[key, prefix_upper_bound(key))`
  (empty key: no upper bound), non-recursive `[key, key ++ 0x00)`. `Name::name_key()` for the saved-view sort
  (`crates/catalog/src/browse/views.rs`) and the client's own sorting (`crates/client/src/tree.rs`,
  `crates/model/src/tree.rs`) use the same key, so SQL and Rust agree (test: the SQL order of every real name equals the
  Rust sort). The folder-key builder stays the single source for SQL and the client tree. Replace the per-char lowercase
  in `Name` only where the rules say; keep it for display. `KEY_ALGO_VERSION`'s doc states the new rule; the version is
  not bumped before the first release (`crates/model/src/versions.rs`), and the mark's table hash recomputes the keys.
- **Plan pins (the planner has no statistics):** the grid, count and facet SQL (`crates/catalog/src/browse/read/scope.rs`,
  `grid.rs`, `facets.rs`) read `FROM mfolders m CROSS JOIN files f ON f.mid = m.id WHERE f.missing = 0 AND m.key >= ?lo
  [AND m.key < ?hi] ORDER BY m.key {dir}, path_name_key(f.name) {dir}, f.id {dir}` (`CROSS JOIN` pins `mfolders`
  outer, the idiom the pairing already uses; EXPLAIN-verified: `SEARCH m ... (key>? AND key<?)`,
  `SEARCH f USING COVERING INDEX files_mn (mid=? AND missing=?)`, no sorter, ascending and descending); the browse
  fixtures order the same way. `INDEXED BY files_mn` on the pairing name lookup (both `missing` states as two probes, or
  `missing IN (0,1)` pinned): **unpinned, the planner chose `files_fm` and took 215 s for 100,000 lookups; pinned it takes
  0.108 s.** `files_fm` for the readers by folder in `roots.rs` (`mark_missing`, the folder rows) and `removal.rs` (the
  hide and delete pages); `INDEXED BY files_present` in `work.rs` becomes `files_fm` (as built, `work.rs:455` pins `files_present_order` instead); the comments naming
  `files_order` and `files_present`; the plan pins in `browse/read/tests.rs`.
- **Rebuild path (the carry, D5):** as built, `copy_tables` is gone (removed in 8689275a; `copy_tables_oracle` is the test oracle). A phased state machine copies in batches, the folders first, then the deferred tables, and the conversions are `rebuild::converted` and the migrations' Rust steps. Before that build, `copy_tables` (`crates/catalog/src/rebuild.rs`) copied shared columns by name, then
  runs the conversions. The retyped columns (`kind`, `ext`, `volume`) exist in both layouts with different types, `mid` is
  `NOT NULL` with no default, and `order_key` and `folders.match_key` exist only in the old one. So `files`, `folders` and
  `analysis` must not be copied generically when the old shape differs: add a "converted tables" notion to `copy_tables`
  (a conversion reads its table from `carried` itself, through `Source::Carried`, which exists for this), build
  `volumes`, `exts` and `mfolders` first, and add them to `CARRIED` (`carried_is_every_table_of_the_current_schema`
  enforces it). `table_columns` (`crates/catalog/src/convert.rs`) reads `pragma_table_info`; an expression index adds no
  column to it. The MFT plan's step 1 adds its own conversions (one link per file) to the same notion.
- **Writers and copies** (find by symbol; the 2026-11-19 line list is stale): `ScanWriter` (`folder()` inserts or gets the
  `mfolders` row in the same transaction; the known-row reads by position), `FolderRows::unchanged` (compare the key and
  `mid`; public, used by the walk in `pg-scan`), the folder-row reads in `roots.rs`, pairing's row reads and
  `take_identity` (copies `mid`), `file_by_location` (a `mid` lookup and the rules' key), the removal's folder cleanup (deletes
  empty `mfolders`), and every raw insert and fixture (`fixture.rs`, `fixture/raw.rs`, `fixture/state.rs`'s public
  `add_folder`, which also creates the `mfolders` row, and the tests' raw inserts in `lifecycle.rs`, `removal.rs`,
  `ledger.rs`, `roots.rs`, `pair.rs`, `schema.rs`, `writers.rs`). `recompute_keys` rewrites `mfolders.key` and the folder
  keys, and no longer re-keys `files` (no `order_key`).
- **Pinned tests to re-pin:** `crates/model/tests/reference_keys.tsv` (2,034 rows, no rules column: add one; Windows and
  Posix), `rules_reference.rs`, `path_laws.rs`, the name-key tests in `name.rs`, the `rules.rs` inline tests, the browse
  read tests, the ignored `real_names_sort_and_scope_as_the_reference`.
- **Tests that must exist:** a catalog of the earlier layout, with real rows, carried by the rebuild gives identical
  results (the carry test of D5, with at least one row in every table); the foreign-key and `mid` invariants hold after
  every writer; sequences restored exactly (strengthen `crates/catalog/tests/rehearsal.rs` from `seq >= max`); the key
  function: Windows equivalences (`ς`/`σ`, case variants, supplementary letters), Posix exactness, WTF-8 names with
  unpaired surrogates, and the version stamp triggering `recompute_keys` and `REINDEX`.

## Considered and not in this plan

- **`analysis` stamp** (D4) and the cost of 26 columns (each NULL is a header byte): splitting the NULL-heavy columns saves only
  about 3.6 MiB; hash columns in their own table is larger (184.6 vs 180.4 MiB). Merging `analysis` into `files` (1:1) would
  make every `seq`/`changed` stamp rewrite a wide row once hashes are stored (measured on the 2026-11 pairs-queue migration:
  94.1 MiB (98.7 MB) of WAL as updates against 3.4 MB as deletes).
- **`WITHOUT ROWID` clustered by `(mid, key)`**: every secondary index and every `files(id)` reference carries the key; larger.
- **`files_seq`**: the thumbnail pass reads `f.seq > ?` (`Catalog::thumb_candidates`); it cannot merge into `changed`
  (`seq <= changed` does not hold). **`analysis_borders_due`** (done: the table is gone, and the flag is `files.borders_due` with the partial index `files_borders_due`) empties as the borders pass runs (the bounded-memory plan's
  step 2.1 moves the flag to `files`). **`hashes_owed`/`pairs_owed`**: a rowid table is the smallest form, and flags on the
  wide row were rejected when the queues were made. Page size 1.7% at best. `AUTOINCREMENT` costs nothing.
- **Future-growth lever needing a recall evaluation:** `pdq_dihedral` stores 4 orientations x 32 B; computing them at load time
  would cut about 91 MiB of the coming growth (see `docs/eval/VERIFIER.md`).

## Expected result (dbstat MiB on the real rows)

| Layout                                                                                                                                                    | MiB                                      | vs 494.4       |
|-----------------------------------------------------------------------------------------------------------------------------------------------------------|------------------------------------------|----------------|
| Today                                                                                                                                                     | 494.4                                    |                |
| Today, repacked (`VACUUM`: 428.3 file)                                                                                                                    | 426.6                                    | -13.7%         |
| Earlier in-place design (Phase 1 + `mfolders`/`mid`/`name_key`), repacked, measured                                                                       | 284.8                                    | -42%           |
| Stored lowercase sparse key, new layout: files side 156.7 + analysis 43.0 + borders_due 8.1 + hashes_owed 5.5 + placeholders 1.0, measured                | about 214                                | -57%           |
| **This plan: expression key, so no key column (about -7.5 estimated; the name part measured equal to an exact-bytes index) + `analysis` integers (-6.6)** | **about 200 (estimate; G3 measures it)** | **about -60%** |
| Stored upcase key (the fallback): +31.8 over the expression key                                                                                           | about 232                                | -53%           |

The borders (8.1) and hashes (5.5) queues are inside these totals and leave by themselves; the hashes pass then grows the file
(see Context). Measured on 2026-11-19, at schema v20.

## Verification

Build natively in PowerShell with `PG_QT_DIR` on PATH (not WSL; the `pg-dev` container only for the Linux CI pass). Implement every
phase, then compile once. Never open the live catalog with a development build: carry a copy.

1. Gates G1-G4 first (they decide the key mechanism).
2. `cargo test` for `pg-model`, `pg-catalog`, `pg-scan`, `pg-query`, `pg-library`, `pg-thumbcache`, `just lint`, `just test`,
   including the tests listed in Phase 2 and plan pins for tier 1, tier 2 (`rarray`), the duplicate counts, the Duplicates
   filter and the hash-trigger probes, the grid/count/facet shapes, the pinned name lookup and `files_fm` readers; Posix:
   `IMG.jpg` and `img.jpg` order by exact bytes; Windows: `file_by_location` case-insensitive.
3. The `#[ignore]` rehearsal (`crates/catalog/tests/rehearsal.rs`) on a copy of the real catalog, carried by the rebuild:
   `integrity_check`, `foreign_key_check`, counts, exact sequences, the new order against the old (listing only the G4
   differences), SQL order equal to the Rust sort for all names, `REINDEX` firing when the stored `key_version` differs,
   and a connection without the function able to read and refused writes.
4. Re-run `dbstat` (sqlite3 is installed via winget) on the carried copy; expected about 200 MiB. (2026-12-18: the G3 re-measure on today's layout belongs here, under step 4, not step 6; the links split is in the layout.)
5. `EXPLAIN QUERY PLAN` of every changed statement on the carried copy; timings: full ordered read about 0.07-0.15 s,
   100,000 pinned name lookups about 0.1 s (measured on the replica), tree counts about 0.05 s.
6. Benchmarks: regenerate the bench data under the same `BENCH_LAYOUT` (`crates/bench/benches/ir/catalog.rs`,
   `"v1-windows-rules"`; no bump before the first release) with `tools/profiling/bench_data.py --replace`; compare
   `scan_walk` and the grid read with the current build; add a tier-2 pairing benchmark and a first-scan benchmark that
   exercises the name lookup (700k lookups).
7. Linux pass in the `pg-dev` container (Posix rules): reference keys, case-variant names, multi-volume pairing, the embedded
   upcase table's tests (they must not depend on the OS).
8. Docs: `crates/README.md` (the catalog paragraphs), `docs/plans/DATABASE.md`, `SCAN_OPTIMIZATION_PLAN.md` D1 (amended to
   say dropped on 2026-11-19), `REFACTOR_LEDGER.md`, `DECODE_ONCE_PLAN.md` (its `files_changed` and `order_key` mentions),
   `docs/webclient/WEB_CLIENT_DESIGN.md` (the Delta and the changes cursor owe their own `files_changed`, D2),
   `BOUNDED_MEMORY_PLAN.md` (step 7.1 owes it too; steps 3.6, 4.1 and 7.4 in this plan's terms), `NTFS_MFT_SCAN_PLAN.md` (Catalog: D7 and D8 here), `UROCISSA_COMPARISON.md` (keyset paging on `order_key`
   becomes `(mid, key, id)`), `docs/reference/REFACTOR_MEASUREMENTS.md`, `docs/webclient/INCREMENTAL_SYNC.md`,
   `docs/webclient/WEB_CLIENT_*`, `docs/reference/PROFILING.md`, `START_PROFILE.md`, `NOTIFICATIONS_DESIGN.md`,
   `docs/perf/callgrind/1bb039084.md`, the header comment of `crates/thumbcache/Cargo.toml` (stale `thumb_folders`; done: the header no longer mentions it), and
   the `schema.rs` and `baseline.sql` header comments. Recount each cite at the time.

## Evidence

**Measured (read-only on the real catalog, via `ATTACH` into memory or a `VACUUM INTO` copy in the scratchpad; the live file was
never changed; scratch databases deleted; 2026-11-19, schema v20):**

- Earlier in-place design end to end (foreign keys on, real triggers and views): `integrity_check` ok, `foreign_key_check` 0,
  sequences unchanged, 285.1 MiB file size after `VACUUM` (the table's dbstat figure for the same layout is 284.8 MiB);
  old and new order identical over all 715,051 files (0 rank mismatches, 0 name
  ties); the key format of the time `folder key 00 lower 00 exact` confirmed, Rust lowercase == Python per-char `lower()` for
  all names (4,558 non-ASCII); reads as fast or faster (full ordered read 0.15 s both, DESC 0.17 -> 0.11 s, scope count
  0.15 -> 0.055 s, 502,858-file scope 92 -> 54 ms). Plain `VACUUM` of that layout: 428.3 MiB.
- New layout, lowercase sparse key, files side: `files` 84.0, `files_mn` 39.1, `files_fm` 8.1, `files_seq` 8.2, identity index 17.4 =
  156.7 MiB, against 226.9 MiB in the earlier in-place design (-70.2); composite foreign key: 0 violations. Pieces: kind/ext/volume
  as integers -17.9 (`files` 116.6 -> 104.2, identity index 17.8 -> 12.3); sparse key -22.1 (63.4% of names already lowercase);
  `files_folder` (folder_id, name) 38.6 -> `(folder_id, missing)` 8.1, which also replaces `files_present` (-30.2 net).
- Name index options on all 715,051 real names (name table plus its one index, MiB): exact bytes 78.5; expression index 78.5
  (identical); stored upcase key 110.3 (+31.8). All plan as an index SEARCH. The key was a proxy (Python `upper()` per code
  point). 0 case-variant names and 0 non-UTF-8 names in this library, so neither collisions nor the WTF-8 case were exercised.
- A connection without the registered function reads everything (also via `ATTACH`) and cannot write, `integrity_check` or
  `REINDEX` (same behaviour measured for a missing collation).
- Planner (no `sqlite_stat1` in this catalog): grid, count and pairing-probe plans on the expression index as stated in Phase 2;
  unpinned pairing lookup 215 s vs pinned 0.108 s per 100,000.
- Tier-2 pairing without `files_ref` (synthetic, 715k rows, 3 volumes): 20,000 lookups 32 ms today; 311 ms for 2,000 unrewritten;
  33 ms with `volume IN (unseen list)`. `rarray` (`rusqlite-0.41.1/src/vtab/array.rs`; out of date: the workspace uses rusqlite 0.44.0, a fork at rev `5fc63db` since ed8d8ac1, 2026-12-12; `Cargo.lock:2568-2570`): cost 1, 100 rows; as an `IN` right side
  it plans like a subquery (proxy test on `json_each`).
- Pitfall: in SQL `||` on two blobs yields TEXT (never equal to a blob); build keys in Rust or `CAST(... AS BLOB)`.

**Research (primary sources):** SQLite folds only ASCII (datatype3, section 7); collations and functions in an index must be
deterministic and perfectly consistent, and a changed one corrupts the index until `REINDEX` (create_collation, ICU README,
expridx). NTFS compares through the volume's `$UpCase` (a per-UTF-16-unit uppercase table, 128 KB), and a directory can be
case-sensitive (Windows 10 build 17107+); ext4 casefold is Unicode 12.1 NFD per directory; APFS is case-insensitive by default
and case-sensitive as an option. Rust `char::to_lowercase` is the unconditional full mapping (`İ` -> `i` + U+0307) and
`char::UNICODE_VERSION` reports the toolchain's Unicode version. The bundled SQLite is 3.54.1 (`REINDEX EXPRESSIONS` is in the
amalgamation).

**Validated against the code (2026-11-19):** 118 unique `file:line` citations of the earlier plan, the `files_changed` reader
list, the partial-index use by the trigger probes, the fork's lossy collation callback, and the thumbnail cache's connection
that attached the catalog. **Re-checked 2026-11-25:** the migration chain is gone (baseline only); `folders` has
`path_key` and `match_key` with the `key_version` recompute; `files.turns` replaced `rotation`; `files_changed` still has
no production reader; tier 2's two `volume <> ? AND file_ref = ?` statements and `seen_volumes` are as described; the
thumbnail cache's production path no longer attaches the catalog. Line cites were replaced by symbols.

**Not validated (needs the code or the gates):** the Rust key function's cost (G1), NTFS's real behaviour on this machine (G2),
the full files side under B (G3), the carry conversions and the new tests, a real `rarray` plan pin, tier 2 on a second real
volume, insert and update cost with the composite foreign key, the Linux pass, and the cites inside the other plans' documents.

## Re-analysis at 97.7M files (2026-12-20)

Everything above was measured on 715,152 files. This section measures the user's catalog as it is now, against commit
`9f8085c3`, read-only (`sqlite3 -readonly`, `mode=ro`; the app was not running and there was no `-wal`). Where it
disagrees with the text above, this section is the current figure.

### The catalog now

- `D:\PhotoGallery\home\catalog\catalog.sqlite`: **47,631,020,032 B (45,425 MiB)**, 11,628,667 pages of 4 KiB, freelist 0,
  14,183 pointer-map pages (`auto_vacuum = incremental`). Read with the sqlite3 shell 3.55.0.
- **97,672,357 files**, every one present and analyzed (`counts`: pending 0, analyzed 97,656,681, failed 15,676).
  586,454 folders and 586,453 merged folders on 2 volumes (volume 1, "Exos", holds the library). **One link per
  file:** `links_mn` and `files_identity` each hold exactly 97,672,357 entries (dbstat, below), and in a sample of
  100,000 links every one has `file_id = id`.
- **487 B per file** (dbstat objects 45,369 MiB). Before the passes that come after the import (counted, `count(*)`):
  - No row has `file_hash` set.
  - `hashes_owed` holds 97,656,681 rows: every analyzed file (a failure owes none).
  - `borders_due` = 96,997,792.
  - `placeholders`, `pairs_owed`, `border_sides`, `pdq_pairs` and `hash_runs` are empty.
- **Widths** (the same sample of 40 runs of 2,500 rows):
  - Names: mean 44.3 B, against the ~12–20 B of the probes.
  - `mtime` and `created`: FILETIME ticks (1.29–1.34e17, 8 B each), in `files` and again in `links`.
  - `file_ref`: 8 B.
  - Kinds: 97.4% images, 2.6% videos.

### Where the bytes are (dbstat, MiB)

| Object | MiB | B/file | Unused MiB | Note |
|---|---|---|---|---|
| `links` | 8,860.0 | 95.1 | 110.8 | name 44 B, size/mtime/created copied from `files` (all equal in the sample) |
| `files` | 6,253.8 | 67.1 | 738.4 | |
| `links_mn` | 6,245.8 | 67.1 | 752.3 | the name, second copy (as its key) |
| `analysis` | 6,177.4 | 66.3 | 1,009.2 | no hashes yet |
| `links_name` | 6,145.7 | 66.0 | 745.6 | the name, third copy. No `INDEXED BY` names it (`FIRST_IMPORT_FOLLOWUPS_PLAN.md` W10) |
| `files_identity` | 2,303.6 | 24.7 | 535.0 | |
| `links_fm` | 1,865.0 | 20.0 | 230.7 | |
| `links_file` | 1,586.2 | 17.0 | 200.5 | |
| `files_borders_due` | 1,562.2 | 16.8 | 185.8 | transient: empties as the borders pass runs |
| `files_seq` | 1,478.6 | 15.9 | 182.3 | |
| `files_present_order` | 1,388.0 | 14.9 | 2.7 | (volume, file_ref masked) over present files: nearly every row of `files_identity` again |
| `hashes_owed` | 1,098.1 | 11.8 | 257.2 | transient queue |
| folders side (`folders`, `mfolders`, `directories`, `folder_roots` and their 7 indexes) | 397.7 | 4.1 | 113.6 | the folder path is stored 5 times (~55 B each) |
| everything else | ~6 | — | — | ratings 145,776 rows; failures 15,676 |
| **Total** | **45,369** | **487** | **5,066** | 11.2% of the pages' bytes unused |

By side: links 24,703 MiB (265 B/file), files 12,986 (139), analysis and its queue 7,276 (78), folders 398 (4).
**Names are about 27% of the file:** 44 B stored three times (`links`, `links_mn`, `links_name`).

### What the passes still to run will add (measured on samples)

**Two samples of E:**, each run by the release `pg-driver` (`9f8085c3`'s build) in a scratch home. The live catalog was
not opened by it.

- **Folder sample:** 119 leaf folders, picked by random file (so by size), each under 2,000 files: 41,128 files.
  - It ran every pass.
  - It was also imported a second time with no later pass, so each object's growth is measured on the same files.
- **Random sample:** 40,000 files picked uniformly from the catalog and copied to a scratch folder. It ran scans,
  import, hashes and pairing.

The 1M-row simulation of the hashes pass (random hashes) agreed with the folder sample within 3–8% on each object.

| Object (folder sample, after against before) | Per file | At 97.7M |
|---|---|---|
| `analysis` (the hashes in the row) | +193.8 B | +18.9 GB |
| `hash_runs` | +77.9 B | +7.6 GB |
| `analysis_file_hash` | +45.0 B | +4.4 GB |
| `analysis_pixel_hash` | +26.5 B | +2.6 GB |
| `placeholders` (ThumbHash mean 21.4 B; only while the thumbnail cache is on, below) | +51.9 B | +5.1 GB |
| `border_sides` and `border_sides_class` (26.6% of images have sides, 1.86 each) | +19.6 B | +1.9 GB |
| `pdq_pairs` and `pdq_pairs_b`, pairs inside the sampled folders only | +23.7 B | +2.3 GB |
| `hashes_owed`, `files_borders_due` emptied (`pairs_owed` fills and empties within the run) | −23.9 B | −2.3 GB |
| **Net, without the pairs across folders** | **+415 B** | **+40.6 GB** |

**The pairs across folders are the largest item, and a folder sample can't see them.** In the random sample:

- 239 pairs among 40,000 files. 218 of them (91%) are between byte-identical files (same `file_hash`), the files the
  hash runs (tier 0) already group.
- They come from a few files copied thousands of times by the crawls. One is an 8,633-B imagevenue "image removed"
  placeholder: 20 copies in the sample, and **46,141 files of that size in the catalog**. The next are 16,815 files of
  13,729 B, 4,303 of 38,785 B and 1,766 of 11,026 B.
- The pairs pass stores every pair inside such a cluster (C(k, 2)). In the folder sample, one 169-file Pixiv variant
  folder holds 14,196 pairs, exactly C(169, 2). **The four clusters alone come to 1.22 billion pairs**, if every
  same-size copy is identical and of quality ≥ 50. The 20 sampled copies of the first were both, and were paired.
- At the measured 25.7 B a pair (both indexes), that is **~31 GB**. Scaling the sample's 239 pairs by (N/n)² gives
  ~1.4 billion pairs, ~36 GB. The 21 pairs that are not byte-identical scale to ~125M pairs, ~3 GB.
- The pass would write those rows, and its WAL, in one run. Its time at that count is not measured.

**So the catalog heads for about 115–122 GB** after every pass with today's design (~47.6 + 38 + 31–36), or about 5 GB
less while the thumbnail cache stays off. The pages the queues free are reused; the file does not shrink.

**Placeholders depend on a setting.** The Placeholders pass is skipped while the thumbnail cache is off
(`passes::Placeholders`, `crates/library/src/passes.rs`, reason `cache_off`), and the cache is off in the user's
preferences (`STARTUP_PLAN.md`, Measured, 2026-12-16).

**The grid pays too, not only the disk.** The grid's list joins `analysis` for every entry (`file_joins!`,
`crates/catalog/src/browse/read/entry.rs`; `grid_sql` in `grid.rs`).

The folder sample was imported again with no hashes. The sample's real hashes were then written in disk order, as the
pass writes them, into two copies: once into the `analysis` row, and once into a table of their own. The bytes the
grid's tables (`links`, `links_mn`, `files`, `analysis`, `folders`, `mfolders` and the file joins) occupy, and how much
a 64 KiB read-ahead of them reads:

| Copy | File | The grid's pages | 64 KiB read-ahead reads |
|---|---|---|---|
| Imported, no hashes | 18.7 MB | 11.5 MB | 18.5 MB (the whole file, as M29 found on the live file) |
| Hashes in `analysis` (today) | 32.8 MB | 19.5 MB (+70%) | 32.7 MB (+77%, still the whole file) |
| Hashes in their own table (B1) | 33.6 MB | 11.5 MB | **18.5 MB** (unchanged) |
| B1, with `links_name` dropped first (A1) | 31.1 MB | 11.5 MB | 18.5 MB |

On the live file, the cold full list read 27,342 MiB (28.7 GB) plainly in 197 s, and the whole 46,041 MiB in 102 s with
read-ahead (`GRID_LOAD_PLAN.md` M29). With the hashes in the row, the sample's ratios put those reads at about 49 GB and
about 85 GB (estimate).

### Levers, ranked (GB at 97.7M; 1 GB = 10^9 B)

**Before the hashes and pairs passes run on E:** these change what the passes write. After they have run, each one
rewrites a table or index of 5–36 GB.

| # | Lever | Saves | Cost and risk |
|---|---|---|---|
| B6 | No tier-1 pairs inside a hash run: pair one picture per `pixel_hash` run, and read the run's members through `hash_runs` | **~31–36 GB** (the 91% of pairs between identical files), and the pairs pass's write of ~1.2 billion rows | The members of a run must inherit its representative's pairs where the pairs are read: the Duplicates filter, `present_pdq_pairs`, the grouping (`pg_dedup::union_find`). A run whose representative leaves must hand its pairs on. Not designed; new since the 2026-12-20 version of this section |
| B2 | One PDQ hash per image, not four (`pdq_dihedral` 128 → 32 B) | **~10 GB** (96 B of payload per image), and the join's in-memory store shrinks by the same factor (`pg_dedup::join` holds every picture's 4 stored orientations) | The three mirrors cannot be made from the stored hash: they come from the DCT coefficients (`crates/analysis/src/pdq.rs`), and a mirror's hash is not a bit permutation of the original's. The join compares a query's 8 orientations with the stored 4 (`join.rs` module doc). Keeping one changes which distances are seen, so recall must be measured first (`docs/eval/VERIFIER.md`: mirrors and 90° rotations are found only with the dihedral query). A re-pair could no longer use the mirrors without decoding again |
| B3 | `hash_runs` holds only the hashes that two or more analyses hold | **~6–7 GB**. 11.3% of files have a byte-identical copy (34 of 300 random files; 95% interval ~8–16%), so ~89% of kind-0 rows go. Kind 1 (pixels) has more duplicates: in the folder sample, 1.4 times kind 0's | The Duplicates filter already reads "no row" as "no duplicate". The insert triggers find the first holder through `analysis_file_hash` / `analysis_pixel_hash`, which stay. The rebuild's derive writes only `total > 1` |
| B4 | `file_hash` as BLAKE3 truncated to 16 B | ≥ 4.7 GB (16 B of payload in each of 3 copies: column, index, run; more with page overhead) | Collision odds over 10^8 files: about 10^-23. Every writer must truncate the same way: the hashes pass (`store_hashes`) and the metadata-only rewrite that sets `file_hash` (`queue.rs`, `UPDATE analysis SET ... file_hash = CASE ...`). `FileHash` is 32 B in the model. The web client's content key is already a truncated BLAKE3 (`docs/webclient/WEB_CLIENT.md`) |
| B1 | The hashes and PDQ in their own table (`file_id` key), not in `analysis` | Size: +2.4% of the file (measured on the sample: +0.8 MB, ~19 B per file; 184.6 against 180.4 MiB at 715k), ~+1.9 GB here. **The grid's reads stay as they are**: measured above, plain and with read-ahead | A join for the hash readers: the duplicate filter, `dups.rs`, the pairs load and its guard (`writers.rs` `GUARD`), the `hash_runs_*` triggers, the rebuild's derive |
| B5 | `placeholders` without its stale triple | ~1.3 GB, only once the cache is on | Against D4 (staleness by value in every store). Listed, not proposed |

**On today's data:**

| # | Lever | Saves | Cost and risk |
|---|---|---|---|
| A1 | Drop `links_name` (W10) | **6.4 GB** now, and ~66 B of every new file's WAL and pages | Plans checked, on empty copies of the live schema (the catalog has no `sqlite_stat1`, so the planner's choice does not depend on the rows): all seven folder reads W10 lists move from `links_name (folder_id=?)` to `links_fm (folder_id=?)`. The name lookups (`known`, `take_names`, `TAKE_PLACE`) seek `links_file` with or without it. Freed pages go to the freelist and the passes' growth reuses them: no compaction |
| A3 | `links.size`, `mtime`, `created` NULL when equal to the file's | ~2.0 GB (~20 B a link; all equal in the sample) | The `links_file_*` triggers derive the file's values from its links: they would read `coalesce(l.x, f.x)` |
| A4 | Compaction (`VACUUM`) | **5.06 GB** (measured: a `VACUUM INTO` copy is 42,571,231,232 B, 10.6% less) | Measured: `VACUUM INTO` took **1,977 s (33 min)**, reading the live file and writing a copy on the same NVMe drive, partly while other measurements ran. It needs `path_name_key` registered to prepare, but never calls it (index records are copied as they are). A real `VACUUM` also writes the result back through the WAL. Not worth it before the passes have run |
| A2 | One index for identity and disk order: `files_identity` as `UNIQUE (volume, file_ref masked to 48 bits, file_ref)`, `files_present_order` dropped | ~0.5 GB net (1.46 GB dropped; each identity entry grows by the 6-B masked value and a header byte, ~+0.9 GB in pages) | **Rejected, plans checked.** Each identity probe (`lookup`'s, `writers`' `UNKNOWN_IDENTITIES` and `identity_row`, tier 2's `MOVED`) becomes `files_identity (volume=?)`, a range over the whole volume, unless it also binds `file_ref & mask = ?`. The disk-order readers (`pending_hashes`, the keyset walks) gain `USE TEMP B-TREE FOR LAST TERM OF ORDER BY` unless their order ends in `file_ref`, not `id`. And `files_present_order` is deferrable during a first import (`deferred_ddl.rs`); the identity index is not |

With A1, B1–B4 and B6, the projection is roughly 120 − 31 − 10 − 6.5 − 4.7 − 6.4 + 1.9 ≈ **63 GB** (estimate; B2
depends on its recall evaluation, and B6 is not designed).

### What no longer holds at this size

- **Expected result (~200 MiB) and G3** describe the 715k library; the figures here replace them. The per-file layout
  goals were met: no `order_key`, integer kinds and extensions, interned volumes. What grew is the per-file count:
  wider real names and FILETIMEs, and indexes added since (`links_name`, `links_file`, `files_present_order`,
  `files_borders_due`).
- **D6 (compaction at the start)** does not fire on this catalog.
  - `vacuum_if_owed` runs a full `VACUUM` on a start only when `meta.vacuum_owed` is set.
  - `bring_to` sets it only for a file made without incremental auto-vacuum (`baseline.sql` header, `schema.rs`). This
    file has incremental auto-vacuum, and a rebuild's copy keeps the new file's own mark (`rebuild.rs`).
  - If it ever did fire, the rewrite alone took 33 min at 47.6 GB (A4), before the WAL's write-back, and it needs twice
    the file's size free with the temp folder on the same volume (`VACUUM_ROOM` + `VACUUM_TEMP_ROOM`).
  - The only page-returning step is `Catalog::shrink`'s `incremental_vacuum(4096)` after removals (`removal.rs`).
    There is no idle compaction pass. Before the growth above there is nothing to reclaim, since freed pages are reused.
- **D5 (layout changes carried by the rebuild)** costs a pass over the whole file, and so does any change that copies
  the catalog:
  - A migration that keeps a copy needs `MIGRATION_ROOM` = 2 times the file free: the copy aside and the WAL. That is
    95 GB now, and ~230–245 GB after every pass with today's design. D: had 219.8 GiB free on 2026-12-20.
    `STARTUP_PLAN.md` step 4: one copy-and-migrate run died after about 14 minutes.
  - A rebuild carry rewrites every row into a new file.
  - So layout changes on this catalog are migrations that keep no copy, by preference index-only (A1) or additive (B1
    adds a table before the pass fills it).
- **"Coming growth" (Context).** It projected, on 715k files:
  - `analysis` from 43 to 180 MiB, ~200 B per file.
  - About 45 MiB of hash indexes, ~66 B per file.
  - 30 MiB of placeholders, ~44 B per file.

  That makes ~267 B of hashes per file. Measured now, the hashes add ~343 B per file: most of the difference is
  `hash_runs` (78 B), which did not exist then. The pairs were not projected at all.

### Recommended order

1. **Before the pairs pass runs on E:**, design B6. Without it, the pass writes ~1.2 billion rows (~31–36 GB) for
   copies the hash runs already group.
2. **Before the hashes pass runs on E:**, decide B1–B4 (B2 needs its recall evaluation first). Each is cheap now and a
   rewrite of 5–27 GB later.
3. A1 (W10) as a protected migration. Its 6.4 GB is reused by the growth, with no compaction.
4. Re-measure with dbstat after the passes (step 4 of Verification, at this size), and only then weigh A3, A4 and B5.
   A2 is rejected.

### Evidence (2026-12-20 and 21)

- **dbstat** over the live file, read-only: `SELECT * FROM dbstat('main', 1)` (25 min, on NVMe). Plus `counts`,
  `meta`, `sqlite_sequence`, `count(*)` of the queues and pass tables, and samples of 40 × 2,500 rows of `links`,
  `files` and `analysis` at spread-out ids.
- **The 1M-row simulation:** `analysis` rows copied from the live file by `ATTACH ... mode=ro` into a scratch file with
  this schema's `analysis`, both partial hash indexes, `hash_runs` and `placeholders`. Random hashes, written in two
  orders, with no triggers.
- **The folder sample:** `pg-driver run`, every pass, 41,128 files, 403 s. The same folders imported again with
  `--passes scans,import` give the before state of each object.
- **The random sample:** 40,000 files picked uniformly by file id and copied (6 that had left E: since the last scan
  were skipped). Then `pg-driver run --passes scans,import,hashes,pairing`, 96 s.
- **The page-placement test:** both copies built from the imported folder sample with its real hashes. Page numbers
  from `dbstat`, counted in aligned 16-page (64 KiB) blocks.
- **The duplicate rate:** 300 random files (`dup_sample.py`).
  - Every file of the same size was found by one scan of a `VACUUM INTO` copy.
  - Only 0.48% of files have a size no other file has; a random file shares its size with ~305 others (median).
  - Each file and each same-size peer was compared on its first 4 KiB, then by SHA-256 of the whole file where the
    heads matched (75,497 heads read, 68 whole files), read-only from E:.
  - 47 of the peers were on volume 2 (C:), were looked for on E:, and so counted as different. These were 0.08% of
    the library: the rate may be very slightly low.
- **Same-size groups:** `count(*) ... GROUP BY size` over all 97,672,357 files (1,527,172 distinct sizes; the largest
  group has 46,141).
- **The plans:** EXPLAIN QUERY PLAN on in-memory copies of the live schema, with `rarray` read as `json_each`.
- **Not measured:**
  - B2's recall.
  - Whether every copy in the large same-size groups is identical, beyond the sampled ones.
  - The pairs pass's time and memory at ~1.2 billion pairs.
  - The share of duplicates by pixels across the whole library.
  - A real `VACUUM` (only `VACUUM INTO`).
- Checked against the committed tree (`9f8085c3`), not the working tree, which had uncommitted edits to
  `browse/read/grid.rs` and `pool.rs` that day. Code is cited by symbol where line numbers differ between the two.
