# Import tracing: audit and plan

> Record: content as of commit `a0b17b53`, 2026-12-07.
> Later edits (through 856bea70, 2026-12-10) added the Status table's notes, §1's measurements and F18-F22; the audit references (§2-§4) still match `a0b17b53`.
>
> The audit read the working tree at that commit, with the uncommitted mount-table changes in `crates/platform/src/mounts*` present.

This plan makes every step and sub-step of every phase of an import traceable from the run log: what each thread is
doing now, how long each step took, whether it burned CPU or waited and on what, how many items flowed through each
stage, and which file or folder a slow step was on. It was prompted by an import run on E: (the volume has about 97.6M files, `NTFS_MFT_SCAN_PLAN.md`) whose
scan showed minute-long stalls that the log could not explain (§1).

The findings come from five read-only audits of the code (scan family; import pipeline, hashes and pairing; image passes
and removal; orchestration and the rest of the process; the logging framework itself), merged here. Nothing was built or
run for them. A claim marked *(inferred)* was reasoned from the code, not read directly; everything else names the code
it was read from. Paths are under `crates/` unless they start with `docs/` or `tools/`.

## Status

The table is the status record for this plan. The states are **Not started**, **Written** (code in; it compiles and
passes `just lint`, but its tests have not run), **Built** (code in, covered by a test or run named in Evidence),
**Blocked** (Next names the prerequisite), **Deferred** and **Moot**. Decision ids are this plan's Q-numbers (§5). The
decisions in §5 are made (2026-12-07); the API every task builds on is §7.

Every task was written at once and validated together (2026-12-08; F18-F22 came later, in 856bea70 on 2026-12-10, and are not in that validation). On Windows, `just test --no-fail-fast` passes (139
test binaries, no failure) and so does the whole of `just lint` (rustfmt, every clippy variant, rustdoc, machete, ruff,
markdownlint, `tools/boundaries.py`, `check_doc_refs.py`). The Linux check has not run: it is every row's remaining Next
unless the row names more. 2026-12-18: that was too strong. `check-linux` was green at `40f88a10`; two failing steps were fixed and green at `4d05bf28`; other steps passed at `2327c1b3`. There is no full run at HEAD. The owed rerun covers the scan, log and platform tests, not span.

What the validation found and fixed, beyond compile and lint fixes:

- **D-6's marks were `meta` rows** (`placeholders_checked:<serial>`). `meta`'s keys are the schema's, so a catalog a
  placeholders pass had marked was refused as drifted on its next open (the driver tests hung on it). The marks are now
  the table `placeholder_marks` (by volume id; not carried by a rebuild, which costs one full walk). The table was first
  added to the baseline in place, which made every existing catalog drift and be rebuilt (D-11); it is now the
  migration to version 2.
- **The catalog's WAL hook was never installed** (already so before this plan). `PRAGMA wal_autocheckpoint` is itself a
  WAL callback, and the settings ran it after `install_progress`, removing the hook: `wal_high_water` and the new
  `wal_lag_frames` read 0 for every catalog. The other way round, the hook replaces SQLite's automatic checkpoint, so the
  thumbnail cache (which relies on it) has never checkpointed until its last connection closed. The hook now runs the
  automatic checkpoint itself, at a per-file threshold (`pg_dbfile::set_wal_autocheckpoint`: SQLite's 1,000 frames by
  default, 0 for the catalog), and the pragma is gone from the catalog's settings.
- **D-3's fix defeated the backoff**: an overdue probe stops being `running`, and a root that had never answered was then
  probed again at once, so a hung drive would take a new blocked thread at every deadline. `Probe::wanted` now honours
  a pending retry (only a changed mount table asks early).
- **Waits are measured, not sampled** (F2): each pulse sums its waits from their marks, and the layer takes the
  difference across an entry. The 2 ms test sampler (`with_wait_sampling`) is gone.
- **Coverage tests judged other tests' spans**: a capture holds every thread's records. `pg_testkit::own_records` keeps
  the span trees begun on the calling test's thread, and `assert_coverage` uses it. The scan's coverage tree grew to
  21,600 files (a 4,600-file walk was mostly fixed setup), and the D-1 test no longer depends on thread scheduling.

| ID | Task | State | Evidence | Next |
|---|---|---|---|---|
| **Framework (§2)** | | | | |
| F1 | Per-thread open-step stack; `Timer` pushes and pops; snapshots list open steps with age and items | Built | `span/src/steps.rs` and its tests | — |
| F2 | Watchdog credits each thread's wall and CPU to its innermost open step; live `unaccounted` per span and thread | Built | `log/src/pipeline/watch.rs`; exact waits (`Pulse::waited_ms`, `pulse::tests::the_wait_clock_adds_each_outermost_wait_once`) | — |
| F3 | Snapshot restructure (threads once, interval deltas over the real `dt`, defaults dropped) and a record schema version | Built | `schema: 2`; the readers take 1 and 2; pg-log's tests | — |
| F4 | Overshoot handling: no reset on a short starve, deltas over the real `dt`, the tick's own time recorded | Built | `suspend` vs `starve` in `watch.rs`, with tests | — |
| F5 | Cheap hot path: per-thread sharded tally cells, scope resolved once, live atomic `items` on spans | Built | `span/src/tally.rs`, `span/src/live.rs`, with tests; measured 2026-12-08 on a rescan of a 172,118-file folder (2,000 stack samples of the walk's thread, 2 ms apart): pg_span, pg_log, `tracing`, the statement profile and the progress handler together are 9.8% of the relist's samples, about 2.4 µs of its 24 µs per entry. The profile hook is the largest part (8.3% with the pg_span tallies it feeds; 1.6% is rusqlite's UTF-8 check of each statement's text at its end, which `StmtRef::sql` always makes) | — |
| F6 | Own vs rolled tallies split; `timed` flag on tallies; `log summary` same-name check for tallies; `self_ms` redefined; LOGGING.md fixed | Built | `log/src/pipeline/layer.rs`, `summary.rs`; LOGGING.md | — |
| F7 | Exclusive vs nested step classes; test capture through the real file layer with tallies; per-pass coverage harness | Built | `testkit/src/capture.rs` (`own_records`); `library/tests/pass_coverage.rs`, `crop.rs`, `borders.rs`; the scan's and thumbs' coverage tests | pg-testkit now depends on pg-log, so the attribution test moved to `library/tests/attribution.rs` |
| F8 | Unit outlier records (`Timer::unit`, per-class thresholds, step breakdown, `Kind::Unit`) | Built | `span/src/unit_scope.rs`, `span/src/breakdown.rs`; `a_slow_unit_reports_its_steps_and_a_fast_one_runs_no_label` | — |
| F9 | Record writer off the emitting threads (bounded queue, one serialisation, buffered writes, no sleeps on emitters) | Built | `log/src/pipeline/file.rs`, with tests | A process that exits without `shutdown` loses its queued records (the panic path stays synchronous) |
| F10 | OS data: per-thread CPU, wait time, wait reason and context switches in one call per tick; precise thread CPU for per-folder and per-batch steps; Linux equivalents | Built | `platform/src/process.rs`, with tests (Windows) | The Linux check |
| F11 | SQL visibility: per-statement profile tallies; gate wait split from busy wait; checkpoint results; holder with span and age | Built | `dbfile/src/profile.rs`, `holder.rs`; `catalog/src/transaction.rs`; the WAL hook fix (`the_hook_runs_the_automatic_checkpoint_at_the_files_threshold`, `a_passive_checkpoint_returns_its_row_and_the_lag_follows_it`) | — |
| F12 | Binary per-file trace stream (`<run>.trace`) | Built | `span/src/trace.rs`; `log/src/pipeline/trace.rs`; the round-trip test | — |
| F13 | Correlation id (`unit`) on events, outlier records and the trace stream | Built | `span/src/unit.rs`, `span/src/unit_scope.rs`; `log trace --unit` link-following test | — |
| F14 | Readers: `log steps`, `log units`, streaming `summary` and `open` | Built | `log/src/pipeline/reports.rs`; `driver/src/main.rs`, with tests | — |
| F15 | Stack sampler (`<run>.stacks`, `pg-driver sample`, watchdog-triggered) and the cdb recipe in LOGGING.md | Built | `platform/src/sampler*` (in-process and cross-process tests, Windows); `log/src/pipeline/stacks.rs` | Frames are `module+offset`, symbolised offline. `pg-driver sample` can't attach to another process on Linux. Linux stacks need frame pointers: CI's Linux job and the container pass `-C force-frame-pointers=yes` in `RUSTFLAGS` (`test_the_container_and_the_linux_job_build_with_the_same_rustflags`; `a_linux_sample_climbs_a_whole_chain_of_calls`, not yet run: the Linux check) |
| F16 | Flow counters with a balance check at span close | Built | `Scope::balances()`; the `flow imbalance` warning; `the_walks_flows_balance` and the passes' flow tests | — |
| F17 | Unspanned accounting (threads with no span), busy cadence from the first busy tick, UI heartbeat | Built | `watch.rs` tests; `desktop-shared/src/trace.rs` (`lateness` test); `Main.qml` | — |
| F18 | `scan.ahead_dropped` each window, and on a walk that ends in error | Built 2026-12-09 | The E: import of 2026-12-09 (`FAST_FIRST_IMPORT_PLAN.md` M6) had it only at the walk's end (93,991). A shared count in `Pool`, read without the lock and published by `Walker::publish`; `finish` publishes the exact count, and a guard (`DropsAtExit`) on the error path; test `the_look_aheads_drops_are_published_while_the_walk_runs` | — |
| F19 | Workers' listings and the look-ahead's events in the trace stream | Built 2026-12-09 | The E: trace had steps from the walk's thread alone. Unit `Unit::Listing` (`listing:<id>`, a hash of the folder's key, `pool::listing_unit`); each worker listing runs in a `scan.worker_folder` unit; events `scan.ahead_offer`, `scan.ahead_drop`, `scan.ahead_need` (how the walk found the folder), linked to `Folder(ordinal)`; `log trace --summary` shows threads with steps and a look-ahead section (needs by class, waits split into first listings and listings after a drop). Tests `a_walk_with_workers_traces_their_listings_from_their_threads`, the trace reader's round trips | — |
| F20 | A worker's idle reason says what it waits for | Built 2026-12-09 | `claim` said "look-ahead full" with nothing offered, and through a 230 s pause. `pool::idle_reason`: nothing offered, then walk paused, then look-ahead full; the walk's checkpoint wakes the workers when it sees a pause; test `a_workers_wait_names_nothing_offered_then_the_pause_then_the_full_look_ahead` | — |
| F21 | A pause is kept out of the open unit's time | Built 2026-12-09 | `log units` blamed a folder for 233.7 s, 232.7 of them paused. `pg_span::unit_paused`; the slow record carries `paused_ms`, `log units` shows it apart; tests `a_pause_inside_a_unit_is_kept_out_of_its_time`, `the_units_report_names_a_units_pauses_apart` | — |
| F22 | Slow folders named from 1 s | Built 2026-12-09 | 14 folders of 3–5 s had no name in the E: log. `SLOW_FOLDER_MS` 5,000 → 1,000 (F8's per-class threshold); at most one record per second of walk work | — |
| **Coverage per phase (§3)** | | | | |
| C1 | Startup, coordinator, drive probes, lane plan, lane waits and triggers, mount watch | Built | `library/src/coordinator.rs`, `lane.rs`, `lanes.rs`; `platform/src/mounts/threads.rs` thread hooks; pg-library's tests | — |
| C2 | Scan walk: relist, claims, spill, workers, setup and teardown, `write_batch` breakdown, counts, pacing | Built | `scan/src/walk.rs`, `run.rs`; `catalog/src/writers.rs`; `the_walks_exclusive_steps_cover_its_time` (90%); the relist measured (§1): the probe was compiled again for every file, fixed by the planner stability guarantee (`a_cached_statement_is_not_compiled_again_for_its_bound_values`), and recompiles are now counted per statement (`sql.reprepare:` flows, `a_recompile_is_handed_over_once_with_its_statement`); `pg-driver sample` samples all threads in rounds (`rounds_sample_each_thread_once_per_round`). A scan now shows each statement compiled again at most once, after its setup's temporary tables (a schema change) | — |
| C3 | Rebind and missing marks | Built | `catalog/src/pair.rs` (`rebind.*`), `seen.rs` | — |
| C4 | Shared pipeline: feed under the dispenser lock, live windows for every pass, clean stage clocks, failures | Built | `jobs/src/pipeline.rs`, `gate.rs`, `governor.rs`, `source.rs`; `pulse_coverage.rs` | — |
| C5 | Import pass | Built | `import/src/lib.rs` (`import.run`); `pass_coverage.rs` | — |
| C6 | Hashes pass (owed-set build and sort) | Built | `import/src/hashes.rs` (`hashes.run`); `pass_coverage.rs` | — |
| C7 | Pairing pass (load, store build, join, writes) | Built | `import/src/pairs.rs`; `dedup/src/join.rs`; `pass_coverage.rs` | — |
| C8 | Borders pass | Built | `borders/src/lib.rs`; `analysis` (`borders.meta`, `decode`, `detect`); `library/tests/borders.rs` coverage | — |
| C9 | Thumbnails pass and the thumbnail cache | Built | `thumbs/src/lib.rs` coverage test; `thumbcache/src/lib.rs`, `writer.rs` | — |
| C10 | Placeholders pass | Built | `thumbs/src/placeholders.rs`; `catalog/src/cursors.rs` | — |
| C11 | Crop and cut | Built | `crop/src/lib.rs`; `a_cut_is_covered_by_its_steps_and_its_flows_balance` | — |
| C12 | Removal | Built | `library/src/removals.rs`; `catalog/src/removal.rs`; the removal tests | — |
| C13 | App threads and the UI thread during an import | Built | `app/src/*`; `writeback` probe and folder-check threads; `desktop-*`; the driver's headless tests. Offscreen release run, 2026-12-08, on a scratch home with a 172,118-file folder (123 s): every thread is named and in its span, the UI records (`ui.refresh`, `ui.dispatch_slow`, `ui.lag_ms`) are there, and the verdict is `ended-cleanly`. The fault: the resident threads started during the open (the mounts, inbox, thumbnail cache and library services) adopt the open's step span they start in, so `app.open`, its steps and `library.start` stay open for the whole run (123 s each in the summary), and a step span whose resident thread waits for work for 120 s gets the `stalled (all idle)` warning (`app.mounts` at 120.6 s). Fixed: every `pg_jobs::Service` runs in a root span its caller declares with `pg_span::resident!` (`service.<name>`, `thumbcache.writer`), which the watchdog neither calls all-idle nor counts for the snapshot cadence (`watch.rs` tests). A second run (170 s) has `app.open` at 43 ms, `library.start` at 16 ms, `coord.route` at 8 ms, the lane's work under `service.lane`, and no stall warning with the mounts, coordinator and crop services idle for 153 s | — |
| C14 | A `<pass>.config` event per pass and a `library.config` event per job start | Built | `library/src/runner.rs`, and each pass crate (e.g. `import/src/lib.rs`) | — |
| C15 | Naming: one span per pass name, the `<area>.<step>` rule, thread names, connection roles | Built | LOGGING.md name list; `tools/crate-layers.txt`; `pulse_coverage.rs` reads `scan.root` | — |
| **Defects found by the audit (§4)** | | | | |
| D-1 | Spilled scan frames are never offered to the workers again | Built | The walk offers frames again as it reloads them from the spill (`scan/src/frames.rs`); `folders_back_from_the_spill_are_listed_by_the_workers` | — |
| D-2 | The hashes owed-set build runs inside one claim, under the dispenser lock | Built | A `pipeline-feed` thread builds the set outside the lock (`jobs/src/pipeline.rs`) | — |
| D-3 | A hung drive probe keeps every root collapsed into one lane for good | Built | `library/src/coordinator.rs`: an overdue probe is a broken answer, with backoff kept (`Probe::wanted`); `a_scan_held_by_a_hung_probe_is_routed_at_its_deadline_and_backed_off` | — |
| D-4 | `keys_first` sleeps in an unbounded 100 ms loop while another instance holds the lease | Built | `library/src/coordinator.rs` | — |
| D-5 | Connection roles are wrong (pool opens as `keeper`; hide, del, crop and the cut checker as `coordinator`) | Built | `Role::Pool`, `Role::Crop`; `app/src/catalogs.rs`; writeback opens as `Pool`; `Role::Removal` is used now, and `Role::Names` is still unused (reserved for a names.sqlite feeder; mount records go through `Pool`) | — |
| D-6 | The placeholder feed walks every present file on a volume even when nothing is owed | Built | `PlaceholderMark` and the `placeholder_marks` table (`catalog/src/cursors.rs`; the migration to version 2, `catalog/src/migrations/v2_placeholder_marks.sql`); `a_marked_volume_reads_only_its_changes` | — |
| D-7 | Unbounded `Vec`s: `sweep_orphans`, `removal_files_of`, `adopt_hidden_folders` | Built | `library/src/removals.rs` (`SWEEP_CHUNK`); `catalog/src/removal.rs` | — |
| D-8 | Scan workers never break a listing when the walk stops | Built | `scan/src/walk.rs`; `a_stopped_walks_workers_break_their_listings` | — |
| D-9 | `prune_files_log` counts with `count(*)` | Built | `catalog/src/lifecycle.rs` | — |
| D-10 | A rebuild's keys step scans every link once per folder | Built | The folders are made before any table that names one is copied, and each link is written once with its final merged folder (`catalog/src/rebuild/folders.rs`; BOUNDED_MEMORY_PLAN 2.2.11, 2.2.12); `the_folders_are_made_before_any_row_that_names_one_is_copied`, `folders_that_are_one_place_are_merged_and_what_named_them_names_the_kept_one`, `every_column_that_names_a_folder_is_listed` | — |
| D-11 | A new table in the baseline makes every existing catalog drift and be rebuilt | Built | The baseline is frozen; the change is the migration to version 2 (`catalog/src/schema.rs` `MIGRATIONS`). A rebuild under way that the build would not start is given up and the old file migrated (`Run::give_up_if_unowed`); `a_rebuild_this_build_would_not_start_is_given_up_and_the_catalog_migrated`, `a_give_up_stopped_at_any_point_ends_with_the_old_file_back` | — |

## 1. The run that prompted this

Run file `D:\PhotoGallery\home\logs\20261208-002538-871-16304.log` (stopped by the user after about 53 minutes, still in the
scan of `E:\`).

- The walk recorded 14.0M files. In most 30 s windows after about 550 s, no folder was listed and no entry consumed, yet
  100k–150k rows were written; writes took about 4 s of each window and the lane thread used one full core. The
  remaining ~26 s per window were in `Walker::relist` (`scan/src/walk.rs:1139`), the path for folders over
  `INLINE_ENTRIES` = 16,384 (`walk.rs:82`), which has no tally. The folders were `Wallhaven` (about 6 minutes),
  `Waifudaily` and nearly every `Tumblr\<blog>`; `Tumblr\ghostmafia` has 427,399 entries, which `ls` lists in 1.0 s.
- How the relist's time splits (measured 2026-12-08 on a scratch home, the 172,118-file `datasets\pinterest\Photos`
  folder): the probe took 85% of a rescan's relist (24.4 s of 28.6 s), the claim 11%, the listing 2%. Only 3.4 s of
  the probe was its query; stack samples put two thirds of the walk's thread in `sqlite3Reprepare`. The probe's
  subqueries (`WHERE file_id = ? ORDER BY missing` over `links_file`) tie their plan to the bound value, and rusqlite's
  statement cache clears the bindings after each use, which expires such a statement, so every file compiled the probe
  again. Every connection now runs with SQLite's planner stability guarantee (`pg_dbfile::install_progress`): the
  rescan's relist takes 4.2 s and the first scan's 2.7 s (from 18.2 s). That was measured before 856bea70: a walk that began on an empty catalog now skips the relist's probe (`crates/catalog/src/seen.rs:65`), so the first-scan figure no longer describes that path. The E: run's relist rate (100k–150k rows per
  30 s) matches the slow rate measured here. After the fix, the relist's thread (2,000 samples of a rescan) spends about
  15% in the WAL's shared-memory locks, which each probe takes and releases (one read transaction per file), and about
  15% reading pages through the OS cache.
- The log could not say any of that directly: the relist has no timer; `scan.walk`'s `items` and `unaccounted_ms` are
  written only at close (its rate showed 0 for the whole run); `scan.consume` (3.9M) and `scan.write_batch` (14.0M) do
  not reconcile; pacing is never logged; an 11 s gap at startup has no record at all (§3.1).
- Corrections to the first reading of the log: in the normal-folder windows the ~22 s per window was the walk listing
  folders itself (`scan.list_here`), not waiting on workers; the scan batch is `BATCH` = 10,000 (`scan/src/pace.rs:10`);
  `scan.walk`'s `self_ms` and `thread_ms` (15.9M ms against 3.19M ms of wall) include the four idle adopted workers.

## 2. Framework findings

From `span/src`, `log/src/pipeline`, `dbfile` (progress handler), `catalog/src/transaction.rs` and
`platform/src/process.rs`, measured against the run file.

### 2.1 Primitives

| Primitive | Cost per call | Meaning | Blind spots |
|---|---|---|---|
| `tick` / `sql_tick` (`pulse.rs:181-196`) | thread-local, relaxed load and store (~2 ns, inferred) | movement only | not where, not how much |
| `note` (`pulse.rs:200-204`) | mutex, a `String` allocation and free; callers `format!` first | the thread's last free text | one string; no step, no age; shares a lock with the watchdog |
| `in_statement` (`pulse.rs:269-291`) | `Arc` clone, mutex and allocation, a clock read, the mutex again on drop | names a SQL statement and its start | about six call sites |
| `idle` / `paused` / `parked` (`pulse.rs:220-259`) | one atomic add and one subtract | marks a wait | no reason, no start time |
| `TallyData::add` (`tally.rs:77-86`) | 2–4 atomic read-modify-writes on one shared cache line | count, items, total, max across threads | wall time only; no identity of the max; no histogram; contended across workers |
| `TallyHandle::timer` (`tally.rs:177-183, 234-242`) | two `Instant::now`, then `add` | recorded only on drop | a step running for minutes is invisible until it ends |
| `tally_here` / `tally_timer` (`tally.rs:188-212`) | `Span::current()`, registry downcast, an ancestor walk with read locks, `Arc` clones and the `Scope` mutex (~0.3–1 µs, inferred) | credited to the nearest `tally_scope` above | with no scope above, the time is dropped |
| `Class { timed: false }` (`tally.rs:29-31`) | no clock unless a debug directive turns timing on (`clock.rs:10-24`) | counts always | shows 0 ms at the floor, with nothing saying timing was off |
| `rollup` (`layer.rs:644-664`) | `TABLE` mutex, an ancestor walk at each child's close | adds the child's tallies to every ancestor at close | nothing while the child is open; own and rolled merged in the end record |
| `pg_span!`, enter, exit, close (`layer.rs:465-694`) | global `TABLE` mutex per callback, frames mutex, record build, a write (tens of µs, inferred) | `dur_ms` creation to close; `self_ms` entered time minus same-thread children | `self_ms` includes adopted idle workers |
| `Counts::items` and the others (`span/src/lib.rs:75-95`) | `span.record`, visitor, `TABLE` mutex | sets an absolute value | too costly to call often, so emitters set it at close and live rates are 0 |
| `adopt` (`span/src/lib.rs:100-107`) | one clone and enter | the thread stays entered until it ends | idle workers inflate `thread_ms` and `self_ms` and repeat under every ancestor in snapshots |
| `gauge` (`gauge.rs:16-24`) | a reader function per snapshot | a global number | no deltas; not tied to a span |
| write-lock holder (`span/src/holder.rs`; `catalog/src/transaction.rs:33-40`) | mutex and `format!` per transaction | `held by pulse N since X ms` | set only after `BEGIN`; no span name; the thumbnail cache's lock is not recorded |

### 2.2 Misleading or lossy outputs

1. Tallies are recorded only on drop, and rollups only at a child's close (`tally.rs:234-242`, `layer.rs:644`).
2. A `tally_here` with no `tally_scope` above it is dropped (`tally.rs:188-191`). Lost today: the `catalog.tx.*` times
   of the coordinator, the hide, del, crop and upgrade jobs, the inbox writer, mount-records and window-writes.
3. `timed: false` tallies (`render.*`, the rebind's `query`/`write`/`clear`, `scan.volume_probe`) show 0 ms at the floor.
4. Rollups put the same totals on every ancestor and merge own with rolled (`layer.rs:635-641`); `log summary` adds
   tallies across nested spans without the same-name check it applies to wall time (`summary.rs:101-103` vs
   `114-122`). In the run, `catalog.tx.hold` (458,108 ms) appears identically on `phase.scan` and both `pass.scan` spans.
5. Several passes open the same span name twice, nested: `pass.scan` (`library/src/passes.rs:154`, `scan/src/run.rs:126`),
   `pass.import`, `pass.hashes`, `pass.pairing` (library and `pg_import`), `pass.borders` (`passes.rs:419`,
   `borders/src/lib.rs:161-168`).
6. `self_ms` and `thread_ms` include adopted idle threads (`layer.rs:597-605, 682`); LOGGING.md:67 and PROFILING.md
   describe them differently, both wrongly.
7. Overshoot (`log/src/pipeline/watch.rs:422-433`): a tick over 2× the interval clears the thread memo and baselines.
   `moved_ago_ms` then counts from the reset (1,351,440 ms for every idle thread in the run, the time since the
   overshoot at mono 1,650,660); the next snapshot shows 0 cores. A 2 s starve is treated like a suspend, and nothing
   records why the tick was slow (possible causes, inferred: the system-wide Toolhelp snapshot each tick, the
   synchronous record write on the watchdog thread, `TABLE` contention).
8. `cpu_cores`, `io_delta` and `cpu_delta_ms` are 1 s samples, not snapshot-interval values (`watch.rs:436-450, 506-509`);
   thread CPU is not read while the process is not busy (`log/src/pipeline/driver.rs:343-347`). `GetThreadTimes` steps
   are 15.625 ms (all 142 nonzero deltas in the run are multiples).
9. `top_threads` ranks by the 1 s delta but names come from the top 8 by cumulative CPU (`watch.rs:680-683`,
   `driver.rs:348-350`): 668 of 904 entries in the run have no name, 762 have 0 CPU.
10. A span's thread list is "least recently moved first, take 8" (`watch.rs:329-333, 707-708`): under more than 8 idle
    workers the busy threads are cut.
11. Snapshots: 113 of 332 records, 94.5% of the 1.35 MB file, median 11.85 KB; the 5-span chain repeats the same 5
    threads (1,435 B per span); thread objects are 67% of snapshot bytes. An estimate with threads listed once,
    defaults dropped and tally deltas: about 2.5 KB.
12. The record writer (`log/src/pipeline/file.rs:197-274`, `install.rs:256-265`, `record.rs:182-203`): every record
    takes the global `STATE` mutex, is serialised about three times and is one unbuffered `write_all`; a contended writer
    sleeps in 1 ms steps up to 50 ms on the emitting thread, then queues onto a 4,096-record ring that drops the oldest.
13. SQLite's progress handler ticks once per 100K VM steps with no statement identity (`dbfile/progress.rs:13-38`) and
    cannot see what LOGGING.md lists (`count(*)`, unfiltered `DELETE`, sorter merge, commit and WAL writes, checkpoints,
    the busy wait). `catalog.tx.wait` merges the in-process gate wait with SQLite busy retries
    (`transaction.rs:238-258`); `tx.hold` has no SQL/Rust split. `trace_v2` and statement status exist in the pinned
    rusqlite fork (`src/trace.rs:161`, `statement.rs:736`) but only as a dev-dependency feature
    (`catalog/Cargo.toml:37`).
14. I/O counts use `ReadTransferCount` and `WriteTransferCount` only (`platform/src/process.rs:242-245`); directory
    enumeration is likely in "other" transfers (inferred), so a listing-bound scan may not read as I/O-bound.
15. Readers: `log summary` reads only end records, all in memory (`summary.rs:55-57`), so a run that died shows nothing
    and memory grows with the file; `log open` reads 8 MiB and counts open spans from the tail (`read.rs:341-356`).
16. No coverage test is possible: the test capture does not read tallies (`scan/src/tests.rs:905-906`); the walk test
    only asserts `unaccounted >= 0` (`:914-915`).
17. Threads with no span appear only in `top_threads`; the busy cadence needs two consecutive ticks at 0.5 cores
    (`watch.rs:451-456`), otherwise snapshots come every 10 minutes.

### 2.3 What each capability needs

| Capability | Change |
|---|---|
| Open steps visible while running (F1) | A fixed-depth, lock-free step stack on `Pulse` (static name, start, `AtomicU64` items, unit id), single writer; `Timer::new` pushes and `Drop` pops; `watch.rs` `thread()` lists them. About three relaxed stores per timer. |
| CPU per step (F2, F10) | Cheap: the watchdog credits each thread's tick CPU to its innermost open step. Exact: `QueryThreadCycleTime` (Windows) or `CLOCK_THREAD_CPUTIME_ID` (Linux) at start and drop, for per-folder and per-batch classes only. |
| Live unaccounted (F2, F7) | Step classes are exclusive (partition a thread's time) or nested (inside another step); unaccounted = entered time − closed exclusive steps − elapsed open exclusive steps, per thread and span. |
| Interval deltas (F3) | Keep the previous snapshot's tallies per `(sid, name)`, thread CPU and process counters; emit deltas over the real `dt`. Bounded by live spans × classes. |
| Outlier records (F8) | `Timer::unit(id, \|\| label)`, per-class thresholds (absolute or k × running mean), a thread-local unit frame summing child steps, `Kind::Unit` record emitted only on an outlier. |
| Correlation id (F13) | `pg_span::unit(u64)` thread-local guard; the layer adds `unit` to events (`layer.rs:696-718`), outliers and the stream. |
| Per-file trace stream (F12) | Not through `tracing`: per-thread rings of fixed-width binary events (time delta, interned code, unit id, value), a drain thread writing `<run>.trace` in large writes. About 32 B per event (`TRACE_RECORD_BYTES`), 14M files × 5 events ≈ 2.2 GB raw (inferred). |
| Coverage test (F7) | Exclusive class kind plus a test capture routed through the real `FileLayer` (`layer.rs:801-805, 859` already use `set_submit`); assert exclusive steps cover ≥ X% of each thread's entered time per pass. |
| Flow reconciliation (F16) | Count-only flow counters (per-thread shards) and an end-record `flows` section with a declared balance checked at close. |

### 2.4 Performance budget

The run walked 14.75M entries in 3,187 s (~216 µs per entry), but the budget must assume the scan gets much faster (the
MFT scan plan; 1–5 µs per entry, inferred). At 1% overhead that is 10–50 ns per entry on the hot thread.

| Level | Allowed |
|---|---|
| Per entry | thread-local counter bumps (`tick`); one ring store when the stream is on (~10–20 ns, inferred); per-thread accumulated step times flushed every `CHECK_EVERY` |
| Per folder (~27K in the run) | clock reads, a thread CPU read, step push and pop, an outlier check (≤ 1–2 µs) |
| Per batch (~1.4K) | a record, gauges, a span |

Too costly per entry: `note`, `in_statement`, `tally_here`, shared `TallyData::add` from several threads, span create,
enter or exit, `span.record`, and any `tracing` event.

## 3. Coverage findings per phase

Checklist used by every audit: (1) every loop and sub-step timed so steps sum to wall; (2) a long step visible while it
runs; (3) CPU vs waiting; (4) waits by reason; (5) queue depths; (6) SQL statements and transactions; (7) I/O;
(8) count boundaries that reconcile; (9) configuration logged; (10) per-unit records and correlation ids; (11) error
classes; (12) gaps between steps; (13) thread naming, pulse registration and span adoption.

### 3.1 Startup, orchestration, mounts (C1, C13)

**The 11 s gap (inferred).** Between mono 1,561 and 12,531 ms nothing was written. Most likely the coordinator was
waiting for a slow drive probe of the second root (a spun-down HDD on `fs::metadata` in `library/src/lanes.rs:132`, or
the disk IOCTLs in `platform/src/drive.rs:313-323`). At the 5 s `PROBE_DEADLINE` (`coordinator.rs:51, 95-100`) the root
silently became Unknown and the plan stayed one lane, so lane 0's `VolumeSet::All` (one lane gives `All`,
`coordinator.rs:786-788`, `lanes.rs:71-73`) was not stopped. When the probe answered, the plan split: lane 1 was created
(`coordinator.rs:905`) and lane 0's set changed to `Only(...)`, which stops and wakes it (`:790-794`); both records share
mono 12,531. Nothing recorded it: the probe thread has no span and no pulse, `route` has no span, the coordinator reuses
its connection, lane 0 was in an idle-marked wait, and snapshots run only while a lane span is entered or the process is
busy. Less likely: the second volume entered the mount table only at ~12.5 s.

The `catalog.open role=keeper` spans on `tid N` threads (inferred): Qt's QThreadPool image-provider threads
(`desktop-search/cpp/providers.cpp:158-161`, 8 for thumbnails) fetching through `Catalogs::with_catalog`, which opens
with `Role::Keeper` (`app/src/catalogs.rs:75`); Qt threads have no Rust name, so records fall back to `tid N`
(`log/src/pipeline/record.rs:249-251`).

| file:line | What | Gaps | Proposed |
|---|---|---|---|
| `library/src/lane.rs:108-128` | lane idle between rounds; one wait for idle, the 5 s busy retry and the failure backoff | 1, 2, 4, 10 | `lane.wait` (`reason`, `deadline_ms`, `woke`, `woken_by`); a tag on every `Service::wake` / `Notifier::wake` (`jobs/src/service.rs:55, 123`) |
| `lane.rs:111` → `library/src/inner.rs:157-164` | `save_profiles` per idle; error dropped | 1, 7, 11 | `lane.profiles` (debug); warn on failure |
| `lane.rs:136` → `jobs/src/control.rs:578-593` | `begin_round` admission waits for a hold or park | 1, 2, 4, 10 | `lane.admit` (`reason`, `park_key`, `holds`, `waited_ms`) |
| `lane.rs:202-230` | `round` span | 8, 10 | add `n`, `trigger`, `again`, `scans` |
| `lane.rs:268` → `jobs/src/schedule.rs:25-40` | pass sequence; a pass left out by the mask leaves no trace; a second pass error is dropped (`:31`) | 10, 11 | debug "pass skipped by mask"; warn each pass error |
| `lane.rs:281-285` | `round.checkpoint` PASSIVE; result row discarded (`catalog/src/core.rs:65`) | 6 | record `busy`, `log_frames`, `ckpt_frames`, WAL bytes before and after |
| `lane.rs:188-198` | `round_failed` | 11 | add `class` |
| `coordinator.rs:1194-1216` | coordinator loop; route failure counted as a lane `RoundFailed` | 1, 2, 4, 8, 10, 11 | `coord.wait` (`reason`); warn with class on route failure |
| `coordinator.rs:585-723` | `route`, the whole planning step | 1, 2, 3, 5, 10 | `coord.route` (`trigger`, `roots`, `probes_started`, `unknown`, `unplugged`, `lanes_before`/`after`, `scans_routed`, `scans_held`, `next_due_ms`) |
| `coordinator.rs:605-627` | turned files: one `volumes_of` per file, stop and wake lanes | 6, 10 | `coord.turned` |
| `coordinator.rs:913-945` (thread `:925`) | `drive-probe`: `probe_place` (`lanes.rs:129-146`), metadata, mount folder (`:150-155`), `drives.of` IOCTLs | 1, 2, 3, 4, 7, 12, 13 | `drive.probe` (info) with `.metadata` and `.disks` children; `root` id, `place`, `broken`, `attempts`, `ms` |
| `coordinator.rs:95-100, 131-139` | probe deadline: superseded (`LANE_FORMATION_PLAN.md`, D-L2): probes have no deadline, and no record of one | 2, 10, 13 | none (the probe's `drive.probe` span carries its place and taken state) |
| `coordinator.rs:117-125` | backoff for a broken answer | 4, 8 | `retry_in_ms`, `attempts` on the probe span |
| `coordinator.rs:676-700, 731-798` | plan and `assign_lanes`; volume-set change stops a lane | 9, 10 | info `coord.plan` on change (lanes, roots, drive kind, volume sets, reason) |
| `coordinator.rs:240-272` | `stamp_lanes` stops a lane on a fingerprint change | 10 | info `coord.stamp_stop` |
| `coordinator.rs:703-716, 1131-1155` | refusal holds, `route_scans` | 5, 10 | counts on `coord.route`; gauge `coord.scans_unrouted` |
| `coordinator.rs:808-836, 1160-1182` | `lane-retire`: up to 10 s unmarked wait; a timed-out stop ignored | 1, 2, 4, 13 | `lane.retire` (`waited_ms`, `stopped`); warn when still running |
| `coordinator.rs:841-888` | `handed` (refused or failed walk) | 10 | info `coord.handed` |
| `coordinator.rs:965-987` → `control.rs:603-613` | `park_owners`: marked idle though blocked on other threads | 1, 2, 4, 13 | `lane.park` (`waited_ms`); parked mark |
| `coordinator.rs:1003-1126, 1280-1290` | crop-job | 1, 5 | `crop.job` (`kind`, files, outcome); gauge `crop.queue` |
| `coordinator.rs:1223-1256` | upgrade-job every 30 s; open failure swallowed (`.ok()` `:1233`) | 4, 11 | `upgrade.look` (debug); warn on open failure |
| `coordinator.rs:1266-1277` | `keys_first` at library start; unbounded 100 ms sleep loop when another instance holds the lease | 1, 2, 4, 13 | `upgrade.keys`; `upgrade.keys_wait` (parked, info every 30 s) |
| `coordinator.rs:1295-1321, 1373-1420, 1496-1515` | hide-job | 1, 2, 4, 6 | `removal.hide` (markers, folders, `waited_ms`) |
| `coordinator.rs:1530-1543` | `park_earlier_removals` can park every lane until the hide-job's first pass | 4, 10 | info `removal.startup_park` |
| `library/src/runner.rs:166-195` | `start_built`: pins, options, profiles, `share_cpu` | 9 | info `library.config` |
| `runner.rs:205, 243, 192-193, 260`; `app/src/retry_wake.rs` | request sources (`scan`, `wake`, listeners, `mounts_changed`) | 10 | debug events with `source` |
| `runner.rs:280-300` | `quiescent` opens a connection per call | 6 | reuse one connection |
| `control.rs:381-397, 561-569`; `coordinator.rs:421-429` | user pause, resume, holds | 4, 10 | info `job.pause`; debug `job.hold` |
| `app/src/mount_watch.rs:701-783` | first drive read on the main thread before the catalog opens (up to 5 s listing + 5 s identity) | 1, 2 | `mounts.read` inside `app.open` |
| `mount_watch.rs:466-543` | `mounts` worker loop | 1, 2, 4, 5, 10 | `mounts.read` (`reasons`, `keys`, `mounts`, `unready`, `refused`, `visible`, `ms`, `ticket`) |
| `mount_watch.rs:579-590` | `pace` 250 ms condvar wait, unmarked | 4, 13 | idle mark |
| `mount_watch.rs:425-437` | `publish` to listeners | 10 | info `mounts.publish` (what changed) |
| `mount_watch.rs:73-106` | hint sources | 5, 10 | debug `mounts.event` |
| `mount_watch.rs:207-226` | `Tickets::wait` (up to 15 s), unmarked | 4, 13 | `mounts.ticket_wait` (parked) |
| `mount_watch.rs:595-685` | mount-records: keeper-role opens, one `name_volume` write per mount | 1, 4, 6 | `mounts.records`, `mounts.name`; `Role::Names` |
| `platform/src/mounts/reader.rs:130-190` | `SystemReader::read` waits for identities; late ones become unready | 2, 4, 7 | info `mounts.unready` |
| `reader.rs:235-283` | `mounts-listing` thread, detached | 2, 12, 13 | `mounts.list` |
| `reader.rs:294-352`; `platform/src/mounts.rs:225-236` | `mounts-identify` threads (up to 32), detached | 2, 7, 12, 13 | `mounts.identify` (`key`, `outcome`, `ms`, `late`) |
| `reader.rs:404-413` | late answer | 10 | info `mounts.late` |
| `platform/src/mounts/source/windows_watch.rs:266-306` | platform mount-events helper; sleep unmarked (`:119-123`) | 1, 4, 12, 13 | idle mark; debug reconcile |
| `app/src/catalogs.rs:69-78`; `catalog/src/open.rs:72-123` | pool opens as `keeper`; jobs open as `coordinator`; `Role::Pool`, `Removal`, `Names` unused | 6, 10, 12 | correct roles; `caller` field on `catalog.open`; `catalog.pool` tally |
| `catalog/src/batch.rs:155-178` | WAL ceiling (512 MiB): PASSIVE, RESTART, 100 ms sleep | 4, 6 | `catalog.wal_ceiling` |
| `catalog/src/core.rs:64-68, 85-91`; `app/src/views.rs:63-72` | other PASSIVE checkpoints | 6 | `catalog.checkpoint` (`caller`, result row) |
| `catalog/src/schema.rs:126-134` | `wal_autocheckpoint = 0` | 6 | gauge `wal_ckpt_lag_frames` |
| `app/src/point.rs:66-91, 154-164` | point-lane | 1, 5 | `point.job` (debug) |
| `app/src/reader.rs:180-225, 243-289` | catalog-reader; read times only at debug | 2, 5 | info for reads over 1 s; gauge `reader.queue` |
| `app/src/inbox.rs:984-997, 1018-1031, 1147-1212` | inbox-writer; busy pause marked idle (`:1205`) | 1, 4, 6, 13 | `inbox.batch` (tally scope), `inbox.busy_wait` (parked), `inbox.refresh` |
| `app/src/library.rs:165-203, 485-516` | `LibraryService::start` on window-writes | 1, 2, 7, 10 | `library.start` with `.keys`, `.parks`, `.services`, `.writer`, `.pending_scans`, `.leftovers` |
| `app/src/library.rs:565-617` | `add_folder` | 1, 4, 10 | `library.add_folder` |
| `app/src/library.rs:232-272` | writer restarts | 8 | warn `writer.restart` |
| `desktop-core/src/worker.rs:26-36` | window-writes channel wait unmarked; jobs unnamed | 1, 4, 5, 13 | idle mark; `writes.job` (tally scope) |
| `desktop-gallery/src/gallery.rs:64-74` | `ui.refresh` latency span | 1, 2 | `ui.dispatch` around Rust handlers on the Qt thread |
| Qt main thread (`desktop/src/lib.rs:285`) | never ticks, never in a span, never judged | 1, 2, 3, 13 | `ui.heartbeat` (1 s QTimer ticking, lag gauge) and a watchdog rule |
| `desktop/src/lib.rs:179-263`; `trace/src/sink.rs:43-56` | startup stages; `startup` emitted once at `ready`, so `round_done` after it is lost | 1, 8 | `app.open` span with children; `startup.late` event; stages `library_started`, `first_lane` |

Threads (C15): Qt pool threads unnamed (`tid N`); two threads named "mount events" (`desktop-core/src/mount_events.rs:60`,
`platform/src/mounts/source/windows_watch.rs:327`); `drive-probe`, `mounts-listing`, `mounts-identify`, the platform
mount-events helper, `write-folder-check` and `write-probe` never register with the pulse; `scan-worker-N` and
`pipeline-*` names carry no lane; `import-{k}-join` and `scan-part-k` threads belong to pairing.

### 3.2 Scan walk (C2)

| file:line | What | Gaps | Proposed |
|---|---|---|---|
| `library/src/passes.rs:154` / `scan/src/run.rs:126` | `pass.scan` opened twice, nested | 1, 8 | outer `pass.scan`, inner `scan.root` (with `scan_id`) |
| `passes.rs:167-198` | per-walk prelude (`roots()`, `mounts.table()`, `Walking` mutex) | 1, 12 | inside `scan.root` |
| `passes.rs:202-216` | "a walk ended" event | 10 | add `scan_id`, `files`, `changed` |
| `passes.rs:219` → `94-128` | `scan.after` → `after_pairing`: `forget_replaced`, `drain_pair_outbox`, `discard_temps`, `finish_scan_request` | 1, 6 | rename `scan.forget`; tallies `scan.forget_outbox`, `scan.discard_temps` |
| `passes.rs:171` → `catalog/src/lifecycle.rs:557, 567` | `prune_files_log`: `count(*)` then paged deletes | 1, 2, 6, 12 | span `scan.prune_log`; named statement |
| `run.rs:56` → `scan/src/refusal.rs:44-78`; `platform/src/drive.rs:313` | NTFS check and drive probe IOCTLs before the walk | 1, 2, 7, 12 | tally `scan.check` |
| `run.rs:138-161`; `catalog/src/roots.rs:238` | `scan.setup` (debug): root open, `begin_scan` write tx with 5 temp clears | 1, 2, 6, 12 | info; named clears |
| `walk.rs:1294` → `catalog/src/seen.rs:23-30` | `begin_identities`: `DELETE FROM temp.scan_ids`, outside every span | 1, 2, 6, 12 | into `scan.setup`; named |
| `walk.rs:1296, 1446` | scope join waits for workers still listing; after `phase.scan` closed | 1, 2, 4, 12, 13 | `scan.join_workers` (idle) |
| `run.rs:192` → `seen.rs:34` | `end_identities`: `DELETE FROM temp.scan_ids` (~14M rows) | 1, 2, 6, 12 | span `scan.teardown`; named |
| `run.rs:200` → `catalog/src/scan_lease.rs:85-103` | lease drop: `DELETE FROM temp.scan_seen`, lease DELETE | 1, 4, 6, 12 | inside `scan.teardown` |
| `walk.rs:1440` → `roots.rs:275` | `finish_scan` UPDATE | 1, 4, 6 | inside `scan.teardown` |
| `walk.rs:1305-1321` | `scan.walk`: `items`, counts, `unaccounted_ms` only at close; no `total`; no pacing | 2, 9 | live items; pacing fields at creation |
| `walk.rs:1330` → `scan/src/frames.rs:82-104` | `frames.pop` (spilled: 2 preads); `grow` | 1, 5, 7 | tally `scan.pop` |
| `walk.rs:1344-1345` | note = folder path only | 2 | step plus folder plus count, refreshed every `CHECK_EVERY` |
| `walk.rs:1334-1337` → `781-817` | `scan.checkpoint` mixes pause waits with batch writes; `paused_ms` never set | 3, 4 | `scan.paused`; set `paused_ms` |
| `walk.rs:1346-1352` → `302-346` | `scan.wait_listing`; counts include folders that then came back `Inline` | 8 | `scan.from_worker` / `scan.listed_by_walk` |
| `walk.rs:1353-1377` → `352-406` | `scan.list_here`: open, rows, listing not split; inline vs streamed not counted | 7 | `scan.open`, `scan.list` (items = entries) |
| `walk.rs:879-978` | `entry()`: volume probe, `check_mount` (untimed), `frames.push` (may spill) | 1, 7 | `scan.check_mount`; spill tallies |
| `walk.rs:1001-1062` | `settle_inline`: `claim_identities` (`seen.rs:41`) untimed | 1, 6 | `scan.claim` |
| **`walk.rs:1139-1227`** | **`relist`**: snapshot, open, `lister.each`, per entry `kept`, `entry`, `settle_one` (`claim_identity` autocommit INSERT `seen.rs:57`, `probe` SELECT `seen.rs:101`), mark flush every `MARK_EVERY`, `in_listing` every `CHECK_EVERY`; Linux restarts on another device | 1, 2, 3, 5, 6, 7, 8, 10 | span `scan.relist` per folder (entries, files, changed, unchanged, restarts); step tally `scan.relist` in `steps()`; nested `scan.claim`, `scan.probe`, `scan.list`; tick per entry |
| `walk.rs:1231-1237` | `relist_failed`; folder counted in both `folders` and `unreadable` | 8 | `partial_entries` |
| `walk.rs:599-621` | unreadable: one class for open, list, no-ID and relist failures | 11 | `reason` field |
| `walk.rs:851-872` | file on an unidentified device dropped uncounted (`:852-854`) | 8, 11 | `files_unidentified` |
| `walk.rs:901-924` | reparse files and folders share one count; skipped-by-name only at trace | 8 | `reparse_files`, `reparse_folders`, `skipped_name` |
| `walk.rs:833-840` | `set_done` once per folder | 2 | also in `in_listing` |
| `walk.rs:538-550` → `catalog/src/transaction.rs:236-261` | `lease.tx()` wait merges gate and busy | 4 | `catalog.tx.gate`, `catalog.tx.busy` |
| `walk.rs:554-559` | `folder_failed`, `seen_identity` per item | 1, 6 | — |
| `walk.rs:560-562` → `catalog/src/writers.rs:380-415` | `enter` per folder, including `holds()` → `scan/src/holds.rs:58` → `platform/src/dir.rs:39, 63`, which lists the whole parent folder while holding the write lock | 1, 4, 6, 7 | `scan.batch_enter`; always-timed `scan.holds` |
| `walk.rs:563-578` → `writers.rs:467-575` | `record_file` per file (4–8 statements); `Recorded::Same` not counted | 1, 6, 8 | `scan.batch_record`; `recorded_same`, `foreign` |
| `walk.rs:581` → `catalog/src/tx.rs:80-88` → `writers.rs:75-90` | commit: `flush_staged` (`INSERT…SELECT` with triggers), COMMIT | 1, 6 | `scan.batch_flush`; named statements |
| `walk.rs:582-589` | "scan batch written" is debug | 10 | batch number, change number, `scan_id`, new files and links; info when slow |
| `walk.rs:422-435` | worker priority BelowNormal (not logged); `FolderRowReader::open` | 9 | — |
| `walk.rs:437` → `scan/src/pool.rs:86-104` | `pool.claim` wait idle, untimed, no reason (`pace.rs:26` says it is recorded; it is not) | 3, 4, 5 | `scan.worker_idle` with reason |
| `walk.rs:440, 443-453` | worker row reads and listing untimed; no note | 1, 2, 6, 7, 10 | reuse `scan.folder_rows`; `scan.worker_list` |
| `pool.rs:22-32` | pending, taken, results, held never observable | 5 | gauges `scan.pool_pending`, `scan.pool_held`, `scan.pool_taken` |
| `frames.rs:148-197` | `spill_all` (one pwrite per frame), first-spill scratch claim | 1, 5, 7 | `scan.spill`; gauges `scan.frames_ram`, `scan.frames_spilled`; info on first spill |
| `platform/src/dir.rs:569-645` | Windows lister: one `CreateFileW` per folder; `FileIdBothDirectoryInfo` per 64 KiB buffer (~500–600 entries, inferred); a streamed folder listed twice | 7 | counts and time in `scan.open` / `scan.list` |
| `dir.rs:734-780` | Unix lister: one metadata call per entry; vanished entries trace-only | 7, 11 | `dir.vanished` |

Scan count flow (counted only where marked):

```text
lister.each entries                     [not counted]
├─ no file ID → folder unreadable       [errors, same class as open/list errors]
├─ ignored (dot folders, non-media)     [not counted]
└─ kept                                 [scan.consume.items, inline folders only]
   ├─ unidentified device: folder → refused_mounts [counted]; file → dropped [not counted]
   ├─ reparse                           [skipped_reparse, folders and files together]
   ├─ folder → frame [not counted] → spilled? [not counted] → listed by worker or walk
   │   → inline | streamed [not counted] | unreadable [errors] → folders
   └─ media file                        [stats.files, at close only]
      ├─ claim lost                     [stats.duplicates, merged with Foreign]
      └─ claimed                        [gauge scan.seen_rows, live]
         ├─ unchanged                   [scan.mark_seen.items]
         └─ changed → batch             [scan.write_batch.items = changed + reparse files]
            → record_file: Changed [changed] | Foreign [duplicates] | Same [not counted]
```

The run's 3.9M vs 14.0M is files from streamed folders (inferred: about 10M), which `scan.consume` never counts.

Scan configuration, none logged: `INLINE_ENTRIES` 16,384; `WORKERS` 4; `FRAMES_RAM` 16,384; `CHECK_EVERY` 1,024;
`MARK_EVERY` 1,024; `POLL` 100 ms; `AHEAD` 50,000; `BATCH` 10,000; `RENEW_EVERY` 20 s; `WARNED_FOLDERS` 20;
`LOCK_WAIT_WARN` 1 s / `LOCK_WAITS_WARNED` 5; `LONG_WAIT` 5 s; `READER_CACHE` 2 MiB; `SWEEP_BATCH` 1,000;
`SCAN_LEASE_SECS` 60; `FOLDER_PAGE` 4,096; lister buffer 64 KiB; worker priority BelowNormal; the timing switch.
`Pacing` (`pace.rs:48`) is `Copy` and can go on `scan.walk` as fields.

### 3.3 Rebind and missing marks (C3)

| file:line | What | Gaps | Proposed |
|---|---|---|---|
| `catalog/src/pair.rs:219-254` | `pass.rebind`, `rebind.setup` (debug); `resume_point`, `DELETE pair_ambiguous` untimed | 1 | — |
| `pair.rs:261, 326, 420, 669` | tier spans: `items` only at close | 2 | items per page |
| `pair.rs:697-760` | `in_batches` per page; per-row `query`/`write`/`clear` timed only under debug; names `probe`, `read`, `stamp`, `query`, `write`, `clear`, `volumes` (`:629-638`) break the rule; `pairing.probe` clashes with import's span | 6, C15 | `rebind.*` names |
| `pair.rs:276-481` | per fresh row queries; on a first import each tier reads every fresh row (inferred) | 3 | — |
| `pair.rs:497-511` | `rebind.ambiguous`: two unnamed `count(*)` | 6 | `in_statement` |
| `roots.rs:313-318` → `catalog/src/subtree.rs:167` | `ensure_seen`, `note_skips` before the sweep span | 1 | `mark_missing.skips` |
| `roots.rs:319-322, 561-642` | `mark_missing.sweep`: no read/write split (LOGGING.md:145 names `mark_missing.read`/`.write`, which do not exist) | 1, 6 | add both tallies |
| `roots.rs:648-683` | `sweep_ledger`: no tick, no note | 2 | tick; `mark_missing.ledger` |

### 3.4 Shared pipeline (C4)

Used by import, hashes, borders, thumbnails and placeholders (`jobs/src/pipeline.rs`).

| file:line | What | Gaps | Proposed |
|---|---|---|---|
| `pipeline.rs:853-857, 1611-1637` | `pipeline.start` | 9 | add `started`, `gate_target`, `prior`, `batch`, `page`, `priority`, `cpu_permits`, channel caps |
| **`pipeline.rs:928-950, 964-966`** | **`Dispenser::claim` runs the feed's `next_page` on one reader while holding the dispenser lock**, looping until a page has items; other readers wait on the lock unmarked; in no stage clock | 1, 2, 3, 4, 6, 12 | tally `feed.page` (items = yielded, `examined`); note; `pipeline.claim_wait` (idle) |
| `catalog/src/cursors.rs:262-279, 306-344` | import feed page: keyset page, then per row `probe_row` and an uncached `folder_volume` query (`:477-480`); `examined` counted, never logged | 1, 2, 6, 8 | named statements; `examined`, `yielded`, `volumes_done` |
| `cursors.rs:678-734` | `open_cursor` | 1, 12 | `cursor.open` (debug) |
| `gate.rs:58-70` | reader parked at the tuner's gate | 4, 5 | `pipeline.gate_wait` |
| `pipeline.rs:1243-1244, 1263` | flight begin and end: only oldest age, tuned passes only, debug | 2, 10 | per-reader note with file id and size |
| `pipeline.rs:1857-1865` | `Reader::open` (open and read not split) | 2, 3, 7 | `pipeline.open`, `pipeline.disk` |
| `pipeline.rs:2063-2116` | `Pool::take` / `pass` order and capacity waits go only to the tuner's sample | 2, 4, 5 | tallies and report fields; `slots_lent` |
| `pipeline.rs:2028-2031` | `grow_to` allocation inside `read` | 1, 3 | `pipeline.alloc` |
| `pipeline.rs:1868-1875` | `read_rest`: one `read_to_end`, no tick until it ends | 2, 7 | chunked reads with a tick; reads and bytes in the report |
| `pipeline.rs:1912-1955` | `gather` + container parse counted as disk; fallback re-read | 3, 7 | split `pipeline.gather_disk`; `gather.fallback` |
| `pipeline.rs:1251-1253` | streamed items (videos): no disk time, no reads, no bytes | 3, 7 | `pipeline.streamed` |
| `pipeline.rs:1270-1283, 1345-1353` | raw and result channels | 5 | `raw_queue`, `res_queue` in windows |
| `pipeline.rs:1297-1304, 1354-1359` | worker `init()` and rebuild after panic | 1, 11 | `pipeline.init` |
| `pipeline.rs:1328-1330`; `governor.rs:37-49` | CPU permit | 5 | `permits_free` |
| `pipeline.rs:1715-1722, 1772-1816` | `hand_over` blocking send counted in the `sink` clock | 3, 4 | `pipeline.handover_wait` outside `sink` |
| `pipeline.rs:1728-1735` | final hand-over and writer join | 12 | `pipeline.drain` |
| `pipeline.rs:1662-1683` | writer flush, `pipeline.write` items per batch | 2 | note with batch progress |
| `catalog/src/transaction.rs:169, 92` | writer gate wait and `BEGIN` retry sleep not idle-marked | 2, 4 | idle mark; note |
| `transaction.rs:309-330` | commit | 2 | `in_statement("commit")` |
| `pipeline.rs:374-418` | `pipeline.report`: `items` is the start size hint (0 for hashes and thumbnails); no reads, bytes, disk total, pool waits, pages, claim time, stopped or failed | 2, 5, 7, 8 | add them |
| `pipeline.rs:518-576` | `sample` windows: debug, tuned passes only, oldest ages only; hold and decode-bound decisions never logged | 2, 5, 9 | info `pipeline.window` every 30 s for every pass with deltas, queues, oldest ages with file ids, gate target, decision and reason |
| `pipeline.rs:1819-1828`; `jobs/src/failure.rs:106-122` | read failures (open, read, changed while read) never logged in any class | 8, 11 | `diag::failure` classes with file id |

### 3.5 Import, hashes, pairing (C5, C6, C7)

| file:line | What | Gaps | Proposed |
|---|---|---|---|
| `import/src/lib.rs:167-175`; `library/src/passes.rs:319-320` | two nested `pass.import` (same for hashes and pairing); a demoted lane still writes the inner spans at info | 8, C15 | inner spans `import.run`, `hashes.run`, `pairing.run`; pass the demotion level down |
| `passes.rs:322-323`; `library/src/tuning.rs:116-136` | `options()` may read the profile store from disk | 1, 9 | debug `tuner.prior` |
| `import/src/lib.rs:178`; `import/src/hashes.rs:70` | upgrade gate returns silently | 11, 12 | debug `pass.skipped` |
| `import/src/lib.rs:204-224` | read mode chosen per file | 10 | per-file `mode` field |
| `import/src/lib.rs:226-237` → `analysis/src/analyze.rs:115-129, 231-255` | analysis: sniff, metadata, dimensions; video probe through FFmpeg (disk I/O on the worker) | 1, 2, 3, 10 | `analysis.meta`, `analysis.dims`, `analysis.probe`; note with file id and format |
| `import/src/lib.rs:279-340` | `store`, one tx per 500 files; `import.store` recorded on drop; debug span | 2, 10 | `batch`, `first_id` |
| `catalog/src/writers.rs:745-787, 792-841` | per file 10–12 unnamed statements | 2, 6, 8 | tick per file; statements per batch |
| `import/src/lib.rs:247-271` | end record lacks `unreadable`, `stopped`; changed merges guard rejections | 8 | add them |
| **`cursors.rs:348-415`** | **hashes: the whole owed-set build (`owed_ids`, `owed_key` per id with no tick, external sort spilling to disk) inside one claim, under the dispenser lock** | 1, 2, 3, 4, 6, 7, 8, 12 | span `cursor.build` (info, total, items per page); `cursor.build_page`; `cursor.owed_key` statement; `cursor.sort` |
| `hashes.rs:89-108` → `analyze.rs:132-142` | `hash_image`: decode, BLAKE3, resize, PDQ ×8, pixel hash | 1, 2, 10 | `hashes.decode`, `hashes.pdq`, `hashes.file_hash` |
| `hashes.rs:93-101` → `analyze.rs:30-47` | video BLAKE3 in 1 MiB chunks, no tick per chunk | 2, 3, 7 | tick and bytes per chunk; `hashes.video_read` |
| `hashes.rs:138-192` | `flush`: no tally | 1, 2, 10 | `hashes.store` |
| `hashes.rs:58, 67-75, 118-132` | no `pending.hashes`, no total; end lacks `stored`, `unreadable`, `changed`, `guard_rejected`, `stopped_in_hash` | 8, 9 | add them |
| `library/src/passes.rs:385-407` | pair gate re-runs never logged | 9 | debug `pairing.rerun` |
| `import/src/pairs.rs:176-179` → `catalog/src/work.rs:459-463, 589-647` | load: 4 id-set reads over ~14M rows with no tick or name, `scan-part-k` threads | 2, 6, 8, 13 | named statements; info `pairing.loaded` with sizes; threads `pair-load-k` |
| `pairs.rs:197-203` | `repend_malformed` (count not recorded); build `owed` | 1, 8 | record `repended` |
| `pairs.rs:220-223` → `dedup/src/join.rs:459-519` | store build on `dedup-{id}-store` threads, not adopted, no pulse | 2, 13 | adopt, tick |
| `pairs.rs:227` | `phase.pairing` begins after the load and the store build | 12 | begin it first |
| `pairs.rs:241-250` → `join.rs:574-617` | join per slice on `import-{k}-join` threads; times only in a debug Debug string | 3, 8, 13 | `pairing.join_sort`, `_scan`, `_starved`, `_paused`; threads `pair-join-k` |
| `pairs.rs:265` | lane thread `join()` not idle-marked | 4 | idle; `pairing.join_wait` |
| `pairs.rs:308, 313-345` | sort; write loop; per-batch debug without ms; tallies added only at pass end (`:286-293`) | 1, 2, 6, 10 | `pairing.sort`; `write_ms`, `commit_ms`, live tallies |
| `analysis/src/lib.rs:76` → `platform/src/diag.rs:13-25` | first-of-class warns; totals per class never reported; no file id | 11 | per-class totals on the pass end; `file` on the warn |

Import count flow: `examined` and `skipped` (always 0 in `Page.skipped`) never logged; `unreadable`, `stopped` and the
cursor's skipped rows never logged, so `total = files + failed + changed + unreadable + stopped + skipped + not reached`
cannot be checked. Phase `failed` and pass `failed` mean different things. Hashes: no `pending`, no `total`,
`pipeline.report items = 0`. Pairing: identity count, pictures, slices never logged.

Pipeline configuration, not logged: readers started and first gate target; tuner prior and its source; priority, order,
`window_rows`; CPU permits; channel capacities; `PASS_BATCH` 500; `PAGE_ROWS` 4,096; feed `want`; cursor cache 4 MiB;
JPEG and PNG gather hints; pairing slice 200k, cache 16 MiB, write 4,000; hashes sort buffer.

### 3.6 Borders, thumbnails, placeholders, thumbnail cache (C8, C9, C10)

| file:line | What | Gaps | Proposed |
|---|---|---|---|
| `borders/src/lib.rs:169-180` | `pending.borders`: no count event; span lives to the end; `total` never set on the pass | 8, 12 | info count; end span after open; `pass.total` |
| `borders/src/lib.rs:41-58` | feed page and `failures_among` under the dispenser lock | 1, 3, 4, 6 | `borders.feed.page`, `borders.feed.ledger_probe` |
| `analysis/src/analyze.rs:152-171` | borders per file: metadata, full-size decode, detect; no tally at all; trace without file id | 1, 2, 3, 7, 10 | `borders.meta`, `borders.decode`, `borders.detect` (timed) |
| `borders/src/lib.rs:189-278` | flush: store and ledger not split | 6 | `borders.write.store`, `borders.write.ledger` |
| `borders/src/lib.rs:313-317` | end: `files`, `failed`, `unreadable`, found/none, changed never logged | 8 | info `borders.finished` |
| `library/src/passes.rs:454-464, 535-537` | thumbnails and placeholders skipped silently | 8, 12 | debug skipped with reason |
| `thumbs/src/lib.rs:338-376` | `Catalog::open`, `pending::work`, `cache.totals` before `thumbs.setup`, which covers only `failure_retries`; height never logged | 1, 9, 12 | `thumbs.setup` from `:341`; `height` on `pass.thumbs` and `phase.thumbs` |
| `thumbs/src/pending.rs:152-228` | changes merge: one long read tx, spill to an external sort | 2, 6, 7 | named; `thumbs.pending.spill`, `thumbs.pending.sort` |
| `pending.rs:550-606` | walk feed page: keyset seek plus 4,096 cache probes; no tick, no tally; examined readable only in tests | 1–6, 8 | `thumbs.feed.walk_page`, `thumbs.feed.entries`; tick; `examined`, `owed` |
| `pending.rs:693-747` | refill, memo check (memo hit ends the feed silently) | 1, 6, 8 | `thumbs.feed.sorted_read`; info `thumbs.memo_full` |
| `thumbs/src/lib.rs:574-607` → `render/src/maker.rs:285-309` | worker `make_into_with`; `render.decode/resize/encode` are `timed: false` | 2, 3, 10 | timed always; step guard with file id |
| `maker.rs:474-498` | orientation turn and trim untimed | 1 | `render.turn` |
| `maker.rs:414-425` | video frame (FFmpeg open, seek, decode): no tally | 1, 2, 3, 7 | `render.video_frame` |
| `thumbs/src/lib.rs:400-408, 433, 441-547` | discarded batches, `currents`, classify, ledger writes, not-stored counts | 6, 8, 11 | `thumbs.write.currents`, `thumbs.write.ledger`, `thumbs.write.ledger_probe`; counts `discarded`, `not_stored`, `changed`; per-pass failure classes |
| **`thumbs/src/lib.rs:521` → `thumbcache/src/lib.rs:196-200, 353-360`** | **`put_batch` and other cache calls block in an unmarked `recv()`** | 2–7, 13 | `thumbcache.call.wait` (idle, named by op); `thumbs.write.cache_store`; gauge `thumbcache.queue` |
| `thumbcache/src/writer.rs:322-373` | cache writer runs ops, coalesced puts, heal chunks and touches in order, unnamed | 2, 4, 5, 6 | `in_statement("thumbcache.<op>")`; `thumbcache.heal_chunk` |
| `writer.rs:531-622` | `put`: evict slices, deletes, inserts, commit; cache write-lock holder not recorded | 2, 3, 6, 7 | `thumbcache.put.tx`, `thumbcache.evict`, `thumbcache.put.commit`; holder for `thumbs.sqlite` |
| `thumbs/src/lib.rs:615-671` | final ledger write and `save_walks` between the phase and `thumbs.finish` | 8, 9, 12 | `thumbs.finish` from `:615`; finished event with all counts |
| `thumbs/src/placeholders.rs:132-136` | `pending.placeholders`: no count | 8, 12 | info count |
| `placeholders.rs:65-76` | feed walks every present file; examined never logged | 1, 3, 4, 6, 8 | `placeholders.feed.page`; `examined`, `found` |
| `placeholders.rs:145-197` | classify (cache probe per file on the reader), video, cache reads (three queries per cached file), own `fs::read` fallback, `placeholder_with` | 2, 3, 6, 7, 10 | `placeholders.classify`, `placeholders.cache_read`, `placeholders.file_read`; `render.*` timed |
| `placeholders.rs:224-227, 259-323` | flush; `pass.items` = files looked at, not made | 6, 8, 11 | `placeholders.write.store`, `.ledger`; info `placeholders.finished` |
| `library/src/passes.rs:553-555` | placeholder stats thrown away (`Ok(_)`) | 8, 11 | log them; feed `files_read` |

Configuration, not logged: thumbnail height; JPEG quality 85, chroma 4:2:0, `DECODE_MARGIN` 4; cache cap and bytes at
start, `EVICT_SLICE` 256 MiB, `FORGET_CHUNK` 256, `PUT_ONES_MAX` 32; `CACHED_HEIGHT` 256, `PLACEHOLDER_DECODE_SIDE` 200,
`THUMBHASH_SIDE` 100; borders `PASS_BATCH` 500, `MinSize::Full`, detector params; pass versions.

### 3.7 Crop, cut, removal (C11, C12)

| file:line | What | Gaps | Proposed |
|---|---|---|---|
| `library/src/coordinator.rs:1003-1015` | connection, `volumes_of`, park, outside any span | 1, 4, 12 | `crop.park` |
| `crop/src/lib.rs:215, 468` | `pass.crop`, `pass.cut`: no `tally_scope`, no lane, no counts (so `catalog.tx.*` is dropped) | 6, 8 | `tally_scope`; items and failed |
| `crop/src/lib.rs:239-311, 479-496` | plan loop: two SQL reads per id, no tick | 1, 2, 6 | `crop.plan` (total), tick, `crop.plan.source` |
| `crop/src/lib.rs:586`; `coordinator.rs:1054-1057` | `present()` through one shared `Mutex<Catalog>` | 4 | `cut.present` |
| `crop/src/lib.rs:591-718` | stat, decode and re-encode, ExifTool child (temp write, spawn, `copy_tags`), publish | 1, 2, 3, 4, 7, 13 | `cut.check`, `crop.cut`, `crop.exiftool.start`, `crop.exiftool.copy`, `crop.write` |
| `crop/src/lib.rs:362-367, 566-571` | end: saved, skipped, changed, missing, offline only to the notice | 8 | info `crop.finished` |
| `coordinator.rs:1063` → `passes.rs:74-85` → `library/src/scans.rs:12-22` | `cut_done` forgets after `pass.cut` closed | 1, 12 | `cut.forget` |
| `catalog/src/removal.rs:111-130` | `begin_removal` | 6 | `removal.begin` |
| `coordinator.rs:1396-1400` → `removal.rs:247-277` | `adopt_hidden_folders`: `SELECT DISTINCT … ORDER BY` over every missing link into a `Vec` | 1, 2, 6 | named; `removal.adopt` |
| `coordinator.rs:1496-1515`; `removal.rs:142-185` | `hide_marker`, `hide_pages` (1,000 UPDATEs per tx); hidden count discarded | 1, 2, 4, 6, 8 | `removal.hide` (items), `removal.park`, `removal.hide.batch` |
| `coordinator.rs:1447` → `removal.rs:296-311` | `removal_files_of`: `Vec` of every folder id, `count(DISTINCT)` | 6 | named |
| `coordinator.rs:1448`; `app/src/library.rs:704` | `phase.removing` / `pass.removal` without `tally_scope` | 6, 8 | `tally_scope` |
| `removal.rs:449-499` | `drive_one`: page, batch files, `forget_many`, cascading deletes, watermark | 1, 2, 3, 4, 6, 8 | `removal.page`, `removal.batch_files`, `removal.forget`, `removal.delete`, `removal.watermark` |
| `removal.rs:504-522` | step D `count(DISTINCT)`, folder finish | 6 | named |
| `library/src/removals.rs:68-69`; `removal.rs:406-426` | PASSIVE checkpoint; `incremental_vacuum` loop | 2, 6 | `removal.checkpoint`, `removal.shrink` |
| `removals.rs:97-134` | `sweep_orphans`: merge of every catalog id with every cache id, no tick; orphans into an unbounded `Vec` | 1, 2, 6, 8 | `removal.sweep` (items, tick, named) |
| `removals.rs:74, 81-88` | cache shrink; summary at debug | 6, 8 | `removal.cache_shrink`; info summary |

## 4. Defects found that are not logging

| ID | Defect | Evidence |
|---|---|---|
| D-1 | Once the walk's frame stack spills (over `FRAMES_RAM` = 16,384 frames), the spilled frames' offers are withdrawn (`spill_all`) and a frame popped back from the spill is never offered again (`pop` has no `pool.add` on the spill branch; `grow` only re-offers RAM frames). The walk lists those folders itself, with no read-ahead; only the children they push are offered. Intended by the comment at `frames.rs:147`, but it removes the look-ahead for the spilled part. Whether the E: run spilled is not in the log. | `scan/src/frames.rs:94-98, 135-166` (read) |
| D-2 | The hashes pass builds and sorts the whole owed set inside one `Dispenser::claim`, holding the lock every other reader waits on. | `catalog/src/cursors.rs:348-415`; `jobs/src/pipeline.rs:939, 965` |
| D-3 | A drive probe that never answers keeps its root Unknown and every root collapsed into one lane, with no retry and no record. | `library/src/coordinator.rs:95-111` |
| D-4 | `keys_first` loops on a 100 ms sleep with no bound while another instance holds the lease. | `coordinator.rs:1266-1277` |
| D-5 | Connection roles: the pool opens as `keeper`; hide, del, crop and the cut checker open as `coordinator`; `Role::Pool`, `Role::Removal`, `Role::Names` are unused. Roles set cache sizes (`catalog/src/role.rs:58-73`). | `app/src/catalogs.rs:75`; `catalog/src/open.rs:72-123` |
| D-6 | The placeholder feed walks every present file (14M rows) even when nothing is owed. | `thumbs/src/placeholders.rs:65-76` |
| D-7 | Unbounded collections, against the bounded-memory rule: `sweep_orphans` collects every orphan; `removal_files_of` and `adopt_hidden_folders` collect every folder id or candidate. | `library/src/removals.rs:99`; `catalog/src/removal.rs:247-277, 296-311` |
| D-8 | Scan workers never break a listing when the walk stops; the walk's scope join waits for them. | `scan/src/walk.rs:443-447, 1446` |
| D-9 | `prune_files_log` runs `SELECT count(*) FROM files_log`, a full B-tree walk the progress handler cannot see. | `catalog/src/lifecycle.rs:567` |
| D-10 | A rebuild's `copy:keys` ran the Upgrade's per-folder keys step in one transaction on the building file, whose indexes are set aside during the copy. Every folder's merged folder changes there (the folders are copied on a placeholder), so `UPDATE links SET mid = ? WHERE folder_id = ?` scanned all the links once per folder. On a catalog of 27,338 folders and 14.8M links, cdb showed the app on that statement (`sqlite3VdbeExec` under `keys_finals`), at 2.45 s per folder: about 18 hours, with no GUI. | `catalog/src/upgrade.rs:680` (as it was); `catalog/src/rebuild.rs` `copy:keys` |
| D-11 | `placeholder_marks` (D-6) was added to `baseline.sql` in place, as the schema rule then said before a release. Every existing catalog then differed from its version's schema ("table placeholder_marks is missing"), and was rebuilt with its rows carried (D-10's 18 hours) for one empty table. | `catalog/src/baseline.sql` (00e13c0d); `catalog/src/classify.rs` (`RebuildCarry`) |

## 5. Decisions

All nine were **decided on 2026-12-07 as recommended** (the user accepted every recommendation). The
recommendations assume churn across crates is acceptable and pick the most complete option.

| ID | Question | Options | Recommendation |
|---|---|---|---|
| Q1 | Per-file trace stream | (a) none, outliers only; (b) behind a switch; (c) always on, sampled plus every outlier; (d) always on, every file | **(d)**, with compressed blocks. LOGGING.md's founding rule is that a stall can be read after the fact without anything switched on beforehand, which rules out (b); sampling (c) loses exactly the file that misbehaved unless it crossed an outlier threshold, and cross-phase tracing of one file needs every file. Binary per-thread rings drained by one thread into `<run>.trace` in zstd-compressed blocks (the ~2.2 GB raw estimate at the built 32-byte record should compress several-fold, inferred). The rings are sized per thread, not per library, so RAM does not grow with library size. A full ring makes the emitter wait on the drain rather than drop, so no event is lost and no cap is introduced; the wait is itself counted and reported. Trace files get their own retention (fewer kept than run files), since they are large. |
| Q2 | Stack sampling | (a) cdb wrapper only; (b) in-process sampler; (c) both | **(b) in-process, with the cdb recipe kept in LOGGING.md as a manual fallback.** A sampler thread suspends one target thread for microseconds (not the whole process), walks its stack with preallocated buffers (Windows: `SuspendThread`, `GetThreadContext`, `RtlVirtualUnwind`; Linux: a per-thread signal with a frame-pointer walk (no unwind-table walk is built)), and stores module-relative addresses folded into `<run>.stacks`, symbolised offline (`tools/profiling/callgraph/symbolize.py` on Windows, `addr2line` on Linux). The watchdog triggers it automatically for a thread whose open step is older than a threshold or that is busy-quiet, so the evidence is captured at the moment of the stall on any machine, without the SDK; `pg-driver sample` runs it on demand. |
| Q3 | Where the defects (§4) go | (a) this plan; (b) a separate plan; (c) split by owner | **(a) this plan, sequenced after the framework and the coverage of the phase each touches**, so every fix is made with the tracing that shows its effect before and after. D-7 applies the bounded-memory rule, which `BOUNDED_MEMORY_PLAN.md` owns; that plan does not cross-reference this one, and its rows 3.4.7 and 3.4.8 are still 'Not built'. |
| Q4 | Correlation id | (a) none; (b) catalog `FileId` only; (c) `FileIdentity` (volume, file ref) during the scan, then `FileId` | **(c).** The scan knows files by identity before they have an id; the scan's write records the identity-to-id mapping once in the trace stream, so a file can be followed from listing to thumbnail. Folders get a per-walk `Unit::Folder(ordinal)` (the ordinal restarts at 0 each walk), not their catalog folder id. |
| Q5 | Snapshot and record schema | (a) change in place; (b) versioned schema | **(b).** A `schema` field on the `session` record; readers accept both shapes, so old run files stay readable. |
| Q6 | Record writer | (a) keep it; (b) a writer thread | **(b).** Emitters stop taking the global mutexes and sleeping; one thread serialises once and writes buffered. Likely related to the watchdog overshoots (inferred). |
| Q7 | OS per-thread data | (a) keep Toolhelp and `GetThreadTimes`; (b) one `NtQuerySystemInformation(SystemProcessInformation)` per tick plus `QueryThreadCycleTime` for per-folder and per-batch steps | **(b)**, with `/proc/self/task/*/stat`, `schedstat` and `io` on Linux. Gives wait reasons and context switches, and CPU per step that is not quantised to 15.6 ms. |
| Q8 | SQL statement profiling | (a) off; (b) under the debug switch; (c) always on | **(c)**: enable the fork's `trace_v2` profile in the catalog crate and aggregate per interned statement as tallies. About 100 ns per statement execution (inferred), roughly 10 statements per file, well inside the budget. |
| Q9 | `self_ms` | (a) keep and document; (b) redefine as time not idle, paused or parked, excluding adopted threads' waits | **(b)**, and fix LOGGING.md and PROFILING.md to match. |

## 6. Order of work

1. Decisions Q1–Q9.
2. Framework: F1, F5, F2, F7 (so coverage can be tested), then F3, F4, F6, F9, F10, F16, F17.
3. Coverage, highest value first: C2 (scan) and C4 (pipeline feed), then C1 (orchestration, the 11 s gap), C6, C7, C9,
   C5, C8, C10, C3, C12, C11, C13, with C14 and C15 alongside each.
4. Per-file and outlier layers: F8, F13, F12, F11.
5. Readers and sampling: F14, F15.
6. Defects D-1 to D-9, each after the coverage of its phase, measured before and after.

The user asked (2026-12-07) for everything to be done in one go and validated at the end, so the work runs in parallel
by crate against the contract in §7, and `cargo check`, clippy, the tests and markdownlint run once all of it is in.

## 7. Implementation contract

Every crate codes against these signatures. The owner of a crate implements its part exactly as written; a change to a
signature is made here first.

### 7.1 `pg-span` (owner: framework, span)

```rust
// Classes. Every existing `Class { name, timed, rollup }` literal moves to these constructors.
pub enum StepKind { Exclusive, Nested, Flow }
pub struct Class { pub name: &'static str, pub timed: bool, pub rollup: bool, pub kind: StepKind, pub outlier_ms: u32, pub cpu: bool }
impl Class {
    pub const fn step(name: &'static str) -> Class;    // Exclusive, timed: partitions its thread's time
    pub const fn nested(name: &'static str) -> Class;  // Nested, timed: inside another step (tx.hold inside write_batch)
    pub const fn flow(name: &'static str) -> Class;    // Flow: count and items only, never timed, no step stack entry
    pub const fn rollup(self) -> Class;
    pub const fn outlier_ms(self, ms: u32) -> Class;   // a unit class: occurrences at or over `ms` are reported (§7.1 units)
    pub const fn cpu(self) -> Class;                   // also read the thread's CPU at start and drop (per-folder/batch steps only)
}
// `timed: false` no longer exists for new code: every step is timed. `Class::untimed(name)` stays only for
// count-only uses that are not steps, and the record marks such a tally `"timed": false`.

// Timers. Creating any Exclusive or Nested timer pushes an open step on the calling thread's step stack; dropping pops it.
impl TallyHandle {
    pub fn timer(&self) -> Timer<'_>;
    pub fn add(&self, dur: Option<Duration>, items: u64);
    pub fn batched(&self) -> Batched<'_>;              // per-entry use: accumulates locally, flushes every 1,024 adds and on drop
    pub fn unit<'a>(&'a self, unit: Unit, label: &'a dyn Fn() -> String) -> UnitScope<'a>;
    pub fn totals(&self) -> Option<Totals>;
}
impl Timer<'_> { pub fn items(&mut self, n: u64); pub fn add_items(&mut self, n: u64); } // add_items is visible live
impl Batched<'_> { pub fn timer(&mut self) -> BatchedTimer<'_>; pub fn add(&mut self, dur: Option<Duration>, items: u64); pub fn flush(&mut self); }
pub fn tally_timer(class: Class) -> Timer<'static>;   // unchanged; scope resolved once per thread and span, then cached
pub fn tally_here(class: Class, dur: Option<Duration>, items: u64);
pub fn unit_here<'a>(class: Class, unit: Unit, label: &'a dyn Fn() -> String) -> UnitScope<'a>;

// Units and correlation (Q4). A UnitScope is a timer of its class that also sets the thread's current unit, sums the
// child steps closed under it, writes the unit's trace records (§7.1 trace) and, when its class has `outlier_ms` and the
// unit took at least that long, emits one `info` event, target `pg_span::unit`, message `<class>.slow`, fields `unit_kind`,
// `unit`, `unit2`, `label`, `ms`, `paused_ms`, `cpu_ms`, `steps` (text `name=ms,…`); `ms` leaves out the pauses, and `pg_span::unit_paused(dur)` records one. The label closure runs only then.
pub enum Unit { File(u64), Identity { volume: u64, file_ref: u64 }, Folder(u64), Batch(u64), Listing(u64), Other(u64) }
pub fn current_unit() -> Option<Unit>;
pub fn link_units(from: Unit, to: Unit);               // two trace records (LinkFrom, LinkTo): the scan's identity becomes a catalog file id

// Live span counters (F5): cheap adds the watchdog reads; the close record takes the larger of these and `Counts`.
pub fn live(span: &tracing::Span) -> Live;            // inert for a disabled span
impl Live { pub fn items(&self, n: u64); pub fn bytes(&self, n: u64); pub fn failed(&self, n: u64); pub fn total(&self, n: u64); }

// Flows (F16): `Class::flow` tallies plus a declared balance, checked at the span's close; a mismatch is a `warn`
// record `flow imbalance` with the whole, the parts and the difference.
pub fn balance(span: &tracing::Span, whole: &'static str, parts: &'static [&'static str]);

// Waits with a reason (checklist 4). The plain `idle()`, `paused()`, `parked()` stay and mean reason "unspecified".
pub fn idle_for(reason: &'static str) -> Depth;
pub fn parked_for(reason: &'static str) -> Depth;

// The watchdog's view of a thread (F1, F2).
pub struct OpenStep { pub name: &'static str, pub kind: StepKind, pub since_ms: u64, pub items: u64, pub unit: Option<Unit> }
impl Pulse {
    pub fn open_steps(&self) -> Vec<OpenStep>;         // innermost last; lock-free read of a fixed-depth stack
    pub fn wait_reason(&self) -> Option<&'static str>;
    pub fn name(&self) -> Option<String>;              // the thread's name, captured at registration (or set_thread_label)
}
pub fn set_thread_label(label: &str);                  // for threads with no Rust name (Qt pool threads)

// Trace stream (F12, Q1). Always on once the subscriber enables it; one record per call, tagged with the current unit.
// Per-thread rings; a full ring makes the caller wait for the drain (never drops); the wait is counted.
pub fn trace(name: &'static str, value: u64);
pub fn set_trace_enabled(on: bool);
pub fn drain_traces(sink: &mut dyn FnMut(&TraceChunk<'_>));  // pg-log's drain thread
pub fn trace_names() -> Vec<(u32, &'static str)>;
pub fn trace_waits() -> u64;                            // times an emitter waited on a full ring

// SQL statement profile (F11): one call per finished statement, from pg-dbfile's trace_v2 hook.
pub fn sql_stat(sql: &str, dur: Duration, rows: u64);   // a Nested tally per normalised statement text in the nearest scope
```

### 7.2 `pg-platform` (owner: platform)

```rust
// F10: one call per watchdog tick (Windows: NtQuerySystemInformation(SystemProcessInformation); Linux: /proc/self/task).
pub struct ThreadStat { pub tid: u64, pub user_ns: u64, pub kernel_ns: u64, pub wait_reason: Option<&'static str>, pub context_switches: u64, pub state: &'static str }
pub fn process::thread_stats() -> Vec<ThreadStat>;
pub fn process::current_thread_cpu_ns() -> Option<u64>; // QueryThreadCycleTime-based (Windows) / CLOCK_THREAD_CPUTIME_ID
pub struct IoCounters { pub read_bytes: u64, pub write_bytes: u64, pub other_bytes: u64, pub read_ops: u64, pub write_ops: u64, pub other_ops: u64 }
// (the existing process I/O reading gains the "other" transfers)

// F15: stack sampling. `new` samples threads of this process (the watchdog's automatic sampling); `attach` samples
// another process (`pg-driver sample`; Windows through dbghelp's StackWalkEx, Linux is not built and returns `Unsupported`).
pub struct Sampler;
impl Sampler { pub fn new() -> io::Result<Sampler>; pub fn attach(pid: u32) -> io::Result<Sampler>; pub fn threads(&self) -> Vec<u64>; pub fn sample(&mut self, tid: u64) -> io::Result<Stack>; }
pub struct Stack { pub frames: Vec<Frame> }
pub struct Frame { pub module: u32, pub offset: u64 }   // index into `Sampler::modules()` (first-seen order); `NO_MODULE` is `u32::MAX`
pub struct Module { pub path: PathBuf, pub base: u64, pub size: u64, pub debug_id: Option<String> }
pub fn sampler::modules() -> Vec<Module>;
```

### 7.3 `pg-log` and `pg-driver` (owner: framework, log)

- Records: `session` gets `schema: 2`; new kinds `unit` (from target `pg_span::unit`) and `stacks` (a sampling result);
  end records split `tallies` into `own` and `rolled`, mark untimed tallies, and add `flows`; `self_ms` is time not idle,
  paused or parked.
- Snapshots: `threads` listed once (with `open_steps`, `wait_reason`, CPU over the interval, context switches); spans
  without thread lists, with interval tally deltas, live counters and live `unaccounted_ms`; `dt_ms` the real interval.
- Files beside the run file: `<run>.trace` (zstd blocks of binary trace records plus the name table) and `<run>.stacks`
  (folded stacks with the module table). Retention for both: the newest 5 runs.
- Test capture (F7), in `pg-testkit` for every crate's tests:
  `pub fn capture_records<R>(f: impl FnOnce() -> R) -> (R, Vec<serde_json::Value>)` runs `f` under the real file layer
  (tallies, units and flows included) and returns its records; `pub fn assert_coverage(records: &[serde_json::Value],
  span: &str, min: f64)` asserts that, for every closed span of that name, the exclusive steps cover at least `min` of
  its active (not idle, paused or parked) thread time, and names the uncovered share on failure.
- `pg-driver log steps <file> [--older-ms N]`, `pg-driver log units <file> [--top N]`, `pg-driver log trace <file> [--unit …] [--summary] [--course SECONDS]`, `pg-driver log windows`, `pg-driver log tail`,
  `pg-driver sample --pid <pid> [--tid <tid>] [--count N] [--interval-ms M]`; `summary` and `open` stream the file.
