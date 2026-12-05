# Bounded-memory catalog at 1B files: plan

> Record: content as of commit `dc815d67`, 2026-12-02.
> Plus the 2026-12-02 design review of the open ledger items (each design was checked against the code and corrected in its own step).

This plan makes every library-wide pass, the grid and the Qt edge run in RAM that does not grow with the library. Results
stay identical (pairs, grid order, filters, counts) except where a deviation is stated. It covers SQLite and the schema,
the scanner and pairing, the work lists, write-back, thumbnails, borders, PDQ pairing, the Duplicates filter, the grid,
the folder tree and the Qt edge, and the verification harness.

## Status (2026-11-25)

**Not started.** No phase is built. The plan was written on 2026-11-07, and the code has moved since: about 620 commits,
including the removal of the command line, one lane per physical drive, a rebuilt pairing pass, a decode-free import, and
the removal of every memory cap. This version re-bases every step on the code at `14856c5f` plus the working tree of
2026-11-25. The 2026-11-07 text is in git: `git show 14856c5f:docs/plans/BOUNDED_MEMORY_PLAN.md`.

How this version treats the old text:

- **Step and decision ids are kept,** because other plans cite them (D9, D27, D29, D35, 7.9 and others). A step that is
  moot keeps its number, with one line saying why and what replaced it. Section 9 lists everything dropped.
- **A design that shipped differently is rewritten onto what shipped.** The plan does not bring back a design the code
  replaced for measured reasons (for example the per-scan seen set, the pairing queue and the thumbnail checkpoints).
- **Line numbers are cited as of 2026-11-25 and will drift.** Find code by symbol.

**Built since, by other plans (counted as done here):**

- The import stores header facts only; hashes and PDQ are the Hashes pass, and pairs the Pairing pass (`pg_import::hashes`,
  `pg_import::pairs`). The import-time PDQ session (`pdq_hashes`) is gone (D13).
- Missing-file writes are per row in `mark_missing` and in the removal's hide step (D10, partly).
- `recent_errors` returns the latest errors first (`crates/catalog/src/queue.rs`, part of 4.3).
- Ratings, turns, border marks and settings are written on a "window writes" thread, not the GUI thread
  (`crates/desktop/src/worker.rs`, part of D33 and 7.15).
- `files.changed` and `files.seq` with their indexes and stamping triggers exist (`docs/plans/DECODE_ONCE_PLAN.md` Phase 4,
  the first form of 7.1).
- Indeterminate progress: a total of 0 means unknown, and the lane row draws it (Q10).

**Measured 2026-12-01, on the live catalog** (`D:\PhotoGallery\catalog\catalog.sqlite`: roots `E:\Wow!™` and
`C:\...\Nova pasta`; 97,553,199 `files`, 4,646,789 `analysis` rows, 4,646,789 `hashes_owed`, 559,138 `folders`, 92,903,584
pending imports). Each statement ran once, read-only, with a 120 s cap. The app was not running. The Python stand-ins for
the app's `path_name_key`, `pg_ext` and `pg_contains` functions mean the plans are real but the name ordering was not
recomputed. The app's bundled SQLite, not 3.49.1 with no statistics, may choose other plans. The figures:

- Folder tree: `FOLDER_COUNTS` (a full scan of the files index for present-file counts per folder) 53.6 s cold, 13 s
  warm (the app's log). `FOLDER_SIZES` (folders only) 0.38 s.
- Pending import: count 23.4 s; the list did not finish in 120 s (46 M rows).
- Thumbnail candidates (`thumb_candidates`): 66.8 s over 4,646,789 rows.
- Owed placeholders: 23.0 s. Hashes list: 16.2 s (count 3.7 s). Borders list: 16.4 s (count 3.9 s).
- Pairing: the identity id set 46.3 s over 97,553,199 ids; the present sets 6.7 s and 3.3 s.
- Recursive grid of the E: root (bound and list) and its facets: neither finished in 120 s.
- Library start, the missing-file scan: 5.7 s to find 2,818 rows.
- `status()` (the driver's command, not the window's): 6.3 s, 6.0 s and 26.0 s for its three counts.
- Not timed: the name search (a per-row function, so a scan of the scope on every edit), the duplicates filter (a correlated
  check per row), `mark_missing` on a whole root, and the one-off version recomputes (they write).
- Fine: ledger counts and lists, failures, inbox, and indexed lookups by id, path or stamp, all under 10 ms.

## 1. Context, rules and decisions

### 1.1 Problem

At 1B files almost every library-wide pass still holds a working set that grows with the library. The holders found on
2026-11-25, with their cost at 1B (bytes per file are rough):

- **Work lists.** `Catalog::pending_import`, `pending_borders`, `pending_hashes` and `pending_placeholders`
  (`crates/catalog/src/work.rs`) count, then read the whole list into a `WorkList` (`crates/model/src/path.rs`): about
  90-120 B per due file, plus SQLite's sorter for the `ORDER BY volume, file_ref`. The placeholders list is due for every
  present file after a first import. About 100 GB per list.
- **The pipeline's input** is a slice (`pipeline::Pass { items: &[T] }`, `crates/jobs/src/pipeline.rs`), so a pass cannot
  take a paged list without an API change (1.8).
- **The thumbnail work list** is merged in a stream, then collected into `kept` and sorted in RAM
  (`crates/thumbs/src/pending.rs`): about 50-70 B per owed file. Every file is owed on a first pass, or after an eviction
  resets a height's checkpoints.
- **PDQ pairing** loads every picture's hashes and four id sets (`Catalog::pairing_work`, `crates/catalog/src/work.rs`),
  then builds the join's store (`pg_dedup::join::Joiner`): about 270 B per picture at the peak. The join also has a hard
  cap: `MAX_PICTURES = u32::MAX >> 4`, about 268M pictures (`crates/dedup/src/join.rs`). A 1B library fails with
  `TooManyPictures`.
- **The walk** keeps a `BTreeSet<FileIdentity>` of every identity it met (`crates/scan/src/lib.rs`, in the walk loop):
  25-35 B per file of the root. It also holds a whole folder's listing and rows at once, and each pending subfolder
  twice (the walk's stack and the workers' queue).
- **The seen set** is `temp.scan_seen(id PK, unpaired)` with a partial index (`crates/catalog/src/roots.rs`). SQLite's temp
  is in RAM (`temp_store = MEMORY`, `SETTINGS` in `crates/catalog/src/schema.rs`), so this costs 20-30 B per seen file in
  RAM too.
- **mark_missing** reads every folder of the root into a `Vec`, and the unseen rows into a `Vec<(i64, i64)>`, inside one
  snapshot (`crates/catalog/src/roots.rs`).
- **Removal** reads every present id under the root into a `Vec<i64>` (`Catalog::hide_pages`,
  `crates/catalog/src/removal.rs`): 8 GB at 1B. It then binds the root's whole folder list on every delete page.
- **The grid.** `list_grid` (`crates/catalog/src/browse/read/grid.rs`) builds a `Vec<Entry>` at 56 B per file. A sorted view
  also builds `(Value, Entry)` pairs and sorts them in RAM. The client (`crates/client/src/grid.rs`) keeps `entries`, a
  second copy in `held` while the viewer is open, and the row list. That is 60-130 GB on each side. Every import or scan
  reloads the list in full.
- **Filters and facets** scan the scope on every edit. The facets' `GROUP BY` sorts every row of the scope.
- **The folder tree** is held whole in the catalog's result, in the client and in the Qt model.
- **The version recomputes** each run as one transaction inside `prepare`: import, borders, taken zone, pairing, key
  algorithm, thumbnails, and the held-extensions sweep (`crates/catalog/src/lifecycle.rs`). The key recompute also loads
  every folder into RAM. `prepare` runs on the GUI thread, before any window shows.
- **The WAL** has no ceiling within a round: `wal_autocheckpoint = 0`, and the thread that wrote runs a PASSIVE checkpoint
  only at the end of its work.
- **The write-back queue** costs O(Q) per `next_ready`, plus a `count(*)` per job (O(Q²) per drain). Offline files go into
  an in-RAM `blocked` list that is bound as `NOT IN rarray`.
- **Counts.** `Catalog::status` runs 8 `count(*)` queries over the library.
- **Thumbnail cache upkeep.** The heal sums every entry in one transaction, at open, on the GUI thread. Eviction scans past
  the kept height's rows.

### 1.2 Rules

- **RAM does not grow with the library, and nothing is capped** (user decision, 2026-11-25; commit `14856c5f`). No
  structure may scale with the file count: lists are paged, sorts spill to disk, and sets live in the catalog or in
  scratch files. Working sets are fixed constants chosen for speed. There is no byte budget, no semaphore of shares, no
  reservation derived from installed RAM, no SQLite heap limit and no job-object ceiling. The whole-process figure in §2
  is an estimate for the reader, not an enforced or asserted ceiling. A pass is bounded by its count of files in flight
  (`Options::slots`), which is backpressure, not a memory cap.
- **Results are identical:** pairs, grid order, filters and counts. Where they are not, the deviation is stated in the
  step and collected in §7 (Q-D).
- **Disk and time are stated at 1B.**
- **The schema is edited in place until the first release.** `RELEASED` is empty (`crates/catalog/src/classify.rs`),
  `MIGRATIONS` is empty, and there is no back-compat (`docs/plans/HEADLESS_SESSION_PLAN.md`, decisions): a catalog made by
  an older build is carried by a rebuild or made again. The post-freeze machinery (2.3) is needed only once a release
  freezes the baseline.
- **Process.** File edits with the editing tools, validation batched at the end of the work, native Windows builds, commits
  only when asked, on the checked-out branch, no new branches. `docs/plans/CONSISTENCY_PROGRAM_PLAN.md` (its rules
  paragraph) states these in full.

### 1.3 Decisions taken by the user

On 2026-11-07, still standing:

- PDQ radius stays exactly 31.
- Batched commits are accepted.
- Exact global grid layout, provisional briefly while a list builds.
- The Q-D deviation set (§7) is accepted as a whole. Moot entries are struck there.
- Thumbnail cache-full memo: Q-T4 (a).
- Range-filter indexes are opt-in per column: Q-G1 (a), step 7.17.
- The NTFS USN-journal incremental rescan is included: Q-S1 (b), step 3.9. It is the one journal pass; the MFT plan
  keeps the full MFT read and the helper (Q-N1, decided 2026-11-25).
- **Value truth across scan sources.** The walk and step 3.9 treat directory-index values (size, mtime and creation
  time, as a directory listing returns them) as the truth.
  - **The MFT read takes the file records' values instead (user decision, 2026-12-02):** `$STANDARD_INFORMATION`'s
    times and the unnamed `$DATA`'s size, read in its one sequential sweep of the MFT. Reading the directory indexes
    raw, as this rule had it, measured at 29 min more on E: (35.7 GB of index in 896,131 random reads) on top of the
    MFT's 7.8 min, to copy values that differ from the records' only where the index copy is stale. The first relist
    of such a file's folder records the listing's copy: deviation J-g. See `docs/plans/NTFS_MFT_SCAN_PLAN.md` (Context,
    Values; The MFT read, Values from the file records).
  - MFT rungs filter folders by whether the client's token has FILE_LIST_DIRECTORY access, so their folders equal the
    walk's.
  - `docs/plans/NTFS_MFT_SCAN_PLAN.md` carries this value rule (its Context, Values, and the MFT read's Values from the file records), and its
    Scope paragraph points here: Q-N1 (decided 2026-11-25) makes this plan's 3.9 the one journal pass.
- **No volume service.** The ladder is: the per-session helper (MFT read where elevation is silent), then 3.9, then the
  walk. Revisit this if the app ever ships with an installer to non-admin users.

On 2026-11-07, now moot:

- "One BASELINE schema edit, then freeze": the baseline is edited in place until the first release (§1.2), so the plan's
  schema changes land as ordinary baseline edits.

Later decisions that bind this plan:

- **2026-11-24: the command line is removed,** with its `borders --csv`, `borders --import-review` and `dups` commands. The
  developer's driver is `pg-driver` (`crates/driver`), which runs the app's own service in its own home folder
  (`docs/plans/HEADLESS_SESSION_PLAN.md`).
- **2026-11-24: no back-compat** for flags, settings, preference files or catalogs (same plan).
- **2026-11-25: no memory caps** (`docs/plans/ADAPTIVE_READERS_PLAN.md`, status). It was confirmed for this plan the same
  day: keep the size-independence goal, drop every cap (§1.2).
- **2026-11-25: leases stay as they are** (`docs/plans/BACKGROUND_JOB_AUDIT_FIXES.md`: `scan_leases` with a heartbeat; no
  `work_leases`, fence token or counter heartbeat).
- **2026-11-25: the catalog model of `docs/plans/NTFS_MFT_SCAN_PLAN.md` (its Catalog section and step 1) is adopted:**
  - **a row per link:** a `links` table holds each name of a file (folder, name, order key and the listed values), so a
    hard-linked photo shows in each of its folders; ratings and analysis stay per file. A file's own size and mtime are
    those of its present link with the greatest (mtime, size), which no read order can change;
  - **volume-relative paths:** a `volumes` table keyed by serial; folders and roots are (volume, path inside it); the
    drive letter is never stored; an unplugged volume is offline, not missing;
  - **a `folders` row for every directory,** with its identity (volume, file_ref) and `parent_id`.
- **2026-11-25: the order of the schema changes:** `docs/plans/CATALOG_SIZE_PLAN.md` Phase 2, then the MFT plan's step 1,
  then this plan's Phase 2 (Q-N3).

Every other open question takes the recommended option unless the user says otherwise (§7).

### 1.4 What changed in the code since 2026-11-07

These facts decide how each step is re-based:

- **Lanes.** The background job runs one lane per physical drive (`crates/library/src/lane.rs`; `lanes.rs` decides them).
  Each lane runs its own round over its volumes: `Scans, Import, Thumbs, Placeholders, Hashes, Pairing, Borders`, in
  `PassMask` order. Passes on different drives run at once, and CPU is shared through `CpuGate`
  (`crates/jobs/src/governor.rs`). Pairing runs on one lane at a time (`PairGate`). Removals and crops are services on
  their own threads, not passes; a removal parks the lanes of its folder's volumes (`crates/library/src/coordinator.rs`,
  `removals.rs`).
- **Seen set.** `files.last_scan` and `files_fresh` are gone (`docs/plans/SCAN_OPTIMIZATION_PLAN.md` Phase 3). A walk
  records what it saw in `temp.scan_seen`, and unseen is `not_seen!()` (`crates/catalog/src/sql.rs`).
- **Root scope.** `folders.path_key` starts with the case-folded drive or UNC share (`crates/model/src/rules.rs`), so
  `under_root!` (a `path_key` range, `crates/catalog/src/sql.rs`) is drive-exact and case-exact as the rules define.
  `files.order_key` is still drive-free.
- **Pairing.** PDQ pairs are owed through a `pairs_owed` queue, and hashes through `hashes_owed`, guarded by
  `meta.pairing_epoch` (`crates/catalog/src/baseline.sql`). The pass reloads every stored picture and joins each slice of
  200,000 owed pictures against them in RAM (`crates/import/src/pairs.rs`, `pg_dedup::join`). An owed picture is present
  and not pending; a stored one is any picture with hashes, missing and pending included. Readers see
  `present_pdq_pairs`.
- **Removal.** Removing a folder hides its files by per-row `missing = 1` writes while its lanes are parked, then deletes
  them for good in pages (`crates/catalog/src/removal.rs`, steps A to E). `add_root` refuses a folder whose removal is
  pending (`RemovalPending`).
- **Thumbnails.** The cache keeps `checkpoints(height, volume, seq)`. A round reads the changed candidates through
  `files_seq` and merges them with the cache's entries (`crates/thumbs/src/pending.rs`;
  `docs/plans/BACKGROUND_JOB_AUDIT_FIXES.md` §10). The catalog is no longer ATTACHed on that path.
- **Placeholders** (ThumbHash placeholders, not cloud placeholders, which the MFT plan's section 4 covers) are their own pass
  after Thumbs (`crates/thumbs/src/placeholders.rs`), over `pending_placeholders`.
- **Schema.** One baseline file (`crates/catalog/src/baseline.sql`), `BASELINE_SCHEMA = 1`, `MIGRATIONS = &[]`.
  `prepare` decides through `classify` (`Open`, `Upgrade`, `RebuildCarry`, `MoveAsideThenCreate`, `Refuse`).
- **SQLite build.** The rusqlite fork's `photo-gallery-defaults` feature sets `SQLITE_DEFAULT_MEMSTATUS=0` and lookaside
  `1200,200` (`vendor/README.md`). `.cargo/config.toml` is gone. rusqlite 0.43 has the `hooks` feature on.
- **Connections.** Every connection uses `SETTINGS` (8 MiB cache, `temp_store = MEMORY`, `busy_timeout = 5000`,
  `wal_autocheckpoint = 0`). Prepare and the pairing pass use 16 MiB, the roots reader 2 MiB, and the grid reader raises
  its own to 256 MiB per job (`crates/app/src/reader.rs`). The thumbnail cache's writer uses 16 MiB.
- **Filesystems.** On Windows, non-NTFS roots and SMB shares are refused when added and when scanned
  (`crates/scan/src/refusal.rs`). Opaque disks are refused (`docs/plans/STORAGE_AND_CLEANUPS_PLAN.md`).
- **Two app instances** can open one library: nothing refuses a second instance. Cross-process designs therefore still
  matter, but only between app instances. `pg-driver` never opens the user's library.
- **Startup.** `App::open` runs `prepare` and the thumbnail cache's open, heal included, on the GUI thread
  (`crates/desktop/src/app.rs`). The preparation is a builder with a progress report and no cancel
  (`crates/catalog/src/progress.rs`).

### 1.5 How to read the plan

- **D1-D38** are cross-area decisions (§3).
- **§5** lists alternatives that were considered and rejected, with the reason.
- **R1-R-USN4** are residuals: costs proven unavoidable (§6).
- **Q-…** are open questions, with the recommended option first (§7). **Q-D** is the set of accepted deviations.
- **Numbered steps** (for example 2.4 or 3.9) are the implementation units (§4).
- **Status words:** *moot* means the step's goal is met another way or no longer exists; *re-based* means its goal stands
  and its design follows today's code.

## 2. Target bounds at 1B

All values are for 1B files unless noted. "NVMe" means a warm or cold NVMe catalog volume. "Today" is the state at
2026-11-25.

- **Scan walk.**
  - Today: 25-35 GB identity set, 20-30 GB in-RAM seen set, a whole folder's listing and rows, two copies of each pending
    subfolder.
  - After: a few MiB of Rust plus the connection caches. The seen set and the identity set are temp tables on disk
    (about 30-45 B per entry). Frames spill only above 16K pending subfolders, at 8-20 B per frame.
  - Time: a no-change rescan walk reads every listed entry and probes the catalog once per entry: 200-400 GB of reads,
    1-4 h on NVMe (R-SCAN). A folder with more than 16K entries is listed twice. Full walks run for: a first scan, a 3.9
    fallback, a verification walk (Q-S5), a requested Full rescan, Linux roots, and detachable volumes; where the helper
    can elevate, a first scan and a Full rescan of any root take the walk or the MFT read by cost (a probe walk with a
    budget of a tenth of the read's time; `docs/plans/NTFS_MFT_SCAN_PLAN.md`, Which source a scan takes).
  - With the MFT plan's model (§1.3) the walk also writes a folder row for every directory (once, on a first scan) and a
    link row per name.
- **Journal rescan (NTFS, 3.9).**
  - Today: a full walk.
  - After: about 140 MiB, constant in n: 1 MiB read buffer, at most 40 MiB record groups, 24 MiB dirty set, 24 MiB intents,
    16 MiB mirror cache, plus the walk's bounds for in-place sub-walks. These are fixed working sets, not shares of a cap.
  - Disk: a folder row per directory (the MFT plan's model, 1-7 GB at 10-50M directories) plus `folder_journal` beside it
    (about 60-100 B per directory). Scratch about 60 B per journal record. Measured 2026-12-05 on C:, D: and E: (1.64 M directories, the MFT plan's Measurements), the
    folder rows come to about 0.2–0.3 GB, inside that range.
  - Time: O(volume records + dirty-folder entries + sub-walk entries + affected rows). No change: at most 0.2 s. 10K
    changes: 1-3 s. A 1M-record day: 45-100 s.
- **Scan identity pairing** (`crates/catalog/src/pair.rs`).
  - Today: reads the fresh rows from `temp.scan_seen` in 1,000-id batches, so RAM is O(changes). Exceptions: on a
    renumbered volume every row rebinds, and the replaced and deleted id lists become O(root). The `unpaired_with_data`
    count reads every unpaired row under the root on each scan.
  - After: about 1 MB; the replaced and deleted ids are `thumb_forget` rows on disk until drained (3.5). A stop takes
    effect between pages.
- **mark_missing and removal.**
  - Today: 8 GB of ids (removal), plus O(folders) and O(unseen) vectors (mark_missing).
  - After: about 1 MB. WAL at most about 26 MiB per commit.
  - Time: removal takes 3-80 h on NVMe at 1B, while the lanes of its volumes are parked (R8). It resumes where it stopped.
- **Work lists** (import, hashes, placeholders, borders).
  - Today: 90-120 GB each.
  - After: at most a 256 KiB page plus an 8 MiB folder cache. About 1M fetches at about 1 ms each.
- **Version recomputes** (import, borders, taken zone, pairing, key algorithm, thumbnails, held extensions).
  - Today: one transaction each inside `prepare`, on the GUI thread: 200-300 GB of WAL for the import bump, and hours
    with no window. The key recompute holds every folder in RAM.
  - After: `prepare` is O(1) for these. Pass A runs 1-2 h in the background, and reads stay exact throughout (D20).
- **Status, writer counts, pass totals.**
  - Today: `count(*)` over the library: 30-90 min, longer with the pairs term.
  - After: one `counts` row, about 1 ms per call. A writer drain is O(Q).
- **Write-back queue.**
  - Today: O(Q²) per drain, whole-file reads (RAM O(file size)).
  - After: `next_ready` is O(10 log Q). Offline: at most 16 root probes plus 16 folder probes per 30 s, off the drain thread.
    Streaming copy and hash with 1 MiB buffers.
- **PDQ pairing.**
  - Today: about 270 GB at the peak, and a hard failure above 268M pictures.
  - After: O(slice): the owed slice plus a fixed read window over an on-disk store. The store's disk size and the time
    figures come from the Phase 5 design round (5.0). The 2026-11-07 figures (2.1 TB of sheets, about 26 core-days for a
    first import, pair lag at most 70 min) were for a layout that is not the shipped join's.
- **Duplicates filter.**
  - Today: EXISTS probes, O(hash run or pair degree) per row.
  - After: O(log n) per row through `hash_runs` and `pdq_near` (D27). Disk 2-20 GB.
- **Thumbnail pass.**
  - Today: 50-70 GB owed list on a first pass or after an eviction; the incremental merge reads entries across every
    height.
  - After: a page of candidates plus a page of cache probes, and an ExtSort spill when an incremental round's owed set
    passes one page.
  - Time: a first pass per height reads N rows (14-28 h at 1B), and resumes after any number of stops.
- **Thumbnail cache upkeep.**
  - Today: heal O(entries) on the GUI thread; eviction scans past the kept height.
  - After: O(heights) at open. Heal runs in 65,536-id chunks on the writer. Eviction costs O(H log E + victims).
- **Grid list, sorted list, refresh.**
  - Today: 56 GB in the reader plus 60-120 GB in the client; a sorted view peaks at 90-130 GB; every refresh reloads.
  - After: about 11 MiB in the client, plus a window of at most 9.6 MB worst case. A build is a fixed working set (about
    330 MiB transient), and the run lives on disk: 80 GB in name order, 96 GB sorted.
  - Time: a cold build takes 20-30 min warm (hours cold) in the background, with a live top-K preview. A refresh costs
    O(changes × log n).
- **Name filter.**
  - Today: a scan of the scope per edit.
  - After: `names.sqlite`, 30-80 GB. O(candidates + lag + sort) for every needle length.
- **Range-filter indexes** (opt-in, 7.17): 20-30 GB per opted-in column, built online in 1-2 h per column.
- **Folder tree.**
  - Today: O(folders) three times (catalog result, client, Qt model).
  - After: under 4 MiB plus about 175 KiB of slots. 1.5 GB of per-generation files at 10M folders. Build 10-30 s.
- **Facets.**
  - Today: a `GROUP BY` sorter over the scope.
  - After: under 70 MiB. 12 GB contribution log, transient.
- **Crops.**
  - Today: the id list comes from the client's entries (8 B per bordered file).
  - After: under 2 MiB, streamed from the catalog.
- **In-app folder picker** (non-Windows only).
  - Today: `pg_platform::dir::folders_in` lists the whole folder on the GUI thread.
  - After: at most 4 MiB in RAM, then a spill-sorted file on a worker. Off the GUI thread.
- **Qt/QML edge.**
  - Today: i32 rows; an absolute `contentY` that float32 misplaces past about 645K rows.
  - After: slots at most floor((viewH + 3000) / min_pitch) + 4. Per frame O(slots).
- **Catalog rebuild** (mismatch or corruption).
  - Today: one transaction, WAL about the DB size, about 3× disk, days of random index inserts, before any window shows.
  - After: about 274 MiB plus the largest index / 32768 for SQLite, O(1) Rust. Disk: kept + building + sorter, at most
    2 × the largest index (R1). 6-12 h on NVMe, resumable, behind a stoppable progress window.
- **Startup.**
  - Today: `prepare` and the cache heal on the GUI thread.
  - After: a normal start is unchanged. A rebuild or a long step shows a stoppable progress window.
- **SQLite temp and WAL.**
  - Today: temp in RAM; no WAL ceiling within a round.
  - After: temp on disk. WAL at most a 512 MiB ceiling plus one batch (at most 26 MiB). No read transaction exceeds 2 s
    (D31).
- **Whole process (an estimate, not a ceiling).**
  - Connection caches: 8 MiB per open connection, 16 MiB for prepare and pairing, 256 MiB for the grid reader while it
    runs, 16 MiB for the cache writer: under 0.5 GiB at a typical connection count.
  - Per lane: its pass's files in flight (`Options::slots`, about the slot count × the file size), plus the pass's fixed
    working set (largest: the journal pass's 140 MiB, or the PDQ slice).
  - Plus the grid build's transient, facets, the client window and tree, and the picker: about 0.45 GiB.
  - All of it is constant in n. Phase 8 records the measured peak beside the estimate and asserts only that it is flat
    between N and 10N.

## 3. Cross-area decisions

**D1. Schema route. Re-based.**

- Until the first release, every schema change in this plan is an edit to `crates/catalog/src/baseline.sql`. A catalog
  of another layout takes `classify`'s `RebuildCarry`, or is made again; there is no migration (§1.2).
- After the release, `MIGRATIONS` gains `Step` kinds for large tables: `RebuildTable` (exclusive), `Shadow` (an online
  access path) and `Upgrade` (an online recompute or recount), beside today's `Sql` and `Rust`. A guard test refuses
  `CREATE INDEX` on `LARGE_TABLES` in migrations (2.3).
- Why: the 2026-11-07 reason (one coordinated edit, then a freeze, because three areas each claimed `MIGRATIONS[0]`)
  is gone with the migration chain. `files.last_scan`, whose FK forced a 12-step rebuild, no longer exists.

**D2. Temp policy. Fork change pushed** (`6f5c6da` on the fork's `photo-gallery-0.43.0`; this repo's pin moved to it, not yet validated). `SQLITE_TEMP_STORE=0` in the fork's `photo-gallery-defaults` feature, and
`temp_store = MEMORY` removed from `SETTINGS` and from the thumbnail cache's legacy read
(`crates/thumbcache/src/reader.rs`). Why: temp data must not occupy RAM; today that includes the scan's seen set.

**D3. Connections. Re-based.** Every connection says what it is for (a `Role`), so the harness can label its census and
the authorizer can allow its statements. Caches stay fixed per role at today's values (§1.4). A role is not a cap, and
caches are not derived from RAM. Roles: Keeper, Pool, Grid (the 256 MiB reader), Inbox, Lane (one per drive),
Coordinator, Pairing, Prepare, Rebuild phases, Upgrade, Removal, RootsReader, ThumbWriter, ThumbReader, Names
(`names.sqlite`, 7.16), Watch (the USN watch's read-only reader, 3.9).

**D4. Connection home. Re-based.** `pg_schema` does not exist. Connection setup stays in `pg_catalog::core` (`open`,
`read_only`, `register`) and the cache's own in `pg_thumbcache`. The parts that need FFI the safe rusqlite API lacks
(`sqlite3_db_cacheflush`, the CACHE_WRITE status, `sqlite3_temp_directory`) go in `pg_platform::sqlite`, beside
`openable_folder` and `attach_bytes`. `pg-catalog` and `pg-dbfile` forbid unsafe code, so they cannot host them. The WAL
hook comes through rusqlite's `hooks` feature.

**D5. Work lists. Re-based.** Keyset cursors for import, hashes, placeholders and borders (4.1). The thumbnail pass keeps
its checkpoints and pages its rounds (4.6). There is no retry list: Retry marks rows pending
(`crates/catalog/src/ledger.rs`).

**D6. Cursor snapshot semantics.** A cursor yields **the subset of today's start snapshot that still qualifies when
visited and has not been re-stamped** (`seq ≤ S0`). Skipped rows go to the next pass, and `lower_total` keeps
`done == total`. This is a stated deviation (§7 Q-D). Exactness would need either an O(n) start materialization or a
snapshot held for the whole pass; both were rejected (§5).

**D7. `analysis_removed`. Re-based.** Today `analysis_removed` sets `pending = 1`, and `analysis_removed_stamp` stamps
`changed` (`crates/catalog/src/baseline.sql`). With `borders_due` on files (2.1), the one removal body also clears
`files.borders_due` and stamps `seq`. One definition for every removal path.

**D8. `pending` stamping. Re-based.** `pending` becomes 0, 1 or 2, where 2 is "stale since an Upgrade Pass A" (2.5).
Writers set `pending` only. Today `files_pending_changed` recomputes it, and `files_source_changed` stamps `seq` and
`changed` on size, mtime, turns or missing changes. A new trigger, `files_pending_stamp` (AFTER UPDATE OF pending, WHEN
old = 0 AND new ≠ 0), stamps `changed` and `seq`. Upgrade Pass A suppresses only that stamp, through an in-transaction
`counts.bulk` flag. Every CASE test reads `pending <> 0`. The 2026-11-07 `pend_batch` duties are moot (D25).

**D9. Root scope. Moot.** `folders.path_key` includes the drive, so `under_root!` is a drive-exact range. Scan pairing
reads its fresh rows from the scan's own seen set, so it never needs a key range over files. There are no anchors, no
`unpaired_anchor` and no `files_unpaired_*` indexes. What remains: `folders.match_key` and `files.order_key` are
drive-free, so any reader that ranges over `order_key` to mean "under a root" must add the `under_root!` folder test.
`file_by_path` already does (`crates/catalog/src/lookup.rs`). After the MFT plan's step 1 (§1.3) a root is
(volume, path inside it), so `under_root!` becomes a volume plus a key range, exact by volume instead of by drive letter,
and `order_key` lives on `links`.

**D10. Missing writes. Partly done.** Per-row writes in `mark_missing` (`crates/catalog/src/roots.rs`) and in the
removal's hide step. One folder-wide write remains: `mark_unheld_missing` (`crates/catalog/src/lifecycle.rs`,
`WHERE ext = ?`), which becomes a paged per-row Upgrade step (2.5). An authorizer allowlist under the `instrumented`
feature enforces the rule (3.8). Why: a folder-wide UPDATE of `missing` fans out through every trigger in one
transaction. With links (§1.3), a sweep deletes unseen links per row, then flips `files.missing` per row for the files
left with no present link; both kinds of statement are on the allowlist.

**D11. Dups derivation. Re-based.** The identity counters derive from `hash_runs`, and all counters live in the `counts`
row. Group tables are deferred with M3 (Q-N2).

**D12. Facets.** Chunked, with a contribution log.

**D13. Import flush. Done, by another route.** The import stores header facts only, and the Hashes and Pairing passes do
the rest. There is no in-RAM hash session.

**D14. Spill. Re-based.** A new crate, `pg-spill`: ExtSort, SpillQueue and SpillStack (mark and truncate), PagedFile, the
name codec, ReorderSpill and ScratchRoot. Out of disk space is a typed error (Q4). There is **no RAM budget:** each user
takes a fixed sort buffer (16 MiB by default, sized for speed), and nothing shares out or waits on memory. ScratchRoot
keeps a **disk** reservation ledger, because disk is the resource that can run out. Why: the 2026-11-07 interactive and
background RAM shares are a memory cap (§1.2).

**D15. Guard toolkit.** One toolkit in `pg-catalog`'s `fixture` feature (`crates/catalog/src/fixture/plan.rs`). The order
is fixed: the toolkit (1.3) comes before keyset (1.5).

**D16. Leases. Moot, replaced.** Leases stay as `docs/plans/BACKGROUND_JOB_AUDIT_FIXES.md` left them: `scan_leases(id,
root, holder, heartbeat)`, a wall-clock heartbeat, expiry at `SCAN_LEASE_SECS`, and `HeldLease::hold` as the first
statement of each guarded transaction (`crates/catalog/src/lease.rs`). A step that needs exclusivity between two app
instances (Upgrade 2.5, the tier-1 writer in Phase 5) adds a kind to that table, with the same rules. There is no
general `work_leases`, fence token or counter heartbeat.

**D17. Schedule. Re-based.** The lane round stays: `Scans, Import, Thumbs, Placeholders, Hashes, Pairing, Borders`, per
lane. The 2026-11-07 problem (an unsliced removal ahead of Scans starving requested scans) is gone: removals are a
service that parks only its own volumes' lanes, and a request preempts only its own lane. Added:

- **Upgrade** is a catalog-wide service thread in the coordinator, like removals. The passes it gates return
  `UpgradePending`, and the lane skips them until the step lands (D32).
- **Names** (7.16) and **tier-1 upkeep** (Phase 5) are catalog-wide, so they run behind a gate like `PairGate`: one lane
  at a time.
- A pass that returns `Busy{until}` is skipped, and the lane wakes itself at the earliest deadline (it already does for
  `BUSY_RETRY` and the failure backoff).

**D18. WAL. Re-based.** `journal_size_limit` 64 MiB. WriteBatch commits at a frame budget F = 16 MiB / page size (through
`sqlite3_db_cacheflush` and CACHE_WRITE). The live WAL is read with a NOOP checkpoint, `(pnLog, pnCkpt)`: in NOOP mode
SQLite takes no lock but reads the WAL index header, so the values are current across processes. That read is the
control input. The WAL hook's high-water is not: it only rises, misses other processes' commits, and a checkpoint never
lowers it. It is a harness metric (§8). Before a background batch, while the live WAL is above WAL_CEILING = 512 MiB, a
stoppable loop runs:

1. a PASSIVE checkpoint;
2. if `pnCkpt < pnLog`, readers still pin the WAL: sleep 100 ms and go back to 1;
3. once the WAL is fully backfilled, new readers take read slot 0 and need no WAL frames, so only older readers can
   block a reset: a RESTART with a 50 ms busy budget, retried after a 100 ms sleep until it succeeds.

Past a deadline the batch returns `Busy{until}` (D17) instead of writing past the ceiling. With every read under
READ_TX_MAX (D31), the loop ends within about READ_TX_MAX once the backfill is done. Today `wal_autocheckpoint = 0`, and
checkpoints run at the end of a writer's work and when a session save finds the WAL over its size
(`Catalog::checkpoint_passive`, `checkpoint_if_wal_over`). Those stay; the batch ceiling adds the bound inside a long
write.

**D19. Open API.** `Catalog::open(path, rules, Role)` everywhere (about 15 production call sites). New errors:
`Rebuilding`, `Migrating`, `UpgradePending{steps}`, `RebuildBlocked`, `KeptChanged`, `NoSpace`, `OutOfSpace`.

**D20. Version recomputes.** They become Upgrade steps. `prepare` writes the new mark and step keys in O(1). Pass A
rewrites the flags in id order with no index writes (tri-state flags). Every reader goes through cursor-relative
`pending_now!` and `taken_now!`, so it is exact. Fixed seeded step keys. The steps: import, borders, taken zone, pairing
(`owe_pairs_again`), key algorithm (`recompute_keys`), thumbnails, and held extensions (`mark_unheld_missing`).

**D21. Temp dir.** `<catalog>.scratch/sqlite` (one ScratchRoot name), created first. On Windows it is aliased with
`openable_folder` (in the data folder's `sqlite-aliases`, which `Layout` names); on Unix the path bytes go to
`sqlite3_temp_directory`. Why: Windows temp paths need the aliased form.

**D22. Counters.** One seeded `counts` row: status, work totals, write queue, PDQ bands, identity. Each family has its own
recount cursor, `2^62` when idle. Present pairs = Σ bands. A definition change is an Upgrade recount step.

**D23. Rebuild protocol.** Move aside at Start into rollback-journal mode (refused if the file is in use). Manifest plus
owner heartbeat. Chunked copy with FKs off. Indexes from exact text. Ordered FK merge. Derived state from sequential
merges and ExtSort. Classified errors with corruption salvage. Swap by a built token: a random 128-bit value the manifest
records and Finish writes into the built file's `meta`. A file index or size and mtime would not do: FAT's index can
change on the rename itself, SMB ids may be absent, ReFS needs 128 bits, Linux `st_dev` changes across a reboot, and a
copy keeps mtime. The `Rebuilt` notice stays as today (posted once by `App::open`), and the manifest decides it. Why
(§5): the change counter protects the kept file.

**D24. Uniqueness.** Every UNIQUE or PK constraint on a large rowid table becomes a named unique index, and every FK child
column is indexed, both enforced by lints. Today's inline constraints: `files UNIQUE(volume, file_ref)`,
`folders.path_key`, `roots.path`, `root_removals.path`, `file_failures(file_id, pass)`, `notices.key`,
`folder_failures.path_key`, `file_writes PK(file_id, kind)`. Only the large tables need it (`files`, `folders`,
`file_failures`, `file_writes`). Why: the rebuild's ordered merges drop and recreate them.

**D25. PDQ pair definition. Re-based on the owed queue.** The definition is today's: each owed picture (present, not
pending) pairs with every stored picture (any picture with hashes, missing and pending included), and readers filter
through `present_pdq_pairs`. The queue makes the result independent of when the pairing runs. The 2026-11-07 session
clock (`meta.pdq_batch`, `files.pend_batch`, `formed`) is moot: it existed to reproduce an import-time index load that no
longer exists.

**D26. PDQ storage. Re-opened.** An on-disk store of the stored side replaces the in-RAM `Joiner` store (Phase 5). The
2026-11-07 forms (thin and fat sheets, the heavy core with exactly-once emission, attribute planes, HEAVY_ENTER = 512)
were designed for 8 × 32-bit chunks. The shipped join uses 16 chunks of 16 bits, with 17 probes per chunk on permuted
diagonals (`crates/dedup/src/join.rs`). The layout is decided in the Phase 5 design round (5.0). Plane P is moot (D25).

**D27. Duplicates filter.** Pure SQL. `hash_runs.present` with `present_xor`, and `pdq_near.n` over pairs, replace today's
EXISTS forms (`crates/query/src/lib.rs`). Duplicate-status flips stamp `files.changed`, so Duplicates views get deltas.
The heavy-file part (`pdq_heavy.near`) waits on 5.0.

**D28. Ordered sinks.** A non-blocking spilling reorder buffer (`Order::Index{window_rows}`). There is no byte window:
the RAM window is a row count, and rows past it spill (1.8). The pipeline carries the item through to the sink on every
path.

**D29. Qt numeric edge.** Ranks and counts as exact f64 (n < 2^48 by the SQLite file format). File ids as decimal
strings (today they cross as `f64`, `crates/desktop/src/shell.rs`). The scene graph sees only viewport-relative
px < 2^14, and the slot layer sits outside the Flickable's content item (P10). Rectangles snap to whole pixels. Every
queued rank is an `ItemRef`. Why: float32 misplacement past about 2^24 px rules out absolute positions in the scene graph.

**D30. View layer.** `WindowView.qml` (a plain Flickable plus a non-moving slot layer that is a sibling of its content
item, P10) over a Rust `SlotWindow`. The ListView behaviours the views relied on are ported from Qt 6.12 and pinned by a
golden table. `WheelListView.qml` is used today by `GalleryGrid.qml`, `FolderTree.qml` and `FolderPickerDialog.qml`.

**D31. Read snapshots.** READ_TX_MAX = 2 s for every catalog and cache read, except the rebuild's building file. Long sets
are read by converging paged reads, which give an exact snapshot at their final instant. Today's long snapshots:
`mark_missing`'s read, `status`, the work lists and `list_grid`.

- **The census** records snapshots where they are held: in a VFS shim under `instrumented` (1.2), at the WAL read locks.
  A wrapper around explicit transactions would miss autocommit reads and a `Rows` kept alive across slow work, which are
  the likely offenders. Polling `sqlite3_txn_state` from another thread is unsound on `NO_MUTEX` connections, and the
  commit and rollback hooks never fire for a read-only transaction.
- **What it proves.** Spans of at most READ_TX_MAX do not alone bound the WAL: overlapping readers can leave no instant
  with none in the WAL. The bound comes from D18's loop, which waits for the backfill, after which new readers stop
  using the WAL. The harness asserts the sampled live WAL stays at or under WAL_CEILING plus one batch; the census is
  the diagnostic that names the offender when it does not.

**D32. Gates.** `Catalog::gate(Need)` is checked inside the catalog API (the work lists, crops, pairing), never in
callers.

**D33. GUI writes. Partly done.** Ratings, turns, border marks and settings go through the window-writes thread
(`crates/desktop/src/worker.rs`). Still on the GUI thread: `save_view` and `delete_view` (`crates/desktop/src/shell.rs`),
`add_folder` and `remove_folder` (`crates/desktop/src/library.rs`), and the thumbnail cache's open and heal. Missing: the
commit stamp and the client overlay held until it is covered (7.15). `docs/plans/GUI_THREAD_PLAN.md` overlaps this.

**D34. Pending removals. Moot, replaced.** Removal hides its files by per-row `missing = 1` writes while its lanes are
parked, so every reader already excludes them through `missing = 0`. There is no reader mask, and no as-of counts. What
remains is the RAM of the hide and delete steps (3.4).

**D35. Thumbnail pass state. Re-based on the checkpoints.** The state is today's `checkpoints(height, volume, seq)` plus
the eviction count in `checked`. The 2026-11-07 per-height laps, `todo`, `lost` and walk cursor are not built: the
checkpoint already makes an incremental round O(changes). What 4.6 adds is paging, so the first pass and a reset height
are bounded too. A cache layout change edits the schema in place at `CACHE_VERSION` 1 (no bump before the first
release, `crates/model/src/versions.rs`); a cache whose schema differs from this build's starts over.

**D36. Startup.** `prepare` is O(1) except for a rebuild. A rebuild runs on a worker behind a stoppable progress window.
The cache's heal leaves the open (4.5).

**D37. USN journal rescan. Re-based; the one journal pass (Q-N1).** State-based: the journal only names dirty folders.
Listings through the walk's own `visit_folder` are the truth. Per-root cursor (seeded by a complete walk or an MFT read; 3.9), per-directory state
in a side table of `folders` (the 2026-11-07 `usn_dirs` mirror, now that every directory has a folder row), census,
ordered replay through the same writer, staleness and access rules, the own-write bracket, unprivileged read gated by a
self-test. With a row per link, there is no winner link to choose (3.9). Details in 3.9 and §5.

**D38. Seen floor. Re-based on the seen set.** A walk's unseen set is `not_seen!()` over the root, as today. A journal
pass's unseen set is the rows of its scopes (relisted folders, sub-walked subtrees and dropped refs) that it did not
claim. Its claims go into the same seen sets, so `mark_missing` runs the same statement over the scopes instead of the
whole root. After the MFT plan's step 1 the sets are two, keyed by scan: `temp.scan_seen_links(scan, id)` and
`temp.scan_seen_files(scan, id, unpaired)`; the sweep deletes unseen links, then marks missing the files left with none
(D10). There is no `file_seen`, `scans.floor` or sentinel scan. Why: SCAN_OPTIMIZATION Phase 3 measured the per-row
seen stamp as most of a rescan's cost and removed it.

## 4. Phases

**Commit policy.** One commit per phase when a commit is asked for (§1.2). After all of them, one
`just build && just lint && just test`, then fix forward. Forward dependencies are marked with `→`.

**Oracles.** Every equivalence oracle is the old code or SQL kept under `cfg(test)` or the `fixture` feature.

**Order across plans.** `docs/plans/CATALOG_SIZE_PLAN.md` (the `mfolders` table and the `path_name_key` expression index)
also rewrites `files`. With in-place baseline edits the two no longer need one coordinated migration (its D5). The
catalog-size plan lands first (Q-N3, decided 2026-11-25), and its key replaces `order_key` in 3.6, 4.1 and 7.4. Then
`docs/plans/NTFS_MFT_SCAN_PLAN.md` step 1 (§1.3: links, volumes, volume-relative paths, a folder row per directory), then
this plan's Phase 2. So this plan's statements are written against the catalog that step leaves:

- what names a place (folder, name, order key, the listed values) is on `links`; identity, `missing`, `pending`, `seq`,
  `changed`, `borders_due` and the per-file data stay on `files`;
- the grid, the tree, facets, the name filter and crops read links (one entry per link); work lists, thumbnails, PDQ,
  the Duplicates filter and the counters read files;
- a root is (volume, path inside it), and `under_root!` a volume plus a key range;
- the scan's seen sets are the two of D38.

The steps below name today's tables where they describe today's code, and that catalog where they describe the change.

### Phase 1: Shared foundations (no behaviour change)

**1.1 Temp storage on disk.**

- **Files:** the fork's `libsqlite3-sys/build.rs` (`photo-gallery-defaults`), `vendor/README.md`,
  `crates/catalog/src/schema.rs` (`SETTINGS`), `crates/catalog/src/core.rs` (the compile-option test),
  `crates/thumbcache/src/reader.rs`, `docs/plans/DATABASE.md`.
- **Change:**
  - `SQLITE_TEMP_STORE=0` beside `SQLITE_DEFAULT_MEMSTATUS=0` and the lookaside in the fork's feature, pinned by the same
    test.
  - `SETTINGS` drops `temp_store = MEMORY` and gains `journal_size_limit = 67108864`.
  - Every production ORDER BY is total.
  - Measure the first-scan and rescan benches before and after (`crates/bench`). `temp.scan_seen` moves from RAM to a temp
    file, which is mostly page cache, but SCAN_OPTIMIZATION's measurements assumed RAM.
- **Tests:** the compile option; a 400k-row sort raises the heap highwater by less than 8 MiB; a 200k-row trigger UPDATE
  journals on disk; a lint (`no_memory_temp`) refuses `temp_store = MEMORY`.

**1.2 Connection setup, roles, hooks, URIs.**

- **Files:** `crates/catalog/src/core.rs`, `crates/catalog/src/types.rs`, `crates/platform/src/sqlite.rs`,
  `crates/thumbcache/src/schema.rs`, every `Catalog::open` caller (D19), `crates/app/src/catalogs.rs`.
- **Change:**
  - `open(path, rules, Role)` sets `SETTINGS` and the role's cache.
  - One composed progress handler: today's `cancel_when` plus, under `instrumented`, a step counter.
  - Under `instrumented`: the authorizer (an SQLITE_UPDATE on `files.missing` is denied unless the statement's tag is
    allowlisted, 3.8) and read-transaction span recording (D31).
  - **Span recording** is a VFS shim in `pg_sqlite`, the one crate allowed `unsafe`. It wraps the platform's default
    VFS (`win32` or `unix`), is registered as the default at process start, and forwards every method.
    - In `xShmLock`, a SHARED lock of one slot at offset `3 + i` (`WAL_READ_LOCK(i)`) begins a snapshot, and its
      unlock ends it. That is the resource that holds back backfill and restart, and it catches every connection in
      the process: explicit transactions, autocommit reads, held `Rows`, the cache, Names and the pool.
    - Slot 0 (a reader that needs no WAL frames) is reported apart, since it blocks nothing. Exclusive and
      multi-slot locks (checkpoints, the restart's range lock) are not spans.
    - A span during which the same handle held `WAL_WRITE_LOCK` (offset 0) is a write transaction, reported in its
      own class; WriteBatch's 250 ms age bounds it.
    - The rebuild's building file runs in rollback-journal mode and has no shm; it is also exempt by the path
      `xOpen` saw.
    - The open span sits in the shim's per-file struct. The census is keyed by site, so it grows with the code, not
      the library. A site is a `read_tag(&'static str)` thread-local, a sibling of `write_tag`, with the `pg_span`
      note as the fallback.
  - A WAL hook that feeds the harness's high-water sampler (§8). It keys each commit by the database the hook names
    (schema name and `sqlite3_db_filename`), not by the main file's open path, so an attached WAL database and an
    aliased path are counted as the file they are. WriteBatch does not read it (D18).
  - **attach_uri.** An ATTACH of the catalog uses a percent-encoded `file:` URI with `mode=ro` or `mode=rw`, never CREATE.
    Today's only callers are the rebuild's carried source and the thumbnail cache's legacy `pending_for`, which 4.6
    deletes.
- **Tests:** per-role cache size; cancel still interrupts while steps count; an `attach_uri` to an absent path creates
  nothing; the authorizer denies a crafted folder-wide `missing` UPDATE; the shim records a held `Rows` across a sleep
  as one span of that length, an explicit read transaction as one span, a write transaction in the write class, and
  a slot-0 read apart.

**1.3 Guard toolkit** (before keyset).

- **Files:** `crates/catalog/src/fixture/plan.rs` (new), and the existing ad-hoc EQP tests converted (for example
  `the_next_job_comes_off_the_queue_index`, `crates/catalog/src/queue.rs`).
- **Change:** `Plan::of` (EQP plus an opcode census, subprograms included); `assert_streaming`, `assert_temps`,
  `assert_bounded(allow)`, `assert_write_fanout`; `steps_of`; `with_billion_stats`. Every guard runs with no stats, and
  again with 1B-shaped stats.
- **Tests:** the toolkit's own, on crafted statements.

**1.4 Write discipline.**

- **Files:** `crates/catalog/src/batch.rs` (new), `crates/catalog/src/transaction.rs`.
- **Change:**
  - **Gate:** a FIFO ticket per catalog path, so lanes, the coordinator and services take the write lock in arrival
    order. Today's `Patience` loop retries BEGIN IMMEDIATE every 50 ms, which is not FIFO. A waiter keeps its ticket until its turn. Two things end a gate wait, and no others: the connection's `busy_timeout` (`SETTINGS`, 5 s), and a stop set for the waiting thread, which cancels the wait. The caller then gets busy, and a gated caller skips on it (§2.5). A `Patience` deadline does not extend a gate wait.
  - **WriteBatch** opens lazily and commits at `rows`, at 250 ms, or when the transaction's frames reach F. Every 64
    driving rows it calls `sqlite3_db_cacheflush` and reads the CACHE_WRITE delta, which over-counts frames, so commits come
    early, never late. Bound: at most (F + 64·P + K) pages, about 26 MiB, with P (pages per row) pinned in 3.8 and K a
    constant for the pages the flush skips because they are in use (page 1 and pages under open cursors). P has one
    source: the constant 3.8's measurement pins is the one the bound uses. It replaces the fixed `WRITE_BATCH` counts
    (1,000 and 500).
  - **The flush and busy.** On a WAL database `sqlite3_db_cacheflush` inside a write transaction cannot return busy: the
    transaction holds the WAL write lock, and the log restart it may run turns a busy read lock into OK. On a
    rollback-journal database it can: the spill needs an EXCLUSIVE lock, waits up to the busy timeout while holding the
    write lock, and then returns busy. So `WriteBatch::new` refuses a main database that is not in WAL mode and a
    writable attached database in rollback mode (the rebuild's building file is one, D23), and a busy from the flush
    means "commit now", never an error that rolls back the open batch.
  - **Before each batch:** the WAL ceiling loop of D18, from the NOOP read, before `BEGIN` (the NOOP read fails with
    LOCKED inside a transaction). Foreground write transactions are exempt.
  - The lock yields for 2 ms after being held for 1 s.
- **Tests:** gate FIFO under 8 threads; commits at rows, age and frames; `set_rating` succeeds within 150 ms during a batch
  loop and while a reader holds a 5 s snapshot; a second app instance grows the WAL past the ceiling and this one waits;
  a reader holding a snapshot keeps the loop waiting, and its release lets the RESTART through; past the deadline the
  batch returns `Busy` and has written nothing; on a WAL file the flush inside `BEGIN IMMEDIATE` returns OK while
  another connection holds a 5 s snapshot; a rollback-mode database is refused.

**1.5 Keyset and subtree primitives.**

- **Files:** `crates/catalog/src/keyset.rs` (new), `crates/catalog/src/subtree.rs` (new), `crates/catalog/src/sql.rs`.
- **Change:**
  - `KeySeek`: NULL-aware multi-key seeks, plus a single-key form. Rule: exactly one bounded lower limit per indexed
    column.
  - `FolderPages`: the root's folders in `path_key` order, paged, through today's `under_root!` range. It replaces the
    `Vec` of folder ids (`folders_under`, `folder_ids_under`).
  - `SkipMerge` over the folders a scan could not list (today the skipped set of `mark_missing` and `folder_failures`),
    with `reseed(cursor_path)`, O(depth) per reseed.
  - The `paged(read_page, apply_write)` driver.
- **Tests:** drains equal `ORDER BY` at page sizes 1, 2, 7 and 1024; SkipMerge equals the in-RAM skip set, including
  sibling, nested, UNC and drive cases, and after a reseed; no TEMP B-TREE.

**1.6 `pg-spill` and platform primitives.**

- **Files:** `crates/spill/src/{lib, extsort, spill, paged, codec, reorder, scratch}.rs` (new crate);
  `crates/platform/src/{file.rs (Staged, read_at and write_at), volume.rs (mount_root, detachable),
  process.rs (peak_private_bytes)}`; `crates/platform/src/usn.rs` and `token.rs` (new; the MFT plan's `crates/volume/src/usn.rs` becomes this, Q-N1);
  `crates/platform/src/dir.rs` (`probe_entry`, `first_call`).
- **Change:**
  - **ExtSort:** stable, fan-in 64, `merge_reduce` (its `reduce` must be associative, so a run can be reduced in any grouping), a fixed sort buffer per user (D14).
  - **SpillQueue and SpillStack** (`mark` and `truncate_to` in O(1)).
  - **PagedFile.**
  - **Codec:** 64 KiB blocks that decode independently. A frame record holds the name in WTF-8 or UTF-16LE (the shorter),
    front-coded against the previous name, a zigzag varint id delta, and the volume only when it differs. Worst case
    27 + 2·units B; 8–20 B is an average for sequential names and close ids, not a bound (an NTFS reference keeps its
    sequence number in the top 16 bits, so sibling deltas often take 8–9 B). The caller may define flag bits of its own
    and one extra varint field per record (the walk's frames use them, 3.1), and a block can be closed at a frame count
    as well as at its byte size.
  - **ReorderSpill:** 64 MiB segments with live counts, plus a PagedFile offset table of 12 B per index.
  - **ScratchRoot** `<catalog>.scratch/`: a disk reservation ledger, checked against free space
    (`pg_platform::volume::space`) before any work, with priorities interactive > pass > maintenance, and the free space a claim must leave: pass 64 MiB, maintenance 256 MiB, interactive none. Every owner is named
    (SQLite temp, scan frames, journal runs, reorder, picker, tier-1, grid runs, tree generations, facet log). Startup
    sweeps owners that are not live.
  - **Staged** (write, fsync, rename).
  - **mount_root:** lexical: a drive, `\\server\share\`, or the library root on POSIX.
  - **detachable():** builds on the bus type and seek-penalty read in `pg_platform::drive` (USB, 1394, SD, MMC, Virtual,
    FileBackedVirtual), plus RemovableMedia and IOCTL_STORAGE_GET_HOTPLUG_INFO.
  - **peak_private_bytes:** a measurement for Phase 8, not a limit.
  - **USN platform** (Windows only; every other OS returns Unsupported; behind `trait Journal` with `Listing`, so a fake
    volume can stand in). The 2026-11-07 specification stands; the helper's privileged reads (the MFT plan) go through
    the same `Journal` trait:
    - `JournalHandle::open(X:\)`: FILE_READ_ATTRIBUTES | SYNCHRONIZE, share RWD, BACKUP_SEMANTICS | OVERLAPPED.
    - `query()` → `{journal_id, first_usn, next_usn, lowest_valid_usn, max_usn, max_size, alloc_delta}`. Codes 1179 →
      NotActive, 1178 → Deleting, other → Unavailable.
    - `read(start, journal_id, end, each)`: READ_USN_JOURNAL_DATA_V1, ReasonMask !0, versions 2-3, through
      FSCTL_READ_UNPRIVILEGED_USN_JOURNAL (0x903AB); the privileged read only when elevated. Fixed 1 MiB buffer. Safe
      parser (length bounds, alignment 8, V3 high id bits 0, USN strictly increasing, else Malformed). Codes 1181 →
      EntryDeleted, 87 → BadStart.
    - `wait_read` (overlapped, cancellable), `resize` (FSCTL_CREATE_USN_JOURNAL, elevated, keeps the id),
      `open_by_id` (`Live{end_of_file, last_write, creation, attributes, number_of_links}`; codes 87, 2, 3 → Gone; 5 →
      Denied), `links()`, `dir_path()`. Measured 2026-11-14 unelevated on C: (a prototype of the MFT plan's former
      journal pass, on the root's handle): a file ID with a wrong sequence number, older or newer, fails with 87, so a
      reused record never passes for the old file; `FileNameInfo` gives one link's path without the drive; and
      `FindFirstFileNameW`/`FindNextFileNameW` list every link.
    - `probe_entry(dir, name)`: a new directory handle per name, looping until an exact UTF-16 match.
    - `first_call(dir)`: `Lister::open` plus one listing call, the walk's own access check.
    - `access_projection()`: BLAKE3 over TokenUser, enabled and deny-only group SIDs except SE_GROUP_LOGON_ID groups,
      restricted SIDs, AppContainer SID and capabilities, the integrity SID, and the enabled state of SeBackup, SeRestore
      and SeChangeNotify.
    - `unpriv_selftest(dir)`: Verified, Filtered or Unsupported.
    - Collation: a 64K upcase table, `collate`, a prefix-free `collation_key`, `is_table_independent`. It shares its table
      with `CATALOG_SIZE_PLAN.md`'s `path_name_key`, which embeds a versioned table instead of the running OS's: use that
      one.
    - VolumeGuard: a message-only window with DBT_DEVTYP_HANDLE registration.
- **Tests:** ExtSort equals a stable sort; SpillStack proptest with mark and truncate; codec proptest (non-UTF-8 names,
  unpaired surrogates, CJK, random 64-bit ids, block edges; 1M NTFS-like frames average at most 20 B); ReorderSpill
  deletes empty segments; the ledger refuses an oversize reservation before work starts and never sweeps a live owner;
  the USN platform tests of 2026-11-07 (parser vectors and fuzzing, real NTFS unelevated, probe_entry cases, links, the
  self-test on build 19045, the projection across logons, detachable on a VHD, a volume lock while a wait is armed).
- **Dropped:** the segment stack (only the borders CSV used it), ConcurrentReader (the pipeline's readers are tuned per
  drive, `docs/plans/ADAPTIVE_READERS_PLAN.md`), the RAM Budget, and `run_in_job`.

**1.7 pg-model shared types.**

- **Files:** `crates/model/src/{num.rs, ids.rs, grid.rs, path.rs, pdq.rs}`.
- **Change:**
  - **FolderCache:** an LRU of folder paths (8 MiB), replacing `WorkList`'s whole `BTreeMap` of folders.
  - **Numeric contract:** `Rank(u64)` (serde-transparent), `GlobalRow`, `ListEpoch`, `ItemRef{rank, epoch, file}`;
    `LayoutY(u128)` in 2^-32 px with `from_local` and `to_local`; `MAX_CATALOG_BYTES = 2^48` (u32 page numbers, page size
    at most 65536); `rank_to_qml`, `rank_from_qml`; `FileId::to_decimal` and `parse_decimal`.
  - **PDQ:** `PairKey`, `Band`, and the band partition of 0..=31 as a const assertion. `MIN_QUALITY` and `MATCH_DISTANCE`
    exist (`crates/model/src/pdq.rs`). The heavy threshold waits on 5.0. The four bands' edges are not fixed here: §5.0 sets them with the join that uses them. Until then the provisional edges are 0–7, 8–15, 16–22 and 23–31, and the const assertion checks only the partition.
- **Tests:** round trips at 0, 2^31 ± 1, 2^32 + 7, 2^46 and 2^48 − 1; `rank_from_qml` rejects NaN, infinity, fractions
  and 2^53; LayoutY associativity is exact.

**1.8 pg-jobs pipeline and progress.**

- **Files:** `crates/jobs/src/{pipeline.rs, control.rs}`, `crates/model/src/progress.rs`, every pass crate's call
  (`pg_import`, `pg_thumbs`, `pg_borders`, `pg_crop`), `crates/wording/src/*`, `crates/wording/locales/en/text.ftl`.
- **Change:**
  - **A feed instead of a slice.** `run` and `batched` take a `Feed` that yields items in pages (a keyset cursor, 4.1),
    beside today's slice form for small lists. The pipeline reads the next page when its slots free up.
  - `run(...) -> Ended{Exhausted, Stopped, SinkStopped, FeedFailed}`, with an explicit shutdown order. Today `run`
    returns `Result<(), Failed>` and `batched` returns `(W, Result<(), Halt<E>>)`.
  - **The item travels with its result to the sink on every path,** including unread items and failed opens. `batched`'s
    flush already gets `Done = (&T, Result)`. A stop sinks the unstarted items as `Stopped` rather than dropping them, so
    a cursor can keep its position.
  - **`Options.order: Order::{Completion, Index{window_rows}}`.** In Index mode results inside the window go into a ring;
    the rest go to ReorderSpill, and workers never block. The head index is always admitted. A stop or Exhausted end
    flushes the held and spilled rows in index order. A sink returning false is final.
  - Control gains `lower_total` and `raise_total` (today only `begin`, `add` and `set_done`).
  - `Phase` (`pg_model::progress`) gains `Upgrade`, `ScanJournal`, `AccessReprobe`, `Names`, and the tier-1 phases of
    5.0. `Pairing` and `Removing` exist. The rebuild reports through `PreparingPhase` (below).
  - Messages: the passes and notices above. `PreparingCatalog` and `PreparingPhase{phase}` are `PassPhase` values (the
    progress channel: the preparation is transient, so it is not a notice); `PreparePhase` is `pg_model::progress`'s type.
  - **The preparation's producer** lands with 2.7.
    - The catalog opens before any window exists (`desktop::run` calls `app::open` before `QGuiApplication`), so a
      window that subscribes when it starts would see nothing.
    - `events::Bus` is the wrong carrier: it has per-subscriber queues and no replay.
    - The carrier is a `pg_jobs::Control` the caller owns: `desktop::run` (and `pg-driver`) makes the root `Control` and
      passes it to `App::open`, which hands an adapter to `Catalog::preparing(..).progress(..)`. Its `Watch` keeps
      the latest state, so a reader that comes late still sees the current phase.
    - The adapter begins `PreparingCatalog`, then a `PreparingPhase{phase}` per `PreparePhase`, ending the previous
      phase's guard.
    - `bytes(done, total)` sets both, so `Control` gains `set_total`: `begin` fixes the total before the copy's size
      is known.
    - `PassPhase::Rebuild` has no producer: the startup rebuild is `PreparingPhase{Carry..Swap}`. It is dropped
      unless a rebuild outside the startup is planned.
    The journal notices are deferred to 3.9, which produces them:
    (`JournalInactive`, `JournalWrapped`, `JournalBaseWrapped{needed}`).
- **Tests:** paged items are read once, in grant order; one 500 ms-slow head among 10^5 fast items: RAM holds at most
  `window_rows` results, the spill is deleted afterwards, sink indices strictly increase, workers stay busy; a run of
  failed opens with window 1; a stop during 10^6 empty fetches ends within one fetch; no sink call after a false;
  FeedFailed comes after the in-flight sinks.

**1.9 Lease helper. Moot** (D16). A new lease kind reuses `crates/catalog/src/lease.rs`.

### Phase 2: Schema, rebuild, upgrade and startup

**2.1 Baseline objects** (edits to `crates/catalog/src/baseline.sql`).

- **files:**
  - `borders_due INTEGER NOT NULL DEFAULT 0` (0, 1 or 2) moves here from `analysis`, with
    `files_borders_due(volume, file_ref & 0xFFFFFFFFFFFF) WHERE missing = 0 AND pending = 0 AND borders_due = 1`, in the
    form of today's `files_to_import`. `analysis.borders_due` and `analysis_borders_due` go.
  - A flip of `borders_due` to 1 is a change of the file: a trigger stamps `changed` and `seq`, which the borders cursor's snapshot reads (D6). The file is then also a thumbnail candidate; the thumbnail merge finds its source unchanged and decodes nothing.
  - `pending` is documented as 0, 1 or 2 (D8). `files_to_import` stays `WHERE missing = 0 AND pending = 1`.
  - `UNIQUE(volume, file_ref)` becomes the named index `files_identity` (D24).
  - `files_present_order(volume, file_ref & 0xFFFFFFFFFFFF) WHERE missing = 0`. Today's `files_present` is keyed by
    `folder_id`, and `files_order` by `order_key`, so neither serves the (volume, place) walk.
  - `files_unpaired(folder_id) WHERE unpaired = 1`, for the `unpaired_with_data` count (3.2), joined to the root's links.
  - `hashes_due INTEGER NOT NULL DEFAULT 0` replaces the `hashes_owed` table, as `borders_due` replaced
    `analysis.borders_due`, with `files_hashes_due(volume, file_ref & 0xFFFFFFFFFFFF) WHERE missing = 0 AND pending = 0
    AND hashes_due = 1`:
    - Every writer of `hashes_owed` sets the flag instead (`writers.rs`, `queue.rs`, `work.rs`, `query`, the rebuild).
    - An analysis delete clears it, as the cascade did.
    - A flip to 1 stamps `seq` and `changed` (as `files_borders_stamp` does), so the cursor's S0 rule (D6) holds.
    - `counts` gains `hashes_due`.
    - The rebuild and the Upgrade carry the old table into the flag; the table goes.
  - `name_key BLOB NOT NULL`, computed in Rust from `name` by the current key algorithm, replaces the expression in
    `files_mn` (`path_name_key(name)`), which becomes an index on the column. The key step (2.5) then rewrites a
    column in pages. Today a key-version change leaves the expression index inconsistent with its function until a
    one-transaction `REINDEX` (likely `SQLITE_CORRUPT_INDEX` on any delete that touches it before then; needs a
    test).
- **links** (from the MFT plan's step 1): `links_present(folder_id) WHERE` the file is present, for the tree and the
  removal's pages; `links_order` (the grid's name order, today's `files_order`).
- **folders:** `present` (a count of present links, maintained by three triggers), and `folders_shown`. The path key
  UNIQUE becomes a named index. The MFT plan's step 1 adds `volume`, `file_ref`, `parent_id` and the path inside the
  volume.
- **file_writes:** `parked_folder`; `file_writes_next` is replaced by `file_writes_ready((temp IS NULL), attempts, queued)
  WHERE attempts < 5 AND parked_folder IS NULL`, `file_writes_failed(queued, file_id, kind) WHERE error IS NOT NULL` and
  `file_writes_parked(parked_folder) WHERE parked_folder IS NOT NULL`. New tables
  `write_parked_roots(root_id PK, path UNIQUE, recheck_at, state)` and
  `write_parked_folders(folder_id PK, root_id, recheck_at)` with an index on `(root_id, recheck_at)`.
- **scans:** `kind` (0 walk, 1 journal) and `usn_state BLOB` (3.9). A pairing continuation (3.2) needs no column: it lives
  as long as the lane's connection. `root_key` (the rules' `path_key` of the root) with an index, so a removal deletes a
  root's scans by key range (3.4). `finish_scan` deletes the root's earlier finished scans, so the table holds one row
  per root plus the scans in flight; nothing references `scans`, and `folder_refused` reads only `max(id)`.
- **root_removals:** `cursor` (the hide and delete steps' watermark, 3.4), and `discard` (0 or 1: the user discarded the
  kept writes, so the drive deletes every row, 3.4).
- **thumb_forget(id INTEGER PRIMARY KEY AUTOINCREMENT, file_id, kind):** the pairing's outbox (3.5), on disk, written in
  each pairing batch's transaction. NOT_CARRIED.
- **bulk_walks(kind, volume, gen, ref, id, PRIMARY KEY(kind, volume)):** the bulk walk's frontier per kind and volume
  (4.1), bounded by the volume count. It replaces the `bulk_walk_*` meta keys.
- **files:** `own_from`, `own_usn` and `content_gen`, from the MFT plan (3.9, Q-N1).
- **USN journal tables** (3.9): `usn_builds`, `usn_volumes`, `usn_roots`, `usn_entries`, `usn_stale`, `usn_wake`, and
  scratch `usn_drop` and `usn_scope`, as specified on 2026-11-07, minus every `file_seen` and floor column. Changed by
  the links model: `usn_dirs` becomes `folder_journal(folder_id PK → folders, state, error, entries, media, reparse_files, cloud_entries,
  counted, wkey)`, a side table of the folder row each directory now has (its ref and parent are the folder's own
  columns); `usn_entries` loses kind 1 (multi-link), since links are rows; the census loses `extra_links`. Every journal
  table is NOT_CARRIED.
- **Grid:** `files_log(seq PK, id, what)` (7.1), where `id` names the link a grid entry is.
- **PDQ:** `pdq_indexed(seq PK, file_id UNIQUE)`, the store order of the on-disk index, and the tables of 5.0.
  `pdq_pairs` gains `CHECK(distance BETWEEN 0 AND 31)`. `pdq_near(file_id PK → files CASCADE, n)`.
- **Dups:** `hash_runs(kind, hash, total, present, present_xor, PK(kind, hash)) WITHOUT ROWID`. Group tables are deferred with M3 (Q-N2).
- **Shared:** the `counts` row (D22): files, present, pending, borders_due, analyzed, failed, failed_retryable, writes,
  writes_failed, writes_left, band_0 to band_3, the identity counters, the per-family recount cursors, and `bulk`. `failed_retryable` counts the import failures whose retry is set (the import total reads it, §2.5). `writes_left` is the write queue's count, which `drain_queue` reads. `stale` and `borders_stale` count the present rows with `pending = 2` and with `borders_due = 2` (the bulk walk's work, 4.1); `hashes_due` the present, imported rows owed hashes.
- **Meta seeds:** `view_epoch`, `log_horizon`, `thumb_epoch`, `upgrade_<step>` per D20 step, and `built_token` (the
  rebuild's token, D23; NULL outside a rebuild's Finish). Every key is seeded and never added or deleted at run time.
- **Triggers:** grid (`files_removed`, `files_renamed`, `analysis_cut_changed`, `analysis_shape_changed`); D8's
  `files_pending_stamp`; `folders.present`; `pdq_indexed_removed`; dups (`hash_runs` and `pdq_near` upkeep, band
  counters); counters (about 12, each gated by its family cursor); the USN wake triggers (3.9).
- **Exit triggers** (the bulk walk's correctness, 4.1). A flag-2 row whose key moves can land behind the walk's
  frontier, where the walk never returns: `take_identity` rewrites `volume`, `file_ref` and `missing` on a kept row,
  and a save-over keeps size and mtime, so `files_pending_changed` does not fire.
  - Import: `AFTER UPDATE OF volume, file_ref, missing ON files WHEN old.pending = 2` sets `pending = 1` and stamps
    `seq`. The stamp also keeps the current run from yielding the row twice (D6).
  - Borders: the same `WHEN old.borders_due = 2`, firing on `pending` as well. `files_pending_changed` can set pending
    back to 0 when the size returns to its old value, without the analysis writer.
- **The write-queue unpark trigger** fires on any change the catalog sees for the file: `folder_id`, `name`, `missing`,
  `file_ref`, `size`, `mtime` (and its links once §1.3 lands). It sets `parked_folder = NULL, attempts = 0`. Today it
  fires on `folder_id` and `missing` only and leaves `attempts`, so a job that failed five times is never retried
  (4.3).
- **Classes:** CARRIED and NOT_CARRIED cover every table (`crates/catalog/src/rebuild.rs`). Tables added since 2026-11-07
  that need a class: `pairs_owed`, `placeholders`, `folder_failures`, `ledger_ack`, `file_ratings`, `border_marks`,
  `thumb_forget`, `bulk_walks` (and `scan_leases`, which is TRANSIENT). SMALL_TABLES: meta, session, views, roots, root_removals, scans,
  usn_builds, usn_volumes, usn_roots.
- **Tests:** `CARRIED ∪ NOT_CARRIED ∪ TRANSIENT == tables`; the seeded key set; lints (autoindexes only on SMALL_TABLES;
  every FK child column indexed; no upsert on analysis; no OR REPLACE on files or file_writes); each partial-index
  `INDEXED BY` text prepares.

**2.2 Catalog rebuild: chunked, resumable, crash-safe.**

- **Files:** `crates/catalog/src/rebuild.rs` (today `make_replacement`, `carry_rows`, `copy_tables`, `CARRIED`,
  `TRANSIENT`; the old `copy_tables` is kept under `cfg(test)` as the oracle), `crates/catalog/src/core.rs` (the
  preparation), `pg_dbfile` (`move_aside`), `crates/platform/src/{sqlite.rs, file.rs}`, `docs/plans/DATABASE.md`.
- **Change.** A state machine driven by `<catalog>.rebuild`, a manifest written by Staged: the build digest, the reason,
  the kept base name and the building path, the kept file's change counter and size, the built token (D23), and the
  phase and counts. Phases Start → Copy → Index → Verify → Derive → Finish → Swap; each step is one transaction on
  `.building` that also writes its progress row.
  1. **Detect.** In the preparation, under `pg_dbfile`'s lock: if a manifest exists, resume (a different digest restarts
     at Copy); otherwise run `classify`.
  2. **Start.** Checkpoint the old file (TRUNCATE, busy = 0). `PRAGMA journal_mode = DELETE` must return `delete`, which
     succeeds only when no other connection is open; otherwise the result is "catalog in use" (deviation h). Check free
     space (step 9). Choose the first free `.replaced[.n]` base, record it, rename the main file. A foreign file at the
     path gives `RebuildBlocked{path}`.
  3. **Connections.** Building: `journal_mode = DELETE`, `synchronous = FULL`, `locking_mode = EXCLUSIVE`, foreign keys
     off. Cache 64 MiB for Copy, Verify and Derive; 128 MiB for Index. Source:
     `ATTACH attach_uri(kept, Ro) AS carried`, 16 MiB. Kept integrity (no WAL, no hot journal, change counter and size
     unchanged) is checked at every resume, phase boundary and error, and before Swap; otherwise `KeptChanged`.
  4. **Copy.** Each CARRIED table, in `CARRIED` order, in batches of at most 100k rows, as appends.
     - Every rowid table is read by `rowid`, including those with a composite primary key (`file_writes`, `meta`,
       `temp_leftovers`). Reading them by their key would go through the kept file's autoindex, so a damaged index
       the rebuild throws away anyway would fail the copy. Only the WITHOUT ROWID tables (`border_sides`,
       `pdq_pairs`) are read by their leading key.
     - Today's per-table conversions (`CARRIED`'s specs) run inline. `pdq_pairs` is filtered to
       `distance BETWEEN 0 AND 31`.
     - The reads that today take a whole table in one statement (`copy:borders` over `carried.analysis`, the
       `volumes` step over `carried.files`) become converted columns of the batched copies, so salvage (step 8)
       covers them.
     - **Keys** run between the `folders` copy and the `files` copy, not after the copy. Today `copy:keys` runs after
       it, in one transaction with every index dropped: `folder_holder` scans `folders` once per folder, and
       `UPDATE files ... WHERE folder_id` scans `files` once per folder (O(F²) + O(F·N), not stoppable).
       - `path_key` and the merged key are computed in id pages, resumable through `rebuild_cursor`.
       - A temporary non-unique index on (`path_key`, id) is walked in key order; adjacent equal keys go into
         `rebuild_folder_map(old, kept)`.
       - `mfolders` is filled in pages, and `folders.mid` set through its key.
       - The `files` copy maps `folder_id` and `mid` through those tables in its batches, and computes `name_key`
         (2.1), so `files` is written once.
  5. **Index.** One saved index per transaction, from its exact text.
  6. **Verify.** For each FK child, in `CARRIED` order (parents before children; not by table name), a paged,
     resumable, ordered merge over the child's FK index, which step 5 has built. An orphan whose parent key falls in a
     range dropped by salvage (`rebuild_dropped`, step 8) is deleted and counted, level by level down the cascade. Any
     other orphan is a data error.
  7. **Derive.** `folders.present`, the `counts` row, `hash_runs`, `pdq_near` and the bands, by sequential merges and
     ExtSort. Derived state is recomputed from rows, never carried (deviation d).
  8. **Errors.** Environmental (FULL, IOERR, CANTOPEN, stop, NoSpace, KeptChanged): Err, and the manifest is kept. Data
     (UNIQUE, FK, CHECK, NOT NULL): `Carried::Nothing`, as today, after a `quick_check` of the kept file's table
     b-trees: damaged pages can return bad rows without `SQLITE_CORRUPT`, and those rows fail a constraint. A failed
     check makes it corruption. CORRUPT or NOTADB with an unchanged counter: retry once, then salvage.
     - **Which file.** The failing range is probed read-only from `carried` alone. If the probe reads cleanly, the
       building file is the damaged one: the copy restarts, nothing is salvaged.
     - **Salvage.** Today one bad page empties the catalog (`restart_without_rows`). Bisecting key ranges cannot get
       past a damaged interior page: every key below it is reachable only through it, and the rows of an unreadable
       range cannot be listed. Instead, step by `rowid > ? ORDER BY rowid LIMIT 1`. On a failure, gallop ahead
       (p+1, p+2, p+4, …) until a seek succeeds, then binary-search back to the first readable key: O(log keyspace)
       seeks per damaged region, and O(log) state.
     - **Records.** Each skipped key range goes into `rebuild_dropped(table, lo, hi)` in the building file, which
       Verify reads. A range's row count is unknowable, so the report names ranges, not rows. The notice carries
       their count and the first few ranges, and names the kept `.replaced` file for manual recovery.
  9. **Free space.** Needed = Σ remaining outputs + 2 × the largest remaining index + 1 GiB, checked at Start, at each
     phase and at each resume.
  10. **Finish.** `locking_mode = NORMAL`; one transaction for meta, `view_epoch += 1`, `log_horizon`, `built_token`
      (the manifest's token), the `counts` row, and the triggers from their saved text.
  11. **Swap.** Rename, then delete the manifest. On a resume, the file at the path is opened with
      `mode=ro&immutable=1` (no journal handling, no writes) and its `built_token` compared with the manifest's: equal
      means the swap was made; different, or not openable, is `RebuildBlocked`. Size and time are kept only as a
      diagnostic. The `Rebuilt` notice is posted as today.
  12. **Cancel.** The preparation's progress (`crates/catalog/src/progress.rs`) gains `stopped()`, checked between
      crash-atomic steps (each batch, each index, each verify page, each copy chunk). A stop returns
      `Error::Cancelled` and keeps the manifest, so the next start resumes (2.7).
- **Deviations** (§7 Q-D): (a) the catalog path is absent during the build; (b) the kept file is left in rollback mode;
  (c) environmental failures are resumable, where today they give an empty catalog; (d) derived counters are recomputed;
  (e) a crash between the move and the rename no longer empties the catalog; (f) a foreign file gives RebuildBlocked;
  (g) the Rebuilt notice is shown at least once; (h) "catalog in use" is refused; (i) a data error's text can name a
  different first violation; (j) corruption is salvaged by range: the rows of a damaged region are lost, reported as
  key ranges, and their children are deleted with them.
- **Tests:** the oracle at batch sizes 1, 2, 7 and 100k (full dumps, the schema set, the derived oracles); `fail_after(n)`
  at every commit, manifest write and rename; a half-done move resumes; a child-process kill resumes; an orphan or
  duplicate gives Nothing; FULL keeps the manifest; a write to kept gives KeptChanged; a corrupt table page is salvaged
  with every readable row kept and its range reported; a corrupt interior page; a corrupt index of a table copied by
  rowid does not fail the copy; a damaged building file restarts the copy; orphans of a dropped range are deleted;
  the keys step on a catalog of folders with merged keys equals the oracle and runs in pages; a resume after the swap
  finds its token, and a foreign file at the path gives RebuildBlocked; after Swap there is no journal; after a rebuild
  an NTFS root's next scan walks; scale: flat heaps, temp at most 2.2 × the largest index, no WAL.

**2.3 Post-freeze migration machinery.** Built when the first release makes `RELEASED` non-empty, or earlier if 7.17 is
built (it needs Shadow).

- **RebuildTable** (exclusive, in the preparation, behind the startup window): the first transaction sets
  `user_version = (1 << 30) | (V + 1)` so older builds refuse; batches copy into `T__new` and delete from T; then rename,
  indexes from exact text, the FK merge, views and triggers, and the flag cleared. Other processes get `Migrating`.
- **Shadow** (online, an Upgrade step): `sh_<name>` (WITHOUT ROWID) plus `sh_<name>_log`; phase R (short snapshots,
  in-RAM chunk sorts, fsynced run files), phase M (K-way merge-append through WriteBatch), phase L (replay the log; ready
  in the same transaction). `difference_allowing(names)` keeps `mismatch()` None while configured shadows exist.
- **Tests:** RebuildTable(files) equals a reference at batch sizes 1, 7 and 100k; `fail_after` at every commit; an
  older-build fixture refuses and its file is byte-unchanged; Shadow equals `SELECT key, id ... ORDER BY` under
  concurrent writes and kills; `set_rating` stays within 150 ms.

**2.4 Writers adapted to the new columns.**

- **Files:** `crates/catalog/src/writers.rs`, `crates/catalog/src/pair.rs`, `crates/catalog/src/work.rs`, the fixtures
  (`fixture/raw.rs`, `fixture/state.rs`), `tools/shots/fixture.py`.
- **Change:**
  - **AnalysisWriter:** `borders_due` goes to files. `store_failure` clears `borders_due`. A hash store assigns the
    `pdq_indexed` seq when quality is at least `MIN_QUALITY` and a dihedral exists.
  - **BordersWriter** cut and crop source move to files.
  - **ScanWriter** (plain INSERT plus guarded UPDATE by id, and displace): `folders.present` follows through its triggers.
  - **mark_pending** sets `pending = 1` only (the D8 trigger stamps).
- **Tests:** the existing suites; `each_user_visible_change_names_its_file`, extended and schema-derived, so every
  view-visible column has a stamping trigger; the dups trigger proptests.

**2.5 Upgrade: version recomputes off the preparation, exact reads.**

- **Files:** `crates/catalog/src/{lifecycle.rs, upgrade.rs (new), work.rs}`, `crates/query/src/lib.rs` (`status_sql`, the
  taken conditions and sort key), `crates/library/src/coordinator.rs` (the Upgrade service), `crates/driver`.
- **Change:**
  - **The preparation.** In one IMMEDIATE transaction, compare each version mark (import, borders, taken zone, pairing,
    key algorithm, thumbnails, held extensions, counter families). For each that differs, write the new mark, set the
    step key to its start phase, and for import bump `thumb_epoch` and reset the import's `bulk_walks` rows (a delete,
    bounded by the volume count, plus a bump of their `gen`, 4.1). Cost O(volumes).
  - **The Upgrade service** runs the steps in id-keyset batches through WriteBatch, under a lease kind for exclusivity
    between app instances (D16).
  - **Import Pass A:** `UPDATE files SET pending = CASE WHEN <stale> THEN (CASE WHEN missing = 0 AND pending <> 1 THEN 2
    ELSE 1 END) ELSE 0 END ...`, with `counts.bulk = 1` inside the transaction. No index writes, no seq or changed stamps. Flag 2 rows return to 1 through the exit triggers of §2.1 (a key change or a missing flip) and through the bulk walk's second stream (§4.1), which is the only return for a row that is stale by version alone. The plan has no second pass.
  - **The gate for flag-2 rows** opens when Pass A ends (phase 0 done), not when the step is idle: from then on the
    stream serves them, and the step is done once `counts.stale` (and `borders_stale`) reach 0.
  - **Retiring Pass B.** The code's stand-in (`upgrade.rs`, phase ≥ 1) goes once the stream is built. A catalog
    stored at phase 1 or later is read as idle: Pass A is complete, and the stream returns the remaining rows. A
    fixture stored at phase 1 tests this.
  - **Borders Pass A:** missing rows and rows with pending ≠ 0 get `borders_due = coalesce(has_borders, 0)`; present rows
    with pending = 0 go to 2 or 0.
  - **Taken step:** batches over the taken index; the zone fingerprint is re-read each batch.
  - **Pairing step:** `owe_pairs_again` in pages (an INSERT into `pairs_owed` per picture page).
  - **Key step:** `recompute_keys` in folder-id pages, holding one page of folders. Built: `recompute_keys_all`
    pages by id, and each folder's keys come from its own stored path, not its parent's, so paging by id is sound;
    each batch commits with its step key, so a resume is idempotent. The step then rewrites `files.name_key` (2.1) in
    id pages, one transaction per page. Reads of the name order go through an exact macro until it finishes,
    `CASE WHEN f.id < ?c THEN f.name_key ELSE <name key of f.name> END`, as `pending_now!` does. That removes today's
    `REINDEX files_mn`, one transaction over the whole name index that holds the write gate and cannot stop.
  - **Held-extensions step:** `mark_unheld_missing` per row, paged (D10).
  - **Count steps:** per-family recounts (2.6). **Shadow steps** (2.3, 7.17).
  - **Gates (D32):** `Catalog::gate` returns `UpgradePending{steps}` from the import, hashes and borders lists (import,
    borders), crops (import, borders) and pairing (import, pairing). Scans, removals, thumbnails and writes are not gated.
  - **Exact reads.** `pending_now!(f)` = `CASE WHEN f.id < ?c THEN f.pending <> 0 ELSE <stale_of!(f)> END`, and
    `taken_now!(a)` likewise. Every reader of these values uses them, and a grep guard enforces it.
  - **Driver:** `pg-driver run` waits for the steps its passes need.
- **Deviations:** ungated passes may run before the steps finish (ordering only); the status line shows upgrade progress
  instead of counts; a process time-zone change during a taken step restarts it (impossible on Windows).
- **Tests:** the oracle (today's statements) at batch sizes 1, 7 and 100k, with stops and re-bumps; keys mismatch-free
  at every stop; the preparation is O(1) on 1M rows; gates fire inside the API; exact-read proptest: status filters, the
  taken filter and sort, and the grid list equal an instant full recompute at every cursor position under concurrent
  writes.

**2.6 Counters and status.**

- **Files:** `crates/catalog/src/baseline.sql` (triggers), `crates/catalog/src/lookup.rs` (`status`),
  `crates/catalog/src/queue.rs` (`writes_remaining`, `left_to_write`), `crates/catalog/src/work.rs` (totals),
  `crates/writeback/src/lib.rs` (`drain_queue`), `crates/driver`.
- **Change:**
  - Triggers keep the `counts` row exact under INSERT, upsert, REPLACE (analysis, through BEFORE INSERT) and cascades
    (files BEFORE DELETE subtracts first). Each adjusts only when its row key is below its family's cursor.
  - `status()` reads one row instead of 8 `count(*)`.
  - **Per-folder present counts (new, from the 2026-12-01 measurement).** `folders` gets a `present` column that the same
    triggers keep exact: a files INSERT adds one to its folder when `missing = 0`, an UPDATE of `missing` or `folder_id`
    moves it, and a DELETE subtracts. The folder tree reads `folders.present` (559,138 rows) instead of grouping the whole
    files index (`FOLDER_COUNTS`, 53.6 s cold). Counts are exact, so the tree shows the same numbers.
  - `drain_queue` reads `counts.writes_left` instead of `writes_remaining()` per job.
  - Totals: borders total = `counts.borders_due`; import total = `counts.pending + counts.failed_retryable`, read with S0
    in the cursor's first transaction.
- **Tests:** a proptest against `old_status` (`cfg(test)`) after every step; pin tests for upsert and REPLACE trigger
  semantics; recount one family while others write; VM steps for `status()` are O(1); golden `pg-driver status` output.

**2.7 Startup off the GUI thread.**

- **Files:** `crates/desktop/src/{app.rs, lib.rs, preparing.rs (new)}`, `crates/desktop/qml/Preparing.qml` (new),
  `crates/desktop/cpp/gpu_device.cpp`, `crates/app/src/app.rs` (`App::open`), `crates/library/src/lib.rs`
  (`open_catalog`), `crates/catalog/src/progress.rs` (a cancel), `crates/driver`.
- **Change:**
  - `run()` starts the GPU device and the Qt app and makes the root `Control` (1.8), then spawns the open worker: the
    preparation (reporting to that `Control`), the cache's open (without the heal, 4.5), `Point::start`,
    `Inbox::start`, the pools, the reader and the start reads. `App::open` blocks on all of these today, not on the
    preparation alone.
  - Within 300 ms it proceeds as today. Otherwise it loads `Preparing.qml` in a separate engine and shows it. The
    window reads `Control::snapshot` through `on_change`, queued to the Qt thread, not through the lane model.
  - Close or Quit sets the `Control`'s stop, which the preparation checks between crash-atomic steps (2.2 step 12);
    the next start resumes.
  - The driver prints the same snapshots to stderr.
- **Tests:** a slow stub preparation shows the window after 300 ms; cancel exits within 100 ms; one `show_windows` over
  Main's roots; a fatal error shows today's message; `tst_preparing.qml`.

### Phase 3: Scanner and pairing

**Files:** `crates/scan/src/{lib.rs, sink.rs (new), order.rs (new), journal.rs (new)}`, `crates/platform/src/{dir.rs,
usn.rs, token.rs}`, `crates/catalog/src/{roots.rs, pair.rs, removal.rs, subtree.rs, usn.rs (new)}`,
`crates/testkit/src/ntfs.rs` (new), `crates/library/src/{lane.rs, passes.rs, removals.rs}`, `crates/desktop/src/library.rs`
(the Full rescan action), `crates/driver`.

**3.1 Walk.**

- **Identity set.** The walk's `BTreeSet<FileIdentity>` becomes a temp table on the lane's connection,
  `temp.scan_ids(volume, file_ref, PK) WITHOUT ROWID`, probed with INSERT OR IGNORE (on disk after 1.1).
- **Inline pass.** Up to 16,384 kept entries in the reused Vec, with the folder's rows read before the listing, as today
  (`docs/plans/SCAN_OPTIMIZATION_PLAN.md` Phase F).
- **Validate pass,** when a folder overflows: O(1) state (no-id flag, I/O result, count). A failure leaves the folder
  unreadable, as today.
- **Relist pass.** It streams each entry through the per-entry decision, in listing order, through WriteBatch, with an
  identity probe per entry instead of the folder's whole `FolderRows`. Phase F's guarantee (rows read before the listing,
  identity reads safe for hard links) must be re-argued for the per-entry probe before it is built. On failure:
  `truncate_to(mark)`, the folder recorded as failed, no descent; rows already recorded stay.
- **Frames, relative to their parent.** Today a frame (in RAM and spilled) holds its whole job: the key, the chain and
  the full path, so its size grows with depth (28 + 28·d + Σ name bytes; about 290 B at depth 6), and
  `pg_spill::codec`'s frame cannot hold it.
  - The walk keeps an **ancestor stack** of the folders on the current path, each with its full `Job` (key, path,
    chain, device) and a count of its pending children. Its depth is bounded by path length, not by the library.
  - A frame holds only what differs from its parent: name, id, the volume when it changes, the `at` delta, a
    device-differs flag (plus the device), and the pooled flag. The key, path, chain and device are rebuilt from the
    parent, as `child_job` does now.
  - Every pending frame's parent is on the ancestor stack, because of the stack order. Popping a frame first drops the
    ancestors with no pending children left; the top one left is its parent.
  - Beyond 16K pending frames they go to a codec SpillStack (1.6, with the caller's flag bits and the `at` field).
    Disk stays Θ(pending subfolders) (R3).
- **Pooled offers.** Today a frame popped from the spill is never offered to the workers, so a huge folder's spilled
  subfolders are listed on the main thread. `spill_all` spills the whole RAM part, including frames already offered.
  `AHEAD` (50,000) sits above the RAM limit (16,384), so the pool holds a second copy of every pooled RAM frame. And
  `AHEAD` limits two things: the offered jobs and the delivered results.
  - One invariant: the offers are the top `OFFER_WINDOW` frames of RAM (about 1,024), and only frames below the window
    are spilled. A spilled frame was never offered, so a spill needs no withdraw or discard.
  - `AHEAD` splits into `OFFER_WINDOW` (jobs) and `AHEAD_ENTRIES` (the results' weight). Results delivered for frames
    the walk has not reached count only toward the latter, so they cannot stall the workers.
  - **Spill:** when RAM is full, its bottom half goes out as codec blocks of at most a quarter of the RAM limit.
    **Refill:** below a low-water mark, one block is popped and decoded under the RAM frames, and the offer mark set so
    the window offers from the top down. Each frame is written at most about twice.
  - **Relist mark:** the encoder closes a block at a relist mark, so `truncate_to` falls on a block boundary and stays
    O(1); the parent's pending-children count is adjusted with it.
  - The walk consumes frames in stack order whoever listed them, so the offers change no row ids.
- **Skipped folders** (reparse folders, refused mounts, unreadable folders) go to `temp.scan_skips` as they are met,
  not into `Walker.skipped: Vec<Skip>`, whose size follows the count of skipped folders. `SkipCover` and
  `mark_missing` read the table (3.3).
- **Cloud entries are not skips** (the MFT plan's section 4; decided 2026-12-02; checked 2026-12-05). An entry whose reparse tag is
  the Cloud Files tag (`tag & !0x0000F000 == 0x9000001A`), hydrated or not, gets no row, and a cloud folder is not descended. The
  walk drops it without a `Skip`, so `SkipCover` does not protect its rows and `mark_missing` marks them missing (3.3). A row that
  became a cloud file is not kept present, because opening it would download the file. The report counts cloud entries apart from
  links and junctions ("N cloud files excluded"). A registered sync root, from `StorageProviderSyncRootManager` through
  `pg_platform::dir`, is refused at add, and its folder is skipped without a `Skip`, as a cloud folder is.
- **Out of space** (scratch ENOSPC or SQLITE_FULL): drop the SpillStack, roll back the open batch, return
  `OutOfSpace{Scratch|Catalog}`. The result is the state a crash would leave.
- **Stop and pause** inside a listing: `Listing::each` returns ControlFlow, and the pass's checkpoint runs every 1,024
  entries. Today the walk checks only at the stack pop.
- **For 3.9: two stages, built in two steps.** Walk mode always pairs with the direct sink (the walk and 3.9's
  sub-walks), and Dirty mode with the sorted sink (3.9's relists; its probe mode visits no folder). So mode and sink
  are not two parameters: a consumer implies both.
  - **Now:** the folder lister is extracted as stage 1: inline or overflow-then-relist, the rows read before the
    listing, and the classification (kept, reparse, cloud, skipped name, loop and mount checks). It emits a classified stream
    (`Subfolder{name, id, device, at}`, `Media{…}`, `ReparseFile`, `Skip`, `FolderEnd`) and a `FolderTally` (which counts cloud entries). Stage 2
    is one consumer trait; the walk is its only implementation, which claims, compares, batches and pushes a frame
    per `Subfolder`. This split does not change with the links model.
  - **With 3.9, after MFT step 1:** a second consumer, Dirty, compares subfolders with the folder rows and sends
    intents to `SortedSink` (ExtSort by walk_key). Its per-entry decisions are the links model's (no winner link, two
    seen sets), so they are not built ahead of it on today's.
  - `walk_key` (order.rs): a folder is `wk(parent) ++ 0x01 ++ invert(collation_key(name))`, a file
    `wk(D) ++ 0x00 ++ collation_key(name)`, so lexicographic order equals the LIFO walk's; it is needed only at
    sub-walk roots and in the sorted sink, since 3.9 abandons a journal pass on a stop. Then: the collation check on
    every listing, mirror upkeep and the base cursor (3.9).
- **A stopped pairing leaves the walk incomplete.** Today a complete walk whose pairing stops still runs `mark_missing`
  and `finish_scan`, and the next walk empties `pair_cursor`, so tiers 2 and 3 and the clearing are skipped for that
  scan. On `pairing.stopped` the walk is recorded as incomplete and walked again. When the walk itself stops,
  `ctl.stop_requested()` is already set, so tier 1 runs no page, against the walk's comment that it still runs. Tier 1
  takes the root's stop (quit) only, not the lane's preemption, so a preempted walk still pairs the rows it recorded
  and they do not show as new files until the next walk.
- **Deviations:** (a) a relist failure keeps the rows recorded before it; (b) a stop during a relist leaves part of the
  folder recorded; (c) out of space is typed.

**3.2 Scan identity pairing.**

- Today (`crates/catalog/src/pair.rs`): the fresh rows come from `temp.scan_seen` through its unpaired index, in 1,000-id
  batches; the tiers run per batch; `ambiguous` is a BTreeSet; `Pairing.{replaced_ids, deleted_ids, temps}` go back to
  `after_pairing` (`crates/library/src/passes.rs`).
- **Change:**
  - **Stoppable pages.** `in_batches` checks the pass's Control between pages. The position (tier, last id) lives in the
    pass's state for as long as the lane's connection (and with it `temp.scan_seen`) lives; a resume skips ids ≤ the
    position in the current tier. A restart walks the root again, as today.
  - **The ambiguous set** spills to a temp table when it passes one page.
  - **The outbox** (3.5) takes the replaced and deleted ids.
  - **`unpaired_with_data`** reads through `files_unpaired(folder_id)` joined with the root's folders, O(that root's
    unpaired rows), not every row under the root (Q-S2 a).
- **Tests:** a stop between pages, then resume, equals the uninterrupted result; a renumbered volume pairs with O(page)
  RAM; the differential proptest against `reference_pair` at page sizes 1, 2 and 1000.

**3.3 mark_missing.**

- Today (`crates/catalog/src/roots.rs`): a `Vec` of every folder of the root and a `Vec` of the unseen rows, read in one
  snapshot, then per-row writes in batches of 1,000.
- **Change:** `FolderPages` over the root plus `SkipMerge` (over `temp.scan_skips`, 3.1) for the folders the scan could not list; per folder, the unseen
  rows by keyset on id with `not_seen!()`, in short read transactions (D31); per-row writes through WriteBatch. A journal
  pass runs the same statement over its scopes (D38, 3.9).
- **Tests:** equals the in-RAM oracle on nested, sibling, UNC and drive roots; a 25,000-row single folder pages at most
  one page per read.

**3.4 Root removal.**

- Measured 2026-12-01: the library-start scan for missing files (`crates/catalog/src/removal.rs`, the `missing = 1`
  query) took 5.7 s over the files index to find 2,818 rows. A partial index on `missing = 1` makes it proportional to
  the missing rows, not to the library.

- Today (`crates/catalog/src/removal.rs`): steps A to E. `begin_removal` takes the root and its leases; `hide_pages` reads
  every present id under the root into a `Vec`, then writes `missing = 1` per row; `drive_one` deletes in `LIMIT 1000`
  pages by a folder rarray; `finish_folders` drops empty folders, `scans` rows and the marker; `shrink` returns free
  pages. The lanes of the folder's volumes stay parked until the files are hidden.
- **Change:**
  - `hide_pages` pages ids by keyset within `FolderPages`, writing as it reads.
  - `drive_one` pages folders by `path_key` and keeps `root_removals.cursor` as a forward watermark, so kept (deferred)
    rows are not read again on each page.
  - The service also pages out the root's journal rows (`folder_journal`, `usn_*`, 3.9).
  - **Discard is a mode of the drive, not its own transaction.** Today `discard_removal` deletes every remaining file
    and its cascades in one durable transaction (the WAL grows with the files, against D18), builds Vecs of the folder
    ids and of the kept writes' temps, and is followed by `sweep_orphans`, which walks the whole thumbnail cache. The
    UI offers it for any pending marker, so it can run before the drive is done.
    - A discard sets `root_removals.discard = 1` in one small transaction and wakes the delete job.
    - With the flag set, `drive_one` drops its "no recorded write" condition. Per page it moves the temps into
      `temp_leftovers`, forgets the thumbnails (`before_page`), deletes and commits, so no cache sweep is needed.
    - It resumes after a crash, since the intent is stored. `Discarded` returns counts only.
    - The app unlinks the temps by paging `temp_leftovers` by keyset (`temp_leftovers()` returns a Vec today).
  - **`delete_empty_folders`** runs per `FolderPages` page, one transaction each: the page's empty folders, then those
    of their merged folders left with no folder. Children go before parents, so no FK is deferred. Today it is one
    statement over the root, a WAL of every folder row under the MFT model (a row per directory).
  - **`finish_folders`** deletes the root's `scans` by `root_key` range (2.1), reading nothing into RAM. Today it reads
    the whole catalog's scan history into a Vec, and that history grows with time × roots, since nothing else deletes
    a `scans` row.
  - **`removal_files_of`** becomes one `count(*)` over `under_root!()` per marker, as `drive_one`'s kept query is,
    not a Vec of the folder ids under the removals.
  - **`adopt_hidden_folders` goes**, with its coordinator call. It repairs what an older build left (hidden files with
    no marker), which D1 does not carry, and it costs a `DISTINCT … ORDER BY` over every missing file, a Vec of folder
    paths, an O(n²) cover check, and any number of markers in one transaction.
  - **With links** (§1.3): the hide step deletes the root's links in pages, and marks missing only the files left with no
    present link, so a file with a link under another root stays present.
- `add_root` keeps refusing a folder whose removal is pending (the shipped decision; the 2026-11-07 "cancel" is dropped).
- **Tests:** a 25,000-row single folder pages at most one page per read; kill and resume; a nested root; a same-named
  folder on another drive stays; a discard during the drive deletes in pages and resumes after a kill, with its temps
  listed; `scans` keeps one finished row per root; a root of 10^5 empty folders is dropped in pages.

**3.5 Outbox.** The replaced and deleted ids of a pairing pass go to `thumb_forget` (2.1), written in the same
transaction as the pairing batch that replaced or deleted them. The thumbnail effect then commits with the rebind, and
nothing waits in RAM. Today the ids sit in RAM lists up to 1,000, then in `temp.pair_outbox` on the lane's
connection, spilled after the batch's commit in a separate transaction. A crash or a quit loses them. The cost is
thumbnails that become orphans until LRU evicts them, and wrong ones: a replaced row whose mtime and turns are
unchanged keeps the old thumbnail, since entries are validated by `Source{mtime, turns}`.

- **Drain:** `drain_pair_outbox(stop: &dyn Fn() -> bool, forget)` reads a page by id, forgets it through `ForgetMany`
  (chunks of 256, `crates/thumbcache/src/writer.rs`), then deletes the page in one transaction. A forget is idempotent,
  so this is at-least-once and resumable from any connection. The library passes `&|| ctl.stop_requested()`.
- **When:** after the pairing, as today; at the start of each Thumbs pass, which also closes the race in which the
  pass regenerates a thumbnail for a replaced id before the drain forgets it; and once in `App::open`. A stop is then
  always safe.
- **Tests:** a kill after a pairing commit and before the drain keeps the ids and the next drain forgets them; a stop
  between pages resumes; the Thumbs pass drains before it lists.

**3.6 `import --again`. Moot** (the command line is gone). `file_by_path` already iterates `folders.match_key` across drives
until the rules' `same` check matches (`crates/catalog/src/lookup.rs`).

**3.7 Housekeeping.** `prune_files_log()` (LOG_KEEP 1M, down to 512k, in paged deletes, advancing `log_horizon`) runs at
the end of each Scans pass (→ 7.1). `begin_scan` already empties `temp.scan_seen` and purges expired leases.

**3.8 Missing-writer allowlist and fan-out** (D10).

- **Allowlisted statements:** ScanWriter's displace and its changed-file UPDATE (`crates/catalog/src/writers.rs`); pairing's
  `take_identity` (`crates/catalog/src/pair.rs`); per-row `mark_missing` (`roots.rs`); the removal's hide (`removal.rs`);
  the paged held-extensions step (2.5); fixture-only statements in `fixture/raw.rs` and `fixture/state.rs`.
- A source test matches only SET clauses: `UPDATE\s+files\s+SET[^;]*?\bmissing\s*=`.
- The fan-out c = Δ`sqlite3_total_changes` per toggle, at degree 0, 1, 10 and 1000, is pinned to the derivation from the
  trigger text. P (pages per row) is pinned by measurement on the synthetic catalog (8.1), not by inference: the worst CACHE_WRITE delta per row over the toggles above, with the margin the test states. `c` counts rows (`sqlite3_total_changes`), and P is a page count, as the §1.4 bound uses it.

**3.9 Journal rescan** (D37, D38; Q-S1 (b); Q-N1)

The journal only says where to look. Listings are the truth, and results replay in walk order through the same writer.
This is the app's one journal pass (Q-N1): `docs/plans/NTFS_MFT_SCAN_PLAN.md` keeps the full MFT read, the helper and
`ResizeJournal`, and its own journal-pass design was removed in favour of this step. The 2026-11-07 design stands with these changes:

- **Taken from the MFT plan:**
  - **The own-write bracket.** Write-back records `files.own_from` and `files.own_usn` around its rewrite (its "Our own
    writes: the bracket rule"). A journal record for the file inside the bracket is the app's own and makes nothing
    dirty, so a write-back burst does not turn into relists. A record outside it is external, as before.
  - **Data-change reasons** (`DATA_OVERWRITE`, `DATA_EXTEND`, `DATA_TRUNCATION`) mark the file's folder dirty in R2, even
    when size and mtime come back unchanged. What the relist then records is still the directory-index values (value
    truth). A rewrite that restores both size and mtime is caught only if the catalog keeps a content generation: that is
    the MFT plan's `files.content_gen`, adopted with this step, bumped by an external data-change reason.
  - **A complete walk or an MFT read seeds the cursors** (decided 2026-12-05, option b; the MFT plan's section 5.2). A complete
    walk of a root takes the journal's ID and position before its first listing and keeps them on its `scans` row (new columns
    `journal_id`, `start_usn`). `finish_scan` promotes them to that root's `usn_roots` cursor in its own transaction, after
    `mark_missing`. A partial or aborted walk promotes nothing. A full MFT read stores its start USN (U0) the same way for every
    root it covered. Each root keeps its own cursor, not a per-volume position. Roots with equal cursors still share one read (R1).
  - **Cursor checks (decided 2026-12-05).** A pass from a cursor runs only if the journal ID matches the stored one and
    `FirstUsn ≤ cursor ≤ NextUsn`. The fingerprint is the USN and file reference of the last record the first pass after
    seeding replayed. The next pass reads from that USN and checks the same record is still there. A seed whose first pass
    saw no records has no fingerprint, so the ID and range checks decide alone. Any failure walks, with the reason in
    `usn_roots.last_reason`.
  - **Window overrun (decided 2026-12-05).** Promotion happens only if the walk's `start_usn ≥ FirstUsn` at finish. Otherwise
    the cursor is unchanged and `last_reason` is `window overran`. Repeated overruns on a volume trigger the Q-S6 offer to
    enlarge the journal. The app never resizes without consent.
  - **Several roots on one volume (decided 2026-12-05).** One journal read per volume per pass, from the lowest cursor among
    the roots that need one. Each record is delivered once, filtered to each root's subtree. A root's cursor moves only when
    that root's own walk or pass completes.
  - **Folder state (decided 2026-12-05).** The walk writes `folder_journal` in the same transaction as the folder row, inside
    `visit_folder`. The `counted` and `wkey` columns still need their definitions in §2.1 (open).
  - **Unprivileged read self-test (D37, decided 2026-12-05).** Once per volume, on first use: create a scratch file in the
    app's scratch folder, read its create record back by file reference, and compare the record's parent reference with the
    folder's. A failure walks, with the reason recorded.

- **The links model (§1.3).** Every listed name of a media file is a link row, so:
  - **no winner link.** The W2 inline rule (after the claim probe, `links()` and the link with the minimum walk key
    upserts, the others count as duplicates; ordinals listed for two non-ASCII links in one folder; abort to walk on
    Denied) is dropped, and so are `usn_entries` kind 1 and the census's `extra_links`. A relisted folder writes its links;
    a dropped name deletes its link; the file's values follow the greatest (mtime, size) rule over its links, whatever the
    order of the replay.
  - **hard-link changes still need `links()`** for one thing: a HARD_LINK_CHANGE record names one parent, and the other
    folders holding the file's links must be relisted too. R2's rule ("every link parent in the root becomes dirty")
    stays; only the winner choice goes. Deviation J-a stays: a link's listed values can still be stale.
  - **per-directory state** is `folder_journal`, beside the folder row of each directory (2.1).
- **Seen sets instead of a floor.** A journal pass J claims its links and files in the two seen sets, as a walk does (D38).
  Its unseen set is what it did not claim in its scopes: `usn_drop` (dropped refs) and `usn_scope` (relisted folders,
  folder-only; sub-walked subtrees). The sweep (3.3) runs over those scopes. The `stamp_dropped` and `stamp_scope` writes,
  the sentinel scan and `scans.floor` are gone.
- **Resume.** Because the seen set is a temp table, J resumes only within the lane connection's life. A stop or a restart
  in W1-W6 abandons J: nothing has been marked missing, the cursor is unchanged, and the next pass redoes it. This equals
  a stop plus a rescan (Q6). The 24 h sealed-file adoption is dropped.
- **Fallbacks.** On Windows only local NTFS roots exist (non-NTFS and SMB are refused), so the walk fallback list is:
  a first scan, a ladder failure, a verification walk, a requested Full rescan, Linux roots, detachable volumes. Where the
  helper can elevate, a first scan, a ladder failure and a Full rescan of any root take the walk or the MFT read by
  cost: the read costs the whole volume's MFT whatever the root covers, the walk the root's folders, and a probe walk
  with a budget of a tenth of the read's time decides when the catalog has no folder count (the MFT plan's Which
  source a scan takes). A verification walk stays a walk.
- **Offline volumes** are skipped: their lane has nothing to run, and the cursor waits until the volume returns; the
  ladder's journal-id and FirstUsn checks then decide between a journal pass and a walk.
- **Runner and app.** The Scans pass tries J and walks on `NeedWalk(reason)` in the same pass, recording the reason in
  `usn_roots.last_reason` and the log. Rescan uses the journal; a Full rescan action skips the journal: the walk or
  the MFT read by cost where the helper can elevate, else the walk (the Fallbacks bullet). `pg-driver run --passes scans`
  gains `--walk` (and `--full`, the MFT plan's step 5). The journal status and size commands become driver subcommands, not CLI ones.
- **Journal sizing with consent (Q-S6)** stands: the app offers an enlarge once per volume per size bucket, through the
  per-session helper's `ResizeJournal` request; it never resizes silently.

The rest of the 2026-11-07 specification is kept as the build reference for this step, read against these changes: the
R0 ladder, R-A access re-probe, R1 read, R2 classify, R3 dirty folders (Relist and Probe modes), R4 SubWalk plan, R5
recurring sets, the cost rung (Q-S4), R6 seal, W1-W7 replay, the equivalence invariant, the watch (Q-S7), the fake
volume in `crates/testkit/src/ntfs.rs`, the memory and disk figures (§2), and the oracle and fault suites
(`crates/scan/tests/{usn_oracle, usn_faults}.rs`). It is not repeated here: `git show
14856c5f:docs/plans/BOUNDED_MEMORY_PLAN.md`, step 3.9.

### Phase 4: Work lists, write-back, thumbnails

**4.1 Work-list cursors** (D5, D6, D31)

- **Files:** `crates/catalog/src/work.rs` (`pending_import`, `pending_hashes`, `pending_placeholders`, `pending_borders`),
  `crates/model/src/path.rs` (`WorkList`), the pass crates.
- **Change:**
  - Each list becomes a keyset `Feed` (1.8) in (volume, file_ref, id) order, over its partial index (`INDEXED BY`):
    import over `files_to_import`, borders over `files_borders_due`, hashes over `files_hashes_due`, placeholders over
    `files_present_order` with an anti-join on `placeholders`, examining at most 4,096 rows per fetch. Each walk
    covers only its lane's volumes.
  - **Hashes.** Today `hashes_owed` is keyed by `file_id` alone, so every start reads the whole owed set and
    external-sorts it into disk order. Every lane reads every volume's owed rows, and a lane stop discards the build.
    With 4.6M owed rows a build takes hours, and a pass preempted more often than that never yields an item. A stored
    `file_id` position would not help, since the walk is not in id order, and rows become owed again behind it
    (re-analysis, a row the probe skipped, duplicates toggled). With `files.hashes_due` (2.1) the list is an index walk
    like borders: a processed row leaves the partial index, so a restart seeks from the head in O(log n) per volume and
    needs no stored position. A start re-examines only rows still flagged after a failure, bounded by the failure
    ledger. `OwedWalk`, its ExtSort path and `key_probe` go.
  - Paths come from the FolderCache (1.7), not a `BTreeMap` of every folder.
  - **The bulk walk's second stream** returns flag-2 rows (2.5) for import and borders.
    - **Order:** it walks `files_present_order` in (volume, masked ref, id), the list's own order, and the two streams
      merge per volume, deduplicating on equal (key, id).
    - **Frontier:** a `bulk_walks` row per kind and volume (2.1), written by the pass's writer in the same transaction
      as the batch it settles. Its key is the lowest key of the feed's in-flight window, which the pipeline bounds,
      not the last key handed out: workers finish out of order. The write is a compare-and-set on `gen`, which
      `begin_marks` bumps, so a cursor of another instance cannot overwrite a re-bump. The cursor re-reads `gen` on
      each page.
    - **Termination by count:** the stream is done only when `counts.stale` (or `borders_stale`) is 0. Reaching the
      end of a volume with stale rows left wraps to its start. The flags are the truth; the frontier is only a
      speed-up. The exit triggers (2.1) return any row that moves behind the frontier to flag 1, where the first
      stream lists it.
    - **Total:** `pending + stale` (and its borders twin), so the status does not read 0 while stale rows remain.
    - **Cost:** `files_present_order` has no flag, so each present row costs one table probe. A borders bump that
      flags 1% of the rows still probes them all once; accepted, since a bump is rare (R-UP1).
  - Rows with `seq > S0` are skipped and lower the total (D6). The total comes from `counts` (2.6).
  - A row without a volume is missing (`CHECK (volume IS NOT NULL OR missing = 1)`, 2.1), so no list walks one.
  - The Pairing pass's list is Phase 5's.
  - Measured 2026-12-01 (the baseline these pages must beat): the import list did not finish in 120 s (its count took
    23.4 s); the hashes list 16.2 s, the borders list 16.4 s, the placeholders list 23.0 s. Each is a sort or a scan over
    the whole owed set (4.6 M rows), so a keyset page of 4,096 is the target for each.
- **Tests:** drains equal the old SQL at page sizes 1, 2, 7 and 1024, including bulk flags and a stop at every fetch;
  total examined ≤ n + stops × 4096, hashes included; `done == total` at Exhausted; a mutation yields each id at most
  once; a flag-2 row rebound by `take_identity` behind the frontier, and one that goes missing and comes back, is
  listed; a crash between a row's yield and its batch's commit loses no row; a re-bump during another
  instance's stream is not overwritten; per-volume lanes keep separate frontiers.

**4.2 Borders pass** on the cursor. The failure set (`known`, `crates/borders/src/lib.rs`) becomes a per-page probe of
`file_failures`. The final flush runs on every `Ended`.

**4.3 Write-back queue.**

- **Files:** `crates/catalog/src/queue.rs`, `crates/writeback/src/lib.rs`, `crates/platform/src/volume.rs`.
- Today: `NEXT_READY` filters `attempts`, the settle time and `file_id NOT IN rarray(blocked)` and orders by
  `temp IS NULL, queued`, which is O(Q) per call; `drain_queue` keeps offline jobs in a `blocked` Vec and counts the queue
  per job; the copy, hash and verify read whole files into RAM.
- **Change:**
  - **next_ready:** at most 10 probes on `file_writes_ready`: for t in (0, 1), then a in 0..=4, the first job with
    `(temp IS NULL) = ?t AND attempts = ?a AND queued <= ?now - ?settle * (?a + 1)` by `queued, rowid`; take the minimum
    over the first t with a hit.
  - **Hierarchical parking** replaces `blocked`: an offline failure parks the job on its (mount root, folder); a prober
    thread checks at most 16 roots and 16 folders per tick, with PROBE_WAIT 5 s and at most one probe per root; a present
    folder unparks its oldest job as a probe; producers' upserts and the files trigger unpark.
  - **Streaming I/O:** sniff from a 4 KiB prefix; hash by streaming; copy through a 1 MiB buffer; verify by a streamed
    read. Not a mapping: the temp sits beside the original, often on a removable volume, and a volume that goes away
    while mapped raises an in-page error safe Rust cannot catch. A mapping also needs `unsafe`, and Windows refuses to
    delete a mapped file.
  - **Metadata reads** (the rating read-back, the ExifTool orientation check, the recovery's `tag_of`) read the whole
    file today, because `Meta::read` takes a slice. `pg_metadata` gains a `Read + Seek` walk of the container that
    reads only the metadata blocks: a JPEG's APP segments before SOS, PNG and WebP chunk headers, TIFF IFD seeks. Its
    memory is the size of those blocks.
  - **Rotation** (`pg_edit::rotate`) is not bounded and need not be. A lossless JPEG turn needs every DCT coefficient,
    and PNG, BMP and WebP decode the whole picture, so the peak is about input + output + codec memory for one file.
    The writer runs one job at a time, so this does not grow with the library (§1.2). The output streams to the
    staged temp, not a `Vec` (`Outcome::Rewritten(Vec<u8>)` today), and the 64 MiB test exempts rotation. A real bound
    would need an on-disk tiled transpose: not planned.
  - **A file missing from a present folder is a wait, not a failure.**
    - **Today:** `stat` fails with NotFound, the folder is present, so the job is not offline and the failure
      counts as an attempt. Five attempts go in about 30 s, after which the job is a dead row: the ready probe takes
      only `attempts < 5`, and nothing resets `attempts`. Once the catalog marks the file missing, the job is dropped
      with a `WriteDropped` notice, and a rotation not yet written is lost, since the catalog does not keep turns. A
      file that comes back with the same id then has `ratings` and `file_ratings` disagreeing with nothing queued.
      A Retry would fail the same way.
    - **Change:**
      - NotFound in a present folder parks the job as waiting for its file. That costs no attempt, the prober skips
        it (it cannot know a new path), and a scan request is queued for the folder.
      - A job is never dropped for `missing = 1`. It waits, and the widened unpark trigger (2.1) revives it when the
        catalog sees the file again. A deleted file row deletes its jobs through `ON DELETE CASCADE`.
      - The rating stays in `ratings` throughout.
      - The UI shows "waiting for `<file>`". A user Retry is offered only for failures a retry can cure (permission
        denied, a sharing violation), which today also stick at five attempts.
- **Deviations:** online jobs no longer wait behind offline ones; a share slower than PROBE_WAIT is parked, not counted
  as an attempt; a job for a missing file waits indefinitely, shown as waiting, instead of being dropped.
- **Tests:** the order oracle against today's `NEXT_READY`; VM steps with 10^6 rows all settling; 10^5 parked folders on
  an absent root cost one probe per 30 s; a hung probe does not stall the drain; identical bytes and digest, and peak RAM
  below 64 MiB on a 1 GB file (rotation exempt); the metadata walk equals `Meta::read` on the format samples; a file
  deleted and restored under the same id keeps its job and is written; a file renamed in its folder revives its job
  after the scan; a job past five attempts is retried after its file changes.

**4.4 Thumbnail cache layout** (D35)

- **Files:** `crates/thumbcache/src/schema.rs`, `crates/model/src/versions.rs` (`CACHE_VERSION`).
- Today: `entries` (with `UNIQUE(file_id, height)`), `entries_lru`, `data`, `totals`, `limits`, `meta`, `checked` and
  `checkpoints`, and three totals triggers.
- **Change:** an index `entries_height(height, file_id)` for the merge, so a round reads only its height's entries;
  `height_totals(height PK, bytes, count)` maintained by the totals triggers; `entries_height_lru(height, last_used,
  bytes)` replacing `entries_lru`; heal cursor keys. The schema is edited in place (no `CACHE_VERSION` bump before the
  first release); an existing cache, whose schema then differs, starts over.
- **Tests:** counters equal `count(*)` per height; the merge's plan uses `entries_height`; a cache of the old layout starts
  over.

**4.5 Cache writer ops** (D35)

- **Files:** `crates/thumbcache/src/{writer.rs, maintenance.rs}`.
- **Change:**
  - **evict:** a K-way merge over per-height cursors on `entries_height_lru`, for heights other than the kept one, in the
    total order (last_used, height, bytes, id); at most 1,024 victims per step. A short-circuit: if Σ
    `height_totals.bytes` over the other heights is below the excess, return without walking.
  - **The kept height is never evicted, by decision.** A put that cannot fit by evicting the other heights evicts
    nothing and is refused, as before this plan: the old `put` rolled such evictions back. A global LRU across heights
    would let a pass evict its own older entries; any eviction at a height bumps `checked.evictions` and drops that
    height's checkpoints, so the pass's final checkpoint write is refused and it walks the whole library again every
    round. What remains: a thumbnail made on demand (`put_ones`, no kept height) can evict the visible height and reset
    it, which D35's paged walk of a reset height covers.
  - **Heal:** `open` only queues `HealIfDue`. The writer heals one chunk of 65,536 ids per step between ops, then fixes
    the totals and `height_totals`, and publishes `TotalsFixed`. It steps only through chunks that hold entries: the
    next chunk is the lesser of `(SELECT min(id) FROM entries WHERE id >= ?lo) >> 16` and
    `(SELECT min(chunk) FROM chunk_heights WHERE chunk >= ?c)`. Entry ids are `max(rowid) + 1`, and LRU removes the
    low ones first, so a walk from chunk 0 (as today) would grow with every put ever made. `chunk_heights` itself
    already drops a row whose count reaches 0, so it holds at most one row per non-empty chunk and height.
  - **Inbox:** a 32 MiB cap on PutOne payloads drops the oldest PutOne (regenerated on demand).
- **Deviations:** `TotalsFixed` may follow the open; a PutOne dropped under a sustained writer stall is regenerated later.
- **Tests:** the evict oracle (today's ORDER BY), with the kept height dominating; a put that cannot fit leaves every
  height as it was; heal is exact under puts from another instance, and open returns in under 10 ms on 1M entries; a
  heal after 10^6 evicted ids takes one step per non-empty chunk; the inbox cap.

**4.6 Thumbnail rounds, paged** (D35)

- Measured 2026-12-01: the thumbnail candidates query (`thumb_candidates`, `crates/catalog/src/work.rs`) scans all 4.6 M
  analysed rows with per-row lookups, and takes 66.8 s. The target is a page per round, driven by `analysis` with an
  anti-join on the failures.

- **Files:** `crates/thumbs/src/{pending.rs, lib.rs, placeholders.rs}`, `crates/catalog/src/work.rs`
  (`thumb_candidates`), `crates/thumbcache/src/{lib.rs, reader.rs}`.
- Today: `pending::work` reads the volumes and the cache's marks, streams the candidates by id (through `files_seq` above
  a checkpoint), streams the height's entries by id, collects the owed items into `kept`, and sorts them by (volume,
  place).
- **Change:**
  - **No checkpoint for a volume** (a first pass, or a reset by eviction): walk `files_present_order` for that volume in
    keyset pages. The pages are already in (volume, place) order, so no sort is needed. Each page probes the cache for its
    ids through `entries_height`, and feeds the owed ones to the pipeline (1.8).
  - **A checkpoint:** the candidates above it are the changes. When they fit one page, merge and sort as today; beyond a
    page, the owed items go through ExtSort by (volume, place) before the feed.
  - Malformed cache entries that the merge finds are written to the ExtSort spill as they are found, not collected in a Vec: nothing in the merge grows with the library.
  - The checkpoint advances as today: only when a round completes (`ThumbCache::checked`), and held back to the lowest
    change number of a file that must be tried again (`first_failed`). Today a stopped first pass starts over; with
    paging it resumes from a walk position kept in the cache (`checkpoints` gains a `walk` column for that height and
    volume), which the completed round clears.
  - The failure set (`known`) becomes a per-page probe of the catalog's failures.
  - **Cache-full memo (Q-T4 a):** before decoding, if the cache's state and the digest of the next batch's (id, seq) match
    a stored rejection whose candidates all succeeded, stop as cache-full without decoding.
  - **Delete the legacy path:** `pending_in` and `pending_for` (`crates/thumbcache/src/reader.rs`) and
    `ThumbCache::pending`, with their 128 MiB cache and in-RAM temp; port their tests and the bench
    (`crates/bench/benches/ir/catalog.rs`) to `pending::work`.
  - **Placeholders** take the same paged walk (4.1).
  - **A checkpoint ahead of the catalog.** Today `since.filter(|c| c <= seq)` (`work.rs`) silently turns a checkpoint
    above the catalog's clock into the unpaged full query (`thumb_candidates(None)`, 66.8 s). That is the only way
    production reaches it. A regressed clock cannot say what changed, so the full look is unavoidable, but it must be
    the paged walk.
    - Once per cache open, before scans move the clock, one cache transaction checks every `checkpoints.seq`, walk
      rows included, against the catalog's clock. If any is above it, every checkpoint and walk row goes, and
      `checked.evictions` is bumped for each height, so a pass in flight drops its watermark. A read path never
      deletes checkpoints.
    - A walk row ahead is as wrong as a checkpoint: it resumes from its key and would checkpoint over files it
      skipped.
    - The check at open is what catches a restored backup with the same `catalog_id`. Once the catalog's clock passes
      the old checkpoint the restore is undetectable, and the changes stamped between the backup and the checkpoint
      stay hidden.
    - `thumb_candidates` takes `since: i64`, required, and returns `Ahead` rather than scanning everything. The
      unpaged form is kept for tests only, as the oracle.
  - **A new volume walks alone.** `checkpoint_since` takes the minimum over the volumes, and the walker walks every
    volume, so one new volume (a USB stick) walks the whole library again. Only the volumes without a checkpoint walk;
    the others merge their changes above their own checkpoints.
- **Tests:** the differential test against today's merge (ids, order) with and without checkpoints; a stop every page
  still advances; an eviction reset walks once; a cache-full round decodes 0 after the memo; a checkpoint or walk row
  ahead of the catalog resets at open and the round walks in pages; a new volume walks only itself; plan guards.

**4.7 `thumbs::run`.** `needed` becomes `Option` (unknown while a first-pass walk is open, R-TH2), and every `Ended`
writes the failures and, when complete, the checkpoint, as today. The 2026-11-07 plan removed `first_failed` with its
laps; under the checkpoints it is what holds a checkpoint back past a file to retry. `docs/plans/IMPORT_FAILURES_PLAN.md`
(D-A) replaces it and `fold` with a `thumb_due` union branch of the work list; 4.6 pages that branch with the
candidates. The steal and lease parts are moot: the command line is gone, and the driver never opens the user's library.

**The walk position is saved per batch,** not only when a pass ends short, so a crash does not restart the walk:

- **Atomic with the thumbnails.** The position (`checkpoints.walk`) and the thumbnails are both in the cache file.
  `Op::Put` carries the walk keys, and the writer applies the `WALK` upsert, with its eviction guard, in the same
  IMMEDIATE transaction as the batch.
- **Catalog first.** The failures and their clears are in the catalog file, and today they are buffered until 200 rows
  or `LEDGER_EVERY`. If the position committed first and the app crashed, the buffered failures would be lost while the
  position had moved past them, and those files would have neither a thumbnail nor a ledger row. So each batch first
  flushes its pending failures and runs `clear_failures`, then commits thumbnails and position. A crash between the
  two redoes the batch, and every write is an idempotent upsert.
- **A low-water mark.** Results reach the sink as they complete (`Order::Completion`), so a batch's last key is not
  the walk's position. The pass counts, per volume, the pages handed out and not yet settled (a map bounded by the
  pipeline's window), and saves the lowest.
- **The held-back seq.** `first_failed` lives only in RAM, and `checked` uses `min(seq, first_failed - 1)`. After a
  crash it is lost, and a resumed round would checkpoint past files it should try again. The `WALK` upsert also sets
  `seq = min(seq, ?held)`.
- **Cache full.** A full cache saves no position today, so every round walks again from the start to the rejected
  batch, an O(library) cost per round. The position is saved at the rejected batch, so the memo (4.6) matches at once.
- **Tests:** a kill after any batch resumes after it, with no file skipped and no failure lost; out-of-order
  completion never saves a position past an unsettled page; a kill after a failure keeps the checkpoint below it; a
  cache-full round resumes at the rejected batch.

**4.8 `borders --csv` and `--import-review`. Moot** (the command line is gone).

### Phase 5: PDQ pairing at 1B

Today (`crates/import/src/pairs.rs`, `crates/dedup/src/join.rs`, `Catalog::pairing_work`): each run loads every stored
picture's hashes and the identity, present, pending and owed id sets, builds the join's store (16 chunks of 16 bits, 4
stored orientations, sorted per stage on a thread team), and joins slices of 200,000 owed pictures, writing pairs in
transactions of 4,000 under the `pairing_epoch` guard. RAM is about 270 B per picture, and more than 268M pictures fail.

**5.0 Design round (before build).** The goal stands: RAM O(slice), the 268M cap gone, results equal to today's join. The
2026-11-07 tier-1 design (thin and fat sheets, EVEN31 and FULL31 layouts, the sparse and sweep join modes, the heavy core,
merges and debt, calibration) is the starting point, but it was designed for 8 × 32-bit chunks and an import-time clock.
Measured 2026-12-01: the identity id set (`WITH_IDENTITY`, `crates/catalog/src/work.rs`) loads all 97,553,199 ids in
46.3 s, and its memory is O(N) (about 0.8 GB at that count, computed, not measured). The present sets take 6.7 s and
3.3 s. Re-derive against the shipped join:

- the stored side on disk, in the join's own per-chunk sorted order, written incrementally in `pdq_indexed` seq order and
  merged (4-way, ratio 4) as it grows;
- a slice's join reads the stored side sequentially (sweep) or by probe blocks (sparse), chosen by a measured crossover,
  with the shipped kernels;
- dense clusters: measure the pair degree on the user's library and on planted clusters before deciding whether a heavy
  path (D26) is needed at all;
- the id sets of `pairing_work` (identity, present, pending, owed) become probes or a merge in id order, not in-RAM sets;
- each run stops reloading every picture: the store persists between runs, and only owed pictures are read.

The round produces the §2 disk and time figures, the residuals that replace R-PDQ1 to R-PDQ5, and the tests (the
brute-force oracle at every layer, crash points between transactions, a planted clique, today's join as the oracle). It
also decides whether the tier-1 writer needs a lease between app instances (D16).

**5.1-5.10.** Re-numbered by the design round. The 2026-11-07 text is in git for reference.

### Phase 6: The Duplicates filter, and duplicate groups

**6.5 Duplicates filter** (D27)

- Today: EXISTS over `analysis_file_hash`, `analysis_pixel_hash` and `pdq_pairs` (`crates/query/src/lib.rs`), and
  `NOT_DUPLICATES` adds owed-queue checks. Each probe walks a hash run or a file's pairs until it finds a present partner.
- **Change:** the hash part is `hash_runs.present − self ≥ 1`; the PDQ part is `pdq_near.n ≥ 1`; triggers keep both. A run
  crossing present 1 ↔ 2 stamps `files.changed` on both affected members, found in O(1) through `present_xor`; `pdq_near`
  crossing 0 ↔ 1 stamps its file. Duplicates views then take deltas, and the grid's "always rebuild" exception goes. The
  owed-queue checks of `NOT_DUPLICATES` stay.
- **Missing members are not stamped, by decision.** A missing file is a duplicate when its run's `present ≥ 1`, so
  every missing member's status flips when `present` crosses 0 ↔ 1. Finding them takes a scan of the run (O(run size);
  `present_xor` names only present members). A trigger that stamps them would fan out K rows per flip inside one
  statement (K missing copies, say on an unplugged drive). WriteBatch cannot split that, it breaks the `F + 64·P` bound
  (3.8's P measurement does not cover this path), and it is the fan-out D10 forbids. It buys nothing: only present files
  are listed, and a file that comes back is stamped by its own change (`files_source_changed`). **Rule:** a view that
  ever lists missing files must reload, not take deltas.
- **Tests:** the filter equals today's EXISTS forms, including cascade deletes of present and missing files with twins;
  every flip of a present file's status stamps; a property test: after any sequence of writes, a delta read since S
  equals a full recompute of the present files' status at S, including a file whose status flipped while it was
  missing and that then came back.

**6.1-6.4, 6.6-6.8. Deferred** until `docs/plans/PLAN.md` M3 (duplicate review) is planned in detail (Q-N2, decided).
Today there is no grouping pass: `identical_edges`, `pdq_edges` and `UnionFind` have no caller outside their crates, and
the `dups` report they fed went with the command line. Groups are still a planned feature (`docs/plans/PLAN.md` M3,
`docs/plans/IMAGE_QUALITY_PLAN.md` phase 4), but grouped by multicut over verified tier 0-3 edges, not by connected
components over tier 0-1 pairs. When M3 is planned, these steps are redesigned with it, after 5.0. The 2026-11-07 design
(edge-granular checks, a disk-DSU build, the maintainer under its lease, the O(show) report, the overflow switch) is in
git as a starting point for the components layer.

### Phase 7: Grid, browse, tree, Qt edge, edits

**Probe findings (2026-11-11).** These are measurements, not decisions. Each finding sits under the step it informs. The
probes covered scene-graph precision (a render test, P10), sub-pixel snapping, the aspect distribution (3000 photo
headers), the window size, the density formula, `ItemRef` bursts under assumed flick speeds, `RankMap` cost from 1e6 to
1e9, and re-sync reach from 1e5 to 1e7 with three row caps. Still unmeasured: `ItemRef` queue depth in the real pipeline.
Recommended but not confirmed: a capped re-sync with a frozen tail (7.6), and the rule for a move from none (7.9). The grid
design is not final.

**Files:**

- `crates/runs/` (new: the on-disk grid runs)
- `crates/catalog/src/browse/read/{grid, facets, tree, scope}.rs`, and new `changes.rs`, `names.rs`, `range_index.rs`
- `crates/app/src/{reader.rs, views.rs, images.rs, library.rs}`
- `crates/client/src/{layout.rs, grid.rs, window (new), tree.rs, controller/*, facets.rs}`
- `crates/desktop/src/{gallery/*, shell.rs, rows.rs, folders.rs, picker.rs, worker.rs, library.rs}`
- QML: `WindowView.qml` (new; `WheelListView.qml` is deleted), `GalleryGrid.qml`, `Main.qml`, `FolderTree.qml`,
  `FolderPickerDialog.qml`, the viewer's and HUD's files, and the QML tests
- `crates/crop/src/lib.rs`

**7.1 Paged ChangeFeed.** `files.changed`, `files.seq`, their indexes and the stamping triggers exist
(`docs/plans/DECODE_ONCE_PLAN.md` Phase 4). `docs/plans/CATALOG_SIZE_PLAN.md` Phase 1 drops the `files_changed` index
(its D2, the owner's decision of 2026-11-19), so this step adds it back with the feed, unless the web client has already.
This step also adds `files_log` with the `files_removed` and `files_renamed`
triggers, the `log_horizon` and `view_epoch` seeds, `prune_files_log` (3.7), the duplicate-status stamps (6.5), stamped
grid results, the cursor-paged feed with the converging read (D31), and the behavioural schema test that every column
`grid_sql` reads is covered. Today the bus carries only coarse events (`Change::{Scanned, Imported, ...}`,
`crates/model/src/job.rs`), and nothing reads `changed` outside tests.

**7.2 Facets** as chunked steps, plus a contribution log. Today: one `GROUP BY` over the scope
(`crates/catalog/src/browse/read/facets.rs`). Measured 2026-12-01: the recursive facets of the E: root, with an empty
query, did not finish in 120 s.

**7.3 Reader lanes,** with List coalescing. Today `crates/app/src/reader.rs` is one thread that keeps the newest request
per kind and cancels the running one. Every catalog-sourced result carries its snapshot stamp s = max(changed) (D33).

**7.4 build_run.**

- Measured 2026-12-01: the recursive grid of the E: root did not finish in 120 s for its bound, and its list reached
  25.9 M rows in that time. A build over a root is a scan of the whole scope, so it needs the paged build the step
  describes.

- Today `list_grid` builds a `Vec<Entry>` (56 B per entry); a sorted view builds `(Value, Entry)` pairs and sorts them in
  RAM. After the MFT plan's step 1 an entry is a link, and a run is built over `links_order`.
- Single-lower-bound steps of 65,536 examined rows into an on-disk run (`crates/runs`). The sidecar sort removes
  duplicates.
- **The post-build delta is a converging paged read** (D31).
- The name driver (7.16) and the range-index driver (7.17).
- **Sorted views:** a live top-K preview (K = 4096, a bounded heap over the rows examined so far, marked provisional) while
  the build runs. It re-anchors at the same top item when the build lands.

**7.5 refresh_run.** An uncapped two-phase delta (converging), a RankMap, and persistence across restarts. Today a refresh
is a full re-list (`Event::Reload`, `crates/client/src/controller.rs`) on `Change::Imported` and `Change::Scanned`.

- *Probe P9:* rank updates through a Fenwick tree are O(log n) and bit-equal to a full recompute. The row-layout delta
  regenerates the tail, so it inherits 7.6's invalidation problem. At 1e7 items with 1e4 changes it regenerates 104k to
  110k of about 120k rows, a 1.2 to 3× gain over a full relayout.
- *Probe RankMap:* a Fenwick over every slot of `i32` costs 5 bytes per slot, 4.66 GiB at 1e9 slots, which the scale rules
  out. A blocked form (u64 presence words, a Fenwick over per-word counts, popcount inside a word) gives checksums equal
  to the plain form at 1e6 and 1e7, passes brute-force checks at 1e6 through 1e9, and costs 0.19 bytes per slot (179 MiB
  at 1e9). Rank takes 13 to 83 ns, and update 12 to 77 ns. The universe's Fenwick should be the blocked form.

**7.6 Directory.** Today `crates/client/src/layout.rs` builds `Row{first, count, height}` (24 B) over the whole list.

- *Probe P4, not supported:* after one edit, the layout's re-sync with the old boundaries is heavy-tailed. On continuous
  aspects, over 1000 edits at 1e6 items, p99 is 103,112 items and 1,244 rows past the edit. On photo-like aspects, 69 of
  1000 edits never re-sync. Uniform 3:2 never re-syncs in 200 edits. Bounded invalidation is therefore not supported.
- *On the user's aspects* (3000 header aspects resampled to 1e6 items, probe `real`): 980 of 1000 edits re-sync. Median 796
  items and 9 rows past the edit; p99 264,079 items and 2,712 rows; max 444,031 items and 4,561 rows. The other 20 never
  re-sync.
- *Re-sync reach grows with the catalog* (probe `scale`): p99 items past the edit are 37k at 1e5, 148k at 1e6 and 448k at
  1e7 (4.5% of N). The max at 1e7 is 1.75M (17% of N). Exact regeneration stays cheap (47 to 138 µs per edit).
- A cap on the regenerated rows, with a frozen tail, keeps the y error within about one row pitch: max 65 px at 1e7 for
  caps 256 to 4096. The cost is membership: in the frozen tail, items sit in the wrong row until the background re-sync
  catches up. Recommended but not confirmed: cap at 4096 rows, which covers 95% of edits at 1e6 and 99% at 1e7.
- *Density formula (derived and checked):* ρ ≈ (W+S) / ((ā·T + S)(T + S)), where ā is the mean of the clamped aspects.
  Predictions against measurements at W 7680: the user's aspects (ā = 1.2557) 1.513 against 1.530; synthetic Photo 1.592
  against 1.607; Continuous 1.284 against 1.311; densest (ā = 0.05) 17.15 against 17.16. The clamp caps the density at
  17.15 items/px at W 7680.
- *Open:* the re-anchor that completes a capped re-sync in the background, and whether a frozen tail's membership error is
  acceptable in the UI.
- u128 fixed-point checkpoints, bit-identical across parallel, splice and sequential builds.
- `density.rs`: k_max, h_min, min_pitch and rho, from the formula and the catalog's own mean aspect.
- **ProvisionalGeometry,** and a re-anchor that keeps contentY.

**7.7 Client grid.** Today `crates/client/src/grid.rs` holds `entries`, `rows`, `spare_rows`, `held` (a second whole list
while the viewer is open) and `pending: BTreeMap<FileId, usize>`; versions are u64.

- *Probes P2 and P3, semantics hold, not yet implemented:* epoch-checked `ItemRef` dispatch misapplied 0 of 100k random
  interleavings, and the index-only control misapplied 99,964. `RefBook`, with two retained maps, resolves in-window
  references and rejects older ones without silently remapping them. The largest map was 78 KiB at 10k entries.
- *Probe P8:* a checkpoint is 32 B. The full row list at 1e9 items is 224 to 276 MiB. The 11 MiB client figure holds only
  with checkpoints every 4096 items (7.45 MiB at 1e9), not with the row list.
- Rank everywhere. **RefBook** (at most 2 retained RankMaps). The overlay folds stamped pendings until s ≥ c. `held` becomes
  a pinned run handle. `position_of`, `entries()` and the full relayout are removed.

**7.8 SlotWindow.**

- *Probe P6, golden rows for `listview_rules.json`:* (1) a same-count reset with no current row: a ListView goes to the
  top, while a Flickable keeps `contentY`, so the port saves and restores it. (2) A same-count reset with a current row: a
  ListView scrolls to show it. (3) A current item moved by reset: a ListView scrolls to its row index, and following by
  identity needs an explicit lookup. (4) A window origin move of +3 slots by reset: a ListView resets to the top, and the
  port needs `contentY -= 600`. (5) The same +3 move by removing the top three and appending three: a ListView keeps the
  visible content, and the port needs `contentY -= 600`. All five were run against a Qt 6.12 ListView (slotprobe run 2)
  and match. `golden/listview_rules.json` is not yet in the repo.
- Synchronous slot assignment for viewport ± 1500 px.
- *Window size:* the window holds 1,705 items at 1920×1080, 4,140 at 3840×2160, 4,698 at 5120×1440, and 11,462 at
  7680×4320 for the user's aspects. The clamp's densest case (aspect 0.05) holds up to 127,368 items at 7680×4320. The
  capacity bound is ρ_max·(vh + 2·1500) + 2·k_max, about 127,700 at 7680×4320.
- *Items entering per frame (assumed flick speeds):* at 10,000 px/s, at most 316 per frame at 7680×4320 on the user's
  aspects, and 86 at 1920×1080. A seek replaces the whole window (11,462 at 8K). This is the queue model only.
- Slab rebase only at idle, and only beyond 2^40.
- ListView rules ported from the Qt 6.12 sources (current remap, keys, follow, Contain and Beginning, reset), pinned by
  `golden/listview_rules.json`.
- The bar's seek is coalesced per frame.

**7.9 Desktop Qt edge.** Today rows cross as `int` (`crates/desktop/src/rows.rs` `to_row` and `qt_int`,
`crates/desktop/src/shell.rs` `to_i32`, the model's `row_count` and `set_current_item(i32)`), and file ids as `f64`.

- *Probe P1, absence at QML receivers:* a typed `int` receiver or parameter turns an absent value into 0, and `select(int)`
  given `undefined` or `null` selected row 0. Only a `var` or a Rust-checked `QVariant` keeps absence, so Rust must check
  before a value reaches a typed side.
- *Probe P5 (property level):* QML doubles round-trip exactly to 2^53 for integers, and `contentY` 2e11 reads back exactly.
  This does not show what the scene graph renders.
- *Probe P10 (rendered; supersedes P5's claim that a Flickable at 2e11 positions its children correctly):* a 1 px marker
  inside the Flickable's content item lands on the wrong row from `contentY` 2^24. Float32 spacing explains it: 2 px in
  [2^24, 2^25), 4 px in [2^25, 2^26). By 2^28 the markers collapse to one row. A sibling marker whose y is computed in
  double is exact at every offset tested, up to 2e11. The slot layer must be a sibling of the content item, never a
  child.
- *Probe sub-pixel:* a 1 px rectangle at y = 10.25 renders in row 10, and at 10.5 or 10.75 in row 11. Qt snaps positions to
  whole pixels, so float error does not reach the rendered result. Images and text were not tested.
- *Probe P7, read-only, re-checked 2026-11-25:* the controller cannot yet be the sole writer of the grid's current item.
  Click selection is written in QML (`Main.qml`, `onCellClicked: win.current = i`). The controller learns of changes by
  echo (`Main.qml` `onCurrentChanged` → `shell.currentChanged` → `Event::CurrentChanged`,
  `crates/client/src/controller/input.rs`). The viewer's index shares the field (`shell.currentChanged(index)` and
  `onClosed: shell.select(i)` in `Main.qml`). The anchor is the view's top item, which needs view geometry (`topItem()`,
  `GalleryGrid.qml`).
- *Rule for a move from none (recommended, not confirmed):* from none the position is −1, so a step of +d lands on row
  d − 1, clamped to the rows. Up from none lands on row 0.
- *Version width:* versions are `u64` in Rust, cross as `i64` with a checked conversion, and QML's `real` holds them
  exactly up to 2^53. A version above 2^53 fails loudly.
- f64 properties; a `viewedFile` string; `loadedAnchor`; the `lastFileIndex()` invokable; `save_last_file(Option)`
  (reconcile with `docs/plans/TYPE_MISMATCH_VALIDATION.md` item 1, which owns the saved last file).
- ItemRef stamping on every queue hop.
- `to_i32` and `qt_int` are deleted; i32 conversions that remain carry a `qt-edge-bound` reason.
  `docs/plans/QT_SENTINEL_SWEEP.md` follows D29's id form.

**7.10 QML WindowView.** A plain Flickable, plus a non-moving slots layer that is a sibling of its content item, plus a
Repeater. Typed scalar signals; doubles throughout; `'f',0` formatting; `file` strings.

**7.11 Folder tree.** Today the tree is held whole three times: `FolderTree` (`crates/model/src/tree.rs`), the client's
`Tree` (`expanded` and `visible`, `crates/client/src/tree.rs`) and the Qt model (`crates/desktop/src/folders.rs`), whose
ListView owns `currentIndex`.

- Measured 2026-12-01: the tree's count query (`FOLDER_COUNTS`, `crates/catalog/src/browse/read/tree.rs`) took 53.6 s
  cold, scanning the whole files index for the present-file counts. The folder rows alone (`FOLDER_SIZES`) take 0.38 s.
  With the per-folder counts of 2.6 the build reads 559,138 rows, which is how the 10-30 s build target is reached.
- Streaming per-generation tree files; FolderModel as a `SlotWindow<Uniform>`; a model-owned `currentRow` with the ported
  rules and a native attached bar; a row LRU of at least 2·S. The tree stays merged across drives.

**7.12 Folder picker** (non-Windows). In RAM up to 4 MiB of names, synchronous; beyond that, spill-sorted on a worker into
a PagedFile with offsets, with generation cancel; a slot model. Today `pg_platform::dir::folders_in` runs on the GUI
thread (`crates/desktop/src/picker.rs`).

**7.13 Crops.** A streamed list from the catalog (bordered files in scope), with a prepass refusal and unordered resume.
Today the ids come from the client's entries (`crates/desktop/src/gallery/edits.rs`) and go to `save_crops` and
`cut_borders(Vec<FileId>)` (`crates/app/src/library.rs`).

**7.14 Live pages.**

**7.15 Edit worker.** Re-based on `crates/desktop/src/worker.rs` (the window-writes thread, an unbounded FIFO, drained by
`worker::stop`). It gains the remaining GUI-thread writes (`save_view`, `delete_view`, `add_folder`, `remove_folder`), a
FIFO cap of 1,024, and an ack carrying the commit stamp c, so the overlay (7.7) folds until c is covered. Deviation: an edit
shows at once and reverts if the write fails.

**7.16 Name index.** Measured 2026-12-01: not timed. The name filter is a per-row function with no index, so every search
reads the whole scope. The `names.sqlite` FTS5 trigram file (contentless, detail=none), with names padded with two U+0001,
opened as the Names role. Fed by the ChangeFeed in the Names pass (D17). Needles of 1 or 2 characters go through
`fts5vocab` term-range prefix expansion. It is used when Σ doc < scope/8; otherwise the build scans. Today every edit scans
the scope with `pg_contains` (`crates/query/src/lib.rs`).

**7.17 Opt-in range indexes** (Q-G1 a).

- `gallery.json` `grid.range_indexes` lists any of size, mtime, taken, megapixels and duration.
- **Build.** Each listed column is a 2.3 Shadow access path, `sh_<col>(value, id) WITHOUT ROWID`, built online as an
  Upgrade step. A plain CREATE INDEX is ruled out after the freeze (the guard refuses it on LARGE_TABLES).
- **Upkeep:** triggers covered by `difference_allowing`, so `mismatch()` stays None.
- **Readers:** the grid build and facets use the shadow when the range's candidate estimate is below scope/8. Results are
  identical to the scan.
- **taken:** the taken step (2.5) marks `sh_taken` not ready and rebuilds it.
- **Opt-out:** one DROP TABLE.
- **Cost:** 20-30 GB per column at 1B; 1-2 h online.

**Tests:**

- `ids(build_run) == ids(list_grid_reference)` across sort key × direction × query (Duplicates, name needles of 1 to 5
  characters, each range index) × scope × rules;
- VM steps per step are O(step);
- the delta proptest, with 50 chained refreshes at page size 1, with writes between pages; Duplicates deltas;
- the window, grid, tree and density laws at 2^31 + 2^20 + 7 and 2^40;
- the RefBook proptest; the golden ListView table, reproduced in Rust and by a real ListView;
- `tst_windowview`, `tst_gridrow`, `tst_viewer`, `tst_media_view`, `tst_foldertree_rules`, `tst_folder_picker_dialog`;
- picker order equals `PathBuf::sort`;
- overlay folding: a turn plus a refresh, a rating plus a delta, an out-of-order arrival;
- crop refusal writes nothing;
- name index: lag, tombstones, reset;
- range indexes: results equal the scan in every column, direction and scope, during a build and after; opt-out and opt-in
  round trip; `set_rating` at most 150 ms during the build.

### Phase 8: Verification harness, ledger, lints, docs

- **Files:**
  - `crates/scale/{src/bin/synth.rs, tests/scale.rs, expectations.toml}` (new crate)
  - `crates/catalog/src/fixture/synth.rs` (new)
  - `crates/testkit/src/{alloc.rs, ntfs.rs}` (new)
  - `crates/scan/tests/{usn_oracle, usn_faults, usn_vhd}.rs`
  - `crates/desktop/tests/qt_edge_lint.rs`
  - `crates/driver` (a `dhat-heap` feature, like the GUI binary's; a peak-memory field in its run results)
  - `tools/compare_shots.py`, `tools/shots/asserts/*.json`, `docs/perf/sql-plans.toml`
  - `Justfile` (`plans`, `scale-smoke`, `scale`, `usn-vhd`, `scale-dhat`)
  - `.github/workflows/{ci, scale}.yml`
  - `docs/SCALE.md` (new), `docs/plans/DATABASE.md`, `docs/reference/{STORAGE, HEAP_PROFILE, PROFILING}.md`
    (`PROFILING.md`'s dhat line still names the removed `gallery import`), `crates/README.md`
- **8.1 Generator.** Synthesizes a catalog in a child process, with every trigger-maintained value checked against its
  recount oracle: `folders.present`, `borders_due`, `pdq_indexed`, the `counts` row, `hash_runs`, `pdq_near`,
  `view_epoch`, `pairs_owed`, `hashes_due`, the `stale` counts and `bulk_walks`, links with several links per file, a folder row per directory, and for the
  journal rows a `folder_journal` consistent with a fake volume tree. It spans several volumes on several drives, so lanes run at once. Today the only generators are the hand-listed
  fixture rows and `tools/profiling/synthetic_library.py`, which writes real image files (up to 200K).
- **8.2 Ledger** (`just plans`): statement tags; class, temps, fan-out and total order; "`folders.path_key` and
  `folders.match_key` are immutable"; the read-transaction census from the VFS shim (1.2: max at most READ_TX_MAX per
  class, with offenders by read tag) beside the sampled live WAL against WAL_CEILING plus one batch (D31); the
  missing-writer allowlist (3.8); open findings.
- **8.3 Lints:** `qt_edge_lint`; autoindex, FK-index, no-upsert-on-analysis and no-REPLACE (2.1); partial-index literal
  terms; `pending_now` and `taken_now` usage; `no_memory_temp`; no bare `unchecked_transaction` for a read outside a
  tagged read. They join `tools/lint.py`.
- **8.4 Assert scenarios:** `--synthetic-list`, `--dump-state`, `--bar-at`; `$Asserts` in compare-shots, run on the
  working tree only and failing on mismatch: `huge-list` at 2,148,532,231 and `huge-keys` at 4,294,967,303.
- **8.5** The scale harness and matrix are in §8. Docs are updated, including the journal operations guide (the driver's
  journal commands, fsutil, Q-S5).
- **8.6 Calibration** of the 3.9 cost-rung constants c_e, c_d, c_p and c_o, and of the 5.0 crossover, from the scale runs,
  into `expectations.toml`.

## 5. Alternatives considered and rejected

Each entry was proposed and not adopted. The reason is given so that it is not proposed again without new evidence.

**Memory:**

- A fixed configured RAM budget, a semaphore of interactive and background shares, a reservation derived from installed
  RAM (W = clamp(RAM/32, 0.5, 4 GiB)), a SQLite heap limit, a job-object ceiling, and budgets exposed in `gallery.json`:
  rejected by the user on 2026-11-25. The app is for heavy users; caps cost throughput. Size independence is kept
  without them (§1.2).

**Schema, rebuild and migration:**

- Keep the old catalog file at its path during a rebuild (copy without delete, +1× disk): rejected. The kept file is moved
  aside and protected by its change counter instead.
- A write fence that keeps the path: rejected. The moved file is kept, and its change counter catches any commit, so the
  rebuild restarts at Copy (KeptChanged).
- A two-hop swap: unnecessary, because D24 turns out-of-order UNIQUE constraints into droppable indexes.
- An `immutable=1` source for the kept file: rejected.
- A stepped in-place recount after every change: partly overturned. D22 keeps per-family cursors for definition changes.
- A plain CREATE INDEX on a large table after the freeze: refused by the guard. Shadow (2.3) is used.
- An id-order shadow backfill: 1B random inserts.
- A durable sort for bulk_due: the walk is cheaper.
- Version recomputes that let desktop values go stale while they run, or that rewrite a pending batch through live
  indexes: rejected. D20 keeps reads exact and writes no index pages.
- A snapshot, or an O(n) materialization at start, to make the cursor exact: rejected. D6 is a stated deviation instead.
- The status pair counter as total minus touching-missing: replaced by Σ bands.
- One coordinated migration for this plan and the catalog-size plan: unnecessary while the baseline is edited in place.

**Scan:**

- A durable per-row seen stamp (`file_seen`, a per-pass floor): rejected. SCAN_OPTIMIZATION Phase 3 measured the per-row
  stamp as most of a rescan's cost; the per-scan temp set is kept, and moves to disk (D2, D38).
- A per-root partition of the unpaired set, or anchors on folders: unnecessary, because `path_key` ranges are
  drive-exact and scan pairing reads the scan's own seen set (D9).
- Persisting a journal pass's claims to resume it across a restart: rejected. A restart abandons the pass, which equals a
  stop plus a rescan (3.9).

**Thumbnails:**

- Per-height laps, `todo`, `lost` and a walk cursor for every round (the 2026-11-07 D35): not built. The shipped
  checkpoints make incremental rounds O(changes); paging (4.6) bounds the rest.
- A durability barrier, or synchronous=FULL, for the cache: not needed, because the cache is rebuildable.
- Skipping the decode at cache-full unconditionally: rejected. The memo (Q-T4 a) skips only while the stored rejection
  still matches.
- A snapshot of the cache taken at open: O(entries) at startup. The chunked heal on the writer was chosen.

**PDQ:**

- A per-run heavy bitmap (n/8 bytes of RAM): rejected.
- Query-major resolution: about 2 PB of work.
- The 2026-11-07 session clock (`pdq_batch`, `pend_batch`): moot, since the owed queue makes pairing independent of its
  timing (D25).
- Keeping the whole stored side in RAM: it is today's design, and it fails above 268M pictures.

**USN journal** (kept from 2026-11-07; each still holds unless marked):

- OpenFileById live values as the truth: the walk records directory-index values (§1.3, value truth).
- ~~A links table: changes the walk's semantics.~~ Overturned 2026-11-25: the user adopted the MFT plan's links model for
  the walk too (§1.3), so the walk's semantics change with it, and the journal pass drops its winner rules (3.9).
- Ids in record order: changes the ids.
- Sealing sub-walk entries: they need no scratch.
- Opening every moved entry: moves under a DropSubtree skip the opens.
- Hashing the whole token: a new logon would force a re-probe. The projection is logon-independent instead.
- Dropping every logon-type SID: only the per-session SID (SE_GROUP_LOGON_ID) is left out; well-known logon-type SIDs
  change access, so they are kept.
- The per-folder count check, and polling every Foreign identity: too costly.
- Reading `$UpCase`: not openable unprivileged.
- Base-time link counts: admin-only, or O(n) opens.
- An elevated helper process for scanning: the privileged read is used only when already elevated; the helper is for MFT
  reads and journal sizing.
- One cursor per volume (the MFT plan's `volumes.next_usn`): each root keeps its own cursor, because each root's base walk
  or MFT read ends at its own position; roots with equal cursors share reads (Q-N1).
- `OpenFileById` live values and a `links` table for journal passes (the MFT plan's 2026-11-14 journal-pass design):
  replaced by this plan's 3.9, under the value-truth decision (Q-N1).
- ReturnOnlyOnClose or reason filtering.
- Trusting detachable buses by default: Q-S3 (a) instead.
- Auto-resizing the journal: resizing needs consent (Q-S6).
- Carrying `usn_*` through a rebuild: each NTFS root walks once after a rebuild.
- An unfiltered watch: most records would be the app's own writes.
- ~~Directory identity on `folders` rows: folder rows are created lazily, so they cannot carry it; a separate `usn_dirs`
  mirror holds every directory.~~ Overturned 2026-11-25: with the MFT plan's model every directory has a folder row with
  its identity, and the journal's per-directory state is a side table of it (`folder_journal`, 2.1).
- An in-order DFS walk: changes row ids (R3). (Hard-link winners no longer exist with a row per link.)
- A volume service: §1.3.

**Work lists and grid:**

- A `changed > last` cursor alone: misses deletions and renames. `files_log` is required.

**Qt edge:**

- Owning Flickable inertia: relies on private Qt logic (`qquickflickable.cpp:1150-1170`, `:1498-1531`).
- A ScrollWindow QObject property: rejected in favour of a Rust SlotWindow.
- Model-driven scroll bars for all views.
- Capping the lead L: synchronous slot assignment for viewport ± 1500 px is used.

**Startup:**

- A preparation that blocks the window: replaced by an O(1) preparation plus a progress window (D36).

## 6. Residuals: what is proven impossible to do better

Each residual is a cost that no design in this plan avoids, with the argument for why.

1. **R1. Rebuild disk ≥ size(old) + size(new), about 2 TB at 1B.** The old file is kept whole, and the new one holds every
   carried row, so two copies coexist at the swap. Only an in-place migration avoids this (RebuildTable, 2.3, after the
   freeze).
2. **R2. Rebuild time is Θ(n log n): 6-12 h on NVMe. A resume loses at most one bulk statement (one CREATE INDEX, at most
   about 30 min).** Every row is rewritten (Ω(n)); a B-tree over unsorted keys needs Ω(n log n) comparisons; SQLite fills an
   index only through one CREATE INDEX statement.
3. **R3. Huge-folder frame scratch is Θ(pending subfolders), only above 16K subfolders: about 8-20 B per frame on
   average, at most 27 + 2 B per name unit (frames relative to their parent, 3.1).** The walk
   pops frames LIFO (`stack.pop` and `stack.push` in the walk loop, `crates/scan/src/lib.rs`), so it visits subfolders in
   reverse listing order. Reversing an m-item one-pass stream with M words needs p·M ≥ m passes, and an in-order DFS would
   change row ids.
4. **R4. Moot** (the borders report went with the command line).
5. **R5. A missing toggle costs Θ(degree) reads, and `pdq_near` and band upkeep cost Θ(degree).** A toggle changes the
   presence of every incident pair; exact O(1)-report counters must move by that many.
6. **R6. CREATE INDEX holds one page buffer per PMA: index/32768, which is 1.6 MiB at 1B.** vdbesort opens every leaf PMA
   reader at merge time; no fixed PMA size makes the heap constant.
7. **R7. Moot** (the borders CSV).
8. **R8. Cold-cache removal and mark_missing cost Ω(uncorrelated indexes − 1) random reads per row: 3-80 h on NVMe,
   possibly months on a cold HDD.** SQLite B-trees have no batched update, and any order is sequential in at most one
   index. The parked lanes of a removal's volumes wait that long.
9. **R9. Moot.** The cross-OS lease concern (Windows and WSL sharing one catalog) went with the command line; the Linux
   container uses its own catalog.
10. **R-SCAN. A full walk reads every listed entry, plus one catalog identity probe per entry: 200-400 GB, 1-4 h at 1B.**
    It still runs for the fallback cases of 3.9. Without a filesystem change log, a change can be any entry, so every
    entry must be listed and compared with its stored state.
11. **R-PAIR. First-scan pairing costs about 20-25B B-tree probes.** Each fresh row needs its tier lookups, and the tiers'
    candidate sets have no common order (identity, folder and name, file_ref).
12. **R-PDQ. To be restated by the 5.0 design round.** Two bounds stand whatever the layout: a subquadratic exact Hamming
    join at d ≈ 8.5 log₂ n would refute SETH (Williams 2005; Alman and Williams 2015); and dense clusters cost Θ(k²) CPU,
    since the band counts determine every pair's band.
13. **R-TH1. A height with no checkpoint walks N rows once (14-28 h at 1B), resumable.** This covers a new height, a start
    over and an eviction reset. Nothing records which files lack a current entry at that height.
14. **R-TH2. The progress total is unknown while a first-pass walk is open.** A walk's owed count is a join across two
    databases.
15. **R-UP1. A changed version mark writes Ω(n) flag pages, about 1-2 h sequentially** (a catalog another build made;
    a bump only after the first release, `crates/model/src/versions.rs`). The flag lives in every row; a
    version-relative flag would need a permanent 30-40 GB index.
16. **R-RD. A converging read's final iteration is bounded by the rows changed during the previous iteration.**
17. **R-QT1. Flickable contentY drifts between idle frames. The double keeps 2^-11 px up to 2^40 px.** Reaching that takes
    about 4.6 years of continuous maximum-velocity flicking.
18. **R-QT2. Scrollbar resolution is about n/h items per bar pixel.** Exact reach is kept through the wheel, keys and
    reveal.
19. **R-QT3. Delegates per row are set by geometry: up to about 171K cells at 7680 px, T 60, 1:20 strips.** Only a product
    change to `clamp_aspect` or the minimum row height would lower it.
20. **R-Q1. Unindexed predicates cost O(scope) per query edit; every filter costs Θ(matches).** Range indexes are opt-in
    (7.17).
21. **R-RO. The ordered-sink spill holds up to the full output size in the extreme.** A row cannot be emitted before every
    earlier row exists.
22. **R-USN1. A journal pass lists a dirty folder of m entries in full (O(m)) in four cases:** a changed file denies
    FILE_READ_ATTRIBUTES to OpenFileById; a probe contradicts `open_by_id`; more than one intent-carrying name is
    non-ASCII; or m ≤ max(4096, 64k).
23. **R-USN2. Changes beyond the journal's MaximumSize between two passes, or during a base walk, force a full walk.**
    Resizing needs an administrator; the app offers a consented resize (Q-S6).
24. **R-USN3. A change of the token's access projection costs an O(dirs) access re-probe (about 5-25 min at 10-50M
    directories), instead of a walk.**
25. **R-USN4. Each pass costs O(volume records since the cursor) to classify, even for records outside the library.** The
    journal is per volume.

## 7. Open questions and accepted deviations

**Decided** (recorded so that later steps can cite them):

- PDQ radius stays exactly 31.
- **Q3:** missing files are ignored when readers count pairs (`present_pdq_pairs`), while pairs form against every stored
  picture (today's rule, D25).
- **Q4:** scratch lives on the catalog volume, with typed out-of-space errors.
- **Q6:** batched commits are accepted.
- **Q10:** indeterminate progress while an unsized step runs. Built.
- Exact global grid layout, provisional briefly while a list builds (7.4 and 7.6).
- **Q-D:** the deviation set below is accepted as a whole.
- **Q-T4 (a), cache-full memo** (4.6).
- **Q-G1 (a), range-filter indexes:** none by default, opt-in per column, built as online Shadow access paths (7.17).
- **Q-S1 (b), NTFS change journal:** step 3.9, with D37 and D38, the walk fallback, and deviations J-a to J-f.
- **Q-S6, journal sizing:** the app offers a resize with consent, through the per-session helper. It never resizes
  silently.
- **Memory:** no caps (§1.2). Q5 (budgets) and Q-M1 (exposing them) are moot.
- **Q-N1 (2026-11-25), the NTFS journal pass:** this plan's 3.9 is the one journal pass, under the value-truth decision.
  It adopts the MFT plan's own-write bracket, data-change reasons and `content_gen`, and a complete walk or an MFT read
  seeds the per-root cursors (decided 2026-12-05, option b). `docs/plans/NTFS_MFT_SCAN_PLAN.md` keeps the full MFT read, the helper and `ResizeJournal`; its Scope
  paragraph points here.
- **Q-N2 (2026-11-25), duplicate groups: deferred until `docs/plans/PLAN.md` M3 (duplicate review) is planned in
  detail.** Groups are a planned feature (M3's group view, keeper and keep / quarantine / "not a duplicate";
  `docs/plans/IMAGE_QUALITY_PLAN.md` phase 4), but PLAN.md groups by multicut over verified, signed tier 0-3 edges, with
  union-find only for sharding, while the 2026-11-07 Phase 6 built connected components over tier 0-1 pairs for the
  removed `dups` report. Phase 6's groups are designed with M3, after 5.0, and under the same rule: no structure holds a
  whole component's edges in RAM. The Duplicates filter (6.5) is not deferred.
- **Q-N3 (2026-11-25), order against the catalog-size plan:** `docs/plans/CATALOG_SIZE_PLAN.md`'s Phase 2 lands first,
  and this plan's `order_key` statements are written in its terms. Then the MFT plan's step 1 (links, volumes,
  volume-relative paths, a folder row per directory; decided the same day, §1.3), then this plan's Phase 2.

**Accepted deviations (Q-D).**

- **D6, cursor subset:** no failure row for a file deleted mid-pass. A file modified mid-pass waits for the next pass.
- **Scan:**
  - partial recording on a relist failure, or a stop inside a huge folder;
  - out of space is typed;
  - **(J-a)** A hard-linked or held-open media file keeps the values last recorded when its directory entry in the library
    either (i) was already stale at its root's last full walk (changed through a link that no walk of the root lists, or
    written while open, before that walk), or (ii) belongs to a file that denies FILE_READ_ATTRIBUTES to OpenFileById.
    This lasts until the entry is refreshed and its folder is next relisted (which then queues a verification walk), or
    until the next full walk.
  - **(J-b)** Writes that bypass the NTFS change journal are seen only when their folder is next relisted, or at the next
    full walk (Q-S5, 30 days by default): another OS's NTFS driver on any disk, offline edits, chkdsk /f repairs and
    self-healing, an image restore that keeps the journal id and position. Detachable buses always walk unless opted in.
  - **(J-c)** An entry modified while a journal pass runs is recorded with the values read; the next pass corrects it.
  - **(J-d)** A folder with no journal record since the cursor, which would now fail to open or list for a non-access
    reason, is treated as readable as last listed until it is next dirty, re-probed, or walked.
  - **(J-e)** An ACE that names a logon-session SID on a library folder is re-evaluated only when the folder or its parent
    has a journal record, or at the next full walk.
  - **(J-f, kept only if the real-NTFS journal test shows that NTFS writes no record at a POSIX unlink before the last
    close)** A file POSIX-deleted while another process holds it open stays present until that handle closes.
  - **(J-g, 2026-12-02)** After an MFT read, a file whose directory entry was stale at the read is recorded with its
    file record's values, and the first relist of its folder (a journal pass or a walk) records the listing's stale
    copy instead: its values change once, so its `content_gen` goes up and it is imported again. A file with several
    links keeps the record's values while any link holds them (the per-link rule takes the greatest mtime). Measured
    2026-12-02 over every entry: 6 of 1.84M file entries on D: (data), 526 of 4.56M on C: (system; installers, `git`
    and backup tools leave entries stale for days), not counting NTFS's own files and changes made during the read.
- **Rebuild:** (a) to (j), in 2.2.
- **Upgrade:** ordering of ungated passes; the status line shows progress; a zone restart (non-Windows only).
- **Thumbnails:** `TotalsFixed` after open; a dropped PutOne under a stall; cache-full memo: a source that changed on disk
  without a catalog or cache change is not re-tried until the next such change; the kept height is never evicted for a
  put that cannot fit (4.5); a restored backup whose clock has already passed the cache's checkpoint is not detected
  (4.6).
- **Duplicates filter:** a missing member's status flip is not stamped (6.5).
- **Duplicates views** reflect a status flip when its trigger commits.
- **GUI edits** are optimistic, and revert on failure.
- **Write-back:** offline parking cadence; PROBE_WAIT; a job whose file is missing waits for it instead of being
  dropped (4.3); rotation's peak memory is one file's input, output and codec state (4.3).
- ~~D34's as-of counts during a removal; the removal stamp order; `file_by_path` ties; the borders CLI deviations; the
  thumbnail steal and once-per-lap retry; the PDQ as-of note; concurrent CLI imports; legacy re-pairing.~~ Moot: the
  designs they qualified were replaced or removed.

**Open questions.** The recommended option applies unless the user says otherwise.

1. **Q-R1. Rebuild indexes.** (a) Regenerate every index from the rows, as today; this heals a corrupt index
   (recommended). (b) Copy unchanged tables' indexes through xfer: about 2× faster, but carries corruption over.
2. **Q-W1.** WAL_CEILING of 512 MiB (recommended), or larger.
3. **Q-W2.** PROBE_WAIT of 5 s (recommended), or longer.
4. **Q-S2. `unpaired_with_data` count.** (a) O(that root's unpaired rows), through `files_unpaired` (recommended). (b) A
   per-root counter, with triggers on every child table.
5. **Q-S3. Detachable volumes.** (a) Volumes whose bus type, hotplug or removable flags mark them detachable always walk,
   unless listed in `gallery.json` `journal.trust_detachable` (recommended). (b) Trust the journal on them by default.
6. **Q-S4. Cost crossover.** (a) When the estimated pass cost exceeds 0.8 × the walk's estimate, walk; results are
   identical (recommended). (b) Always use the journal when the ladder passes.
7. **Q-S5. Verification walks.** (a) A full walk per root every `journal.verify_days` (default 30, 0 = never), also queued
   at once by an unexplained difference in a relisted folder (recommended). (b) Never.
8. **Q-S7. Journal watch in the app.** (a) Watch each capable volume, and queue a Scans request 5 s after a relevant
   record; the watch never writes and releases the volume on lock or removal (recommended). (b) No watch.
9. **Q-G2.** Front-coded order keys for HDDs: not adopted (recommended). SQLite index pages cannot front-code.
10. **Q-G3.** Live mode ("N+", scrollbar off): not needed, since ProvisionalGeometry covers it (recommended: no).
11. **Q-G4.** Persist the current grid run across restarts (recommended: yes, as 7.5 has it).
12. **Q-SC1.** Where the weekly 10M and occasional 100M scale runs go: a self-hosted runner (recommended), or a local
    disk. Re-check the free space before choosing; a 1B library does not fit on D:.

## 8. Verification

**Harness:** `crates/scale/tests/scale.rs`, `#[ignore]`, `--test-threads=1`, driven through `pg_driver::Headless`.

- Catalogs at N and 10N come from a child `pg-scale synth`, cached by schema hash: smoke 100k and 1M, full 1M and 10M,
  manual 10M and 100M. They span two drives, so two lanes run at once.
- A counting global allocator (`crates/testkit/src/alloc.rs`); `pg-catalog/instrumented` (steps, authorizer,
  read-transaction spans); `peak_private_bytes` for the process.
- Samplers every 50 ms: the temp dir; `<catalog>.scratch/*` per owner; the PDQ store; grid runs; the WAL, with the WAL
  hook's frame high-water and WAL bytes per row.
- Journal rows run on the fake volume over synthesized catalogs. The real-NTFS and VHD suites are in `just test` and
  `just usn-vhd`.

**Assertion classes** (between N and 10N):

- **RAM:** Rust peak Δ ≤ max(4 MiB, 5%); the SQLite heap highwater flat; the process peak flat. No absolute ceiling: the
  measured peak is recorded beside the §2 estimate.
- **STEPS-N:** VM steps ratio ≤ 15 (O(n) passes).
- **STEPS-Δ:** O(changes).
- **STEPS-1:** flat (O(1), O(show), O(window), O(page)).
- **DISK:** the named sampler ≤ the stated bound.
- **WAL:** per-commit frames ≤ F + 64·P; live WAL ≤ ceiling + batch.
- **RTX:** max read transaction ≤ 2 s.

**Matrix: every §2 row has a scenario and an assertion.**

- **Scan walk.** First scan of one N-file folder, of N subfolders, of a balanced tree; a no-change rescan; a 10N-subfolder
  folder; validate and relist injection; a stop inside a listing; a first walk with mirror upkeep. RAM; STEPS-N; WAL;
  DISK (frames ≤ 20 B × N + one block; temp seen and identity sets; folder rows and `folder_journal` per directory).
- **Journal rescan.** A no-change pass at N and 10N; 10^4 and 10^6 records over N and 10N catalogs; a renamed folder of
  N/100 and of 0.5·N files; an R-A re-probe; a multi-root shared read; a stop in R and W, then the rerun. RAM; STEPS-1 for
  a no-change pass while the recurring sets are fixed; STEPS-Δ otherwise; WAL; RTX; DISK; equal to `--walk`.
- **Scan identity pairing.** Two roots; two drives with mirrored layouts; a drive root; save-overs; rebinds; ambiguous;
  moved; deleted; a renumbered volume; a stop between pages, then resume. RAM; STEPS (rows visited ≤ the scan's seen
  rows); 0 write transactions when nothing pairs; resume equals uninterrupted.
- **mark_missing and removal.** Remove an N-file single-folder root, with a same-named root on a second drive; delete N
  in one folder, then rescan; warm and cold timing; a scan request on another drive during a removal. RAM; WAL; STEPS-1
  per page; the other drive's lane runs on; time per row recorded (R8).
- **Work lists.** Import with a stub analyzer, hashes, placeholders and borders after the borders mark is changed; a
  stop at every fetch. RAM; examined ≤ n + stops × 4096; done == total.
- **Version marks.** Set the catalog's stored import, borders, zone, pairing and key marks to another build's at N and
  10N (the constants stay 1 before the first release, `crates/model/src/versions.rs`), stopped at every batch; a reader
  during Pass A. Preparation STEPS-1; Pass A no index writes; RTX; exact reads equal the oracle.
- **Status and writer counts.** `pg-driver status`; a writer drain of 10^5. STEPS-1.
- **Write-back queue.** Q failed rows; 10^5 parked on an absent root. `next_ready` STEPS-1; at most one probe per 30 s.
- **PDQ.** Scenarios and assertions from the 5.0 design round; at least: a fixed 10k new pictures against N and 10N stores,
  a lone picture, planted clusters, the cap crossed (more than 2^28 pictures at manual size). RAM flat in N.
- **Duplicates filter.** A k-member, mostly-missing run. Filter cost flat in k.
- **Thumbnail pass.** A first pass, stopped every page; an eviction reset; 1% persistent failures; an offline volume
  holding 20%; cache-full × 20 (memo); a mass seq bump; two heights. STEPS-Δ or STEPS-1 per round; RAM; DISK.
- **Thumbnail cache upkeep.** Heal due at E and 10E; evict at the cap with the kept height dominating. Open STEPS-1; RTX;
  evict steps per victim flat.
- **Grid.** Name and sorted builds; deltas of 1k and 3M; window scroll at 2^31 + 2^20 + 7 (periodic); a Duplicates-filtered
  refresh; the top-K preview. RAM (client ≤ 11 MiB + window bound; build transient flat); STEPS-Δ for refresh; DISK runs;
  RTX.
- **Name filter.** Needles of 1, 2 and 5 characters, rare and common. STEPS ∝ candidates; scan fallback at scope/8.
- **Range-filter indexes.** Opt in size and taken at N and 10N; build under concurrent writes; a taken step; a selective
  and an unselective range; opt-out. Results equal the scan; STEPS ∝ candidates; DISK ≤ 30 B per row per column;
  `set_rating` ≤ 150 ms during the build.
- **Folder tree.** Build plus slot scroll at 3e9 rows. RAM ≤ 4 MiB + slots; merged counts exact.
- **Facets.** With concurrent writes. RAM ≤ 70 MiB; DISK log.
- **Crops.** A crop list of N. RAM ≤ 2 MiB.
- **Folder picker.** 3×10^6 synthetic names. RAM ≤ 20 MiB; order equals the oracle.
- **Qt/QML edge.** `huge-list` and `huge-keys` assert dumps; window laws. Exact strings; slots ≤ S.
- **Catalog rebuild.** A forced rebuild at N and 10N; kills at random points. RAM flat; DISK temp ≤ 2.2 × the largest
  index; no WAL; resume identical.
- **Post-freeze migration.** A synthetic RebuildTable(files) and Shadow. DISK ≤ start + batch + delta; `set_rating`
  ≤ 150 ms during Shadow.
- **Startup.** A normal open; an open needing a rebuild. Open STEPS-1; window after 300 ms; cancel ≤ 100 ms.
- **SQLite temp and WAL.** Every scenario. WAL; RTX; temp per owner.
- **Whole process.** All passes on two lanes in one process, including a journal pass and the watch. RAM (flat); the
  measured peak recorded beside the §2 estimate.

**Self-checks** (feature `self-check`): an injected O(n) Vec fails the Rust flatness check; a single-transaction 10N update
violates WAL; a 5 s reader violates RTX; an injected per-sub-walk-entry intent fails the journal DISK bound.

**Commands** (once, at the end):

```text
just build && just lint && just test   # unit, oracle, proptest, plan guards, qt-edge lint, golden ListView, journal oracle and faults
just lint-qml                          # qmlcachegen: no fallbacks
just plans                             # ledger: tags, plans, temps, fan-out, total order, read-tx census, allowlist
just shots                             # includes $Asserts (huge-list, huge-keys), failing on mismatch
just scale-smoke                       # 100k and 1M (also in Windows CI)
just scale                             # 1M and 10M, weekly
just usn-vhd                           # elevated: journal delete, recreate, wrap, rollback and clone; volume lock
just perf --update                     # the instruction-count gate (callgrind, Linux container)
just scale-dhat <pass> <size>
```

`just plans`, `just scale-smoke`, `just scale`, `just usn-vhd` and `just scale-dhat` are new (Phase 8).

**Oracles kept in-tree:**

- **Scan identity pairing:** `reference_pair`, `reference_mark_missing` and the reference walk.
- **Journal rescan:** `pg-driver run --passes scans --walk` at the same checkpoints (A and B catalogs; all-J, mixed and
  abandoned schedules), on the fake volume (with parent ambiguity) and on real NTFS.
- **Work lists:** the old `pending_*` SQL.
- **Upgrade:** today's `set_*_version` bodies, `owe_pairs_again`, `recompute_keys`, `mark_unheld_missing`.
- **Status:** `old_status`.
- **Write-back:** the old `NEXT_READY`.
- **Rebuild:** the `cfg(test)` `copy_tables`.
- **Thumbnails:** today's `pending::work` merge, and the old evict ORDER BY.
- **PDQ:** brute force, and today's in-RAM join.
- **Duplicates filter:** the EXISTS forms.
- **Grid:** `list_grid_reference` (today's `list_grid`).
- **Range-filter indexes:** the unindexed scan of the same query.
- **Tree:** today's `folder_tree`.
- **Facets:** the per-facet statements.
- **ListView:** the golden table, reproduced by a real ListView.

## 9. Dropped since 2026-11-07

Each was in the 2026-11-07 plan and is gone, with the reason:

- **The command line's work:** `borders --csv` and `--import-review` (4.8, R4, R7, Q-B1, Q-B2), `dups` and its waits,
  `status --wait`, `import --again` (3.6), `gallery journal`, the thumbnail steal (Q-T1), the CLI matrix variant. The
  command line was removed (2026-11-24).
- **Every memory cap:** the Budget shares (D14), the W reservation, role caches as a budget, `hard_limit`, `run_in_job`,
  the ABS assertion, Q5 and Q-M1. User decision, 2026-11-25.
- **The one coordinated BASELINE edit and freeze** (D1): the baseline is edited in place until the first release.
- **Anchors and `unpaired_anchor`** (D9, the `files_unpaired_*` indexes, the anchor lints): `path_key` is drive-exact, and
  scan pairing reads the scan's own seen set.
- **`file_seen`, `scans.floor` and the sentinel scan** (D38): the per-scan seen set replaced them.
- **The reader mask for pending removals** (D34, its status corrections, as-of counts and deviations): removal hides files
  by `missing` writes while its lanes are parked.
- **`work_leases`, the counter heartbeat, the fence token and the lease helper** (D16, 1.9, R9): leases stay as scan leases.
- **The PDQ session clock** (`pdq_batch`, `pend_batch`, `formed`, plane P, the legacy re-pair, Q-P3): the owed queue.
- **The 2026-11-07 tier-1 layout and its figures** (5.2-5.10, R-PDQ1 to R-PDQ5, Q-P1, Q-P2): to be re-derived (5.0).
- **The thumbnail laps, `todo`, `lost`, walk cursor, compaction and lease** (D35, 4.4-4.6 as designed, R-TH3, R-TH4,
  Q-T2, Q-T3, Q-T5, Q-T6): the checkpoints.
- **ConcurrentReader and the segment stack** (1.6): the adaptive readers, and the borders CSV.
- **The outbox table** (3.5 as designed): an in-process temp spill.
- **`pair_ambiguous`, `scan_skipped` and `scan_cleanup` tables:** today's `ambiguous` set (spilled when large) and
  `folder_failures`.
- **The `dups` groups report** (6.4): the command line. The rest of duplicate groups (6.1-6.3, 6.6-6.8) is deferred until M3 is planned (Q-N2).

## Critical files for implementation

- `crates/catalog/src/baseline.sql`
- `crates/catalog/src/core.rs`, `schema.rs`, `rebuild.rs`, `lifecycle.rs`, `work.rs`, `roots.rs`, `pair.rs`, `removal.rs`
- `crates/jobs/src/pipeline.rs`
- `crates/scan/src/lib.rs` and `journal.rs` (new)
- `crates/platform/src/usn.rs` (new)
- `crates/thumbs/src/pending.rs`, `crates/thumbcache/src/writer.rs`
- `crates/import/src/pairs.rs`, `crates/dedup/src/join.rs`
- `crates/client/src/grid.rs`, `crates/catalog/src/browse/read/grid.rs`
- `crates/library/src/lane.rs`, `coordinator.rs`
