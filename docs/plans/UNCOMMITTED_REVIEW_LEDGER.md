# Review of the uncommitted changes

> Record: content as of commit `227ca736`, 2026-12-22.

Started 2026-12-22, against `f12ace5e`. It covers every file `git status` lists:
374 files, 11771 lines added and 7398 removed. This ledger is not in the list.

A file is `reviewed` once its whole diff has been read, with the code around it where the diff alone does not settle a
question. `pending` means not read yet. The findings column holds the numbers of the entries under Findings.

## Fixes

Status: every fix is made, on top of `227ca736` and not committed; the Status table below says where one differs from its
entry, and holds the gate's result. Every fix was attacked by an independent reviewer on 2026-12-22, for whether it is
the most proper one. The main objections were checked against the code, the smaller ones and the lists of further sites
were not all, so each is checked again when its fix is made. The entries below hold the corrected fixes.

`unused_results` stays at `deny`. Most findings come from bending each call site around it on its own. The fix is a few
shared operations that return nothing, so an old value is discarded in one place, under a name that says so. An ignored
result anywhere else still fails the build. F-1 and F-2 live in `pg-model`, a leaf crate; a crate that needs them and
does not depend on it yet (`span`, `exiftool`, `testkit`) gets the dependency and its line in `tools/crate-layers.txt`.
The findings below name these forms:

- **F-1, counters and gauges.** Three atomic types, each with only the operations that fit it, all returning nothing.
  Each changes its atomic in a `compare_exchange_weak` loop, which leaves no result to discard (`update` is newer than
  our `rust-version`, and `fetch_update` is deprecated). The ordering is relaxed: these are meters.
  - a counter, which only adds and stops at the maximum;
  - a peak, which only rises, with a read and a take;
  - a gauge, moved only through an owned share: the share knows what it added, `set(&self, n)` moves it by the wrapped
    difference (a gauge must not stop at the maximum, or a later give-back takes off too much), and dropping it gives the
    amount back. A share is either held inside the state it measures, under that state's lock, or travels with the item
    it counts, and the receiver drops it.

  Three things are not F-1. A count under a lock with the state it belongs to stays there. A reading that several threads
  write as an absolute value (CPU permits) is a plain atomic `store`. A number whose new value the caller uses, or that
  readers use to order their work (`epoch`, `generation`), keeps its own code.
- **F-2, maps, sets and queues.** Extension traits, one for each kind, for `BTreeMap`, `BTreeSet` and `VecDeque` (the hash
  ones are banned by `clippy.toml`): `put` (insert or replace), `put_new` (F-3), `keep_first` (insert only when absent),
  `forget` (remove), and for a queue `drop_front` and a push that keeps the last N. A set's `put` and `forget` are
  `replace` and `take` inside, so nothing is discarded unseen. A vacant map entry gets `fill`. An `Option` gets
  `keep_first` too. `serde_json::Map` gets one `set` function in `pg-log`, which `Record`'s setter also calls. No type gets
  a `Default` for any of this. Each changed site is first sorted into replace, keep the first, or must be new, since they
  are different operations. A plain `drop(x)` of an owned value stays where it already reads well.
- **F-3, a key that must be new.** Three cases:
  - a duplicate can come from outside (a file, a caller's input): a checked error, before any state changes;
  - the code already branches on whether the key is there: one `entry` or `match` replaces the check and the insert, and
    the vacant side uses `fill`;
  - the key is unique by construction (a ticket, a piece read once): `put_new`, which inserts first and then has a
    `debug_assert!` on what was there; in release it replaces, as before the change. No error path for a state that
    cannot occur.
- **F-4, SQL whose row count matters.** One check in `pg-dbfile`: `expect_rows(changed, expected, what)`, with an error
  type of its own that names the row. It checks the count and does not run the statement: the caller does, since
  statements are held in structs, run raw, built with `format!`, or must not be cached (a tagged write). Functions that
  return a bare `rusqlite::Result` and check a count move to their crate's `Result`, and `Expected::new` takes that type.
  Only for `INSERT`, `UPDATE` and `DELETE`: after any other statement the count is a stale one. Not for a statement that
  may rightly change no row: a delete another connection may have made first, an upsert with a `WHERE`, a mark.
- **F-5, SQL where any row count is right.** Its sibling: `any_rows(changed)`, which returns nothing, used as
  `any_rows(stmt.execute(..)?)`. No `debug!` line only to use the count.
- **F-6, tests.** Assert the unwrapped value, so a failure shows the error and nothing is left over. A value with no
  meaning for the test is bound under a name. An assertion inside a job whose panics are caught proves nothing: the value
  is sent out and asserted on the test's own thread. Test counters are F-1, not a mutex, unless the test needs the new
  value.
- **F-7, reading bytes.** Two functions in `pg_platform::file` that append to the caller's buffer and return only success
  or failure: to the end, and up to a limit. The buffer is the caller's because some callers keep it from file to file or
  read a head first. A third, built on them, seeks and returns the bytes of a range. Nothing compares `read_to_end`'s
  count with what it appended. A read whose count ends a loop stays as it is.
- **F-8, span fields.** One function in `pg-span` that sets a declared field of a span and returns nothing, and that
  `Counts` uses too. Its `debug_assert!` that the field is declared must pass for a span with no metadata: a span the
  filter turned off has none, and `has_field` is false for it. The counters are declared by `pg_span!` and `resident!`
  again. **The file layer must learn to keep these fields first**: `on_record` in `layer.rs` keeps only the counters
  (`items`, `bytes`, `failed`, `paused_ms`, `total`, `lane`, `pass`) and drops every other field, now and at HEAD. `Live`
  gets a map of the fields recorded after the span began, the last value winning, and `on_close` writes it into the end
  record's `fields`. `LOGGING.md` says so. A test in `layer.rs` checks the end record itself, since the tests' capture
  keeps every field and hid this.

F-1, `put`, `forget` and `keep_first`, a set's forms, `fill` and `drop_front` were compiled with the pinned nightly under
`unused_results`, `dropping_copy_types`, `dropping_references`, `drop_non_drop`, `mutex_atomic`,
`let_underscore_must_use`, `let_underscore_untyped` and `incompatible_msrv`, with no hit and no `let _`; their small tests
pass. F-4, F-5, F-7 and F-8 were compiled when the fixes were made.

Order of work:

1. Add the shared forms with their tests, and run those tests before anything depends on them. The file layer's part of
   F-8 comes before any event is turned back into a field.
2. Make the structural fixes, which delete or rewrite code that step 3 would otherwise convert first: U-04, U-06, U-08,
   U-14, U-14b, U-14c, U-15, U-16, U-24, U-26, U-27, U-30, U-47 and U-53.
3. Go through every hunk of the diff, not only the sites listed below and not by searching for known idioms, and move each
   site changed for `unused_results` to its form.
4. Fix the remaining findings, the low ones included.
5. After each step run `cargo check --workspace --all-targets`. At the end run the whole gate once: `just lint`,
   `just test`, `just test-qt`, `just test-tools`, `just test-eval`, `just qmltest` and `just check-linux`. The last is
   needed because Windows never compiles the Linux code of U-08. Record the result in each entry here.

## Status

| Entries                                             | Status            | Note                                                                                                                             |
| --------------------------------------------------- | ----------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| U-01, U-02                                          | done              | The boundary rule has three new tests.                                                                                           |
| U-03, U-03b, U-03c, U-34, U-37, U-48                | done              | The gates of `library/src/park_tests.rs` and `library/tests/lanes.rs` were the same shape and moved too.                         |
| U-04                                                | done              | The ring's peak is the field `ring_peak`.                                                                                        |
| U-05, U-05b, U-05c, U-05d, U-05e, U-05f, U-19, U-40 | done              | A `retain` that is left is on a list, or on a set looked up by a part of its key. A `fetch_add` that is left has its value used. |
| U-06, U-07, U-08, U-53                              | done              | U-08 is Linux code: only `just check-linux` compiles it.                                                                         |
| U-09, U-10, U-18, U-20, U-21, U-22                  | done              |                                                                                                                                  |
| U-11, U-12, U-13                                    | done              |                                                                                                                                  |
| U-14, U-14b, U-51                                   | done              |                                                                                                                                  |
| U-14c                                               | done, differently | In the catalog `respell` returns nothing: `tree::ensure_spelled` ensures the place and respells it.                              |
| U-15                                                | done              |                                                                                                                                  |
| U-16, U-55                                          | done, and more    | The run file's end is bounded as a whole (5 s). The fallback file has a writer thread: no one waits for its disk without bound.  |
| U-17                                                | done, differently | A `Once` and an `AtomicBool` in place of the one `OnceLock`.                                                                     |
| U-23, U-24, U-25, U-26, U-27                        | done              |                                                                                                                                  |
| U-28, U-31, U-38, U-42, U-47                        | done              | `LOGGING.md` has the fields.                                                                                                     |
| U-29                                                | withdrawn         |                                                                                                                                  |
| U-30                                                | done, differently | `found_in` asserts its answers against the rows. It showed a bug, fixed: a creation time filled in was not told as a change.     |
| U-32, U-33, U-35, U-39, U-43, U-44, U-50, U-52      | done              |                                                                                                                                  |
| U-36                                                | done, differently | `insert_seen` keeps `OR IGNORE`, since its count is used.                                                                        |
| U-41                                                | done              | Three older ones in `app/src/inbox/journal.rs` too.                                                                              |
| U-45                                                | done              |                                                                                                                                  |
| U-46                                                | done              | One guard for the three settings: `catalog/src/held_setting.rs`.                                                                 |
| U-49, U-54                                          | done              |                                                                                                                                  |

The gate, run on the final code on 2026-12-22, all passed:

- Windows: `just lint`; `just test` (3087 passed, 23 ignored); `just test-qt`; `just qmltest` (497 passed);
  `just test-tools` (294 run, 5 of them skipped); `just test-eval` (60 passed).
- Linux: `just check-linux`, whole (3076 Rust tests passed, 18 ignored, with the one skip `docker/check.py` exempts).

Found and fixed after the entries below, most of them by the gate:

- A creation time that a walk filled in was recorded as no change, so the views were not told (`record_file` in
  `catalog/src/writers.rs`). It is a change now. The assertion of U-30 showed it.
- Two module cycles that these changes had made. `desktop-shared`: the mapping between `Purpose` and the QML enum was
  moved beside `Purpose`, which the bridge uses; it is in `picker.rs` now. `log`: `use super::install;` also imports the
  function `lifecycle::install`; the driver imports `install::{self}` again, with a comment that says why.
- `pg_testkit::capture` returned the records of every test that ran meanwhile, so a test could fail, or pass, on
  another's. It returns the calling test's own; a service's thread joins with `join_capture`, and `capture_all` is the
  old behaviour, for the one test that needs it. The tests that search `capture_records` search their own records too.
- Two test setups of the catalog's rebuild that relied on a missing `meta.run` row being ignored.

## Findings

- **U-01** (medium) The lookahead `(?=\s*\()` in `PG_LOG_RUNTIME` lets a call made through an import pass the rule: `use pg_log::shutdown; shutdown();`, and a call passed as a function value, matched before and do not now. The aim was only to skip a record target in quotes. A turbofish call passes too. Fix: drop the lookahead and match on the text with its strings blanked (`mask`, as rule 10 does), so a target in quotes is never seen. Also flatten each `use` tree rooted at `pg_log`, with its groups and renames, and refuse a path that ends in a runtime name, that is `pg_log` or `pg_log::pipeline` itself (`self` included), or that is a glob of either: each of those lets a later short call pass. Test a call, a function value, a turbofish, each import form, a quoted target, and one import that stays allowed.
- **U-02** (low) The comment on `unused_results` says "Enabled with zero sites", which reads as if it had no hits; 814 lib and bin sites were fixed for it (the ledger row). Fix: say that the sites are fixed.
- **U-03** (medium) The pipeline meters (`Gauge`, `Clock`, `Counter`) and the gate counters went from relaxed atomics to one `Mutex` each. Nothing needed it but the lint: `fetch_add` returns the old value, which `unused_results` flags. Readers, workers, feed, sink and sampler now take a lock for every statistic, several times a file. Correct, and cheap beside a file read, but the design was changed to satisfy a lint. Fix: F-1 for `Clock`, `Counter`, `sent` and the pool's clocks. The queue gauges `raw_queued` and `res_queued` take a share made before the send that travels with the message, for each kind of outcome (U-54). `kept` is one share of the calling thread. `permits_free` and `permits` are plain atomic stores: each worker writes the same absolute reading, so shares would add up to a wrong total. The gate's `Waits`, the trace's `Demand` and the counts in `log/src/pipeline/file.rs` stay under their locks, since each add is made while that lock is held or beside it.
- **U-04** (low) The two production checks `held_rows > window` in `Ordered::place` and `Ordered::admit` cannot fail: `offset < window` is checked first and each slot holds one row. They replaced the test-only `RING_PEAK`, so the slow-head test no longer asserts the bound itself. `held_rows` also counts filled slots, where the memory bound is the ring's length. Fix: drop `held_rows` and both checks. The pass's `Timing` gets an F-1 peak of the ring's length (`held.len()`), raised in `place` and `admit` and reported with the feed's meters. The slow-head test runs with a `Timing` of its own and asserts the peak is at most the window. That test is `#[ignore]`d, so a fast one drives `Ordered` directly (places out of order, a spill, an admit) and asserts the bound after each step.
- **U-05** (low) Idioms bent around `unused_results`: `drop(queue.drain(..1))` for `pop_front`, `map.extend([(k, v)])` for `insert`, `*map.entry(k).or_insert(v) = v` for `insert`. They need a comment to be understood, and `drain(..1)` panics on an empty queue where `pop_front` does not (each site is guarded today). Fix: F-2, each site sorted first. Two shapes want more than a swap: a queue kept to its last N gets one bounded-window operation in place of push and drop, and the log's record fields get one setter on `Record`, over the `set` that its plain maps use. The same class, first missed here: `app/src/images.rs`, `dbfile/src/profile.rs`, `desktop-gallery/src/gallery/parts.rs`, `desktop-search/src/yandex.rs`, `crop/src/lib.rs`, `metadata/src/container.rs`, and the log's `record`, `install`, `panic`, `stacks`, `trace`, `watch` and `summary`. A `put_new` written by hand, or with a warning in its place: `desktop-core/src/mount_events.rs`, `model/src/path.rs` and `catalog/src/cache.rs`.
- **U-06** (low) An identity read that panics is not told to the read that waits for it: `IdentitySlot::drop` records the key as unready, but nothing is offered to the handoff, and the read holds a sender itself, so it never sees a disconnect and waits out its whole deadline (5 s). A listing that panics is told at once (`ListingRun::drop`). It was so before the change too. A second read asked for meanwhile stays in `redo` with no one to run it, and the key's next read then runs twice. The ceiling and failed-spawn paths of `start` leave a key in `redo` in the same way. A hook that panics replaces a good cached answer with `Unready`. Fix: catch the panic where it happens (`catch_unwind` around `identify`) and turn it into an error. The loop then does everything as for any failed read: the version check, the record, the offer, the hooks and the read asked for again. The same around `listing()`. The drops stay only to free state (the slot, `inflight`, `redo`, `running`): they do not record, offer, call hooks or spawn, since a second panic while unwinding ends the process. The key stays in flight until its answer is offered, as now: releasing it first makes an answer late that came in time. `start` takes the slot and marks the key in flight in one step under one lock, and a failed spawn removes the key from both sets under it. Test a panic with a read waiting, with a second read asked for, and after the deadline.
- **U-07** (low) `Suspended::drop` formats and logs when `ResumeThread` fails. The thread is then still suspended and may hold the heap lock, so the allocation can hang the sampler. Fix: `resume(self)` returns the system's error code, and takes the thread out so that the drop does not resume it twice. `hold_and_copy` resumes in one place, after an inner function has worked out its answer; a failed resume replaces that answer, "grow the buffer" included, since growing allocates while the thread is still held. `copy_stack` then returns at once with the bare error code, which allocates nothing, and the sampler remembers that thread and does not suspend it again. The sampler of another process resumes the same way. The report is the error already in the `stacks` record, and is best effort: that thread stays suspended. The drop is only the fallback for a panic, and neither formats nor logs.
- **U-08** (medium) `spawn_background` now takes a `configure` closure, which on Linux runs on the one long-lived spawner thread. A panic in it ends that thread, and every later start in the process fails with "the child spawner thread has ended". Before, the caller built the `Command` on its own thread. The change was made because `Command` setters return a value. Fix: `spawn_background` takes plain data, the program and its arguments, and starts it with its three streams piped, which is all its one production caller (`exiftool/src/lib.rs`) sets. The command is built and started in one chain on the spawner thread, so no caller's code runs there and no builder is left to discard. Taking a built `Command` again would bring the discarded setters back at the caller. The Linux tests start `sleep` the same way.
- **U-05b** (low) More of U-05: `map.retain(|k, _| k != key)` for `map.remove(key)` (with comments arguing that the scan is small), `push_str(&format!(..))` for each byte in place of `write!`, and the test counter `Calls`, a mutex in place of an atomic. Fix: F-2 for the maps, and the comments that defend the scans go. The hex text comes from one shared function that pushes digits from a table, which cannot fail and allocates once: `hex_encode` in `model/src/name.rs`, which `FileHash::to_hex` repeats today, made public with an upper-case form for `debug_id.rs`. `Calls` becomes the F-1 counter, except at the two sites that use the new number, which keep a `fetch_add`.
- **U-05c** (low) More of U-05: `*map.entry(k).or_default() = v` for `insert`, for which `Thumb`, `State` and `Slot` were given a `Default` that their own comments call a placeholder; `extend([x])` for a set insert; `drop(kept.drain(..1))` in one file and `drop(recent.pop_front())` in another for the same thing; `match held.recv() { Ok(()) | Err(_) => {} }` in tests for a discarded result. The `Default`s are the worst of these: they are production types that now have a meaningless value. Also, `VolumeSet::Only(Vec::new())` is inserted in `set_lane_volumes` only to be overwritten. Fix: F-2, and remove the three `Default`s. In the tests, what `recv` returned is sent out of the job and asserted on the test's thread, `Ok` where the test sends and `Err` where it drops the sender (F-6): the reader and the point thread catch a job's panic, so an assertion inside would be swallowed. One helper in `pg-testkit` holds a thread this way, in place of the copies in `app.rs`, `point.rs`, `reader.rs`, `yandex/images.rs` and the `pg-jobs` tests. Leave `Hint::svc` and `records_svc` as mutexes: a second attach replaces the worker, and the old `OnceLock` would have kept waking the one that ended.
- **U-09** (low) The doc comment of `spawn_writer` (with the `fault` feature) has two first lines: the old one was kept above the new one. Fix: remove the old line.
- **U-10** (low) `photo_bytes` takes the length from the metadata and refuses a photo whose read gives another count. The check came from the lint (the two counts of `read_to_end` had no use), not from a known fault. It is sound, but it is a new way for a search to fail, so it should be a decision and not a side effect. Decided (2026-12-22): keep the refusal, since a photo that changes while it is read would be sent half old and half new. The length alone does not do that: a photo rewritten at the same length passes. Fix: take the length and the modified time from the open handle before the read and again after it, and refuse when either differs or the bytes read are not that many, worded with the jobs' `ChangedWhileRead`. A writer that still holds the file open can delay its modified time, so this narrows the gap and does not close it.
- **U-11** (high) A gauge can read about 2^64. `Gauge` replaced one `AtomicU64` with a slot per thread, only so that no `fetch_add` result is dropped. The walk adds to `scan.pool_pending` on its slot and a worker takes away on its own; a reader that loads the first slot before the add and the second after the subtraction sums to a negative number, which wraps. The module says the true sum is never negative, but the reader does not see one moment. One atomic cannot do this. It is also about 100 lines, a thread-local search for each file counted, and a lock, for a counter. Fix: F-1, one atomic for each gauge, and remove the slots. The walks, the pools and the thumbnail queue each hold a share, so what a stopped or failed walk added is given back by the drop. The pool's share lives in `PoolState`, under its lock. Test a reader against one share, under a lock, that two threads move.
- **U-12** (medium) The 16 shards of a tally became one cell per thread that ever added, kept until the tally closes. A resident span lives as long as the app, so each short-lived thread that adds to its tallies leaves a cell, and the list only grows; `snapshot` walks it under a lock. Each add also searches the thread's own list. The reason was again the unused result of `fetch_add`. Fix: the 16 fixed shards again, each made of F-1 counters and an F-1 peak. Keep one thing the change got right: sums stop at the maximum, where the old ones wrapped.
- **U-13** (medium) `absorb` and `add` now need the thread-local `MINE`, and add nothing when it is gone. A span adopted by a thread and not released closes in that thread's thread-local teardown, and its roll-up into the parent can then be lost. Before, `absorb` wrote to the first shard with no thread-local, and `add` fell back to it. Fix: with the fixed shards of U-12, `absorb` always writes to the first shard, and `add` falls back to it when the thread-local is gone, both as before. The test adopts a span, adds to a tally that rolls up, and ends the thread without releasing the span.
- **U-14** (low) New error paths for states that the code before them rules out: `claim`, `deliver`, `make_room` and `offer_found` return `Result`, and the pool has a `failure` that ends the walk, only to use what `insert` returned after a check that the key is absent. A mistake in that reasoning now ends a scan, where it replaced an entry before. Fix: a private type in its own module owns the four maps and the held weight. The only way in is `set(key, state)`, with an enum of the four states (offered, found, taken, held), which first takes the key out of whichever map has it; the only way out is `release(key)`. A folder then cannot be in two maps, and the weight is kept in one place instead of six. The four maps stay inside it because the pool needs the first offer, the farthest found one and the counts at each claim, which one map could answer only by scanning past the listings held. Remove the `Result`s and the pool's `failure`, `fail` and `take_failure`, and the `debug!` line in `Pool::add` that only uses what `insert` returned.
- **U-03b** (low) More of U-03: the live span counters and the trace wait count went from atomics to a mutex. The adds are per batch, so the cost is small. Fix: F-1 for `items`, `bytes`, `failed` and `given` in the fake listing, but keep `total: Option<u64>` as one value: before, "is it set" and the total were two atomics, and a reader could see one without the other. The trace's wait count stays in `Demand`: taken out, it leaves a mutex around a `bool`, which needs a suppression. Counting the wait and asking for the drain become one step under one lock.
- **U-05d** (low) More of U-05: `contains_key` and then `extend([..])`, `retain` for `remove`, `push_str(&format!(..))` for `write!`, each with a comment saying it does what the plain call does. `TreeListing::under` and the notices' `keep_seen` collect in reverse only to keep a key's first value. Fix: `keep_first` of F-2 for those, `put` and `forget` for the rest, F-3 where the key must be new, and the hex function of U-05b.
- **U-15** (medium) The WAL hook now keeps the high-water with a load and a store in place of `fetch_max`, and its comment says the hook runs under SQLite's write lock. SQLite calls it after the commit, with the write lock released (`sqlite3_wal_hook`), so two connections can race and lose a maximum. Only tests read `wal_high_water`. `log` and `backfilled` race in the same way, and did before the change: the hook and `note_checkpoint` each set the two in separate steps, so the gauge `catalog.wal_ckpt_lag_frames` can pair one connection's log with another's checkpoint. A lock alone is not enough: events can still arrive out of order, and the hook guesses that the log started over from a smaller number. Fix: read the state instead of guessing it. Under one small lock for each file, the hook and `note_checkpoint` ask SQLite with a checkpoint that does no work (`SQLITE_CHECKPOINT_NOOP`) and store both numbers it gives, the log's frames and those moved. A later store then always holds a later state. The hook's own passive checkpoint runs before the lock is taken. The high-water is raised with the commit's own number. SQLite refuses the question while the connection still has a transaction open: the marks then stay as they were until the next event. Correct the comment. Test it with the events applied in reverse order.
- **U-16** (medium) When the fallback file refuses a record, `append_fallback` submits a report to the pipeline, which waits without bound on a full queue. Its callers are the watchdog's "write blocked" report and the shutdown's "did not finish writing", the two moments when the writer may be stuck, so the watchdog or the exit can hang. Before, the failure was ignored. Calling `file::post_failure` instead would lose the report: only the driver reads that queue, before the log has ended, and the app never does. It would also raise the count that the watchdog reports through the fallback, a loop. The same wait without bound is in the watchdog's stale-frame and free-space records, which run before its "write blocked" check, in the background pass's own records, and in the `session_end` record, which is pushed with the state's lock held. Fix: one function makes every write to the fallback file. When it starts to fail, it keeps that error as not yet said; a write that succeeds clears the failing state. The watchdog offers an unsaid error to the run file without waiting and keeps it for the next tick when the queue is full, so a fallback that keeps failing is reported once and nothing loops. Every other push of the watchdog, the background pass and the shutdown gets a bound, and `session_end` is pushed after the lock is released. The shutdown keeps its line in the fallback file, the only place an app that is closing can leave it. The driver ends the log before it reads the failures, and the comment about "the window's notice" goes. Test it with a fallback that refuses, a queue that is full, and many ticks: one report, and a bounded return.
- **U-17** (low) More structure than the job needs: `SqliteSettings`, `ConfigError::Conflict` and `try_configure_sqlite` guard a conflict that only a test can make. Fix: remove them. `configure_sqlite()` applies the setting once and returns nothing; a refusal is logged there, once, at `warn!`, since it means that a connection was opened too early. `sqlite_configured()` says whether SQLite took it, for the test in `tests/configure_sqlite.rs`. Both read one `OnceLock`.
- **U-18** (low) `OpenReport::unmatched_ends` and `repeated_begins` are counted and nothing reads them. Fix: show both in the driver's `log open` report beside the other counts, and correct their comments. Only a repeated begin says the log is damaged. An end with no begin is also normal in a healthy file, when the log was attached late and its first records were dropped.
- **U-19** (low) `retain(|k, _| *k != key)` replaced `remove(&key)` on maps that grow with the list: `bordered`, `pending` and `unlaid` in `Shown`. Each removal is now O(n) in place of O(log n), once per changed item, so changing many items of a large list is quadratic. The maps in `Grid` (`seeking`) are small. Fix: `forget` of F-2, which is `remove` inside.
- **U-20** (low) Lint-shaped code in the probes: a hand-written `StartGate` (mutex and condvar) in place of `std::sync::Barrier` only because `wait` returns a value, `match writeln!(..) { Ok(()) | Err(_) => {} }` (a `let _` in another form), and `if x.is_none() { x = Some(..) }` for `get_or_insert`. The last is in production too (`app/src/yandex.rs`, the driver's `keep_refusal`). Fix: `Barrier`, with the leader that `wait` names taking the start time; the time then leaves out the threads' start, which the probe's doc says. The `Option`s use `keep_first` of F-2. A probe's stop thread waits on a channel with its time limit, not in a sleep, so a walk that ends early ends it at once; it is then joined and its write error returned. The `abort_in` thread aborts the process next and has no one to return to: it reports a failed write through `pg_platform::diag::failure`, since `eprintln!` can panic and skip the abort.
- **U-21** (low) The helper `one` (one row changed) is written twice, once in each file. In `sorts.rs` it can also stop the probe: the photos to move are picked at random and one can be picked twice, whose second delete changes no row. At HEAD that added a second row in silence. Fix: the check of F-4, the picked photos sorted and made unique first, and a plain `INSERT` for the `INSERT OR IGNORE`.
- **U-22** (low) The `whole` strategy adds to `whole_bytes` and not to `whole_files`, so its line says "read whole 0 files, N bytes". The PNG bench's `check` strategy has the same fault. Fix: one small type in `read_bench` holds both counts, and its one `add(bytes)` moves them together. It does not read the file, since the `prefix` strategy reads only what follows its prefix, and reading that again would change what is measured. In `check`, the files that gave up are then the difference of two counts, which its line says.
- **U-14b** (low) More of U-14: `stamp_lanes` returns an `Invariant` error for a stamp that `get` has just shown to be absent or present, and `route` then ends the round early for it. The `OnceLock::set` checks in `Lanes::start` are of the same kind, but harmless. That early return also skips the retirement of the lanes the round had just dropped. Fix: one `match` on the stamp's entry, with `fill` on its vacant side and no error to return (F-3). Leave the checks in `Lanes::start`: a second start is a caller's mistake that can really be made, and it is refused before anything runs.
- **U-05e** (low) More of U-05: `extend([x])` and `retain` for a set's `insert` and `remove`, `contains_key` and then `*entry().or_default() = v` for `or_insert`, `truncate(len - 1)` and a one-item `splice` for `pop`, `.map(|_| ())?`. Fix: F-2, with `keep_first` for `or_insert`, `strip_suffix` for the truncated line, a `drop_last` on `Chunks` for `Tail::put` (its `pop` returns a `Copy` row, which cannot be dropped without a lint hit), and F-5 where the mapped value is a row count. `checkpoint_passive_by("removal").map(|_| ())` and its like call a form that returns nothing, as the row is already in the log.
- **U-23** (medium) A regression: the thumbnail writer no longer reports its item count. `Span::current().record("items", ops)` became `info!(ops, "thumbcache.writer.ops")`, which is neither a field of the span nor a counter event (its target is not `pg_span::count`), so the end record of `thumbcache.writer` has no `items`. The comment above it says the span takes its items from this event, which is false. Fix: take the span's live counters once at the top of `write_loop` (`pg_span::live`) and count each operation as it is done. The span lives as long as the app, so a value set after the loop would show only at a clean close, never in a snapshot or after a crash. Remove `ops`, the event and the comment. In the same file: F-5 for the statements whose count only feeds a `debug!` line (`thumbcache.retag`, `forget`, `put.replaced`, `forget_chunk`, `forget_height`, `touches_gone` and others), and an F-1 share for `QUEUED`.
- **U-14c** (low) More of U-14: an error after the state has already changed or for a state that cannot occur: `done_unrewritten` fails after the job is marked done, the prober's `start` after its thread has started, `Inbox::push(HealIfDue)` can refuse. `folder_failed` in the catalog's writers has a new error for two ids that name the same folder. The PNG decoder refuses a frame whose size differs from the header. Fix: make the wrong state impossible to write, in place of an error for it. The catalog's call for a finished job is split in two, each with its own effect type: a rewrite returns its generations, any other effect returns nothing, so `done_unrewritten` has nothing to refuse. The prober takes the vacant entry in `start_due` and hands it down to the start, which fills it. `HealIfDue` goes: it is sent once, before the writer starts, so whether a heal is due is an argument of `write_loop`. `folder_failed` compares, it does not insert: `respell` returns the row it already reads, and one function that both `folder` and `folder_failed` use ensures the place and respells it, so there are no two ids to compare. The PNG check is dead code, since the forked `png` refuses such a frame itself (`validate_default_image`): it becomes a `debug_assert_eq!`, and a test shows that an animated PNG whose first frame is smaller than its header is refused, since the output buffer is reused and would show the last picture's pixels.
- **U-24** (low) `run_timed` reports as `seconds` the whole run with the upgrades, where it was the wait for quiet alone, so numbers are not comparable with earlier runs. A stderr that refuses a preparation line now fails an open whose preparation succeeded. In `main`, refused log-failure lines also fail a run that succeeded, with exit code 2, and the JSON is built with `assert!(object.insert("upgrade", ..).is_none())` in production code. The whole run already has a field, `wall_seconds`, which `seconds` now repeats. Fix: `run` returns the wait for quiet again, as at HEAD, and keeps the diff's better point, that the passes are put back after an error too. `wait_quiet` returns nothing and `run` times it; `run_timed`, `settle` and `wait_until_quiet` go. The tests run through one helper that asserts the time is within its limit. One `note(text)` writes a line to stderr, logs a refusal and returns nothing: the preparation steps, the "added" line of `run`, the log's failures and the final error all use it, so a refused line changes no outcome and no exit code, and exit code 2 goes. The JSON is built with its `upgrade` field in place.
- **U-25** (low) `RunFolder`'s drop only prints a failed removal, so a leaked handle does not fail the driver tests that use it, unlike the strict cleanup asked for elsewhere. It also leaves the emptied folder itself, though its doc says it is removed. `Scratch` in `desktop-shared/src/screenshot.rs` is a second copy that only prints. Fix: `assert!(removed.is_ok() || std::thread::panicking(), ..)`, as a plain `panic!` is denied in `pg-testkit`; remove the folder too unless a live scratch root is left in it; and `RunFolder` in place of `Scratch`.
- **U-26** (low) Suppressions added: `float_cmp` is expected on the whole `bridges` module, which also holds files written by hand (such as `gallery_state.rs`), so a real float comparison there is hidden. It is so in `desktop`, `desktop-gallery` and `desktop-search`, and `unsafe_code` is expected with the same width in all six desktop crates that have bridges. Fix: in each crate's `bridges.rs`, put each on the `pub mod` lines that need it, as `unnameable_types` already is there. `float_cmp` needs four: `startup_bridge`, `gallery_bridge`, `viewport_bridge` and `yandex_bridge`, the ones with an `f64` property whose setter is generated. `unsafe_code` goes on every module that holds a bridge macro, `live_reload`, `app_icon`, `clipboard` and `held_keys` included; clippy confirms the list, since an expectation with no hit fails. They cannot go on the bridge module itself: cxx-qt refuses any attribute there but its own and docs. Two bridge files hold code written by hand, which moves out: the `unsafe impl Send` for `YandexJob` to `providers.rs`, with an expectation of its own, and `impl Purpose` to `picker_state.rs`. Correct the docs that say the expectation is on `bridges`.
- **U-27** (low) `write_prefs` and `save_prefs` are the same helper (save, and log the same error), written twice. Yandex's folder save has a third copy. None is needed: `PrefSave::write` posts a notice with the path and the error, and the inbox logs every notice it is given. Fix: `PrefSave::write` posts or resolves the notice and returns nothing, and all three copies go. `PrefStore::update` goes too: only two test setups call it, and they write through `change(..).write()` and assert what the file then holds.
- **U-28** (low) Stale comments: "the span's `jpeg_fallbacks`" is an event field now. The same staleness is in docs/reference/LOGGING.md:328 and docs/plans/IMPORT_TRACING_PLAN.md:266 and 270 (not in the change). They were wrong at HEAD too: the run file never held that field (U-47). Fix: the comments and `LOGGING.md:328` become right once the file layer keeps the fields (F-8). `LOGGING.md` also gets a row for each restored field, and its `batches` row is corrected: the value is set once, at the close, on each tier. The two rows of the import plan do not name this field and stay.
- **U-29** (withdrawn) It said that the test helper `wait_for` returns without a word after its limit. It is false: the helper, in `platform/src/mounts/reader.rs`, ends with an assertion, now and at HEAD.
- **U-03c** (low) More of U-03: counters moved from atomics to a mutex, or to `Mutex<Vec<()>>` counted by its length in tests, only because `fetch_add` returns a value. The adds are rare, so the cost is nothing; the code is longer. Fix: F-1, in the tests too. Two stay under a lock: `retire_spawn_failures` is checked and then lowered, which the old load and `fetch_sub` did in two steps, and `Holding` in `yandex/images.rs`, whose peak needs the number in flight right after each add: one mutex holds both, in place of two. The same shape, first missed here: `jobs/src/service.rs`, `jobs/src/control.rs`, `library/src/runner.rs`, `thumbs/src/lib.rs`, `scan/src/tests.rs`, `app/src/inbox.rs`, `app/src/mount_watch.rs`, `dbfile/src/progress.rs` and the tests of `jobs/src/pipeline.rs`.
- **U-05f** (low) More of U-05: `*entry().or_default() = v` for `insert` (`Reads` got a `Default` only for it), `retain` for `remove`, `push_str(&format!(..))`, `write_all` into a hasher for `update`, and a byte-at-a-time read of a file head. Fix: F-2, and remove the `Default` of `Reads`. Text is built through one small writer type in `pg-model` whose line method returns nothing, since writing to a `String` cannot fail; the log's reports, its console and `dbfile/src/holder.rs` use it. A hasher type in `pg-model` with `feed` and `finish`, which returns the `FileHash`; `analysis/src/analyze.rs` uses it too. F-7 for the file head.
- **U-30** (low) Functions made in pairs only so that one form returns nothing: `check_reserve` and `reserve`, `check_decoded_size` and `decoded_size`, `run` and `run_timed`. In the inbox, `push` and `queue`, and `submit` and `queue_write`, have the same body twice. Fix: keep `check_reserve`, `check_decoded_size` and `check_record_len`, which are real checks that some callers need without the value, and `known`/`wait_known`, where a caller reads the table later. In the inbox, `push` is built on `queue`. One private `write` journals a user's write and queues it, and hands its sequence number to a closure, since the number exists only under the work's lock: `submit` keeps it, `mark_read` and `retry` do not. `queue_write` and `Work::queue_mutation`, a third pair, go. In `bench/benches/ir/linux.rs`, `or_stop_unit` is built on `or_stop`, with one expectation in place of two. In `catalog/src/pair.rs`, `found_in` asserts its value instead of logging it. `run` and `run_timed` go with U-24.
- **U-31** (low) Whether a walk set its indexes aside, or continued an earlier set-aside, was recorded on the INFO span `scan.defer`, and is now in `debug!` events, which the default log (floor INFO) drops. No regression: the file layer dropped the two fields at HEAD (U-47), so the default log never had them. Fix: both are fields of `scan.defer`, set at each way out, once the file layer keeps them (F-8). They cannot be given when the span is made, as they are known only later.
- **U-32** (low) `volume_id` now ends in `ON CONFLICT(serial) DO UPDATE SET serial = excluded.serial RETURNING id`, so every call rewrites an existing volume. It runs for each folder a walk enters (`enter`, `name_directory`, `directory_of`). Measured on a scratch database, one call per transaction: 4,120 bytes of write-ahead log per transaction, against 0 for the old form. Fix: look the row up, then `INSERT .. RETURNING`, as `directory_of` and `Volumes::id` do. `Volumes::id` holds the same two statements, so it calls this one and keeps only its map of ids.
- **U-33** (low) `flush_staged` runs `FLUSH_LINKS` through `execute_batch`, so the statement is parsed again for each scan batch (it was `prepare_cached`), and its row count is dropped. `DELETE FROM temp.scan_new` in the same function has the same fault. Fix: both are cached statements. F-4 checks the links inserted, the links marked (in place of its `debug!` line) and the stage's rows cleared against the staged rows, the files inserted against the staged new files, and the files marked against their ids. The row-by-row form the tests compare with checks its links too.
- **U-34** (low) The two atomic sums became one `Mutex<Totals>` only because `fetch_add` returns a value (its comment says so): the same workaround as U-03. Fix: F-1 shares: a `SeenCount` holds a share of each sum, which moves through `&self`, as the catalog hands it out. The copy of what it added and the hand-written `Drop` go.
- **U-35** (low) `execute_batch` in place of `execute` hides the row count where exactly one row must change: `meta.run` in `begin_run`, `counts` in `reset`, `vacuum_owed` in `bring_to`, `thumb_epoch` in `begin_marks`. A missing row passes silently, while the statements beside them use `expect_one`. In tests, many updates and deletes became `execute_batch` too, while others assert the count. Also `failure_retries` and the `next_seq!()` uses in `ledger/failure.rs`, `lifecycle.rs` and `upgrade.rs`. Fix: every single `INSERT`, `UPDATE` or `DELETE` is F-4 where the count is known, tests included, or F-5, as for whole-table clears. `execute_batch` stays for scripts and for everything else (DDL, `PRAGMA`, `VACUUM`, `BEGIN`), whose count is a stale one. The doc of `begin_run`, which says an old catalog advances nothing there, is corrected.
- **U-36** (low) Four overlapping row-count checks (`one_row`, `at_most_one_row`, `changed_rows`, `expect_one`), and sixteen hand-written copies of `if n != 1 { return Err(StatementChangedRows(n)) }` beside them. Also: `at_most_one_row` on a one-row `INSERT OR IGNORE` can never fail, so it checks nothing; four files have two separate `use crate::error` lines. `thumbcache` has a `one_row` of its own, and the bench probes a `one` (U-21). Fix: the one check of F-4 in place of all of them, whose error names the row (a bare `StatementChangedRows(n)` does not say which), and one `use` line. The one-row `INSERT OR IGNORE` becomes `ON CONFLICT(<key>) DO NOTHING` with F-5, since `OR IGNORE` also hides a NULL or a failed CHECK. In `rebuild.rs`, an insert that ignores a conflict and then expects one row becomes a plain `INSERT`.
- **U-37** (low) The passive-checkpoint counter stays an `AtomicU64` but is stepped by a load and a store. The catalog is not `Sync`, so the right type is `Cell<u64>`, as `indexes_built` beside it is. The ledger test counter has the same load and store. Fix: `Cell<u64>` in the catalog, F-1 for the test counter, whose test compares two readings instead of setting it back.
- **U-38** (low) One span with fields became several events (`hold_wal_under_ceiling`, the `scan.index` and `pass.rebind` counts), each repeating `ceiling` or the tier. `catalog.wal_ceiling.pause` is emitted even when nothing paused, and the tier event reports zeros for counts that do not apply to that tier. The `passive_*` and `restart_*` events also repeat what the `catalog.checkpoint` records already say. Fix: one closing record for each step, its span's end (F-8). `catalog.wal_ceiling` has three fields set later: the log's bytes afterwards, `paused`, and where it stopped. There is no pause event, and the `passive_*` and `restart_*` values are not brought back: the tests read them from the `catalog.checkpoint` records. `scan.index` sets `stopped`, and its `ms` goes, as the end record has the time. Each tier of `pass.rebind` sets only its own counts.
- **U-39** (low) About a hundred new `debug!` lines in the catalog exist mostly to use a row count, some of them once per file or folder. Seventeen in the writers tests only log a value a test should assert or say it ignores. Same class as U-05. It is not only the catalog: `thumbcache` (U-23), `writeback` (`writeback.retry`, `.checkpoint`, `.released_parked`), `coord.bind` in `library`, `point` in `rebuild.rs`, and the desktop shell (`key_pressed`, `select_file`) have such lines too. Fix: no new line for a row count. A known count is F-4, any count is F-5 with no line, and a count that matters to the caller is returned. In tests and fixtures the line becomes an assertion or F-5 (F-6). A new line stays only for something that happened, logged only when it did. "No other record says it" is no reason to keep one: that is true of nearly all of them.
- **U-40** (low) Code shaped by the lint: `extend([x])` for `insert(x)`, `.map(|_| ())`, `drop(held.remove(at))`, `*entry(..).or_default() = v`, an invented `SQLITE_INTERNAL` error for a set insert that cannot repeat, and `if !hand_on(..) { return Ok(()) } Ok(())` in the grid and the pool. Same class as U-05. Fix: F-2 for the maps and sets, F-5 for the mapped row counts, and `put_new` (F-3) for the abandoned ticket and for `Hand::keep` ("a piece was read twice"), both unique by construction. `hand_on` returns nothing: neither production caller uses its answer, and the test that does can ask its own list. `drop(held.remove(at))` is on a `Vec` and stays.
- **U-41** (low) Tests assert `x.is_ok()` where they had `unwrap()`, so a failure no longer shows the error. It is not only the catalog: `platform/src/mounts/reader.rs` has about twenty, and `app/src/yandex/images.rs` and `jobs/src/pipeline.rs` have a few. Fix: F-6.
- **U-42** (low) `.record(..).items(..)` chains exist only to use the returned span, and are the last `span.record` calls left, so there are two styles. `prune_log` emits `items(0)` and later `items(pruned)`. Their fields (`spilled`, `owed`, `pages`) never reached the run file, as the file layer drops them (U-47). Fix: each field is set by its own F-8 call, not by a chain, once the file layer keeps it. `prune_log` drops both `items(0)`, since the count starts at 0 and each page is counted as it goes.
- **U-43** (low) `replace` joins eight deletes and updates into one sum of `?` calls to feed a debug line. Fix: one statement per line, each F-4 or F-5, and no sum.
- **U-44** (low) Stale or wrong text: the hold watch still says it times transactions, though it now counts SQL work; `failures` in the rehearsal carries the doc comment of the removed `check` above its own; the new warning about expired scan leases also counts an expired lease of the upgrade, which is not a walk. That warning is also logged before the commit: when the scan is then refused, the delete is undone, so the log says "removed" when nothing was, and says it again at each try. Fix: correct the two comments. The delete returns the kinds it removed, and the warning comes after the commit and names a walk's leases and the upgrade's apart.
- **U-45** (low) `kept_copies` compares extensions without case only to satisfy the lint; the app writes those names itself, so an exact match is right. The check for `qml` files in `desktop/src/lib.rs` has the same shape, on the names of our own source files. So have `library/tests/writeback.rs` (jpg) and `volume/examples/measure.rs` (bin). Fix: compare `Path::extension` exactly in all four. `video/build.rs` (dll) stays without case, as another tool names those files. The rule for this lint in `CLIPPY_LEDGER.md` says to compare without case, and is corrected.
- **U-46** (low) Not introduced by this diff: a changed busy timeout is put back to `BUSY_TIMEOUT`, not to the value the connection had. Two more settings have the same fault: `Durable` in `transaction.rs` puts `synchronous` back to a fixed `NORMAL`, and the index builds in `deferred_ddl.rs` do not put `threads` back after a panic. Fix: one guard for all three that reads the value the connection had, sets the new one, and restores the old one on every way out, a panic included; a failed restore is logged. The checkpoint's wait is the shorter of its own and the connection's, so a connection set to wait less is not made to wait longer.
- **U-47** (low) About 100 fields in 16 files that were recorded on a span are now separate events. The cause is the lint again: `Span::record` returns the span. An earlier version of this entry said that the end records lost these values. That was false: the file layer drops every field recorded after a span begins, except the counters, now and at HEAD, so the run file never had them, and the events added them. Only the tests' capture keeps them, which hid it. What is wrong is the form: the result of a step is an event beside its end record, some are `debug!` under an INFO span and so not in the default log (`mounts.read`, `scan.root`'s `scan_id`, U-31), and `read_failed` of `mounts.read` has no event at all. `Counts` went the same way: each counter is an event with a target of its own (`COUNT_TARGET`), which the file layer, the console filter and the tests' capture must each treat as a special case. U-28, U-31, U-38 and U-42 are parts of this. Fix: F-8, the file layer first. Going back to `Span::record` without it would delete these values from the log. Then the fields are set on their spans, `read_failed` included, `Counts` sets fields, and `COUNT_TARGET` goes with its special cases and their tests. An event stays for something that happens at a moment of its own, and for a value needed before its span closes.
- **U-48** (low) `LONGEST_HELD_MS` (`desktop-core/src/pump.rs`) and `WORST_LAG_MS` (`desktop-shared/src/trace.rs`) went from `fetch_max` to a load and a store. Their comments say the effect is the same, since one thread writes, and that is right: a time not stored belongs to the period being taken, whose peak covers it. The walk's `progress` also adds by a load and a store, with one writer. All three are right only as long as their comments hold. Fix: the F-1 peak, whose take is the `swap`, and the F-1 counter for `progress`. The mount reader's `epoch` is U-53. `generation` in `platform/src/mounts.rs` stays as it is: it is stored under the write lock with an ordering its readers rely on.
- **U-49** (low) The log reader has two new ways to fail: `seek_to` refuses a seek that lands elsewhere, which a file's seek does not do, and `read_measured` refuses a file that became shorter while it was read, where the reader used to return what was there. Both only use a returned count. `platform/src/readers.rs` has the same two shapes, and `container/src/lib.rs` and `read_bench/counted.rs` the seek check. Fix: remove both; the range read of F-7 seeks and returns the bytes that were read. The checks in `platform/src/file.rs` that compare `read_to_end`'s count with the length of its buffer are always true: F-7 too.
- **U-50** (low) `release_lease` in the catalog looks for the walk's lease and then expects its delete to change one row. The two are not in one transaction, so another connection can remove the lease in between (a folder removed, an expired lease cleared), and giving it back then fails. The check came with the lint; at HEAD the count was ignored. Fix: keep the look, which saves a write when the lease is gone, and make the delete F-5.
- **U-51** (low) Not introduced by this diff: `Pool::deliver` knows a worker's listing by its folder's key alone. If the folder is discarded while it is listed, offered again and taken by a second worker, the first worker's late listing is kept as the second's, and the walk gets the older one. Fix: `deliver` also takes the claim's progress counter, which each claim makes anew, and accepts the listing only when it is the one the taken folder holds (`Arc::ptr_eq`).
- **U-52** (low) Not introduced by this diff: `ScanWriter::enter` names the directory of each new folder twice, once inside the `match` and once after it. Fix: remove the inner call.
- **U-53** (low) Not introduced by this diff: the mount reader compares its version number (`epoch`) and then writes the cache under a lock taken later, so a volume that leaves in between gets an old identity back into the cache. Fix: the number lives in the cache's lock. A read takes both together, a volume leaving raises it there, and an answer is compared and written in one step.
- **U-54** (low) Not introduced by this diff: the pipeline's queue gauges count an item after its send and take it off after its receive. A receiver that comes first takes off nothing at zero, and the gauge then reads one too high for the rest of the pass. A failed setup is taken off and never added. Fix: the shares of U-03. The gauge then also counts items waiting in a send, so it can pass the channel's size by the number of senders, which its doc says.
- **U-55** (low) The retention sweep reports a sidecar it could not delete with `post_failure`, so the watchdog says that log writes failed, which is not so. At HEAD it was ignored. Fix: the sweep returns it with its count, and `report_sweep` logs it.

## Files

### crates/analysis (5)

| File                                      | Change   | +  | -  | Status  | Findings |
|-------------------------------------------|----------|----|----|---------|----------|
| `crates/analysis/examples/stage_times.rs` | modified | 15 | 5  | reviewed |          |
| `crates/analysis/src/analyze.rs`          | modified | 2  | 1  | reviewed | U-05f    |
| `crates/analysis/src/borders/side.rs`     | modified | 2  | 1  | reviewed |          |
| `crates/analysis/src/borders/stats.rs`    | modified | 2  | 1  | reviewed |          |
| `crates/analysis/src/lib.rs`              | modified | 31 | 21 | reviewed | U-03c    |

### crates/app (15)

| File                              | Change   | +   | -   | Status  | Findings |
|-----------------------------------|----------|-----|-----|---------|----------|
| `crates/app/src/app.rs`           | modified | 41  | 17  | reviewed | U-05c    |
| `crates/app/src/catalogs.rs`      | modified | 1   | 1   | reviewed |          |
| `crates/app/src/images.rs`        | modified | 19  | 8   | reviewed | U-05     |
| `crates/app/src/inbox.rs`         | modified | 132 | 88  | reviewed | U-03c, U-05c, U-14c, U-30, U-47 |
| `crates/app/src/inbox/journal.rs` | modified | 3   | 3   | reviewed |          |
| `crates/app/src/library.rs`       | modified | 58  | 36  | reviewed | U-09, U-47 |
| `crates/app/src/mount_watch.rs`   | modified | 178 | 114 | reviewed | U-03c, U-05c, U-47 |
| `crates/app/src/point.rs`         | modified | 18  | 13  | reviewed | U-05c    |
| `crates/app/src/reader.rs`        | modified | 34  | 19  | reviewed | U-05c    |
| `crates/app/src/store.rs`         | modified | 4   | 3   | reviewed |          |
| `crates/app/src/yandex.rs`        | modified | 37  | 19  | reviewed | U-10, U-20, U-27 |
| `crates/app/src/yandex/images.rs` | modified | 142 | 89  | reviewed | U-03c, U-05c, U-41 |
| `crates/app/src/yandex/replay.rs` | modified | 7   | 8   | reviewed | U-05c    |
| `crates/app/src/yandex/save.rs`   | modified | 4   | 4   | reviewed |          |
| `crates/app/tests/session_wal.rs` | modified | 1   | 1   | reviewed |          |

### crates/bench (17)

| File                                              | Change   | +  | -  | Status  | Findings |
|---------------------------------------------------|----------|----|----|---------|----------|
| `crates/bench/benches/ir/catalog.rs`              | modified | 14 | 11 | reviewed |          |
| `crates/bench/benches/ir/linux.rs`                | modified | 9  | 0  | reviewed | U-30     |
| `crates/bench/examples/catalog_order_probe.rs`    | modified | 7  | 2  | reviewed |          |
| `crates/bench/examples/first_import_probe.rs`     | modified | 39 | 15 | reviewed | U-20     |
| `crates/bench/examples/jpeg_read_bench.rs`        | modified | 34 | 15 | reviewed | U-22     |
| `crates/bench/examples/list_read_probe/chunks.rs` | modified | 12 | 9  | reviewed |          |
| `crates/bench/examples/list_read_probe/full.rs`   | modified | 48 | 24 | reviewed | U-21     |
| `crates/bench/examples/list_read_probe/list.rs`   | modified | 72 | 21 | reviewed | U-20     |
| `crates/bench/examples/list_read_probe/paging.rs` | modified | 46 | 27 | reviewed |          |
| `crates/bench/examples/list_read_probe/sorts.rs`  | modified | 82 | 39 | reviewed | U-21     |
| `crates/bench/examples/list_sort_probe.rs`        | modified | 13 | 9  | reviewed | U-20     |
| `crates/bench/examples/name_order_probe.rs`       | modified | 6  | 2  | reviewed |          |
| `crates/bench/examples/order_read_bench.rs`       | modified | 20 | 29 | reviewed |          |
| `crates/bench/examples/png_read_bench.rs`         | modified | 41 | 21 | reviewed | U-22     |
| `crates/bench/examples/read_bench/counted.rs`     | modified | 35 | 20 | reviewed | U-49     |
| `crates/bench/examples/read_bench/report.rs`      | modified | 7  | 10 | reviewed |          |
| `crates/bench/examples/read_bench/run.rs`         | modified | 29 | 15 | reviewed |          |

### crates/borders (1)

| File                        | Change   | +  | -  | Status  | Findings |
|-----------------------------|----------|----|----|---------|----------|
| `crates/borders/src/lib.rs` | modified | 21 | 14 | reviewed | U-28, U-47 |

### crates/catalog (59)

| File                                            | Change   | +   | -   | Status  | Findings |
|-------------------------------------------------|----------|-----|-----|---------|----------|
| `crates/catalog/examples/memstat_cost.rs`       | modified | 36  | 23  | reviewed |          |
| `crates/catalog/examples/name_index_probe.rs`   | modified | 27  | 16  | reviewed |          |
| `crates/catalog/examples/pairs_load_probe.rs`   | modified | 48  | 27  | reviewed |          |
| `crates/catalog/examples/pairs_write_probe.rs`  | modified | 52  | 29  | reviewed |          |
| `crates/catalog/examples/stmt_journal_probe.rs` | modified | 18  | 9   | reviewed |          |
| `crates/catalog/src/batch.rs`                   | modified | 63  | 47  | reviewed | U-38, U-46, U-47 |
| `crates/catalog/src/borders.rs`                 | modified | 34  | 16  | reviewed | U-36, U-39 |
| `crates/catalog/src/browse/read/grid.rs`        | modified | 3   | 1   | reviewed | U-40     |
| `crates/catalog/src/browse/read/pool.rs`        | modified | 58  | 14  | reviewed | U-40     |
| `crates/catalog/src/browse/read/sorted.rs`      | modified | 4   | 1   | reviewed |          |
| `crates/catalog/src/browse/read/tests.rs`       | modified | 52  | 43  | reviewed |          |
| `crates/catalog/src/browse/views.rs`            | modified | 11  | 4   | reviewed | U-36, U-39 |
| `crates/catalog/src/cache.rs`                   | modified | 9   | 2   | reviewed | U-05     |
| `crates/catalog/src/classify.rs`                | modified | 16  | 10  | reviewed |          |
| `crates/catalog/src/core.rs`                    | modified | 74  | 48  | reviewed | U-37, U-40 |
| `crates/catalog/src/counts.rs`                  | modified | 31  | 26  | reviewed | U-35     |
| `crates/catalog/src/cursors.rs`                 | modified | 50  | 26  | reviewed | U-42     |
| `crates/catalog/src/deferred.rs`                | modified | 20  | 24  | reviewed | U-31, U-41, U-47 |
| `crates/catalog/src/deferred_ddl.rs`            | modified | 11  | 11  | reviewed | U-38, U-46, U-47 |
| `crates/catalog/src/drives.rs`                  | modified | 1   | 1   | reviewed |          |
| `crates/catalog/src/error.rs`                   | modified | 33  | 0   | reviewed | U-36     |
| `crates/catalog/src/fixture.rs`                 | modified | 52  | 29  | reviewed |          |
| `crates/catalog/src/fixture/plan.rs`            | modified | 19  | 16  | reviewed | U-40     |
| `crates/catalog/src/fixture/raw.rs`             | modified | 107 | 65  | reviewed |          |
| `crates/catalog/src/fixture/state.rs`           | modified | 108 | 55  | reviewed | U-36     |
| `crates/catalog/src/inbox.rs`                   | modified | 78  | 66  | reviewed | U-36     |
| `crates/catalog/src/keyset.rs`                  | modified | 1   | 1   | reviewed |          |
| `crates/catalog/src/ledger.rs`                  | modified | 73  | 49  | reviewed | U-35, U-37 |
| `crates/catalog/src/ledger/failure.rs`          | modified | 4   | 2   | reviewed |          |
| `crates/catalog/src/lib.rs`                     | modified | 1   | 1   | reviewed |          |
| `crates/catalog/src/lifecycle.rs`               | modified | 126 | 87  | reviewed | U-35, U-39, U-41, U-42 |
| `crates/catalog/src/listing.rs`                 | modified | 3   | 2   | reviewed | U-40     |
| `crates/catalog/src/lookup.rs`                  | modified | 13  | 10  | reviewed |          |
| `crates/catalog/src/missing_writes.rs`          | modified | 12  | 9   | reviewed | U-40     |
| `crates/catalog/src/open.rs`                    | modified | 2   | 1   | reviewed |          |
| `crates/catalog/src/pair.rs`                    | modified | 249 | 182 | reviewed | U-35, U-36, U-38, U-39, U-40, U-43, U-47 |
| `crates/catalog/src/progress.rs`                | modified | 16  | 11  | reviewed |          |
| `crates/catalog/src/queue.rs`                   | modified | 141 | 64  | reviewed | U-36, U-39 |
| `crates/catalog/src/queue/park.rs`              | modified | 53  | 15  | reviewed | U-36, U-39 |
| `crates/catalog/src/queue/park/tests.rs`        | modified | 64  | 47  | reviewed |          |
| `crates/catalog/src/rebuild.rs`                 | modified | 188 | 153 | reviewed | U-39, U-45 |
| `crates/catalog/src/rebuild/folders.rs`         | modified | 6   | 8   | reviewed |          |
| `crates/catalog/src/rebuild/locate.rs`          | modified | 3   | 4   | reviewed | U-40     |
| `crates/catalog/src/removal.rs`                 | modified | 102 | 58  | reviewed | U-36, U-39, U-41 |
| `crates/catalog/src/root_sets.rs`               | modified | 58  | 44  | reviewed | U-36     |
| `crates/catalog/src/roots.rs`                   | modified | 123 | 62  | reviewed | U-36, U-44 |
| `crates/catalog/src/scan_lease.rs`              | modified | 3   | 2   | reviewed | U-50     |
| `crates/catalog/src/schema.rs`                  | modified | 181 | 103 | reviewed | U-35     |
| `crates/catalog/src/seen_count.rs`              | modified | 22  | 10  | reviewed | U-34     |
| `crates/catalog/src/subtree.rs`                 | modified | 10  | 4   | reviewed |          |
| `crates/catalog/src/test_support.rs`            | modified | 16  | 6   | reviewed |          |
| `crates/catalog/src/transaction.rs`             | modified | 124 | 42  | reviewed | U-40, U-44, U-46 |
| `crates/catalog/src/tree.rs`                    | modified | 67  | 42  | reviewed | U-39     |
| `crates/catalog/src/types.rs`                   | modified | 11  | 3   | reviewed | U-32     |
| `crates/catalog/src/upgrade.rs`                 | modified | 63  | 47  | reviewed | U-35     |
| `crates/catalog/src/work.rs`                    | modified | 2   | 0   | reviewed |          |
| `crates/catalog/src/writers.rs`                 | modified | 308 | 170 | reviewed | U-14c, U-32, U-33, U-36, U-39, U-40, U-52 |
| `crates/catalog/tests/other_process.rs`         | modified | 1   | 2   | reviewed |          |
| `crates/catalog/tests/rehearsal.rs`             | modified | 67  | 46  | reviewed | U-44, U-45 |

### crates/client (21)

| File                                        | Change   | +  | -  | Status  | Findings |
|---------------------------------------------|----------|----|----|---------|----------|
| `crates/client/src/chunks.rs`               | modified | 6  | 3  | reviewed | U-05e    |
| `crates/client/src/controller.rs`           | modified | 25 | 19 | reviewed |          |
| `crates/client/src/controller/size.rs`      | modified | 5  | 5  | reviewed |          |
| `crates/client/src/fixtures.rs`             | modified | 18 | 4  | reviewed |          |
| `crates/client/src/grid.rs`                 | modified | 60 | 51 | reviewed | U-19, U-05e |
| `crates/client/src/layout.rs`               | modified | 4  | 0  | reviewed |          |
| `crates/client/src/picks.rs`                | modified | 2  | 1  | reviewed |          |
| `crates/client/src/refresh.rs`              | modified | 25 | 16 | reviewed |          |
| `crates/client/src/results.rs`              | modified | 2  | 1  | reviewed |          |
| `crates/client/src/shown.rs`                | modified | 65 | 38 | reviewed | U-19, U-05e |
| `crates/client/src/stream.rs`               | modified | 1  | 1  | reviewed | U-05e    |
| `crates/client/src/tree.rs`                 | modified | 6  | 4  | reviewed |          |
| `crates/client/src/viewport.rs`             | modified | 5  | 5  | reviewed |          |
| `crates/client/tests/controller/listing.rs` | modified | 11 | 10 | reviewed |          |
| `crates/client/tests/controller/panels.rs`  | modified | 32 | 32 | reviewed |          |
| `crates/client/tests/controller/parts.rs`   | modified | 23 | 19 | reviewed |          |
| `crates/client/tests/controller_laws.rs`    | modified | 32 | 26 | reviewed |          |
| `crates/client/tests/grid_laws.rs`          | modified | 2  | 2  | reviewed |          |
| `crates/client/tests/image_laws.rs`         | modified | 9  | 4  | reviewed |          |
| `crates/client/tests/laws.rs`               | modified | 1  | 1  | reviewed |          |
| `crates/client/tests/replay.rs`             | modified | 6  | 9  | reviewed |          |

### crates/codec (10)

| File                                              | Change   | +  | - | Status  | Findings |
|---------------------------------------------------|----------|----|---|---------|----------|
| `crates/codec/examples/jpeg_hash_decode_bench.rs` | modified | 10 | 5 | reviewed |          |
| `crates/codec/src/codecs.rs`                      | modified | 4  | 2 | reviewed |          |
| `crates/codec/src/codecs/jpeg.rs`                 | modified | 2  | 2 | reviewed |          |
| `crates/codec/src/codecs/limits.rs`               | modified | 18 | 3 | reviewed | U-30     |
| `crates/codec/src/codecs/png.rs`                  | modified | 10 | 3 | reviewed | U-14c    |
| `crates/codec/src/codecs/webp.rs`                 | modified | 2  | 2 | reviewed |          |
| `crates/codec/src/decode.rs`                      | modified | 9  | 3 | reviewed |          |
| `crates/codec/src/encode.rs`                      | modified | 1  | 1 | reviewed |          |
| `crates/codec/src/rewrite/gif.rs`                 | modified | 2  | 2 | reviewed |          |
| `crates/codec/src/rewrite/png.rs`                 | modified | 3  | 3 | reviewed |          |

### crates/container (1)

| File                          | Change   | + | - | Status  | Findings |
|-------------------------------|----------|---|---|---------|----------|
| `crates/container/src/lib.rs` | modified | 9 | 5 | reviewed | U-49     |

### crates/crop (1)

| File                     | Change   | + | - | Status  | Findings |
|--------------------------|----------|---|---|---------|----------|
| `crates/crop/src/lib.rs` | modified | 5 | 3 | reviewed | U-05     |

### crates/dbfile (13)

| File                                      | Change   | +  | -  | Status  | Findings |
|-------------------------------------------|----------|----|----|---------|----------|
| `crates/dbfile/src/cache.rs`              | modified | 2  | 1  | reviewed |          |
| `crates/dbfile/src/config.rs`             | modified | 81 | 11 | reviewed | U-17     |
| `crates/dbfile/src/holder.rs`             | modified | 9  | 7  | reviewed | U-05f    |
| `crates/dbfile/src/judge.rs`              | modified | 2  | 1  | reviewed |          |
| `crates/dbfile/src/lib.rs`                | modified | 3  | 3  | reviewed |          |
| `crates/dbfile/src/profile.rs`            | modified | 32 | 15 | reviewed | U-05     |
| `crates/dbfile/src/progress.rs`           | modified | 16 | 22 | reviewed | U-15, U-03c |
| `crates/dbfile/src/remove.rs`             | modified | 7  | 6  | reviewed |          |
| `crates/dbfile/src/schema.rs`             | modified | 15 | 20 | reviewed | U-05f    |
| `crates/dbfile/src/wal.rs`                | modified | 2  | 2  | reviewed |          |
| `crates/dbfile/src/write_tag.rs`          | modified | 14 | 6  | reviewed |          |
| `crates/dbfile/tests/configure_sqlite.rs` | modified | 13 | 4  | reviewed |          |
| `crates/dbfile/tests/live.rs`             | modified | 0  | 1  | reviewed |          |

### crates/dedup (1)

| File                       | Change   | +  | -  | Status  | Findings |
|----------------------------|----------|----|----|---------|----------|
| `crates/dedup/src/join.rs` | modified | 44 | 22 | reviewed |          |

### crates/desktop (7)

| File                                         | Change   | +  | -  | Status  | Findings |
|----------------------------------------------|----------|----|----|---------|----------|
| `crates/desktop/Cargo.toml`                  | modified | 2  | 0  | reviewed |          |
| `crates/desktop/build.rs`                    | modified | 1  | 1  | reviewed |          |
| `crates/desktop/src/bridges/shell_bridge.rs` | modified | 4  | 0  | reviewed |          |
| `crates/desktop/src/lib.rs`                  | modified | 12 | 4  | reviewed | U-26, U-45 |
| `crates/desktop/src/log_run.rs`              | modified | 12 | 6  | reviewed |          |
| `crates/desktop/src/shell.rs`                | modified | 55 | 26 | reviewed | U-27     |
| `crates/desktop/src/startup.rs`              | modified | 3  | 1  | reviewed |          |

### crates/desktop-core (6)

| File                                      | Change   | +  | -  | Status  | Findings |
|-------------------------------------------|----------|----|----|---------|----------|
| `crates/desktop-core/src/list_diff.rs`    | modified | 5  | 3  | reviewed |          |
| `crates/desktop-core/src/log_place.rs`    | modified | 4  | 2  | reviewed |          |
| `crates/desktop-core/src/mount_events.rs` | modified | 28 | 15 | reviewed | U-05     |
| `crates/desktop-core/src/opening.rs`      | modified | 8  | 6  | reviewed |          |
| `crates/desktop-core/src/pump.rs`         | modified | 13 | 5  | reviewed | U-48     |
| `crates/desktop-core/src/worker.rs`       | modified | 5  | 2  | reviewed |          |

### crates/desktop-gallery (9)

| File                                                  | Change   | + | - | Status  | Findings |
|-------------------------------------------------------|----------|---|---|---------|----------|
| `crates/desktop-gallery/Cargo.toml`                   | modified | 2 | 0 | reviewed |          |
| `crates/desktop-gallery/build.rs`                     | modified | 1 | 1 | reviewed |          |
| `crates/desktop-gallery/src/bridges/gallery_state.rs` | modified | 8 | 4 | reviewed |          |
| `crates/desktop-gallery/src/gallery/edits.rs`         | modified | 4 | 2 | reviewed |          |
| `crates/desktop-gallery/src/gallery/incoming.rs`      | modified | 2 | 1 | reviewed |          |
| `crates/desktop-gallery/src/gallery/items.rs`         | modified | 1 | 1 | reviewed |          |
| `crates/desktop-gallery/src/gallery/parts.rs`         | modified | 1 | 1 | reviewed | U-05     |
| `crates/desktop-gallery/src/gallery/workers.rs`       | modified | 5 | 2 | reviewed |          |
| `crates/desktop-gallery/src/lib.rs`                   | modified | 4 | 0 | reviewed | U-26     |

### crates/desktop-library (8)

| File                                                    | Change   | +  | -  | Status  | Findings |
|---------------------------------------------------------|----------|----|----|---------|----------|
| `crates/desktop-library/Cargo.toml`                     | modified | 2  | 0  | reviewed |          |
| `crates/desktop-library/build.rs`                       | modified | 1  | 1  | reviewed |          |
| `crates/desktop-library/src/bridges/log_model_state.rs` | modified | 4  | 2  | reviewed |          |
| `crates/desktop-library/src/folders.rs`                 | modified | 2  | 4  | reviewed | U-05f    |
| `crates/desktop-library/src/lane_model.rs`              | modified | 1  | 1  | reviewed |          |
| `crates/desktop-library/src/library.rs`                 | modified | 19 | 12 | reviewed |          |
| `crates/desktop-library/src/log_model.rs`               | modified | 8  | 2  | reviewed |          |
| `crates/desktop-library/src/notices.rs`                 | modified | 10 | 6  | reviewed | U-05f    |

### crates/desktop-media (3)

| File                                     | Change   | + | - | Status  | Findings |
|------------------------------------------|----------|---|---|---------|----------|
| `crates/desktop-media/src/animation.rs`  | modified | 2 | 2 | reviewed |          |
| `crates/desktop-media/src/frame_sink.rs` | modified | 5 | 1 | reviewed |          |
| `crates/desktop-media/src/gpu_device.rs` | modified | 5 | 1 | reviewed |          |

### crates/desktop-search (5)

| File                                                    | Change   | + | - | Status  | Findings |
|---------------------------------------------------------|----------|---|---|---------|----------|
| `crates/desktop-search/Cargo.toml`                      | modified | 2 | 0 | reviewed |          |
| `crates/desktop-search/build.rs`                        | modified | 1 | 1 | reviewed |          |
| `crates/desktop-search/src/bridges/providers_bridge.rs` | modified | 4 | 0 | reviewed | U-26     |
| `crates/desktop-search/src/lib.rs`                      | modified | 4 | 0 | reviewed | U-26     |
| `crates/desktop-search/src/yandex.rs`                   | modified | 9 | 4 | reviewed | U-05     |

### crates/desktop-shared (8)

| File                                      | Change   | +  | -  | Status  | Findings |
|-------------------------------------------|----------|----|----|---------|----------|
| `crates/desktop-shared/Cargo.toml`        | modified | 2  | 0  | reviewed |          |
| `crates/desktop-shared/build.rs`          | modified | 1  | 1  | reviewed |          |
| `crates/desktop-shared/src/controller.rs` | modified | 16 | 7  | reviewed |          |
| `crates/desktop-shared/src/instance.rs`   | modified | 2  | 2  | reviewed |          |
| `crates/desktop-shared/src/screenshot.rs` | modified | 2  | 1  | reviewed | U-25     |
| `crates/desktop-shared/src/settings.rs`   | modified | 3  | 1  | reviewed | U-27     |
| `crates/desktop-shared/src/trace.rs`      | modified | 6  | 1  | reviewed | U-48     |
| `crates/desktop-shared/src/words.rs`      | modified | 12 | 11 | reviewed |          |

### crates/driver (6)

| File                                   | Change   | +  | -  | Status  | Findings |
|----------------------------------------|----------|----|----|---------|----------|
| `crates/driver/src/lib.rs`             | modified | 45 | 11 | reviewed | U-24, U-30 |
| `crates/driver/src/main.rs`            | modified | 41 | 16 | reviewed | U-24     |
| `crates/driver/tests/headless.rs`      | modified | 52 | 63 | reviewed |          |
| `crates/driver/tests/pins.rs`          | modified | 4  | 2  | reviewed |          |
| `crates/driver/tests/two_instances.rs` | modified | 16 | 3  | reviewed |          |
| `crates/driver/tests/writer_fault.rs`  | modified | 4  | 3  | reviewed |          |

### crates/edit (2)

| File                        | Change   | + | - | Status  | Findings |
|-----------------------------|----------|---|---|---------|----------|
| `crates/edit/src/lib.rs`    | modified | 6 | 1 | reviewed |          |
| `crates/edit/src/rotate.rs` | modified | 1 | 0 | reviewed |          |

### crates/exiftool (1)

| File                         | Change   | +  | -  | Status  | Findings |
|------------------------------|----------|----|----|---------|----------|
| `crates/exiftool/src/lib.rs` | modified | 22 | 19 | reviewed | U-05f    |

### crates/gallery (1)

| File                      | Change   | + | - | Status  | Findings |
|---------------------------|----------|---|---|---------|----------|
| `crates/gallery/build.rs` | modified | 2 | 2 | reviewed |          |

### crates/import (3)

| File                          | Change   | +  | -  | Status  | Findings |
|-------------------------------|----------|----|----|---------|----------|
| `crates/import/src/hashes.rs` | modified | 31 | 31 | reviewed | U-28, U-47 |
| `crates/import/src/lib.rs`    | modified | 34 | 24 | reviewed | U-47     |
| `crates/import/src/pairs.rs`  | modified | 16 | 21 | reviewed | U-47     |

### crates/jobs (7)

| File                          | Change   | +   | -   | Status  | Findings |
|-------------------------------|----------|-----|-----|---------|----------|
| `crates/jobs/src/control.rs`  | modified | 108 | 75  | reviewed | U-05, U-03c |
| `crates/jobs/src/events.rs`   | modified | 3   | 1   | reviewed | U-05     |
| `crates/jobs/src/gate.rs`     | modified | 43  | 27  | reviewed | U-03     |
| `crates/jobs/src/governor.rs` | modified | 10  | 6   | reviewed |          |
| `crates/jobs/src/pipeline.rs` | modified | 297 | 190 | reviewed | U-03, U-03c, U-04, U-41, U-54 |
| `crates/jobs/src/service.rs`  | modified | 41  | 25  | reviewed | U-03c    |
| `crates/jobs/src/tuner.rs`    | modified | 24  | 9   | reviewed | U-05     |

### crates/jobs-testkit (1)

| File                             | Change   | +  | - | Status  | Findings |
|----------------------------------|----------|----|---|---------|----------|
| `crates/jobs-testkit/src/lib.rs` | modified | 18 | 9 | reviewed |          |

### crates/library (29)

| File                                         | Change   | +   | -   | Status  | Findings |
|----------------------------------------------|----------|-----|-----|---------|----------|
| `crates/library/examples/scan_probe.rs`      | modified | 9   | 1   | reviewed |          |
| `crates/library/src/coordinator.rs`          | modified | 326 | 241 | reviewed | U-14b, U-05e, U-03c, U-39, U-47 |
| `crates/library/src/inner.rs`                | modified | 5   | 3   | reviewed |          |
| `crates/library/src/lane.rs`                 | modified | 11  | 10  | reviewed | U-47     |
| `crates/library/src/layout.rs`               | modified | 2   | 2   | reviewed |          |
| `crates/library/src/lib.rs`                  | modified | 6   | 0   | reviewed |          |
| `crates/library/src/park_tests.rs`           | modified | 168 | 155 | reviewed |          |
| `crates/library/src/passes.rs`               | modified | 3   | 3   | reviewed | U-47     |
| `crates/library/src/removals.rs`             | modified | 10  | 7   | reviewed | U-05e    |
| `crates/library/src/runner.rs`               | modified | 81  | 56  | reviewed | U-03c    |
| `crates/library/src/shared.rs`               | modified | 46  | 28  | reviewed | U-03c, U-05f |
| `crates/library/src/tally.rs`                | modified | 16  | 14  | reviewed | U-05f    |
| `crates/library/src/tuning.rs`               | modified | 17  | 12  | reviewed |          |
| `crates/library/tests/attribution.rs`        | modified | 2   | 2   | reviewed |          |
| `crates/library/tests/borders.rs`            | modified | 103 | 107 | reviewed | U-03c    |
| `crates/library/tests/changing.rs`           | modified | 30  | 29  | reviewed |          |
| `crates/library/tests/common/scanned.rs`     | modified | 6   | 2   | reviewed |          |
| `crates/library/tests/crop.rs`               | modified | 132 | 124 | reviewed |          |
| `crates/library/tests/crop_folders.rs`       | modified | 18  | 20  | reviewed |          |
| `crates/library/tests/crop_setup/library.rs` | modified | 16  | 4   | reviewed |          |
| `crates/library/tests/crop_tags.rs`          | modified | 17  | 19  | reviewed |          |
| `crates/library/tests/hashes.rs`             | modified | 27  | 33  | reviewed |          |
| `crates/library/tests/lanes.rs`              | modified | 155 | 107 | reviewed |          |
| `crates/library/tests/pairs.rs`              | modified | 181 | 169 | reviewed |          |
| `crates/library/tests/pass_coverage.rs`      | modified | 10  | 10  | reviewed |          |
| `crates/library/tests/pulse_coverage.rs`     | modified | 39  | 21  | reviewed |          |
| `crates/library/tests/stop_at_batch.rs`      | modified | 73  | 34  | reviewed |          |
| `crates/library/tests/video.rs`              | modified | 9   | 5   | reviewed |          |
| `crates/library/tests/writeback.rs`          | modified | 170 | 253 | reviewed | U-45     |

### crates/log (19)

| File                                    | Change   | +   | -  | Status  | Findings |
|-----------------------------------------|----------|-----|----|---------|----------|
| `crates/log/examples/write_cost.rs`     | modified | 13  | 11 | reviewed |          |
| `crates/log/src/pipeline/console.rs`    | modified | 26  | 10 | reviewed | U-47     |
| `crates/log/src/pipeline/driver.rs`     | modified | 99  | 37 | reviewed | U-16     |
| `crates/log/src/pipeline/file.rs`       | modified | 40  | 28 | reviewed | U-16, U-55 |
| `crates/log/src/pipeline/filter.rs`     | modified | 3   | 1  | reviewed |          |
| `crates/log/src/pipeline/install.rs`    | modified | 56  | 24 | reviewed | U-05, U-16 |
| `crates/log/src/pipeline/layer.rs`      | modified | 100 | 64 | reviewed | U-05, U-47 |
| `crates/log/src/pipeline/lifecycle.rs`  | modified | 7   | 1  | reviewed | U-16     |
| `crates/log/src/pipeline/panic.rs`      | modified | 12  | 7  | reviewed | U-05, U-16 |
| `crates/log/src/pipeline/read.rs`       | modified | 48  | 11 | reviewed | U-18, U-49 |
| `crates/log/src/pipeline/record.rs`     | modified | 38  | 32 | reviewed | U-05     |
| `crates/log/src/pipeline/reports.rs`    | modified | 34  | 37 | reviewed | U-05f    |
| `crates/log/src/pipeline/stacks.rs`     | modified | 22  | 22 | reviewed | U-05     |
| `crates/log/src/pipeline/summary.rs`    | modified | 17  | 4  | reviewed | U-05, U-05f |
| `crates/log/src/pipeline/trace.rs`      | modified | 36  | 29 | reviewed | U-05     |
| `crates/log/src/pipeline/watch.rs`      | modified | 37  | 28 | reviewed | U-05     |
| `crates/log/tests/nul_tail.rs`          | modified | 43  | 34 | reviewed |          |
| `crates/log/tests/panic_in_layer.rs`    | modified | 2   | 5  | reviewed |          |
| `crates/log/tests/restart_at_attach.rs` | modified | 26  | 24 | reviewed |          |

### crates/metadata (3)

| File                               | Change   | + | - | Status  | Findings |
|------------------------------------|----------|---|---|---------|----------|
| `crates/metadata/src/container.rs` | modified | 4 | 2 | reviewed | U-05     |
| `crates/metadata/src/lib.rs`       | modified | 2 | 1 | reviewed |          |
| `crates/metadata/src/tiff.rs`      | modified | 4 | 1 | reviewed |          |

### crates/model (10)

| File                                    | Change   | +  | -  | Status  | Findings |
|-----------------------------------------|----------|----|----|---------|----------|
| `crates/model/src/date.rs`              | modified | 2  | 1  | reviewed |          |
| `crates/model/src/notice.rs`            | modified | 1  | 1  | reviewed |          |
| `crates/model/src/num.rs`               | modified | 2  | 2  | reviewed |          |
| `crates/model/src/path.rs`              | modified | 15 | 12 | reviewed | U-05     |
| `crates/model/src/profile.rs`           | modified | 1  | 1  | reviewed |          |
| `crates/model/src/query.rs`             | modified | 5  | 6  | reviewed |          |
| `crates/model/src/size.rs`              | modified | 6  | 2  | reviewed |          |
| `crates/model/src/tree.rs`              | modified | 2  | 1  | reviewed |          |
| `crates/model/tests/path_laws.rs`       | modified | 1  | 1  | reviewed |          |
| `crates/model/tests/rules_reference.rs` | modified | 15 | 13 | reviewed |          |

### crates/platform (34)

| File                                                 | Change   | +   | -   | Status  | Findings |
|------------------------------------------------------|----------|-----|-----|---------|----------|
| `crates/platform/examples/list_probe.rs`             | modified | 40  | 17  | reviewed |          |
| `crates/platform/src/append.rs`                      | modified | 4   | 4   | reviewed |          |
| `crates/platform/src/audio.rs`                       | modified | 14  | 6   | reviewed |          |
| `crates/platform/src/dir.rs`                         | modified | 37  | 28  | reviewed | U-05     |
| `crates/platform/src/drive.rs`                       | modified | 15  | 10  | reviewed | U-05     |
| `crates/platform/src/file.rs`                        | modified | 29  | 23  | reviewed | U-05, U-49 |
| `crates/platform/src/live.rs`                        | modified | 4   | 4   | reviewed |          |
| `crates/platform/src/message.rs`                     | modified | 3   | 1   | reviewed |          |
| `crates/platform/src/mft.rs`                         | modified | 1   | 1   | reviewed |          |
| `crates/platform/src/mounts.rs`                      | modified | 28  | 11  | reviewed |          |
| `crates/platform/src/mounts/holds.rs`                | new      | 77  | 0   | reviewed |          |
| `crates/platform/src/mounts/points.rs`               | modified | 1   | 1   | reviewed |          |
| `crates/platform/src/mounts/reader.rs`               | modified | 594 | 309 | reviewed | U-06, U-05b, U-41, U-53 |
| `crates/platform/src/mounts/source/linux.rs`         | modified | 36  | 28  | reviewed |          |
| `crates/platform/src/mounts/source/types.rs`         | modified | 3   | 2   | reviewed |          |
| `crates/platform/src/mounts/source/windows.rs`       | modified | 41  | 34  | reviewed |          |
| `crates/platform/src/mounts/source/windows_watch.rs` | modified | 69  | 45  | reviewed | U-05b    |
| `crates/platform/src/mounts/threads.rs`              | modified | 5   | 1   | reviewed |          |
| `crates/platform/src/names.rs`                       | modified | 23  | 22  | reviewed |          |
| `crates/platform/src/native.rs`                      | modified | 2   | 2   | reviewed |          |
| `crates/platform/src/picker.rs`                      | modified | 13  | 11  | reviewed |          |
| `crates/platform/src/priority.rs`                    | modified | 13  | 9   | reviewed |          |
| `crates/platform/src/process.rs`                     | modified | 91  | 48  | reviewed | U-08     |
| `crates/platform/src/readers.rs`                     | modified | 14  | 3   | reviewed | U-49     |
| `crates/platform/src/sampler.rs`                     | modified | 10  | 7   | reviewed |          |
| `crates/platform/src/sampler/debug_id.rs`            | modified | 12  | 14  | reviewed | U-05b    |
| `crates/platform/src/sampler/linux.rs`               | modified | 11  | 4   | reviewed |          |
| `crates/platform/src/sampler/windows.rs`             | modified | 26  | 9   | reviewed | U-07     |
| `crates/platform/src/sqlite.rs`                      | modified | 28  | 21  | reviewed |          |
| `crates/platform/src/testing.rs`                     | modified | 138 | 25  | reviewed | U-05b    |
| `crates/platform/src/testing/held.rs`                | modified | 4   | 1   | reviewed |          |
| `crates/platform/src/testing/lock.rs`                | modified | 9   | 7   | reviewed |          |
| `crates/platform/src/testing/seam.rs`                | modified | 4   | 3   | reviewed |          |
| `crates/platform/src/testing/tests.rs`               | modified | 2   | 1   | reviewed |          |

### crates/render (1)

| File                          | Change   | + | - | Status  | Findings |
|-------------------------------|----------|---|---|---------|----------|
| `crates/render/src/player.rs` | modified | 2 | 2 | reviewed |          |

### crates/scan (11)

| File                           | Change   | +   | -  | Status  | Findings |
|--------------------------------|----------|-----|----|---------|----------|
| `crates/scan/src/fake.rs`      | modified | 10  | 12 | reviewed | U-03b, U-05d |
| `crates/scan/src/frames.rs`    | modified | 36  | 36 | reviewed | U-11     |
| `crates/scan/src/gauge.rs`     | new      | 127 | 0  | reviewed | U-11     |
| `crates/scan/src/lib.rs`       | modified | 1   | 0  | reviewed |          |
| `crates/scan/src/order.rs`     | modified | 5   | 1  | reviewed |          |
| `crates/scan/src/pool.rs`      | modified | 115 | 78 | reviewed | U-11, U-14, U-51 |
| `crates/scan/src/run.rs`       | modified | 15  | 12 | reviewed | U-47     |
| `crates/scan/src/stats.rs`     | modified | 10  | 10 | reviewed | U-11     |
| `crates/scan/src/synthetic.rs` | modified | 2   | 2  | reviewed |          |
| `crates/scan/src/tests.rs`     | modified | 101 | 74 | reviewed | U-03c    |
| `crates/scan/src/walk.rs`      | modified | 114 | 61 | reviewed | U-11, U-14, U-47, U-48 |

### crates/span (12)

| File                            | Change   | +   | -  | Status  | Findings |
|---------------------------------|----------|-----|----|---------|----------|
| `crates/span/src/breakdown.rs`  | modified | 23  | 18 | reviewed | U-05d    |
| `crates/span/src/gauge.rs`      | modified | 13  | 8  | reviewed | U-05d    |
| `crates/span/src/holder.rs`     | modified | 4   | 2  | reviewed | U-05d    |
| `crates/span/src/lib.rs`        | modified | 42  | 36 | reviewed | U-47     |
| `crates/span/src/live.rs`       | modified | 31  | 24 | reviewed | U-03b    |
| `crates/span/src/names.rs`      | modified | 12  | 9  | reviewed |          |
| `crates/span/src/pulse.rs`      | modified | 35  | 18 | reviewed |          |
| `crates/span/src/sql.rs`        | modified | 17  | 22 | reviewed | U-05d    |
| `crates/span/src/tally.rs`      | modified | 105 | 78 | reviewed | U-12, U-13 |
| `crates/span/src/trace.rs`      | modified | 42  | 26 | reviewed | U-03b    |
| `crates/span/src/unit.rs`       | modified | 7   | 0  | reviewed |          |
| `crates/span/src/unit_scope.rs` | modified | 3   | 2  | reviewed |          |

### crates/spill (8)

| File                          | Change   | +  | - | Status  | Findings |
|-------------------------------|----------|----|---|---------|----------|
| `crates/spill/Cargo.toml`     | modified | 3  | 1 | reviewed |          |
| `crates/spill/src/claim.rs`   | modified | 2  | 1 | reviewed |          |
| `crates/spill/src/codec.rs`   | modified | 1  | 1 | reviewed |          |
| `crates/spill/src/extsort.rs` | modified | 6  | 6 | reviewed |          |
| `crates/spill/src/record.rs`  | modified | 15 | 5 | reviewed | U-30     |
| `crates/spill/src/reorder.rs` | modified | 1  | 1 | reviewed |          |
| `crates/spill/src/scratch.rs` | modified | 21 | 1 | reviewed |          |
| `crates/spill/src/spill.rs`   | modified | 3  | 3 | reviewed |          |

### crates/sqlite (3)

| File                            | Change   | +  | -  | Status  | Findings |
|---------------------------------|----------|----|----|---------|----------|
| `crates/sqlite/Cargo.toml`      | modified | 2  | 0  | reviewed |          |
| `crates/sqlite/src/ahead.rs`    | modified | 29 | 18 | reviewed |          |
| `crates/sqlite/src/snapshot.rs` | modified | 1  | 1  | reviewed |          |

### crates/testkit (4)

| File                            | Change   | +  | -  | Status  | Findings |
|---------------------------------|----------|----|----|---------|----------|
| `crates/testkit/Cargo.toml`     | modified | 2  | 0  | reviewed |          |
| `crates/testkit/src/capture.rs` | modified | 49 | 26 | reviewed | U-05, U-47 |
| `crates/testkit/src/inputs.rs`  | modified | 1  | 0  | reviewed |          |
| `crates/testkit/src/lib.rs`     | modified | 82 | 28 | reviewed | U-25     |

### crates/thumbcache (6)

| File                                   | Change   | +   | -  | Status  | Findings |
|----------------------------------------|----------|-----|----|---------|----------|
| `crates/thumbcache/src/error.rs`       | modified | 6   | 0  | reviewed |          |
| `crates/thumbcache/src/lib.rs`         | modified | 123 | 87 | reviewed |          |
| `crates/thumbcache/src/maintenance.rs` | modified | 22  | 26 | reviewed |          |
| `crates/thumbcache/src/reader.rs`      | modified | 11  | 4  | reviewed |          |
| `crates/thumbcache/src/schema.rs`      | modified | 26  | 15 | reviewed |          |
| `crates/thumbcache/src/writer.rs`      | modified | 87  | 42 | reviewed | U-23, U-14c, U-03c |

### crates/thumbs (2)

| File                           | Change   | +  | -  | Status  | Findings |
|--------------------------------|----------|----|----|---------|----------|
| `crates/thumbs/src/lib.rs`     | modified | 36 | 26 | reviewed | U-03c    |
| `crates/thumbs/src/pending.rs` | modified | 10 | 7  | reviewed |          |

### crates/video (3)

| File                      | Change   | +  | -  | Status  | Findings |
|---------------------------|----------|----|----|---------|----------|
| `crates/video/build.rs`   | modified | 8  | 2  | reviewed |          |
| `crates/video/src/ffi.rs` | modified | 19 | 9  | reviewed |          |
| `crates/video/src/lib.rs` | modified | 18 | 11 | reviewed |          |

### crates/volume (3)

| File                                | Change   | +  | -  | Status  | Findings |
|-------------------------------------|----------|----|----|---------|----------|
| `crates/volume/examples/measure.rs` | modified | 22 | 7  | reviewed | U-45     |
| `crates/volume/src/mutation.rs`     | modified | 28 | 28 | reviewed |          |
| `crates/volume/tests/capture.rs`    | modified | 1  | 1  | reviewed |          |

### crates/wording (1)

| File                        | Change   | + | - | Status  | Findings |
|-----------------------------|----------|---|---|---------|----------|
| `crates/wording/src/lib.rs` | modified | 4 | 4 | reviewed |          |

### crates/writeback (5)

| File                              | Change   | +  | -  | Status  | Findings |
|-----------------------------------|----------|----|----|---------|----------|
| `crates/writeback/src/file.rs`    | modified | 23 | 22 | reviewed | U-05f    |
| `crates/writeback/src/inplace.rs` | modified | 3  | 3  | reviewed |          |
| `crates/writeback/src/input.rs`   | modified | 15 | 4  | reviewed |          |
| `crates/writeback/src/lib.rs`     | modified | 35 | 13 | reviewed | U-14c    |
| `crates/writeback/src/prober.rs`  | modified | 80 | 49 | reviewed | U-14c    |

### crates/yandex (3)

| File                          | Change   | +  | -  | Status  | Findings |
|-------------------------------|----------|----|----|---------|----------|
| `crates/yandex/src/client.rs` | modified | 1  | 1  | reviewed |          |
| `crates/yandex/src/fetch.rs`  | modified | 34 | 21 | reviewed |          |
| `crates/yandex/src/gate.rs`   | modified | 39 | 20 | reviewed |          |

### root, docs and tools (6)

| File                          | Change   | +  | -  | Status  | Findings |
|-------------------------------|----------|----|----|---------|----------|
| `Cargo.lock`                  | modified | 2  | 1  | reviewed |          |
| `Cargo.toml`                  | modified | 19 | 0  | reviewed | U-02     |
| `docs/plans/CLIPPY_LEDGER.md` | modified | 24 | 16 | reviewed | U-45     |
| `tools/boundaries.py`         | modified | 2  | 0  | reviewed | U-01     |
| `tools/crate-layers.txt`      | modified | 1  | 1  | reviewed |          |
| `tools/test_boundaries.py`    | modified | 4  | 0  | reviewed | U-01     |
