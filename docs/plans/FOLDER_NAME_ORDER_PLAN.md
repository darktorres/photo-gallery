# Folder and file name order, as Windows shows it

> Record: content as of commit `b8ade9ab`, 2026-12-12.

Date: 2026-12-11. Related: `docs/plans/CATALOG_SIZE_PLAN.md` (D1, the name key), `crates/model/src/rules.rs` (the key),
`crates/client/src/tree.rs` (the folder pane's rows), `crates/platform/src/collate.rs` (the Windows sort key).

## Status

| Part | Status | Where | Notes |
|---|---|---|---|
| Folder tree shows siblings in the user's locale order | Built, unit-tested | `crates/client/src/tree.rs`, `crates/platform/src/collate.rs`, `crates/desktop-library/src/folders.rs` | `pg-client` and `pg-platform` tests pass natively. `desktop-library` is not compiled here (needs Qt); the folder pane is not run. |
| Grid shows files in the user's locale order (derived SQL index) | Deferred | none | Blocked on a design decision: a single `CREATE INDEX` stalls writers for minutes (see "Deferred: grid index"). |
| Catalog identity and storage order | Unchanged | `crates/model/src/rules.rs` | The upcase key still decides equality, lookups and the catalog's own order. |
| Explorer check | Done for files, one locale | see "Explorer check" | Folders not checked. |

## Problem

Windows Explorer sorts names with the user's locale collation: punctuation such as `_` comes before the letters, digit runs
compare by value (`img9` before `img10`), and case is ignored. The catalog's key is the NTFS upcase of each name, one UTF-16
unit at a time, compared as bytes. So in the folder pane `_archive` sorts after `Zebra`, and `img10` sorts before `img9`.

## Decision

1. **Display order follows the user's locale** (option 1). The folder tree shows each folder's children in the order of
   `LCMapStringEx` sort keys for the user's default locale, with `NORM_IGNORECASE | SORT_DIGITSASNUMBERS`. Ties are broken by
   the folder's stored key (the upcase order), so two folders never tie in the rows.
2. **Identity and storage order do not change.** Equality, pairing, lookups and the catalog's own order keep the NTFS upcase
   key. The locale key is used only to show rows.
3. **No locale order in SQL for now.** The grid keeps its current order. See "Deferred: grid index" for why.
4. **Off Windows** there is no such collation, so the tree keeps its own order.

## Why the storage key stays as it is

- Equality has to match NTFS (`CATALOG_SIZE_PLAN.md`, D1). A locale collation is a different equivalence: it changes with the
  Windows build and the locale, and it would change which names are one name.
- The catalog's index would then depend on the machine's locale and Windows build. SQLite needs a deterministic function
  for an expression index, and a changed function corrupts the index until `REINDEX`.
- The Windows sort keys are not a storage format. They contain `0x01` bytes as level separators (four in a short name) and end
  with `0x00`, so any stored form must escape them, as the upcase key already escapes `0x01` and `0x02`.

## Implementation (option 1)

- `crates/platform/src/collate.rs` (new): `name_key()` returns the key function for the user's default locale, or `None` when
  the probe call fails and off Windows. Empty names have empty keys. Names are read as UTF-8 with lossy replacement (an
  unpaired surrogate becomes U+FFFD in the key only).
- `crates/platform/src/lib.rs`: `pub mod collate;`.
- Workspace `Cargo.toml`: `Win32_Globalization` added to `windows-sys`.
- `crates/client/src/tree.rs`:
  - `NameKey` type; `Tree::with_order(rules, key)`; `Tree::new` keeps the tree's own order.
  - Rows are laid out by a walk over each open folder's children (`visible_under`), not by node ranges. Children are sorted
    by key, with the folder key as tie-break. Keys are cached per node and reset on each `replace`, so only open folders'
    children get keys.
  - `shown_below` replaces `visible_count`; `row_of` searches the rows by position, since they are no longer sorted by node.
- `crates/desktop-library/src/folders.rs`: the tree is built with `Tree::with_order` when `name_key()` is `Some`.

Tests:

- `pg-client`: `siblings_show_in_the_name_order_and_each_row_is_found_by_its_folder` (inverted key: `e` before `a`, `a\d`
  before `a\b`; toggles; `row_of` for every row; closing takes the rows below) and
  `without_a_name_order_siblings_show_in_the_tree_order`. All 119 unit tests and the integration tests pass.
- `pg-platform`: `collate::windows::tests::the_user_locale_sorts_punctuation_first_digits_by_value_and_ignores_case`.

## Measurements

All on this machine (locale `pt-BR`). The real catalog was used only as a copy (`D:\catalog-copy\catalog.sqlite`, 38.5 GB);
the live catalog was not written.

### Synthetic names (189,518)

| | Upcase key | Locale key | `CompareStringEx` |
|---|---|---|---|
| Key build per name | 0.4 µs | 0.5 µs | n/a |
| Sort | 100 ms | 96 ms | 625 ms (3.2M comparisons) |
| Adjacent inversions against `StrCmpLogicalW` (Explorer proxy) | 3,615 | 0 | 0 |

The locale key agreed with the comparator on every adjacent pair. Other locales (`sv-SE`, `de-DE_phoneb`) differ from the
`pt-BR` proxy, as expected.

### Real catalog: 97,593,267 links, 586,448 folders

| Measurement | Result |
|---|---|
| Names read into RAM | 4.0 GiB of name bytes, 19.3 s |
| RAM sort, upcase | keys 15.1 s, sort 30.4 s, peak 10.1 GB |
| RAM sort, locale | keys 81.8 s (7.4 GiB of keys), sort 34.7 s, peak 13.6 GB |
| SQLite rebuild of `links_mn` (upcase) | 380 s, plus 47 s checkpoint, index 5.5 GiB |
| SQLite build of a locale index | 349 s (660 s in a second run), plus 56 s checkpoint, index 9.2 GiB |
| `REINDEX` of the locale index after a locale change | 427 s |
| Grid, merged folder with 9,159,781 links: app `list_grid` (upcase) | 28.2 s |
| Same links as ids, ordered by upcase index | 1.5 s |
| Same links as ids, ordered by locale index | 1.9 s |
| Same links in RAM, locale key (read 4.0 s, keys 14.0 s, sort 0.2 s) | 18.2 s |
| Folder tree, 586,448 folders: read | 312 ms |
| Folder tree: locale keys (24.2 MiB) | 355 ms |
| Folder tree: sibling sort | 104 ms |
| Folder tree: pre-order walk (all folders reached) | 16 ms |
| Folder tree: added client work (keys, sort, walk) | 475 ms, peak 164 MiB |

Notes: the widest parent has 64,106 children, and 37,648 parents have children. Real locale keys average about 81 bytes per
name, against about 29 bytes in the synthetic run, so the synthetic numbers understate index size.

### Explorer check

- Scratch folder with 27 names; 24 distinct on NTFS (three pairs differ only in case). Explorer listed the 24 files.
- The locale key with the upcase tie-break matches Explorer's order on all 24 positions.
- `straße` and `strasse` compare equal under `CompareStringEx` with every locale and flag combination tried (20). Their order
  therefore comes from the tie-break. The upcase key puts `STRASSE` first, which is Explorer's order. A tie broken by input
  order gives the wrong result, so ties must use the stored key.

## Deferred: grid index

Option 2 would add a derived `links_locale` index on `links(mid, missing, locale_key(name))` and read the grid in that order.

Measured costs are above: about 6 to 7 minutes to build for the whole library, 9.2 GiB, and a 7-minute rebuild after a locale
change. Reading in locale order costs about 0.4 s more than the upcase order on a 9.2M-link folder.

Blockers and open issues, to decide before building it:

1. **Writers stall during the build.** `CREATE INDEX` holds SQLite's write lock for its whole run. Scans and other writers
   would wait for minutes. This is standard SQLite behavior; it was not measured under concurrent writes.
2. **Two ways around the stall:**
   - A. A side table keyed by link, with triggers on `links` and a batched backfill in pages of about 4,096 rows (the upgrade
     steps' pattern). No long lock. Costs a locale key per link insert (about 1 µs) and about 9 GiB.
   - B. One `CREATE INDEX` in a quiet window: scans stop for about 7 minutes on first run and after each locale or Windows
     change.
3. **Schema check.** The app refuses a catalog with an index its build doesn't know (`Drift`). The derived index must be
   accepted by `schema::mismatch`. The probe hit this refusal.
4. **Every writer needs the function.** Connections that write `links` need `locale_key` registered, as they need
   `path_name_key`. A connection without it can corrupt the index.
5. **Stamp.** The locale and Windows build must be recorded, with a rebuild on mismatch.
6. **Recursive grid order.** The grid orders by folder key, then name key, then id. The locale index would need the same
   shape. Not verified with `EXPLAIN QUERY PLAN` for a recursive scope.

## Rejected options

- **Sort the grid in RAM on each open.** 18 s for the 9.2M-link folder, 136 s and 13.6 GB for the whole library. The project
  rule is that no structure may grow with the library, so this is out.
- **Remap ASCII punctuation in the stored key.** Deterministic, but it matches Explorer only for ASCII punctuation in English.
  It does not fix digit runs or other locales, and it needs a key-version rebuild.
- **Keep the upcase order everywhere.** No cost, but the mismatch with Explorer stays.
- **ICU or Qt collation.** Not Explorer's order. It adds a dependency, and the Qt bindings have no `QLocale` wrapper here.
- **SQL order for the tree (a stored locale path key).** Not needed: the tree is in RAM and the runtime sort costs about
  half a second for the whole tree. It would add a write-path cost on every folder insert, rename or move.

## Issues and open items

Option 1:

1. `desktop-library` is not compiled here; the Qt build is not run.
2. The folder pane has not been run or looked at.
3. The Linux and macOS branch (`name_key` returns `None`) is not compiled on those platforms here.
4. Explorer has been checked for files only, in one locale (`pt-BR`), with 24 names.
5. Names with unpaired surrogates sort by their U+FFFD text.
6. The tree's keys are recomputed after each `replace`, which runs after each scan. The cost is bounded by the open folders.

Deferred (grid):
7. Writers stall during an index build (see above).
8. The derived index needs schema-check support.
9. `locale_key` must be on every writer.
10. Stamp and rebuild on locale or Windows-build change.
11. Recursive scope order is unverified.
12. The index is 9.2 GiB and keys average about 81 bytes per name.

Measurement tools (uncommitted, in `crates/bench`):

- `examples/name_order_probe.rs` (synthetic names; collation and SQLite index numbers).
- `examples/catalog_order_probe.rs` (`ram`, `sqlite`, `grid`, `tree` modes on a copy of a catalog).
- `crates/bench/Cargo.toml`: dev-dependencies `rusqlite` and `windows-sys` with the probe's features.

The probe's `sqlite` and `grid` modes write to the copy. The copy at `D:\catalog-copy\catalog.sqlite` is no longer the same
as the original: its `links_mn` was rebuilt and `links_locale` was added. Delete it when no longer needed.
