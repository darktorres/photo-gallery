# Volume-offline badge (MFT plan row 1.12) with a device notification

> Record: content as of commit `c61391f6`, 2026-12-06.

This plan marks an item whose drive is not connected, or is connected but unreadable, with a badge in the grid cell and an icon in the viewer's info line. To do that the mount table becomes live: a platform device notification replaces the timers that re-check mount state today, and every consumer of the table reacts to the current table at its own wake. It is row 1.12 of `NTFS_MFT_SCAN_PLAN.md`.

The rule for every choice: the most proper design; churn across crates is acceptable; a smaller diff counts only as a concrete technical reason. Facts marked (verified) were re-checked against the code. `path:line` citations are as of the record's commit.

## Status

- **Done:** step 1, the spike (its results are in Step 1) and this record. Commit `1b1c59bf` added the Linux source's test setup:
  - `mountinfo_reads_points_past_any_number_of_optional_fields` in `crates/platform/src/mounts.rs`, a fixture for the mountinfo parser (zero, one and four optional fields, a mount point named `-`, escaped spaces, a separator-like token in the source). Today's parser reads fields 4 and 5 only, which come before the optional fields, so it passes already; the extended parser of step 3 must keep it passing.
  - The CI `linux` job sets `kernel.apparmor_restrict_unprivileged_userns=0`, and `just check-linux` runs with `CHECK_FLAGS` (`seccomp=unconfined`, `tools/linux.py`; measured in pg-dev: `unshare` succeeds with it, and the AppArmor setting makes no difference inside the container). **That CI step runs after "Tests (the whole workspace)"**, so step 7, which writes the kernel test, moves it before the test step.
- **Not started:** steps 0 and 2 to 14.
- **The gate is decided for NTFS.** On the step 1 measurements the user decided that steps 7, 12 and 13 may proceed for NTFS volumes. Other filesystems were not measured; before they are relied on, the user picks a rung of the fallback ladder (D1).
- **Open decisions (the user's):** the fallback ladder for non-NTFS volumes (D1); whether the full-read seam stays in step 6 or moves to the MFT plan (D5); `perf_check --update` or a `--budgets` file for the grid read (D10); the windowed run (D11, row 1.13). Measurements that need the user's hands or consent are listed under "Not run" in Step 1.

## The problem

A file on a volume that is mounted nowhere stays in the catalog (`missing = 0`; the detached-VHD test proves it, and an offline scan writes nothing and marks nothing missing). It stays in the grid with its cached thumbnail, and nothing says it is offline:

1. No state reaches QML. The app finds an unmounted volume only at path time (`app/src/catalogs.rs` `path_of`).
2. Nothing refreshes the mount table when a drive comes or goes. `Mounts::system()` (`platform/src/mounts.rs:199-207`) reads it once, in a `OnceLock` initializer on the main thread, before logging is attached (`desktop/src/lib.rs:193` against `:199`). The only production refresh is in `LibraryService::add_folder` (`app/src/library.rs:538-539`). Of the 20 `Mounts::system()` sites, three are in non-test code: `config.rs:47`, the `Option` fallback at `catalog/src/rebuild.rs:1286`, and `Runner::start` (`runner.rs:114`, whose only callers are tests); the rest are an example and tests (D14).

A table that changes at run time has consequences outside the grid: steps 5, 6, 12 and 13 deal with them.

## Scope decided with the user

- No dimming; offline cells stay browsable.
- A platform event source (D1); the cloud-with-slash icon (D2); an icon part in the viewer's info line (D3).
- Event-driven: no polling, no settle timers, no needless disk wakes (D5 to D7).
- **What "no polling" covers:** the mount table, and every consumer that re-checks mount state on a timer: the coordinator's place probe (`PLACE_TTL`) and the writer's offline-drive rechecks (`recheck_at`, and the parked-only `PROBE_WAIT` loop).
- **The timers that stay in that scope are failure retries** for something mounted but broken or not yet visible: the coordinator's backoff for a root folder that is missing or erroring; the writer's fixed-interval retry for a mounted folder that is away or slow (D5; an unavailable volume parks at `MAX` and waits for a table read); the reader's whole-read retry; the per-link registration retry; and the bounded retry after an arrival the listing does not show yet (D1, D6). All of them use one `Backoff` type, except the writer's fixed interval. Healthy rows are never polled.
- The reader has a **rate limit**: a minimum gap between iteration starts, applied only while events are pending (step 1 of the worker's iteration). A rate limit is not a poll.
- Timers about other subjects are untouched: `REMOVAL_RECHECK`, `UPGRADE_RECHECK`, `KEYS_RECHECK`, `RETRY_AFTER_FAILURE`, `SETTLE_SECS`, and the writer's `IDLE_CHECK` (its outer wake; it also finds rows another process parked, D5, which is a catalog probe, not a mount-state poll).

## Terms

- **Mount table, `MountTable`:** the in-memory map from volume serial to its mount points, label and GUID, plus the `refused` mounts and the `unready` mounts (`pg-platform`). **`Mounts`** is the shared read handle; **`MountsWriter`** is the only way to replace the table. **Unknown** means no successful read yet (every volume reads online); **empty** means known, with nothing mounted.
- **`Place`** (`library/src/lanes.rs:22`): `Mounted | Unplugged | Unknown`, the coordinator's answer for a root. (`RootState` of `MOUNT_POINTS_PLAN.md` work package 7 is not built; this plan makes it a function of `status_of`.)
- **Single lane:** the coordinator's mode when exactly one lane exists; its volume set is `VolumeSet::All` (`lanes.rs:72`).
- **Listing:** the cheap enumeration of volumes and their mount points. **Relist:** re-read the listing, with no identity reads. **Identity read:** opening a volume's root to learn its serial, label and filesystem (D7). **Unready:** a listed volume whose identity read failed or timed out.
- **`ReadKey`:** the identity-cache key of a volume instance (D7): an opaque ordered byte key built only by `ReadKey::volume_guid(&str)` (the GUID path, ASCII-lowercased) and `ReadKey::mount(..)` (length-prefixed fields as bytes: mount id, device, root, point, fstype, source).
- **`Hint`:** the mounts worker's input (D6): the set of keys whose identity must be re-read, and three reason bits. `RELIST` re-reads the listing. `REBUILD` rebuilds the table from the cached identities and then applies the overlay (a late identity read finished). `REMERGE` skips the rebuild and re-applies only the overlay to the kept raw table (the records changed).
- **Overlay:** `raw.with_overlay(unavailable, names)`, which turns a mount the records name but the reader could not identify into an `Unavailable` status, and attaches drive names to offline serials.
- **Level-triggered:** a consumer re-reads the current table at its own wake and compares it with what it recorded. No consumer is handed a change.
- **Carry:** the catalog's migration path from `Prepare::run` to `rebuild`, which copies an older-layout catalog into a new one (D14).
- **Driver:** `crates/driver`, the headless runner that tests and the CLI use (no event loop, no pump).
- **Row 1.13:** the MFT plan's "screenshot check, needs app run (ask first)".

## Core design: derived state, nothing per row

- **`Entry` carries the catalog's volume id.** `pub volume: u32` goes into `pg_model::grid::Entry`, and **`turns_queued` shrinks from `u64` to `u32`** to keep the size at 80 bytes (verified: the fields take 79 of 80 bytes, `model/src/grid.rs:68-72`: four 8-aligned `i64` newtypes; seven `u32`s now (`cut` x4, `width`, `height`, `duration_ms`) and nine after the change (`volume` and the shrunk `turns_queued` join them); the byte-sized fields take eleven bytes, the rating being two, which comes to 79 after the change; the `const _` assert at `:72` fails the build if rustc's layout disagrees; `Entry` derives no serde).
  - The value is **`folders.volume`** of the link's folder (D10): the volume of the *library folder the file was found under*, not of the file's own device. **The badge means "this place is reachable"**; a file under a nested mount that is detached keeps reading online (Risks, D10).
  - `turns_queued` uses (verified): `client/src/grid.rs:145` (`saturating_sub`, `% 4`), `gallery_state.rs:312-313,342,348`, `queue.rs:146-152`. Widen with `u64::from` (`as` is denied, `Cargo.toml:110-121`). `queue_rotation` refuses with a typed error when the counter would pass `u32::MAX`, and still returns `u64`. `entry_from_row` reads the column as `i64` and saturates (`u32::try_from(v).unwrap_or(u32::MAX)`), and does the same for the volume id.
  - Rejected: a `volume: u64` serial makes `Entry` 88 bytes (+8 bytes per entry, 780 MB for a 97.5 M list, `BOUNDED_MEMORY_PLAN.md:39`, and `held` doubles it). A `u16` index plus a per-list table fails because entries are re-read piecemeal by `grid_entry`, `grid_entries`, `settle_turns` and `Grid.held`, so per-list indices would disagree between reads. A global catalog id is the right key.
- **The id is fixed for the session** (verified: `volumes.serial` is `UNIQUE`, `baseline.sql:291`; rows are never deleted or renumbered; a reformat gets a new serial and so a new row; rebuild runs only in `prepare`, before any list exists, `open.rs:249`, `app.rs:111`). `MountWatch` keeps `VolumeRecords` (id, serial, label, GUID, in a `BTreeMap` bounded by the number of volumes). An id the records lack (a volume a scan just created) reads online, and **the first miss since the last records publish** sets an `AtomicBool` and asks the records worker to reload: one request, not one per `data()` call. The reload publishes only when the records changed, and a failed reload does not re-arm until the next table change or list load.
- **The state is a legend per volume, not a per-row computation.**
  - The grid model has **one static per-item role, `ROLE_VOLUME_IDS`**: a `QList<i32>` with one id per item of the row, like the other per-item roles. An item's volume changes only when its list is re-read.
  - The model exposes two **model-level properties**: `volumeStates` (`QList<i32>`; index = volume id; 0 online, 1 offline, 2 unavailable; ids are dense and bounded by the number of volumes) and `volumeNotes` (`QStringList`: the tooltip text per volume id, empty for online).
  - `MountWatch::legend(&Snapshot) -> Legend { states: Vec<u8>, names: Vec<Option<String>> }` is a **pure function** over one snapshot, so model tests need no open app (`pg_desktop_core::app::get()` panics before `app::open`, `app.rs:86`).
  - `desktop-gallery` words the notes with `pg_wording::ui` **once per change** (`pg-app` has no `pg-wording` dependency, `tools/crate-layers.txt`) and assigns the properties through the generated cxx-qt setter, which already skips an equal value (`QList<T>` is `PartialEq`; a custom `WRITE` would lose that guard).
  - The handler runs on the GUI thread, on a mount change and at model initialisation. It takes one snapshot (the only place the snapshot is read; never in `data()`), recomputes the legend, and refreshes the viewer and the selection line (`refresh_viewed` at `model.rs:454` and `refresh_derived` at `:424` are `pub(super)` and take `Pin<&mut Self>`).
  - **A mount change emits no `dataChanged`.** Each cell computes `legend[itemVolumeId] ?? 0` (notes `?? ""`): an empty legend, an id the records lack, or an id that saturated at `i32::MAX` indexes to `undefined`, which an `int` property rejects (precedent `GridRow.qml:202-219`). QML tracks dependencies per property, not per element, so reassigning the list re-evaluates every cell and row binding that reads it: a few hundred cheap bindings, and compare-before-set stops the propagation. That is harmless, but a test must not assert otherwise.
  - Rust-side reads of the legend use `isize::try_from` (`QList::get` takes `isize`; `as` is denied).
  - This design has no lock in `data()`, no state/note pairing race, no empty-list `last = -1` case, no per-row note rebuild and no per-row reload request. Before the first successful read the table is unknown and the legend is empty: every volume reads online.
- **The grid read needs no mount table.** It selects `fo.volume` (D10).
- **Names:** `volume_ids`, `ROLE_VOLUME_IDS`, `volumeIds`, `itemVolumeId`; the legend properties `volumeStates` and `volumeNotes`. Not `offline`: `OPEN_ITEMS.md:142-143` plans a different flag for cloud-file placeholders. The three-state type is a `pg_model` type with `code()` (R-1, `crates/README.md`); `pg-platform` keeps its own enum.

## Architecture: `MountWatch` in `pg-app`

### What lives where

`pg-platform` holds the mechanics: `Mounts` (a read handle) with a separate `MountsWriter`, `SystemReader`, `MountTable`, the `MountSource` trait with its Windows and Linux implementations, and a fake.

`pg-app` holds **`MountWatch`**, the one owner of:

- the writer capability: nothing else can `set` the table (the VHD tests use a test writer);
- the source handle, with an explicit idempotent `stop` and its own `Drop`;
- **two single-flight workers on `pg_jobs::service::Service`** (`pg-app` depends on `pg-jobs`, `app/Cargo.toml:15`; `pg-jobs` depends on `pg-platform`, so the workers cannot live below `pg-app`):
  - the **mounts worker**: read, overlay, set, listeners, publish;
  - the **records worker**: the `VolumeRecords` load and the `name_volume` writes. They are kept apart because SQLite waits up to `BUSY_TIMEOUT` (5 s, `dbfile/lock.rs:14`) and import flushes hold the write lock for 2 to 2.5 s, which must not delay mount reads;
- the records, the listeners, and a dedicated `Bus<()>` (`jobs/src/events.rs:37`; a unit event may be coalesced; capacity 1). The bus is held as `Mutex<Option<Arc<Bus<()>>>>` and dropped in `stop`, because `Bus` has no `close` (`events.rs:72-107`); the bus mutex is never held across a join.

Everything else receives the `Arc<Mounts>` read handle it already gets. `VolumeRecords` and its row type live in `pg-app` beside `MountWatch`.

`App` exposes `app.mount_watch()`, which is **always a `MountWatch`**. Under `MountsSource::Fixed` it has no source and no workers: `snapshot()` is the fixed table over empty records, `request_read` returns a ticket that `wait_for` reports `Stopped`, and `subscribe()` is `None`.

### Module layout in `pg-platform`

The `modgraph` gate has an empty allowlist, and every `crate::` or `super::` path is an edge.

- A **leaf** `mounts/source.rs` holds `ReadKey`, `Event`, `EventKind`, `Sink`, `MountSource` and `Watching`. It imports nothing from `points`, `reader` or `Mounts`.
- `mounts/points.rs` and `mounts/reader.rs` import `source`.
- `mounts/source/windows.rs` (`cfg(windows)`, FFI only) and `mounts/source/linux.rs` (`cfg(target_os = "linux")`, with its own `#![expect(unsafe_code, reason = ...)]`) import only `source`.
- A pure `#[cfg(any(windows, test))] windows_facts` module holds the link-to-key resolution rules, the event-data bounds checks and the registration reconcile state machine, so they are tested on both OSes (precedent: `drive.rs:198`).
- The inline `mod windows` in `mounts.rs` keeps its name (a boundaries rule).
- `windows_sys` and every `cfg(windows)` or `cfg(target_os)` stay inside `pg-platform` (boundaries rule 4).
- A new `backoff` module holds `Backoff` (D6); `Fingerprint` (D5) and `Reachability` (D15) also live in `pg-platform`.

### Types and API

- `enum EventKind { Arrival, Removal, NameChange, Mount, Dismount, Change, Fve, Resume }`. The Windows GUIDs stay inside the Windows module (`pg-platform` compiles `windows-sys` only under `cfg(windows)`, `crates/platform/Cargo.toml`).
- `struct Event { kind: EventKind, key: Option<ReadKey> }`, where `None` means "the source could not name the volume yet". **The Windows source's helper thread resolves the link to a key before it calls the sink; the CM callback itself only sets bits in a coalescing map** (D1).
- `type Sink = Arc<dyn Fn(Event) + Send + Sync>`; `trait MountSource: Send { fn watch(&self, sink: Sink) -> io::Result<Box<dyn Watching>>; }`; `trait Watching: Send { fn stop(&mut self) -> bool; fn degraded(&self) -> bool; }`. `stop` is idempotent, and `Drop` calls it.
- **`Hint { identify: Mutex<BTreeSet<ReadKey>>, reasons: AtomicU8, svc: OnceLock<Weak<Service>> }`.** The sink unions its key and `fetch_or`s its bits, then wakes the worker through `svc` once it is set. The worker **takes** with `swap(0)` and a locked `mem::take`, and on a failed read **merges back** by union and `fetch_or`. `reasons` holds only the three reason bits, not the `EventKind`, so an `AtomicU8` is enough.
- `Service::start` returns `io::Result<Service>` (`service.rs:84`), so `MountWatch` wraps the service in an `Arc` after `start` and then sets `svc`.
- `MountWatch::start(source, reader) -> (MountWatch, Option<io::Error>)` returns the registration failure. `attach(catalogs, inbox)` binds the late dependencies (`Catalogs::with_catalog` is `pub(crate)`; the inbox is made at `app.rs:120`, after `open_catalog`) and posts the held error as a `Notice`. An `Unsupported` error posts nothing: it is the stub source of step 4.
- The rest of the API: `snapshot() -> Snapshot { table: Arc<MountTable>, records: Arc<VolumeRecords> }`, `legend(&Snapshot)`, `serial_of(id)`, `request_records()` (the reload request), `request_read() -> Ticket`, `wait_for(Ticket, Instant) -> Wait { Read, Failed, Timeout, Stopped }`, `add_listener(Arc<dyn Fn() + Send + Sync>)`, `subscribe() -> Option<Subscription>` (`None` after stop: `Bus` cannot hand out a pre-closed subscription), `stop`, `hint`.
- Types with no arguments (`Hint`, `Backoff`) get `Default` or a constructor with a parameter, or `new_without_default` fires.

### The mounts worker's iteration

Two invariants: `request_read` sets `RELIST` **before** it increments `requested`, and the worker reads `requested` **before** it takes the `Hint`. One wake runs, in order:

1. **Rate limit.** If the previous iteration started less than `MIN_READ_GAP` (250 ms) ago **and an event is pending**, wait out the remainder. It comes before the take, so the events that arrive during the gap are taken into this read and the wake flag is not consumed by the gap. The wait is on a **private condvar** that `MountWatch::stop` signals explicitly before `stop_within` (`Service::quit` notifies only `shared.ready`, `service.rs:116-121`, which the body cannot reach). It never goes through `Waker::wait`, which clears `woken` (`service.rs:67`), so an event arriving in the gap would be lost.
2. `begun = requested` (an `Acquire` load; `request_read` increments with `Release`); then `(keys, reasons) = hint.take()`.
3. If both are empty, set `completed = begun` and return: a no-op iteration still completes tickets.
4. `reader.read(&keys, reasons & RELIST != 0)`. `REBUILD` alone rebuilds from the cache and `REMERGE` alone re-applies the overlay on the kept raw table; neither opens anything.
5. On `Err`: merge the taken `(keys, reasons)` back, set `completed = begun` with the result `Failed`, schedule a retry with the shared `Backoff` (D6), and post the state notice once per failure streak.
6. On `Ok(raw)`: `table = raw.with_overlay(..)`; `MountsWriter::set(table)`, which bumps `Mounts::generation()` on any difference and reports whether what consumers read changed; then `completed = begun` with the result `Read` **now, before the listeners run** (a waiting `add_folder` sees the new table). Then, **only when `set` reports `visible`**, copy the listener list out of its lock, call each listener (they only enqueue) and publish on the bus. `visible` covers the mounts, the unready entries with their GUIDs, the statuses of catalogued serials and the drive names: a Docker overlay or snap loop mount that changes only `refused` neither publishes nor wakes anyone.

**A changed `VolumeRecords` also publishes.** The records worker publishes after a reload that changed the records: the id-to-serial mapping can change while the table stays byte-equal, and the legend would otherwise stay computed over empty records.

### Tickets

- `requested`, `begun` and `completed` are `u64`. `wait_for` waits on a `Condvar` for `completed >= ticket`, the deadline or `stop`, and is marked idle for the span tracer.
- **`stopped` is set under the ticket mutex** (an atomic set outside it can miss the `notify_all`). `wait_for` also checks `Service::is_running` (`service.rs:111`), so a panicked worker reports `Stopped` instead of waiting for the deadline.
- **The result is kept per completed ticket**: a small ring of the last results by ticket number, not one shared slot, so a waiter for ticket 5 never reads iteration 6's `Failed`.
- After `stop`, `request_read` returns a ticket that `wait_for` reports `Stopped`.
- The counters use `Release`/`Acquire` (`SeqCst` is acceptable; `Relaxed` is not, on ARM64 Windows).

### The overlay, the records and the locks

- The mounts worker keeps the last **raw** `MountTable` and applies `raw.with_overlay(unavailable_serials, offline_names)` (pure, in `pg-platform`) before `MountsWriter::set`.
- The records worker, on a changed reload, sets `REMERGE` and wakes the mounts worker (no re-read). It reads the raw table to decide `name_volume` writes.
- A reload clears its "request pending" flag **before** its `SELECT`, so a miss during the select is not lost.
- Lock order: records, then table. The records lock is never held across SQLite (the GUI thread reads `snapshot()`).
- **`snapshot()` pairs one table with one records value consistently**: the two are published together as one `Arc<(MountTable, VolumeRecords)>` swap, or `snapshot()` retries on a generation mismatch, so a `(T1, R2)` pair cannot be read.
- No `std::sync::RwLock` is held across a listener call (a pending writer plus a re-entrant read would deadlock): the records are an `Arc` swapped under a mutex.
- **A table write only swaps a pointer:** the old `Arc` is returned and dropped outside the lock, and the equality comparisons run outside it.
- Every helper wait (the backoff sleeps, the bounded arrival retry) is a condvar wait that `stop` signals, never `thread::sleep`.

### Shutdown of the catalog users

`Pool::with` has no closed state (`pool.rs:20-36`): it opens a fresh `Catalog` when the pool is empty and re-pools one when `idle.len() < keep`. A thread past its checkout after `Catalogs::close` would reopen the catalog and leave a connection that shutdown never closes, which breaks the WAL-removed invariant (`app.rs:3,290-291`). So:

- `Catalogs` gets a `closed` flag set by `close`, and `with_catalog` returns an error once it is set;
- both workers and the add-folder thread check `quitting()` before and after `with_catalog`;
- **the add-folder thread is tracked and joined, bounded, by `App::stop`** (`app.rs:256-264` joins nothing of it today).

### Level-triggered delivery

- One `Weak<LibraryService>` listener is registered in `App::open` and **never unregistered**: `LibraryService.cell` is a `OnceLock<Library>`, the library starts once and is never restarted, and `App.library` is an `Arc<LibraryService>` (`app.rs:66`). Its `mounts_changed()` is a no-op before the library starts, and afterwards wakes the coordinator (`wake_coordinator()`) and the writer.
- **Nothing carries a diff.** The coordinator compares fingerprints and the writer compares the generation (D5), so a change between `Library::start` and `cell.get_or_init` is found by **one unconditional wake of both consumers, issued after the cell is set**.
- `pg_model::job::Change` is **not** used: it is a plain unit enum (`job.rs:10-23`), published by the lazily started `Library`.
- **Stop.** `MountWatch::stop` runs **before** `Library::stop`. It stops the source first, then the services, with one shared budget, `MOUNT_STOP_WAIT` (1 s), and **holds no lock across a join**: the `Watching` box is `take()`n out of its `Mutex<Option<Box<dyn Watching>>>` before `stop()` runs, and `degraded()` reads an `AtomicBool` that the source maintains, so a window-activation call on the GUI thread never waits on the join. `stop_within` is called on both services on every path, `start`'s and `App::open`'s error paths included; that is what keeps a late thread's last `Arc<Service>` drop from joining itself. The reader waits on a condvar that `quit` also signals, and abandons detached reads.

### Consumers re-render: `MountEvents`

`MountEvents` in `pg-desktop-core` is one registry and one thread:

- a **process-wide static** registry `Mutex<Vec<Slot>>` (`type Slot = (u64, Arc<dyn Fn() + Send + Sync>)`) with `register(f) -> Guard`; the guard removes the slot on drop;
- **registering inserts the slot first and then calls `f` once**, so a model created after the table is known renders at once, and one created before it is called when it changes;
- **one named thread**, started by `MountEvents::run(&App)` once after `app::open`, loops on `app.mount_watch().subscribe()`, copies the list out before calling, and ends when the bus is dropped. **`run` subscribes first and then invokes every registered slot once**, so a change between a registration's own call and the subscription is not lost. The `Subscription` type is never named, so `desktop-core` gains no `jobs` edge (`library.changes().subscribe()` already does this in `desktop-library`).
- Each model's callback **queues itself** with `pump::deliver(&qt_thread, ..)`. Shell is not a singleton (it is instantiated at `Main.qml:121` and recreated by live reload), so a registry that called GUI-thread closures itself would need a long-lived QObject.
- A per-callback `AtomicBool` coalesces, and is **cleared before the handler reads the snapshot**.
- A model registers in `initialize`. Only `GalleryModel` has `cxx_qt::Initialize` and a `Constructor<()>` today (`gallery.rs:89`, `gallery_bridge.rs:272`); `FolderModel`, `Library` (`library_bridge.rs:35`), `FailedFiles`, `Notices` and `LaneModel` need both, plus a `Guard` field in their `*Rust` struct.
- The registry thread outlives a live reload by at most one event: it ends when the bus drops or at the next failed `queue` (`pump.rs:30-35`).

## Decisions

| # | Decision | Section |
| --- | --- | --- |
| D1 | Device sources: CM notifications on Windows, `POLLPRI` on mountinfo on Linux | Device sources |
| D2 | The icon: a cloud with a slash, as an SVG | Icon |
| D3 | The viewer: an icon part in the info line | Viewer form |
| D4 | `Entry` stays 80 bytes | `Entry` size |
| D5 | Consumers are level-triggered; healthy rows are never polled | Consumers of the table |
| D6 | One mounts worker; the reader's deadlines; `add_folder` waits on a ticket | The worker, the reader and `add_folder` |
| D7 | The listing is cheap; identity reads are cached per volume instance | Identity reads and disk wakes |
| D8 | Three states attributed by GUID | Refused and unready volumes |
| D9 | `gallery::post` off the GUI thread is fixed first | `gallery::post` from non-GUI threads |
| D10 | The grid read joins `folders` for `fo.volume` | Grid read cost |
| D11 | Offscreen screenshots plus one windowed run with the user's OK | Windowed verification |
| D12 | `MountWatch` owns the records; names and wording | Records, names and wording |
| D13 | Test seams | Test seams |
| D14 | Inject the table; remove `Mounts::system()`; one writer | Injection and the single writer |
| D15 | One reachability answer for every action | Actions on offline and unavailable items |
| D16 | Labels are untrusted text | Labels are untrusted text |
| D17 | A shared registration API for the MFT doorbell and VolumeGuard | Shared registration API |

### D1: Device sources

The platform source was decided by the user. `MountSource` (Architecture) has a Windows and a Linux implementation.

#### The Windows source

- **Interface notification and enumeration.** `CM_Register_Notification` on `GUID_DEVINTERFACE_VOLUME` reports arrival and removal; it works unelevated (measured rc 0). CM does not report the volumes that already exist, so after registering (register first, as the docs prescribe) the source **enumerates them** with `CM_Get_Device_Interface_ListW` and the flag `CM_GET_DEVICE_INTERFACE_LIST_PRESENT` (0; measured: the 7 present links; `ALL_DEVICES` (1) also lists detached volumes and snapshots), deduplicated by the **case-insensitive** link.
- **A per-volume handle notification** (`CM_NOTIFY_FILTER_TYPE_DEVICEHANDLE`), registered **on the interface link** (`\\?\STORAGE#Volume#...`, which exists at arrival; the `\\?\Volume{GUID}` link is made by the mount manager afterwards). The link is opened with **access 0, share 7, flags 0 (no `BACKUP_SEMANTICS`) and no trailing backslash**, registered, and **closed at once**. The `CM_NOTIFY_FILTER` page says the handle "can be closed ... without affecting the ability for the registration to receive notifications". PnP still holds its own reference for the registration's life, so closing does not by itself remove the eject-blocking risk (step 1 tested lock, dismount and detach; safe eject is not run). An access-0 open is a direct device open: it mounts no file system and prompts nothing (the "format disk" dialog comes from the shell).
- **Measured unelevated (one machine):** all 7 volume links open with access 0 and register a device-handle filter with rc 0, the handle closed. `size_of::<CM_NOTIFY_FILTER>()` is 0x1A0 = 416: a 16-byte header plus the 400-byte union, with the handle at offset 16.
- **Events subscribed:** `GUID_IO_VOLUME_NAME_CHANGE`, `MOUNT`, **`DISMOUNT`**, `CHANGE` (label), and `FVE_STATUS_CHANGE` (BitLocker enabled or disabled, encryption begin, end, pause and resume; **not** lock or unlock).
- **Callback rules (unsafe soundness):**
  - the context is `Sync` (atomics and a mutex-guarded slot only), formed only as `&*ptr`, never `&mut`, and the callback never uses its `hnotify`;
  - the callback takes **no allocation that can fail and makes no log call** (the log layer can block a PnP pool thread). It ORs its event bit into a **coalescing map `Mutex<BTreeMap<LinkKey, KindMask>>`** (bounded by the number of links; no unbounded queue, no ordering needed) and wakes the helper. **The helper inserts every registered link's key at registration**, so the callback only ORs into an existing entry and never allocates;
  - it returns `ERROR_SUCCESS` always, **including for `QUERYREMOVE` and from the `catch_unwind` fallback**: any other value vetoes the user's eject. A panic never unwinds out of the `extern "system"` function;
  - **the context is `Box::leak`ed per source and never freed** (a few hundred bytes). Freeing it after `CR_SUCCESS` is not enough: the helper can unregister link L, blocking on an in-flight callback, while `stop()` sweeps the list, finds L already removed, unregisters the rest and frees the context, and the callback then locks a freed map. Leaking is not `mem::forget` (denied): the raw pointer is simply not freed;
  - `CM_Unregister_Notification` waits for pending callbacks and is **never called from inside a callback**.
- **The registration list.** Entries have states (`Registered`, `Unregistering`); an entry stays in the list as `Unregistering` until its call returns. `stop` sets a `stopped` flag **under the list lock**, so no registration is made after it, by the helper or by a late opener thread, and waits within `MOUNT_STOP_WAIT` for the unregisters in flight. An `HCMNOTIFICATION` is a `*mut c_void`, so the list holds it in a newtype with `unsafe impl Send` (one more `#[expect(unsafe_code)]` item with a SAFETY comment, like `Dir(HANDLE)` at `dir.rs:499`). **`stop()` unregisters on the stopping thread** from the lock-protected list, so it never depends on a helper that may be stuck in an open; the context is leaked only if the unregister call itself hangs.
- **Event-data parsing is bounded and per union arm.** `ACTION_DEVICECUSTOMEVENT` carries `EventGuid` (`CM_NOTIFY_EVENT_DATA_0_1 { EventGuid, NameOffset, DataSize, Data }`).
  - First check the event's `FilterType` against the action: the arm is chosen by it.
  - Then check `eventdatasize` against the offset that arm's next field needs, using `offset_of!` and never `size_of`: `EventGuid` ends at byte 24, `DataSize` needs 32, `Data` starts at 32, and `size_of::<CM_NOTIFY_EVENT_DATA>()` is 36 by padding, so using it as the header size would reject valid short events.
  - Trust `min(DataSize, eventdatasize - offset_of!(Data))`.
  - **Never use `NameOffset`**: the key comes from the registration, and the name is stale at the event anyway.
  - `SymbolicLink` belongs to the **device-interface** arm only (`CM_NOTIFY_EVENT_DATA_0_0 { ClassGuid, SymbolicLink }`, at offset 24), not to the device-handle arm that carries `EventGuid`. Take it as the UTF-16 units inside the size, up to the first NUL, copied into a `Vec<u16>` with `chunks_exact(2)` (no misaligned pointer cast).
- **The helper thread is level-triggered.** On any wake it re-runs `CM_Get_Device_Interface_ListW` (retrying on `CR_BUFFER_SMALL`) and **reconciles the registrations against that list**: it registers new links and unregisters gone ones. No "(link, generation)" bookkeeping and no reasoning about arrival and removal interleaving is needed. It holds no lock the callback takes. Each open runs on its own short thread under the read deadline (`OwnedHandle`; a late handle is closed by its own thread; `INVALID_HANDLE_VALUE`, not NULL, is the failure value), at most one open per link. **Per-link opens count against the same global ceiling of 32 outstanding detached threads as the identity reads (D6).**
- **Failure and degradation.** A failed per-link registration is retried with the shared `Backoff` and marks the source degraded (the activation fallback, below, stays on). `ERROR_ACCESS_DENIED` is terminal for that link: degraded, logged once per state change.
- **Link to volume GUID path** (the identity-cache key), **by the device's name, not its position:** `CM_Get_Device_Interface_PropertyW(link, DEVPKEY_Device_InstanceId)` (check the property type and the size in bytes; a `Vec<u16>` buffer), then `CM_Locate_DevNodeW`, then `CM_Get_DevNode_PropertyW(DEVPKEY_Device_PDOName)` (`\Device\HarddiskVolumeN`), matched against `QueryDosDeviceW("Volume{guid}")` for each `FindFirstVolume` GUID. Measured 7 of 7 here, the EFI volume included, unelevated, with no handle on the link side. `QueryDosDeviceW` fails with `ERROR_INSUFFICIENT_BUFFER` rather than truncating, so loop with a doubling buffer, and take only the first string of the multi-string.
  - Not (disk, partition) from `IOCTL_STORAGE_GET_DEVICE_NUMBER`: it "succeeds" with bogus values on `Z:` (type 8, disk 0, partition -1); use it only as a cross-check when the type is 7 and the partition is not -1. Not `GetFinalPathNameByHandle` (it fails on every handle here). Not the mount manager (closed unelevated).
  - `\Device\HarddiskVolumeN` numbers are reused, so the mapping is a **hint**: the event also sets `RELIST`.
  - The `Volume{guid}` symlink is made by the mount manager **after** arrival, so an event whose link is not mapped yet has `key: None`, which means **`RELIST` only**. **After an `Arrival` or `Mount` with no key, the helper schedules bounded retries** (the shared `Backoff`, at most 6 attempts) until the listing shows the volume.
- **Suspend and resume.** `RegisterSuspendResumeNotification` with `DEVICE_NOTIFY_CALLBACK` (a system thread; Windows 8 and later). The `DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS` live in a never-freed `'static` allocation, one per process, because the docs do not say whether they are copied. **`PBT_APMRESUMEAUTOMATIC` is enough.** **A resume sets `RELIST` only, never an identity read.** A machine in Modern Standby may deliver no resume at all (community reports; this machine is a desktop).
- **The `MountedDevices` registry trigger is not built.** It was kept as an extra to enable if `NAME_CHANGE` missed letters; on NTFS it did not (Step 1), so it is rung 1 of the fallback ladder for other filesystems. If built: `RegOpenKeyExW(HKEY_LOCAL_MACHINE, "SYSTEM\\MountedDevices", .., KEY_NOTIFY | KEY_QUERY_VALUE)` (the value-name diff needs the second flag), `RegNotifyChangeKeyValue` with `REG_NOTIFY_CHANGE_LAST_SET` (value add, remove and change; `CHANGE_NAME` covers subkeys only) and `REG_NOTIFY_THREAD_AGNOSTIC` (Windows 8 and later; otherwise the registration dies with its thread), re-armed after each notification (it is one-shot), raising `RELIST`; feature `Win32_System_Registry`. The key is readable unelevated here (`Users` has `KEY_NOTIFY`; 45 values) and holds `\DosDevices\X:` and `#{guid}` entries, so letter changes should touch it; folder mounts probably do not (unverified).
- **Dropped, with the evidence:**
  - `IOCTL_MOUNTMGR_CHANGE_NOTIFY` is **dead unelevated for every access mask** (measured: `\\.\MountPointManager` opens with access 0, `FILE_READ_ATTRIBUTES` and `READ_CONTROL`, but the IOCTL returns Win32 error 5 on them, and `FILE_READ_DATA` or `GENERIC_READ` opens fail with 5). Elevated, it is the only measured trigger for every case (rung 3 of the ladder).
  - `WM_DEVICECHANGE` and `SHChangeNotifyRegister`: they need a window and a pump, and report letters only (`DBT_DEVTYP_VOLUME` is a letter unitmask).
  - WMI `Win32_VolumeChangeEvent` (letters) and the `MSFT_Volume` events (`WITHIN` is polling inside WMI).
  - ETW (one error event), `ReadDirectoryChangesW`, VDS (superseded, elevated).
  - A `FindFirstVolume` diff on every event (poll-shaped).
- **Facts on this machine** (verified, read-only): `mountvol` lists 8 volumes: 6 NTFS, an EFI FAT32, and `Z:` "Google Drive" FAT32; the EFI volume and one NTFS volume have no mount point. There are 7 volume interfaces, so **`Z:` has none and is never event-registered**. `Y:` (WebDAV) is not a volume: it raises no events, and `locate` already rejects it, so nothing regresses.

#### The Linux source

- `poll(2)` for **`POLLPRI` only** (`POLLERR` is always reported) on an open `/proc/self/mountinfo`, plus the read end of a `std::io::pipe()` for cancel. A pipe is `O_CLOEXEC` by construction, so exiftool and ffmpeg children do not inherit it, and dropping the writer raises `POLLHUP` (an eventfd would need `EFD_CLOEXEC`). `EINTR` is retried; `POLLNVAL` is a fatal source failure (degraded, no spin).
- Verified in the kernel source:
  - `mounts_poll` always returns `EPOLLIN`, so subscribing to it spins;
  - `EPOLLERR | EPOLLPRI` appear only when `poll_event != ns->event`;
  - `poll_event` is set at open and updated inside the poll, not on read, so the signal is edge-per-open-file, and **opening the fd before the first read gives a redundant wake, never a lost one**;
  - `ns->event` bumps on mount, umount (lazy detach included), remount, propagation changes and move;
  - the fd follows the namespace it was opened in;
  - documented in `proc_pid_mounts(5)`, "Linux 2.6.15 and later".
- A read of the file that races a change can tear (a missing or duplicated line): **if the poll fd fired during a read, re-read once**.
- Every Linux event has `key: None` plus `RELIST`.
- GLib's `GUnixMountMonitor` (under GVfs) uses the same mechanism.
- Not chosen: inotify (procfs raises no fsnotify events); fanotify mount events (`FAN_MARK_MNTNS`, Linux 6.14, needs `CAP_SYS_ADMIN` in both namespaces); libmount's monitor (it drains the initial events, which reopens the loss window); udisks2 (misses fstab, bind and manual mounts; absent in containers).
- `libc` is already a Linux dependency of `pg-platform`, and `poll` is the only unsafe call (`nfds` built with `nfds_t::from(2u8)`). No new crate.

#### Registration failure and the activation refresh

`MountWatch::start` returns a registration failure, and `attach` posts it as a `Notice`. The window-activation invokable (`Main.qml:458`, today only `inboxModel.poke()`) refreshes the table **only then, or while the source is degraded** (and while it is step 4's stub).

#### Evidence and the gate

Before the spike the premise was **suggested, not proven**:

- The SDK header (`ioevent.h`) defines `GUID_IO_VOLUME_NAME_CHANGE` as signalled "when the list of persistent names (like drive letters) for a volume changes"; Microsoft's `IOCTL_MOUNTMGR_CHANGE_NOTIFY` page recommends it to a client that wants one volume's changes.
- In the ReactOS reconstruction, mountmgr sends it from the letter-assign path (after the symlink and the database are written, for PnP volumes), **but its delete-points and mount-point-changed paths return early for PnP volumes**, which would suppress letter removal and folder-mount events on ordinary volumes. ReactOS is a reconstruction, not Microsoft code.
- One anonymous OSR thread (NTFSD 55239, Windows 8 to 10) saw it fire on mount into and unmount from an empty NTFS folder, with the name read at the event **stale** (one step behind in both directions).
- The delivery goes through a queued work item, so the delay is unbounded, and **"the listing is final at the first event" cannot be assumed**.
- No program in the wild was found that uses the event for this.
- The estimate before the measurements: letter assign likely; letter removal and folder mounts about 50%.

**Measured** (one machine, NTFS, Step 1 has the detail): `GUID_IO_VOLUME_NAME_CHANGE` fired for letter assign and removal and for folder-mount add and removal. The first run saw each within about 50 ms of its step. A later run saw 0.2 to 8.6 s delays and no event for a second add of the same folder; that was not reproduced, and its cause was not pursued, at the user's request. The final runs saw 14 of 14 letter and folder-mount operations fire, 0.1 to 0.2 s after the call returned; a query of the volume neither caused nor delayed the event; and in 20 folder add/remove pairs, idle and under CPU and disk load, every operation fired, at the moment the folder became visible (load slowed the mount, and the event followed it). `MOUNT` fired only on letter removal (with `LOCK` and `UNLOCK`) and on detach (with `DISMOUNT`), so it is not a signal for folder mounts. No run fired `NAME_CHANGE` for a format, a label change, a lock, an unlock or a detach. A static read of `mountmgr.sys` (Step 1) suggests a gate that would suppress the removal paths, which the measurements contradict; it stays unresolved.

**The gate is decided for NTFS** by the user on these measurements: steps 7, 12 and 13 may proceed for NTFS volumes. Other filesystems were not measured; before they are relied on, the user chooses from the **fallback ladder**:

1. keep `NAME_CHANGE`, `MOUNT` and `DISMOUNT`, plus the `MountedDevices` registry notification (and a window's `WM_DEVICECHANGE` if a window exists);
2. re-resolve at use and on arrival, removal and resume, accepting a lag for folder mounts;
3. a small, once-installed elevated broker relaying the mount manager's epoch: the only measured trigger for every case, at the cost of an install and elevation.

If the source failed entirely, the badge would still ship (steps 8 to 11) with arrival, removal, resume and the activation refresh only.

Linux is built and tested in CI (the `linux` job, `ci.yml:256`) and by `just check-linux` (`MOUNT_POINTS_PLAN.md:180`).

### D2: Icon

**Decided: a cloud with a slash, as a white SVG**, with its component in `desktop-shared`: `VolumeOfflineMark.qml`, used by `GridCell` and `Hud`.

- **No SVG precedent exists**: no `.svg`, `Canvas` or `Shape` in any QML; the mascots are PNG (`Mascot.qml:36`). An SVG was chosen over glyphs (Segoe UI Symbol has no bold, so a glyph is faint at 13 px, and Linux falls back to an unknown font) and over PNGs at several sizes.
- The `Svg` module and the `qsvg` and `qsvgicon` plugins are linked in the static build (`desktop-shared/build.rs:105,173,182`, `cpp/static_qt.cpp:16,25`), and `qsvg.dll` exists in the dev kit. **CI installs only `qtmultimedia` beyond the base kit, so `qsvg` must come from the base kit (unverified)**: the QML test asserts that the mark decoded (a first-use check), or the SVG would render blank in `qmltest`.
- **Registration:** the component goes in the `qml_files([...])` list of `desktop-shared/build.rs` (`:31-65`). The SVG is **its own resource**, not in `resources/mascots` (`mascot_count` is derived from that folder, and `rerun-if-changed` watches only it): a single `resources.push("resources/volume-offline.svg")` in the bundle function of `desktop-shared/build.rs` (`:14-25`). The resource lands at `qrc:/qt/qml/pg/gallery/resources/...` like `Mascot.qml:36`, and `qrc_resources` emits its own rerun lines, so no extra `rerun-if-changed` is needed. `tools/qmltest.py`'s bundle gets an `<file alias>` for it (`mascot_bundle` globs only `*.png`; the edit must pass `ruff format --check`).
- **One size:** 22 logical px for every cell of 66 px or more (the clamp 16..22 reaches 22 from 66 px up), with an identical integer `sourceSize` for every cell (one pixmap-cache entry; `import QtQuick` suffices, as `tst_viewer.qml` shows), and a pixel-snapped margin.
- **Whether `sourceSize` must be multiplied by `Screen.devicePixelRatio` is unverified**: Qt's image base has `devicePixelRatioForLoading()` (`qquickimagebase_p_p.h:50`), so it may scale already, and a manual factor would scale twice. A qmltest at `QT_SCALE_FACTOR=2` compares `implicitWidth` and `paintedWidth` and fixes the choice.
- **Fallback if `qsvg` is missing in CI:** `QtQuick.Shapes` with `PathSvg` (core QtQuick, no plugin, no rasterisation question; set aside only for lack of precedent).
- Colours: `badgeText` (`Theme.qml:87`) on `scrimBacking`.
- **This changes row 1.12.** Row 1.12 (`NTFS_MFT_SCAN_PLAN.md:30`) says "a cloud-with-slash badge in the bottom-right corner of the grid cell and of the viewer: the picked badge's shape ... with ☁ in `Theme.symbolFamily` and a diagonal bar ... (a rectangle, so no emoji font is needed)"; the badge it refers to is the `pickedBadge` of `ResultTile.qml` (`:141-159`). This plan makes it an SVG and, in the viewer, an info-line part (D3); step 14 edits the row.
- Cost accepted: sync apps use a cloud for online-only files (`OPEN_ITEMS.md:142`), so the two may look alike (Risks).

### D3: Viewer form

**Decided: option C, an icon part** in the Hud info line, in its `RowLayout` (`Hud.qml:162-222`), with no words and a tooltip. The line's marks are emoji parts joined by " · "; the chips are the key hints (`Hud.qml:98-139`).

- Neither `GridCell.qml` nor the Hud has a tooltip or `Accessible` today.
- **One shared tooltip item owned by `GalleryGrid`**, fed by the hovered cell's `HoverHandler`: a `Text` with `textFormat: Text.PlainText`, `wrapMode: Text.Wrap` and `width: Math.min(implicitWidth, N)` (`Text` has no `maximumWidth`; `qquicktext_p.h` in Qt 6.12.1 has `wrapMode` and `maximumLineCount` only). Not a `ToolTip` popup per cell: a Popup costs several KB, and a mount change can flip about 250 to 300 cached cells at once (20 visible rows plus `cacheBuffer: 1500`, `GalleryGrid.qml:94`). The Hud has its own.
- The note holds the user's drive label, so the attached `ToolTip.text` (`AutoText`, rich text) is **not** used.
- The badge's `Loader` is `asynchronous`.
- Each cell sets `Accessible.role` and `Accessible.description` (the grid cells have none today; `LogPanel` and `InboxPanel` are the precedent). The **selection line** is the accessible channel for "the whole library went offline" (no per-cell announcements), and the Hud icon has an `Accessible.description`, so a keyboard-only user can tell offline from unavailable.

### D4: `Entry` size

**80 bytes: `volume: u32` and `turns_queued: u32`** (core design). `WEB_CLIENT_DESIGN.md:1430-1433` ("Rejected: growing Entry"; it still says `Entry` is 56 bytes) is stale: it is reconciled in step 14, and is not used as an argument.

### D5: Consumers of the table

**Level-triggered and event-driven; healthy rows are never polled; a broken row on a mounted volume gets a failure retry.** There are two consumers that re-checked mount state on a timer: (a) the coordinator, below, and (b) the writer, whose design is step 13.

#### The fingerprint

`struct Fingerprint { guid: String, point: Option<Vec<u8>>, shows: Vec<Vec<u8>> }` is a `pub` type in `pg-platform` (`Clone + Debug + PartialEq + Eq`), built by `MountTable::fingerprint(root)` in step 3, so step 3 does not depend on step 6. It holds the volume's GUID path, the bytes of the one mount point `MountTable::full` picked for the root, and the sorted points of the volume that show the root's place.

- An offline volume has `guid = ""` and no point, so going from offline to online changes it.
- On Linux the GUID is always empty, so the GUID part of the full-read rule below is Windows-only.
- `root.volume()` is the serial for an offline volume too (`lanes.rs:133`).
- **The comparison is a predicate, not equality:** `Fingerprint::still(&self, cur: &Fingerprint) -> bool` is true when the GUIDs are equal and the stamped `point` is still among `cur.shows` (or both have none). `full()` picks the first of the volume's sorted points (`mounts.rs:136-137`; the sort is at `:86,180-182`), so with a root on F:, an added E: on the same volume would sort first, change the picked point, stop the lane and re-probe the root although F: is still mounted. The predicate keeps that answer valid: an added letter elsewhere on the volume changes nothing (the test adds the letter on both sides of the sort order).

#### The coordinator's probe state

Step 6 adds the level-triggered half and **keeps `PLACE_TTL`**; step 12 removes the TTL.

- `struct Probed { place: Place, stamp: Fingerprint, at: Instant }`. `at` stays through step 6, because `wanted` and `due` use it while `PLACE_TTL` exists (`coordinator.rs:84,95`); step 12 removes it. `Probe` stays `Default`, since `Registry` derives it (`:102`).
- `struct Probe { answer: Option<Probed>, stale: bool, running: Option<Instant>, retry_at: Option<Instant>, attempts: u32, refused: Option<Fingerprint> }`. `attempts` is per root, bounded by the number of roots.
- `wanted(cur, now) = running.is_none() && (answer.is_none() || stale || !answer.stamp.still(cur) || retry_at.is_some_and(|t| t <= now))`. **Not** `retry_at <= Some(now)`, which is true for `None`.
- **`spawn_probe` clears `retry_at`.** `due()` returns the running probe's `PROBE_DEADLINE` **only while a probe runs**, and `retry_at` **only while none runs**. Otherwise a running or hung probe with a past `retry_at` makes `next` zero, and `waker.wait(Some(0))` returns at once, round after round. These are the only sources of the coordinator's `next`, besides the `RETRY_AFTER_FAILURE` fallback (`coordinator.rs:918`).
- **`stale` is a mark with a time.** A hook's mark made while a probe runs must survive that older probe's answer, so the mark stores the instant it was made, and an answer clears it only when its probe started after the mark. Every hook that marks also calls `wake_coordinator()`.
- The snapshot is taken **on the coordinator thread in `route()`** and passed to `spawn_probe` (today it is read inside the probe thread, `:638-645`), so the stamp is exactly the table `probe_place` used.

#### Lanes are level-triggered

- Each root's stamp is kept in `Inner` behind a mutex (the `set_volumes` precedent, `inner.rs:133`; `Lane` is `Clone`, and `all()` clones it on every progress poll, `:245-269`).
- A stamp is recorded **only when a root newly joins a lane**, not on every round: that would write an old answer's stamp back over the current one that the stop section stored, and the next comparison would stop the lane again while the probe still runs. It is taken from **the probe answer's stamp, not the current table**; a root with no answer yet gets the current one.
- Within `route()`, assignment (the shrink included) comes first, then the comparison for the roots that remain. `route()` compares the stamps with the current snapshot on every coordinator wake and, **under the registry lock and in the same section**, requests the stop of a lane whose stamp no longer holds (`lane.inner.ctl.request_stop()` and `lane.service.wake()`, as `stop_scans_under` at `:354` and `wake_all` at `:377` do), stores the current stamp (otherwise every later wake preempts the lane again), then marks the root `stale`.
- The lane's own `VolumeSet` is not used for this: `lane_volumes(single=true)` is `VolumeSet::All`, which contains every volume.
- A preempted scan is resumed (`Preempted`, `lane.rs:157`; `push_front_scan`, `passes.rs:233-236`).
- `Lanes::mounts_changed()` is just `wake_coordinator()` (`:295`, private to the file; the method lives next to it).

#### A running full read is not interrupted

`NTFS_MFT_SCAN_PLAN.md:1088-1098`: a non-resumable 7.8-minute read must not restart. While a lane runs a `FullRead`, only its own volume going `Offline` or `Unavailable`, or changing GUID, stops it; other differences are recorded silently.

- **The rule covers every path that stops a lane, not only the stamp comparison.** `assign_lanes` stops a kept lane whenever its volume set changes (`coordinator.rs:581-584`: a single lane on A running a full read, plus an unrelated root B turning `Mounted`, gives two lanes and `Only({A})`). A probe past `PROBE_DEADLINE` gives `Place::Unknown`, which makes `plan()` collapse every lane into one (`lanes.rs:42-49`) and `retire()` stop the others (`:611`). Both are guarded by the same "this lane is in a non-resumable read" test.
- **`FullRead` does not exist in `crates/` yet** (only in the MFT plan), so step 6 adds the seam the rule needs: an `Inner` field naming the volume a lane is reading non-resumably (set by the scan when it begins one, `None` otherwise), and a test hook that sets it. Until the MFT plan lands nothing sets it, and only the test exercises the rule. If that is judged too speculative, the rule moves to the MFT plan (the user's call).

#### Broken answers and pending scans

- **A broken answer sets `retry_at` from `Backoff(attempts)`.** Broken means `Unknown` (a non-NotFound error, a `drives.of` failure, the spawn-failure fallback at `:481`), or `Unplugged` on a **mounted** volume (a root folder deleted or renamed). An `Unplugged` root on an **offline** volume has no retry: its fingerprint changes when the volume returns.
- **The pending-scan rule.** `route()` re-asks a root only for a scan **newly requested** since its last answer, or when `answer.is_none()`, `stale`, or `retry_at` is due. **Never for a scan merely re-pushed into `reg.scans` by `route_scans`**: re-asking on every pass would, with an offline root and a queued scan, be a probe, a wake and a probe at CPU speed. "Newly requested" is a per-path **fresh set**, filled by `request_scans` and consumed when that root is probed, kept apart from `reg.scans` because `route()` takes every queued scan each round. A global counter would make every held root look new after a click on any root.
- **"No fresh answer" means `answer.is_none()` only while no probe is running.** A scan for a root whose probe hangs is held in `reg.scans` until the probe's own `PROBE_DEADLINE` answers `Unknown`, which sets `retry_at` (otherwise `unrouted(true)` would stay false forever).
- **The `on_failed` hook.** `on_failed: Arc<dyn Fn(&[Location]) + Send + Sync>`, capturing a `Weak<Lanes>`, is passed to `Inner::new` (`inner.rs:52`; the second caller is `runner.rs:610`) through `spawn_lane` and `assign_lanes`. Those take `&self` today (`coordinator.rs:530,626`) and become `self: &Arc<Self>`, as `route` is (a signature change of step 6). The hook is called **with no `inner.scans()` guard held** (`stop_scans_under` takes the registry, then `scans`, `:347-352`). It carries two things: a lane's failed round (`ScanError::Failed`, unreadable files) marks its **mounted** roots `stale` (keeping the answer: clearing it would make `plan()` leave the root out and retire a single-root lane, `lanes.rs:41-67`, `coordinator.rs:599-622`); and the `VolumeOffline` hand-back (step 6).
- **The shrink moves scans back.** When `assign_lanes` shrinks `lane.roots` (`:569`), the scans and busy entries of the removed roots are moved back to `reg.scans`, and `assign_lanes` returns them, so `route()` chains them into the round's `pending` before `route_scans` (which handles only `pending`, `:436,518,840`). Otherwise they would wait for a coordinator wake that nothing issues once the timer is gone; today `finish_retired` wakes it (`:889`).

#### Snapshot holders and safety nets

- Snapshot holders to cover: `passes.rs:118,194,309,341,416,458,530` (`:194` is the scan itself), crop at `coordinator.rs:730,768`, `crop_ctl`, the crop and cut jobs (they check size and time per file, `crop/lib.rs:241,335`), and the writer's `tick_prober`.
- **The `VolumeChanged` scan guard stays after the TTL goes** (`MOUNT_POINTS_PLAN.md:86,172`, `NTFS_MFT_SCAN_PLAN.md:769`): it is the safety net for a missed event.
- `IMPORT_FAILURES_PLAN.md`'s `io_attempts` and its "folder present" tiebreak count the I/O errors in the window between an unplug and the table update (`DECODE_ONCE_PLAN.md:1087`). That window shrinks from the 15 s TTL to the event latency, but it is not zero.
- **No periodic coordinator wake remains after step 12:** a root added by another process (driver or CLI) gets a lane only at this process's next wake (Risks).

#### Why the TTL goes

`Probe::due` shows that `PLACE_TTL` is a timer. The recorded history: `RETRY_AFTER_FAILURE` was split out of `PLACE_TTL` in commit `94c4dec0` (the TTL had doubled as the failure retry); SEC-131 is a mounted volume misread as unplugged (now a backing-off retry instead of a 15 s loop); `ROOT_RECHECK_SECS` came in `8689275a`. `git log` records no staleness-caused data loss or spin for the mount table. Whether the 15 s probe wakes a parked drive was not measured as a whole (Step 1 ran its three device calls on a standby WD: none woke it).

### D6: The worker, the reader and `add_folder`

A VHD attach produced four events across a 10 s diskpart script: one read per event would read four times, hence one coalescing worker. A worker iteration is bounded at 2 x 5 s. On `App::stop` the library's `JOB_STOP_WAIT` already adds up to 10 s (`library.rs:283,285`), which is why the mount stop budget is its own, and small.

#### Start sequence

In `app::open`, before `open_catalog` (`app.rs:111`; the only consumer of the table there is `Prepare.mounts`, `rebuild.rs:1286`, so `open_catalog` takes an `Arc<MountTable>` snapshot and nothing more):

1. create the `Hint`;
2. register the source (its sink unions into the `Hint` and wakes through `svc` once that is set);
3. do **one synchronous read**, after `attach_log` (it takes the `Hint` first; bounded by the deadlines, worst case 2 x `READ_DEADLINE`);
4. start the worker, wrap it in an `Arc`, **set `svc`, then issue an unconditional `wake()`**. That closes the window in which an event arrives before `svc` exists (`Service::start` begins already woken, `service.rs:87`).

The first recording of records and GUIDs runs on the first wake after `attach`.

#### The reader

- **`SystemReader` has injected `listing` and `identify` closures and a `with_deadline(Duration)`**: the seam the deadline tests need. Parallelism is proven with barriers in the closures, not with wall-clock time.
- **The whole listing runs on a detached thread with a deadline too** (`FindFirstVolume`, `GetVolumePathNamesForVolumeNameW`), with **at most one outstanding listing**. `label()` moves out of the listing into the identity read (`mounts.rs:314-330,374`).
- **Each mount's whole identity read runs under one deadline**, `READ_DEADLINE` (5 s, a constant of its own in `pg-platform`: `PROBE_DEADLINE` is private to `pg-library`, `coordinator.rs:47`), **in parallel across mounts**.
- Detached threads cannot use `thread::scope` (it joins a hung thread), so they run `'static` closures started with `thread::Builder` (a spawn failure marks the volume unready; `thread::spawn` would panic), report over an mpsc `recv_timeout`, and write their results into a shared `Arc<ReaderShared>`: the cache, the in-flight set and the late-finish hook. The `Dir(HANDLE)` is not `Send`, so only the serial crosses back.
- **The late-finish hook is a list, `Mutex<Vec<Weak<dyn Fn() + Send + Sync>>>`, not a one-shot `OnceLock`.** The process-wide `ReaderShared` is shared by every `System` instance, and a second `MountWatch` in one process (tests, the driver) could not install its own hook: its late reads would wake only the first, possibly stopped, service. `pg-platform` cannot name `Service` (`tools/crate-layers.txt` has `platform: env model`, and `jobs` depends on `platform`). Each `MountWatch` keeps the `Arc` of its own closure (capturing a `Weak<Service>`: a strong `Arc` in the body's own state would be a cycle) and registers a `Weak` of it; a late finish calls every live one and prunes the dead. A read that finishes between the synchronous first read and the registration is covered by the unconditional `wake()` after `svc` is set.
- **At most one outstanding read per key, with an epoch.** The in-flight set is separate from the cache, and **eviction never clears it**: a hung read on a vanished mount never returns, so there is one leaked thread per distinct hung key; on Linux every remount is a new key, hence a **global ceiling of 32 outstanding reads**, over which a volume is marked unready without spawning.
- **Eviction bumps the key's epoch, and a late result is stored only if its epoch is unchanged and its key is in the latest listing.** Otherwise a hung read on a volume that was unplugged, reformatted elsewhere and replugged would write the old serial back after the eviction, and the replug would be a cache hit with it.
- A dirty mark that arrives while that key's read is in flight is kept (`redo`), and the read re-runs when it finishes: a reformat's `DISMOUNT` then `MOUNT` would otherwise cache the pre-format identity.
- **A read that finishes after its deadline sets `REBUILD` and wakes the worker.**
- **`SetThreadErrorMode(SEM_FAILCRITICALERRORS)` is the first statement of each helper, listing and read thread.** No `SetErrorMode` or `SetThreadErrorMode` exists in the repo today, and a process-wide `SetErrorMode` would be new behaviour for Qt, the codecs and every child process. Feature `Win32_System_Diagnostics_Debug` (root `Cargo.toml:71`).

#### Failure retries

**One `Backoff { base 5 s, cap 60 s }`** in a new `backoff` module of **`pg-platform`**, moved from `failure_backoff` in `library/src/lane.rs:58`. It lives in `pg-platform` because `pg-library`, `pg-jobs` and `pg-app` already depend on it, whereas the Windows helper thread in `pg-platform` cannot import `pg-jobs` (`platform: env model`; `jobs: model platform span spill`). Users: the reader's whole-read retry, the per-link registration retry, the bounded arrival retry, and the coordinator's `attempts`. No jitter; it resets on success; a permanent error is terminal, not retried.

- **A whole-read failure** keeps the previous table, merges the `Hint` back, schedules the retry, and posts a state notice once per failure streak, **resolved by the next successful read**.
- One volume's name error (`listed()` fails the whole read today, `mounts.rs:325-328`) makes that volume unready instead.

#### Headless runs and tests

A `MountsSource::System` instance shares a **process-wide `ReaderShared` cache**: one identity read per volume per process, as `Mounts::system()` is one read per process today. `Setup` for driver tests can override the source to `Fixed`.

#### `add_folder`

- `LibraryService::add_folder` (built with the mounts at `library.rs:418`) no longer refreshes the table.
- **Step 4 makes `add_path` a job.** `add_path` (`desktop-library/src/library.rs:360-361`) is a GUI-thread invokable that sets GUI state afterwards; it now starts a named thread that runs `add_folder` and `pump::deliver`s the result back.
- After a `locate` failure **because the volume is unknown** (not for refused path kinds), the job requests a read and waits on its ticket **with a deadline**, outside `with_catalog` (the job must not hold a pooled catalog connection while it is parked; the pool itself holds nothing across the closure, `pool.rs:25-35`). `stop` releases the wait, and it **never happens when the config is `Fixed`**.
- A `Failed` ticket result reports "could not read the drives", not "no volume".

#### Stop

`MountWatch::stop` is idempotent, with the budget `MOUNT_STOP_WAIT` (1 s) for the source and both workers; the reader abandons detached reads. It runs **first inside `App::stop`, at the head of `shutdown()`, and in its own `Drop`** (`app.rs:293-303`): `Drop for App` returns early when `shut` is set, tests do `shutdown(); drop(app)`, and `App::open` can return `Err` after `start`.

### D7: Identity reads and disk wakes

**The listing is cheap; the identity read is per volume, cached by instance.**

- `SystemReader` splits the **listing** (Windows: `FindFirstVolume`, `FindNextVolume` and `GetVolumePathNamesForVolumeName`, one entry per volume with all its points; Linux: `/proc/self/mountinfo`, one entry per mount line, merged later by `MountTable::new`) from the **identity read** (the root open, `FileIdInfo`, the label, the filesystem; the cached entry also stores the label and, on Linux, the `st_dev`).
- **Windows opens `\\?\Volume{guid}\` for the identity read, not a mount path.** `read_system` today opens `points.first().at` (`mounts.rs:239-250`), which follows junctions and mount points: a letter or folder mount reassigned between the listing and the open would cache another volume's serial under this GUID until that volume's own event. The volume path is tied to the volume, works for volumes with no mount point, and avoids long-path issues. An entry is cached only if the open succeeded.
- **The cache key is the volume instance.** Windows: the volume GUID path. Linux: `(mount id, device, root, point, fstype, source)` as **bytes**, from `parse_mountinfo` extended past fields 4 and 5 (`points.rs:37-46`). The optional fields are variable in number, so the parser splits at the first standalone `-` field at index 6 or later, and never uses `nth()`. The existing parser is byte-based, and the kernel escapes space, tab, newline and backslash. Mount ids are reused after umount, so an umount, mkfs and mount between two reads can leave an identical key with a new UUID; the key also carries `maj:min`, the source and the point, so only a coalesced remount can hit that, and no `statmount` dependency is taken.
- **A volume is re-read only when it is new (a cache miss), when its own key is in `identify` (its event fired), or at start.** **An unready entry is retried only on its own key's event or on the backoff, never on a relist.** `Z:`, an optical drive, a locked volume and a hung NFS mount are permanently unready: re-opening them on every resume or `add_folder` would spin discs and delay a new USB volume's badge by 5 s.
- **An entry the latest listing lacks is evicted.** A USB disk reformatted elsewhere keeps its GUID but gets a new serial; without eviction its replug would be a cache hit with the old identity.
- **On Linux a cache hit is valid only if the line's `maj:min` equals the entry's device.** A line covered by a later mount at the same point has no identity of its own (opening the path would return the covering mount's), and is re-identified when the lines at that point change.
- **Only block-backed filesystem types reach the identity read on Linux:** `ext*`, `xfs`, `btrfs`, `f2fs`, `vfat`, `exfat`, `ntfs*`, `fuseblk`, `udf`, `iso9660`. `nfs`, `cifs`, `fuse.*`, `9p` and the rest go straight to `refused` without a syscall: they can hang in D state and never produce an identity.
- **`autofs` points go to `refused` with `Refusal::Automount`**, decided by fstype before `pseudo()` or any syscall. Today `pseudo()`'s `statfs` triggers an `x-systemd.automount` mount at start (`mounts.rs:247,280`), a wake the plan does not repeat. Such a volume reads offline until something else mounts it, and an idle-timeout expiry flips it offline and stops its lanes (intended; Risks).
- **A resume or an unmapped event re-reads the listing only.**
- The table is rebuilt from the cached records on every read: `locate`, deepest-mount precedence, merging and the shared-identity refusal are global. Shared identity is decided in the post-loop `found` check of `read_system` (`mounts.rs:266`), not by a `claimed` map.
- **Linux identity** is `FS_IOC_GETFSUUID` (kernel 6.13 and later; older kernels return `ENOTTY`; the ioctl number `0x80111500` is consistent, the release not confirmed), then the udev database file `/run/udev/data/b<maj>:<min>` (a file read, no device touch), then `statfs` for ext only (`dir.rs:811-870`). Without udev (containers) every non-ext volume is refused.
- **The same udev record carries `E:ID_FS_LABEL=`, which the reader takes as the Linux label**, so Linux drives have names; labels are empty only without udev. The udev path becomes injectable for tests (`dir.rs:839` hard-codes it today).

*Why this shape.* Re-opening every mount's root on every event (an earlier revision) costs wakes. The measurement behind "0 spin-ups" is one NTFS spinning disk, one run each: the Exos (E:, serial 3482599315991259380), SMART `Start_Stop_Count` (ID 4) read twice while awake because it lags one read; the control gives 0, and the full `read_system()` and the enumeration calls alone give 0 spin-ups (`settled_refresh.txt`, `settled_control.txt`, `enum_settled_exos.txt`; the first run matched 0 tests). Step 1 added the WD (no wake from the access-0 open, the missing-path query, the root query or an identity read); the Toshiba was inconclusive. Other calls can touch a drive or the network: `GetVolumeInformationW` on an optical drive with a disc; `GetVolumePathNamesForVolumeName`, which the mount manager may satisfy by validating the host folder's back-pointer; and the root open, a file-system open that is quiet only while NTFS has the root cached. exFAT, ReFS, optical and removable media are unproven. `GetDevicePowerState` is not a spin check.

*The cache's hazard* is a quick reformat that keeps the GUID and changes the serial; `DISMOUNT` and `MOUNT` are registered for exactly this. Measured in Step 1: a reformat (NTFS, exFAT), a label change, a detach and reattach, and `Set-Disk` offline and online all keep the GUID; a bit-identical clone attached beside its source gets a new GUID with the same NTFS serial, so the GUID-keyed cache separates them, and the pre-existing serial merge (D8) is real here. A GUID path is "permanently identified with the volume" (mount manager docs), but the catalog's `volumes.guid_path` is only "as last read" (`baseline.sql:287`). `Win32_Volume.SerialNumber` is the low 32 bits of the catalog's 64-bit serial (`NTFS_MFT_SCAN_PLAN.md:717`), so the two are never equal. A catalog-first GUID cache (revision 5) is wrong: it cannot exist before the catalog opens.

### D8: Refused and unready volumes

**Three states, attributed by GUID, never a global degrade.** Online; offline (the volume is in no mount); **unavailable** (mounted but unreadable: a locked BitLocker volume, a drive not ready, a hung open, or on Linux a shared identity). The badge shows for offline and unavailable, with a different tooltip each.

- **Attribution.** An unready mount has no serial, so it is matched to the records through **its volume GUID path** (`listed()` returns it for every volume): GUID to id to serial. The GUID comes from two sources:
  - the catalog's `volumes.guid_path`, written today only by rebuild (`rebuild.rs:1297,2018`), so it is empty in every existing catalog until `MountWatch` records it. **A new `Catalog::volume_records()` reader returns it.** The existing `Catalog::volumes()` (`work.rs:314`) is a different, older reader of the volumes that hold files, kept for its callers (its doc comment is checked and corrected at implementation); `volume_labels()` gives serial and label only and stays for `crop/lib.rs:157`;
  - an **in-memory GUID-to-serial `BTreeMap` from earlier successful reads this session**, with an entry inserted only when the serial is in `VolumeRecords` (`HashMap` is disallowed, `clippy.toml`; bounded by the catalogued volumes, so a device presenting a fresh GUID per enumeration cannot grow it). It is used only to mark unavailable, never online.
- A GUID the records lack affects nobody. Two serials sharing one GUID are both unavailable.
- **A serial that has any mount is online, whatever the unready list says**: an unready mount's GUID that matches a serial also present in `mounts` by another path cannot mark it unavailable. `Unavailable` applies only to a serial with no mount.
- **FAT32 and virtual file systems** fail `FileIdInfo` (`dir.rs:507-510`) in the same `Err` branch as a locked volume. That is harmless, because attribution needs a catalog GUID match.
- **Measured (Step 1):** a locked BitLocker volume keeps its mount point (`H:\` is still listed) and its identity read fails with `0x80310000` (FVE locked): that is *unavailable*. Unlocking by letter or by GUID path fires `MOUNT` and `FVE_STATUS_CHANGE`, so the identity is re-read on the volume's own key, and an "unavailable" badge does not outlive the unlock. Locking fires `LOCK`, `DISMOUNT`, `FVE_STATUS_CHANGE`, `UNLOCK` and `MOUNT`.
- **`refused` gets reasons.** It has none today (`MountTable.refused` is `Vec<RulePath>`, `mounts.rs:47`; the reasons exist only as trace lines at `:254,258,269`). Step 3 makes it `Vec<(RulePath, Refusal)>` with `Refusal::{Error, Shared, Automount}`.
- **Shared identity.** Windows cannot produce one (`Lister::device` returns `None`, `dir.rs:555`): two cloned volumes with equal serials are not refused but merge in `MountTable::new`, a pre-existing gap. Linux can, and **btrfs subvolumes** (distinct `st_dev`, one UUID) are all refused by `mounts.rs:266-271`, so no btrfs volume can be catalogued today. Merging them by UUID with the root field is a possible later change.
- A Windows volume with no mount point is skipped (`points.first()`, `mounts.rs:239`) and reads offline: correct, since no path reaches it.
- **Which code uses what.** `full() == None` stays the test for "can a path be built": the scan refusal (`scan/run.rs:48`), crop (`crop/lib.rs:145,282`), `holds.rs:37`, `full_bytes`, `probe_place`. **`status_of` is the test for "why, and what to say or park"**: `path_of` (`catalogs.rs:20-24`), the writeback `offline()` text (`writeback/lib.rs:1025`, `file.rs:112,114`), the prober and `folder_away` (`prober.rs:126-128,143-145`, `lib.rs:609-611`), and the badge.
- **The unready entry's retry:** on its own key's event or on the shared `Backoff` (a per-key attempt count, bounded by the number of unready mounts), never on a relist. A test covers the backoff arm.
- **The three-state type for the model** (`code()`, R-1) is added in step 9 with the legend.
- **Display.** `ShowLocation::show` for an offline volume calls `rules.display_location`, which prints the serial in hex (`mounts.rs:160`). `PathRules` cannot see names, so the table's own `show` builds `[name]place`, with the name sanitised (D16).

*Rejected:* "every absent volume reads unavailable while any mount is unattributed" (an earlier revision) would be permanent on this machine. `MOUNT_POINTS_PLAN.md` work package 7 derives "volume absent" a second time as `RootState::{Present, ChangedVolume, Absent{label}, Gone, Unknown}` (not built); it becomes a function of `status_of` plus the probe answer. Its rule that a drive with no media is `Absent` (`:122`) has no `status_of` answer yet: an empty card-reader slot may read `Unavailable` (not measured; no card reader here).

### D9: `gallery::post` from non-GUI threads

**Confirmed and systemic; fixed first, in its own commit (step 0).** `MODEL` is a `thread_local!` (`desktop-gallery/src/gallery.rs:36`), `None` off the GUI thread, so `post` logs "a command reached the grid model before it was made" and drops the work.

- Of the 17 `post` call sites, 14 run on the GUI thread (13 in `shell.rs` `execute`, and one in `fn size`, `shell.rs:942`). Three run off it:
  - `edits.rs:108` (`turned_read`, on `catalog-reader`, `app/src/reader.rs:211,274`);
  - `gallery.rs:95-97` (`details_delivery`, in the `Session::details` callback, `gallery_state.rs:233-245`, run by `Session::submit` on `catalog-reader`; verified: the file's details answer is dropped too);
  - `desktop/src/lib.rs:245` (`fit_outcome`, from `load_image` on an image-provider thread, `desktop-search/src/providers.rs:240`): the viewer's fit outcome and `viewedFitError` never update.
- The logs hold 1,004 drops over 17 sessions (296 on `catalog-reader`, 708 on unnamed threads; not re-read).
- **Fix per caller, with the repo's own pattern.** `details_delivery` (`gallery.rs:95`) and `request_turned` (`edits.rs:108`, `&self`, so `Threading::qt_thread(&self)`) capture `self.qt_thread()` and deliver with `pump::deliver(&model, ..)`, as `model.rs:111` and `edits.rs:33` do (`CxxQtThread` is `Send + Sync`, cxx-qt 0.10 `threading.rs:88,92`; the `DetailsDelivery` closure is `Arc<dyn Fn + Send + Sync>`).
- **`fit_outcome` gets a sink slot in `desktop-core`:** `fit::set_sink(Option<Arc<dyn Fn(FitOutcome) + Send + Sync>>)` and `fit::report`, over a `Mutex<Option<..>>`, with the **`FitOutcome` type (`providers.rs:196`) moved into `desktop-core`** (`desktop-search` depends on `desktop-core`, `Cargo.toml:19`, and `desktop-core` already depends on `pg-model`: no cycle; the only other users are `desktop/src/lib.rs:244` and the doc at `desktop-search/src/lib.rs:5`). The model's `initialize` installs `move |o| deliver(&thread, ..)` directly (the sink goes through neither `post` nor the `MODEL` thread-local) and **uninstalls it (`None`) at drop** (live reload re-creates the model, `cpp/live_reload.cpp:167-181`). This removes the glue at `lib.rs:242-246`.
- **Loud, not silent:** `post` off the GUI thread logs at `error` with the thread's name. No `debug_assert!`: README rule 8 allows only an `assert!` with a named invariant, `unreachable!` and `expect`. A failed `queue` is ignored, as `pump.rs:30-35` documents.
- **Test:** the slot's delivery is a Qt-free function, tested directly; the real thread hop uses the `qt_thread.rs` seam in `pg-desktop`.

### D10: Grid read cost

**A `folders` join selecting `fo.volume`.** `folders.volume` is `NOT NULL REFERENCES volumes(id)` (`baseline.sql:317`), and is canonical; a place's volume can differ from its directory's, so not `files.volume`.

- **No `volumes` join is needed:** one primary-key lookup per link.
- Written as the one text `CROSS JOIN folders fo ON fo.id = l.folder_id` in a `grid.rs` macro, and used in **all three FROM shapes**: `grid_sql` (`SCOPE_FROM` is `mfolders mf -> links l -> files f`, `scope.rs:12`, shared with the facets and counts, which stay untouched; the new join comes after it and before the `LEFT JOIN`s), and `grid_entry` and `grid_entries` (`links l JOIN files f ...`, `grid.rs:118,135`, with no `SCOPE_FROM`). A plain `JOIN` would let the statistics-free planner place `fo` first.
- `fo.volume` is **appended last**, at index 22 (the macro has 22 columns, 0 to 21), so `SORT_COLUMN` goes from 22 to **23** (`read/grid.rs:36`).
- **Semantics:** `fo.volume` is the volume of the link's *library folder*. `Location::child` and `descendant` keep the root's volume (`model/location.rs:78-86`), the walker builds every folder location from the root (`scan/place.rs:29`), and `baseline.sql:519-520` says the folder's volume "differs from the file's under a followed link". The badge therefore means "the place is reachable" (core design).
- **FK integrity:** the inner `CROSS JOIN` drops a link whose folder row is missing, which cannot happen while foreign keys hold. State it; no `LEFT JOIN`.
- **Plan assertions:** the existing ones at `read/tests.rs:781-787` cover only `grid_sql` and stay (`!contains("SCAN v")`). For **all three** statements, assert `SEARCH fo USING INTEGER PRIMARY KEY`, no `SCAN fo`, and that `fo` follows `l` and precedes the `LEFT JOIN`s.
- **Cost estimate (mine, unmeasured):** about 0.3 to 0.6 µs per link, about 30 to 60 s of added CPU on a full 97.5 M list. "Cache-resident" is an assumption: the `folders` rows are wide (path and name blobs, `baseline.sql:313-326`; 559,138 rows, on the order of 100+ MB of pages competing in the 256 MiB grid cache, `BOUNDED_MEMORY_PLAN.md:334`).
- **The benches.** `list.*` benches exist (`docs/perf/baseline.json:6-10`, `bench/benches/ir/catalog.rs:112-136`), and `perf_check.py` defaults to a 1% tolerance. The benches total about 30 M Ir, and I expect +4 to 8% on `list.all_*` and `list.folder_recursive`. **Decide `--update` or a `--budgets FILE` before the commit** (`docs/perf/budgets.json` belongs to a closed milestone); run in the pg-dev container against the committed HEAD.
- **The gate for the fallback.** Ir cannot see page-cache misses, so the gate is a timing of `grid_sql` on a large synthetic catalog (generated, in a scratch home), or a read-only timing on the real catalog if the user asks for one. The real catalog is never copied or touched unasked.
- **Named fallback if the measurement fails:** a denormalised `links.volume` with the FK `(folder_id, mid, volume)`. It needs a new `UNIQUE(id, mid, volume)` on `folders` beside `UNIQUE(id, mid)` (`baseline.sql:323`) and `ON UPDATE CASCADE` like the existing child FK (`:402`); a folder's volume is immutable because `path_key` leads with the serial. The costs: one rebuild of existing catalogs (the baseline is edited in place before release); the link write sites (`lifecycle.rs:799,950`, `pair.rs:1350`, `rebuild.rs:2337`, and the production flush `writers.rs:66`, `FLUSH_LINKS`) **and the `TAKE_PLACE` update at `pair.rs:996-999`, which moves a link's `folder_id` and `mid` and so must move `volume` with them**; and about 100 to 200 MB at 97.5 M links (volume ids are small integers: one or zero payload bytes in SQLite's record format).

### D11: Windowed verification

Offscreen screenshots, plus one windowed VHD attach and detach with the user's OK first. It ties to row 1.13 (`NTFS_MFT_SCAN_PLAN.md:31`, "Screenshot check, Needs app run (ask first)"). The offscreen platform has no HWND, so it cannot receive device notifications.

### D12: Records, names and wording

- **`MountWatch` owns `VolumeRecords`** (id, serial, label, GUID), loaded by `Catalog::volume_records()`.
- **`Catalog::name_volume` is reworked** (`roots.rs:157`; dead today: an `UPDATE` only, no caller, its row-value `IS NOT` guard untested):
  - the label becomes an **`Option`**, because unreadable is not empty: Windows `label()` returns `""` on any `GetVolumeInformationW` failure, and the unguarded `SET label = ?2, guid_path = ?3` would erase a stored name or GUID. The rebuild's own upsert guards with `CASE WHEN excluded.guid_path <> '' THEN ... ELSE guid_path END` (`rebuild.rs:1297-1300`), and so does this;
  - it **runs inside `write_transaction`**: every other writer takes the per-file FIFO gate and records the hold, and a bare `conn.execute` competes only through SQLite's busy handler and can fail with BUSY for up to 5 s under back-to-back flushes. The records worker treats BUSY as retry-later, with no notice;
  - it **returns the number of rows changed.** A volume row is created only by `volume_id` at the first location or file write (`types.rs:99`), with an empty label and GUID, and an `UPDATE` on a missing row changes nothing. The worker compares against the reloaded `volume_records()`, not a memo, so it retries once the row exists;
  - it is called **only when the in-memory record differs**, and only in the `Keeper` role: the read-only roles `Grid`, `Watch`, `ThumbReader` and `RootsReader` never write;
  - a test covers the guard.
- The tooltip names the drive from the records; on Linux the label comes from udev (D7).
- `MountTable` carries the offline names (serial to label), so `volume_name`'s `[serial]` fallback (`mounts.rs:144-153`) and `show` (D8) are replaced for the folder tree (`folders.rs:150`) and the notices.
- **Two records with the same label get a disambiguator** (the serial's last 4 hex digits) in tooltips, the tree and the `volume_names` join, which would otherwise read "Photos, Photos".
- **The words are made in `desktop-gallery`** (core design), as new `ui-` keys (a `ui-` id cannot reference the `[volume-offline]` selector variant, `text.ftl:117-145`):
  - offline, with the drive name and without;
  - **unavailable ("locked or unreadable"), with the drive name and without**;
  - a plain **"offline" word and a distinct "unavailable" word for the selection line**. Not plural: `refresh_derived` formats a single `self.current` item through `pg_wording::ui(SELECTION_LINE, 0.0, info, symbol)` (`model.rs:425-440`), so the count is 0 or 1. Its marks are `Vec<&str>` (`:429`) and become `Vec<String>`.
- `pg_wording::ui(id, count, text, other)` has fixed arguments (`words.rs:57-63`), so **the drive name is passed as `$text`**, and the selection line's offline part comes from a new function (the special case at `desktop-shared/src/words.rs:199`, `SELECTION_LINE`).
- **Each new entry wraps `{ $text }` in literal U+2068 and U+2069** (Fluent isolation is off globally, `words.rs:33`).
- A `ui-` key needs a definition and a use. The test `the_qml_words_and_the_ui_entries_are_the_same_set` (`:191-224`) scans literal `pg_wording::ui("` uses; add the rest to its `used.extend` list, like `SELECTION_LINE`.
- **Naming:** "unavailable" already means other things (`ui-original-unavailable`, `ui-details-unavailable`, Yandex's `ui-mark-unavailable`), so state 2 is worded "locked or unreadable". Only `en` exists.

### D13: Test seams

- The `MountSource` fake and a test writer.
- `SystemReader` with injected closures and `with_deadline`; `Mounts::fixed`; `MountsSource::Injected` (step 4) for `App::open` tests with a fake source.
- The shared `Backoff` takes `now` and an attempt count (pure).
- **`Prober::tick` takes an explicit `at: Instant`** (it paces with the real clock today, `prober.rs:90`), and probe answers are gated by a channel, not by the 50 ms sleep of `let_answer()` (`prober.rs:243`). The writer's wait computation is a **pure `fn(next_probe, flights, next_tick, now) -> Option<Duration>`**.
- The Windows source's registration logic sits behind a **`Registrar` trait** (register, unregister, enumerate) with a fake, so the reconcile, the retry, the stop leak and the event-data decoding on synthetic buffers run unelevated and on both OSes.
- The writer-parking fixtures get a **Posix form** (`park_tree_on_disk` hard-codes `p\\f` paths and serial `D`, `fixture/state.rs:30,42-49`).
- Each model and UI handler is a Qt-free `fn(&mut State, event) -> Emit`, and **`FolderModel`'s drive logic becomes a pure `fn drives(&Snapshot, ..)`** (`folders.rs:148-150` calls `app::get()` directly today). `legend(&Snapshot)` is pure.
- **Elevated tests** (VHD attach, letters, folder mounts) are `#[ignore]`d and named `elevated_..._windows` (`runner.rs:653` precedent; CI never passes `--ignored`).

### D14: Injection and the single writer

**Inject the table; remove `Mounts::system()`; one writer.** Injection fixes concrete things the global cannot: the worker and the source cannot be stopped before `app::stop()`, and a fake source cannot be injected. ("Tests" alone is not a reason: `Mounts::fixed` exists. `places()` latching the first app's table, `desktop-core/src/app.rs:92-95`, is **not** a defect: `APP` is itself a process-wide `OnceLock`.)

- **`MountsSource`.** At step 2, `Config.mounts` becomes `MountsSource::{System, Fixed(Arc<Mounts>)}`. At step 4 `Injected(MountParts)` is added: a plain value `MountParts { source: Box<dyn MountSource>, reader: SystemReader }`, taken once in `App::open`, which starts a real `MountWatch` from it, so a test with a fake source runs the whole path (`add_folder`'s ticket wait and the registration-failure notice included). Only `Fixed` has no worker and no writer.
- `Config` derives `Clone, Debug` (`config.rs:15`), but `Config::clone` is never called: drop `Clone`, and write `Debug` by hand.
- `Config::from_layout` stays pure. **`in_home` stops delegating to `from_layout`** (`config.rs:53`) and defaults to `Fixed(Arc<Mounts>)` over `MountTable::unknown()`: a new constructor, landing at step 2 with `known` and its accessor; every volume reads online. `MountTable::empty` stays "known, nothing mounted"; today `Mounts::system()`'s seed is the unknown one, under the name `empty`. A `Fixed(unknown)` table makes `full()` `None` for every root, so a test that starts the library on `in_home` gets `Unplugged` roots and no lanes: such tests pass a known table.
- Tests that build `Config { mounts, ..Config::in_home(..) }` (`app.rs:361`, `images.rs:417`) wrap the value as `MountsSource::Fixed(mounts)`.
- Only `from_env` and `from_layout` use `System`. The driver builds its own `Config` through `from_layout` (`driver/src/lib.rs:197,211`), so it **does** start the real source; headless runs have no event loop and no pump, which is why `MountWatch` lives in `pg-app`.
- Tests that call `App::open(Config::in_home(..))` (`app.rs:389,399`, `listing_laws.rs:40`, `session_wal.rs:15`, `desktop/src/shell.rs:985,1030,1095,1128`) start no source.
- `open_catalog` (`library/src/lib.rs:82`; callers `app.rs:111`, `app/src/lib.rs:67`, `reader.rs:434`, `library/src/layout.rs:245`) takes the table snapshot and **always passes `Some`**. **`Prepare.mounts` stays an `Option`** (`Catalog::prepare` has 160 call sites in 46 files), and its `None` fallback to `Mounts::system()` at `rebuild.rs:1286` is deleted.
- **The carry check moves before the rebuild.** The fallback is reached only when `full_paths` is true (the old `folders` table has no `volume` column), and `rebuild.rs:1286` runs after `Phase::Start` has moved the catalog aside, so an error there leaves a manifest and a `.replaced` file that every later `prepare` resumes into. And `Some(MountTable::unknown())` passes a `None` check and silently drops the rows (`Locator` places nothing; only `copy:located-log` notes it). So **`Prepare::run` refuses, before `rebuild(conn, ..)`, when the old connection shows `folders` lacking `volume` and the table is `None` or `!known()`**. The resume path is guarded too (step 2). The test `an_earlier_layout_is_moved_aside_and_a_new_catalog_is_made` (`lifecycle.rs:1013`, `BEFORE_ORDER_KEY`) uses plain `prepare` on exactly this layout, and passes `Prepare::mounts(Some(empty))` as `rebuild.rs:2197` does.
- `Runner::start` (`library/src/runner.rs:98-110`) takes an `Arc<Mounts>`.
- **`pg_platform::testing::system_mounts() -> (Arc<Mounts>, MountsWriter)`** builds a `Mounts` over a **process-cached** table (a `OnceLock` in the testing module: one full `read_system` per process, not per test, which would wake spinning disks). It replaces the test `Mounts::system()` calls and the 3 VHD `.refresh()` calls (`runner.rs:681,693,714`).
- **`add_folder` at step 2:** `LibraryService::new` takes an `Option<MountsWriter>` (built with the mounts at `library.rs:418`, not by `App`), so the refresh keeps working until step 4 removes it. A `Fixed` source has no writer, so `add_folder` no longer overwrites a test's fixed table with the system one (it does today).
- **The 20 `Mounts::system()` sites:** `config.rs:47`, `rebuild.rs:1286`, `runner.rs:114`, and the test callers `app/src/library.rs:800,909`, `point.rs:256`, `runner.rs:155,459,608,681,693,714`, `park_tests.rs:258`, `tests/lanes.rs:90`, `writeback/src/lib.rs:1079`, `thumbs/src/lib.rs:699`, `platform/src/testing.rs:135`, `library/tests/common/mod.rs:23`, `library/tests/writeback.rs:124`, `library/examples/scan_probe.rs:32`.
- `MountTable` equality covers every field: the mounts sorted (`new` does not sort them, so sort them), `refused`, the unready entries, the names, the overlay, `known`.

### D15: Actions on offline and unavailable items

From the product review. Offline scans mark nothing missing and write no rows (`scan/run.rs:48-55`; missing marks only when `complete`, `walk.rs:1437`; unreadable folders keep their rows, `walk.rs:619`, `roots.rs:250-253`), so nothing here is data loss: it is wrong words and silent states.

**One reachability answer, used everywhere.** Today "its drive isn't connected" is hard-coded in `app/src/catalogs.rs:20-24` (`path_of`), `writeback/src/lib.rs:1025-1029` (the write-status line), `writeback/src/file.rs:108-125` and `text.ftl:141,230,446`. On an unknown table (which lasts the whole session after a failed first read), `path_of` still says it while the badge reads online.

- A single `Reachability { Reachable, Offline(name), Unavailable(name), UnknownTable }`, computed from `status_of` plus `known`, **defined in `pg-platform` beside `status_of`** (`writeback` and `crop` consume it and depend neither on `pg-app` nor on each other, `tools/crate-layers.txt:57-58`; `catalogs.rs` in `pg-app` wraps it), drives all of them. The wording differs for offline ("not connected") and unavailable ("locked or unreadable"); an unknown table says "the drives have not been read yet".
- **Per action** reachable from a grid cell or the viewer (there is no context menu, drag-out, copy path, reveal, move, rename, delete or export):
  - **crop and cut** count an `offline` group of their own, and exclude offline files up front from "Cut borders from N files?" and "Save cropped copies (N)". Today crop counts them `missing` (`crop/lib.rs:252-255`, "no longer in the library") and cut counts them `skipped` (`:478-481`, "had nothing to cut");
  - **Find similar** (`desktop-search/src/yandex.rs:141-171`, which clears the panel first and then prints the raw `{err:#}`) is gated with a proper message before it clears anything;
  - **rating, verdict, fix, border mark and turn** stay allowed (they are durable in the catalog, and queued rotations are durable) and show a **"waiting for drive X"** state: not "failed", and not the Hud's progress-implying "— turning…" (`Hud.qml:216`). The write status line (a single slot, cleared by any later successful write while other jobs stay parked, `writeback/lib.rs:500-503`) is worded by the park reason: offline, away or unavailable;
  - **rescan and add-folder-again on an offline folder** produce a lane note or a notice (today only `tracing::info!`, `scan/run.rs:48-55`, swallowed at `passes.rs:260`);
  - **the viewer shows the cached thumbnail** when the original cannot be read. The grid already falls back to a smaller cached thumbnail (`images.rs:278-281`); the viewer's `full_image` → `decode` → `path_of` does not (`:332-381`);
  - `remove_folder` and Discard wait on a removal held for unfinished writes: they say why (offline, with the drive name) and keep waiting (`discard_temps` fails with the same text).
- **Recovery after the drive returns** is QML-side and covers every media kind (D3, step 11):
  - still images: cell thumbnails retry on a timer capped at 15 s (`GridCell.qml:190-202`), but Qt does not re-request an unchanged source after an error (`:184-189`), and the viewer's fit image has no retry;
  - **video**: `VideoSource.play` runs only when the file id or `playsVideo` changes (`MediaView.qml:73-81`);
  - **animation**: `AnimationPlayer.restart` fires only on sink, height or file-id changes (`animation.rs:103-116`). The animation puts the raw English error, path included, into the Hud (`animation.rs:126-130`, `MediaView.qml:134`); it gets the keyed wording.
- **Failed mark and badge:** a cell with an offline volume hides the centred failed mark and **stops its thumbnail retry timer until the state changes**. The timer otherwise runs every 1 to 15 s forever and logs a WARN each time (`providers.rs:244-251`), which also breaks the no-polling rule.
- **Failed files:** unreadable files on an offline drive are not recorded in the failed-files ledger (`thumbs/lib.rs:166-168,192`). The inbox's "files couldn't be read" notice is a separate, existing condition, and the badge duplicates it harmlessly.

### D16: Labels are untrusted text

- **One `display_label(&str) -> String`, applied at ingestion** (the OS read and the catalog load). It strips control characters (Cc), the bidi controls (U+202A to U+202E, U+2066 to U+2069, U+200E, U+200F, U+061C) and U+2028 and U+2029; collapses whitespace; replaces `\`, `/`, `[` and `]` (so a label cannot fake a path in `[name]place`); and truncates to 64 characters at a character edge. Lone surrogates already become U+FFFD (`from_utf16_lossy`, `mounts.rs:388`, today cut only at the first NUL).
- Isolation marks around `$text` in each `ui-` entry (D12). The tooltip and the Hud are `Text.PlainText`.
- **Logging:** labels and paths are logged with `?` (Debug), never `%`: the console layer's `{value:?}` does not escape a `%` wrapper's controls (`console.rs:100,108`).
- Look-alike letters cannot be filtered; the duplicate disambiguator (D12) is the mitigation.
- SQL is parameterised (`name_volume` uses `params![]`).
- **Same-serial spoof:** a volume crafted to carry a catalogued volume's serial reads online, and is rescanned once the coordinator is event-driven (the refusal covers only two at once, on Linux): Risks.
- Verified to hold: Fluent arguments are not re-parsed as message syntax, and the file log layer is JSON.

### D17: Shared registration API

**A shared registration API for the MFT doorbell and VolumeGuard**, from the cross-plan review: **`guard(handle, Arc<dyn Fn(GuardEvent) + Send + Sync>) -> Guard`** in `pg_platform::mounts::source::windows`, designed here and built when the MFT plan needs it.

- The MFT plan registers its directory handle (`NTFS_MFT_SCAN_PLAN.md:1108-1110`) and **closes it synchronously on `QUERYREMOVE`**, reopening it on `REMOVEFAILED` or the volume's return; its step-7 test requires the eject to succeed. `BOUNDED_MEMORY_PLAN.md:735` plans a VolumeGuard (`DBT_DEVTYP_HANDLE`, a message-only window) on the USN `wait_read` handle, with the test "a volume lock while a wait is armed".
- `MountWatch`'s callback only sets bits and returns success, so it cannot serve that: a queued close arrives after the query completed.
- The guard shares the helper thread, the reconcile rules, the never-unregister-in-a-callback rule and `catch_unwind`, but **its callback runs synchronously on the CM thread**: it may `CloseHandle` and `CancelIoEx`, never `CM_Unregister`. `GuardEvent` has `QueryRemove`, `RemoveFailed` and `RemoveComplete`.
- "The volume's return" arrives level-triggered through `Lanes::mounts_changed`.
- `MountWatch` lives in `pg-app`, and `pg-library` and `pg-platform` cannot call it, so the API sits in `pg-platform`.
- A second registration on the same volume is allowed at the OS level, and access-0 opens with share 7 take no share-mode part against the MFT's flush or raw read handles.
- Step 1 measured what the guard must handle: a directory handle or an overlapped volume handle held open makes `FSCTL_LOCK_VOLUME` fail with access denied (5), with or without a device registration on it (an open handle blocks the lock, a pending read is not needed for that); `FSCTL_DISMOUNT_VOLUME` still succeeds; `CancelIoEx` aborts a pending overlapped journal read (`ERROR_OPERATION_ABORTED`). So the guard must close the handle on `QUERYREMOVE`, not only cancel its I/O.
- Without this, the two plans would register twice with different mechanisms (`RegisterDeviceNotification` and a window, against `CM_Register_Notification`), and the headless driver has no event loop. The MFT and bounded-memory docs are rewritten to use it (step 14).

## Steps

The step numbers are the build order: each step is one commit (step 13 may be two) that compiles and tests alone.

### Step 0: `gallery::post` (D9)

`FitOutcome` moves into `desktop-core` with the sink slot; `details_delivery` and `request_turned` go through `pump::deliver`; the sink is uninstalled at model drop; the loud error log; tests.

### Step 1: the spike (done)

Every source was measured as the **unelevated** app would run it (`IsInRole(Administrator)` is False here); mounts were changed only through an elevated helper, on scratch VHDs unless marked. One machine. The outputs were saved in that session's scratchpad (`matrix_out.txt`, `lock_probe2_out.txt`, `clone_probe_out.txt`, `spin_probe_out.txt`, `toshiba_standby_out.txt`, `mountinfo_parse_check.py`, and earlier `event_probe_out*.txt`, `race_probe_out2.txt`); the unelevated read-only run's output was not saved. This step also landed this record.

#### Mount-manager and CM baseline (elevated, VHD via diskpart)

- CM volume and disk interface registration returns 0 and delivers arrival and removal, but **never** a letter or folder-mount change (three runs, one VHD).
- The mount-manager IOCTL is `CTL_CODE(0x6D, 8, METHOD_BUFFERED, FILE_READ_ACCESS)` = 0x006D4020. It fired on mount-point changes: a pair for the creation of a folder mount (epochs 49 and 50, the state final at the second), and one each for a letter assign (51), a letter removal (52) and a folder-mount removal (53).
- An attach is four events across a 10 s diskpart script (its own pacing makes the 5 s gaps). A detach produced no mount-manager change, only CM removals.
- `read_system()` looped 1,953 times across four folder-mount cycles and never returned `Err` (elevated; the `Failed` path was not exercised).

#### Unelevated, read-only

- The mount manager is closed for every access mask (D1).
- The seven volume links open with access 0 and register a device-handle filter with rc 0.
- The link-to-GUID mapping by PDO name works 7 of 7.
- (disk, partition) works on the links but returns a bogus success on `Z:`.
- `HKLM\SYSTEM\MountedDevices` is readable unelevated (45 values here), with `KEY_NOTIFY`.

#### Volume name events

- **First observer run** (device-handle registration on the arrival link, unelevated open with access 0): `GUID_IO_VOLUME_NAME_CHANGE` fired for a letter assign, a letter removal, the second folder mount's add and both folder-mount removals, each within about 50 ms of its step. The first folder mount's add preceded the registration and was not observed. `MOUNT` fired only on the letter removal (with `LOCK` and `UNLOCK`) and on detach (with `DISMOUNT`).
- **Folder mount with `Add-PartitionAccessPath`** (NTFS, no letter, registration live): the folder mount persisted across a detach and reattach (same GUID and mount path). The event came for the first add about 8.6 s after the call (after the listing already showed the folder), and for the removal about 0.2 s after the listing showed it gone. A second add of the same folder produced no event in its window. One event came 1.5 s after the first query with no mount change, unexplained. Each query opened the volume with access 0, so this run did not separate query effects from the mount.
- **Queries against mount changes** (one NTFS scratch VHD, registration live, unelevated observer):
  - six queries alone (a `\\?\Volume{guid}` open, `GetVolumePathNamesForVolumeName`, the volume information; each followed by a 12 s window) fired no `NAME_CHANGE`;
  - folder-mount add and remove with no query inside the window: 6 of 6 operations fired one event each, 0.1 s after the call returned;
  - folder add and remove with a query 3 s after each call: 4 of 4, the same latency;
  - letter assign and remove (`Add-PartitionAccessPath -AccessPath X:\`), no queries: 4 of 4, 0.1 to 0.2 s;
  - so for NTFS on this machine a query neither produces the event nor delays it. The 8 s delays and the missing second add of the previous run were not reproduced in these 14 operations; their cause was not pursued, at the user's request.
- **Idle against loaded** (12 CPU-bound processes plus a 64 MB-per-pass disk writer on the scratch volume's drive, alternating five-cycle blocks, 20 folder add/remove pairs, polling the folder's presence every 100 ms without opening the volume): idle, the call returned in 66 to 93 ms and the event came 63 to 91 ms after the call, at the moment the folder was first visible; loaded, the call returned in 123 to 323 ms and the event came 113 to 249 ms after it, again with the folder visible at the same moment. Every operation fired at least one event; two idle removes fired a second event about 30 ms after the first. Load slows the mount and the event follows it; it did not produce multi-second delays.
- No run fired `NAME_CHANGE` for a format, a label change, a lock, an unlock or a detach.
- **`mountmgr.sys`** (static, Ghidra, file version 10.0.19041.7725): the notifier that sends `GUID_IO_VOLUME_NAME_CHANGE` is gated on a per-volume byte. The delete-points and folder-mount paths are suppressed when that byte is set, and a volume-arrival path sets it. If that byte were set for ordinary PnP volumes, the binary would predict no `NAME_CHANGE` for letter removal and folder mounts, which the measurements above contradict. The arrival path is identified by its name only, so this is unresolved; the user decided the gate on the measurements.

#### Locks, BitLocker and handles

- **Forced lock, dismount and detach with the registration live** succeed: `FSCTL_LOCK_VOLUME` and `FSCTL_DISMOUNT_VOLUME` return ok; exFAT and NTFS formats, a label change and a detach succeed.
- A BitLocker volume locked with `Lock-BitLocker -ForceDismount` keeps its mount point (`GetVolumePathNamesForVolumeName` still lists `H:\`), and its identity read fails with `0x80310000` (FVE locked). That is the *unavailable* state of D8, not offline.
- Unlocking by letter or by GUID path fires `MOUNT` and `FVE_STATUS_CHANGE`; locking fires `LOCK`, `DISMOUNT`, `FVE_STATUS_CHANGE`, `UNLOCK` and `MOUNT`. A locked volume is auto-assigned a letter on arrival.
- On a locked BitLocker volume, an access-0 open, a path query and a volume-information query raised no mount events in 10-second windows; the event storm of an earlier run was not reproduced (a `Get-Volume` listing gave one event, unattributed).
- **Process Monitor** (scratch BitLocker VHD, a whole-session capture of 657 MB): the access-0 open of the locked volume's `\\?\Volume{guid}\` path failed with `0x80310000` in both calls. The capture shows no open of that GUID path from the probe's process, so the open's effect on the mount manager is not seen in it. Inside the two open windows nothing touched the locked volume except `System`, which read `H:\System Volume Information\MountPointManagerRemoteDatabase` three times (`INVALID PARAMETER`) between the second open and the detach; the cause is not identified. Explorer read the volume's `MountPoints2` key after the attach.
- A directory handle or an overlapped volume handle held open makes `FSCTL_LOCK_VOLUME` fail with access denied (5), with or without a device registration on it; `FSCTL_DISMOUNT_VOLUME` still succeeds; the lock works once the handles close.
- **Overlapped USN journal handle** (NTFS, no letter): with an overlapped `FSCTL_READ_USN_JOURNAL` armed (`ERROR_IO_PENDING`), `FSCTL_LOCK_VOLUME` on a second handle failed with access denied. A file write completed the read (96 bytes). The lock still failed afterwards, with the journal handle open and no read pending, and succeeded once the handle closed: an open handle blocks the lock, a pending read is not needed for that.
- **`CancelIoEx`** on a pending overlapped journal read returned true in both trials, and the read then failed with `ERROR_OPERATION_ABORTED` (995). An earlier false return did not reproduce. The journal held no records, so a read that completes was not tested.

#### GUIDs, arrival and enumeration

- **GUID stability:** one NTFS volume keeps its GUID through an NTFS and an exFAT reformat, a detach and reattach, and `Set-Disk -IsOffline` then online. A bit-identical clone attached beside its source gets a new GUID (`54e7a204-…`) with the same NTFS serial; attached alone, it keeps the source's GUID (`291d93db-…`, the same serial).
- **Offline disk:** `Set-Disk -IsOffline` removes the volume interface (an interface removal) and the GUID stops resolving (`paths err=2`); online restores it (interface arrival, `FVE`, `MOUNT`).
- **Enumeration:** `CM_GET_DEVICE_INTERFACE_LIST_PRESENT` (flag 0) returns the 7 present volume links. An earlier one-link result was a probe error (`StringBuilder` marshalling stops at the first NUL; the same call with a `char[]` returns 7). Flag 1 (`ALL_DEVICES`) also lists detached volumes and snapshots.
- **Arrival and first mount:** where a handle was registered, it landed in the same millisecond as the arrival (the probe registered only on the first arrival of each link string, a probe bug, so a reattached volume with the same link was skipped). The first `MOUNT` after an attach followed the interface arrival by 4 to 6 ms in the FAT32 and exFAT attaches, the ones that could be matched to their arrival lines. A new FAT32, exFAT or RAW volume and a clone had no drive letter after attach (the letter a volume gets is remembered per volume).

#### Disk wakes

- WD in standby (F:): the access-0 open, a missing-path metadata query, a root query and an identity read (the volume information and a root open with its file id) left it in standby, with its start-stop count unchanged.
- `probe_place`'s three device calls (`drive.rs`: the volume extents, then the disk's bus-type and seek-penalty queries, with the folder check first) on the WD in standby: none woke it, 3 of 3 on `F:\`, 2 of 2 valid on a two-level folder. The folder listing just before that run was not separated from the warm cache, so an uncached directory read on a cold drive was not run; accepted as unverified, at the user's decision.
- Toshiba: `standby,now` was accepted, yet the drive read ACTIVE/IDLE for the whole minute; the cause is unidentified (WSearch is running; unverified). Inconclusive.

#### Linux

- The split rule (the first standalone `-` field at index 6 or later, with exactly three fields after it) parses the Docker VM's real `mountinfo` (57 lines, 15 with one `shared:N` field) and the synthetic fixtures (escaped spaces, four optional fields, a short tail rejected). The `pg-dev` container's own file (22 lines) has no optional fields. Commit `1b1c59bf` added the fixture test and the namespace settings (Status).

#### Not run

- Needs the user's hands or consent: a USB unplug with and without a letter, and a USB safe eject (physical); sleep and resume (sleeps the machine; the repo handles no power events: `WM_POWERBROADCAST` and `PBT_` appear nowhere); an empty card-reader slot (no card reader here: `Offline` or `Unavailable`?); the windowed run (D11).
- The Toshiba retry, and an uncached directory read on a cold drive.
- `NAME_CHANGE` for letters and folder mounts on exFAT, FAT and RAW volumes (only NTFS was measured; the fallback ladder covers them), a letter change (reassign), and removing a folder mount by `rmdir` of its host folder.
- Whether `QueryDosDevice("Volume{guid}")` exists at arrival; whether a stale volume object remains after a detach with the registration live.
- The parallel triggers (`MountedDevices`, `WM_DEVICECHANGE`, `ReadDirectoryChangesW`): not needed for NTFS.
- Linux: `poll` on `POLLPRI` returning 0 on an idle host (the no-spin check) and the kernel proof in a namespace; both are step 7 tests.

### Step 2: inject `Mounts` and split read from write (D14)

- `MountsSource::{System, Fixed}`, the `Config` derives, `in_home`, `MountTable::unknown` and `known()`; `open_catalog` takes the table.
- `MountsWriter` and `Mounts::generation()`, with its ordering: the swap first, then a `Release` bump; readers `Acquire`-load the generation before they take the table.
- `LibraryService::new(.., Option<MountsWriter>)`.
- `Runner::start`'s parameter: it has 7 parameters today (`runner.rs:98-110`), so the eighth needs `#[expect(clippy::too_many_arguments)]`, as `start_with_drives` carries, or `Runner::start` becomes `#[cfg(test)]` (only tests call it, `runner.rs:778,925,948`).
- `testing::system_mounts` (cached), and every test updated.
- **The carry check, on both paths.** `Prepare::run` refuses before `rebuild(conn, ..)`, and `Run::copy` refuses too, right after `full_paths` is computed (`rebuild.rs:1282`) and before `locator.install`, because `resume(...)` (`open.rs:193`) reaches the same copy and the deleted `Mounts::system()` fallback. The manifest stays at the Copy phase and resumes once a known table exists. The refusal is an existing error kind with a step name (`Error::step`), or a new `CatalogRefusal` variant with its wording if a user-facing message is wanted. Note that `Prepare::mounts` takes an `Arc<MountTable>` (`open.rs:139`), while the `Some(empty)` form at `rebuild.rs:2197` is `Run::mounts`. The lifecycle test is updated (D14).
- The step compiles alone: the `add_folder` refresh still works for the real source.

### Step 3: `SystemReader` and `MountTable` (`crates/platform/src/mounts.rs` and the leaf modules)

- **The leaf `source.rs`** (`ReadKey`, `Event`, `EventKind`, `Sink`, the traits).
- **`pub struct Listed { guid_path, points, key: ReadKey }` and `pub struct Identity { volume, device: Option<u64>, label: Option<String> }`.** `Listed` is `pub(super)` today (`points.rs:28`); `MountWatch` tests in `pg-app` inject listings, so both go `pub`, **re-exported from `mounts.rs`** (`pub use points::{Listed, ..}` beside `MountPoint`, `mounts.rs:23-26`; a bare `pub` in a private module trips `unreachable_pub` under `-D warnings`), with every new `pub` field documented (`missing_docs`). `points.rs:44` builds `Listed { label: String::new(), .. }` and changes when the label moves out. The same re-exports cover `ReadKey`, `Event`, `MountSource` and `MountParts`.
- **`SystemReader { listing, identify, deadline, shared: Arc<ReaderShared> }`.** `listing` and `identify` are `Arc<dyn Fn(..) + Send + Sync>`, because the detached `'static` threads share them; `SystemReader` is `Clone`.
- **`ReaderShared { cache: Mutex<BTreeMap<ReadKey, Entry>>, epochs, inflight, redo, last: Mutex<Option<Arc<Vec<Listed>>>>, wake: Mutex<Vec<Weak<dyn Fn() + Send + Sync>>> }`**, with `Entry::{Ready(Identity), Unready}`. `Entry::Ready(Identity)` holds no GUID path or mount points, so **`last` keeps the latest listing**, and `REBUILD` rebuilds from `last` plus the cache (`Listed` becomes `Clone`).
- `read(&self, identify: &BTreeSet<ReadKey>, relist: bool) -> io::Result<MountTable>`; `relist = false` means "rebuild from `last`": no listing and no open.
- The instance cache, **eviction**, the deadlines, the parallel reads with the epoch and redo rule and the global ceiling, the late-finish hook, the Windows volume-path identity open, the Linux device check, the fstype allowlist, the udev label, and the extended mountinfo parser (D7; it keeps `mountinfo_reads_points_past_any_number_of_optional_fields` passing).
- `display_label` (D16); `SetThreadErrorMode` (D6). The root `Cargo.toml:71` gains **`Win32_System_Diagnostics_Debug` only**; the other features arrive with their first use (step 7).
- **No Windows link-to-key code here**: it needs the CM features and belongs to the Windows source (step 7), which hands the reader a `ReadKey` per event.
- **`MountTable`:** the mounts (sorted); `refused: Vec<(RulePath, Refusal)>`; the unready mounts with their GUIDs; `with_overlay(&self, unavailable, offline_names)` (it borrows and clones: the worker keeps the raw table and re-applies the overlay, whereas `with_refused` consumes `self`, `mounts.rs:59`); `status_of(serial) -> Online | Offline | Unavailable`; `fingerprint(root) -> Fingerprint` (total; D5); `show` and `volume_name` over the offline names; `Reachability` (D15).
- **`MountsWriter::set`** (the one writer, so the comparison outside the lock is sound) **swaps the table under the write lock first, then bumps the generation with `Release`** (a reader that `Acquire`-loads the generation and then takes the table never records a new generation with the old table). It bumps on any `PartialEq` difference, and returns the old `Arc` plus **two named answers**: `differs` (any `PartialEq` difference: the generation) and `visible` (`MountTable::same_for_consumers`: the mounts, the unready entries with their GUIDs, the statuses of catalogued serials and the drive names, ignoring a `refused`-only change). `visible` gates the bus publish and the listeners.
- The consumers of `MountTable` (grep) and what changes for them: `mount_of` (`library/tests/crop.rs:60`), `mounts()` (`crop/src/lib.rs:158`), `full_bytes` (`catalog/types.rs:491`, `thumbcache/types.rs:103`), `full`, `locate`, `rules`, `new`, `empty` and `with_refused` are additive; `show` and `volume_name` (`desktop-library/folders.rs:150`) change behaviour. `Mounts` already derives `Debug` (`mounts.rs:186`).
- **No `unsafe_code` change in `mounts.rs`**: `:12-14` stays `cfg_attr(windows, ...)`; the first Linux unsafe arrives in step 7, in its own file. `as_conversions` is denied: use `try_from`, `.cast()` and `ptr::from_ref`.

### Step 4: the fake source, `MountWatch` and the app-side reachability (`crates/app`)

- **Repo conventions for the new code:** a poisoned lock is recovered with `.lock().unwrap_or_else(PoisonError::into_inner)` (`unwrap` and `expect` are denied; precedent `events.rs:25-33`); the listener list gets a type alias (`type Listener = Arc<dyn Fn() + Send + Sync>`) to stay under clippy's `type_complexity`; threads start with `thread::Builder`, and the spawn error is mapped (precedent `exiftool/src/lib.rs:415`); doc comments escape `<hash>` and `Arc<dyn ..>`.
- The fake source (the traits landed in step 3).
- `MountWatch`: D6, D12, both workers, the iteration of the Architecture section, the overlay, the listeners, the bus, the `Hint`, the tickets. Started in `app::open` before `open_catalog`, `attach`ed after, stopped as D6 says.
- `Backoff` in `pg-platform`, with the coordinator and `lane.rs` callers updated.
- `MountsSource::Injected(MountParts)`; `app.mount_watch()`; `Catalog::volume_records()`; the reworked `name_volume`.
- **The new notice kind:** **one** kind, a state with a resolver, and a reason argument that selects the body text: "the drive list could not be read" or "device notifications are unavailable". A failure streak posts it once, and the next successful read resolves it. The `pg-model` checklist: the `kinds!` row, a `Notice::samples()` entry, lines in `notice/golden.jsonl` and `notice/kinds.golden`, the `ordinal` test arm, `resolver_table.golden`, `msg-notice-<code>-title` and `-body` in `text.ftl`, and `args` in `wording/src/notice.rs` (`NOTIFICATIONS_DESIGN.md:71-72` describes the generated resolver table).
- **The `System` config uses a stub source whose `watch` returns `Err(Unsupported)`** until step 7 (no notice for `Unsupported`). **The activation invokable** (`Main.qml:458`) refreshes the table through `request_read` while the source is the stub or degraded, so there is no gap in which nothing refreshes; `add_folder`'s refresh is removed in this commit.
- **`add_path` becomes a job** (D6).
- **`path_of` and the other wording sites take the `Reachability` answer** (D15; the app-side half: `catalogs.rs` and the writeback offline text). The wording keys land here; the model and QML consumers come in steps 9 to 11.

### Step 5: consumers re-render (non-gallery), before any real source goes live

- `MountEvents` and its one thread (Architecture). Each registered callback queues itself and re-renders:
  - the folder tree's `ROLE_DRIVES` (`folders.rs:148`, now through the pure `drives` function);
  - the folder list and the top bar (`desktop-library/src/library.rs:118,149,172,388`, through `places().show`);
  - `Places` (`wording/places.rs` holds an `Arc<dyn ShowLocation>`);
  - `failed_files.rs:72-80`;
  - the live notice rows in `notices.rs` (`data()` at `:287-297` renders the title and body through `places`; `:244-259` is `copy_words`; each needs a `dataChanged` for `ROLE_TITLE` and `ROLE_BODY`);
  - the lane labels.
- `Initialize`, `Constructor<()>` and a `Guard` field for the models that lack them.
- **The gallery model and its details path (`desktop-gallery/src/gallery/items.rs:255`) are step 9**, which registers its own callback.
- Consumers that read the table per operation are fine as they are: `crop/lib.rs:155`, `import`, `borders`, `thumbs`, `driver/lib.rs:441,446`, `point.rs:191`, `scan/holds.rs`. The remembered-undecodable skip at `crates/app/src/images.rs:178` needs no change.
- **Not a consumer:** `UnreadableFiles.drives` (`tally.rs:91-103`) is a set of lane label strings. It clears when the stopped lane re-runs its pass (`tally.rs`), and the coordinator tests assert that in single-lane mode.

### Step 6: the coordinator's level-triggered half (D5); `PLACE_TTL` stays

- `Probed` and `Probe` (with `stale`, `refused`, `attempts`; `Fingerprint` itself is step 3's type), the `route()` snapshot, the per-root stamps in `Inner`, the comparison and stop in `route()` (the full-read rule and its seam included), `on_failed`, the pending-scan rule, the shrink move-back.
- `Lanes::mounts_changed` (= `wake_coordinator`), `Runner::mounts_changed` and `Library::mounts_changed`; the `Weak<LibraryService>` listener and the unconditional wake after the cell is set, with `Writer::wake()` for the writer half (the writer's own step is 13).
- **Refused scans.** A scan queued for a root the coordinator sees as unplugged is kept in `reg.scans` and returned when its lane retires (`finish_retired`, `coordinator.rs:866-890`; `:857-860` is `route_scans`' `None` arm; `inner.rs:203`). Today the refusal is dropped (`Err(ScanError::Refused(_)) => {}`, `passes.rs:260`), and a dynamic table reaches that drop (as does, today, a preempted lane's next round, `lane.rs:157-160`). So:
  - **hand back only `RefusedReason::VolumeOffline`** (other reasons stay refused) to the coordinator through `on_failed`, **together with the `Arc<MountTable>` the scan saw**. The scan reads its table as a temporary at `passes.rs:194` (`&shared.mounts.table()`): bind it with a `let` and pass it through the hook, so the coordinator computes the refused fingerprint from that table, not from whatever `route()` sees later. If the volume flapped back online in between, a later fingerprint would hold the scan while the volume is online and lose it. The hook also calls `wake_coordinator()`;
  - record the refused fingerprint on the root, and **hold the scan while the root's current fingerprint `still`-matches it**: deterministic, unable to spin, and independent of probe timing and of `PROBE_DEADLINE`. The stale answer is kept (D5).
- This lands **before** the real source, so the table can never change under a dropping `passes.rs:260`. The TTL still gives the old timed re-probe as an extra trigger until step 12. The app-level `pending_scans` rescan (`app/library.rs:489`) **stays** (it covers a quit before a complete walk).
- **Test harness for steps 6 and 12:**
  - `tests/lanes.rs:88-90` and `runner.rs:155` hard-code `Mounts::system()` in their runner starters, so they take a mounts parameter (`start_with_drives` already does);
  - a synthetic table is `Mounts::fixed` over `MountPoint::whole(real temp dir)` (`mounts.rs:193`, `points.rs:22`), changed with `Mounts::set` and `Runner::mounts_changed`;
  - the spin guard counts probes and rounds through a counter hook in `spawn_probe` and `route`. The `Drives` fake cannot count them (an offline root returns at `mounts.full(root) == None`, `lanes.rs:128`, before `drives.of`), and the existing `TestHooks` cover only rounds, pops, hides and deletes (`shared.rs:197-203`);
  - a direct `route()` call races the coordinator thread, so the tests use a `Lanes` built without that thread.
- **Known limits:** a walk that fails because its volume vanished before the table updated is reported, and not rescanned until the user rescans or the next start (`ScanError::Failed` ends in a notice, `passes.rs:283`); a probe past `PROBE_DEADLINE` on a slow but healthy drive collapses the lanes and splits them again when it returns (as today); `Place::Mounted.drive` (the disk number) is not in the fingerprint, so after step 12 a disk renumbering without a mount change is not seen.

### Step 7: the real sources

- The Windows and Linux `MountSource` implementations (D1); the `Registrar` trait with its fake, and the pure `windows_facts` module (the link-to-key rules, the event-data bounds checks, the reconcile state machine; D13); the helper thread with its reconcile; the link-to-key mapping; the suspend and resume registration; `guard()` designed but not built (D17); the Linux module with its own `expect`. The `MountedDevices` trigger is not built (D1).
- **windows-sys features.** The root `Cargo.toml` gains `Win32_Devices_DeviceAndDriverInstallation`, `Win32_Devices_Properties` and `Win32_System_Power` (plus `Win32_System_Registry` only if the `MountedDevices` trigger is ever built: `RegNotifyChangeKeyValue`, `RegOpenKeyExW`, `RegCloseKey`, `KEY_NOTIFY`, `REG_NOTIFY_*`). Everything else the source uses is already on the line: `Win32_Foundation`, `Win32_Security`, `Win32_Storage_FileSystem`, `Win32_System_Ioctl`, `Win32_System_Threading`, `Win32_UI_WindowsAndMessaging`. Verified in the vendored windows-sys 0.61.2:
  - the `CM_*` functions are in `Win32::Devices::DeviceAndDriverInstallation`, with `CM_Get_Device_Interface_PropertyW` and `CM_Get_DevNode_PropertyW` gated on `Win32_Devices_Properties`, where `DEVPKEY_Device_InstanceId` and `DEVPKEY_Device_PDOName` live;
  - `GUID_IO_VOLUME_*`, `PBT_*` and `DEVICE_NOTIFY_CALLBACK` are in `Win32::UI::WindowsAndMessaging` (already enabled); `GUID_DEVINTERFACE_VOLUME` is in `Win32::System::Ioctl` (already enabled);
  - `RegisterSuspendResumeNotification` is in `Win32::System::Power`, which needs `Win32_UI_WindowsAndMessaging`. It returns an `HPOWERNOTIFY` (`isize`) whose failure value is 0, not `INVALID_HANDLE_VALUE`, and its `DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS` (a function pointer and a raw pointer, not `Sync`) are held through `Box::leak`, not a plain `static`;
  - the callback type is `PCM_NOTIFY_CALLBACK`: `unsafe extern "system" fn(hnotify, context, action: i32, eventdata, size) -> u32`;
  - `NtQueryObject` is behind `Wdk_Foundation`, which is not enabled and not needed.
  - The MFT plan's step 5 also edits this features line: a rebase conflict to resolve.
- Unsafe items carry `#[expect(unsafe_code, reason = ...)]` (precedents `dir.rs:6`, `clock.rs:3-9`) and SAFETY comments, with edition-2024 inner `unsafe {}` blocks. Callbacks are wrapped in `catch_unwind` (precedent `video/src/ffi/io.rs:51-70`). An `extern "system" fn` definition is not an `extern` block, so README rule 6 does not apply.
- **The Linux kernel test** (a re-exec'd child with `unshare(CLONE_NEWUSER | CLONE_NEWNS)` and a tmpfs mount; `unshare` needs a single-threaded process, hence `Command::pre_exec`) runs in `just check-linux` and in CI, thanks to the settings of `1b1c59bf`. This commit **moves the CI step "Unprivileged user namespaces" before "Tests (the whole workspace)"** in the `linux` job; it runs after the tests today. tmpfs has no stable identity (`dir.rs:785`), so the test proves the wake, not a volume flipping online.
- **While the timers still exist** (steps 12 and 13 come after), a source that misses a change costs nothing the old behaviour did not.

### Step 8: `Entry.volume` (`crates/model/src/grid.rs`) and the grid read (`catalog/src/browse/read/grid.rs`)

- `volume: u32` and `turns_queued: u32` (the assert stays at 80; the breakdown comment is updated).
- The `turns_queued` sites of the core design (**the compile breaks there**: `client/src/grid.rs:145`, `gallery_state.rs:312-313,348`) and `queue_rotation`'s refusal.
- The construction sites, in one commit (five, verified): `catalog/src/browse/read/grid.rs:60`, `read/tests.rs:87`, `client/src/grid.rs:730`, `client/tests/grid_laws.rs:13`, and `desktop-gallery/src/bridges/gallery_state.rs:344` (`settle_turns`, `*entry = Entry { link, ext, ..prior }`: set `volume: entry.volume` explicitly, because `shown_entry` is the file's first link; also reached from `edits.rs:116-118`).
- `pg-model` is `no_std` without `specta`, and `lint.py` builds `pg-model` and `pg-client` for `wasm32`: stay wasm-clean.
- The read of D10 (`SORT_COLUMN` 23, the join in three shapes, the `perf_check` decision). No `ListedGrid` change.

### Step 9: the model (`crates/desktop-gallery`): the legend, the handler, the details path and the wording

- **`roles.rs`: one role**, `ROLE_VOLUME_IDS` = 276 (free: the roles run from 256 to 275), **in `VALUE_ROLES`**, placed before `ROLE_FIRST`. Verified: `VALUE_ROLES` is the only role set `row_change_roles` signals, and `show()` sends it on every relayout and list refresh (`model.rs:336-342,359-370`). There is no separate "static" set, so a role left out would never get a `dataChanged` when a row's items change: `GridRow.take()` would keep stale ids, and a cell would show another file's badge. `GridRow.qml:60-63` relies on the count role landing last, so the ids arrive before it. Re-signalling on a rating edit is harmless (`sameInts` stops the copy). `roles.rs:106-111` require `ROLE_FIRST` second-to-last and `ROLE_COUNT` last; the array lengths go 19 to 20 (`VALUE_ROLES`) and 20 to 21 (`ROLE_NAMES`); the reverse test is updated.
- The `items.rs` getter: the ids of the row's items, from `Entry.volume`.
- **The model-level properties** `volumeStates` (`QList<i32>`) and `volumeNotes` (`QStringList`) in `gallery_bridge.rs`, assigned through the generated setter (equal values are skipped). `QStringList` has precedent (`gallery_bridge.rs:27-29,86`, `gallery_state.rs:60,151`, `model.rs:462`); **`QList_i32` has none as a `qproperty`**: it is declared at `gallery_bridge.rs:35` and used only as a `dataChanged` argument. cxx-qt-lib registers the metatype (`init.cpp:31`), so it should work at runtime, but `qmlsc` or `qmltyperegistrar` may see the unresolved name against `list<int>`. **The first compile of step 9 proves it**; the fallbacks are a `QStringList` of numbers, or a Rust invokable `volumeState(id)` plus a revision property.
- The model registers one callback with `MountEvents` in `initialize` (it already has `Initialize`).
- **The handler** (one), on the GUI thread: take one snapshot, build the `Legend` (pure), word the notes (`pg_wording::ui`, once per change), assign the properties if changed, then call `refresh_viewed` and `refresh_derived` (the details line at `items.rs:255` is rendered from there). Nothing is cleared and no fit is re-requested from Rust: recovery is QML-side (step 11).
- **The viewer:** `viewed_volume_state` and `viewed_volume_note` in `bridges/gallery_bridge.rs` (with docs) and `bridges/gallery_state.rs` (beside `viewed_fit_error`, `:102`, initial value at `:171`; `:99-100` are the `viewed_fix` lines), set in `refresh_viewed` from `Entry.volume` and the legend. The selection line passes the offline or the unavailable word (D12).
- The wording keys and their arguments in the same commit; the words test updated.

### Step 10: offline-item behaviour, Rust side (D15)

The `Reachability` consumers not done in step 4:

- crop's and cut's `offline` group and wording (`crop/lib.rs:252-255,478-481`, `text.ftl:273,284`, and their confirmation counts);
- Find similar's gate (`yandex.rs:141-171`);
- the write-status wording by park reason and the "waiting for drive X" state (`writeback/lib.rs:500-503,1025-1029`, `wording/lib.rs:421-427`). The park-reason part needs step 13's `Answer`, so it lands with step 13;
- the rescan and add-folder-again lane note;
- the viewer's cached-thumbnail fallback (`images.rs:332-381`, using the existing `thumbnail()`);
- the keyed wording of the animation and video failure texts (`animation.rs:126-130`, `video_source.rs:58-61`);
- the removal and Discard messages.

### Step 11: QML

- **`GalleryGrid.qml`:** the legend properties come from the model; **one shared tooltip item** (D3).
- **`GridRow.qml`:** `required property list<int> volumeIds`, copied in `take()` (the pattern of `fixes`, `bordersMarked`, `animated` and `playerMirrored`, `GridRow.qml:18-29,122-178`). **No `onVolumeIdsChanged: take()` fan-out**: `GridRow` already does 19 x 19 list assignments per row (`:61-63,122-150`), so the handler is a light `if (live && !sameInts(shown, new)) shown = new`, mirroring `sameFiles` (`:112-120`). The row passes the grid-level `volumeStates` and `volumeNotes` to its cells, like `showBorders` and `current` (`:43-46`).
- **`GridCell.qml`:**
  - `required property int itemVolumeId`; `itemVolumeState` and `itemVolumeNote` are bindings on `legend[itemVolumeId] ?? 0` and `?? ""` (core design);
  - the mark goes in the **bottom-right** corner, which is free (the borders marker is top-left, `:265`; the animated label top-right, `:331`; the badge row bottom-left, `:286`; the failed mark centred, `:213`). The cell's own `MouseArea` is declared last (`:349`), so the hover is a `HoverHandler` on the cell root with a geometry check against the badge's rectangle, not a handler on the badge under that `MouseArea`; the qmltest checks it;
  - D2's size, hidden when `cell.width < 48`, in a gated, asynchronous `Loader`;
  - **the bottom-left row is `width: cell.width - 8` and clipped (`:290-291`)**; rating, verdict and fix are about 21 px each, so at 60 px they would run under a bottom-right badge: narrow that row by the badge's size plus margin while the badge shows;
  - `Accessible` (D3);
  - **failed mark and recovery:** the failed mark is hidden and the thumbnail retry timer stopped while `itemVolumeState != 0`; when the state goes to 0, the cell resets `thumb.retries` and retries at once.
- **The viewer (D3):** `Viewer.qml` gets a readonly property (like `:45`); `Hud.qml` gets `required property int volumeState` and `string volumeNote`, passed at `Viewer.qml:579-606`. The mark goes in the info line after the marks and before the zoom and modes part, with the " · " separator pattern. "Drive not connected" and the existing failure text ("original unavailable", `:63-77`) may show together; the first says why.
- **Viewer recovery:**
  - `ImageLayers.qml` gets a `retry()`. **It must not assign to a bound `source`**: `fit.source` is bound to `layers.fitSource` (`ImageLayers.qml:74`) and `full.source` to a conditional (`:132`); an assignment deletes the binding, and the viewer never navigates again. It uses the repo's own pattern, a `Binding { when: !retrying }` around the manual clear and restore (`GridCell.qml:53-60,190-201`), or binds `source: retrying ? "" : fitSource`. For `region` (`:61-63`, set by hand) it calls `dropRegion()` then `restartRegion()`;
  - **the neighbour preloads** (`Viewer.qml:486-494`, `Image`s on the neighbours' fit URLs) keep their error entries in the pixmap cache after a drive returns, so the recovery also resets that `Repeater` (`model: []`, then the neighbour keys again), and a qmltest steps to a neighbour after a reconnect;
  - **video** needs no new Rust: `VideoSource.play(file_id)` always re-issues (`video_source.rs:35`), so `MediaView.openVideo()` (`MediaView.qml:73-78`) is the restart;
  - **animation** needs three things: `restart()` is a private Rust function (`desktop-media/src/animation.rs:103`) and becomes `pub` and a `#[qinvokable]` in `bridges/animation_bridge.rs` (the existing `set_file_id_and_play` and `set_height_and_restart` return early on an unchanged value, `:35,25`, so QML cannot reuse them); and the **stub** `desktop/tests/qml/stubs/pg/gallery/media/AnimationPlayer.qml` (only `fileId`, `height`, `playing`, `playerError`, `setSink` and `playerErrorKind` today) gets a `restart()`, or `tst_media_view.qml` and `tst_viewer.qml` throw on the call;
  - `Viewer.qml` calls all of them when `gallery.viewedVolumeState` goes to 0.
- `desktop-shared/build.rs`'s `qml_files` list and the SVG resource (D2); `desktop-gallery/build.rs:12-21` lists the gallery QML files.
- **In the same commit, every direct instantiation gets the new properties** (`GridCell` and `GridRow` have `required` properties, so each site passes `volumeStates: []`, `volumeNotes: []`, `itemVolumeId: 0` and `volumeIds` per cell):
  - `GridCell` at `tst_gridcell_animation.qml:17`, `tst_gridcell_fade.qml:33` and `tst_gridcell_warning.qml:19` (each cite is the `GridCell {` line; insert anywhere in its property block);
  - `GridRow` at `tst_gridrow.qml:48,320` (the other `tst_gridrow.qml` lines are `fixes:` property lines);
  - the production sites: `GalleryGrid.qml:112-131` (passes the two legend properties from `root.gallery`; `Main.qml:692,716` stay untouched, because `gallery` is already a required property, `:18`), `GridRow.qml` (the new required properties near `:43-46`, the `volumeIds` list and its shown copy, `take()`, the cell delegate at `:221-222`) and `GridCell.qml:43-44`;
  - the stub `desktop/tests/qml/stubs/pg/gallery/view/GalleryModel.qml` gets `viewedVolumeState`, `viewedVolumeNote`, `volumeStates` and `volumeNotes` (a missing stub property is a silent ReferenceError);
  - no `tst_hud` exists; `Hud` is exercised through `tst_viewer.qml:29`.

### Step 12: the coordinator's timer removal (D5)

`PLACE_TTL` (`coordinator.rs:49,84,95`) goes, together with `Probed::at`. `Probe::due` keeps only the running deadline and `retry_at`; `next` is `None` when idle; the backoff stays. No existing coordinator test encodes the TTL (grep finds none), so nothing is rewritten: the step 6 tests stand, and one new test asserts that no timed re-probe of a healthy root remains.

### Step 13: the writer (D5)

An optional pre-commit, 13a, is pure plumbing with no behaviour change: `Waker::notifier` over an `&'a Arc<Shared>`, the `Prober::tick` split with an explicit `Instant`, the pure wait function, the Posix fixtures. 13b is the rest. The answer enum, `Present` storing `MAX`, the generation release and `next_probe` cannot be split further: each leaves rows stranded without the others.

#### What the writer polls today

The offline-drive rechecks are the same poll as the coordinator's TTL: `ROOT_RECHECK_SECS` and `FOLDER_RECHECK_SECS` (30 s) stored as `recheck_at` (`catalog/src/queue/park.rs:36-44,145,189-190,221-222`); `tick_prober` runs only `if prober.due` (`writeback/src/lib.rs:637-639`), and every tick sets `next_tick = now + 5 s` (`prober.rs:90`); the drain loop re-waits `PROBE_WAIT` while anything is parked (`:420-430`).

#### `recheck_at` keeps its column and changes meaning

- **No schema change.** Before release the baseline is edited in place (version 1, `MIGRATIONS` empty, `schema.rs:7-9,37,59`). A comment-only edit of `baseline.sql` is safe: the stored schema is compared through `canonical()`, which strips comments (`dbfile/src/schema.rs:146-185`, test `a_comment_in_a_stored_definition_is_not_a_schema_change`, `lifecycle.rs:1435`), and the one FNV hash of the baseline bytes (`rebuild.rs:352-378`) only makes an interrupted rebuild restart its copy. A real schema change would carry-rebuild the 97.5 M-file catalog.
- `recheck_at` **keeps its column, its two indexes (`baseline.sql:467,1242`) and its ordering** (verified: no CHECK, no other reader; `rebuild.rs:672-920` copies it as an integer; no arithmetic or cast on a stored value anywhere; the mixed 0, `MAX` and finite population keeps both `ORDER BY recheck_at, id` queries on their index).
- The new meaning: `0` = due now; `i64::MAX` = parked until released; any other value = a failure retry time.
- An older build reads `MAX` as never due and never releases it (dev-only: `RELEASED` is empty, `classify.rs:12`).

#### The three-way answer

- `enum Answer { Present, Offline, Away }`, **in `pg-catalog`** beside `park_write`, `root_answer` and `folder_answer` (`park.rs:86,180,203`), so `pg-writeback` imports it.
- `park_write(job, decide: &dyn Fn(u64) -> Answer, now)` (it already reads `v.serial`, `park.rs:100`; the prober has `ParkedRoot.location` and `ParkedFolder.location`, so `location.volume()` is the serial); `root_answer(root, Answer, now)`; `folder_answer(folder, Answer, now)`.
- `folder_away` returns `Option<Answer>` instead of `bool` (`lib.rs:606`): `None` on a catalog error or a thread-spawn failure (`false` today, `lib.rs:616,630`), and `Away` for a folder that does not exist. Its caller `folder_present` (`:597-598`) and the sites at `:441` and `:518` follow.
- **The `decide` closure is the single source of the answer.** The `park_write` callers at `:451` and `:547` build it from **one snapshot per drain iteration** (today the writer takes two), and the gone-file park at `:451` has the answer `Away`.
- `Flight` (`prober.rs:50`) gains the serial and **keeps both timestamps**: the Unix-seconds `started` (the answer's as-of time and the stored `now`, `prober.rs:95,106`) and a new `Instant` (the deadline and the wait).
- The apply step decides with `status_of` (the no-mount answers at `prober.rs:126-128,143-145` test `full() == None` today): **`Offline` when `status_of` is `Offline` or `Unavailable`; a timed-out probe is `Away`.** An `Unavailable` volume has no usable mount point (`full()` is `None`), so a fixed-interval retry could never reach a disk and would cost a durable commit per root every 30 s for nothing. Its rows park at `MAX` and are released when the serial becomes `Online`, which only a table read can change (D8: the unlock fires `MOUNT`, and otherwise the rows wait for the next mount event or the activation refresh).
- The online serials handed to `rarray` are `.cast_signed()` (the catalog stores the serial bit-cast, `serial.cast_unsigned()` at `stored_location`).

#### What each answer stores

- **`root_answer`:** `Present` stores the state `PRESENT` and **`i64::MAX`**. The row stays, because `PRESENT_ROOTS` finds it, and a healthy root is never re-probed (`park.rs:190` stores `now + 30` today, which re-opens its disk every 30 s while any folder under it is parked). `Offline` stores absent and `MAX`; `Away` stores absent and `now + ROOT_RECHECK_SECS`.
- **`folder_answer`:** `Present` un-parks (`release_folder_of`, as today); `Offline` stores `MAX`; `Away` stores `now + FOLDER_RECHECK_SECS`.
- **A `PRESENT`/`MAX` root must still learn that its volume went away or its folder was deleted.** A healthy root is never polled, so the folder answers carry it:
  - `folder_answer(Offline)` **flips its root to absent and `MAX`**, and sets that root's remaining folder rows to `MAX` in one chunked statement (about 2,000 rows per transaction, selecting by `folder_id IN (SELECT folder_id ... LIMIT n)`: stock SQLite has no `UPDATE ... LIMIT`). 10^5 parked folders then cost one commit per chunk instead of one per folder (hours, at 16 per tick);
  - `folder_answer(Away)` sets the root's `recheck_at` to `now + ROOT_RECHECK_SECS` **only when the root is `PRESENT` and at `MAX`**, so the root is re-verified at most once per 30 s, and only while its folders keep failing. A deleted library folder on a mounted volume then costs one root probe per 30 s with its folders skipped, as today, not a probe per folder.
- **The writer stores no attempts.** The `Away` interval is the **fixed** `ROOT_RECHECK_SECS` or `FOLDER_RECHECK_SECS`: a per-folder map would grow with 10^5 parked folders, and the tables have no attempts column. This is the failure-retry class of the scope.
- **`park_write`'s conflict clause is per kind** (`park.rs:106,111`; `DO NOTHING` today):
  - folders: `DO UPDATE SET recheck_at = excluded.recheck_at WHERE write_parked_folders.recheck_at = MAX OR excluded.recheck_at = MAX`. Otherwise a row at `now + 30` stays after an `Offline` answer, and a `MAX` row must yield to an `Away` answer;
  - **roots:** `... WHERE state = ROOT_ABSENT AND recheck_at = MAX`. A healthy `PRESENT`/`MAX` root is left alone by a later park; otherwise every failing job would make it due and re-open its disk.
  - A new root row is inserted due; a new folder row is inserted by the same offline or away rule.
- **Restart.** `Writer::start` and the restart in `Library::tend` (`library.rs:252-275`) **mark every parked row below `MAX` due**, in the existing per-start hook `open_and_drain` (`lib.rs:351-356`, next to `release_orphan_parks`). A `MAX` row is released by the level-triggered release, never by a restart: marking an offline volume's folders due under a `PRESENT`/`MAX` root would recreate the per-folder churn on every restart, and a CLI or driver process that starts a writer must not reset another process's `MAX` rows.
- **Clock jumps.** A finite `recheck_at` more than `max(ROOT_RECHECK_SECS, FOLDER_RECHECK_SECS)` ahead of `now` is due: a legitimate finite value never exceeds the stored `now` plus that interval, so after a clock jump backwards the rows would otherwise sleep for the size of the jump. The due selects and `next_probe` use `recheck_at < MAX AND (recheck_at <= ?now OR recheck_at > ?now + ?horizon)`, which SQLite plans as two ranges of the same index.
- **At most 16 probes are in flight**: the start step starts `16 - in_flight` (today the count is unbounded, `prober.rs:136`, and a dead share would add a thread per probe).

#### Release is level-triggered

- The writer keeps `seen_gen`. At the top of **every `drain_queue` iteration** (not in `run`: the inner `waker.wait` calls consume the wake token, `service.rs:42-60`), it reads `Mounts::generation()` and, if it differs from `seen_gen`, takes a snapshot, recomputes the list of online serials, and stores the generation.
- **The release itself is unconditional on every iteration, not gated on the generation.** A read-only `EXISTS` probe (the two statements below, as `SELECT`s, **the roots arm carrying the same `state = ROOT_ABSENT` filter**) asks whether any `MAX` row belongs to an online serial, and the chunked `UPDATE` runs only when one does. Without the filter, a healthy `PRESENT`/`MAX` root would match on every iteration, be released, probed, stored back at `MAX` and released again: a perpetual root probe at tick pace.
- It releases **every `MAX` row whose volume is online**, not a diff of online sets: a volume that goes offline after the look and returns before the park, or a row parked from a stale snapshot, would otherwise stay at `MAX` until a restart.
- The ungated probe also catches **a row parked by another process** sharing the catalog (`take_shared`; the driver now starts a real source). Process B parks at `MAX` from a stale table, for a volume that process A already sees online; A's generation never changes, so a gated release would strand the row. A finds it on its next iteration (a wake, or the existing `IDLE_CHECK` outer wake; no new timer). The probe is two index seeks, and writes nothing when nothing is stranded.
- **Park decisions use that iteration's snapshot.** A change after it bumps the generation and wakes the writer, so the next iteration releases.

The SQL works per root: there is no index on `folders(volume)`, so a join through `folders` by volume would scan every folder (`rarray` is registered, `schema.rs:364`):

```sql
UPDATE write_parked_roots SET recheck_at = 0
 WHERE recheck_at = ?1                          -- i64::MAX; index write_parked_roots_recheck
   AND state = ?3                               -- ROOT_ABSENT: a PRESENT/MAX root is healthy, never a release candidate
   AND EXISTS (SELECT 1 FROM folders fo JOIN volumes v ON v.id = fo.volume
               WHERE fo.id = write_parked_roots.folder_id
                 AND v.serial IN (SELECT value FROM rarray(?2)));
UPDATE write_parked_folders SET recheck_at = 0
 WHERE recheck_at = ?1
   AND root_id IN (SELECT r.id FROM roots r JOIN folders rf ON rf.id = r.folder_id
                   JOIN volumes v ON v.id = rf.volume
                   WHERE v.serial IN (SELECT value FROM rarray(?2)));
```

A folder's volume equals its root's (`park_write` requires `covering_root`, which needs the same volume, `park.rs:102`; the walker gives every folder its root's volume, D10), so the release is per root, and "a root on A with a nested mount on B needs both" does not arise. The release is **chunked** (about 2,000 rows per transaction, looping) and retries BUSY: a durable transaction takes the file's FIFO gate, and queued flushes give up with BUSY after exactly `BUSY_TIMEOUT` (5 s, `transaction.rs:179-181`; a `Patience` deadline does not extend it). Add `raw::query_plan` assertions in the style of `read/tests.rs:781-787`.

#### Wakes and waits

- `Writer::mounts_changed()` takes no argument and calls `wake()`.
- **`pg-jobs` gains `Waker::notifier(&self) -> Notifier`**, with `Notifier::wake(&self)`. `Notifier` is a clonable `Send + Sync` handle to `Arc<Shared>`. `Waker<'a>` holds `&'a Shared` today (`service.rs:42-44`, built at `:98` from an `Arc<Shared>`); it **keeps its lifetime** and becomes `Waker<'a> { shared: &'a Arc<Shared> }`, so `notifier()` is `Notifier(Arc::clone(self.shared))`, and the 16 `&Waker<'_>` signatures stay untouched (`coordinator.rs:797,903,930,991,1006,1039`, `lane.rs:100`, `thumbcache/src/writer.rs:322`, `writeback/src/lib.rs:322,342,368,391`). `Service::wake` is `&self` (`:104-107`).
- The body takes the notifier as its **first statement** and passes it to the `Prober`. A `OnceLock` filled after `Service::start` would miss the probes started in the already-running first tick: `Service::start` begins woken (`:87`), and `Inner` is built before it (`writeback/src/lib.rs:278-285`; `Inner` is built as a literal at `lib.rs:233,262` and in the test at `:1068`). The probe thread calls the notifier after `answers.send`.
- **`Prober::tick` is split.** Today it sets `next_tick` unconditionally at its top, and applies answers, times out and starts probes in one body (`prober.rs:90`).
  - The **apply** step (answers, timeouts) runs whenever a `pending` flag is set (an answer received, a release done) **or the oldest un-timed-out flight's deadline has passed**: a hung probe sets neither flag, and the wait function would then return a zero remainder forever.
  - The **start** step stays gated by `next_tick`, and **sets `next_tick = now + 5 s` on every pass, even when it starts nothing** (every due row in flight, a spawn failure): the old `tick` set it unconditionally, and the split must keep that, or the floor below stays in the past. A restart that marks 10^5 folders due must not probe at wake speed with one durable commit per answer.
- **`Catalog::any_parked` (`park.rs:174`, used at `lib.rs:420`; an `EXISTS` over `write_parked_folders`) is replaced by `Catalog::next_probe(now) -> Result<Option<i64>>`**: the smallest `recheck_at < i64::MAX` over roots (a seek on `write_parked_roots_recheck`) and over folders **only under `PRESENT` roots**. The prober probes folders only under present roots (`prober.rs:134,159`, `PRESENT_ROOTS`); without the filter, a finite folder row under an absent root wakes the writer forever with nothing to probe. It is one seek per root on `(root_id, recheck_at)`, because a global `MIN` over that index scans it:

```sql
SELECT min(t) FROM (
  SELECT min(recheck_at) AS t FROM write_parked_roots WHERE recheck_at < ?1
  UNION ALL
  SELECT (SELECT min(w.recheck_at) FROM write_parked_folders w
          WHERE w.root_id = p.root_id AND w.recheck_at < ?1)
  FROM write_parked_roots p WHERE p.state = ?2);      -- ?2 = ROOT_PRESENT
```

- Any `t <= now` is due, and **a due row never produces a zero wait**: the writer clamps `t <= now` to "now" and waits `max(t - now, next_tick - now)`, so the paced start step is the floor.
- The due rows are fetched `PROBE_x + in_flight` at a time, and **targets already in flight are filtered out in the writer**, as `tick` does (`prober.rs:123,140`), because a hung probe's row stays due in SQL until its flight is answered `Away`.
- **The wait** is the pure `fn(next_probe, flights, next_tick, now)`:
  - `None` with nothing in flight returns to the outer loop (`IDLE_CHECK`, `lib.rs:328`);
  - a probe in flight and not yet timed out waits `Some(remaining to its PROBE_WAIT deadline)`, computed with `Instant` (`Flight.started` is Unix seconds: a whole-second remainder would round to 0 and spin);
  - **a timed-out flight is answered `Away` by the apply step** (`prober.rs:109-113`), which advances its row to `now + 30`, so it neither stays due nor counts;
  - `At(t)` waits until `t`, **each wait capped at `IDLE_CHECK`** (a clock jump backwards would otherwise sleep far too long; `recheck_at` is Unix seconds).
- `PROBE_WAIT` stays, as the hung-probe deadline and for `folder_away` (`lib.rs:441,518,624`: a per-failure bounded check, not a poll).

#### Tests and comments that encode the schedule

- Rewritten: `catalog/src/queue/park/tests.rs` (including its `any_parked` assertions); `writeback/src/prober.rs:247-326` (the file ends at 326), **which is Windows-only today, and whose `an_absent_root_is_probed_once_per_recheck...` (`:250`) expects 11 probes with the volume mounted: the new schedule tests get a platform-neutral, clock-driven form on the Posix fixture**; `fixture/state.rs:54,59`. (`library/src/park_tests.rs` is about lane parks, not this.)
- Docs and comments: `lib.rs:82-84,217,421`, `prober.rs:11-13`, `baseline.sql:256,264,1240`, and the re-export at `queue.rs:35`. `ROOT_RECHECK_SECS` and `FOLDER_RECHECK_SECS` stay as the fixed retry intervals; `ROOT_ABSENT` is a state value, not a time.

### Step 14: docs

The record header is already in (step 1). Live docs forbid `path:line` citations and need every path they name to exist; `cargo doc -D warnings --document-private-items` rejects an unescaped `<hash>` or `Arc<dyn ..>` in doc text.

- **`crates/README.md`** (live): the grid badges list (`:476`), the viewer section (`:480-507`: the info-line offline part and the recovery when the drive returns), the Find similar bullet (`:508`), the crop and cut bullets (`:537-543`: the offline group), and its `platform`, `jobs` and `app` bullets (additions: it has no mount-table text today).
- **`docs/reference/PROFILING.md:285`** (live; a measurement of 189,518 entries of 56 bytes): add a note that `Entry` is 80 bytes now; do not rewrite the measurement.
- `docs/reference/STORAGE.md:50-51` ("its files wait under the offline notice until the drive returns").
- `docs/reference/NOTIFICATIONS_DESIGN.md:71-72` says only that the resolver table is generated by `Notice::resolver_markdown`; the table itself is `crates/model/src/notice/resolver_table.golden`, which step 4's notice checklist updates, so the doc needs an edit only if its wording changes.
- **`NTFS_MFT_SCAN_PLAN.md`:** rows 1.12 and 1.13; the Status paragraph (`:1243-1244`); row 7.2 (`:69`); `:726,727` (the same bullet); `:741,757,760-761,767,789,803,805-810,1013,1088-1098` (**add the new stop reason to the no-interrupt rule**); `:1101-1110,1213,1221,1378-1385`; and the shared registration (D17).
- **`BOUNDED_MEMORY_PLAN.md`:** `:87,278,735` (VolumeGuard on the shared `guard`; `:278` is the writer prober, not the coordinator; `:98` and `:170` describe the pre-plan queue and "unplugged is offline, not missing", both still true); `:834,1313,1390,1406-1407,1420,1423,1647,2078,2089,2150`. The "56 B" text at `:87` and `:1647` was stale before this plan (`Entry` stays 80 bytes; a one-line note is enough); `:39` is a measurement and stays; `:834,1390,1420,1423,2078,2150` describe the writer's schedule and its test; `:2089` is Q-W2, "`PROBE_WAIT` of 5 s", whose loop this plan removes.
- `MULTI_DRIVE_LANES_PLAN.md:233-236` (the TTL).
- `IMPORT_FAILURES_PLAN.md:40,173,481`, and `:630` ("the drive's lane is retired within about 25 s", which is the 15 s TTL plus 10 s); `:45,483,514` mention the existing offline-file notice.
- `MOUNT_POINTS_PLAN.md:112,122,125-133,153-154,174`: `:112` and `:174` carry the TTL; `RootState` and `RootNote` derive "volume absent" a second time (use `status_of`); widen the lane volumes of work package 8 (`root_volumes` and the `lane_volumes` union, `:153-154`) in the fingerprint.
- `BACKGROUND_JOB_AUDIT_FIXES.md:148`; `SECURITY_FLOW_REVIEW.md:2138` (SEC-131: "the coordinator re-probes every `PLACE_TTL`").
- `DECODE_ONCE_PLAN.md:1087` is the I/O-read-error decision (`io_attempts`), referenced from D5 only; it has no TTL or unplug text, so nothing to edit.
- `docs/webclient/WEB_CLIENT_DESIGN.md:1430-1433` (the stale 56-byte text). Other records repeat it (`WEB_CLIENT_DESIGN.md:25,424,524,557,1330,1472,1676`, `DECODE_ONCE_PLAN.md:890`, `MERGE_PLAN.md:120,149,189`, `UROCISSA_COMPARISON.md:103`, `TYPE_MISMATCH_VALIDATION.md:258,283`, `WEB_CLIENT.md:217`, `INCREMENTAL_SYNC.md:156`, `WEB_CLIENT_RECONCILED.md:963`): records need only their header; low priority.

## Build order

0. `gallery::post` and the fit sink.
1. The spike and the plan record (done).
2. Inject `Mounts`, split read from write, the carry check.
3. `SystemReader`, `MountTable` (with `Fingerprint`) and the `MountSource` traits (leaf modules).
4. The fake source, `MountWatch`, `Backoff` in `pg-platform`, `Catalog::volume_records()`, the notice kind, the stub source and the activation trigger, `add_path` as a job, `Reachability`.
5. Consumers re-render (the registry and its thread), non-gallery.
6. The coordinator, level-triggered (the TTL stays; the `VolumeOffline` hand-back).
7. The real sources (the timers still present).
8. `Entry.volume`, `turns_queued` to `u32`, the grid read, the `perf_check` decision.
9. The model: the volume-ids role, the legend, the handler, the details path, the selection line, the wording.
10. Offline-item behaviour (Rust side).
11. QML: the badge, the shared tooltip, recovery for every media kind, every test and stub fix.
12. The coordinator's `PLACE_TTL` removal.
13. The writer.
14. Docs.

**Dependencies:**

- 0 stands alone; 2, then 3, then 4; 5 and 6 need 4.
- **7 needs 4, 5, 6 and the spike**: the level-triggered coordinator must exist before a source can make the table dynamic.
- 8 stands alone; 9 needs 4, 5 and 8; 10 needs 4 (the park-reason wording of its write status needs step 13's `Answer`, so that part lands with 13); 11 needs 9 and 10.
- 12 needs 6 and 7; **13 needs 4, 6 and 7**, and adds `Waker::notifier` (step 6 adds the writer wake that `Library::mounts_changed` uses); 14 comes last.
- Two separable trains exist if the owner ever wants them: the **badge train** (2 to 11, including 6, its safety net) and the **polling-removal train** (6, 12, 13). The plan keeps them in one, because step 6 is the safety net for a dynamic table, and 12 and 13 are the polling rule applied to the code that polled it.

## Tests

- **`Mounts` and `MountTable`:**
  - a root's fingerprint changes only when that root's mount point or its volume's GUID changes (an added letter elsewhere on the volume changes nothing), and is total;
  - `set` bumps the generation on any difference; equality is order-independent and covers every field; unknown against empty;
  - `status_of` returns the three states, including a shared-identity refusal (`Refusal::Shared`), an automount refusal, an unready mount, an unattributable one that affects nobody, and a mount with no identity;
  - `show` of an offline location names the drive;
  - `display_label`: RLO, control characters, `<b>x`, brackets, 200 characters, a lone surrogate.
- **`SystemReader`** (injected closures, `with_deadline`, barriers):
  - one hung mount does not hold up the others; reads run in parallel;
  - at most one outstanding read per key, and a dirty mark during a read re-runs it;
  - **eviction never clears the in-flight set** (hang, evict, re-add: one thread), and the global ceiling marks over-ceiling volumes unready;
  - a late finish sets `REBUILD` and wakes the worker;
  - an unchanged volume is not re-identified; an event on one volume re-identifies only it; **a relist makes no `identify` call for an unready entry**; a resume or an unmapped event re-identifies none;
  - an entry the listing lacks is evicted, so a returning volume is re-identified;
  - one volume's name error does not fail the read; a hung listing is bounded, and at most one is outstanding;
  - Linux: an autofs line never reaches `identify` (a panicking closure proves it) and lands in `refused`, a non-block-backed fstype likewise; a covered line (device mismatch) is not attributed; a bind mount; the udev label parse (an injected udev folder); the extended parser on fixtures (zero, one and many optional fields, escaped spaces, a source of `-`), with `mountinfo_reads_points_past_any_number_of_optional_fields` kept.
- **`MountWatch`**, with the fake source:
  - a burst coalesces into at most two reads; no read happens without an event or a ticket; an event during the first read triggers exactly one more;
  - **`Hint` unit tests for an event before `svc` is set** (union, `fetch_or`, merge-back after a failed read; no hook needed);
  - **a ticket completes on a no-op iteration, and `wait_for` reports `Read`, `Failed`, `Timeout` or `Stopped`**: a failed read gives `Failed`, a result is kept per ticket, a panicked worker gives `Stopped`;
  - the loop's invariant order (`RELIST` before `requested`; `begun` before the take);
  - a failed read retries with the `Backoff` and posts one notice that the next success resolves; `Unsupported` posts nothing; a registration failure is returned, and its notice posted after the inbox exists;
  - an `Injected` source through `App::open`;
  - GUID attribution of an unready mount (the catalog and in-session sources), two serials sharing a GUID, the GUID map bounded by the records;
  - `name_volume`, with a counting writer: not called without a difference, never erases a stored label or GUID, retried once the row exists, BUSY retried;
  - a label-only change publishes and an irrelevant `refused` change does not; a write that reports `visible = false` calls no listener and publishes nothing; a records change publishes; one bus event per change;
  - `add_folder` after a `locate` failure waits on the ticket (with a hand-written fake source in `pg-app`; **"off the GUI thread" is asserted in `pg-desktop-library`'s `add_path` test**), never when `Fixed`, and is released by `stop`;
  - an unknown id requests one reload, and does not loop;
  - `stop` is idempotent, callable from `shutdown`, `Drop` and the error path, completes within `MOUNT_STOP_WAIT` with a hung `identify`, and `subscribe` after it returns `None`;
  - the lock order: a listener that calls back into `MountWatch` does not deadlock, and the table write drops the old `Arc` outside the lock;
  - the records worker and the add-folder thread do not reopen a closed catalog, and `stop` joins the add-folder thread;
  - the rate limit spaces iterations only while events are pending; an event arriving during the gap is taken into the next read (the wake flag is not consumed); `stop` ends the gap wait at once.
- **The Windows source**, unelevated, through the `Registrar` fake and synthetic buffers:
  - the reconcile registers new links and unregisters gone ones, case-insensitively; retries a failed registration with the `Backoff`; treats access denied as terminal and degraded; retries an arrival with no key at most 6 times;
  - event-data decoding: a size below the header, a `DataSize` larger than the buffer, odd sizes, no NUL, `NameOffset` ignored;
  - the callback returns success for every action, and from a forced panic;
  - the stop path unregisters on the stopping thread, and leaks only if the unregister hangs;
  - **elevated** (`#[ignore]`d, `elevated_..._windows`): a VHD attach and detach, and letter and folder-mount assign and remove, each flip the table.
- **The Linux source:**
  - `poll` on `POLLPRI` returns 0 on an idle host (the no-spin guard; retried once, since it can flake on a busy namespace);
  - cancel by pipe and by drop;
  - the watch loop is generic over its fd and event mask, so the wake, the coalescing and the drop-joins-thread tests run on a pipe in any CI;
  - the kernel proof in a re-exec'd child runs in `just check-linux` and in CI (the settings of `1b1c59bf`, with the CI step moved in step 7). If a sandbox still refuses `unshare`, the test fails rather than skips: `check-linux` fails on any `skipped:` line;
  - a torn read re-reads once.
- **The coordinator:**
  - an answer whose fingerprint changed is re-asked, and one whose fingerprint did not is not: a USB plug does not re-probe another root or stop the single lane, and neither does an added letter elsewhere on the volume, **the new letter sorting both before and after the root's own**;
  - **a running or hung probe with a past `retry_at` does not make the wait zero** (count rounds);
  - **a scan moved back by a shrink is routed in the same round**;
  - **a refused scan whose volume flapped back online before `route()` is not held** (the hook's table, not a later one);
  - **a `FullRead` lane is not stopped by an unrelated root turning `Mounted`, or by a probe past its deadline**; a running `FullRead` is stopped only by its own volume going away;
  - after step 12, no timed re-probe of a healthy root remains, and `next` is `None` when idle;
  - a broken root retries with backoff; `Unplugged` on an offline volume is re-asked by its fingerprint;
  - **a queued scan on an offline root costs a bounded number of probes and coordinator rounds** (the spin guard: count both);
  - a newly requested scan re-asks and a re-pushed one does not; a scan for a root whose probe hangs is held until the probe deadline, then retried with backoff;
  - `UnreadableFiles` clears in single-lane mode when the stopped lane re-runs;
  - the `VolumeOffline` hand-back is held while the fingerprint still matches the refused one, and released when it changes; other refusals are not rescanned; a stale answer does not spin;
  - `on_failed` marks the mounted roots `stale` without retiring a single-root lane;
  - a lane stopped mid-walk by a fingerprint change leaves `missing = 0` (precedent `tests/stop_at_batch.rs`);
  - a table change between `Library::start` and the cell being set is not lost (the unconditional wake); a flap at the coordinator level.
- **The writer:**
  - parked work on a volume that came online is released and probed; **a volume that goes offline after the look and returns before the park does not stay at `MAX`** (the ungated release);
  - **a row parked at `MAX` by a second writer on the same catalog, for a volume this process already sees online, is released on the next iteration with no generation change**;
  - a mounted-but-away row retries at the fixed interval, and is not released by a table change;
  - `Unavailable` is `Offline` (parked at `MAX`) and is released when the serial turns `Online`; a timed-out probe is `Away`;
  - `Present` stores `MAX`, and a root with parked folders is not re-probed; **a `PRESENT`/`MAX` root is not released and not re-probed while its folders stay parked** (the perpetual-probe guard: count root probes over many iterations);
  - **a drive unplugged after its root was answered `Present`, with 10^5 parked folders, costs one chunked flip of the root and its folders, not a commit per folder**;
  - a deleted library folder on a mounted volume costs one root probe per `ROOT_RECHECK_SECS` and no folder probes;
  - `park_write`'s conflict clauses: `Offline` and `Away` replace each other correctly, and the root clause leaves a `PRESENT`/`MAX` root alone;
  - a restart marks only the rows below `MAX` due;
  - a probe answer wakes the writer (**the first tick's probes included**);
  - a parked-only drain with nothing due starts no probe (the outer loop still wakes every `IDLE_CHECK`, so the test asserts that, not "no wake");
  - `next_probe` ignores folders under absent roots and rows at `MAX`; a hung flight does not keep it due, and its deadline runs the apply step; a due row never gives a zero wait (the wait is floored by `next_tick`);
  - the apply step runs on a wake while probe starts stay paced (`tick(at)`); the start step sets `next_tick` on every pass; at most 16 probes are in flight;
  - `release_parked_on` releases only the `MAX` rows of online volumes, is chunked, and retries BUSY;
  - a finite `recheck_at` beyond the horizon is due (a clock jump back); a clock jump forward is capped by `IDLE_CHECK`;
  - the two SQL statements' query plans.
- **Consumers and offline actions:**
  - each handler (`fn(&mut State, event) -> Emit`, the pure `drives`) re-renders: the tree, the folder list, failed files, notices, lane labels;
  - the registry delivers once per event, calls a new registration once, coalesces with the flag cleared before the read, and drops a model's registration with the model;
  - `Reachability`'s answers (offline, unavailable, unknown table) in `path_of`, the write status and the viewer;
  - crop's and cut's `offline` group and counts; Find similar's gate; the viewer's cached-thumbnail fallback for an unreadable original; the "waiting for drive X" state (not "failed", not "turning"); the rescan lane note for an offline folder; the removal and Discard messages that say why they wait; the keyed animation and video failure wording;
  - the duplicate-label disambiguator in the tooltip, the tree and the `volume_names` join;
  - the activation invokable refreshes while the source is the stub or degraded, and not otherwise.
- **The catalog read:**
  - `Entry.volume` equals the volume's id for links on two drives, using `fixture::location`'s per-drive volumes (`fixture.rs:186-200`; `tests.rs:271-273`; `fixture.rs:235` is `files.volume`, not what the read uses), through `grid_sql`, `grid_entry` and `grid_entries`;
  - the plan assertions for `fo` in all three;
  - `turns_queued` round-trips as `u32`, and `queue_rotation` refuses at `u32::MAX`; `volume` saturates;
  - `Prepare::run` refuses an old layout with `None` or an unknown table before touching the catalog, and so does the resume path.
- **Model logic** (Qt-free):
  - the legend is 1 exactly for volumes in no mount and 2 for an unavailable one; an unknown table gives an empty legend;
  - a change flips them, assigns compare-before-set, and emits no `dataChanged`;
  - a list read before and after a replug gives the same answer;
  - the selection line's offline and unavailable words;
  - `settle_turns` with `prior` on volume A and `entry` on volume B keeps B;
  - `roles.rs`: unique names, every value role named, the reverse check, the length relation.
- **`post` and the sink slot** (D9); the words test with the new keys.
- **QML:**
  - the new properties in every instantiation (step 11); the badge visible or hidden through the legend;
  - **an unrelated rating `dataChanged` does not re-signal the volume ids** (count `onShownVolumeIdsChanged`);
  - geometry at narrow widths: hidden under 48, the constant size, **the bottom-left row narrowed so nothing overlaps at 60 px**; the SVG at `QT_SCALE_FACTOR=2`;
  - the Hud icon's `objectName` and its `visible` flip;
  - the shared tooltip is plain text (a label `<b>x` shows literally); `Accessible`;
  - the SVG decoded (the first-use check);
  - the failed mark hidden and the retry timer stopped while offline; the cell's thumbnail retry restarts when the state goes to 0;
  - `ImageLayers.retry()`, the video and animation restarts, and the viewer's call; **after `retry()` the viewer still navigates (the bindings survived)**, and a neighbour step after a reconnect shows the image;
  - the first-paint order: cells read online until the records publish;
  - **an empty legend and an out-of-range id read online with no runtime error**.

## Verification

1. Per crate, individual tests only: `cargo test -p pg-platform --lib mounts`, `-p pg-model`, `-p pg-catalog --lib` with the grid and park tests, `-p pg-client`, `-p pg-app`, `-p pg-jobs`, `-p pg-library`, `-p pg-writeback`, `-p pg-crop`, `-p pg-wording`, `-p pg-driver`, `-p pg-thumbs`, `-p pg-desktop`, `-p pg-desktop-core`, `-p pg-desktop-search`, `-p pg-desktop-shared` (the words test), `-p pg-desktop-library`, `-p pg-desktop-gallery --lib roles`. The full catalog suite (about 9 minutes) runs only once, at the end, and only when asked.
2. `just qmltest`, `just lint-qml`, `just lint` (clippy `-D warnings` including the wasm check, rustdoc, `markdownlint`, `check_doc_refs.py`, `boundaries.py`), `just modgraph`, `just check-linux` and `just shots`: only when asked. **`just check-linux` does not compile the Windows source; `just lint` on Windows does.**
3. An offscreen run (`QT_QPA_PLATFORM=offscreen`) with a synthetic library in a scratch `PG_HOME`. A real run reads the real table, so **to get "a mount table lacking one volume" without touching the system, change one `volumes.serial` in the scratch catalog to a value no mount has**. Screenshot the grid at two cell sizes, and the viewer line. Never run `gallery.exe` on `D:/PhotoGallery`.
4. The elevated tests need an elevated helper (UAC is silent here); each source is also proven unelevated. A windowed run with a VHD attach and detach needs the user's OK first (D11).

## Risks

- **The Windows mount-point source is proven on NTFS only.** On NTFS, letter assign and removal and folder-mount add and removal fired `NAME_CHANGE` within 0.1 to 0.2 s in the final runs (Step 1), but one earlier run saw an 8.6 s delay and a missed second add that were not reproduced or explained; the static read of `mountmgr.sys` predicts suppression it did not show. Other filesystems are unmeasured: until the user picks a rung of the fallback ladder (D1), their letter and folder-mount changes may be seen only at the next arrival, removal or resume event, or at the activation refresh. Modern Standby may deliver no resume.
- **The badge means "the place is reachable":** a file under a nested mount that is detached keeps reading online (`fo.volume` is the library folder's volume, D10), and `path_of` fails with a plain original error. Carrying a second id is the fix if it matters.
- A parked write or a scan root whose volume stays mounted but whose folder is missing is retried (the coordinator with backoff, the writer at a fixed interval), not by an event. A missing-path query did not wake the standby WD (Step 1); other drives are unmeasured.
- The instance cache (D7) trusts that a reformat fires the volume's own `DISMOUNT` and `MOUNT` (a read in flight is re-run, a vanished volume is evicted). A BitLocker unlock fires `MOUNT` (measured, D8). Linux mount ids are reused after umount.
- A locked volume the catalog never named (no recorded GUID) reads offline until it has been seen once (D8). Windows clones with equal serials merge (pre-existing; Step 1 showed that a clone beside its source gets a new GUID with the same serial). A volume crafted to carry a catalogued serial reads online and is rescanned (D16).
- **Linux automount points read offline** until something else mounts them (decided: no syscall touches them), and an idle-timeout expiry flips them offline and stops their lanes. A catalogued btrfs volume cannot exist today (every subvolume is refused).
- **Linux sandboxes (Flatpak, snap, containers)** see only their own mount namespace, so host hotplug may raise no event there (Flatpak's slave propagation probably shows `/run/media`; snap unverified). The activation refresh is then the only trigger, and the source cannot detect that case. A test or code path that unshares from a non-leader thread must read `/proc/thread-self/mountinfo`, not `/proc/self`.
- Access-0 opens and `CM_Register_Notification` are ordinary operations (Explorer does both), so the EDR risk is low.
- The wake evidence is one NTFS spinning disk (the Exos) and one WD (no wake from the access-0 open, the missing-path query, the root query, an identity read or `probe_place`'s device calls). The Toshiba stayed active after a successful standby command, cause unidentified, so it is inconclusive; an uncached directory read on a cold drive was not run; other media and filesystems are untested (D1, D7).
- A registered device-handle notification keeps PnP's own reference to the volume. Forced lock, dismount and detach with the registration live succeeded (Step 1); a USB safe eject is untested (it needs the user), and the MFT plan's guard has a stricter requirement (D17).
- A flap shorter than one coalescing window (offline and back between two reads) is invisible to the level comparison; an in-flight I/O on that lane just errors. An identity generation in `Fingerprint` would close it if it matters.
- **Two processes on one catalog can disagree about a volume** (a stale table in one): process B can re-park at `MAX` a row process A has just released, and A releases it again on its next iteration. This repeats at the tick or `IDLE_CHECK` pace until B's table updates: bounded, not an unbounded loop. A restart marks only rows below `MAX` due, so a CLI or driver start does not reset another process's offline rows.
- A root added to the catalog by another process (driver or CLI) gets a lane only at this process's next wake once the TTL is gone (step 12).
- `turns_queued` as `u32` is refused past `u32::MAX` (unreachable in practice); the sites are listed.
- The cloud-with-slash can be read as an online-only cloud placeholder: if `OPEN_ITEMS.md:142` is built, its mark needs a different shape, or this badge a distinct tooltip.
- The SVG's rendering in a shared (non-static) build or in CI depends on the kit's `qsvg` plugin (present in the dev kit, unverified elsewhere); no SVG precedent exists in the repo.
- The registry thread outlives a live reload by at most one event: a dev-only effect.
- Removing the coordinator's TTL and the writer's rechecks goes beyond the badge; it is the polling rule (Scope) applied to the code that polled the mount table.
