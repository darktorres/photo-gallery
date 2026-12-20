# Windows taskbar progress and error state

> Record: content as of commit `75417518`, 2026-12-04.
>
> Design v5. Not built. Nothing here is in the tree yet.

<!-- markdownlint-disable-file MD060 -->

The window's taskbar button shows the library job's progress: a bar that fills as the pass runs, paused in yellow, and red
when files have failed. The desktop shows the same state in its status bar; this plan covers only the Windows taskbar.

## Behaviour

| Snapshot | Taskbar |
|---|---|
| Failing, pass running, total known | Error (red) at `done / total` |
| Failing, otherwise | Error (red), full |
| Paused, pass running, total known | Paused (yellow) at `done / total` |
| Paused, otherwise | Paused, full |
| Pass running, total known | Normal at `done / total` |
| Pass running, total unknown | Indeterminate |
| Nothing running, nothing failing | None |

"Failing" is true when the inbox lists a failure entry: a `ThumbsFailed`, `BordersFailed`, `ImportFailed` or
`ScanFoldersFailed` notice. A pass with failed files in it is also failing while it runs. Failing beats paused, and a
state that needs a value shows the full bar when the total is unknown or no pass is running.

### Decisions

- **Red during a running pass** shows at the pass's progress. The alternative is red only when idle.
- **Failing beats paused.** While paused with unresolved failures, the bar is red and the yellow never shows.
- **Unknown total shows full.** During a scan that turns red, the bar looks complete. This is a known limitation.
- **Scan failures count.** An unreadable folder turns the bar red, as any other failure does.

### Why presence, not counts

The inbox's per-ledger counts (`InboxCounts`) are read only while the inbox is open (`app/src/inbox.rs:71`, `model/src/inbox.rs:72`).
Failing is therefore read from the listing: an entry whose notice is one of the four failure kinds. A ledger is listed only
while it is shown, which already excludes dismissed ledgers (`catalog/src/ledger.rs:72`), and hidden rows are not live
(`ledger.rs:799`). So dismissing a ledger clears the red, a Retry clears it (the thumbnail and border rows go, and the
import rows are hidden while pending), and new failures bring it back.

## Verified against the code

- Dismissing a ledger moves `dismissed_to` and hides it (`ledger.rs:72-76`).
- Retry removes the thumbnail and border rows (`ledger.rs:82-84`). The import rows are hidden while pending and not live
  (`ledger.rs:743`, `:799`).
- Pausing fires the progress change: `Control::set_paused` ends with `changed()` on both branches
  (`jobs/src/control.rs:396`), so the taskbar updates on pause and resume.
- `Library` is created inside each window (`desktop/qml/Main.qml:164`), so its state is per window.
- The inbox's `InboxEvent::Changed` carries the full listing, so the taskbar needs no second read of the catalog.

## Design

### Components

1. **`crates/platform/src/taskbar.rs`** (new, declared in `platform/src/lib.rs`). This is the only place that makes Win32
   calls, as `picker.rs` does.
   - `pub enum Shown { None, Indeterminate, Normal { done, total }, Paused { done, total }, Error { done, total } }`.
   - `pub struct Taskbar`, which wraps `ITaskbarList3`. `Taskbar::new(hwnd)` runs `CoCreateInstance(CLSID_TaskbarList)`
     and then `HrInit`. `Taskbar::set(Shown)` calls `SetProgressState` and `SetProgressValue` and returns `io::Result`.
   - `Taskbar` is `!Send` (a `PhantomData<*const ()>` field), so it stays on the Qt thread, where COM is initialized as a
     single-threaded apartment.
   - Off Windows, `Taskbar` is a no-op.
   - Uses the `windows` crate, with `Win32_UI_Shell` and `Win32_System_Com`, both already enabled in the workspace.
2. **`crates/desktop/src/taskbar.rs`** (new). Three pure functions, so they can be tested without Qt or COM:
   - `failing(listing: &InboxListing) -> bool`: true when any entry's notice is one of the four failure kinds.
   - `shown_of(progress: &Progress, paused: bool, failing: bool) -> Shown`: the table above.
   - `quantize(done, total) -> (u64, u64)`: scales to 1000 steps and clamps `done` to `total`.
3. **Window hook.** A native event filter on the window handles the registered `TaskbarButtonCreated` message. The filter
   recreates the `Taskbar`, clears the dedupe state, and asks for a refresh. This covers Explorer restarting, which removes
   the window's taskbar button and its state.
4. **`refresh_taskbar()`** (desktop, Qt thread). The only path to COM. It runs on progress passes, inbox changes,
   visibility changes, and attach.
   - Progress passes come through the existing `on_pass` (`desktop/src/library.rs`).
   - Inbox changes come through a second pump, in the same pattern as `pump::start` for library changes, coalesced in the
     existing `Pending` record and taken on the Qt thread.
   - A visibility change comes from `Main.qml`.
5. **Ownership.** `LibraryRust` holds the `Taskbar`, the dedupe state, and the window handle. Live reload creates a new
   `Library`, so all of it resets with the window.

### Window identity

The window is passed explicitly: `Main.qml` gives its root `ApplicationWindow` to the `Library` object when it starts. The
handle comes from that window. `main_window_handle()` (focus-based) stays with the picker, because its dialog owner is the
focused window. The taskbar doesn't use it, because live reload opens a second `Window` on a failed load
(`desktop/cpp/live_reload.cpp:63`).

A window that is hidden, or has no native handle yet, has no `Taskbar`. Its visibility change creates one.

### Threads

Everything that touches COM runs on the Qt thread. The inbox's events arrive on the inbox's thread and are handed to the Qt
thread through the pump. No COM call is made from the inbox's thread.

### Dedupe and quantization

`set` is called only when the shown state changes, compared after quantization. Values are scaled to 1000 steps, so a pass
with thousands of files doesn't make thousands of COM calls.

### Failure handling

- A failed call is logged once through `tracing` and the `Taskbar` is dropped. The next refresh recreates it, with `HrInit`.
- Nothing on the progress path fails because of the taskbar.

## Phases

1. **Platform seam.** `taskbar.rs` in `platform`: `Shown`, `Taskbar`, the `!Send` marker, the non-Windows no-op.
2. **Pure logic.** `failing`, `shown_of` and `quantize` in `desktop/src/taskbar.rs`, with their unit tests.
3. **Wiring.** `LibraryRust` state, the window attach from `Main.qml`, the progress and visibility refreshes, the inbox
   pump, and the `TaskbarButtonCreated` filter.
4. **Verification.** The unit tests, then the windowed checks below.

## Tests

Unit tests, run natively on Windows with plain cargo, batched until all phases are in:

- `shown_of`: each row of the table, the priorities (failing over paused), clamping, and the full-bar rule.
- `quantize`: scaling, clamping, and zero totals.
- `failing`: each failure kind; a dismissed or hidden ledger does not count; `Unknown` notices do not count.
- The dedupe decision as a pure function.

Windowed checks, which need a real taskbar. Run them on a scratch catalog (`PG_HOME`, `PG_CATALOG_DIR`, `PG_PREFS`), never on
the real one:

- A run with a known total: the bar and its value.
- A run with failures: red.
- Pause and resume.
- Dismissing and retrying failures.
- Restarting Explorer while failures are listed: the red comes back.
- Minimizing, restoring, and live reload.

The offscreen platform has no taskbar, so these can't run in CI.

## To confirm while building

- The exact `TaskbarButtonCreated` behaviour under the `windows` crate, and that the message is registered before the
  window is shown.
- That `HrInit` is required before the other `ITaskbarList` calls. The design assumes the Windows documentation is right.
- That a cxx-qt bridge can pass the `ApplicationWindow` to `Library` without a new wrapper type.

## Not in scope

- The desktop's status bar: it already shows per-lane progress (2026-12-19: one summary line, which opens a card with each lane's row, `TaskIndicator.qml`).
- A taskbar overlay icon for the failure count.
- Notification toasts.
