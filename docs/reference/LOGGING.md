# Logging

The app and the driver write one always-on log file per run. It records which step the run is in, whether the run is
moving, what each thread is doing (its open steps, its waits and why, its CPU), and what the process is doing (CPU, I/O,
blocked), so a stall can be read after the fact without anything having been switched on beforehand. Beside it, a
binary trace stream follows every file through the run (`<run>.trace`), and the stacks of a thread caught in a long
step are sampled into `<run>.stacks`. `PG_LOG` raises the detail; it never switches the log on. This
file is the reference for what the code does now; the decisions behind it are under [Decisions](#decisions).

## Pipeline

Four parts, in this order:

1. **Emitters.** The crates that do the work call `tracing`'s macros directly (`tracing::info!`, `tracing::warn!`, and so
   on) and open spans with `pg_span::pg_span!`, which declares the standard counters (`items`, `bytes`, `failed`,
   `paused_ms`, `total`) on top of `tracing::span!`. The crate `span` (`pg-span`) also holds the things `tracing` lacks:
   - the per-thread movement counters and waits (`pulse`: `tick`, `idle`, `idle_for(reason)`, `paused`, `parked`,
     `parked_for(reason)`, `in_statement`, `note`, `set_thread_label`);
   - tallies (`tally_here`, `tally_timer`, `tally_handle`): a step repeated many times, totalled and attached to the span
     that owns it. A tally's class (`Class::step`, `Class::nested`, `Class::flow`, `Class::untimed`, with `.rollup()`,
     `.cpu()` and `.outlier_ms(ms)`) says what it is (see "Steps, flows and balances");
   - open steps: every timer of a step or nested class is on its thread's step stack (16 deep) while it runs, so the
     watchdog sees a long step before it ends (`Pulse::open_steps`);
   - units (`unit_here`, `UnitScope`, `current_unit`, `link_units`): the file, identity, folder or batch a thread works
     on; its events carry it, its steps are summed into a breakdown, and a slow one writes a `unit` record;
   - live counters (`pg_span::live(&span)`): a span's `items`, `bytes`, `failed` and `total` as atomic adds the
     watchdog reads while the span runs (`Counts` sets them through `span.record`, which costs a subscriber call);
   - flows and balances (`Class::flow`, `balance`); the trace stream (`trace`, see "The trace stream"); the SQL profile
     (`sql_stat`: one nested tally per normalised statement, named `sql:<text>`; `sql_reprepared`: its recompiles, a flow
     named `sql.reprepare:<text>`); gauges (`gauge`: named numbers the
     watchdog reads); `resident!`, the root span of a thread that lives as long as its service and waits for work
     between jobs (every `pg_jobs::Service` is started in one: `service.<name>`, or `thumbcache.writer`), so a service
     never keeps open the span it was started in; and `adopt`, which keeps a span entered on a thread spawned inside it.

   Emitters never write a record and never open a file. Loops call `tick` and emit nothing.
2. **The subscriber.** The crate `log` (`pg-log`), in its `pipeline` module, is the only place that installs a
   `tracing` subscriber. `pg_log::pipeline::install` runs first in each entry point (the desktop's `pg_desktop::run`,
   the driver's `main`, which calls `pg_log::pipeline::install_with_console`): it installs the panic hook, the `log`
   bridge and the watchdog thread, and buffers records until the run file can be opened. `pg_log::pipeline::attach`
   opens the run file as soon as the home folder exists, before the catalog opens; once it has, the start-up pass starts
   on its own thread (`pg-restart`, see "Retention") and the trace drain starts (`pg-trace`). `pg_log::pipeline::shutdown`
   turns the trace stream off and drains it (up to 2 s), writes the session end and has the writer put every queued
   record in the file (up to 5 s for the two), then waits up to 2 s for the start-up pass and up to 2 s for that pass's
   records to be written, and last up to 1 s for the fallback file's lines. Every wait is bounded, so a writer that is
   stuck does not keep the process from exiting; the fallback file then gets `the log did not finish writing at
   shutdown`. `pg_log::pipeline::set_filter` replaces the detail filter for the rest of the session.
3. **The watchdog.** A thread in `pg-log` (`pipeline::watch`, the pure classifier, and `pipeline::driver`, the thread)
   reads the live state once a second and writes the records that describe a run's state: `snapshot`s, stall verdicts,
   and the requests to sample a thread's stack (served by the `pg-sampler` thread, `pipeline::stacks`). The classifier is
   a pure function of the readings, so its rules are tested without a clock.
4. **The writer.** The file layer turns each admitted span and event into a record and hands it to a bounded queue
   (4,096 records); one writer thread (`pg-log-writer`) serialises the records once, in order, and writes them in large
   writes (up to 1 MiB each). A full queue makes its emitter **wait**: no record is dropped, and each wait is counted
   (`log.queue_waits` in the snapshot). The records of the log's own threads (the watchdog, the start-up pass, the
   sampler) wait at most 0.5 s each and then go to the fallback file, so the watchdog keeps ticking when the writer is
   stuck. The fallback file has a queue and a writer thread of its own (`pg-log-fallback`, started with the first line):
   handing it a line never waits, and with its queue full (4,096 lines, when its disk does not answer) the line is lost
   and counted. The panic hook writes synchronously: it drains the queue and writes its record itself, so a panic inside
   a layer callback, or on the writer, still reaches the file. Before the attach its record goes to the fallback file,
   and the hook waits up to 1 s for it, since the process may end with the panic. The driver
   adds a console layer: admitted events, one line each, to stderr (`info` and above by default; `PG_LOG` and
   `--log-filter` change it; it never enables a span). The desktop has no console.

A run's file is `<home>/logs/<start>-<pid>.log`, with a sidecar `<run>.live` that the process holds locked while it runs,
and beside it `<run>.trace` and `<run>.stacks`. The file is created with its first write (the `session` record), and
only if the home folder already exists: a missing home is never fabricated. Old `gallery.log` files are not read and not
removed.

No layer callback emits a record (a nested event would disturb the per-thread filter state). A write failure is queued,
and the watchdog thread reports it to the fallback file (`log writes have failed`); the driver ends the log before it
exits, and prints on stderr the failures that are still queued. A fallback file that starts to lose records is said once
in the run file (`a record did not reach the fallback file`, with the `error` and how many were `lost`), without waiting
for room in the queue. The records it loses after that are said when it takes one again.

### What it costs

The budget assumes the scan gets much faster than today (1–5 µs per entry), so at 1% the hot thread has 10–50 ns per
entry for logging:

| Per            | Allowed                                                                                                                                |
| -------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| entry          | thread-local counter bumps (`tick`); one ring store of the trace stream; step times summed locally and flushed every `CHECK_EVERY` |
| folder or file | clock reads, a thread CPU read (`Class::cpu`), a step push and pop, a unit scope and its outlier check (1–2 µs)                       |
| batch          | a record, gauges, a span, a shared tally add                                                                                           |

Too costly per entry: `note`, `in_statement`, `tally_here`, a shared `TallyData::add` from several threads, a span's
create, enter or exit, `span.record`, and any `tracing` event. A per-entry loop sums locally (`Batched`, a local count)
and adds once per batch.

### Decisions

- **The trace stream follows every file, always (Q1).** A stall must be readable afterwards without anything having been switched on, and a sample would leave out the one file that misbehaved. A full ring makes the emitting thread wait for the drain, so no event
  is lost; the wait is counted. The rings have a size for each thread, not for the library.
- **Stacks are sampled inside the process (Q2)** when the watchdog sees a long step, so the moment of the stall is caught on any computer without tools. A debugger by hand is the fallback.
- **What a record belongs to (Q4):** during a scan a file is known by its volume and number, before it has an ID. The scan writes once which ID it got, so one file can be followed from its listing to its thumbnail. A folder has a number that holds for one
  walk.
- **The record has a version (Q5),** and the readers take the older one too.
- **One thread writes the records (Q6),** so no thread that works waits for the disk or a lock. A process that ends without `shutdown` loses what is queued; a panic writes at once.
- **The data for each thread come from one call for each tick (Q7),** with its CPU time, its waits and their reasons.
- **Every SQL statement is profiled, always (Q8),** for about 100 ns each.
- **`self_ms` (Q9)** is the time in which a span was neither idle, nor paused, nor waiting for others.

**Other numbers in comments:**

| | What |
|---|---|
| F8, F13 | A file, folder or batch is a unit. Its number goes with every event, and a slow one is reported with its steps |
| F11 | The profile of SQL statements, and who holds the write lock |
| F12 | The trace stream |
| F14 | The readers in `pg-driver log` |
| F15 | The stack samples |
| F16 | Flows, and the check at a span's end that they add up |
| F17 | Threads outside any span, and the window's heartbeat |
| F18, F19 | What the scan's look-ahead dropped, and its events in the trace |
| C2 | The steps of a scan |
| C14 | One record for each pass, and one for the job, with the settings it runs with |
| C15 | One span name for each pass |
| D-1 | Folders that come back from the disk are offered to the scan's workers again |
| D-2 | A pass's list is made on a thread of its own, before its readers start and outside their lock |
| D-4 | A start waits only so long for another instance that holds the folders' keys |
| D-6 | Placeholders are looked for only among the files changed since the drive's last complete pass |
| D-7 | A removal streams its files and folders and keeps no list of them |
| D-8 | When a scan stops, its workers break off their listings |
| D-9 | The log of changes is never counted whole |

## The record

One record is one strict JSON object on one line (`pipeline::record`). Every line has the same keys:

| Key                 | Meaning                                                                                                                       |
| ------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| `t`                 | Wall-clock time of the record, in milliseconds since 1970 UTC.                                                                |
| `mono_ms`           | Milliseconds since the process's first use of `pg_span` (monotonic; the anchor is `pg_span::mono_ms`).                        |
| `level`             | `error`, `warn`, `info`, `debug` or `trace`.                                                                                  |
| `target`            | The emitting module path (see "Levels and targets").                                                                          |
| `thread`, `tid`     | The thread's name (`lane-K-<role>` for lane threads; its pulse's label for a thread without a Rust name) and its OS id.       |
| `lane`              | The lane number, copied from the nearest enclosing span that has one.                                                         |
| `span`              | The enclosing span path, outermost first.                                                                                     |
| `msg`               | The message.                                                                                                                  |
| `fields`            | The typed fields of the event or span (see "Field registry").                                                                 |
| `kind`              | One of the kinds below.                                                                                                       |
| `sid`, `parent_sid` | Span numbers the subscriber assigns (monotonic; the registry's ids are recycled).                                             |
| `unit`              | Only when the thread was on a unit: `file:<id>`, `identity:<volume>:<file ref>`, `folder:<id>`, `batch:<n>` or `other:<n>`. |

**Kinds.**

- `event`: a `tracing` event.
- `begin`: a span was created. Written at creation, so a span that never closes still appears. Its `fields` are those the
  span was created with.
- `end`: a span closed. Its `fields` are those set after the span began (`pg_span::set_field`), each with the last value
  it was given; the fields the span was created with are in its `begin` record alone (the same `sid`). Adds:
  - `dur_ms`: creation to close, wall time;
  - `thread_ms`: the wall time of every thread's entries into it, summed over the threads;
  - `active_ms`: `thread_ms` less the time those threads were idle, paused or parked during the entries (each thread's
    pulse measures its waits from their marks' starts and ends, so the figure is exact);
  - `self_ms`: `active_ms` less the active time of the spans entered inside it on the same threads: the time the span
    worked itself, not waiting. An adopted worker that waits for work adds nothing to it;
  - `cpu_ms`: the threads' CPU time over their entries, where the platform reads a thread's CPU clock;
  - `items`, `bytes`, `failed` (the larger of the counters set with `Counts` and the live counters), `paused_ms`, and
    `total` (in `fields`) when one was declared;
  - `own`: the span's own tallies, by name, each `{count, items, total_ms, max_ms, kind}`, plus `cpu_ms` for a class
    that reads the CPU, `"timed": false` for one that counts without timing (`Class::untimed`, timed only under the
    debug timing switch), and `"rollup": true` for a class whose totals roll up;
  - `rolled`: the rollup-class tallies of its descendants, added at each descendant's close (never mixed with `own`);
  - `flows`: the flow tallies, own and rolled together, each `{count, items}`.
- `unit`: a slow unit (target `pg_span::unit`, message `<class>.slow`): a unit scope that took at least its class's
  outlier threshold. Its `sid` is the span it ran in; its fields are under "Field registry".
- `stacks`: one sampling of a thread's stack (see "Stack samples").
- `snapshot`: the watchdog's view of the process, its threads and its entered spans (see "Snapshots"). Its
  `fields.verdict` is what `log open` reads.
- `session`: the start of a run. Its fields are `schema` (the record schema, 2), `build`, `data_folder`, `pid`,
  `process_created_ms`, `start_ms` and `utc_offset_min` (the viewer shows local time from the offset).
- `session_end`: the clean end of a run. A run without it died, or is still running. `fields.died` marks a run that was
  found dead at a later start.

**Schema.** The `session` record's `schema` says which record format the run uses. Schema 2 (this one) splits the end
records' tallies into `own`, `rolled` and `flows`, gives `self_ms` its meaning above, adds `active_ms`, `cpu_ms`, the
`unit` key and kinds, and lists each thread once in a snapshot. A run without `schema` is schema 1: its end records have
one `tallies` map (own and rolled mixed), `self_ms` was wall less the same-thread children, and its snapshots list
threads per span. The readers read both.

A record may carry `elided: true`. Limits:

- A field value, or the message, over **64 KiB** serialised is replaced by the text `<elided N bytes>`, largest first.
- A line over **1 MiB** has its largest fields elided one at a time until it is under the cap.
- The tail readers take at most N records and 8 MiB from the end of a file. The other readers stream the whole file.

Non-finite numbers are written as `null`. Nothing the record cannot hold as strict JSON is written.

## Steps, flows and balances

A tally's class says how its time relates to its thread's:

- **step** (`Class::step`): an exclusive step. While it runs, its thread is doing that and nothing else at its level,
  so a span's exclusive steps partition its threads' active time. What they do not cover is the span's unaccounted
  time, which the snapshot reports live (`unaccounted_ms`) and the tests bound (`pg_testkit::assert_coverage`).
- **nested** (`Class::nested`): a step inside another one (a transaction's hold inside a batch's write). It is on the step
  stack, but it is not part of the partition.
- **flow** (`Class::flow`): items through a stage (`TallyHandle::add(None, n)`), counted, never timed, never on the step
  stack. A span declares a **balance** between its flows with `pg_span::balance(&span, whole, &[parts])`: at the span's
  close the subscriber checks that the `whole` flow's **items** equal the sum of the `parts`' items (a missing flow is 0),
  and writes a `warn` record `flow imbalance` with `whole`, `whole_n`, `parts` (each part's items), `parts_n`,
  `difference` and `span_name` when they do not. An imbalance is a bug in the counting: some items went through a path
  nobody counted.
- **untimed** (`Class::untimed`): a count that is not a step. It times only while the debug timing switch is on, and
  its record says `"timed": false`.

A step class with `.cpu()` also reads its thread's CPU clock at each occurrence's start and end (a system call:
per-folder and per-batch steps only), and the tally carries `cpu_ms`. A class with `.outlier_ms(ms)` is a unit class:
its `UnitScope` that takes at least `ms` writes a `unit` record.

**Rollups.** A class with `.rollup()` adds its totals to every ancestor's `rolled` at each close, so a pass reports its
transactions' waits without a walk. The ancestors' `own` never holds them: `own` is what the span did, `rolled` is what
its subtree did.

**Units.** A unit scope (`pg_span::unit_here(class, unit, label)`) sets the thread's current unit until it ends: the
thread's events carry it (`unit`), its trace records are tagged with it, and each step that closes directly under it is
summed into its breakdown (12 names, the rest as `other`). A unit that took at least its class's threshold writes one
`unit` record with its label, time, CPU and breakdown. `pg_span::link_units(from, to)` records in the trace stream that
`from` became `to` (a file the scan knows by its identity, and the id the catalog gave it), so a file can be followed
from its listing to its thumbnail (`pg-driver log trace --unit`).

## Snapshots

The watchdog writes a `snapshot` every 30 s while a lane span is entered or the process is busy (from the first busy
tick: half a core or more), every 5 min while a span is stuck, and every 10 min when nothing is entered and the process
is idle (`cadence`: `busy`, `stuck`, `alive`). A resident span (`resident`) counts as neither: it is entered for its
service's life. Every figure is over the real interval since the last snapshot, `dt_ms`
(a late tick does not shorten or lengthen it). A field at its default (false, null, zero, empty) is left out. Fields:

- `cadence`, `interval_ms` (the cadence's interval), `dt_ms`, `verdict` (the worst stall judged on this tick, else
  `progressing` or `idle`), `wall_ms`, `write_lock` (the database and its holder: `held by pulse N since X ms (age A ms),
  thread T, span S, step P`, or `unknown (other process)`), `tick_ms` (the slowest watchdog tick of the interval).
- `process`: `cpu_ms` (cumulative), `cpu_cores` (over the interval), `io_delta`, `io_other_delta` (directory listings and
  queries, Windows), `page_faults_delta`, `working_set`, `private_bytes`.
- `log`: `queue_waits` (emitters that waited for the writer's queue in the interval), `queued` (records in the queue
  now), `trace_waits` (emitters that waited on a full trace ring in the interval).
- `threads`: every thread worth listing, **once**, at most 64 (`threads_more` counts the rest): the active ones in a span
  or with CPU first (the busiest first), then the parked (the longest first), then the others in a span. Each has
  `serial` (its pulse), `tid`, `name`, `wait` (`idle`, `paused` or `parked`), `reason` (the reason its owner gave the
  wait, `idle_for`/`parked_for`), `os_wait` (the OS's wait reason: `wr_queue`, `page_in`, `user_request`, `disk_sleep`,
  ...), `parked_for_ms`, `in_sql_age_ms`, `note`, `moved_ago_ms`, `frames` (the span numbers it is in, innermost last),
  `steps` (its open steps, innermost last: `name`, `age_ms`, `items`, `unit`, `nested`), and over the interval `cpu_ms`,
  `cs` (context switches) and `unaccounted_ms` (time it was active in a span with no exclusive step open).
- `parked`: the number of parked threads.
- `top_threads`: the busiest threads of the whole process over the interval (any thread, with a pulse or not), at most
  8, only those with CPU: `tid`, `name` (its pulse's name, else the OS's), `cpu_ms`, `span` (its innermost span).
- `unspanned_cpu_ms`: the CPU of the threads in no span, by thread name (8 names, then `other`): work no span accounts
  for.
- `spans`: every entered span: `sid`, `parent_sid`, `name`, `lane`, `pass`, `age_ms` (since it was first entered),
  `quiet_ms` (since its subtree last moved), `thread_count` (threads in its subtree), the live counters `items`, `bytes`,
  `failed`, `total`, `rate_per_s` and `rate_peak_per_s`, `tallies` (its own tallies' deltas over the interval: `count`,
  `items`, `total_ms`, `kind`), `active_ms` and `unaccounted_ms` (its threads' active time over the interval, and the part
  with no exclusive step open), `steps` (the wall and CPU its threads spent with each step as their innermost one over
  the interval, sampled each second), and the flags `resident`, `paused`, `parked`, `unattributed`, `lingering`,
  `attached_threads_idle` when they are true. A span does not list its threads: they are in `threads`, with their frames.
- `gauges`: the registered gauges (`catalog.wal_ckpt_lag_frames`, `thumbcache.queue`, `scan.pool_pending`, `ui.lag_ms`,
  ...).

Each tick's CPU and wall go to its thread's innermost open step (per span and step name), and a thread entered in a span,
active, with no exclusive step open adds the tick to the span's and its own `unaccounted_ms`. The bookkeeping is per
live span, per step name and per live thread, cleared at each snapshot: it does not grow with the run.

## Levels and targets

**Levels.** Five, in the order `error`, `warn`, `info`, `debug`, `trace` (`pipeline::record::Level`).

- `error`: something failed that the user may need to act on.
- `warn`: something went wrong that the app recovered from, a stall the watchdog saw, or a flow imbalance.
- `info`: progress and outcomes: rounds, passes, scans, `pending.*` counts above zero, the rebind tiers, `mark_missing`,
  the pipeline's report and window, failure classes, a pass's `config` and `finished`, slow units, snapshots.
- `debug`: batches, waits over five seconds, tuner decisions, and the setup spans.
- `trace`: per folder and per file.

A lane whose round fails three times in a row creates its round and pass spans at `debug` until it succeeds, with a
`repeated=N` `info` record every 10 minutes and a `warn` at the 1st, 10th and 100th failure, so a failing lane does not
flood the file.

**Targets.** Every target is a module path (`pg_catalog::pair`, `gallery::...`), not a feature name. An inbox notice's
dynamic source is a `source` field, not part of the target. The watchdog writes under `pg_log::watchdog`, the writer's
reports under `pg_log::writer`, the slow units under `pg_span::unit`.

**The floor.** Without any setting, the file gets:

- the project's own targets (`gallery` and `gallery::*`, and every `pg_*` crate) at `info` and above;
- every other target at `warn` and above.

`pg_log::pipeline::filter` builds the floor; it keeps no state.

**`PG_LOG`.** Directives in the `tracing` form, comma-separated, for example `pg_scan=debug,pg_catalog=trace`. They are
unioned with the floor: they only add detail, and only for the project's targets. An invalid directive discards the whole
string, keeps the floor, and logs one `warn`. `PG_LOG` is read through `pg_env::read` only. An empty value
means unset.

**`pg-driver --log-filter <directives>`** takes the same directives for one driver run, as a session filter. It is a
global option, so it may come before or after the subcommand. The desktop's `--log=1` is a different option: it
opens the window's log panel.

**Third-party crates are capped at `warn`.** A directive that names a third-party crate (`ureq`, `native_tls`, and the
others) is ignored, by design: `PG_LOG` cannot raise their detail, which also keeps HTTP header output out of the file.
Bridged `log`-crate records carry the target `log` and are written with their normalised module target.

**A timing switch.** A debug directive in force turns on the untimed tallies' timing (`pg_span::set_timing`), the
per-file and per-row timings that cost nothing otherwise.

## Names

**The span naming rule.** A span is `<area>.<step>` (`pass.*` for a pass, `pending.*` for a pass's count of pending
work, `phase.*` for the status line's phase), and the `pass` field names the pass in one word (`scan`, `import`,
`hashes`, `pairing`, `borders`, `thumbs`, `placeholders`, `crop`, `cut`, `mark_missing`, `rebind`). A pass's inner work
is `<pass>.run` or `<area>.<step>` under it (`import.run`, `hashes.run`, `pairing.run`, `borders.find`, `scan.root`). A
pass writes `<pass>.config` (its settings) at its start and `<pass>.finished` at its end; a skipped pass writes
`pass.skipped`. A thread of a lane is named `lane-K-<role>` (`lane-2-scan-worker-3`).

The names change with the code, which is their reference (each crate's steps are declared as `Class` constants near
their use). The families, by area:

| Area                    | Spans, steps and tallies                                                                                                                                                                                                                                                                                                                                                                       |
| ----------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Startup, orchestration  | `app.open`, `library.config`, `library.start…`, `startup.late`, stages `library_started` and `first_lane`; `lane.wait/admit/retire/park/profiles`; `coord.wait/route/turned/plan/stamp_stop/handed` (`coord.plan`'s reasons are `roots_joined`, `roots_left`, `roots_changed`, `drives_changed`, `volumes_changed`); `job.pause/hold`; `writer.restart`; `point.job`; `reader.slow`; `inbox.batch/busy_wait/refresh`; `writes.job`; `ui.dispatch` and `ui.dispatch_slow`.                    |
| Mounts and drives       | `drive.probe`, `drive.probe.metadata`, `drive.probe.disks`; `mounts.read/list/identify/event/publish/records/name/late/unready/ticket_wait`.                                                                                                                                                                                                                                                  |
| Scan                    | `pass.scan`, `scan.root` (the inner pass span), `scan.prelude`, `scan.setup`, `scan.walk`, `scan.open`, `scan.list`, `scan.compare`, `scan.relist` (a span per streamed folder, and its step), `scan.check`, `scan.join_workers`, `scan.teardown`, `scan.forget` (`scan.forget_replaced`, `scan.forget_outbox`, `scan.discard_temps`), `scan.prune_log`, the unit class `scan.folder`, the event `scan.config`. |
| Rebind, missing marks   | `pass.rebind`, `rebind.setup/tier1/tier2/replace_clear/ambiguous/close`, tallies `rebind.probe/read/stamp/commit/query/write/clear/volumes` and `rebind.batch_probe`; `mark_missing.skips/read/write/ledger/close/sweep`.                                                                                                                                                                     |
| Shared pipeline         | the `pipeline-feed` thread and its `feed.page` step, `pipeline.claim_wait`, `pipeline.feed_wait`, `pipeline.gate_wait`, the per-file unit scopes, `pipeline.window` and `pipeline.window.state` (every 30 s for every pass), `pipeline.report` (`items` = processed), `pipeline.report.io`, `pipeline.report.feed`, the balance on `pipeline.given`, the `pipeline-sample` thread, failure classes `pipeline_open`, `pipeline_read`, `changed_while_read`. |
| Import, hashes, pairing | `import.run`, `import.batch`, `import.store_file` (unit); `hashes.run`, `hashes.batch`, `hashes.store_file` (unit), `pending.hashes`; `pairing.run`, `pairing.loaded`, `pairing.has_owed`, `pairing.join_wait`, `pairing.sort`, `pairing.rerun`, threads `pair-load-k`, `pair-join-k`, `pair-free`; `cursor.build/build_page/sort/owed_ids/index_page/spill`; `analysis.failures`; `tuner.prior`.        |
| Image passes            | `pass.borders`, `borders.find`, `borders.config/finished`, the unit `borders.file` with `borders.meta/decode/detect`; `thumbs.config/finished`, `render.video_frame`, `render.turn`; the placeholders' steps and `config`/`finished`.                                                                                                                                                              |
| Thumbnail cache         | `thumbcache.call.wait.<op>`, the gauge `thumbcache.queue`, the span `thumbcache.writer`, `thumbcache.put.tx/evict/put.commit/heal_chunk/forget_chunk/touches`, `thumbcache.checkpoint`, `thumbcache.config`.                                                                                                                                                                              |
| Crop, cut, removal      | `crop.plan`, `crop.plan.source`, `cut.present/check`, `crop.cut`, `crop.exiftool.start/copy`, `crop.write`, `crop.finished`, `cut.forget`; `removal.begin/adopt/hide.batch/folder_page/page/batch_files/delete/watermark/finish/files_of/drive/forget/checkpoint/shrink/sweep/cache_shrink/finished`.                                                                                       |
| Catalog                 | tallies `catalog.tx.gate` (the wait for this process's write gate), `catalog.tx.busy` (the wait for SQLite's write lock once the gate is passed), `catalog.tx.hold`, `catalog.tx.commit` (all nested, rolled up); the SQL profile's tallies `sql:<normalised statement>`; the span `catalog.wal_ceiling` (`.passive`, `.restart`); the event `catalog.checkpoint`; `catalog.open` with its `caller`; the gauge `catalog.wal_ckpt_lag_frames`. |

**Old to new.** The perf log's names and the `gallery.log` call sites, and the names this round of changes replaced:

| Before                                                                               | Now                                                                    | Notes                                                                |
| ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------- | -------------------------------------------------------------------- |
| `pass.pair_after_scan`, `pair_after_scan.*`                                          | `pass.rebind`, `rebind.*`                                              | The `pass` field is `rebind`.                                        |
| `pipeline` (a perf record)                                                           | `pipeline.report` (an event)                                           | One event per pass, in the pass's span.                              |
| `pg_perf::record("pairing.load" ...)` and `pairing.store`, `join`, `write`, `commit` | tallies on `pass.pairing`                                              | No longer records of their own.                                      |
| `pg_trace` stage times (`PG_TRACE`, printed to stderr)                               | one `startup` event                                                    | Written after `ready`, with each stage's time from process creation. |
| `gallery.log` lines and `pg_log::info/warn/error`                                    | `tracing` events in the emitting module's target                       | Inbox notices keep one event each (`source` and `notice` fields).    |
| `catalog.tx.wait`                                                                    | `catalog.tx.gate` and `catalog.tx.busy`                                | The wait is split at the gate.                                       |
| `scan.unchanged`                                                                     | `scan.compare`                                                         |                                                                      |
| the inner `pass.scan`                                                                | `scan.root`                                                            | The outer `pass.scan` stays.                                         |
| `after_pairing`                                                                      | `scan.forget`                                                          | With `scan.forget_replaced`, `scan.forget_outbox`, `scan.discard_temps`. |
| `pairing.probe` (the pairing pass's)                                                 | `pairing.has_owed`                                                     |                                                                      |
| `pairing.probe` (the rebind's)                                                       | `rebind.batch_probe`                                                   |                                                                      |
| `self_ms` (wall less the same-thread children)                                       | `self_ms` (active time less the same-thread children's active time)    | Schema 2.                                                            |
| end record `tallies`                                                                 | `own`, `rolled`, `flows`                                               | Schema 2.                                                            |

## Field registry

Typed fields only. A field's name is fixed by this table; a crate that needs a new one adds a row here.

Declared counters on every `pg_span!` span (set with `pg_span::Counts`, or live with `pg_span::live`):

| Field       | Type | Set by                            | Meaning                                                                                   |
| ----------- | ---- | --------------------------------- | ----------------------------------------------------------------------------------------- |
| `items`     | u64  | `Counts::items`, `Live::items`    | Items the step processed.                                                                 |
| `bytes`     | u64  | `Counts::bytes`, `Live::bytes`    | Bytes the step processed.                                                                 |
| `failed`    | u64  | `Counts::failed`, `Live::failed`  | Items that failed in the step.                                                            |
| `paused_ms` | f64  | `Counts::paused`                  | Time the user paused the step (inside its wall time).                                     |
| `total`     | u64  | `Counts::total`, `Live::total`    | What the step will process, where known in O(1); the snapshot shows the rate against it. |

Span fields the callers pass:

| Field                                                          | Type   | Meaning                                                                                      |
| -------------------------------------------------------------- | ------ | -------------------------------------------------------------------------------------------- |
| `pass`                                                         | string | The pass's name, one word (see the naming rule).                                             |
| `lane`                                                         | u64    | The lane number.                                                                             |
| `tally_scope`                                                  | bool   | The span owns the tallies of its children: a `tally_here` credits the nearest such ancestor. |
| `resident`                                                     | bool   | A service's root span (`pg_span::resident!`): its threads all waiting is its rest, not a stall. |
| `rollup`                                                       | bool   | The span's tallies are added to every ancestor's totals at close.                            |
| `caller`                                                       | text   | `catalog.open`: who opened the catalog.                                                      |

Span fields set after the span began. They are in the span's `end` record, not in its `begin`; one that was never set is
in neither:

| Span                          | Field                                                                      | Type         | Meaning                                                                                       |
| ----------------------------- | -------------------------------------------------------------------------- | ------------ | --------------------------------------------------------------------------------------------- |
| `library.start`               | `outcome`                                                                  | text         | `started` or `failed`.                                                                        |
| `library.start.pending_scans` | `roots`                                                                    | u64          | The folders whose scan was asked for before the app quit, and is asked for again.             |
| `library.add_folder`          | `reread`                                                                   | bool         | True when the folder's volume was not known, so the drives were read again.                   |
| `library.add_folder`          | `finished_removals`                                                        | bool         | True when the removals still kept were finished first.                                        |
| `inbox.refresh`               | `entries`                                                                  | u64          | The entries read.                                                                             |
| `mounts.read`                 | `mounts`, `unready`, `refused`                                             | u64          | What the read's table holds: the mounts, the volumes not ready, the refusals.                 |
| `mounts.read`                 | `visible`                                                                  | bool         | Whether the read changed what the rest of the app sees, so it was published.                  |
| `mounts.read`                 | `read_failed`                                                              | bool         | True when the read failed.                                                                    |
| `round`                       | `step`                                                                     | text         | How the lane's round ended: `done`, `preempted` or `failed`.                                  |
| `coord.route`                 | `roots`, `unknown`, `unplugged`                                            | u64          | The library's folders, those whose place is unknown, and those on an unplugged volume.        |
| `coord.route`                 | `probes_started`                                                           | u64          | The drive probes the round started.                                                           |
| `coord.route`                 | `lanes_before`, `lanes_after`                                              | u64          | The lanes when the round began, and after its plan.                                           |
| `coord.route`                 | `scans_routed`, `scans_held`                                               | u64          | The scans given to a lane, and those kept for a later round.                                  |
| `coord.route`                 | `turned`                                                                   | u64          | The files turned since the last round.                                                        |
| `coord.route`                 | `next_due_ms`                                                              | number       | When the coordinator looks again without a wake; not set when it need not.                    |
| `coord.turned`                | `volumes`, `lanes_woken`                                                   | u64          | The volumes of the turned files, and the lanes woken for them.                                |
| `coord.turned`                | `unknown`                                                                  | bool         | Whether a file's volume was not known, so every lane was woken.                               |
| `drive.probe`                 | `place`, `broken`                                                          | text, bool   | The place the probe found, and whether it is one to ask about again.                          |
| `drive.probe`                 | `taken`                                                                    | text         | What became of the answer: `current`, `superseded`, or `root_gone`.                           |
| `drive.probe`                 | `retry_in_ms`                                                              | number       | When the root is asked again, if it is.                                                       |
| `lane.park`                   | `waited_ms`, `stopped`                                                     | number, bool | How long the lanes took to end their rounds, and whether the wait was stopped.                |
| `lane.retire`                 | `waited_ms`, `moved`                                                       | number, u64  | How long the lane took to end, and the scans it gave back.                                    |
| `crop.job`                    | `outcome`                                                                  | text         | `finished`, `stopped` or `failed`.                                                            |
| `crop.park`                   | `volumes`                                                                  | text         | The volumes of the job's files.                                                               |
| `removal.hide`                | `parked_ms`, `outcome`                                                     | number, text | How long the folder's lanes took to park, and `hidden`, `stopped` or `failed`. The files hidden are the record's `items`. |
| `upgrade.look`                | `due`, `outcome`                                                           | bool, text   | Whether a step was due, and `done`, `busy`, `stopped`, `batch`, `failed` or `open_failed`.    |
| `upgrade.keys`                | `waited_ms`, `busy`                                                        | number, u64  | The wait for another instance's folder keys and the tries that found it; not set without one. |
| `scan.root`                   | `scan_id`                                                                  | i64          | The scan's id in the catalog.                                                                 |
| `scan.root`                   | `changed`, `missing`, `folders`, `errors`                                  | u64          | What the scan counted: files changed, files marked missing, folders walked, errors.           |
| `scan.walk`                   | `folders`, `changed`, `unreadable`                                         | u64          | The folders walked, the files changed, and what could not be read.                            |
| `scan.walk`                   | `refused_mounts`, `loops`, `skipped_reparse`                               | u64          | The mounts refused, the loops found, and the reparse points skipped.                          |
| `scan.walk`                   | `batches`, `lock_waits`                                                    | u64          | The batches written, and the waits for a lock.                                                |
| `scan.walk`                   | `complete`                                                                 | bool         | Whether the walk reached its end.                                                             |
| `scan.walk`                   | `unaccounted_ms`                                                           | f64          | The walk's wall time that none of its steps covers.                                           |
| `scan.relist`                 | `entries`, `files`, `changed`, `unchanged`, `restarts`                     | u64          | The entries and files of a streamed folder, how they compared, and the listing's restarts.    |
| `scan.defer`                  | `continued`, `set_aside`                                                   | bool, u64    | Whether the walk continues a first import, and the indexes the walk now owes.                 |
| `scan.index`                  | `stopped`                                                                  | bool         | True when a stop cut the index's build short; it stays owed.                                  |
| `scan.prune_log`              | `owed`, `pages`                                                            | bool, u64    | Whether a prune was owed, and the pages deleted.                                              |
| `scan.forget`                 | `outbox_pages`                                                             | u64          | The pages of the pairing's outbox drained.                                                    |
| `rebind.tier1`, `rebind.tier2`, `rebind.replace_clear` | `batches`                                         | u64          | The batches the tier read, set once, when the tier ends.                                      |
| `rebind.tier1`, `rebind.tier2` | `rebound`                                                                 | u64          | The rows the tier bound to a file's new row.                                                  |
| `rebind.replace_clear`        | `replaced`                                                                 | u64          | The rows that took the identity of the file that replaced them.                               |
| `rebind.tier1`, `rebind.tier2`, `rebind.replace_clear` | `ambiguous_found`                                 | u64          | The rows for which the tier found several candidates.                                         |
| `pass.rebind`                 | `rebound`, `replaced`, `ambiguous`, `unpaired_with_data`                   | u64          | The pass's totals: `ambiguous` rows were left unbound, and `unpaired_with_data` rows have children, which no tier pairs. |
| `catalog.wal_ceiling`         | `wal_bytes_after`                                                          | u64          | The WAL's bytes at the end.                                                                   |
| `catalog.wal_ceiling`         | `paused`                                                                   | bool         | Whether it paused for a reader in the way, once the RESTART checkpoint has run.               |
| `catalog.wal_ceiling`         | `stopped`                                                                  | text         | After which checkpoint a stop cut it short.                                                   |
| `cursor.build`                | `spilled`                                                                  | bool         | Whether the sort went to disk.                                                                |
| `import.run`, `hashes.run`    | `pending`                                                                  | u64          | The files the pass had to do.                                                                 |
| `import.run`                  | `analysed`                                                                 | u64          | The files analysed.                                                                           |
| `hashes.run`                  | `stored`                                                                   | u64          | The files whose hashes went into the catalog.                                                 |
| `import.run`, `hashes.run`    | `changed`, `guard_rejected`, `unreadable`, `stopped`                       | u64          | The files left for a later pass: changed while read, refused by the writer's guard, not readable, given to the pass but not run because of a stop. |
| `hashes.run`                  | `stopped_in_hash`                                                          | u64          | The videos stopped inside their hash; still owed.                                             |
| `hashes.run`, `borders.find`  | `jpeg_fallbacks`                                                           | u64          | The JPEGs that libjpeg-turbo refused and the full-size fallback decoded.                      |
| `pairing.run`                 | `malformed`, `repended`                                                    | u64          | The analyses whose stored hashes don't read, and their files made pending again.              |
| `pairing.run`                 | `slices`, `pairs`, `guarded`                                               | u64          | The slices of owed pictures, the pairs stored, and the write transactions that read their pictures' analyses again. |
| `import.run`, `hashes.run`, `pairing.run` | `complete`                                                     | bool         | Whether everything owed was looked at.                                                        |

Event fields the emitters use (the names as the crates write them):

| Field                                                                                                                  | Type           | Where                         | Meaning                                                                                       |
| ---------------------------------------------------------------------------------------------------------------------- | -------------- | ----------------------------- | --------------------------------------------------------------------------------------------- |
| `error`                                                                                                                | text           | failures across crates        | The error's chain, as text.                                                                   |
| `file`                                                                                                                 | u64            | app, desktop                  | A file's id in the catalog.                                                                   |
| `folder`                                                                                                               | u64            | catalog                       | A folder's id.                                                                                |
| `files`, `notices`, `changes`, `attempt`                                                                               | u64            | catalog, app, desktop         | Counts the message names.                                                                     |
| `kept`                                                                                                                 | u64            | catalog                       | Rows kept as they are when a folder is folded into another.                                   |
| `path`, `copy`                                                                                                         | text           | catalog, desktop              | A local path. Never shared raw (see "Privacy").                                               |
| `from`, `to`                                                                                                           | u64            | catalog                       | Schema versions of a one-time upgrade.                                                        |
| `catalog`                                                                                                              | text           | catalog                       | The catalog file's name.                                                                      |
| `caller`, `mode`, `busy`, `log_frames`, `ckpt_frames`, `frames_left`, `wal_bytes_before`, `wal_bytes_after`, `ms`      | text, numbers  | catalog (`catalog.checkpoint`) | Who checkpointed and how, SQLite's result row (busy, frames in the WAL, frames checkpointed), the WAL's bytes before and after, the time. `info` when it moved frames or was busy, else `debug`. |
| `source`                                                                                                               | text           | app inbox                     | The inbox notice's source.                                                                    |
| `notice`                                                                                                               | text           | app inbox                     | The notice's text.                                                                            |
| `part`                                                                                                                 | text           | app                           | Which part of a file's image failed.                                                          |
| `decision`                                                                                                             | text           | app (tuner)                   | A tuner decision, as the tuner words it.                                                      |
| `wake_by`, `wait_for`                                                                                                  | text           | orchestration                 | What woke a waiting thread, and what it waited for.                                           |
| `wall_ms`, `readers`, `workers`, `readers_busy_pct`, `workers_busy_pct`, `sink_busy_pct`, `writer_busy_pct`, `verdict` | number or text | jobs (`pipeline.report`)      | The pass's stage shares and the stage it was busiest in.                                      |
| `readers_chosen`, `readers_min`, `readers_max`, `tuner_reason`, `tuner_changes`, `tuner_probes`                        | number or text | jobs (`pipeline.report`)      | The tuner, when the pass is tuned.                                                            |
| `ring_peak`                                                                                                            | u64            | jobs (`pipeline.report.feed`) | The most places the ring of a pass in index order had; 0 for another pass.                    |
| `unit_kind`, `unit`, `unit2`                                                                                           | text, u64, u64 | `unit` records                | The slow unit: its kind (`file`, `identity`, `folder`, `batch`, `other`) and its ids.         |
| `label`                                                                                                                | text           | `unit` records                | The unit's label (a path or a name), made only for a slow unit.                               |
| `ms`, `cpu_ms`                                                                                                         | f64            | `unit` records                | The unit's wall time, and its CPU time (`null` when its class does not read the CPU).         |
| `steps`                                                                                                                | text           | `unit` records                | The unit's breakdown: `name=ms` for each step closed directly under it (12 names, `other`). |

Fields the watchdog writes: on a `snapshot`, those under "Snapshots"; on a stall verdict `verdict`, `span`, `sid`,
`lane`, `pass`, `quiet_ms`, `process` (`cpu_cores`, `io_bytes`, `page_faults` over the tick), `threads` (the least
recently moved first, as in a snapshot), `write_lock`; on a straggler `age_ms` and `thread`; on the main-thread rule
`quiet_ms`, `process` and `thread`; on `watchdog.overshoot` `dt_ms`, `cause` (`suspend` or `starve`), `last_tick_ms` (the
previous tick's own time) and `cpu_cores`; on `flow imbalance` `whole`, `whole_n`, `parts`, `parts_n`, `difference`,
`span_name`; on `stacks` `tid`, `serial`, `name`, `reason`, `samples`, `file`, `offset`, `top` (the most frequent stacks,
`count` and `stack`, innermost 24 frames), `error`.

Fields of the `session` and `session_end` records: listed under "The record".

## The watchdog's verdicts

As they appear in the `msg` of a record:

| Verdict                                    | Level                   | When                                                                                                                                                                                                                             |
| ------------------------------------------ | ----------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `stalled (all idle)`                       | warn                    | The span's subtree has not moved for 120 s, and every thread in it is idle, none paused or parked. Not for a resident span, whose threads wait for work between jobs; the spans of its work below it are judged for themselves.     |
| `stalled`                                  | warn                    | The same, with CPU about zero, I/O about zero and page faults flat.                                                                                                                                                              |
| `blocked in I/O, progressing`              | info                    | The subtree is quiet, but I/O or faults are moving.                                                                                                                                                                              |
| `busy-quiet`                               | info, warn after 30 min | CPU is high and the subtree has not moved. Its active threads are sampled (see "Stack samples").                                                                                                                                |
| `busy-in-sql`                              | info, warn after 60 min | Only SQLite's progress ticks are moving while the span's own loop has been flat for 10 min.                                                                                                                                      |
| `straggler`                                | warn                    | One thread that is not idle, paused or parked has not moved for 15 min, whatever its siblings do.                                                                                                                                |
| `main thread not ticking`                  | warn                    | The thread named `main` (the UI thread, which ticks on a timer) ticked before and has not ticked for 5 s while the process uses half a core or more. A `main` that never ticks (a command line's) is not judged.                |
| `snapshot`                                 | info                    | See "Snapshots".                                                                                                                                                                                                                 |
| `watchdog.overshoot`                       | info                    | A tick came more than twice its interval late. `cause: suspend` (at least 10 s late with CPU about zero: the machine slept): the quiet times restart after it. `cause: starve` (shorter, or with CPU): nothing is reset, and the deltas are over the real interval. |
| `a span has been entered for over an hour` | warn                    | Once per span.                                                                                                                                                                                                                   |
| `log write blocked N s`                    | warn                    | A write has run for more than 5 s; the record goes to the fallback file.                                                                                                                                                         |
| `previous run ended with these spans open` | warn                    | At a later start, a run found dead; its last snapshot's spans are shown.                                                                                                                                                         |
| `flow imbalance`                           | warn                    | A span closed with a declared balance that does not hold (see "Steps, flows and balances").                                                                                                                                     |

A paused or parked thread exempts its span from the stall verdicts: a pause or a hold is a wait by design. Each verdict
repeats at most every five minutes for one span or thread.

## The trace stream

`<run>.trace` follows every file through the run: each `pg_span::trace(name, value)` call, each unit's begin and end, each
step closed directly under a unit, and each `link_units`, as a fixed-width binary record (32 bytes: the time since the
thread's previous record, the name's code, the op, the unit and a value). Records go into the emitting thread's own ring
(4,096 records), not through `tracing`: one ring store per record. One drain thread (`pg-trace`, `pipeline::trace`)
drains the rings when one passes half full, a writer waits, or every quarter second, and appends them to the file in
zstd-compressed blocks of about 1 MiB, with the name table (code to name) after the records that use it.

The stream **never drops**: a writer whose ring is full waits for the drain (each such wait is counted, `trace_waits` in
the snapshot), so no record is lost and no ring grows. The memory is one ring per thread, never per file. The stream is
off until the drain runs (every call is then a no-op), and off again at shutdown; the drain itself never traces.

The file: the magic `PGTRACE\0`, the format version (`u32`, 1) and the record width (`u32`, 32), then blocks, each a kind
byte (`N` names, `R` records), the uncompressed and compressed lengths (`u32` each) and a zstd frame. A names block holds
`code u32, length u16, UTF-8`; a records block holds chunks of `thread serial u64, OS id u64, base time u64 (µs on the
mono_ms anchor), length u32, records` (the record layout is in `crates/span/src/trace.rs`). A file cut short by a crash
reads up to its last whole block. `pg-driver log trace` reads it.

## Stack samples

The watchdog asks for a thread's stack when its innermost open step has been open for a minute, or when a busy-quiet
verdict names its span (its threads that are not waiting); at most once per thread per 10 minutes, and 4 threads per
tick. The `pg-sampler` thread (`pipeline::stacks`) takes 20 samples 50 ms apart (`pg_platform::sampler::Sampler`: on
Windows the thread is suspended for the copy of its stack only, tens of microseconds; on Linux a signal walks its frame
pointers), folds them (identical stacks counted once, root first), appends them to `<run>.stacks`, and writes a `stacks`
record with the top stacks and where the section starts. The watchdog never samples on its own thread.

The stacks file is text, one section per sampling:

```text
# sample t=<wall ms> tid=<tid> name=<thread name> reason=<why> samples=<taken>/<asked>
# module <index> 0x<base> 0x<size> <debug id or -> <path>
<root frame>;...;<innermost frame> <count>
```

A frame is `<module file>+0x<offset>` (an RVA on Windows, the ELF address on Linux), or `0x<address>` outside every
module. The module lines carry the debug id (the PDB's GUID and age, or the GNU build id), so the file is symbolised
offline, on any machine with the build's symbols: on Windows with `tools/profiling/callgraph/symbolize.py`'s dbghelp
setup (it names `module+0xrva` addresses), on Linux with `addr2line -e <module> <offset>`. The folded lines are what
flame-graph tools read. On Linux the walk follows frame pointers: CI's Linux job and the container build with
`-C force-frame-pointers=yes` (their `RUSTFLAGS`). A Linux build made elsewhere needs the flag for deep stacks, and a
library without frame pointers (the Qt kit's, for one) can end a stack early.

`pg-driver sample --pid <pid> [--tid <tid>] [--count N] [--interval-ms M]` samples another running process the same way
and prints the sections on stdout (Windows x64; Linux can't attach to a process that is not its child). It takes `N`
rounds, `M` ms apart, each sampling every thread once (or the one `--tid`), so all the threads are sampled over the same
window; the threads are listed again each round, so one that starts during the sampling is sampled too. A thread's
`samples=` is what it gave of the rounds it was listed in.

## Reading a run file

The `pg-driver log` subcommands read a run file (and the files a later run finds). They stream the file: one record in
memory at a time, plus what the report keeps, so a many-gigabyte run, or one that died half way, is read whole.

- `pg-driver log open <file>`: the verdict and the last snapshot. The verdict is one of `running` (progressing, stalled,
  busy-quiet, or idle), `live but silent` (the sidecar is held and no record has come for twice the snapshot interval),
  `ended cleanly`, or `died`. The ages are against the last record's write time. Beside it are the spans still open
  (`open_spans`) and two counts of records that don't match: `unmatched_ends`, the `end` records with no `begin` (a log
  attached late can have some, as its first records were dropped), and `repeated_begins`, the `begin` records of a span
  already open (the file is damaged, or holds more than one run).
- `pg-driver log summary <file>`: one row per span name, the largest total first (count, total and self seconds of wall
  time, share, items, rates, failures), then the tallies per span name (each instance's `own`; the `rolled` ones, marked,
  from the instances without an ancestor of the same name; for schema 1 the instances with such an ancestor are left
  out), then the flows.
- `pg-driver log tail <file> [--records N]`: the last N records (200 by default), one JSON object per line.
- `pg-driver log steps <file> [--older-ms M]`: the open steps of the newest snapshot, the oldest first, with their
  threads, spans, units and items; then per span the time its threads spent in each step over the snapshot's interval
  and the time no exclusive step covered; then the newest stack samplings.
- `pg-driver log units <file> [--top N]`: the slow units: a total per unit class, then the N slowest (50 by default) with
  their labels, times, CPU and breakdowns.
- `pg-driver log trace <file> [--unit kind:id]`: the trace stream of the run (the run file's `.trace`, or a `.trace` file
  named), one record per line: time (ms), thread, op, name, unit, value. With `--unit` (`file:12`, `identity:3:77`,
  `folder:5`), only the records of that unit and of the units linked to it.

## Tests

`pg_testkit::capture_records(|| ...)` runs a closure under the real file layer (on the test binary's one subscriber) and
returns its records as JSON. The capture holds what every thread of the process emitted meanwhile, other tests'
included; `pg_testkit::own_records` keeps the span trees begun on the calling test's thread (and their descendants on
any thread). `pg_testkit::assert_coverage(&records, "span.name", 0.9)` asserts that every closed span of that name among
the test's own records has at least that share of its `active_ms` covered by its exclusive steps (`own` and `rolled`
tallies of kind `step`), and names the uncovered share and the steps on failure.

## Privacy and what to share

- A run file contains local paths (the data folder in `session`, file and folder paths in events, the slow units'
  labels) and the names of the folders and files the library holds. It is not to be shared raw. The trace file holds ids
  only; the stacks file holds module paths.
- To share a finding, share the output of `pg-driver log summary`, `log open`, `log steps` or `log units`, with the paths
  removed, or the few records that show it.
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
when CPU is about zero. Known long statements run under `in_statement`, which names them, and the write lock's holder is
recorded by the catalog's write transaction (`held by pulse N since X ms, thread T, span S, step P`; the watchdog adds
the hold's age). A holder in another process is reported as `unknown (other process)`.

The SQL profile (`sql:<statement>` tallies) times each statement from its start to its end event in the hook (SQLite's
own profile time is quantised to 15.6 ms on Windows); its `items` are the result rows. A run starts at its first step,
after any recompile, so a statement's time never holds the time SQLite spent compiling it again. Those recompiles are
the flows `sql.reprepare:<statement>` beside it: their `items` are the recompiles, read from the statement's own counter
(`SQLITE_STMTSTATUS_REPREPARE`). Every connection runs with the query planner stability guarantee
(`pg_dbfile::install_progress`), so a bound value never asks for one; a count is a schema change (a `CREATE TEMP TABLE`
on the connection, an `ALTER`) or a regression. Without the guarantee, a cached statement whose plan SQLite tied to a
bound value (the relist's probe: `WHERE file_id = ? ORDER BY missing` over `links_file`) was compiled again at every
use: in the relist, that was two thirds of the walk's time.

## Retention

No file has a size cap, and none is rotated. Each run has one file, so a run is never cut short.

- At attach, a background pass (on the `pg-restart` thread) deletes the **dead** run files older than 90 days. It never
  deletes the newest 20 run files, and never a file whose sidecar is held (`Live`) or whose state cannot be read
  (`Unknown`): an unreadable state is skipped, never deleted.
- The same pass keeps the `.trace` and `.stacks` files of the **newest 5 runs** that have one and deletes the older ones
  (never the current run's, and never a live run's): they are large.
- The same pass is the **restart story**. For every run file without a `session_end` whose sidecar is `Dead` (the
  current run excluded), it reads the run's last snapshot, appends `session_end` with `died` set (only the caller that
  wins the sidecar's lock appends it), and writes one warning, "previous run ended with these spans open", listing the
  spans the snapshot had open. A run is marked once: the next start finds its `session_end` and says nothing more.
- Shutdown waits up to 2 s for the pass. A process that exits later than that leaves the pass to finish or not, and the
  next start marks whatever it did not reach.
- Fallback files in the platform's temp folder (`pg-gallery-fallback`, written when the log cannot be attached or a
  write blocks) are removed by the same pass when they are older than 7 days.
- A sidecar the pass could not remove is said in a warning, with how many (`count`) and the first `error`.
- Old `gallery.log` files from before this change are left untouched.

This is decision 1 of the logging plan (in git history up to commit `4edbffab`); the reversed notifications decision is in
[`NOTIFICATIONS_DESIGN.md`](NOTIFICATIONS_DESIGN.md).

## When a stall names no code: a debugger by hand

The watchdog samples the threads of a long step or a busy-quiet span itself (`<run>.stacks`), and `pg-driver sample`
samples a running process on demand. When neither can (a platform without a sampler, a process the sampler can't
attach to, or a stack the frame walk can't follow), take the stacks with the Windows SDK's console debugger, `cdb`
(Debugging Tools for Windows), while the process is still in that state:

1. Note the `pid` from the `session` record and the `tid` of the busy thread in the last snapshot (`threads`,
   `top_threads`).
2. Attach without stopping it for long, print every thread's stack, and detach:
   `cdb -pv -p <pid> -c ".symfix+ <cache>; .reload; ~* kn 50; qd"` (`-pv` attaches non-invasively: the process is not
   left suspended; `qd` detaches). `~~[<tid in hex>] kn 50` prints one thread's stack.
3. Find the thread with the same id: its stack names the code the time went into. Repeat a few times a second apart: a
   frame that stays is where the thread is stuck.

On Linux, `gdb -p <pid> -batch -ex "thread apply all bt 50"` does the same. To keep the whole process for later, write a
dump instead (`cdb -pv -p <pid> -c ".dump /ma <file>; qd"`, or `gcore <pid>`). A dump holds the process's whole memory,
including the library's paths and any part of the catalog it read. Treat it as the run file: do not share it raw.
