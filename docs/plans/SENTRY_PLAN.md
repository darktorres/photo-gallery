# Sentry plan: errors, panics and crashes from the app

> Record: v3, written 2026-12-04 at HEAD `7df27365`, revised after two adversarial reviews (section 19). Design only:
> nothing here is built or run. Every fact about the code cites its file. The server is configured (section 16 lists
> what remains to check on it). Section 19 records each review finding and how it changed the design.

## 1. Summary

The app reports to the self-hosted Sentry at `https://sentry.techtorres.uk`, org `sentry`, team `photo-gallery`, projects
`gallery` (release builds) and `gallery-scratch` (development and tests). Reporting is opt-in. Nothing leaves the machine until
the user says yes. An event carries no path, file or folder name, URL query, Yandex data, or user name. Its only free text is a panic's
`&'static str` message, which is a literal from the source code, not runtime data (a formatted panic message is dropped). Warnings are sent as breadcrumbs with their callsite and
allow-listed fields only, with no text (section 22, O6). A native-crash dump is the one
exception to "no paths": it carries the install folder and the loaded-module paths, and the consent dialog says so before
anything is sent (section 9.5).

The design has five parts:

1. **Errors and warnings.** A `tracing` layer that the existing log pipeline already has a slot for. It forwards `error`
   records as events and `warn` records as breadcrumbs.
2. **Panics.** The panic callback that `pg-log` already calls, extended so that several listeners can register and the
   panic's location and "caught" state reach them.
3. **Native crashes.** An out-of-process crash handler in pure Rust (a self-spawned child of `gallery.exe`), writing
   minidumps to `<home>/crash/`. The dumps are uploaded at a later start, once the user has said yes.
4. **Qt.** A Qt message handler that forwards warnings and errors (including QML errors) into the same tracing stream.
5. **Symbols.** Release identity from the build (git sha), path-remapped debug info, and PDB upload at deploy.

The main decisions, with the revisions from v1 marked:

| ID | Decision | Choice |
|----|----------|--------|
| D1 | Consent | **Unset** by default, stored in `<home>/report-consent.json`. Nothing is sent. Crash dumps are still written locally and offered once at the next start. **Off** sends nothing and writes no new dumps (the crash child is told to stop, and the handler stays attached but writes nothing until the next start). A corrupt consent file means Off. **On** sends. |
| D2 | Code location | New crate `crates/report` (`pg-report`). `pg-log` gains a generic layer slot and a multi-listener panic callback. It does not depend on Sentry. |
| D3 | Native crash path | **Revised.** Pure Rust: the `sentry` crate for events and uploads, plus an out-of-process handler (`crash-handler` and `minidumper`, to be verified in phase 5), run as a child of `gallery.exe`. v1 leaned to `sentry-native`, but it needs a third binary, a C build under the static Qt toolchain, and a C FFI surface. Fallback if the spike fails: `sentry-native` with crashpad. |
| D4 | What is sent | Errors as events. Warnings as breadcrumbs. Info, debug and trace stay in the run file. Sessions, performance traces and Sentry Logs are off. |
| D5 | How data is kept out | An allow-list of fields per record kind, plus a redactor for free text, paths and URLs. Test-enforced (section 9). |
| D6 | DSN | Compile-time for release builds (`option_env!("PG_SENTRY_DSN")`, set in `.env`, which `dotenv-load` reads). Run-time override `PG_SENTRY_DSN`, read only in a `report-dev` build (section 6). `PG_SENTRY=0` disables everything. |
| D7 | Server | Done: team `photo-gallery`, projects `gallery` and `gallery-scratch`. |
| D8 | User identity | **None.** No installation id and no user id. The server's IP scrubbing is a project setting, checked through the API (section 16). v1's random install id is dropped: the fingerprint is enough for grouping, and an id would be the one persistent identifier in the system. |
| D9 | Scope | `gallery.exe` only. `pg-driver` is a developer tool, runs without a window, and does not report. |

## 2. Scope

In scope: every `tracing` error and warning in the crates `gallery.exe` links; every panic on any thread; native crashes
of `gallery.exe` (access violations, aborts, stack overflows, heap corruption where the handler can still run); Qt
warnings, critical messages and uncaught QML errors; release identity and symbols for the window binary.

A crash dump is the one place data from any module can leave: its thread stacks and module list are not filtered by
module, so a Yandex local on a stack can be in a dump. Section 9.5 discloses this; it is not a Yandex exemption.

Out of scope: `pg-driver`; the Yandex data path (never reported, section 9.4, except as section 9.5 states for dumps); performance tracing, session tracking and
analytics; screenshots, session replay and clipboard or pictures; Linux and container builds (the CI container runs
tests only; the app ships for Windows). Crashes before the configuration loads (section 13) are not captured by the
crash handler; they are still in the run file's fallback log.

## 3. Requirements

Each requirement is testable. Section 17 gives the check for each one, and section 20 gives the phase that runs it.

- **R1.** With consent Unset or Off, no network connection to the DSN host is opened, by any code path, and no record is
  forwarded. (Test: a loopback fake server, section 17.)
- **R2.** With consent On, each `error` record yields at most one event per fingerprint per run, and each `warn` record
  yields at most one breadcrumb.
- **R3.** No event JSON contains a path, a file or folder name, a URL query, a cookie, a token, or the Windows user name,
  after redaction. Breadcrumbs carry no text (O6), so they have nothing to redact; a panic message is redacted (9.2). Events carry no catalog or metadata values, because they carry no free
  text. Dumps are covered by disclosure, not by R3 (section 9.5). Tests use synthetic values for each.
- **R4.** Nothing on the UI thread or the startup path waits for the network. Capture and flush run on the forwarder
  thread (section 8). The only waits are: a bounded wait (1 s) on an unrecovered panic or a fatal Qt message; a bounded
  flush at exit (2 s, section 13); and the crash child's handshake, which runs on a background thread (section 11.1).
- **R5.** The run file keeps every record regardless of consent. Reporting is additional.
- **R6.** Dumps are written under `<home>/` only (the app's rule: nothing of the app's outside its home; `crates/README.md:314-316`).
  Dump files are bounded in count (the newest 20, the same rule the run files use: `crates/log/src/pipeline/file.rs`).
- **R7.** An unrecovered panic flushes its event with a bounded wait (1 s). A recovered panic never waits.
- **R8.** A build with `PG_SENTRY=0`, or without a DSN, contains no Sentry code paths that run.
- **R9.** Every event and dump carries the release (`gallery@<version>+<sha>`) and the environment (`development` or
  `production`), so a report is traceable to a build and a PDB.
- **R10.** Enabling or disabling reporting never requires a catalog change. A missing consent file reads as Unset; an
  unreadable or corrupt one reads as Off and is left in place (section 7). The preferences file is not involved.

## 4. Current state (verified by reading)

- **Entry and install order.** `gallery.exe` is `#![forbid(unsafe_code)]` with `windows_subsystem = "windows"`
  (`crates/gallery/src/main.rs:4` for the `forbid`, `:6` for the subsystem; `main` calls `pg_desktop::run`). `pg_desktop::run` installs the log first
  (`crates/desktop/src/lib.rs:101`), then loads the configuration (`pg_app::Config::from_env`, line 121), sets the
  home and attaches the log (lines 126-128), and installs the panic box (`panic_log::install`, line 128). `app::open`
  comes after.
- **Log pipeline.** `pg-log` owns the one subscriber and the one panic hook (`crates/log/src/pipeline/panic.rs`). It
  already takes a generic extra layer for the driver's console (`install_with_stderr<L>`, `crates/log/src/pipeline/install.rs:111`).
- **Panic callback is single-listener.** `on_panic(callback)` stores one `fn(&str, &str)` in a `OnceLock`; the first
  registration stays (`panic.rs`). The callback gets the message and the backtrace, not the location. Both need changing (section 10).
- **Caught panics.** `pg_jobs::panics::caught()` says whether the job on this thread caught a panic. `crates/app/src/lib.rs:50`
  defines a wrapper, `pg_app::panic_caught`, which calls it. `panic_log::recovered` also keeps a thread-local flag
  (`crates/desktop/src/panic_log.rs`). Two flags for the same fact; the design uses one (section 10).
- **Native crashes.** `panic_log.rs:8` says: "Crashes that aren't panics ... still end without a trace: that needs a
  minidump writer, which isn't here yet."
- **Qt messages.** No `qInstallMessageHandler` exists in `crates/` (a search finds none). Qt's default handler writes to
  stderr, which a windowed program does not show.
- **Preferences.** `gallery.json`, a `serde(default)` struct with a version (`crates/app/src/prefs.rs`), read through
  `PrefStore`. Its path is `layout.prefs()`, overridable by `PG_PREFS`. A new field defaults cleanly.
- **Dependencies and policy.** `unsafe_code = "deny"` at the workspace (`Cargo.toml:88`), with `#[expect(unsafe_code, reason)]`
  at each use (the desktop's bridges do this). `deny.toml` allows MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-3,
  ISC, Zlib, 0BSD, MIT-0, Unicode-3.0, Unlicense and CC0, and has three per-crate licence exceptions. Its `deny` list
  restricts several crates to named wrapper crates (`deny.toml:60-90`). `rust-version = "1.89"`.
- **TLS.** The app's network stack is Windows Schannel: `ureq` with `native-tls` (`Cargo.toml`), and Qt's `QSchannelBackend`
  (`crates/desktop/cpp/static_qt.cpp`). A Rust-TLS transport would add a second TLS stack and a second CA bundle (the
  existing `webpki-root-certs` licence exception exists only because of Yandex's client, `deny.toml`).
- **Build and deploy.** `just deploy` copies `gallery.exe` and its DLLs; `just deploy release pdb` also copies the PDB
  (`Justfile:73`). `.env` is loaded into every recipe (`set dotenv-load` at `Justfile:6`). No build script captures the git sha.
- **Retention precedent.** Run files keep the newest 20 (`crates/log/src/pipeline/file.rs`, its `sweep_runs` test).
- **Server.** The org `sentry` has one team per app and environments `development` and `production` on existing projects.
  The DSN key endpoint returns a `minidump` URL, so the server accepts minidumps (`/api/9/minidump/`).

## 5. Architecture

```
gallery.exe (pg_desktop::run)
 ├─ pg_log::pipeline::install(extra layers: [pg_log's report layer])   // one subscriber, as now
 │     tracing events ──► run file (every record, always, R5)
 │                    └─► pg_log's report layer (max_level WARN), which calls pg_report's `ReportSink`
 │                            ├─ Unset/Off: drop
 │                            └─ On: redact (section 9) ──► sentry client ──► transport (native-tls) ──► sentry.techtorres.uk
 ├─ panic hook (pg-log) ──► listeners: [panic_log::show_box, pg_report::on_panic]
 ├─ Qt message handler (cpp) ──► pg_report::qt_message ──► tracing (same stream)
 └─ pg_report::start(config)               // after Config::from_env, before app::open; reads report-consent.json itself
       ├─ client (only if On and DSN)
       ├─ crash server child: `gallery.exe --report-crash-server <socket>` (only if not Off)
       └─ pending dumps: upload if On, offer if Unset
```

`pg-report` depends on `pg-log` for the types it needs (the record shape, the panic report struct) and on the `sentry`
crate and the crash crates. `pg-log` depends on neither. `pg-desktop` depends on both and wires them at startup.

New crate: `crates/report`, `pg-report`, `#![deny(unsafe_code)]` at the crate root, with `#[expect(unsafe_code, reason)]` and a `// SAFETY:` comment
at the one place the crash handler's event is made. In `crash-handler` the unsafe items are `make_crash_event` and the
`CrashEvent` trait; its `CrashHandler::attach` is a safe function (checked against the crate's source, API check, section 15).
Modules: `consent` (the state and its transitions), `redact` (section 9), `layer` (the tracing layer), `panic` (the listener),
`qt` (the bridge function), `client` (the sentry client, its options and its flush), `crash` (the handler, the child,
dump discovery and upload), `config` (DSN, environment, release).

## 6. Configuration and identity

- **DSN.** `option_env!("PG_SENTRY_DSN")` at compile time, so a release built from `.env` carries its DSN. An empty or
  absent compile-time DSN means no client, R8. The run-time variable `PG_SENTRY_DSN` is read **only** in a binary built
  with the cargo feature `report-dev`, which the release recipes never enable (second review, finding 6: a release build
  with no DSN must not start a client because someone set a variable). A scratch run uses a `report-dev` build, so it
  points at `gallery-scratch` by its variable, not by a rebuild.
- **Kill switch.** Two switches, both stopping every path in section 5: a build with no compile-time DSN (a build with
  no `PG_SENTRY_DSN` in `.env` at build time), and `PG_SENTRY=0` in the environment of a run. The first is a property of
  the binary; the second is a property of the run. Consent (section 7) is a third, separate gate, and it applies to
  every build that has a DSN.
- **IP addresses.** The SDK does not send the client's IP by default, but the server may store one from the request. The
  project's IP-address scrubbing is set on the `gallery` and `gallery-scratch` projects and checked through the API, not
  assumed (section 16).
- **Environment registry.** Every variable the app reads goes through `crates/platform/src/env.rs`, the one place that
  reads them (`env.rs:1-6`). `PG_SENTRY_DSN` and `PG_SENTRY` are added to its `Var` list, and `tools/test_ci_files.py`
  (around line 506-519) fails on an unregistered name, so the test is the enforcement. `PG_SENTRY_DSN` also needs a line
  in `.env.example`. The compile-time read is the one read outside `env.rs`, because it happens at build time. Phase 1 checks its form against the build-script rules in `tools/boundaries.py`;
  `build.rs` declares it with `cargo:rerun-if-env-changed=PG_SENTRY_DSN`, and `tools/test_ci_files.py` is extended to
  check that declaration.
- **Layers.** The new crate needs a line in `tools/crate-layers.txt` (the layering file that `tools/boundaries.py`
  checks), and `desktop` must list `report` as a dependency it may use.
- **Environment.** `production` for release builds, `development` for `just build`, `test` for the test harness. These are
  the names the server's projects already use.
- **Release.** `gallery@<CARGO_PKG_VERSION>+<sha>`. The sha is captured by a new `build.rs` step (`git rev-parse --short=12
  HEAD`, plus `-dirty` when the tree has changes). With no git (a tarball build) the sha is `unknown`, and the release
  says so.
- **Identity.** None (D8). The sentry SDK's `send_default_pii` stays false. No `user` field is set.
- **Sample rates.** Errors `1.0`. Traces, profiles, sessions and logs disabled. Breadcrumbs capped at 50.

## 7. Consent

States: **Unset** (default), **Off**, **On**. Stored in their own file, `<home>/report-consent.json`, not in
`gallery.json`: `{"consent": "unset" | "off" | "on", "offered": false}`. The reason is the second review's finding: the
preferences store moves a corrupt `gallery.json` aside and loads defaults (`crates/app/src/prefs.rs:180-186`), which would
turn a stored Off into Unset on the next start. The consent file has one reader, `pg-report`'s, used both before the window
(section 13) and by the settings panel. Its rules:

- Missing file: Unset, `offered: false`.
- Unreadable or unparseable file: **Off**, and the file is left in place, not moved aside and not overwritten. A notice
  on the window says why. Only an explicit choice in the dialog or the settings panel rewrites it.
- Writes are atomic (a temporary file, then a rename), and each write is one choice, so a crash mid-write leaves the old
  value.
- `offered` is a list of the dump names the startup offer has already shown, at most 20 (the retention limit), pruned when
  the dumps are deleted. The offer is shown when a pending dump is not in the list. A boolean could not do this: a new dump
  after an offer would never be offered (third review, finding 10).

| Behaviour | Unset | Off | On |
|-----------|:----:|:---:|:--:|
| Run file records | yes | yes | yes |
| Crash handler runs; dumps written under `<home>/crash/` | yes | no | yes |
| Events and breadcrumbs sent | no | no | yes |
| Pending dumps uploaded | no | no (kept; deleted only by *Don't send*) | yes |
| Startup offer dialog | yes, once per pending dump set | no | no |

Transitions:

- **Startup offer.** If Unset and pending dumps exist, show a dialog once after the window is up (never before the
  startup work starts). The dialog states what is sent and that a dump includes a memory snapshot that may contain file
  paths. Its buttons: *Send* (sets On, uploads), *Not now* (stays Unset; the dumps stay, newest 20), *Don't send* (sets
  Off; deletes the dumps). Strings are Fluent (`.ftl`), as every other user-facing string.
- **Settings toggle.** A preference "Send error reports" in the settings panel, with the same wording, plus a
  "Send a test report" button. The button is enabled only at On. Pressing it is an explicit user action, and it sends one
  fixed event, with a constant message and the release metadata and no records from the run. It is the one send that does
  not come from the log, and it is the only path that sends without a logged error.
- **Runtime change.** Turning On starts forwarding at once. Starting the crash handler needs a start, so the panel says
  "Crash reports start with the next start." Turning Off stops forwarding at once. The crash child is told over its socket
  to stop writing dumps (a `disable` message the parent sends on the Off transition), so a crash after Off in the same
  session writes no dump. The child itself exits when the parent exits. The exception handler stays
  attached until then, and it writes nothing while the child is disabled.
- **Off clears what is queued.** The forwarder re-checks consent before every capture and before the run-end summary (a
  queued item does not send after Off). On Off the forwarder drops its client without a flush, and the SDK's queue is
  discarded, so events already queued at the moment of Off are lost. That is accepted: Off means nothing more is sent.

Not in this version: a consent per dump, or a consent per machine rather than per data folder. The consent file is per
data folder, the same scope as the catalog.

## 8. Event pipeline

- **The layer.** The layer is a `tracing_subscriber::Layer` in `pg-log`, because `pg-log` is one of the three crates that may
  use `tracing_subscriber` (`tools/boundaries.py:99`, rule 6; `crates/README.md:196`). `pg-report` does not depend on
  `tracing_subscriber`: it implements a `ReportSink` trait, which the layer calls with a plain record (target, level, line
  and allow-listed fields). The layer is attached with a per-layer filter,
  `layer.with_filter(LevelFilter::WARN)`, so only warn and error events are delivered to it. A layer-level
  `max_level_hint` is not enough: the other layers' Info events still reach it, so the filter must be on the layer
  itself. On each delivered event it asks the sink, which checks the consent state (one atomic load). Off or Unset: return. On: convert to an
  event or breadcrumb (section 9) and hand it to the client.
- **Before start.** The layer is installed with the log, before the configuration exists. Until `pg_report::start` runs,
  error and warning records go into a fixed ring of 32 (redacted at intake, so the ring holds no raw text). `start`
  drains the ring if consent is On, and drops it otherwise. The ring is a fixed array, not a growing list.
- **Event content.** An error record becomes an event that carries its **callsite identity** (`target`, the line of the
  emitting macro, `level`) and its allow-listed fields (section 9.1), and no free text. The run file has the text; the
  report has the place the text came from. A panic is the one exception: its message is kept, after redaction (section 10).
  A Qt message carries its category and, where Qt provides one, its callsite (section 12). Never its text. This removes the
  free-text risk from the highest-volume path. Warnings are breadcrumbs with the same content: callsite and allow-listed
  fields, no text (section 22, O6).
- **Dedupe.** A fixed table of 256 fingerprints per run. The fingerprint is `level`, `target` and `line`, not the
  message, so a message with a changing number still dedupes. The first occurrence is sent at once. Repeats are counted,
  and a summary event carries the count when the run ends. (The table does not evict: once full it only counts overflow.) When the table is full, a
  new fingerprint is **not** sent: it increments an overflow counter, which is sent in the next summary. An overflowed
  callsite therefore sends nothing on repeat (second review, finding 3: sending every occurrence of an overflowed callsite
  would be unbounded). The first occurrence of a new fingerprint is sent only while the table has room. This bounds a
  crash loop and a Qt warning storm with a fixed-size structure.
- **Target allow-list.** The layer forwards only records whose target begins with `pg_` (the app's crates) or is the Qt
  bridge's target (`pg_desktop::qt`). Third-party targets (`ureq::`, `hyper::`, and the `log` crate's bridged records, which
  keep their own targets, `deny.toml:89`) are dropped. This is structural: a dependency's warning cannot reach the report,
  whatever it says.
- **Breadcrumbs.** `warn` records only, with target, level, callsite and allow-listed fields, and no text (O6). Capped at
  50 per event (the SDK's `max_breadcrumbs`). The stall warnings from the watchdog are breadcrumbs too.
- **Thread.** No capture runs on the emitting thread. The layer hands the item to a bounded channel
  (`crossbeam-channel`, already a workspace dependency, `try_send`); a dedicated forwarder thread owns the SDK client and
  does every capture and every flush, including the shutdown flush (section 13). Two channels: a **normal** one for errors and warnings, which drops and counts when full,
  and a **priority** one, reserved for panics and fatal Qt messages, which has its own capacity (8) so that a warning storm
  cannot starve it. The layer, the panic listener and the Qt handler take no SDK lock and wait on nothing except, for an
  unrecovered panic or a fatal Qt message, the forwarder's acknowledgement (section 10).
- **Forwarder death.** If the forwarder thread panics, its receivers disconnect. The senders see the disconnect, the layer
  disables itself with an atomic flag, and one warn record goes to the run file. Nothing else changes.
- **Unwinding.** The Rust entry points called from C++ (the Qt handler's `qt_message`, section 12) catch unwinds
  themselves and return. A panic must not unwind through the cxx bridge, which aborts.
- **Transport.** The `sentry` crate with `default-features = false`, and the `ureq` feature with `native-tls` listed
  explicitly. The API check found that `ureq` carries no TLS of its own, and that the `native-tls` feature is also in the
  default `transport`, which selects `reqwest` as well. So the features must be listed by name, and a default build,
  which pulls in `reqwest` and rustls, is rejected (section 15). The SDK's own worker thread sends; the forwarder thread
  (above) calls capture and flush through `Client::flush`. Phase 1 builds the feature set, since `pg-report` depends on `sentry` from phase 1 on, and `cargo deny` runs against it.
- **Hot path.** Redaction runs on the emitting thread for the few records that pass the level filter. A warning storm is
  bounded by the dedupe table, and the redactor is linear in the message length (section 9.3).

## 9. Redaction

This is the part the design depends on most. Every item that leaves the process passes through it.

### 9.1 Field allow-list

The layer sends only the fields named in the allow-list for the record's kind. Everything else is dropped, not
redacted. The allow-list is a constant table in `redact`:

- Event fields: `kind`, `class`, `phase`, `stage`, `pass`, `outcome`, `code`, `attempt`, `count`, `duration_ms`,
  `status`, `reason`, `part`. Values are kept only if they are a number, a bool, or a string that exactly equals one of the allow-list's
  values (the emitter's enum names). A `tracing` field does not expose whether a string is `'static`, so the test is the exact match, not the type. A string field whose value is not one of those is dropped.
- Breadcrumbs: target, level, callsite and the allow-listed fields. No text (O6).
- Session metadata (for the `contexts` block): build version, sha, OS version, architecture, the locale's language tag.
  Not the data folder, not the pid, not the local UTC offset (the run file keeps those).
- Dropped outright: the `file`, `file_id`, `error` text of catalog and file ids, `path`, `url`, and every field of a
  `watchdog` snapshot (snapshots are not sent; their stalls arrive as warn breadcrumbs).

Current emitters that carry such fields (`crates/app/src/images.rs:163` `file = file_id.get(), error = text`, and
`crates/app/src/images.rs:345` `part = what, error = %other`) lose them at this layer. Their messages are handled by 9.3.

### 9.2 Path and URL redaction

Applied to every string sent (a panic message, event `exception.value`, `location`, backtrace frame file names,
and the allow-listed values):

1. **Roots.** The values of `PG_HOME`, `PG_CATALOG_DIR`, `PG_PREFS`, the install folder (`current_exe`'s parent), the
   build's source root (the remapped form, section 14) and `%USERPROFILE%` are added to the start tokens in item 2, so a
   root without a drive letter starts a run. Roots are **not** substituted inside a run. A substitution keeps the text
   after it: replacing only `C:\Users\Torres` in `C:\Users\Torres\Pictures\2019.Summer\IMG_0001.jpg` would leave
   `\Pictures\2019.Summer\IMG_0001.jpg` (third review, finding 1). Each run is replaced whole.
2. **Path shapes**: a drive path, a UNC path, a `file:` URL, and a relative path with separators. The rule, defined so that a test can
   generate its cases (second review, finding 9):
   - **Start.** A token (a run of non-space characters) that contains `\` or `/`, or begins `[A-Za-z]:`, `\\` (UNC),
     `\\?\` (which includes `\\?\UNC\`), or `file:`. A token with a separator is a path even without a drive, so
     `see foo\bar` redacts `foo\bar` (third review, finding 3). A URL is a token with `/`, so its host is redacted too;
     that over-redaction is accepted.
   - **Run.** The match runs to the first of: `"`, `<`, `>`, `|`, a newline, the end of the string, or two spaces. A single
     quote is not a terminator, because `O'Brien` is a folder name. A folder name with one space (`Summer 2019`) is inside
     the run. Over-redaction is accepted, because under-redaction is the failure this design rules out.
   - **Replacement.** `<path>`, plus the last segment's extension only when that extension is in the media and document
     list in the bare-names item below (matched case-insensitively, and kept as written). So `C:\Photos\2019.Trips` becomes `<path>`,
     and `C:\Photos\IMG_0001.JPG` becomes `<path>.JPG`. A quoted path such as `'C:\a b\c.jpg'` has `jpg'` as its last
     segment, which is not in the list, so it becomes `<path>`.
   - **Bare file names.** A separator-free stem followed by `.ext`, where `ext` is in the list below, is replaced by
     `<file>.ext`. The match is case-insensitive, and `ext` must not be followed by a letter or digit, so `IMG_0001.jpg:`,
     `"IMG_0001.jpg"` and `(IMG_0001.jpg)` all match (the fourth review's examples). The stem is any run of characters
     other than whitespace and `"'()[]|:,;`. The list:
     `jpe?g`, `png`,
     `tiff?`, `heic`, `webp`, `gif`, `bmp`, `raw`, `cr2`, `cr3`, `nef`, `arw`, `dng`, `orf`, `rw2`, `mp4`, `mov`, `mkv`,
     `avi`, `txt`, `json`, `log`, `pdf`, `sqlite`, `sqlite3`, `db`, `xmp`, `xml`, `csv`, `html`, `ini`, `cfg`, `toml`, `yaml`,
     `exe`, `dll`, `pdb`. Matching is case-insensitive, so `IMG_2019.JPG` counts, and `catalog.sqlite` counts.
     The list is a constant in `redact`, and the proptest draws from it. A bare name with
     a space (`my holiday.jpg`) keeps the words before the space. That is a known limit: such a name can reach a report
     only as a `&'static str` panic literal, which is written in source and reviewed (section 9.3). The backstop is not
     relied on for runtime text. The verbatim prefix `\\?\` is part of the start token in item 2, not stripped first, so
     `\\?\UNC\nas\share\x.png` becomes `<path>.png` in one run (third review, finding 1).
2a. **SDK-added strings.** The SDK adds fields the design does not name: `server_name`, `contexts`, debug images or
   modules with absolute paths, and stacktrace `abs_path`. One `before_send` hook walks every string in the event
   (recursively, through the serialized value), applies steps 1 to 5, sets `server_name` to none, removes every frame's `abs_path`, `filename` and `module`, and drops any module whose
   path is outside the install folder (or reduces it to its file name). The test in section 17 serialises an event and
   searches the bytes for drive and UNC prefixes.
3. **The user's name**: every occurrence of the Windows user name (`%USERNAME%`), case-insensitive, as a whole word, is
   replaced by `<user>`. This catches names in text that is not a path.
4. **URLs**: a URL is a token with `/`, so item 2 replaces the whole of it, scheme and host included. The query is never kept
   (`crates/log/src/pipeline/record.rs` already requires that the emitters keep queries out; this is the second check).
5. **Backtrace frames**: a frame keeps its function name and `line`, and loses its file,
   the SDK's `abs_path`, `filename` and `module` go too. The symbolicator uses the PDB, so grouping does not need the file. Standard-library and
   dependency frames follow the same rule.

Order matters: the path shapes (item 2) replace whole runs first, then the bare-name rule, then the user name (item 3). A root is never substituted inside a run (item 1). The result of
each step is checked by the proptest in section 17.

### 9.3 Free text in messages

A message is a formatted string (`tracing::warn!("{e}")`). The design does not try to parse it for structure. Its
exposure is limited by where it goes, and the guarantees are:

- **Events carry no free text** (section 8): an error record's event has its callsite and allow-listed fields only. A
  panic's message is the one free text an event carries, after 9.2.
- **Breadcrumbs carry no text (O6).** Emitter text reaches the server only through a panic's message. The breadcrumb
  residual the reviews found (bare file names, catalog counts, metadata values in warnings) is removed, not redacted.
  The redactor still runs on the panic message and on the SDK's own strings (9.2 step 2a).
- Residual, stated plainly: a panic's message can carry a bare file name or a value the redactor does not recognise. The
  panic message is the one place free text is sent, and the Phase 2 audit covers the panic sites as well.
- The audit (`git grep`, 2026-12-04): 122 `warn!`/`error!` sites under `crates/`, 50 of which interpolate a path-like,
  file-id or error value by a name heuristic. The sites that pass a path (for example `crates/desktop/src/lane_model.rs:236-245`,
  `crates/app/src/library.rs:595`, `crates/desktop/src/controller.rs:78`, `crates/desktop/src/providers.rs:73-208`) lose
  their text in reports, which is what O6 requires. Their run-file text is unchanged.
- A new emitter that puts a path into a message is caught by the source sweep (section 17), a Python scan under `tools/`
  (the second review's finding 11: the sweep reads source, so it cannot be a runtime unit test). It fails a
  `warn!`/`error!`/`panic!`/`expect` whose arguments name a path-like variable, unless the site carries a reviewed marker.
- The audit of the existing call sites (about 120, from `grep` for `warn!`/`error!` under `crates/`) is part of phase 2.
  Each site whose message interpolates an `io::Error` or a path is changed to report the error's `kind()` and a fixed
  phrase, where the path adds nothing a developer needs. The log file keeps the full text; only the report loses it.

Residual risk, stated: a free-text message can still carry a non-path identifier that the redactor does not know (a
hash, a rating's value). The guarantee is "no path, file or folder name, URL query, user name or catalog value", not
"no text at all". Section 19 records this as a challenge.

### 9.4 Yandex

Yandex data reaches a report by three routes, and the design closes each one directly:

- **Targets.** The layer drops any record whose target is in the Yandex set: `pg_yandex`, `pg_app::yandex`,
  `pg_desktop::yandex` and `pg_desktop::providers` (which warns about Yandex images, `crates/desktop/src/providers.rs:139-159`).
  A test sends a record from each target and checks that none is forwarded.
- **Text.** Events and breadcrumbs carry no free text (sections 8 and O6). The only text is a panic's `&'static str`
  message. A Yandex transport string (`YandexError::Transport(String)`) is therefore never in a report, whatever the
  record's target.
- **Fields.** Allow-listed fields take enum or constant values only (section 9.1). A Yandex value that is not one of them is
  dropped.

A source check is **not** used for Yandex. The first draft selected files by name, and the third review showed that it
over-selects (`crates/desktop/src/lib.rs` mentions Yandex but warns under the target `pg_desktop`, which is not dropped)
and under-selects. The three routes above are enforced by the layer and its tests, not by reading source. A dump is the
one route they do not cover (section 9.5).

### 9.5 Minidumps

A minidump is process memory, and it has structure the redactor never sees. It contains the **module list**: the full
path of `gallery.exe` and of every loaded DLL, and each module's PDB path. If the app or a DLL lives under the user's
profile, that path is in every dump, whatever the memory holds. It also contains any string the process held in its stacks
and in the memory the chosen dump type keeps. The design cannot filter a dump after the fact. The controls are:

- **Dump type.** The handler writes the smallest dump that still has the stacks, the module list and the thread list. The
  phase 5 measures what each choice contains (stacks only, normal, or with some memory), and the chosen one is recorded
  here. A dump with full heap memory is not used.
- **Consent.** Dumps are uploaded only at On, after the dialog has said so (section 7). The dialog text says the report
  includes the app's install folder and loaded-module paths, and a memory snapshot that can contain file paths.
- **Local.** Dumps stay under `<home>/crash/` and are deleted after a successful upload, on *Don't send*, or when they fall
  out of the newest 20.
- **R3 scope.** R3 (no sensitive data) covers the event JSON, and it is tested there. For dumps, R3 is replaced by the
  disclosure above: the dump carries the module paths, which the user is told about before anything is sent.

Residual risk, stated: a user who says Send sends those paths and any path in memory to their own server. That is a
consent the dialog discloses; it is not hidden from the user.

## 10. Panics

- **Listeners.** `pg-log`'s `on_panic` changes from a single `OnceLock<fn(&str, &str)>` (`crates/log/src/pipeline/panic.rs`,
  "the first registration stays") to a registration list (a `Mutex<Vec<fn(&PanicReport)>>`, written once at start).
  `PanicReport` holds `message`, `location` (file, line, column), `backtrace`, and `static_payload: bool`. The flag is set
  from the payload's type in the hook: `panic.rs`'s `payload_text` today folds a `&str` and a `String` payload into the same
  text (`crates/log/src/pipeline/panic.rs:55-63`), so the listener could not tell them apart. The change is to return the
  type with the text (third review, finding 2).
- **Listeners today.** `panic_log::show_box` (the error box, skipped when caught) and `pg_report::on_panic`. The report listener is registered first, so it runs first: `show_box` is modal and would hold the report back.
- **Flush.** `pg_report`'s panic listener sends the panic to the forwarder thread (section 8) on the **priority** channel
  (`try_send`, reserved capacity), then waits **only** when the panic is not caught. The wait ends when the forwarder
  acknowledges that the event was **sent**, or after 1 second, whichever is first. The forwarder captures and then calls
  `flush(1 s)` before it acknowledges. The acknowledgement is therefore "sent, or 1 s elapsed", not "queued". A caught
  panic never waits (R7). An unrecovered panic may abort (the `extern "C"` case, `panic.rs`), so this wait is what lets the
  event leave before the process ends. If even the priority channel is full, the panic is counted and not waited for.
- **What a panic event carries.** Its location (`target` and `line`; the hook's file is dropped at the listener), its panic type, and its message **only when the
  payload is a `&'static str`** (a literal in the source). A formatted payload (a `String`, which is what `format!`-built
  messages produce) is sent without its text: the location and type identify it. Second review finding 2: a bare name in
  `expect(&format!("bad header in {name}"))` would otherwise reach the event.
- **One source for "caught".** Today there are two flags. `pg_jobs::panics::catch` sets `CAUGHT`
  (`crates/jobs/src/panics.rs:22-32`), and `panic_log::recovered` sets its own thread-local `RECOVERING`
  (`crates/desktop/src/panic_log.rs:18-26`). The GPU path uses the second: `crates/desktop/src/gpu_device.rs:37` runs
  `recovered(ffi::make_gpu_device)` on a thread that is joined at startup (`crates/desktop/src/lib.rs:131`, `:191`). Two
  steps remove the split: `gpu_device` calls `catch` through `pg_app`'s re-export (`pg_app::catch_panic`, because desktop does not depend on `pg-jobs`, `crates/desktop/Cargo.toml:19-20`), and `RECOVERING` is deleted, with
  `panic_log::show_box` reading `pg_jobs::panics::caught()` (through `pg_app::panic_caught`, which already exists). Then
  one flag is set by every recovered panic, the GPU thread does not flush, and startup does not wait on it.
- **Listeners read the flag themselves.** `pg-log`'s normal dependencies do not include `pg-jobs`: it appears only under
  `[dev-dependencies]` (`crates/log/Cargo.toml:37`), so the production panic hook cannot call it. So `PanicReport` carries
  no `caught` field. The listeners, which run on the panicking thread, call
  `pg_jobs::panics::caught()` themselves. The `pg-report` crate depends on `pg-jobs` for that.
- **Hook discipline.** The hook must not panic and must not emit `tracing` events (`panic.rs` already says so). The
  listeners do not log; they hand the item to the forwarder and return.

## 11. Native crashes

### 11.1 Mechanism

- **Out of process.** The crash handler runs in a child process started from `gallery.exe` itself: `gallery.exe
  --report-crash-server <socket-name>`. The child is a minidump server (the `minidumper` crate's `Server`, whose `run` is a
  blocking loop that exits on a shutdown flag; API check, section 15). The
  parent registers an exception handler (the `crash-handler` crate's `CrashHandler::attach`), which connects to the child (`minidumper`'s `Client`) and asks it to
  write a dump when an exception occurs. Because the dump is written by another process, it works after heap corruption,
  stack overflow and access violations in Qt or libjpeg, where an in-process writer may not run.
- **One binary.** No third executable, no change to `just deploy`'s file list. The child is the same `gallery.exe`, started
  with a hidden argument, `--report-crash-server <socket> --home <path>`. The socket name and the home folder are passed as
  separate `Command` arguments (argv, never a shell string), so a path with spaces or non-ASCII characters is safe. `pg_desktop::run` checks it as its first statement (section 13,
  step 0), so the child starts no log, watchdog, audio or window.
- **Lifetime.** The parent holds the child's stdin pipe open. A watchdog thread in the child reads stdin to EOF and then sets
  the server's shutdown flag, so the child exits when the parent exits or crashes. This is not automatic: `minidumper`'s
  `Server::run` does not return when its client disconnects, and a child without the watchdog stayed alive after its
  parent exited (crash-path probe, section 19). The child's stdout and stderr are null: an inherited console handle kept
  the parent's shell waiting until the child was killed.
- **Socket name.** `minidumper` on Windows emulates Unix domain sockets over Winsock; it does not use named pipes, and a
  socket path is limited to 108 bytes (API check, section 15). The socket lives under `<home>\crash\`, so it stays inside the app's home (`crates/README.md:316`), and its name is short and unique per run (a random
  suffix). A home path too long for the 108-byte limit means no crash capture for that run: the start checks the length, writes a warn record, and does not start the child. The
  check has to run before the child starts. The probe's 141-byte socket path failed only at bind, with `specified path is
  too long`, after the child was already running, and its parent gave up after 5 s.
  Its stdio is null (the window has no console).
- **Startup.** `pg_report::start` starts the child before `app::open`, when consent is not Off. The child is started and
  its handshake awaited on a background thread with a 2-second bound, so the window never waits for it (R4). If the
  handshake fails, the run goes on without native-crash capture, with a warn record. Crashes before `start` are not
  captured (section 13).

### 11.2 Dump files and upload

- **Location.** `<home>/crash/<start>-<pid>.dmp`, with a sidecar `<start>-<pid>.json` holding the release, the run file's name
  (no folder), the OS version and the dump type. The parent sends this metadata to the child when it connects (the child holds it from the handshake), so the child writes the sidecar at the moment of the dump. A parent that has already died cannot write it, which is why the child, not the parent, writes it.
- **Upload.** At a start with consent On: each pending dump is sent as a Sentry minidump event (the SDK's envelope with the
  minidump attachment, to the `minidump` endpoint of the DSN). The API check confirmed that `sentry-types` has `AttachmentType::Minidump` (it creates an error event and is symbolicated,
  per its docs), and that `Envelope::filter` (`sentry-types/src/protocol/envelope.rs`) removes every attachment from an
  envelope with no event item. So the dump travels with its event, in one envelope, and `minidumper`'s
  `Client::request_dump` blocks until the dump is written. Phase 5 decides between the SDK's envelope and a direct POST to
  the `minidump` endpoint, whichever its check supports. On success the dump and its sidecar are deleted. On failure
  they stay, and the next start retries. The sidecar keeps an `attempts` count, and a dump is retried at a start only while `attempts` is below 3.
- **Retention.** The newest 20 dumps are kept (R6), the same rule as the run files.
- **Symbols.** A dump is symbolicated against the PDB with the same debug id (section 14).

### 11.3 Fallback

If phase 5's checks show the Rust path cannot give a usable dump on this toolchain (the crash handler does not fire in the static
Qt build, or the dumps are unreadable), the fallback is `sentry-native` with its crashpad backend, reached through a C++
shim in `crates/desktop/cpp`. It needs the third binary (`crashpad_handler.exe`) in `just deploy`, pinned by version and
SHA-256 in the Justfile, and a C build under the static Qt toolchain. The events path (section 5) is the same either way.
Only the crash mechanism changes.

## 12. Qt

- **Handler.** `qInstallMessageHandler` is installed in C++ (`crates/desktop/cpp`), once, before the engine loads. It keeps
  the previous handler and calls it after forwarding, so the stderr output is unchanged.
- **Mapping.** `QtDebugMsg` → `debug`, `QtInfoMsg` → `info`, `QtWarningMsg` → `warn`, `QtCriticalMsg` → `error`,
  `QtFatalMsg` → `error` (the process then aborts). Category from `QMessageLogContext::category`, with the file and line
  from the context reduced by 9.2 when they are present.
- **Release context: verified for the app's C++, partly for Qt's libraries.**
  - `qlogging.h` in the kit (`C:/Qt/6.12.1/msvc2022_64`, lines 151-157) defines `QT_NO_MESSAGELOGCONTEXT` whenever
    `QT_NO_DEBUG` is defined.
  - The app's C++ is compiled by `cxx-qt-build` at the pinned rev `dea8556` (`Cargo.toml:169`). Its `setup_cc_builder`
    (`crates/cxx-qt-build/src/lib.rs:768-775` in that checkout) defines `QT_NO_DEBUG` for every build that is not a debug
    build. So a release `gallery.exe` has no file or line on `qDebug`/`qWarning` calls from the app's C++.
  - Qt's own library messages depend on how the kit's libraries were built. The kit's CMake and qmake consumer settings
    define `QT_NO_DEBUG` for non-debug configurations (`lib/cmake/Qt6Core/Qt6CoreConfigExtras.cmake:15`,
    `mkspecs/features/qt.prf:18`). That suggests the release libraries were built the same way, but the DLLs were not
    checked, so this part is UNVERIFIED.
  - The design does not depend on the open part. Where a message has no context, the Qt handler reports the category
    alone as its callsite, and the dedupe fingerprint for that message is its level and category (not the text, so numbers in the text do not defeat dedupe; the fingerprint is never sent
    (it groups repeats on this machine only). The phase 4 test records which case the kit gives.
- **Forwarding path.** The handler calls a Rust function `pg_report::qt_message` through the desktop's cxx bridge. That
  function emits a `tracing` event on the target `pg_desktop::qt`, so the run file and the Sentry layer see it through the
  same path as every other record.
- **Reentrancy.** A thread-local guard: while the handler is forwarding, a Qt message that the forwarding itself causes
  (a log from inside tracing) is passed to the previous handler only. Without this, a loop is possible.
- **Threads.** Qt may call the handler from any thread. The Rust side is thread-safe (tracing's dispatch is). The handler
  must not call any Qt API.
- **QML errors.** An uncaught QML or JavaScript error is a Qt warning with a file URL and line. The URL is reduced by 9.2
  (the install folder becomes `<install>`), and the message text by 9.2 and 9.3.

## 13. Startup and shutdown

Order in `pg_desktop::run` (`crates/desktop/src/lib.rs`: audio at line 98, log install at 101, `Config::from_env` at 121):

0. The child-process dispatch is the **first statement** of `pg_desktop::run`, before the audio call (line 98) and the
   log install (line 101). If the process was started with `--report-crash-server`, it runs the minidump server and
   returns, with no log, watchdog, audio or window started. The dispatch is in `pg-desktop` and not in `gallery`'s
   `main.rs`, because `gallery` depends only on `pg-desktop` and `pg-platform` (`crates/gallery/Cargo.toml:20-22`), and
   the crash server needs `pg-report`.
1. `pg_log::pipeline::install` with the report layer (inert until `start`).
2. Qt message handler (installed before the QML engine loads; it may run before the configuration, so its records go to the pre-start ring).
3. `Config::from_env` (the configuration).
4. `pg_report::start`. Consent is needed here, before `app::open` creates the `PrefStore`
   (`crates/desktop/src/lib.rs` calls `app::open`, which opens the store at `crates/app/src/app.rs:132`). It is read from
   `<home>/report-consent.json` by `pg-report`'s own reader (section 7), not from `gallery.json`, so the preferences store's
   corrupt-file handling cannot change it. An unreadable or corrupt consent file gives **Off** (nothing sent, no dumps),
   and the window shows a notice saying why. `start` then starts the client if On, starts the crash child if not Off,
   drains the pre-start ring, and schedules the pending-dump step.
5. `app::open`, the window, and the startup offer dialog after the window is up.

The layer is given to `pg-log` through its install slot. That slot takes one optional layer today
(`crates/log/src/pipeline/install.rs:111`, `install_with_stderr<L>`), which the driver's console layer uses. The report
layer needs a slot too, so the install takes a list of boxed layers, and `gallery` passes the report layer and `pg-driver`
passes its console layer. This is a change to `pg-log` (phase 1).

Shutdown: `LogRun::drop` (which ends the log's run) also calls `pg_report::shutdown`, which sends the forwarder a shutdown message and waits up to 2 seconds for its acknowledgement; the forwarder then calls `Client::flush`. The UI thread never calls the client, and
(R4) bounds the wait, then stops the crash child (its connection closes with the process). The SDK has no root-level
`flush`; the name is `Client::flush(Option<Duration>) -> bool` (API check, section 15).

Not covered: a crash in steps 1 to 3 (no crash handler yet), and a crash in the crash child itself. Both are logged to the
run file's fallback, as now.

## 14. Build, symbols and release identity

- **Remapped paths.** Release builds remap the source root, the Cargo home, the rustup home, the Qt kit and the user
  profile, so the binary and the PDB carry no user name and no machine-specific paths. Three cautions from the review:
  - `RUSTFLAGS` set in the Justfile replaces any rustflags in `.cargo/config.toml` rather than adding to them. The
    `.cargo/config.toml` on this machine has `[env]` entries (`CC`, `CXX`, the MSVC `INCLUDE`/`LIB`) and may have rustflags
    too; the recipe must carry every flag that config has, or the build changes silently. The recipe reads the config and
    fails if it cannot match them.
  - `--remap-path-prefix` covers Rust only. The C and C++ objects (cxx-qt's generated C++, `crates/desktop/cpp`, and the
    static Qt libraries' objects) need MSVC's `/d1trimfile` for the cl.exe compiles, set through `CFLAGS` and `CXXFLAGS`
    (which the `cc` crate reads). Whether those reach the PDB is a phase 7 check.
  - The `.cargo/config.toml` is untracked and holds this machine's paths, so nothing in it is committed. The remap lives
    in the Justfile.
- **Debug identity.** `build.rs` emits `PG_GIT_SHA` and `PG_GIT_DIRTY`. The release string is built from them.
- **PDB.** `just deploy release pdb` copies Qt's PDBs next to the exe (`Justfile:70-72`), not `gallery.pdb`'s own copy.
  The upload recipe `sentry-upload` takes `target/release/gallery.pdb` directly, so it does not depend on what deploy
  copies. It runs `sentry-cli debug-files upload` with `SENTRY_URL=https://sentry.techtorres.uk`, `SENTRY_ORG=sentry`,
  `SENTRY_PROJECT=gallery`, and a token with `project:releases` only. The admin token is not used for uploads. The
  `sentry-cli` version is pinned in the Justfile like the other tools. The recipe runs by hand after a release, not in `just build`.
- **Qt symbols.** Whether our static Qt build keeps Qt's symbols in the PDB is a phase 7 check (section 17). If it does not,
  Qt frames show without names; that is accepted.
- **Release registration.** `sentry-cli releases new` and `set-commits` (with the sha) are run by the same recipe so the
  server links the release to its commit.

## 15. Dependencies and supply chain

New crates (each pinned in `Cargo.lock`, each checked with `just deny`):

- `sentry` (the Rust SDK) with `default-features = false`. Its defaults are `transport` (native-tls plus `reqwest`) and
  `debug-images` and `backtrace`. The design turns the defaults off and enables `ureq` with native-tls, and turns
  `debug-images` and `backtrace` back on deliberately (section 9.2 depends on the backtrace frames). The integrations for
  `tracing` and `panic` are not enabled: the layer and the panic listener are ours.
- `crash-handler` and `minidumper` (or the pair phase 5 picks), for section 11. Licences reported as Apache-2.0 OR MIT.
  API check (docs and source, not built): `crash-handler` 0.8.1 and `minidumper` 0.11.0 are both MIT OR Apache-2.0,
  both support Windows, and the EmbarkStudios `minidumper-test` example runs the pair on Windows. Neither declares a
  `rust-version`. `sentry` 0.49.6 declares 1.89, which equals this repository's MSRV, so a later `sentry` that raises it
  forces an MSRV change; the crate is pinned, and that is the trigger to revisit. The pair compiles together on Rust 1.89.0 (built and checked, section 19).
- **Transitive tree (dependency check, 2026-12-04).** With `default-features = false`, `sentry`'s `ureq`, `native-tls`,
  `backtrace` and `debug-images` features add `ureq`, `native-tls`, `der`, `webpki-root-certs`, `sentry-backtrace`,
  `sentry-debug-images` and `findshlibs`. `reqwest` and `rustls` are not added. The crates are MIT, MIT OR Apache-2.0 or
  Apache-2.0 OR MIT, except `webpki-root-certs` (CDLA-Permissive-2.0, which the existing per-crate exception covers).
  No licence is GPL, LGPL, MPL or custom. Two crates declare `MIT/Apache-2.0` strings, `plain` (via `goblin`)
  and `range-map`. `cargo deny` 0.22.1 accepts them (built and checked, section 19). The highest `rust-version` in
  the tree is 1.89 (`uuid`), equal to the repository's.
- **The `ureq` ban is a real conflict, and this design resolves it.** `deny.toml` bans `ureq` with `pg-yandex` as its only
  wrapper. `sentry`'s `ureq` feature makes `sentry` a second direct parent, so `sentry` must join the wrapper list. That
  widens the ban's stated purpose (one HTTP client) to two parents over the same TLS stack. It is accepted here, and
  it is the only change to that ban.
- **Unmaintained crates in the new tree.** Last releases before 2023: `findshlibs` (2021, via `sentry-debug-images`),
  `hex` (2021), `utf-8` (2021, via `ureq`), `debugid` (2022), `range-map` (2022), `plain` (2017, via `goblin`),
  `smart-default` (2023). They are not a deny failure by themselves, and they are stable. They are listed as O7.
- `tracing-subscriber` and `proptest` are already in the workspace.

**`deny.toml` wrappers.** `deny.toml` bans a crate except under named wrapper crates, and the lists are strict. Adding
this design needs, in the same commit:
- `ureq`: `wrappers = ["pg-yandex", "sentry"]`. `cargo-deny` checks a wrapper list against the **direct**
  dependents of the banned crate, so `sentry` must be listed too, since its `ureq` transport depends on `ureq` directly
  (third review, finding 8; built and checked, section 19: `cargo deny` fails without `sentry` and passes with it). `pg-report` is not listed: it depends on `sentry`, not on `ureq`. `crates/README.md:75` ("the only HTTP
  client") changes accordingly. The logging and layering rules in `crates/README.md:196` and the lines that list the crates (`:203-210`) change in the same commit.
- `tracing-subscriber`: unchanged, `wrappers = ["pg-span", "pg-log", "pg-testkit"]`. The layer is in `pg-log` and `pg-report` does not use the crate (the fourth review's boundary finding; the earlier draft had `pg-report` here).
- `sentry`, `crash-handler`, `minidumper`: no ban today; each is added with a `wrappers` entry if phase 5 shows it is
  reached only from `pg-report`.

**TLS.** The point of native-tls on the `ureq` transport is one TLS stack for the app: Schannel, as `ureq` and Qt already
use. The alternative, `reqwest`, adds rustls, tokio and a CA bundle, and its `webpki-root-certs` path would need the
existing exception list to grow. That is rejected. If phase 5 shows the `sentry` crate cannot use native-tls without
`reqwest`, the decision is taken again in the open decisions (section 22), not made silently.

## 16. Server

Done (section 20, phase 0). Remaining server work, decided here, and each item is checked through the API before a
release rather than assumed:

- **IP scrubbing. Done 2026-12-04.** `scrubIPAddresses` was `false` on `gallery` and `gallery-scratch` (read through the
  API); it is now `true` on both (PUT, then read back as `true`).
- **Upload limit. Checked 2026-12-04.** Synthetic uploads to the `gallery-scratch` minidump endpoint of 1, 5, 20 and
  100 MB each reached the application and were refused with `400 invalid minidump` (not a proxy 413). The proxy accepts
  at least 100 MB, so a minidump of any size the crash handler writes is within the limit. (Sentry's own minidump cap
  is the server's business; the design's dumps are far smaller than 100 MB, and no dump-size measurement gates this.)
- **Symbolication. Checked 2026-12-04, partly.** A minimal valid minidump (32-byte header, no streams) was accepted with
  `200` and became an event on `gallery-scratch`. The server's processing record shows `native_symbolicator_failed: "The
  system information stream was not found"`, which only symbolicator can produce. So the symbolicator runs and processes
  minidumps. What is not checked: that a real dump symbolicates against an uploaded PDB. That needs a real dump, which
  is the crash path's own test (phase 6), not a check on the server.
- **Probe artefacts.** The probes created one event on `gallery-scratch` (id `2c660c56-12b5-40c6-9eb5-3cf0cc02f71d`, type
  `minidump`, with an `<unknown>` issue). It is a test artefact; it is left in place, and can be deleted on request.
- **Data scrubber.** The server's `dataScrubber` is on (its default) with no `sensitiveFields` or `safeFields`. The
  design relies on the client-side redactor, not on the server's scrubber, so this is a second layer, not the first.
- Rate limit: the server's default for the `gallery` project, reviewed after the first week of use.
- Inbound filters: none needed; the redactor is the filter.
- Retention: the server's default. Events contain no personal data by design (section 9), so retention is not a
  privacy question; it is a disk one.
- Alerts: one alert for a new issue in `gallery` production, to the owner. Not for `gallery-scratch`.
- Users and access: the photo-gallery team's members are the people who read reports. Superuser access to the org was
  read from the organisation endpoint (`allowSuperuserAccess`); the consent text's "Learn more" link states that the
  operator of the server can read reports.

## 17. Testing

Each requirement has a check.

- **R1 (no network without consent).** An integration test runs the app's startup path with `PG_SENTRY_DSN` pointing at a
  loopback fake Sentry server that counts requests. With consent Unset and Off, after a deliberate error, a warning, a panic
  and a Qt warning, the count is zero. With On, the count is at least one.
- **R2 (dedupe).** The first occurrence is sent at once. A repeat within the run is counted, and one **summary event**
  carries the count when the run ends (section 8, the 256-entry table, which never evicts). The test sends
  the same error 100 times and expects one event at once plus one summary with `count = 99`. A second test sends 300
  distinct callsites and expects the table to hold 256, the overflow to be counted, and the overflow counter to appear in
  the next summary.
- **R3 (no sensitive data).** A proptest generates random Windows paths, UNC paths, file URLs, URLs with queries, and user
  names, inserts them in panic messages, the SDK's own strings and backtrace frames, and asserts that the
  redacted output contains none of the generated basenames, query values or the user name. A fixed corpus covers the
  known shapes (a drive path with spaces, a path with `\\?\`, a path in a QML `file:///`).
- **R3 byte search.** A serialised event (and a serialised dump's sidecar) is searched for drive prefixes, UNC prefixes,
  `file:` URLs, the user name, and every generated basename. Any hit fails. This is the check section 9.2 refers to.
- **R3 sweep.** A source-scan lint under `tools/` (in the same style as `tools/boundaries.py`, not a Rust unit test,
  since it reads source) lists every `warn!`/`error!`/`panic!`/`expect` call site under `crates/` and fails on a site whose format arguments
  name a path-like variable (`path`, `file`, `dir`, `folder`, `url`, `error` on an `io::Error`) unless the site carries a
  reviewed marker. The marker is a one-line comment with a reason. This is a heuristic gate, not a proof: section 19 notes it.
- **R4 (no UI-thread wait).** A unit test blocks the SDK transport and measures the layer's hand-off to the channel: it
  returns in under 1 ms and drops with a counter when the channel is full. The panic test blocks the transport and asserts
  the 1 s bound holds for an unrecovered panic, and that a caught panic (`pg_jobs::panics::catch`) does not wait at all.
  The crash child's handshake test blocks the child and asserts the window's start is not delayed beyond the 2 s bound. The shutdown test blocks the forwarder and asserts that `shutdown` returns within 2 s, with the lost flush counted.
- **R5 (run file unchanged).** The existing `pg-log` tests stay green; a new test asserts the run file holds an error record
  whatever the consent state.
- **R6 (dump bounds).** A test writes 25 dumps and asserts 20 remain, newest kept.
- **R7 (flush).** Covered with R4.
- **R8 (no client without a DSN or with `PG_SENTRY=0`).** A test builds the layer with no DSN, and another with
  `PG_SENTRY=0`, and asserts neither constructs a client. The crash-child half (no child starts) needs the child, so it runs
  in phase 5 (third review, finding 12). A third asserts that, in a build
  without `report-dev`, setting `PG_SENTRY_DSN` constructs nothing (the variable is not read).
- **R9 (identity).** A test asserts the release string and environment on a captured event.
- **R10 (consent file).** Four checks on `report-consent.json`: a missing file reads as Unset; a corrupt file reads as Off
  and is left in place (its bytes unchanged after start); an unreadable file reads as Off; and a round-trip keeps On, Off
  and `offered`. A fifth check: a `gallery.json` that the preferences store moves aside (`crates/app/src/prefs.rs:180-186`)
  does not change the consent value.
- **Native crash (phase 6).** A test-only trigger forces an access violation. It is gated by a cargo feature,
  `report-test-crash`, that is off in every release recipe and that the test enables explicitly.
  It is not gated by `debug_assertions`: the static-Qt release build under test is a release build, so that gate
  would be absent from exactly the build under test. The desktop's runtime test options are separate and unchanged. The check: a dump is written
  under a scratch home, the sidecar is correct, and on a start with consent On the dump is uploaded to `gallery-scratch`.
  The test records the dump's size, and the dump type is chosen in phase 5.
- **Fatal Qt messages.** `QtFatalMsg` makes Qt abort after the handler returns, so the handler itself does a bounded
  handoff to the forwarder (1 second) before returning. Without it the event is lost. A test checks that a fatal message
  produces its event in the fake server when the process is run with consent On.
- **Qt.** A `qmltest` case (offscreen, `QT_QPA_PLATFORM=offscreen`) emits a QML warning. It runs in phase 4, after the Qt
  handler exists, not in phase 1. It checks the run file, and the fake server (with On), hold it, with the file URL reduced.
- **Real data.** Every run uses a scratch home (`PG_HOME`, `PG_CATALOG_DIR`, `PG_PREFS`) with a synthetic library, never
  the real catalog on `D:/PhotoGallery`.
- **Checks.** `just check`, `just deny`, `just test-qt`. These are run at implementation, not by this plan.

## 18. Failure modes

| Failure | Effect | Handling |
|---------|--------|----------|
| Server down or slow | Events queue in the SDK (bounded), then drop | The run file has the record. The UI does not wait (R4). |
| TLS error | Events drop; one warn record in the run file | No retry storm: the SDK backs off. |
| DSN absent | No client | R8. |
| Crash child fails to start | No native crash capture this run | Warn record; panics still captured. |
| Dump unreadable on the server | Event with no stack | The sidecar keeps the release and run name, so the report is still traceable. |
| Qt handler re-enters | Guard passes to the previous handler | Section 12. |
| Disk full at `<home>/crash/` | Dump write fails | The child logs a warn record; no retry loop. |
| User deletes `report-consent.json` | Back to Unset (the offer returns for pending dumps) | R10. |
| `report-consent.json` corrupt or unreadable | Off; the file is left in place; a notice says why | R10. Pending dumps are kept too: only an explicit *Don't send* deletes them. |
| Two windows open | Two children, two dump sets | Each dump's name carries its pid. |

## 19. Adversarial validation

Two independent reviewers read this design and the cited code, with the design's claims but not this section's
conclusions, and tried to break it. Their findings and the design's response are recorded below. Each finding either changed
the design or is accepted as a stated residual risk.

Two reviewers worked from the v2 text and the repository, with no conclusions from the author. One attacked privacy,
redaction, panics and the crash path. The other attacked build, Qt, consent, licences and the server. Every cited fact was
checked against the file. Each finding below is marked with its outcome.

| # | Finding (reviewer's words, shortened) | Outcome |
|---|----------------------------------------|---------|
| P1 | Minidump module list carries the install and profile paths; R3 did not cover dumps | **Changed.** 9.5 names the module paths, R3 is scoped to event JSON, and the dialog discloses it. |
| P2 | The SDK adds its own strings (server name, contexts, module and frame paths) | **Changed.** A `before_send` pass over every string, `server_name` cleared, module paths reduced (9.2 step 2a); a byte-search test in section 17. |
| P3 | A layer-level max-level hint does not filter other layers' events | **Changed.** Per-layer filter `with_filter(WARN)` (section 8). |
| P4 | `pg_desktop::providers` warns about Yandex errors; the Yandex target list missed it | **Changed.** Added to the dropped set, with a source check (9.4). |
| P5 | The drive-path shape stops at a space; bare file names are not matched; catalog values have no rule | **Changed.** Paths run to the end of their segments (9.2). Events carry no free text (section 8), so the risk moves to breadcrumbs, which are stated as residual (9.3). R3 narrowed to match. |
| P6 | `caught` has two sources; `RECOVERING` covers the GPU thread, which is joined at startup | **Changed.** `gpu_device` moves to `pg_jobs::panics::catch`, `RECOVERING` is deleted, and listeners read the one flag themselves (section 10). `pg-log` does not depend on `pg-jobs`. |
| P7 | The capture runs under the panicking thread's locks; the 1 s bound does not cover it | **Changed.** Capture and flush move to a forwarder thread behind a bounded channel (section 8). |
| P8 | The dedupe ring evicts, and messages with numbers never dedupe | **Changed.** Fingerprint is callsite and level, not the message. A 256-entry table with a counted overflow (section 8). |
| P9 | The test-report button sends while Unset, which contradicts D4 and R1 | **Changed.** The button is enabled only at On, and it sends one fixed constant event (section 7). |
| P10 | The child dispatch runs after audio and the log install; the handshake has no timeout | **Changed, then superseded by T7.** Dispatch is in `pg_desktop::run` (section 13, step 0). The handshake runs on a background thread with a 2-second bound (section 11.1). |
| P11 | `QtFatalMsg` aborts after the handler returns, losing the event | **Changed.** A bounded handoff in the handler before it returns (section 12). |
| P12 | IP addresses are a server setting, not an SDK property | **Changed.** Stated as a server setting, checked through the API (section 6 and 16). |
| P13 | The sidecar cannot be written by a parent that has died | **Changed.** The child writes it, with the metadata it received at the handshake (section 11.2). |
| P14 | Kill switch conflicts with D1 and D6; R8 names a runtime variable as a build property | **Changed.** Two switches and a consent gate are separated (section 6). R8 covers both (section 17). |
| P15 | Shutdown can take longer than the 2 s the design implies; `install` takes one layer | **Changed.** The 2 s bound is for the forwarder's flush; the install takes a list of layers (section 8, section 13). |
| P16 | "Default features off" conflicts with keeping backtraces | **Changed.** `backtrace` and `debug-images` are enabled on purpose (section 15). |
| B1 | `deny.toml` wrappers: `ureq` is `pg-yandex`'s alone, and `tracing-subscriber` lists its users | **Changed.** Both lists gain `pg-report`, in the same commit (section 15). This is a real gap that would have failed `just deny`. |
| B2 | Off does not stop dump writing in the same session | **Changed.** The child is told to stop writing on Off (section 7). |
| B3 | `recovered` removal regresses the GPU path | **Changed.** Same fix as P6. |
| B4 | Consent is read before `PrefStore` exists | **Changed.** A pre-open read of the one field; an unreadable file means Off, with a notice (section 13, step 4). |
| B5 | Phase order: R9 needs the sha; the Qt test needs the handler | **Changed.** R9 moves to phase 7; the Qt test to phase 4 (section 20). |
| B6 | The test-hook gate was cited as `debug_assertions`; the release build under test would lack it | **Changed.** A cargo feature `report-test-crash`, off in release recipes (section 17). |
| B7 | `remap-path-prefix` does not reach C and C++ objects; `RUSTFLAGS` replaces the config's flags | **Changed.** `/d1trimfile` for the C and C++ compiles, and the recipe reads the config's flags (section 14). |
| B8 | `deploy pdb` copies Qt's PDBs, not `gallery.pdb`; `sentry-cli` is unpinned | **Changed.** Upload reads `target/release/gallery.pdb` directly; the version is pinned (section 14). |
| B9 | Env registry, `.env.example` and layer-file entries are missing | **Changed.** Section 6 lists them and their checks. |
| B10 | `deny` rules and the `sentry` defaults were not checked against a real crate | **Open.** `sentry`'s feature list and its `ureq` transport are checked in phase 5's first steps; the design names the decision it would force (section 22, O5). |
| B11 | `minidumper` Windows support and MSRV unverified; `flush` name unverified; `crash-handler` attach unsafe? | **Answered from docs and source (third round):** `flush` is `Client::flush`; `CrashHandler::attach` is safe; Windows is supported for both crash crates. The build check remains phase 5's. The design depends on the answers only through the fallback (section 11.3). |
| B12 | Server: symbolicator and the reverse proxy's upload limit unverified | **Checked 2026-12-04.** The proxy accepted uploads of 100 MB. The symbolicator processed a probe minidump and reported its own error. Section 16 has the details. The one open part is symbolication of a real dump, which is phase 6's test. |
| B13 | Minor cited facts (line numbers, the `deny` exception count, `Justfile` line) | **Changed.** Corrected in section 4. |

**Second review (on v3).** A second reviewer, given the v3 text and the repository, found the following. Each was checked
against the file before it was accepted. Two of the reviewer's own citations were wrong and are noted in the last rows.

| # | Finding | Outcome |
|---|---------|---------|
| S1 | An unrecovered panic may not leave: the ack meant "captured", not "sent", and the flush (2 s) did not match the wait (1 s) | **Changed.** The ack means "sent, or 1 s elapsed"; the forwarder flushes with 1 s before acking; panics use a reserved priority channel (section 8, 10). |
| S2 | A panic's formatted message bypassed redaction (`expect(&format!(... {name}))`) | **Changed.** Only a `&'static str` payload is sent; a formatted one is sent without its text (section 10). |
| S3 | An overflowed callsite sent on every repeat, unbounded | **Changed.** Overflow only counts; nothing is sent for a repeat (section 8). |
| S4 | Queued items and the summary sent after Off | **Changed.** Consent is re-checked before each capture and the summary; Off drops the client and its queue (section 7). |
| S5 | A corrupt `gallery.json` moved aside turned a stored Off into Unset (`crates/app/src/prefs.rs:180-186`) | **Changed.** Consent moved to its own file with its own reader; corrupt or unreadable means Off and the file is left in place (section 7, 13, R10). |
| S6 | R8 was false when `PG_SENTRY_DSN` was set in a build with no DSN | **Changed.** The variable is read only in a `report-dev` build; a test covers the release case (section 6, R8). |
| S7 | Yandex rule selected files by type and missed `providers.rs`; dumps can carry Yandex locals on their stacks | **Changed.** Selection is by name (`yandex`); Yandex errors become constant text at the boundary; the target allow-list drops third-party records; section 2 discloses dumps (section 9.4, 2). |
| S8 | Phase order: tests needed later phases; a decision gated a phase-1 test | **Changed.** Tests moved to the phase that can run them; the spike phase is replaced by a direct phase 5 (section 20). |
| S9 | Path rules were undefined for dotted folders, slashes, `\\?\UNC\` and stems before a suffix | **Changed.** The rule is defined: start, run, replacement, and a bare-file-name extension list (section 9.2). |
| S10 | The Qt callsite was defined two ways, and release Qt may give none | **Verified, changed.** `qlogging.h` in the kit defines `QT_NO_MESSAGELOGCONTEXT` in release, so a release build's Qt messages carry no file or line. The callsite is the category, and the local fingerprint is a hash that is never sent (section 12). |
| S11 | The sweep was described as a runtime test and as a source scan | **Changed.** It is a source scan under `tools/` (section 9.3, 17). |
| S12 | Minor: D1's wording; the offered state had no field; the child's home and pipe; the Qt unwind rule; the forwarder's death | **Changed.** Each has a stated rule (sections 7, 8, 11.1, 12). |
| S13 | Reviewer's facts that were wrong: `pg-jobs` in `pg-log` is a dev-dependency (`crates/log/Cargo.toml:37`), not absent; `providers.rs` does import Yandex types, through `pg_app::yandex::images`; `Justfile` sets no RUSTFLAGS today (the design's remap recipe is future work) | **Corrected** in the doc. The reviewer's Justfile claim was right about the present and the doc now says "will set". |

**Third review (on the second round's text), and the API check.** The third reviewer read the final text with the code. The
API check read the crates' docs and source (not built). Outcomes:

| # | Finding | Outcome |
|---|---------|---------|
| T1 | Path rule leaks: a root's substitution keeps the folders after it; `\\?\UNC\` was stripped before matching; `see foo\bar` had no start; `IMG.JPG` escaped; `Summer 2019`-style and `.Trips` suffixes | **Changed.** Roots only extend the start tokens and the whole run is replaced; a token with `\` or `/` starts a run; `\\?\` is a start token; the extension must be in the media list, matched case-insensitively. A bare name with a space is a stated limit (section 9.2). |
| T2 | `static_payload` cannot be set from `PanicReport` as written | **Changed.** The flag is added to `PanicReport`, set from the payload's type (section 10). |
| T3 | Breadcrumb text still listed as sent (9.2, R3) | **Changed.** Removed; R3 covers the panic message and SDK strings. |
| T4 | R10 and the `gallery.json` deletion row still described the superseded design | **Changed.** R10 tests the consent file (missing, corrupt, unreadable, round-trip, and the moved-aside `gallery.json`). The table row now says deleting `report-consent.json` returns to Unset. |
| T5 | "Spike" wording still in live text | **Changed.** Every remaining mention is now a phase 5 or phase 6 check, or the owner's decision that there is no spike. |
| T6 | Yandex source check over-selected (`lib.rs` mentions Yandex under `pg_desktop`) and was unscheduled | **Changed.** The source check is dropped. Three routes are closed instead: targets, text (no free text), and fields (enum values); each has a test (section 9.4). |
| T7 | Child dispatch in `gallery` is impossible: `gallery` depends only on `pg-desktop` and `pg-platform` | **Changed.** The dispatch is the first statement of `pg_desktop::run` (section 13, step 0). |
| T8 | `sentry` must be in the `ureq` wrapper list | **Changed** (section 15). |
| T9 | Summary overclaims (event never has a file name; the runtime DSN without `report-dev`) | **Changed.** Section 1 and D6 state the actual rule. |
| T10 | A single `offered` boolean cannot re-offer a new dump | **Changed.** `offered` is the list of shown dump names, at most 20 (section 7). |
| T11 | The fingerprint table "is evicted", but it never evicts | **Changed.** It does not evict; once full it counts overflow. |
| T12 | Coverage gaps: R8's child half before phase 5; R6 missing from the phase 6 exit; fatal-Qt missing from the phase 4 exit; the Off rules untested; the offer needs real dumps | **Changed.** Each is now in the test or phase list (sections 17 and 20). |
| T13 | Qt release context: the kit header is verified, but the app's own translation units are not known to define `QT_NO_DEBUG` | **Narrowed.** The design no longer depends on it: the phase 4 test records which case the kit gives (section 12). |
| T14 | The sweep was `warn!`/`error!` in one place and also `panic!`/`expect` in another | **Changed.** It covers all four (section 9.3, 17). |
| T15 | Remaining: the `panic_log.rs` citation; `\\\\` in a path example; the phase 5 and 7 exits | **Changed**, except the `panic_log.rs` citation, which is corrected in section 4. |
| A1 | API: there is no root-level `sentry::flush`; the name is `Client::flush(Option<Duration>) -> bool` | **Changed** throughout (sections 8, 13). |
| A2 | API: `crash-handler`'s `CrashHandler::attach` is a safe function; `make_crash_event` and the `CrashEvent` trait are unsafe | **Changed** (sections 4, 11, 15). |
| A3 | API: the `ureq` feature has no TLS of its own; the `native-tls` feature comes with the default `transport`, which also selects `reqwest` | **Changed.** The features are listed by name, and a default build is rejected (section 8). |
| A4 | API: `minidumper` on Windows is Unix-socket emulation over Winsock, not named pipes; paths are limited to 108 bytes | **Changed.** "Pipe" is "socket" throughout, with a short unique name (section 11.1). |
| A5 | API: `Envelope::filter` drops attachments unless the envelope has an event; the SDK's minidump attachment type is unconfirmed | **Resolved from docs.** `AttachmentType::Minidump` exists, and `Envelope::filter` drops attachments that have no event. The dump travels with its event (section 11.2). Phase 5 still confirms it by building. |
| A6 | API: both crash crates are MIT OR Apache-2.0, support Windows, and run together in the EmbarkStudios example; `sentry` 0.49.6 declares 1.89 | **Confirmed.** The `sentry` MSRV equals the repository's, which is recorded as a trigger (section 15). |

**Fourth review, path-rule simulation, and dependency check.**

| # | Finding | Outcome |
|---|---------|---------|
| U1 | Events carried file names (`file:line`, the backtrace `file`, the panic `location`), while R3 and section 1 said none did | **Changed.** Events carry `target` and `line` only. Backtrace frames keep the function and line, and lose the file and the SDK's `abs_path`, `filename` and `module` (sections 8, 9.2, 10). |
| U2 | Bare names matched only at the end of a token, so `IMG_0001.jpg:`, `"IMG_0001.jpg"`, `(IMG_0001.jpg)` and `catalog.sqlite` passed | **Changed.** A separator-free stem followed by a listed extension is replaced wherever it sits; the list gains `sqlite` and others (section 9.2). |
| U3 | The consent table deleted pending dumps when Off, but a corrupt file reads as Off and the dumps must be kept | **Changed.** Off keeps the dumps; only *Don't send* deletes them (section 7). |
| U4 | The crash socket was in the temp folder, outside the app's home (`crates/README.md:316`) | **Changed.** The socket is under `<home>\crash\`; a home path too long for the 108-byte limit disables crash capture for that run, with a warn record (section 11.1). |
| U5 | The layer used `tracing_subscriber`, which `tools/boundaries.py:99` allows only in `span`, `log` and `testkit` | **Changed.** The layer lives in `pg-log`, and `pg-report` implements a `ReportSink` trait (sections 5, 8, 15). `pg-report` is not added to the `tracing-subscriber` wrapper list. |
| U6 | `gpu_device` calling `pg_jobs::panics::catch` added a desktop-to-jobs edge the layering forbids | **Changed.** `pg_app` re-exports `catch` as `pg_app::catch_panic` (section 10). |
| U7 | The phase exits tested a crash child that arrives in phase 5, and the SDK build check sat in phase 5 | **Changed.** The Off-crash checks moved to phase 6; the SDK feature build is phase 1 (sections 8, 20). |
| U8 | URL item 4 kept the host, but every URL is a `/` token and item 2 replaces it first | **Changed.** A URL is replaced whole (section 9.2). |
| U9 | The Qt fingerprint hashed the text, so numbers defeated dedupe | **Changed.** The fingerprint is level and category (section 12). |
| U10 | The retry bound of 3 had no stored count | **Changed.** The sidecar keeps `attempts` (section 11.2). |
| U11 | The shutdown flush ran on the UI thread, and the 2 s bound had no test | **Changed.** Shutdown messages the forwarder and waits 2 s for its ack; a test covers it (sections 13, 17). |
| U12 | `pg_report::Layer` was the only `tracing_subscriber` use in the proposed design; the 50-site count and the 120-site count disagreed; R4 cited the wrong section; the listener order was unstated | **Changed.** Phase 2 names 50 of 122 sites; R4 cites 11.1; the report listener registers first (sections 10, 17, 20). |
| U13 | Citations: `main.rs:6` (the `forbid` is at line 4); `lib.rs:190` (the join is at 191) | **Changed.** Corrected in section 4 and section 10. |
| U14 | The `option_env!` DSN read was not covered by the env registry rule | **Narrowed.** It is the one read outside `env.rs`, declared in `build.rs`; phase 1 checks its form against `tools/boundaries.py` (section 6). |
| U15 | Phase 1 tests R1 and R2 needed the consent state that phase 3 introduces | **Changed.** Phase 1 passes consent as a constructor argument (section 20). |

**Path-rule simulation (not product code).** The rule in section 9.2 was simulated in a scratch script and tested on the
fourth reviewer's examples and on 50,000 random strings built from separators, quotes, dots, extensions and `file:`. The
simulation found two bugs in its own first draft (the left scan stopped at `:`, so drive letters survived; and the
extension test was too narrow). Both are fixed. Result: no separator, `file:` or listed extension survives in any output.
The one accepted leak is a bare name with a space, which keeps its first word (section 9.2). The proptest in section 17
should draw its cases from the same rule.

**Dependency check (published sources, not built).** `sentry` 0.49.6 with `ureq`, `native-tls`, `backtrace` and
`debug-images` pulls in no `reqwest` and no `rustls`. Every crate in the new tree is MIT, Apache-2.0, MIT OR Apache-2.0 or
the existing `webpki-root-certs` exception, except two non-SPDX strings (`plain`, `range-map`), recorded as O7. The
highest `rust-version` is 1.89. Seven crates are unmaintained since before 2024 (section 15, O7). Two results changed the
design: the `ureq` ban needs `sentry` in its wrapper list (already in the design, now shown to be necessary), and the
non-SPDX strings may fail `cargo deny` (phase 1 finds out).

**Qt release context, settled from code.** The app's C++ is built by `cxx-qt-build` at the pinned rev `dea8556`, whose
`setup_cc_builder` defines `QT_NO_DEBUG` for non-debug builds. So a release `gallery.exe`'s app C++ carries no file or
line on its Qt log calls. Qt's own library messages depend on how the kit's libraries were built, which is still
unverified for the DLLs (section 12).

**Build check (2026-12-04, in a scratch workspace outside the repo).** The scratch workspace used the repo's `Cargo.lock`
and `deny.toml`, a `pg-yandex` member that depends on `ureq` as the repo does, and a `pg-report` member that depends on
`sentry` (`default-features = false`, `ureq`, `native-tls`, `backtrace`, `debug-images`, `contexts`), `crash-handler` 0.8.1
and `minidumper` 0.11.0. The repo itself was not changed. Results:

- **Feature set and graph.** Resolves and compiles. `cargo tree` finds no `reqwest` and no `rustls` in the graph.
- **API names (a probe crate that calls each name).** Compiles on the active toolchain, with these corrections to the
  draft: `crash_handler::make_crash_event` is `unsafe` and takes a closure over `&CrashContext`, which returns a
  `CrashEventResult`; `CrashHandler::attach` is safe and takes the event; `minidumper`'s `Client::with_name`, `Server::with_name`,
  `Server::run` and `Client::request_dump` return `minidumper::Error`, not `std::io::Error`. `ClientOptions` fields,
  `Client::from_config`, `Client::flush(Option<Duration>)` and `protocol::AttachmentType::Minidump` all exist as the design says.
- **`cargo deny` 0.22.1, bans, licences and sources.** With the repo's `deny.toml` as it is, the bans check fails:
  `ureq 3.5.2` is banned except under `pg-yandex`. With `sentry` added to the `ureq` wrappers, bans, licences and sources
  all pass. Adding `pg-report` as well also passes, but it is not needed. The licence check passes with `plain` and
  `range-map` in the graph, so their slash-form licence strings are accepted.
- **MSRV.** `cargo +1.89.0 check` passes for the probe and its whole graph. This is the declared repository floor, so
  the `sentry` 0.49.6 floor of 1.89 is confirmed by a compile, not only by metadata.
- **Not built.** The crash child at runtime (a dump written and uploaded), symbolication against a PDB, the Qt static
  build, and the repo's own `just deny` and `just check`. The crash child is the phase 5 and phase 6 work, and the
  project decided against a separate spike.

**Crash-path probe (2026-12-04, scratch crate, not the repo).** A parent started a child minidump server, attached
`crash-handler`, and either exited or forced a null write. Results:

- **Normal run.** The child bound its socket, and the parent connected in about 100 ms. The parent exited with 0. With the
  stdin watchdog (section 11.1), the child exited too.
- **Forced access violation.** The parent exited with `0xC0000005`. The child wrote one dump, 30,697 bytes, whose header is
  `MDMP`, and then exited. The dump is from a debug build with no PDB, so its size is not representative.
- **Socket path past the limit.** A 141-byte socket path failed at bind with `specified path is too long`. The length
  check has to run before the child starts (section 11.1).
- **Not checked.** The dump's contents (threads and modules), symbolication, the upload, the Off-disable message, and any
  part of the Qt build.
- **`deny.toml` in the repo.** The `ureq` wrapper list now reads `["pg-yandex", "sentry"]`, the approved change, uncommitted.
  `cargo deny check bans` passes on the repo.

**What the review did not settle.** All three reviews were reading, not running. Nothing was built, and the crate APIs
(`sentry`, `crash-handler`, `minidumper`) were checked against docs and published source (the API check), not built. There is no spike, by the owner's
decision, so those checks are phase 5's first steps and phase 6's native-crash test is the proof.
The breadcrumb residual (P5) is removed by O6 (no breadcrumb text). The panic message is the one free text left, and it
is redacted, not removed; the redactor's tests show the shapes it handles, not every shape a future panic could contain.

## 20. Phases

Each phase has exit criteria. A phase is not started until the one before it passes.

- **Phase 0 (done).** Server: team `photo-gallery`, projects `gallery` (id 9) and `gallery-scratch` (id 10), and their DSNs.
- **Phase 1. Pipeline without network.** `pg-report` skeleton; `pg-log` changes (layer slot, multi-listener panic callback
  with `PanicReport`); the `pg-jobs` flag change (section 10); `deny.toml` wrappers (section 15); the env registry and
  layer-file entries (section 6); the layer in `pg-log` and `pg-report`'s `ReportSink`, the ring, the dedupe, the redactor and its proptest; the `sentry` feature set (section 8), checked by `cargo deny`. Consent is a constructor argument in this phase, and its file comes in phase 3. Tests in this phase: R1 for
  panic, error and warn records only (Qt messages are phase 4); R2; R3 for event JSON; R4 for the layer and the panic path
  (not the crash child, which is phase 6); R5; R8's no-client half, including the `report-dev` rule. All run against the fake server. R9 is
  **not** in this phase (phase 7). *Exit:* those tests pass; `just check` and `just deny` pass (at implementation).
- **Phase 2. Call-site audit.** Change the 50 of the 122 `warn!`/`error!` sites that interpolate an `io::Error` or a path, per 9.3;
  add the source sweep test. *Exit:* the sweep passes.
- **Phase 3. Consent and UI.** The consent file (section 7) with its reader and atomic writes; the startup offer (its
  `offered` flag); the settings toggle and test button; Fluent strings. *Exit:* R1 through the real UI path (offscreen),
  and R10 (missing, corrupt and unreadable consent files, including the corrupt-`gallery.json` case). The Off rules are
  also tested here: the queue is dropped on Off, and no event is sent after Off. The child's disable message and the no-dump-after-Off check are phase 6's.
  The startup offer is tested with a fixture dump file, since real dumps first appear in phases 5 and 6.
- **Phase 4. Qt.** The message handler, mapping, reentrancy guard, the release-context rule (section 12), QML URL
  reduction, the fatal-message handoff. *Exit:* the Qt test, R1 for Qt messages, and the fatal-message test (a fatal Qt
  message is sent before the abort; R7's Qt part).
- **Phase 5. Crash mechanism, implemented and checked directly.** There is no separate spike (the owner ruled it out).
  The Rust out-of-process path (section 11.1) is implemented in `pg-report`, and its first steps are the checks a spike
  would have made: confirm the crate APIs by building (their names and the unsafe boundary were already checked against docs and source), the unsafe call site (`#[expect(unsafe_code)]`), the MSRV, the licences
  (`just deny`), the `Command` argv of the child, and the child's exit on parent death. If a check fails, the fallback
  (section 11.3) replaces this phase's mechanism and the phase is repeated for it. *Exit:* the child starts, connects and
  shuts down cleanly in a test, and a dump request writes a file. The R8 crash-child half runs here too. The phase also
  records the mechanism (D3) and the dump type (O4) in sections 11 and 22, with the build evidence.
- **Phase 6. Crash path.** Retention; upload at start; the dialog's dump text (section 9.5); the child's disable message;
  the handshake's 2-second bound (R4). *Exit:* the native-crash test passes against `gallery-scratch` (a forced access
  violation in a `report-test-crash` build writes a dump that is uploaded), the handshake test passes, and R6 passes (a
  test writes 25 dumps and 20 remain, newest kept).
- **Phase 7. Build and symbols.** `build.rs` sha, remap flags (Rust and C/C++), the `sentry-upload` recipe, release
  registration, and the R9 test (the release string and environment on a captured event). *Exit:* a release build's
  event symbolicates against its uploaded PDB on `gallery-scratch`, R9 passes, and the remap check passes: no `D:\`
  build path appears in the release binary's strings.
- **Phase 8. Production.** `PG_SENTRY_DSN` compiled into the release build for `gallery`; the alert rule (section 16).
  *Exit:* one real crash from a test machine appears in `gallery` production with its release.

## 21. Rollout and rollback

- **Rollout.** Phase 8 is the first build that reports, and it reports only to users who say On. Before that, releases are
  built with no DSN.
- **Rollback.** A build with no DSN reports nothing (R8). A user who turns the setting Off stops immediately. A bad
  redaction found after release is fixed in a build, and the affected events are removed on the server by release.

## 22. Open decisions

No decision here blocks phases 1 to 4. D3's mechanism is the Rust path, implemented in phase 5, with the fallback (section 11.3) if its checks fail. There is no spike. Everything else is recommended and
can change with a reason.

| ID | Question | Recommendation |
|----|----------|----------------|
| O1 | Dumps written while Unset (for an offer on the next start)? | Yes, under `<home>/crash/`, never sent without a Send. Alternative: no dumps without consent (simpler, loses the offer). |
| O2 | Pre-start ring of 32? | Yes. Alternative: lose everything before `start` (simpler). |
| O3 | Test report button? | Yes. It is the one way the user sees reporting work. |
| O4 | Dump type | Smallest that keeps stacks, modules and threads (the module list is needed for symbolication). Chosen in phase 5 and recorded there; not measured beforehand. |
| O5 | Transport if the `sentry` crate cannot use native-tls without `reqwest` | **Decided: no `reqwest`.** The app's TLS stack is Schannel (`ureq` native-tls and Qt's `QSchannelBackend`), and a second stack would add rustls, tokio and a CA bundle. If the `sentry` crate's native-tls path needs `reqwest`, that is a phase 5 finding to bring back, not a silent change. |
| O6 | Breadcrumb text (the residual in 9.3) | **Decided: no breadcrumb text is sent.** A breadcrumb carries its target, level, callsite and allow-listed fields, as an event does. The audit counted 122 `warn!`/`error!` sites under `crates/`, and 50 of them interpolate a path-like, file-id or error value (by a name heuristic, `git grep`, 2026-12-04). With half the warnings carrying such values, redacting the text would leave the residual in place, so the text is dropped. The run file keeps it. |

| O7 | Dependency policy for the new tree: two non-SPDX licence strings (`plain`, `range-map`) and seven unmaintained crates (section 15) | **Recommended: accept.** The non-SPDX strings pass `cargo deny` 0.22.1 (built and checked, section 19), so no clarification is needed. The unmaintained crates are stable and pinned; each is re-checked when its `minidumper` or `sentry` version changes. A stricter rule (no unmaintained crates at all) would mean dropping the `debug-images` feature and the crash path, so it is a real choice, not a formality. |

## 23. Glossary

- **Breadcrumb.** A warn record kept with the next event, not sent alone.
- **Dedupe table.** A fixed table of 256 fingerprints per run; a repeat becomes a count.
- **Minidump.** The process's state at a crash, written by a separate process here.
- **Pre-start ring.** A fixed-size buffer of redacted records held until the report layer starts.
- **Redactor.** The function in section 9 that removes paths, URLs and names from any string before it leaves.
