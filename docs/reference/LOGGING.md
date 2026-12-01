# Logging

The app and the driver write one always-on log file per run. It records which step the run is in, whether the run is
moving, and what the process is doing (CPU, I/O, blocked), so a stall can be read after the fact without anything having
been switched on beforehand. `PG_LOG` raises the detail; it never switches the log on. The design and its decisions were in the logging plan, which is complete and removed; it is in git history up to commit
`4edbffab`. This file is the reference for what the code does now.

## Pipeline

Four parts, in this order:

1. **Emitters.** The crates that do the work call `tracing`'s macros directly (`tracing::info!`, `tracing::warn!`, and so
   on) and open spans with `pg_span::pg_span!`, which declares the standard counters (`items`, `bytes`, `failed`,
   `paused_ms`, `total`) on top of `tracing::span!`. The crate `span` (`pg-span`) also holds the things `tracing` lacks:
   the per-thread movement counters (`pulse`: `tick`, `idle`, `paused`, `parked`, `in_statement`, `note`), tallies
   (`tally_here`, `tally_timer`: a step repeated many times, totalled and attached to the span that owns it), gauges
   (`gauge`: named numbers the watchdog reads), and `adopt`, which keeps a span entered on a thread spawned inside it.
   Emitters never write a record and never open a file. Loops call `tick` and emit nothing.
2. **The subscriber.** The crate `log` (`pg-log`), in its `pipeline` module, is the only place that installs a
   `tracing` subscriber. `pg_log::pipeline::install` runs first in each entry point (the desktop's `pg_desktop::run`,
   the driver's `main`, which calls `pg_log::pipeline::install_with_console`): it installs the panic hook, the `log`
   bridge and the watchdog thread, and buffers records until the run file can be opened. `pg_log::pipeline::attach`
   opens the run file as soon as the home folder exists, before the catalog opens; once it has, the start-up pass starts
   on its own thread (`pg-restart`, see "Retention"). `pg_log::pipeline::shutdown` ends the run, then waits up to 2 s for
   that pass, so a process that exits right after it has marked its dead runs. `pg_log::pipeline::set_filter` replaces
   the detail filter for the rest of the session.
3. **The watchdog.** A thread in `pg-log` (`pipeline::watch` and `pipeline::driver`) reads the live counters every few
   seconds and writes the records that describe a run's state: `snapshot`s and stall verdicts. Its classifier is a pure
   function of the readings, so its thresholds are tested without a clock. The start-up pass (the retention sweep and the
   restart story, see "Retention") is not the watchdog's: it runs on its own thread, so a short command gets it too.
4. **The file layers.** One file layer writes every record that passes the filter to the run file, one `write_all` per
   record under a short mutex (`pipeline::file`). A contended writer does not wait: it appends to a fixed overflow ring
   of 4096 records, and the next successful writer drains it. The driver adds a console layer: admitted events, one line each, to
   stderr (`info` and above by default; `PG_LOG` and `--log-filter` change it; it never enables a span). The desktop has
   no console. The panic hook writes through the file without the mutex, so a panic
   inside a layer callback still reaches the file.

A run's file is `<home>/logs/<start>-<pid>.log`, with a sidecar `<run>.live` that the process holds locked while it runs.
The file is created with its first write (the `session` record), and only if the home folder already exists: a missing
home is never fabricated. Old `gallery.log` files are not read and not removed.

No layer callback emits a record (a nested event would disturb the per-thread filter state). A write failure is queued
and reported by the watchdog thread.

## The record

One record is one strict JSON object on one line (`pipeline::record`). Every line has the same keys:

| Key                 | Meaning                                                                                                                                                                                                 |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `t`                 | Wall-clock time of the write, in milliseconds since 1970 UTC.                                                                                                                                           |
| `mono_ms`           | Milliseconds since the process's first use of `pg_span` (monotonic; the anchor is `pg_span::mono_ms`).                                                                                                  |
| `level`             | `error`, `warn`, `info`, `debug` or `trace`.                                                                                                                                                            |
| `target`            | The emitting module path (see "Levels and targets").                                                                                                                                                    |
| `thread`, `tid`     | The thread's name (`lane-N-<role>` for lane threads) and its OS id.                                                                                                                                     |
| `lane`              | The lane number, copied from the nearest enclosing span that has one.                                                                                                                                   |
| `span`              | The enclosing span path, outermost first.                                                                                                                                                               |
| `msg`               | The message.                                                                                                                                                                                            |
| `fields`            | The typed fields of the event or span (see "Field registry").                                                                                                                                           |
| `kind`              | One of the kinds below.                                                                                                                                                                                 |
| `sid`, `parent_sid` | Span numbers the subscriber assigns (monotonic; the registry's ids are recycled).                                                                                                                       |

**Kinds.**

- `event`: a `tracing` event.
- `begin`: a span was created. Written at creation, so a span that never closes still appears.
- `end`: a span closed. Adds `dur_ms` (creation to close, wall), `self_ms` (busy time on its own thread), `thread_ms`
  (the sum across threads), `items`, `bytes`, `failed`, `paused_ms`, `total`, and the tallies, including the rolled-up
  tallies of its children.
- `snapshot`: the watchdog's state of every entered span and of the busy threads. Its `fields.verdict` is what `log open`
  reads.
- `session`: the start of a run. Its fields are `build`, `data_folder`, `pid`, `process_created_ms`, `start_ms` and
  `utc_offset_min` (the viewer shows local time from the offset).
- `session_end`: the clean end of a run. A run without it died, or is still running. `fields.died` marks a run that was
  found dead at a later start.

A record may carry `elided: true`. Limits:

- A field value, or the message, over **64 KiB** serialised is replaced by the text `<elided N bytes>`, largest first.
- A line over **1 MiB** has its largest fields elided one at a time until it is under the cap.
- The tail readers take at most N records and 8 MiB from the end of a file.

Non-finite numbers are written as `null`. Nothing the record cannot hold as strict JSON is written.

## Levels and targets

**Levels.** Five, in the order `error`, `warn`, `info`, `debug`, `trace` (`pipeline::record::Level`).

- `error`: something failed that the user may need to act on.
- `warn`: something went wrong that the app recovered from, or a stall the watchdog saw.
- `info`: progress and outcomes: rounds, passes, scans, `pending.*` counts above zero, the rebind tiers, `mark_missing`,
  the pipeline's report, failure classes, snapshots.
- `debug`: batches, waits over five seconds, tuner decisions, and the setup spans (`scan.setup`, `round.open`,
  `thumbs.setup`, `pairing.probe`, `rebind.setup`).
- `trace`: per folder and per file.

A lane whose round fails three times in a row creates its round and pass spans at `debug` until it succeeds, with a
`repeated=N` `info` record every 10 minutes and a `warn` at the 1st, 10th and 100th failure, so a failing lane does not
flood the file.

**Targets.** Every target is a module path (`pg_catalog::pair`, `gallery::...`), not a feature name. An inbox notice's
dynamic source is a `source` field, not part of the target.

**The floor.** Without any setting, the file gets:

- the project's own targets (`gallery` and `gallery::*`, and every `pg_*` crate) at `info` and above;
- every other target at `warn` and above.

`pg_log::pipeline::filter` builds the floor; it keeps no state.

**`PG_LOG`.** Directives in the `tracing` form, comma-separated, for example `pg_scan=debug,pg_catalog=trace`. They are
unioned with the floor: they only add detail, and only for the project's targets. An invalid directive discards the whole
string, keeps the floor, and logs one `warn`. `PG_LOG` is read through `pg_platform::env::read` only. An empty value
means unset.

**`pg-driver --log-filter <directives>`** takes the same directives for one driver run, as a session filter. It is a
global option, so it may come before or after the subcommand. The desktop's `--log=1` is a different option: it
opens the window's log panel.

**Third-party crates are capped at `warn`.** A directive that names a third-party crate (`ureq`, `native_tls`, and the
others) is ignored, by design: `PG_LOG` cannot raise their detail, which also keeps HTTP header output out of the file.
Bridged `log`-crate records carry the target `log` and are written with their normalised module target.

**A timing switch.** A debug directive in force turns on the timed tallies (`pg_span::set_timing`), the per-file and
per-row timings that cost nothing otherwise.

## Names: old to new

The perf log's span and tally names, and the `gallery.log` call sites, map to the new names as follows. A name that is
not in the table is unchanged.

| Before                                                                                                | Now                                                               | Notes                                                                 |
| ----------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------- | --------------------------------------------------------------------- |
| `pass.pair_after_scan`                                                                                | `pass.rebind`                                                     | The `pass` field is `rebind`.                                         |
| `pair_after_scan.setup`                                                                               | `rebind.setup`                                                    | `debug`.                                                              |
| `pair_after_scan.tier1`, `pair_after_scan.tier2`                                                      | `rebind.tier1`, `rebind.tier2`                                    | `info`; tallies on the tier spans.                                    |
| `pair_after_scan.replace_clear`                                                                       | `rebind.replace_clear`                                            |                                                                       |
| `pair_after_scan.ambiguous`                                                                           | `rebind.ambiguous`                                                | `info`.                                                               |
| `pair_after_scan.close`                                                                               | `rebind.close`                                                    | `info`.                                                               |
| `pipeline` (a perf record)                                                                            | `pipeline.report` (an event)                                      | One event per pass, in the pass's span.                               |
| `pg_perf::record("pairing.load" ...)` and `pairing.store`, `join`, `write`, `commit`                  | the same names, as tallies on `pass.pairing`                      | No longer records of their own.                                       |
| `pg_trace` stage times (`PG_TRACE`, printed to stderr)                                                | one `startup` event                                               | Written after `ready`, with each stage's time from process creation.  |
| `round_done` and the other `pg_trace` stages                                                          | the `startup` event, plus the caller's own event for `round_done` |                                                                       |
| `gallery.log` lines and `pg_log::info/warn/error`                                                     | `tracing` events in the emitting module's target                  | Inbox notices keep one event each (`source` and `notice` fields).     |
| `mark_missing.read`, `mark_missing.write`, `mark_missing.sweep`                                       | unchanged                                                         |                                                                       |
| `pass.*`, `pending.*`, `phase.*`, `round`, `round.open`, `scan.after`, `scan.setup`, `scan.walk`      | unchanged                                                         |                                                                       |
| `pairing.probe`                                                                                       | unchanged                                                         |                                                                       |
| `cmd.driver.run`, `thumbs.setup`, `thumbs.finish`                                                     | unchanged                                                         |                                                                       |
| tallies `scan.*`, `render.*`, `import.store`                                                          | unchanged names                                                   | The scan's tallies travel in one struct per walk.                     |
| tallies `catalog.tx.wait`, `catalog.tx.hold`, `catalog.tx.commit`                                     | unchanged names                                                   |                                                                       |

**The span naming rule.** A span is `<area>.<step>` (`pass.*` for a pass, `pending.*` for a pass's count of pending
work, `phase.*` for the status line's phase), and the `pass` field names the pass in one word (`scan`, `import`,
`hashes`, `pairing`, `borders`, `thumbs`, `placeholders`, `crop`, `cut`, `mark_missing`, `rebind`). The `pair_after_scan`
family is `rebind.*` because the rename agreed in [`OPEN_ITEMS.md`](../plans/OPEN_ITEMS.md) ("Pipeline") does not settle
between `rebind` and `reidentify`, so `rebind` applies.

## Field registry

Typed fields only. A field's name is fixed by this table; a crate that needs a new one adds a row here.

Declared counters on every `pg_span!` span (set with `pg_span::Counts`):

| Field       | Type | Set by           | Meaning                                                                                                                                                                                             |
| ----------- | ---- | ---------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `items`     | u64  | `Counts::items`  | Items the step processed.                                                                                                                                                                           |
| `bytes`     | u64  | `Counts::bytes`  | Bytes the step processed.                                                                                                                                                                           |
| `failed`    | u64  | `Counts::failed` | Items that failed in the step.                                                                                                                                                                      |
| `paused_ms` | f64  | `Counts::paused` | Time the user paused the step (inside its wall time).                                                                                                                                               |
| `total`     | u64  | `Counts::total`  | What the step will process, where known in O(1); the snapshot shows the rate against it.                                                                                                            |

Span fields the callers pass:

| Field                                                          | Type   | Meaning                                                                                      |
| -------------------------------------------------------------- | ------ | -------------------------------------------------------------------------------------------- |
| `pass`                                                         | string | The pass's name, one word (see the naming rule).                                             |
| `lane`                                                         | u64    | The lane number.                                                                             |
| `tally_scope`                                                  | bool   | The span owns the tallies of its children: a `tally_here` credits the nearest such ancestor. |
| `rollup`                                                       | bool   | The span's tallies are added to every ancestor's totals at close.                            |
| `batches`                                                      | u64    | Batches the rebind pass has made so far (`rebind.replace_clear`).                            |
| `rebound`, `replaced`, `ambiguous_found`, `unpaired_with_data` | u64    | The rebind tiers and the pass, as counts at close.                                           |

Event fields the emitters use (the names as the crates write them):

| Field                                                                                                                                                                                                 | Type           | Where                    | Meaning                                                     |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------- | ------------------------ | ----------------------------------------------------------- |
| `error`                                                                                                                                                                                               | text           | failures across crates   | The error's chain, as text.                                 |
| `file`                                                                                                                                                                                                | u64            | app, desktop             | A file's id in the catalog.                                 |
| `folder`                                                                                                                                                                                              | u64            | catalog                  | A folder's id.                                              |
| `files`, `notices`, `changes`, `attempt`                                                                                                                                                              | u64            | catalog, app, desktop    | Counts the message names.                                   |
| `kept`                                                                                                                                                                                                | u64            | catalog                  | Rows kept as they are when a folder is folded into another. |
| `path`, `copy`                                                                                                                                                                                        | text           | catalog, desktop         | A local path. Never shared raw (see "Privacy").             |
| `from`, `to`                                                                                                                                                                                          | u64            | catalog                  | Schema versions of a one-time upgrade.                      |
| `catalog`                                                                                                                                                                                             | text           | catalog                  | The catalog file's name.                                    |
| `source`                                                                                                                                                                                              | text           | app inbox                | The inbox notice's source.                                  |
| `notice`                                                                                                                                                                                              | text           | app inbox                | The notice's text.                                          |
| `part`                                                                                                                                                                                                | text           | app                      | Which part of a file's image failed.                        |
| `decision`                                                                                                                                                                                            | text           | app (tuner)              | A tuner decision, as the tuner words it.                    |
| `wall_ms`, `readers`, `workers`, `readers_busy_pct`, `workers_busy_pct`, `sink_busy_pct`, `writer_busy_pct`, `verdict`                                                                                | number or text | jobs (`pipeline.report`) | The pass's stage shares and the stage it was busiest in.    |
| `readers_chosen`, `readers_min`, `readers_max`, `tuner_reason`, `tuner_changes`, `tuner_probes`                                                                                                       | number or text | jobs (`pipeline.report`) | The tuner, when the pass is tuned.                          |

Fields the watchdog writes (on `snapshot` and stall records): `verdict` (the rule's name), `span`, `sid`, `lane`, `pass`,
`quiet_ms`, `process` (`cpu_cores`, `io_bytes`, `page_faults`, with `working_set` and `private_bytes` in a snapshot),
`threads` (the least recently moved first, with `tid`, `name`, `note`, `in_sql`, `in_sql_age_ms`, `cpu_delta_ms`,
`moved_ago_ms`, `innermost`), `write_lock` (the database and its holder, or `unknown (other process)`), `unattributed`,
`lingering`, `spans`, `tallies`, `top_threads` (the top threads by CPU across the process), `gauges`, `dt_ms` (on
`watchdog.overshoot`), `interval_ms`.

Fields of the `session` and `session_end` records: listed under "The record".

## Reading a run file

The `pg-driver log` subcommands read a run file (and the files a later run finds). Each prints JSON or a table on stdout.

- `pg-driver log open <file>`: the verdict and the last snapshot. The verdict is one of `running` (progressing, stalled,
  busy-quiet, or idle), `live but silent` (the sidecar is held and no record has come for twice the snapshot interval),
  `ended cleanly`, or `died`. The ages are against the last record's write time.
- `pg-driver log summary <file>`: one row per span name, the largest total first.
- `pg-driver log tail <file> [--records N]`: the last N records (200 by default), one JSON object per line.

The watchdog's verdicts, as they appear in the `message` of a record:

| Verdict                                    | Level                   | When                                                                                                                                                                        |
| ------------------------------------------ | ----------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `stalled (all idle)`                       | warn                    | The span's subtree has not moved for 120 s, and every thread in it is idle, none paused.                                                                                    |
| `stalled`                                  | warn                    | The same, with CPU about zero, I/O about zero and page faults flat.                                                                                                         |
| `blocked in I/O, progressing`              | info                    | The subtree is quiet, but I/O or faults are moving.                                                                                                                         |
| `busy-quiet`                               | info, warn after 30 min | CPU is high and the subtree has not moved.                                                                                                                                  |
| `busy-in-sql`                              | info, warn after 60 min | Only SQLite's progress ticks are moving while the span's own loop has been flat for 10 min.                                                                                 |
| straggler                                  | warn                    | One thread that is not idle or paused has not moved for 15 min, whatever its siblings do.                                                                                   |
| snapshot                                   | snapshot                | Every 30 s while a lane span is entered or the process is busy; every 5 min while stuck; one `alive` snapshot every 10 min when nothing is entered and the process is idle. |
| `watchdog.overshoot`                       | warn                    | A watchdog tick ran over twice its interval (a suspend or a starved watchdog); baselines are reset.                                                                         |
| `log write blocked N s`                    | warn                    | A write has run for more than 5 s; the record goes to the fallback file.                                                                                                    |
| `previous run ended with these spans open` | warn                    | At a later start, a run found dead; its last snapshot is shown.                                                                                                             |

Each stall record repeats at most every five minutes.

## Privacy and what to share

- A run file contains local paths (the data folder in `session`, file and folder paths in events) and the names of the
  folders and files the library holds. It is not to be shared raw.
- To share a finding, share the output of `pg-driver log summary` or `pg-driver log open`, with the paths removed, or the
  few records that show it.
- No URL query, cookie or token is ever put in a field. The emitters own that rule (a field is written as given); the
  record writer does not look for secrets. A new field that could carry one is not added.
- `PG_LOG` and `--log-filter` are detail, not a second file: they never change what the floor writes to the same file.

## What the SQLite handler cannot see

SQLite's progress handler (`install_progress` in `pg-dbfile`) calls the pulse on every 100th invocation. It fires only
from some of the virtual machine's jump opcodes and at statement return, so a statement shows progress only where it
jumps. These parts of a statement are not seen:

- `count(*)`'s walk of a B-tree;
- `DELETE FROM t` with no `WHERE` (the table clear);
- destroying a b-tree (`OP_Destroy`) and the schema parse (`OP_ParseSchema`);
- the sorter's final merge;
- the commit and the WAL writes of a large transaction;
- virtual-table internals;
- a WAL checkpoint;
- the busy handler's wait for the write lock.

For those, the verdict is `busy in statement X, no steps` when CPU is high, or `waiting for the write lock held by Y`
when CPU is about zero. Known long statements run under `in_statement`, which names them (`seen_volumes`, and the others
the pairing and mark-missing passes name), and the write lock's holder is recorded by the catalog's write transaction
(a pulse serial and the time the hold began). A holder in another process is reported as
`unknown (other process)`.

## Retention

No file has a size cap, and none is rotated. Each run has one file, so a run is never cut short.

- At attach, a background pass (on the `pg-restart` thread) deletes the **dead** run files older than 90 days. It never
  deletes the newest 20 run files, and never a file whose sidecar is held (`Live`) or whose state cannot be read
  (`Unknown`): an unreadable state is skipped, never deleted.
- The same pass is the **restart story**. For every run file without a `session_end` whose sidecar is `Dead` (the
  current run excluded), it reads the run's last snapshot, appends `session_end` with `died` set (only the caller that
  wins the sidecar's lock appends it), and writes one warning, "previous run ended with these spans open", listing the
  spans the snapshot had open. A run is marked once: the next start finds its `session_end` and says nothing more.
- Shutdown waits up to 2 s for the pass. A process that exits later than that leaves the pass to finish or not, and the
  next start marks whatever it did not reach.
- Fallback files in the platform's temp folder (`pg-gallery-fallback`, written when the log cannot be attached or a
  write blocks) are removed at install when they are older than 7 days.
- Old `gallery.log` files from before this change are left untouched.

This is decision 1 of the logging plan (in git history up to commit `4edbffab`); the reversed notifications decision is in
[`NOTIFICATIONS_DESIGN.md`](NOTIFICATIONS_DESIGN.md).

## Taking a process dump when a `busy-quiet` warn names no code

A `busy-quiet` verdict says the process uses CPU and that no span has moved. When no span is named and the snapshot's
`top_threads` shows the busy threads, take a dump while the process is still in that state:

1. Note the `pid` from the `session` record and the `tid` of the busiest thread in the last snapshot.
2. Write a full dump of the process. On Windows, Sysinternals `procdump -ma <pid>`, or Task Manager's Details tab, then
   "Create dump file". On Linux, `gcore <pid>` (gdb).
3. Open the dump in a debugger and find the thread with the same id. Its stack names the code the time went into.

A dump holds the process's whole memory, including the library's paths and any part of the catalog it read. Treat it as
the run file: do not share it raw.
