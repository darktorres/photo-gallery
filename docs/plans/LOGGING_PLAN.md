# Plan: one `tracing` pipeline for logs, spans and perf, designed from scratch

> Record: content as of commit `7759048d`, 2026-11-29.

## Context

An import of a very large folder ran overnight, then sat for hours at one core with no disk activity (about 4 GB
working set, 48 threads). Nothing in the app could say which step it was in or whether it was progressing, and logging
that must be switched on *after* a stall can never catch one. Today: `pg-log` (`gallery.log`, 82 call sites, a
5000-record ring merged with a capped, rotated file, a legacy reader), `pg-perf` (35 span sites, 28 static `Tally`s, a
second JSON file written only when a span *closes*), `pg-trace` (`PG_TRACE` stage times printed to a stderr the window
does not have), and a driver that never writes the log.

Goal: a stalled run always shows, from an always-on log and without having enabled anything beforehand, **which step it
is in, whether it is making progress, and whether it is burning CPU, waiting on I/O or blocked**. `PG_LOG` only raises
the detail.

**Rule applied to every decision:** would it be chosen if the system were designed today with none of the existing
code, formats, names, tests or docs to keep? Compatibility and effort are never reasons. Kept on engineering grounds
only: the `pg_stage_*` `no_mangle` markers in `pg-trace` (SDE and Pin stop at them by name; the crate isolates its
`unsafe`); `pg-model` and `pg-client` stay free of `tracing` (pure, wasm32); `pg-dedup` stays free of `pg-span`
(it receives closures); the inbox and failure ledgers (SQLite-backed features); `Control`'s throttled progress state for
the status bar and its pause/stop/checkpoint (it gains one hook).

**Validation.** Four rounds of independent adversarial review (twelve reviewers) against the code, the
`tracing`/`tracing-subscriber`/`tracing-log`/rusqlite/SQLite sources and Windows file semantics. Every finding is
resolved below or listed under "Findings outside this plan". Cut as defective along the way: separate debug file, lazy
spans, per-thread handle slots, the per-lane pause flag, the DELETE-share liveness oracle, throttled loop heartbeats.

**Decisions for the user to confirm at approval** (defaults stated; change on review):

1. **Retention.** No size cap on any file. Dead run files older than 90 days are deleted at startup, never the newest 20
   and never a `Live` or `Unknown` file. This reverses "size-capped, rotated" in `NOTIFICATIONS_DESIGN.md` ("Decisions
   made with the user"), which is rewritten in place; `docs/plans/SECURITY_FLOW_REVIEW.md` treats unbounded log growth
   as a defect.
2. **Span naming.** The `pair_after_scan.*` family follows the rename agreed in `docs/plans/OPEN_ITEMS.md` ("Pipeline");
   if no name is settled there, `rebind.*`.
3. **Commits.** Ask for a commit at each green stage (each is then a `git revert`); never a tree-wide checkout (three
   unrelated files are modified in the working tree, and `docs/research` captures must never be restored).

## Design

### Crates and layering

- **New `pg-span`** (emitter-side; depends on `tracing`, `tracing-subscriber` (registry), `pg-platform`; `pg-model` only
  if used): the `pg_span` macros, `TallyHandle`, the per-thread `Pulse`, `idle()`/`paused()`/`parked()` guards, `adopt()`,
  `tick()`, `in_statement()`, `gauge()`, `tally_here()`, `set_timing()`, the `pipeline.report` type. API sketch (fixed
  before B1): spans are declared with `tracing`'s own macros plus a `pg_span` macro that expands to `::tracing::span!`
  with the standard declared `Empty` fields (`items`, `bytes`, `failed`, `paused_ms`, optional `lane`, `pass`,
  `tally_scope`) recorded at drop so any `Visit` sees them; `TallyHandle::snapshot()` and `spent()` accessors exist
  (the scan's `unaccounted_ms` needs one); `tally_scope` and `rollup` are declared markers the layer reads. Rollup runs
  layer-side in `on_close`. `pg-span` tests use their own small test layer. No type collides with
  `pg_model::progress::{Mark, PassPhase, Progress}`. `pg-perf` is deleted at the end; its summariser moves to `pg-log`.
- **`pg-log`** = the subscriber side: record schema, layers, filter and reload, files, readers, summariser, watchdog,
  panic hook, install/attach. Only entry points call `pg_log::install`. During migration the new items live under
  `pg_log::pipeline::{Level, Record, ...}` so names do not collide with the old `Level`, `Record`, `path()`; B5 moves
  them up.
- **`pg-platform`** gains (boundaries rule keeps `cfg(windows)` here; Windows inline modules are named `windows`;
  `unsafe` carries `#[expect(.., reason)]`): `AppendFile`; `LiveFile` (a sidecar `<run>.live` held with `File::try_lock`
  on both platforms, the pattern `pg-dbfile`'s lock already uses); `process::stats()` (CPU, working set, private bytes,
  page faults, I/O counters); `process::threads()` (all threads of this process: id, creation time, cumulative CPU;
  Windows: Toolhelp snapshot filtered by owner process, then a transient `OpenThread` + `GetThreadTimes` per thread;
  `GetThreadDescription` only for the top-K; Linux `/proc/self/task/*/stat`, splitting on the last `)`);
  `current_thread_id()`; the local UTC offset; a temp-folder helper (`std::env::temp_dir` is a banned method; the helper
  carries `#[expect]` with a revised reason); streaming and tail readers. New windows-sys features:
  `Win32_System_ProcessStatus`, `Win32_System_Diagnostics_ToolHelp`. Linux implementations exist for each. The UTC
  formatter lives in `pg_model::date::civil` (wasm-safe).
- **`pg-testkit`** gets a generic `capture` on `Registry` (so `tally_here` and pg-span's downcast work): one
  process-global subscriber per test binary, serialised, `Interest::always` with a TRACE hint, routing events by the
  root span id of the event's scope; events from threads with no scope go to the single active capture, so tests filter
  by target plus a test-unique field. `testkit: platform span` (legal; `pg-span` has no testkit dev-dependency, to avoid
  a dev-edge cycle). `pg-log` tests are integration tests under a global default, one scenario per binary.
- `tools/crate-layers.txt` (each edit with its manifest edit): `span: platform` (+`model` if used); `log: model platform
  span`; `testkit: platform span`; `perf` removed; `catalog`, `scan`, `import`, `jobs`, `library`, `render`, `thumbs`,
  `borders`, `crop`, `desktop`, `driver`, `dbfile`, `trace` use `tracing` (and `span` where they bump pulses);
  `catalog` and `app` drop `log`; `desktop` drops `perf`, keeps `log`; `driver` swaps `perf` for `log`. `deny.toml`
  `wrappers`: `tracing-subscriber` for `pg-span`, `pg-log`, `pg-testkit`; `tracing-log` for `pg-log`.
  `tools/boundaries.py`: `tracing_subscriber` only in those crates; `pg_log` runtime calls only in entry points;
  `io::stderr`/`io::stdout` only in an allow-list file, with a test owner like `AnyhowAllowlist` in
  `tools/test_ci_files.py`. Emitters use `tracing::` macros directly (`check_reexports` forbids re-exporting); where the
  source never names `tracing`, `[package.metadata.cargo-machete] ignored` covers it. `pg-jobs` drops `serde_json`.
- **Dependencies** (root `[workspace.dependencies]`): `tracing`; `tracing-subscriber` with `default-features = false`,
  features `std`, `registry`, `env-filter` (`reload` is a module under `std`; features are additive workspace-wide);
  `tracing-log` as a direct dependency. `Cargo.lock` changes in Stage A, `fuzz/Cargo.lock` in Stage E; `eval/*` and the
  wasm crates do not.

### Files

One file per run: `<home>/logs/<start>-<pid>.log` plus its sidecar `<run>.live` (no colons in names), created
**with the first write** (the `session` record, at attach), only if the home directory already exists (`is_dir`; `logs/`
is created with the file; a refused or missing home is never fabricated; `crates/driver/tests/pins.rs` pins that).
`AppendFile`: a held `Arc<File>` opened for append with `share_mode(READ|WRITE)` (no `DELETE`, so Explorer or a cleaner
cannot unlink a live file), written through `impl Write for &File` so the panic hook and the watchdog's fallback can
write without the mutex; one `write_all` per record under a short mutex that guards ordering and the `torn` flag.
A write that fails part-way sets `torn` and the next write starts with `\n`; readers consume only up to the last `\n`
and tolerate NUL runs; no `DirEntry` metadata is trusted for a live file (order by the name's timestamp). No ring,
merge, `Feed`, `file_only`, `seq` or legacy reader (a line that is not a record of this schema is shown as plain text).
Old `gallery.log*` files are left untouched.

**Contention fallback.** A thread that cannot take the writer mutex within 50 ms (a hung log volume) appends to a
fixed-size overflow ring (4096 records, drop-oldest with a count, drained by the next successful writer) instead of
freezing the UI. The watchdog tracks the start time of the current `write_all`; if one has run for more than 5 s it
writes a `log write blocked N s` record to the fallback file under the platform temp folder (a different volume from
the data folder in the common case). The log may be on a different drive from the catalog (`PG_CATALOG_DIR` and
`PG_HOME` are independent), so a hung log volume is a real case, not an "app already stuck" case.

**Liveness oracle** (`Live | Dead | Unknown`): try the sidecar lock; `WouldBlock` is `Live` (the OS releases it on
crash or kill), success is `Dead`, any other error is `Unknown` (skip, never delete). Verdicts combine it with
staleness (`live but silent` when no record for 2x the snapshot interval). `session_end{died}` is appended to a dead
file only by whoever wins an exclusive open of it (two instances cannot both claim it).

**Limits that are not caps on history:** a field value over 64 KiB is replaced by `"<elided N bytes>"` and the record
marked `elided` (largest fields first until the record is under 1 MiB; strict JSON is kept); the tail reader bounds
records (N) and bytes (8 MiB); the pre-attach buffer is bounded by a deadline and a record count; and a **free-space
guard** on the *log's own volume*, polled by the watchdog (free space below `max(10 GiB, 2%)` drops the filter to the
floor, recovers above 1.5x that, logs one `warn`; a volume permanently under the threshold says once that `PG_LOG`
detail is disabled). **Retention** per decision 1 above.

### Record (strict JSON lines)

`t` (ms UTC, write time), `mono_ms` (an `Instant` anchored at install, not wall-clock `clock::process_age_ms`), `level`,
`target`, `thread`, `lane`, `span` (path), `msg`, `fields`, `kind` (`event`/`begin`/`end`/`snapshot`/`session`/
`session_end`), `sid`/`parent_sid` (monotonic numbers we assign; registry ids are recycled); on `end`: `dur_ms` (creation
to close, wall), `self_ms`, `thread_ms`, `items`, `bytes`, `failed`, `paused_ms`, tallies and rolled-up tallies. `lane`
is copied from the nearest ancestor that has one. `level` is a new `pg_log::Level` (`error`, `warn`, `info`, `debug`,
`trace`); the inbox's `notice::Level` stays untouched and maps one way in. The `session` record carries build, data
folder, pid, process creation time, start and the local UTC offset (the viewer shows local time from it); a clean exit
writes `session_end`. `begin` is written at span creation. Logs contain local paths and are not to be shared raw
(`LOGGING.md`); no URL query, cookie or token is ever put in a field.

### Layers and filter

- One **file layer** (`Filtered`; *all* bookkeeping inside it: a bare layer anywhere demotes every callsite to
  `sometimes` and the global max level to TRACE) filtered by `floor ∪ PG_LOG`. The floor is a custom `Filter` (targets
  starting `pg_` and the `gallery` binary at `info`+, everything else at `warn`+; `callsite_enabled` and
  `max_level_hint(INFO)` implemented) unioned with an `EnvFilter` from `EnvFilter::builder().parse` (an invalid
  directive discards the whole string, keeps the floor, logs one `warn`). The union forwards `on_new_span`/`on_enter`/
  `on_exit`/`on_close`/`on_record` to the `EnvFilter` and reports `never` only when both sides do. Behind a `reload`
  handle held through a type-erased closure; the closure also calls `log::set_max_level` and `pg_span::set_timing`.
  A reload affects only spans created afterwards. The reload wrapper takes a read lock in span-lifecycle callbacks; its
  contention at 24 to 48 threads is in the Stage B benchmark (fallback: a custom `Filter` over an atomically swapped
  `EnvFilter`).
- The **stderr layer** (driver only; an `Option<Layer>` so both stacks have one type) handles *events only* (`info`+ by
  default, `PG_LOG`/`--log-filter` override) and never enables spans, so span enablement is the file layer's alone and
  `tally_here`'s unfiltered registry lookup always lands on a span the file layer wrote. The viewer's own target is
  excluded from the file layer.
- `LogTracer::init()` once, under the same `OnceLock` as `set_global_default` (install is idempotent and owns the reload
  handle and buffer). Bridged `log` records carry callsite target `log`; the layer writes `normalized_metadata()`
  targets, the floor puts third-party records at `warn`+, and **`PG_LOG` cannot raise third-party (`ureq`,
  `native-tls`) detail** (documented; this also keeps header-level HTTP output out of the log).
- **Install and attach.** `install` runs first in `pg_desktop::run` (before `pg_stage_main`), installs the panic hook, and
  buffers records in one `Mutex<State>` (`Buffering | Attached | Detached`; flush-then-switch is atomic under that lock;
  **nothing inside `attach` may emit**). **`attach` happens as soon as the home directory exists, before the catalog
  opens** (migration and rebuild are plausible multi-hour steps). In the driver, `Headless::open` (which creates the
  home and opens the catalog in one call) is split into a home step and a catalog step so attach lands between. On a
  first run the home is created inside `App::open`, so `attach` is idempotently retried after it and from `fatal()` and
  the drop guard. `Attach::Later` (every command that opens a home) buffers until attach or a 60 s deadline (checked by
  the watchdog tick and the next record) or 10 000 records; after that the state is `Detached` and `warn`+ records go to
  a fallback file under `<platform temp>/pg-gallery-fallback/` (files over 7 days old are removed at install). A late
  attach moves `Detached` to `Attached`, writes one `warn` with the dropped count, and does not copy the fallback.
  `Attach::Never` (`borders` and the read-only `log` readers) buffers nothing. At exit an unattached buffer is dropped
  unless it holds a `warn`/`error` (then it goes to the fallback file). Records made before `install` are dropped (nothing
  logs there today).
- **Panic hook.** `pg-log` owns the one hook and exposes `on_panic(callback)`; `panic_log` registers its UI callback
  instead of calling `take_hook` (the old hook is replaced in B4 at the entry-point switch, so two hooks never run).
  The hook `try_lock`s the writer mutex (a poll loop; std has no timed lock) and writes through the `&File` anyway, covering
  a panic inside a layer callback, before attach (to the fallback file, marked so it is not duplicated), and across an
  `extern "C"` boundary (the process aborts after the hook; no `session_end`; a test covers it). `session_end` and the
  flush come from a drop guard at the top of `run()` (every return path, ordered after `app::shutdown`) and the
  driver's `main`; `end` records may follow `session_end`, so `log open` checks presence, not position.
- **No re-entry.** Layer callbacks and the write-failure callback emit **no** `tracing` events (a nested event clobbers
  the per-thread filter state); a write failure is posted to a queue and reported by the watchdog thread (the window posts
  a notice, the driver prints to stderr). Callbacks are panic-free, use `PoisonError::into_inner`, never nest extension
  locks, and a debug assertion guards re-entry; nothing emits while holding `extensions_mut()`. The layer keeps its own
  per-thread frame stack in std `thread_local!` with `Drop` (not the `thread_local` crate the registry uses, which
  recycles a dead thread's stack to a new thread): recursive enter, non-LIFO exit, `try_with` at teardown, depth cap and a
  flag for a frame on the stack over 1 h.

### Spans, tallies, pulses

- `dur_ms` runs creation to close; `end` is written on the last clone drop; `self_ms` is per-thread busy time (children
  charged only if entered on the same thread); `thread_ms` is the cross-thread sum.
- **Movement lives on threads and flows to spans.** Each thread has a cache-line-padded `Pulse` slot (`Arc`, in a std
  `thread_local!` and a registry the watchdog clones out of under the lock before reading) holding the OS thread id and
  creation time, `loop_progress` and `sql_ticks` (single-writer relaxed counters: `store(load()+1)`), `note`,
  `in_sql_since`, and idle/paused/parked depths. Every emitter bump (`advance`, tally count/items, `in_statement`) bumps
  `loop_progress`; the SQLite handler bumps `sql_ticks`. The layer keeps a live-span table
  `sid -> {parent_sid, name, lane, entered, first_entered, last_moved}`. `last_moved` is credited to a thread's innermost
  *enabled* entered span and every tree ancestor (a) when the thread's counter changed at a tick, (b) on `on_enter` and
  `on_exit` themselves, and (c) in `on_exit` and the slot's `Drop`, which flush an unattributed counter first, so a
  short-lived worker that exits between two ticks is never lost; `first_entered` initialises `last_moved`. Movement
  survives spans that the filter disabled because the *thread* bumps. A span that adopts a leaked or never-entered
  context is reported `unattributed` in the snapshot, and the coverage tests assert none.
- **`adopt(&Span)`** holds an `EnteredSpan` in a thread-local until the thread ends. Threads spawned inside
  `pg-dedup` (`crates/dedup/src/join.rs`, store build and team) and `crates/catalog/src/work.rs` `split_scan` call it from the
  `start` closure their caller passes; pairs.rs's `control` closure also calls `pg_span::tick()`. Without it the pairing span
  would read as stalled every 120 s.
- `TallyHandle` = `(Arc<TallyData>, Span clone)`; **the registry extension stores only `Arc<TallyData>`** (a handle in the
  extension would be a reference cycle: no `end`). Insertion: `span.with_subscriber(|(id, dispatch)|
  dispatch.downcast_ref::<Registry>())` and `get_mut`/push, never a second `insert` (it panics). A disabled span hands out
  an inert handle that still bumps the thread's pulse. **Timing classes are listed per tally:** per-folder and per-batch
  tallies always time; per-file and per-row ones (the five render stages, pair.rs `query`/`write`/`clear` per fresh row,
  `scan.volume_probe` per foreign-device entry) count always and time only under `pg_span::set_timing(true)` (any debug
  directive). Render tallies are passed as a borrowed `&RenderTallies` argument per call with an inert default for the UI
  providers, and are **never stored in the pooled `Maker`** (it would pin `pass.thumbs` open). The scan's 12 tallies
  become one `WalkTallies` struct created with the `scan.walk` span and passed by reference (about 8 signatures change);
  pair.rs's `Steps::new()` moves after its tier span.
- `TX_WAIT`/`TX_HOLD`/`TX_COMMIT` (called from `Catalog::write_transaction` everywhere, replacing `attach_tx`/`tx_mark`)
  use `pg_span::tally_here("catalog.tx.wait")`, crediting the nearest enabled `tally_scope` ancestor; tallies flagged
  `rollup` are added to every ancestor's totals at child close (`pass.scan` keeps including pairing's and
  `mark_missing`'s transactions). A thread with no span counts nothing (the inbox writer, the window thread). `begin()`
  records a per-database "write lock held by <pulse ref, since t>" marker, cleared by a `Drop` guard in `WriteTx` (also on
  rollback), resolved to a span path by the watchdog; a holder in another process is reported "unknown (other process)".
- A layer-side flag marks spans alive but not entered for over 10 min as `lingering` (a clone kept in a long-lived
  structure pins its ancestors open; known holders: the pooled `Maker` (now excluded), `PhaseGuard`, any stored `Span`).
- Deleted: the 28 static `Tally`s, `Mark`, `attach_since`, `attach_tx`, `tx_mark`, `pg_perf::{enabled, record, capture,
  open, env_path}`, `PROGRAM`, `PERF_FILE_CAP`. The five `pairing.*` `record` calls become tallies on the pairing span.
  The pipeline's ~20-key `json!` report becomes one typed `pipeline.report` event (checked for macro recursion limits in
  the probe) with the verdict computed where the data is.
- **`Control` hook.** `Control::add` and `set_done` (the funnel `Control::update`, a `Watch<Running>` mutex plus throttled
  notice thread, kept for the status bar) also bump the thread's pulse; its checkpoint waits are wrapped in `paused()`.
  `PhaseGuard` holds an *entered* span (it is `!Send` already). `Reader::note(bytes)` ticks.
- **Blocking waits** are marked next to the existing `Clock::add(waiting)` meters (the meter returns a guard that also holds
  the flag): `idle()` for channel `recv`/`send`, `Pool::take`'s two condvar waits, the CPU-permit wait, the reader gate,
  `hand_over`, the sampler's `ending.wait`, `wait_idle`, `JoinHandle::join` and the end of `thread::scope`; `parked()`
  for `begin_round`'s wait under holds or `blocked()` (a removal's park on an offline volume can last hours).
- **`spawn_scoped` is fallible.** Per site: scan `spawn_worker` falls back to listing inline (today's behaviour when no
  worker was taken); readers/workers continue with fewer and error only at zero; the sampler is skipped; the pipeline
  writer returns a pass error; the pairs and `split_scan` threads run serially or return an error.
- Gauges (`pg_span::gauge(name, fn)`, registered idempotently at runner start): catalog, `-wal` and thumbs database sizes
  (`Catalog::wal_bytes()` exists), the write connections' page cache, `catalog.cache_used` (the sum of
  `SQLITE_DBSTATUS_CACHE_USED`, read on the connection's own thread when each write commit begins: `pg_dbfile::cache_used`,
  registered by each open `Catalog`; `sqlite3_memory_used` is not registered, since the build turns the memory statistics
  off and it would read 0), the walk's atomic counts of `seen` and `scan_seen` rows (never `count(*)`), and process
  private bytes. A multi-hour round grows the WAL because `wal_autocheckpoint = 0` and `checkpoint_passive` runs at the end
  of the lane's round (other callers exist: `checkpoint_if_wal_over`, removals, the writeback drain).

### Stall diagnosis, always on (the part that fixes the incident)

1. **Loops bump pulses; they emit nothing**, including the scan's per-entry loop through the existing `beat` and every
   long loop named in Stage C; `note` where useful (the scan's current folder); `total` where known in O(1) (the walk's own
   count of fresh rows for the rebind tiers, the folder count for `mark_missing`, the count for `pending_import`). No
   throttle, so lanes cannot starve each other and tests do not depend on order.
2. **The watchdog (in `pg-log`) writes the records** from live atomics, as a pure `step(now, inputs)` with injectable
   `T`, intervals, clock, CPU/I-O source, free-space reader. A `snapshot` every 30 s while any span with a `lane`
   (lane/pass spans) is entered or the process used over about half a core for two ticks (UI request spans do not
   trigger it): each entered span grouped by `sid` (name, `lane`, thread count, up to 8 threads **ranked least recently
   moved**, with name, note, `in_sql`, CPU delta, moved), age, `total`, rate now and trailing peak, tallies, items,
   paused/parked, `unattributed`, `lingering`; plus `process::stats()`, the **top-K threads by CPU delta across all
   threads** (keyed by `(tid, creation time)`, so a thread burning CPU in code with no entered span is still named),
   the gauges and the write-lock holder. With nothing entered and an idle process: one `alive` snapshot every 10 minutes;
   when stuck, every 5 minutes. A tick that overshoots 2x its interval writes a `watchdog.overshoot dt=...` record and
   resets baselines (suspend/resume; it cannot tell a starved watchdog apart).
3. **Stall means no movement in the subtree.** `quiet = now - last_moved(S)` (tree-propagated). Once `quiet >= T`
   (default 120 s), over S's subtree threads: if **any** thread is in `paused()` or `parked()` the span is exempt (a user
   pause stops readers while workers and the writer wait idle: that is not a deadlock); if all threads are idle and
   none is paused it warns `stalled (all idle)`; otherwise by the process deltas: CPU about 0 **and** I/O bytes about
   0 **and** page faults flat is `warn stalled`; I/O or faults moving is `info blocked in I/O, progressing`; CPU high is
   `info busy-quiet`, promoted to `warn` after 30 min. SQL: if only `sql_ticks` moved while `loop_progress` has been flat
   for 10 min the verdict is `info busy-in-sql` (a quadratic statement ticks forever, so this is where it is caught),
   `warn` after 60 min. **Straggler rule:** any non-idle, non-paused thread with no movement for 15 min warns regardless of
   its siblings (one hung worker among 23 healthy ones). No name exemption: long healthy ancestors never warn because
   descendants move; an ancestor with nothing moving does, so stalls in code with no child span (`checkpoint_passive`,
   `after_pairing`) are caught. Each warn carries the innermost span per thread, the CPU/I-O deltas, `note`, `in_sql`
   and age, the write-lock holder, and repeats at most every 5 minutes.
4. **SQLite single statements.** One helper `install_progress(conn, cancel: Option<..>)` in `pg-dbfile` is called from
   **every** open site: `Catalog::prepare` and rebuild (so migration is covered), `read_only`, `FolderRowReader`, the
   fixtures, and `pg-thumbcache`'s connection. It keeps the existing cancel granularity (every 1000 VM steps;
   `cancelled_until_cleared` and the grid reader) and calls `pg_span::tick()` on every 100th invocation; `cancel_when`
   re-installs the composed handler (SQLite allows one). Known long statements run under `in_statement("seen_volumes")`
   etc. (sets the note and `in_sql_age_ms`). **The handler fires only from VDBE jump opcodes** (`OP_Goto`, `OP_Next`
   and its Prev/SorterNext forms, `OP_Program`, `OP_VNext`, `OP_IntegrityCk`, `OP_Count`'s end, and at step return) and
   in parts of the planner. **Not covered:** `count(*)`'s B-tree walk, `DELETE FROM t` with no `WHERE` (`OP_Clear`:
   `DELETE FROM temp.scan_seen`), `OP_Destroy`, `OP_ParseSchema`, the sorter's final merge, commit and WAL writes of a
   large transaction, virtual-table internals, WAL checkpoint, and the busy-handler wait for the write lock. For those the
   verdict is "busy in statement X, no steps" (CPU high) or "waiting for the write lock held by Y" (CPU about 0).
5. **Restart story.** At startup, off the critical path, for every run file without `session_end` whose oracle
   says `Dead`, the last `snapshot` is read (a chunked backward scan bounded to 1 GiB, shared with `log open`), one
   `warn` per file says "previous run ended with these spans open", and `session_end{died}` is appended (exclusive-open
   claim). `pg-driver log open <file>` prints the last snapshot and a verdict: running (progressing, stalled,
   busy-quiet, idle), live but silent, ended cleanly or died, with ages against the last record's write time.
6. **Floor volume does not scale with the library.** Snapshots are about 3 to 6 MB an hour at 4 to 8 lanes. A lane
   whose round has failed three times in a row creates its round/pass spans at `debug` until it succeeds or its state
   changes (two callsites chosen by a `match`), with a `repeated=N` info record every 10 minutes and a `warn` at the 1st,
   10th and 100th failure; scan `unreadable` and refused-mount warns are the first 20 per scan then counted; `write_batch`
   lock-wait warns the first 5 per scan; leaf libraries warn once per failure class per pass with a count;
   `pending.*` events with count 0 are debug.

### Conventions

Module-path targets everywhere; the inbox's dynamic source becomes a `source` field. Levels: `info` for round, pass,
scan, `scan.walk`, `scan.after`, `pending.*` (count > 0), the rebind span and its tiers, `.ambiguous`, `.close`,
`mark_missing` and its read/write/sweep, `thumbs.finish`, pipeline, `phase.*`, `cmd.driver.run`, snapshots, failure
classes; `debug` for batches, waits over 5 s, tuner decisions, `scan.setup`, `round.open`, `thumbs.setup`, `pairing.probe`,
`pair_after_scan.setup`; `trace` per folder and per file. Names are dotted `<area>.<step>` (the old-to-new mapping is
part of `LOGGING.md`; no `role` field; spans needing attribution carry a declared `pass`; a lease-lost restart count is
a `restarts` field). Typed fields only; the level is a five-arm `match` where it is runtime; `#[instrument]` only with
`skip_all`. The inbox's `post(Notice)` keeps its typed API and database writer but emits one event whose fields carry
the notice; the file layer writes the line on the caller's thread before `post` queues the commit (log-before-commit
holds with one emission path). Every spawned thread is named (`lane-N-<role>`, kept within Linux's 15-byte limit).
`pg-driver --log-filter <directives>` (the desktop's existing `--log=1` opens the panel and is left alone; `PG_LOG`
covers the window).

### `pg-trace`

`pg_trace` gains a `tracing` dependency. The `pg_stage_*` functions stay markers: each stores a cheap `Instant`
(first occurrence only, including `round_done`, `tree_shown`, `list_shown`; no syscall, no I/O) in a static table; one
anchor (`Instant` plus `process_age_ms`) is taken at install, outside the SDE/Pin window. `pg_trace::report()` after
`ready` emits one `startup` info event with stage times from process creation; the `round_done` caller emits its own.
`set_sink`, `print_stage`, `trace::install`, `PG_TRACE`, and the crate's `stages_reach_the_sink_by_their_names` test are
rewritten or removed; `crates/desktop/src/trace.rs` is rewritten.

## Stages (the workspace builds at every step: old APIs go last)

**Stage A, foundation.** A1 workspace deps; the `pg-span` skeleton (so `Cargo.lock` changes here); a throwaway probe
that compiles tracing macros (including a 26-field event) under the repo's `-D warnings` lints and checks `Option<Filtered>`
keeps the INFO hint, `Registry` downcast through `Layered`/`Filtered`, the `Or` filter's callsite interest, and `cargo deny`
licences. A2 `pg-platform` additions with tests (tail with a torn line and an injected NUL run; the sidecar oracle's three
outcomes and a child process killed holding it; the append handle's share flags and delete-refused; a child killed
mid-write; `process::stats`; `process::threads` on named threads with loose CPU thresholds and tid reuse). A3 `Var::Log`
in `crates/platform/src/env.rs` (variant, `name()`, `VARS` row `Kind::Text`/`Reader::App` in the field order
`REGISTERED_SPEC` needs, the registration test array, the `Kind::Text` doc, the env tests that use `Var::Trace` as the
flag example move to `Var::Dev`), `.env.example`, `crates/README.md`; `Var::Trace` and `Var::PerfLog` stay until B5.

**Stage B, the switch.** B1 `pg-span` complete with its own tests. B2 the new `pg-log` modules (under
`pg_log::pipeline`) with the **exit benchmark** in `crates/log/examples/write_cost.rs`: mean synchronous `write_all` per
record at most 50 µs and p99 at most 1 ms on the calling (UI) thread, with and without an open write transaction; the
reload wrapper at 24 to 48 threads; disabled and enabled callsite cost; span create/close with the live-span table;
`tally_here` per transaction; the pulse bump in the scan per-entry loop. If the write fails the thresholds the fallback is
a lossless bounded queue with backpressure; the benchmark is re-run after B4, where the cost lands. B3 `pg-testkit`
capture. **B4 migrates crate by crate, each step building**, old API still present: `pg-dbfile` (`install_progress`) →
`pg-catalog` (`tally_here` beside the old `TX_*` statics, its 8 log sites, the open sites) → `scan`, `import`, `thumbs`,
`borders`, `crop` (flipping their `attach_tx`/`tx_mark` callers and span sites) → `jobs` (the `Control` hook, guards, the
`phase.*` `match` of literals, the pipeline's waits and thread context: capture `Span::current()` and enter it in every
spawned closure; the 9 sites plus the `adopt` closures) → `render` (borrowed `RenderTallies`) → `library` → `app` (82
log sites: desktop about 39, app 35, catalog 8; the inbox) → `desktop` (`pg_desktop::run`: install, attach, `fatal()` and
`alert::error_box` use `pg_log::current_path()`, the drop guard; `panic_log` becomes the `on_panic` callback;
`yandex.rs`; **a minimal log viewer on the new file** (the tail window of the current run, last 5000 records and 4 MiB,
followed by offset; `log_model.rs`, `bridges/log_model_state.rs` lose `subscribe`/`Feed`/`RING_RECORDS`/`seq` keying so
`pg-desktop` still builds and the panel still works)) → `driver` (`Headless::open` split, attach modes, `--log-filter`,
the drop guard, **`log summary` moved here** so `--perf` can go) → `pg-trace`. The 6 `capture` tests (`catalog/src/pair.rs`,
`jobs/src/control.rs` x2, `library/src/runner.rs` x2, `scan/src/lib.rs`) and the 3 `subscribe` tests (`images.rs` x2,
`inbox.rs`) are redesigned to assert on target and fields; `crates/driver/tests/pins.rs::a_pinned_reader_count_is_the_one_the_pipeline_reads_with`
is rewritten against the run file and `pipeline.report`; `crates/library/src/layout.rs` (`logs_dir`, its four `gallery.log`
assertions). B5 delete the old `pg-log` API, `pg-perf`, `Var::Trace`, `Var::PerfLog`, `--perf`, `PG_TRACE`, the old statics,
**and in the same step every doc and tool that names them** so `tools/check_doc_refs.py` and `just lint` stay green:
`docs/plans/OPEN_ITEMS.md` (live), `docs/reference/{PROFILING,REFACTOR_MEASUREMENTS,NOTIFICATIONS_DESIGN}.md` (rewritten in
place, the retention decision line updated), `docs/reference/README.md` (indexes files; entry required), `crates/README.md`
(the `perf`/`log` entries, `pg-driver perf`, the `PG_TRACE` flag example, layering sentences), `tools/README.md`,
`tools/readers_sweep.ps1`, `.env.example`, `crates/app/src/config.rs` and `LogPanel.qml` header comments, `crates/desktop/src/trace.rs`, the
`C:\gallery.log` strings in `crates/wording/src/lib.rs` tests, about 35 Rust doc comments and intra-doc links that say "perf log". **Stage B ends green** for every crate including
`pg-desktop` and the `gallery` binary.

**Stage C, instrument the incident path and the commands.** Rule: each pass has a `pass.*` span, a `pending` event (count
> 0), pulses and totals on every long loop, debug events per batch, failures by class, end stats.

- `crates/scan/src/lib.rs`: refusal; setup and `begin_scan` (holder on `Busy`); the walk pulse, `note` (current folder),
  per-entry `beat`, per-folder trace and skips; `checkpoint` stop (info) and `Paused` (debug); `take` waits over 5 s with
  worker progress; `worker` start/end and the silent `FolderRowReader::open` failure (warn); `write_batch`; lease
  trouble, the `Removed`/`LeaseLost`/`Failed` classification and `restarts`; final stats.
- Post-walk: the rebind span and tiers in `crates/catalog/src/pair.rs` (`in_batches` pulse with the O(1) total, `seen_volumes`
  and the close `count(*)` under `in_statement`, a pulse in the `ambiguous` tail loop); `mark_missing` read, **write loop**
  and sweep in `crates/catalog/src/roots.rs` (pulse per folder; the `DELETE FROM temp.scan_seen` under `in_statement`);
  `checkpoint_passive` and `after_pairing` (its sequential `forget_replaced` loop gets a pulse and total) in
  `crates/library/src/{lane,passes}.rs`.
- `crates/import/src/lib.rs`, `crates/catalog/src/work.rs`: `pending_import` (the count event before the main query;
  pulse in `work_list_mapped`); `store` per batch; `crates/import/src/pairs.rs` (load, join through `control`, store).
- `crates/jobs/src/pipeline.rs`: start/end, a `pipeline.write` span on the writer thread, spans entered on scan workers,
  readers and workers, oldest-item age for reads **and** process, tuner decisions (the `on_tuning` hook in
  `crates/app/src/app.rs` becomes the event).
- `crates/library/src/{lane,passes,coordinator,inner}.rs`: round (lane, mask, volumes, `Step`, duration, `failures`,
  the repeated-failure demotion), each pass, wake reason, backoff, lane create/retire, `Scans::run` outcomes;
  `walk_busy` retries at debug; the thumbs `pending` query.
- **The window's refresh path after `Change::Scanned`/`Change::Round`** (the grid and folder tree re-reads: `crates/app`
  request paths, `list_grid`, the tree providers in `crates/desktop`), thread names for every spawned thread, and
  `Catalog::open` migration and rebuild (an info span, progress via `install_progress`).
- `pg-driver log open|summary|tail <file>`.

**Stage D, the full log viewer.** On top of B4's tail viewer: a windowed model by **byte offset** bounded by records
(about 5000) and bytes (4 MiB), anchored at an offset resynced to the previous `\n`; paging to adjacent windows without a
`contentY` jump; Home/End/Page keys intercepted; a custom byte-fraction scroll bar; total unknown or approximate;
`snapshot` records hidden by default; a **run selector** (so the window can open the previous run's file) and "delete older
runs" (skips non-`Dead` files); selection by offset (below 2^53); local time from the session record's UTC offset;
`pump::deliver`/`pump::start` for the reader thread. `crates/wording/locales/en/ui.ftl` (`ui-log-level-*` for five
levels, the level filter, verbosity, run selector, delete older runs; the `words.rs` unused-id test),
`crates/desktop/tests/qml/tst_log_panel.qml` and `stubs/pg/gallery/LogModel.qml`, a session-only verbosity control via
`set_filter`. Rewrite `tools/shots/shot.log` and record a new reference with `compare_shots.py --record <rev>` (references
are per-commit; ask before any windowed run).

**Stage E, instrument everything else.** `crates/dbfile`, `crates/dedup` (through closures only), `crates/query`,
`crates/yandex`, `crates/platform` (listing, locks), the rest of `crates/app` and `crates/desktop`, thumbs, placeholders,
hashes, borders, crop, cut, removals, writeback, thumbnail cache, and the leaf libraries (`codec`, `container`, `metadata`,
`analysis`, `exiftool`, `render`, `video`, `edit`): `trace` for per-file decisions, `warn` once per failure class with a
count (changes `fuzz/Cargo.lock`; fuzz targets run with no subscriber).

**Stage F, docs and enforcement.** New `docs/reference/LOGGING.md` (pipeline, record, levels, targets, name mapping,
field registry, `PG_LOG`, reading a file, privacy and what to share, what the SQLite handler cannot see, retention, and
how to take a process dump when a `busy-quiet` warn names no code). `tools/perf_check.py --budgets` with a new budgets
file for the intended callgrind change (`docs/perf/budgets.json` is a record of an earlier milestone; CI does not run
`just perf`). Records under `docs/plans` and `docs/webclient` are left alone; live docs cite symbols, never `path:line`.

## Constraints that apply throughout

`missing_docs` warn, `-D warnings`; `print_stderr`/`print_stdout` denied; `as_conversions` and the cast lints denied
(the probe shows whether macro expansions trip them); `HashMap`/`HashSet`/`RandomState` banned (use `BTreeMap`);
`SystemTime::now` and `std::env::temp_dir` banned (use `pg_platform::clock` and the platform helper); `#![forbid(unsafe_code)]`
where there is none; no `pub use` re-exports of another crate's items; `cargo machete`; `cargo doc -D warnings`;
`tools/boundaries.py`, `tools/crate-layers.txt`; `PG_LOG` read through `env::read` only. A test-only `fault` seam, if any is
added, needs `tools/check_feature_coverage.py` and the `Justfile` feature lists. The bounded-memory rule: nothing here
grows with library size (the watchdog tables are sized by threads and spans in flight; the overflow ring, buffers and
windows are fixed constants); there are no memory caps or budget knobs. File edits use Edit/Write, not scripts; no new
branches (work on `main`); python tools run under 3.13 via uv, cargo under PowerShell.

## Verification

1. Unit and integration tests per stage; the rebuilt capture-based tests; `tools/test_ci_files.py` registry checks.
2. Batch builds and tests at the end of each stage (not after each edit), natively on Windows (`PG_QT_DIR` set; no static
   Qt build; ask before anything long): `cargo check`, `clippy -D warnings`, `cargo test` for platform, span, log,
   testkit, dbfile, scan, import, jobs, library, catalog, app, driver, desktop, gallery, then the relevant parts of
   `just lint` and `cargo deny` (root and `fuzz/`). The Linux-only code (`/proc`, `flock`) compiles only in the `pg-dev`
   container: run the affected step there before pushing; a failure is rerun as that one step.
3. **Stall tests that can detect the incident (no new fault seams; `pg-driver/fault` only injects writer failures):** the
   watchdog `step` driven with synthetic pulses and injected CPU/I-O sources and clock: a moving subtree never warns; an
   ancestor with nothing moving warns; one paused thread exempts the span; all idle (none paused) warns; stalled vs
   blocked-in-I/O vs busy-quiet vs busy-in-sql verdicts; the straggler rule; the suspend rule and the overshoot record;
   a worker that exits between ticks still credits its ancestors; a span disabled by the filter still shows movement; a
   span re-entered briefly each second never stalls; real spawned-thread tests only for grouping by `sid` and the `idle()`
   exemption. A write lock held by a second catalog connection in this process asserts the lock-holder note (the holder's pulse and the
   time it began), and the waiter's wait tally records the wait. A lock held by another process is reported as "unknown (other
   process)" (see the watchdog's holder text above): SQLite does not report its holder, so the waiter's wait is the only
   evidence the design has of it.
   **Instrumentation-coverage tests** run each real long loop (`mark_missing` read and write, `in_batches`,
   `work_list_mapped`, the walk, `store`, `after_pairing`, the pairs join on its `adopt`ed threads) on a scratch catalog,
   reading pulses through a pg-span accessor (all pulses, including team threads), asserting strictly increasing values
   and zero `unattributed`; one test per spawn site that a bump on that thread resolves to the intended pass span.
   Tests for `in_statement` and the progress handler (cancel latency unchanged at 1000 steps; the coverage list), the
   previous-run check (not-newest file, two instances claiming `died`, driver run, reported once), `log open` verdicts
   (running, idle, live but silent, ended, died), the free-space guard (injected reader, hysteresis), lazy creation and a
   missing home, the attach state machine (modes, deadline, late attach with dropped count, exit with an unattached
   buffer, panic before attach, no duplicate), failing-round demotion, rollup into `pass.scan`, snapshot size at 4096
   threads, a busy process with no span entered, summary parity with the old `perf` table, the contention fallback with a
   blocked writer.
4. Windows tests: share flags, a delete refused on a live file, a child killed mid-write and holding the sidecar, an injected
   NUL tail, a failed write and the `torn` recovery, a read-only home, two instances and the driver on one home, a single
   panic record, a panic across an `extern "C"` boundary, a Qt/native-created thread calling into Rust.
5. End to end on a scratch catalog (never `D:/PhotoGallery`; `PG_HOME`, `PG_CATALOG_DIR`, `PG_PREFS` on scratch paths): a
   synthetic tree; `pg-driver run --log-filter "pg_scan=debug,pg_import=debug,pg_catalog=debug"`; check the begin/end
   sequence, snapshots, `log summary`, and `log open` on a killed run; then `gallery.exe` on a scratch home with
   `QT_QPA_PLATFORM=offscreen`: the run file fills live and verbosity raises detail. Ask before any windowed run.
6. Cost: the Stage B benchmark, re-run after B4, then the catalog and scan benches in `crates/bench` before and after at
   the info floor (the new baseline) and with debug on for one crate; the catalog bench gate covers the progress handler
   now on every connection. `watch_holds` is test-only, so production has no hold-time guard and the measurement is the
   guard (UI-thread p99 write latency is an exit criterion).

## Risks

- Stage B is large; it is ordered crate by crate so each step builds, old APIs go last, and the docs and tools that name
  them change in the same step.
- Per-record NTFS append cost under real-time antivirus is unmeasured until the Stage B benchmark.
- The watchdog's classifier (T, the CPU/I-O thresholds, the straggler and busy-in-sql timers) is tuned by tests and one
  real run; thresholds are constants in `WatchdogConfig`.
- Whether QPC-based `Instant` counts suspend time on this Windows build is unverified; the overshoot rule covers it.
- `GetThreadTimes` has timer-tick resolution; tests use an injected CPU source, and the real source is tested loosely.

## Findings outside this plan (reported, not fixed here)

- The scan walk's `seen: BTreeSet<FileIdentity>` (`crates/scan/src/lib.rs`) and the in-memory `temp.scan_seen` TEMP table
  (`temp_store = MEMORY`, `crates/catalog/src/schema.rs`) grow with library size, which breaks the bounded-memory rule and
  is a strong candidate for the 4 GB working set; `DELETE FROM temp.scan_seen` runs over all rows at each walk start and
  end (dropping the table would be O(1) and is invisible to the SQLite progress handler). The plan makes both observable.
- `wal_autocheckpoint = 0` with `checkpoint_passive` mostly at the end of a round: a multi-hour round grows the WAL and
  slows every read (a candidate for "one core, no disk"; the plan adds WAL size and I/O counters to the snapshot).
- `pending_import` reserves capacity for, and then materialises, every pending item before the phase begins.
- Tier 2 pairing opens a write transaction per batch even when `unseen` is empty (one check before the loop); the
  pairing's `deleted_ids`/`replaced_ids`, `mark_missing`'s `unseen` `Vec` and `folders_under` grow with the library.
- `watch_holds` (write-lock hold assertions) exists only in tests and the `fixture` feature.
- Catalog `begin()` only retries when a thread has a `Patience`; elsewhere a held write lock fails a pass after 5 s and
  the round backs off.
