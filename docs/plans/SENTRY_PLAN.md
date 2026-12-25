# Sentry plan: errors, panics and crashes from the app

> Record: content as of commit `2eddd96f`, 2026-12-04.
>
> **Status:** design only; nothing here is built into the repository. Version 4, written 2026-12-04 at HEAD `727347db`,
> rewritten from version 3 (the previous text is in that commit). Phase 0 (server setup) is done; phase 1 has not
> started. Section 19 records what has been checked, how, and what has not. Every fact about the code cites its file.

## 1. Summary

The app reports errors, panics and native crashes to the self-hosted Sentry at `https://sentry.techtorres.uk`: org
`sentry`, team `photo-gallery`, projects `gallery` (release builds) and `gallery-scratch` (development and tests).
Reporting is opt-in. Nothing leaves the machine until the user chooses On.

An event carries no path, file or folder name, URL query, Yandex data, or user name. Its only free text is a panic's
`&'static str` message, which is a literal from the source code, not runtime data; a formatted panic message is dropped.
Warnings are sent as breadcrumbs with their callsite and allow-listed fields only, with no text (O6).

One exception applies: a native-crash dump carries the install folder and the loaded-module paths. The consent dialog says
so before anything is sent (9.5).

The design has five parts:

1. **Errors and warnings.** A `tracing` layer, in `pg-log`, that forwards `error` records as events and `warn` records as
   breadcrumbs.
2. **Panics.** The panic hook that `pg-log` already has, extended so that several listeners can register and receive the
   panic's location and whether it was caught.
3. **Native crashes.** An out-of-process crash handler in pure Rust: a child of `gallery.exe`, started with a hidden
   argument, that writes minidumps under `<home>/crash/`. Dumps are uploaded at a later start, once the user has said On.
4. **Qt.** A Qt message handler that forwards warnings and errors, including QML errors, into the same tracing stream.
5. **Symbols.** Release identity from the build (git sha), path-remapped debug info, and PDB upload at deploy.

| ID | Decision | Choice |
|----|----------|--------|
| D1 | Consent | **Unset** by default, stored in `<home>/report-consent.json`. Nothing is sent. Crash dumps are still written locally and offered once at the next start. **Off** sends nothing and writes no new dumps; a running crash child is told to stop writing (7). A corrupt consent file means Off. **On** sends. |
| D2 | Code location | New crate `crates/report` (`pg-report`). `pg-log` gains a generic layer slot and a multi-listener panic callback, and does not depend on Sentry. |
| D3 | Native crash path | Pure Rust: the `sentry` crate for events and uploads, plus an out-of-process handler (`crash-handler` and `minidumper`) run as a child of `gallery.exe`. The API and build checks passed (19). Rejected: `sentry-native`, which needs a third binary, a C build under the static Qt toolchain, and a C FFI surface. Its fallback is 11.3. |
| D4 | What is sent | Errors as events. Warnings as breadcrumbs. Info, debug and trace stay in the run file. Sessions, performance traces and Sentry Logs are off. |
| D5 | How data is kept out | An allow-list of fields per record kind, plus a redactor for free text, paths and URLs. Enforced by tests (9). |
| D6 | DSN | Compile-time for release builds (`option_env!("PG_SENTRY_DSN")`, set in `.env`, which `dotenv-load` reads). A run-time `PG_SENTRY_DSN` is read only in a `report-dev` build (6). `PG_SENTRY=0` disables everything. |
| D7 | Server | Done: team `photo-gallery`, projects `gallery` and `gallery-scratch` (16). |
| D8 | User identity | **None.** No installation id and no user id. IP scrubbing is a project setting, checked through the API (16). |
| D9 | Scope | `gallery.exe` only. `pg-driver` is a developer tool that runs without a window and does not report. |

## 2. Scope

In scope: every `tracing` error and warning in the crates `gallery.exe` links; every panic on any thread; native crashes
of `gallery.exe` (access violations, aborts, stack overflows, heap corruption where the handler can still run); Qt
warnings, critical messages and uncaught QML errors; release identity and symbols for the window binary.

A crash dump is the one place data from any module can leave. Its thread stacks and module list are not filtered by
module, so a Yandex local on a stack can be in a dump. Section 9.5 discloses this; it is not a Yandex exemption.

Out of scope: `pg-driver`; the Yandex data path (never reported, 9.4, except as 9.5 states for dumps); performance
tracing, session tracking and analytics; screenshots, session replay, clipboard and pictures; Linux and container builds
(the CI container runs tests only; the app ships for Windows). Crashes before the configuration loads (13, steps 1 to 3) are
not captured by the crash handler; they are still in the run file's fallback log.

## 3. Requirements

Each requirement is testable. Section 17 gives the check and section 20 the phase that runs it.

- **R1.** With consent Unset or Off, no network connection to the DSN host is opened, by any code path, and no record is
  forwarded. (Loopback fake server, 17.)
- **R2.** With consent On, each `error` record yields at most one event per fingerprint per run, and each `warn` record
  yields at most one breadcrumb.
- **R3.** No event JSON contains a path, a file or folder name, a URL query, a cookie, a token, or the Windows user name,
  after redaction. Breadcrumbs carry no text (O6), so they have nothing to redact. Events carry no catalog or metadata
  values, because they carry no free text. Dumps are covered by disclosure, not by R3 (9.5). Tests use synthetic values.
- **R4.** Nothing on the UI thread or the startup path waits for the network. Capture and flush run on the forwarder
  thread (8). The only waits are: a bounded wait of 1 s on an unrecovered panic or a fatal Qt message; a bounded flush at
  exit, 2 s (13); and the crash child's handshake, which runs on a background thread (11.1).
- **R5.** The run file keeps every record regardless of consent. Reporting is additional.
- **R6.** Dumps are written under `<home>/` only. This is the app's rule: nothing of the app's outside its home
  (`crates/README.md:314-316`). Dump files are bounded in count, the newest 20, as the run files are
  (`crates/log/src/pipeline/file.rs`).
- **R7.** An unrecovered panic flushes its event with a bounded wait of 1 s. A recovered panic never waits.
- **R8.** A build with `PG_SENTRY=0`, or without a DSN, contains no Sentry code path that runs.
- **R9.** Every event and dump carries the release (`gallery@<version>+<sha>`) and the environment (`development` or
  `production`), so a report is traceable to a build and its PDB.
- **R10.** Enabling or disabling reporting never requires a catalog change. A missing consent file reads as Unset; an
  unreadable or corrupt one reads as Off and is left in place (7). The preferences file is not involved.

## 4. Current state (verified by reading)

- **Entry and install order.** `gallery.exe` is `#![forbid(unsafe_code)]` with `windows_subsystem = "windows"`
  (`crates/gallery/src/main.rs:4` and `:6`); `main` calls `pg_desktop::run`. `pg_desktop::run` installs the log first
  (`crates/desktop/src/lib.rs:101`), loads the configuration (`pg_app::Config::from_env`, line 121), sets the home and
  attaches the log (lines 126-128), and installs the panic box (`panic_log::install`, line 128). `app::open` comes after.
- **Log pipeline.** `pg-log` owns the one subscriber and the one panic hook (`crates/log/src/pipeline/panic.rs`). It takes
  a generic extra layer for the driver's console: `install_with_stderr<L>` (`crates/log/src/pipeline/install.rs:111`).
- **Panic callback is single-listener.** `on_panic` stores one `fn(&str, &str)` in a `OnceLock`, and the first
  registration stays (`panic.rs`). The callback gets the message and the backtrace, not the location (10).
- **Caught panics.** `pg_jobs::panics::caught()` reports whether the job on this thread caught a panic. `pg_app::panic_caught`
  (`crates/app/src/lib.rs:50`) wraps it. `panic_log::recovered` keeps a second, thread-local flag
  (`crates/desktop/src/panic_log.rs:18-26`). Two flags record one fact; the design keeps one (10).
- **Native crashes.** `panic_log.rs:8` says that crashes which are not panics "still end without a trace: that needs a
  minidump writer, which isn't here yet."
- **Qt messages.** No `qInstallMessageHandler` exists in `crates/`. Qt's default handler writes to stderr, which a
  windowed program does not show.
- **Preferences.** `gallery.json`, a `serde(default)` struct with a version (`crates/app/src/prefs.rs`), read through
  `PrefStore`. Its path is `layout.prefs()`, overridable by `PG_PREFS`. A corrupt file is moved aside and defaults load
  (`prefs.rs:180-186`).
- **Dependencies and policy.** `unsafe_code = "deny"` at the workspace (`Cargo.toml:88`), with `#[expect(unsafe_code, reason)]`
  at each use. `deny.toml` allows 0BSD, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-2-Clause, BSD-3-Clause,
  CC0-1.0, ISC, MIT, MIT-0, Unicode-3.0, Unlicense and Zlib, and has two per-crate licence exceptions
  (`webpki-root-certs`, `xxhash-rust`). Its `bans.deny` list restricts several crates to named wrapper crates (`deny.toml:60-90`).
  `rust-version = "1.89"`. The workspace has `proptest` (`Cargo.toml:45`), `crossbeam-channel` (`:23`) and `tracing-subscriber`
  (`:62`).
- **TLS.** The app's network stack is Windows Schannel: `ureq` with `native-tls` (`Cargo.toml`), and Qt's
  `QSchannelBackend` (`crates/desktop/cpp/static_qt.cpp`). A Rust-TLS transport would add a second TLS stack and a second CA
  bundle. The existing `webpki-root-certs` exception exists only because of Yandex's client.
- **Build and deploy.** `just deploy` copies `gallery.exe` and its DLLs; `just deploy release pdb` also copies PDBs
  (`Justfile:70-73`). `.env` is loaded into every recipe (`set dotenv-load` at `Justfile:6`). No build script captures the
  git sha today.
- **Retention precedent.** Run files keep the newest 20 (`crates/log/src/pipeline/file.rs`, its `sweep_runs` test).
- **Layering.** `tools/boundaries.py:99` allows `tracing_subscriber` only in `span`, `log` and `testkit`. The layering file
  is `tools/crate-layers.txt`.
- **Server.** The team and projects were created in phase 0 (16). The DSN key endpoint returns a `minidump` URL, so the
  server accepts minidumps (`/api/9/minidump/`).

## 5. Architecture

```text
gallery.exe (pg_desktop::run)
 ├─ pg_log::pipeline::install(layers: [pg_log's report layer])        // one subscriber, as now
 │     tracing events ──► run file (every record, always, R5)
 │                    └─► pg_log's report layer (per-layer filter WARN), which calls pg_report's ReportSink
 │                            ├─ Unset/Off: drop
 │                            └─ On: allow-list (9.1) ──► forwarder ──► redact (9) ──► sentry client ──► native-tls ──► sentry.techtorres.uk
 ├─ panic hook (pg-log) ──► listeners: [pg_report::on_panic, panic_log::show_box]
 ├─ Qt message handler (C++) ──► pg_report::qt_message ──► tracing (same stream)
 └─ pg_report::start(config)           // after Config::from_env, before app::open; reads report-consent.json itself
       ├─ client (only if On and a DSN is present)
       ├─ crash server child: `gallery.exe --report-crash-server <socket> --home <home>` (only if not Off)
       └─ pending dumps: upload if On, offer if Unset
```

`pg-report` depends on `pg-log` for the types it needs (the record shape, the panic report) and on `sentry`, the crash
crates and `pg-jobs` (for the caught flag). `pg-log` depends on none of them. `pg-desktop` depends on both and wires
them at startup.

New crate: `crates/report`, `pg-report`, with `#![deny(unsafe_code)]` at the crate root and `#[expect(unsafe_code, reason)]`
plus a `// SAFETY:` comment at the one place the crash handler's event is made. In `crash-handler` the unsafe items are
`make_crash_event` and the `CrashEvent` trait; `CrashHandler::attach` is a safe function (API check, 15).

Modules: `consent` (state and transitions), `redact` (9), `layer` (the tracing layer's sink), `panic` (the listener),
`qt` (the bridge function), `client` (the sentry client, options and flush), `crash` (the handler, the child, dump
discovery and upload), `config` (DSN, environment, release).

## 6. Configuration and identity

- **DSN.** `option_env!("PG_SENTRY_DSN")` at compile time, so a release built from `.env` carries its DSN. An empty or
  absent compile-time DSN means no client (R8). The run-time variable `PG_SENTRY_DSN` is read **only** in a binary built
  with the cargo feature `report-dev`, which the release recipes never enable: a release build with no DSN must not start
  a client because someone set a variable. A scratch run uses a `report-dev` build and points at `gallery-scratch` by its
  variable, not by a rebuild.
- **Switches.** Three gates, each stopping every path in section 5:
  - a build with no compile-time DSN (a property of the binary);
  - `PG_SENTRY=0` in the environment of a run (a property of the run);
  - consent (7), which applies to every build that has a DSN.
- **IP addresses.** The SDK does not send the client's IP by default, but the server can store one from the request. The
  projects' IP-address scrubbing is a server setting, checked through the API (16).
- **Environment registry.** Every variable the app reads goes through `crates/platform/src/env.rs`, the one place that reads
  them (`env.rs:1-6`). `PG_SENTRY_DSN` and `PG_SENTRY` are added to its `Var` list. `tools/test_ci_files.py`
  (around lines 506-519) fails on an unregistered name, so that test is the enforcement. `PG_SENTRY_DSN` also gets a line
  in `.env.example`.
- **The compile-time read** is the one read outside `env.rs`, because it happens at build time. `build.rs` declares it with
  `cargo:rerun-if-env-changed=PG_SENTRY_DSN`, and `tools/test_ci_files.py` checks that declaration. Phase 1 checks its form
  against the build-script rules in `tools/boundaries.py`.
- **Layers.** The new crate gets an entry in `tools/crate-layers.txt`, and `desktop` lists `report` as a dependency it may use.
- **Environment.** `production` for release builds, `development` for `just build`, `test` for the test harness. These are the
  names the server's projects use.
- **Release.** `gallery@<CARGO_PKG_VERSION>+<sha>`. The sha comes from a new `build.rs` step (`git rev-parse --short=12 HEAD`,
  plus `-dirty` when the tree has changes). With no git (a tarball build) the sha is `unknown`, and the release says so.
- **Identity.** None (D8). The SDK's `send_default_pii` stays false, and no `user` field is set.
- **Sampling.** Errors `1.0`. Traces, profiles, sessions and logs disabled. Breadcrumbs capped at 50 per event.

## 7. Consent

States: **Unset** (default), **Off**, **On**. Stored in their own file, `<home>/report-consent.json`, not in
`gallery.json`:

```json
{"consent": "unset" | "off" | "on", "offered": ["<dump name>", ...]}
```

The reason is that the preferences store moves a corrupt `gallery.json` aside and loads defaults (`prefs.rs:180-186`). That
would turn a stored Off into Unset on the next start. The consent file has one reader, `pg-report`'s, used before the
window (13) and by the settings panel. Its rules:

- Missing file: Unset, `offered` empty.
- Unreadable or unparseable file: **Off**. The file is left in place, not moved aside and not overwritten. A notice on the
  window says why. Only an explicit choice in the dialog or the settings panel rewrites it.
- Writes are atomic (a temporary file, then a rename). Each write is one choice, so a crash mid-write leaves the old value.
- `offered` lists the dump names the startup offer has already shown, at most 20, pruned when the dumps are deleted. The
  offer is shown for a pending dump that is not in the list. A boolean could not do this: a new dump after an offer
  would never be offered.

| Behaviour | Unset | Off | On |
|-----------|:----:|:---:|:--:|
| Run file records | yes | yes | yes |
| Crash child runs; dumps written under `<home>/crash/` | yes | no | yes |
| Events and breadcrumbs sent | no | no | yes |
| Pending dumps uploaded | no | no (kept; deleted only by *Don't send*) | yes |
| Startup offer dialog | yes, once per pending dump | no | no |

Transitions:

- **Startup offer.** If Unset and pending dumps exist, show a dialog once after the window is up, never before the startup
  work starts. The dialog states what is sent, and that a dump includes a memory snapshot that may contain file paths and the
  install folder and module paths. Buttons: *Send* (sets On and uploads), *Not now* (stays Unset; dumps stay, newest 20),
  *Don't send* (sets Off and deletes the dumps). Strings are Fluent (`.ftl`), as every other user-facing string.
- **Settings toggle.** A preference "Send error reports" in the settings panel, with the same wording, plus a "Send a test
  report" button. The button is enabled only at On. It is an explicit user action that sends one fixed event: a constant
  message, the release metadata, and no records from the run. It is the only send that does not come from the log (O3).
- **Runtime change.** Turning On starts forwarding at once. The crash handler starts with the next start, and the panel says
  "Crash reports start with the next start." Turning Off stops forwarding at once. The crash child is told over its socket to
  stop writing dumps (a `disable` message the parent sends on the Off transition), so a crash after Off in the same session
  writes no dump. The child exits when the parent exits. The exception handler stays attached until then and writes nothing
  while the child is disabled.
- **Off clears what is queued.** The forwarder re-checks consent before every capture and before the run-end summary, so a
  queued item does not send after Off. On Off the forwarder drops its client without a flush, and the SDK's queue is discarded.
  Events queued at the moment of Off are lost. That is accepted: Off means nothing more is sent.

Not in this version: consent per dump, or consent per machine rather than per data folder. The consent file is per data
folder, the same scope as the catalog.

## 8. Event pipeline

- **The layer.** The layer is a `tracing_subscriber::Layer` in `pg-log`, because `pg-log` is one of the three crates that may
  use `tracing_subscriber` (`tools/boundaries.py:99`; `crates/README.md:196`). `pg-report` does not depend on
  `tracing_subscriber`. It implements a `ReportSink` trait that the layer calls with a plain record: target, level, line
  and allow-listed fields. The layer is attached with a per-layer filter, `layer.with_filter(LevelFilter::WARN)`, so only
  warn and error events reach it. A layer-level max-level hint is not enough, because other layers' Info events would still
  reach it.
- **Intake.** On each delivered event the sink checks consent (one atomic load). Unset or Off: return. On: apply the target
  allow-list and the field allow-list (9.1). These are table lookups on the emitting thread, and they keep no text except
  allow-listed values.
- **Before start.** The layer is installed with the log, before the configuration exists. Until `pg_report::start` runs,
  intake items go into a fixed ring of 32 (a fixed array, not a growing list). Each item is already allow-listed, so the
  ring holds no free text. `start` drains the ring if consent is On, and drops it otherwise.
- **Event content.** An error record becomes an event with its **callsite identity** (`target`, the line of the emitting
  macro, `level`) and its allow-listed fields, and no free text. The run file has the text; the report has the place it came
  from. A panic is the one exception: its message is kept, after redaction (10). A Qt message carries its category and,
  where Qt provides one, its callsite (12); never its text. Warnings are breadcrumbs with the same content: callsite and
  allow-listed fields, no text (O6).
- **Dedupe.** A fixed table of 256 fingerprints per run. The fingerprint is `level`, `target` and `line`, not the message, so a
  message with a changing number still dedupes. The first occurrence of a fingerprint is sent at once, provided the table has
  room. Repeats are counted, and one summary event carries the counts when the run ends. The table never evicts. Once it is
  full, a new fingerprint is **not** sent: it increments an overflow counter, which the summary carries. An overflowed
  callsite therefore sends nothing on repeat, so a crash loop or a Qt warning storm cannot send without bound.
- **Target allow-list.** The layer forwards only records whose target begins with `pg_` (the app's crates) or is the Qt
  bridge's target, `pg_desktop::qt`. Third-party targets (`ureq::`, `hyper::`, and the `log` crate's bridged records, which
  keep their own targets, `deny.toml:89`) are dropped. A dependency's warning cannot reach the report, whatever it says.
- **Breadcrumbs.** `warn` records only, with target, level, callsite and allow-listed fields, and no text (O6). At most 50 per
  event (the SDK's `max_breadcrumbs`). The stall warnings from the watchdog are breadcrumbs too.
- **Threads.** The layer does not capture on the emitting thread. It hands the allow-listed item to a bounded channel
  (`crossbeam-channel`, `try_send`). A dedicated forwarder thread owns the SDK client and does every capture, redaction and
  flush, including the shutdown flush (13). There are two channels:
  - a **normal** channel for errors and warnings, which drops and counts when full;
  - a **priority** channel for panics and fatal Qt messages, with its own capacity of 8, so that a warning storm cannot
    starve it.

  The layer, the panic listener and the Qt handler take no SDK lock. They wait on nothing except, for an unrecovered panic or a
  fatal Qt message, the forwarder's acknowledgement (10, 12).
- **Forwarder death.** If the forwarder thread panics, its receivers disconnect. The senders see the disconnect, the layer
  disables itself with an atomic flag, and one warn record goes to the run file.
- **Unwinding.** The Rust entry points called from C++ (`qt_message`, 12) catch unwinds themselves and return. A panic must
  not unwind through the cxx bridge, which aborts.
- **Transport.** The `sentry` crate with `default-features = false`, and the `ureq` feature with `native-tls` listed by
  name. The `native-tls` feature is also part of the default `transport`, which selects `reqwest` as well; a default build
  pulls in `reqwest` and rustls, and is rejected (15). The SDK's own worker thread sends. The forwarder calls
  `Client::flush`.
- **Redaction placement.** Path and URL redaction (9.2) runs on the forwarder thread, on the panic message and on the SDK's
  own strings, which the `before_send` hook handles (9.2 item 2a). The listener hands the raw panic message across the channel;
  it is never transmitted in that form.

## 9. Redaction

This is the part the design depends on most. Every item that leaves the process passes through it.

### 9.1 Field allow-list

The layer sends only the fields named for the record's kind. Everything else is dropped, not redacted. The allow-list is a
constant table in `redact`:

- **Event fields:** `kind`, `class`, `phase`, `stage`, `pass`, `outcome`, `code`, `attempt`, `count`, `duration_ms`,
  `status`, `reason`, `part`. A value is kept only if it is a number, a bool, or a string that exactly equals one of the
  allow-list's values (the emitter's enum names). `tracing` does not expose whether a string is `'static`, so the test is the
  exact match, not the type. Any other string field is dropped.
- **Breadcrumbs:** target, level, callsite and the allow-listed fields. No text (O6).
- **Session metadata** (the `contexts` block): build version, sha, OS version, architecture, and the locale's language tag.
  Not the data folder, not the pid, not the local UTC offset (the run file keeps those).
- **Dropped outright:** `file`, `file_id`, `error` text of catalog and file ids, `path`, `url`, and every field of a
  `watchdog` snapshot. Snapshots are not sent; their stalls arrive as warn breadcrumbs.

Current emitters that carry such fields, `crates/app/src/images.rs:163` (`file = file_id.get(), error = text`) and
`crates/app/src/images.rs:345` (`part = what, error = %other`), lose them at this layer. Their messages are handled by 9.3.

### 9.2 Path and URL redaction

Applied to every string sent: a panic message, event `exception.value`, `location`, backtrace frame file names, and the
allow-listed values.

1. **Roots.** The values of `PG_HOME`, `PG_CATALOG_DIR`, `PG_PREFS`, the install folder (`current_exe`'s parent), the
   build's source root (the remapped form, 14) and `%USERPROFILE%` extend the start tokens in item 2, so a root without a drive
   letter starts a run. Roots are **not** substituted inside a run. Replacing only `C:\Users\Torres` in
   `C:\Users\Torres\Pictures\2019.Summer\IMG_0001.jpg` would leave `\Pictures\2019.Summer\IMG_0001.jpg`. Each run is replaced
   whole.
2. **Path shapes:** a drive path, a UNC path, a `file:` URL, and a relative path with separators. The rule is defined so that
   a test can generate its cases:
   - **Start.** A token (a run of non-space characters) that contains `\` or `/`, or begins `[A-Za-z]:`, `\\` (UNC),
     `\\?\` (which includes `\\?\UNC\`), or `file:`. A token with a separator is a path even without a drive, so
     `see foo\bar` redacts `foo\bar`. A URL is a token with `/`, so its host is redacted too; that over-redaction is accepted.
   - **Run.** The match runs to the first of: `"`, `<`, `>`, `|`, a newline, the end of the string, or two spaces. A single
     quote is not a terminator, because `O'Brien` is a folder name. A folder name with one space (`Summer 2019`) is inside the
     run. Over-redaction is accepted, because under-redaction is the failure this design rules out.
   - **Replacement.** `<path>`, plus the last segment's extension only when that extension is in the media and document list
     of item 2a, matched case-insensitively and kept as written. So `C:\Photos\2019.Trips` becomes `<path>`, and
     `C:\Photos\IMG_0001.JPG` becomes `<path>.JPG`. A quoted path such as `'C:\a b\c.jpg'` has `jpg'` as its last segment,
     which is not in the list, so it becomes `<path>`.
   - **Verbatim prefix.** `\\?\` is part of the start token, not stripped first, so `\\?\UNC\nas\share\x.png` becomes
     `<path>.png` in one run.
2a. **Bare file names.** A separator-free stem followed by `.ext`, where `ext` is in the list below, is replaced by
   `<file>.ext`. The match is case-insensitive, and `ext` must not be followed by a letter or digit, so `IMG_0001.jpg:`,
   `"IMG_0001.jpg"` and `(IMG_0001.jpg)` all match. The stem is any run of characters other than whitespace and
   `"'()[]|:,;`. The list is:
   `jpe?g`, `png`, `tiff?`, `heic`, `webp`, `gif`, `bmp`, `raw`, `cr2`, `cr3`, `nef`, `arw`, `dng`, `orf`, `rw2`, `mp4`,
   `mov`, `mkv`, `avi`, `txt`, `json`, `log`, `pdf`, `sqlite`, `sqlite3`, `db`, `xmp`, `xml`, `csv`, `html`, `ini`, `cfg`,
   `toml`, `yaml`, `exe`, `dll`, `pdb`.
   The list is a constant in `redact`, and the proptest draws from it. A bare name with a space (`my holiday.jpg`) keeps the
   words before the space. That is a known limit: such a name can reach a report only as a `&'static` panic literal, which is
   written in source and reviewed (9.3). The backstop is not relied on for runtime text.
2b. **SDK-added strings.** The SDK adds fields the design does not name: `server_name`, `contexts`, debug images or modules with
   absolute paths, and stacktrace `abs_path`. One `before_send` hook walks every string in the event (recursively, through the
   serialized value), applies items 1 to 3 and 4, sets `server_name` to none, removes every frame's `abs_path`, `filename`
   and `module`, and drops any module whose path is outside the install folder (or reduces it to its file name). The byte
   search in 17 checks the result.
3. **The user's name.** Every occurrence of the Windows user name (`%USERNAME%`), case-insensitive, as a whole word, is
   replaced by `<user>`. This catches names in text that is not a path.
4. **URLs.** A URL is a token with `/`, so item 2 replaces the whole of it, scheme and host included. The query is never
   kept. `crates/log/src/pipeline/record.rs` already requires emitters to keep queries out; this is the second check.
5. **Backtrace frames.** A frame keeps its function name and `line`, and loses its file, the SDK's `abs_path`, `filename` and
   `module`. The symbolicator uses the PDB, so grouping does not need the file. Standard-library and dependency frames follow
   the same rule.

Order: the path shapes (item 2) replace whole runs first, then the bare-name rule (2a), then the user name (3). A root is never
substituted inside a run (item 1). The proptest in 17 checks each step.

### 9.3 Free text in messages

A message is a formatted string (`tracing::warn!("{e}")`). The design does not parse it for structure. Its exposure is
limited by where it goes:

- **Events carry no free text** (8). An error record's event has its callsite and allow-listed fields only. A panic's message
  is the one free text an event carries, after 9.2.
- **Breadcrumbs carry no text (O6).** Emitter text reaches the server only through a panic's message. The breadcrumb residual
  is removed, not redacted.
- **The residual, stated plainly.** A panic's message can carry a bare file name or a value the redactor does not recognise.
  The phase 2 audit covers the panic sites as well.
- **The audit** (`git grep`, 2026-12-04): 122 `warn!`/`error!` sites under `crates/`, of which 50 interpolate a path-like,
  file-id or error value by a name heuristic. Sites that pass a path, for example `crates/desktop/src/lane_model.rs:236-245`,
  `crates/app/src/library.rs:595`, `crates/desktop/src/controller.rs:78` and `crates/desktop/src/providers.rs:73-208`, lose
  their text in reports, as O6 requires. Their run-file text is unchanged.
- **Phase 2 changes those 50 sites.** Each whose message interpolates an `io::Error` or a path reports the error's `kind()`
  and a fixed phrase, where the path adds nothing a developer needs. The log file keeps the full text; only the report loses
  it.
- **The source sweep.** A new emitter that puts a path into a message is caught by a Python scan under `tools/` (17). It fails a
  `warn!`, `error!`, `panic!` or `expect` whose arguments name a path-like variable, unless the site carries a reviewed marker.
  A source scan is used because a runtime unit test cannot read source.

Residual risk, stated: a free-text message can still carry a non-path identifier the redactor does not know (a hash, a rating's
value). The guarantee is "no path, file or folder name, URL query, user name or catalog value", not "no text at all".

### 9.4 Yandex

Yandex data reaches a report by three routes, and the design closes each one directly:

- **Targets.** The layer drops any record whose target is in the Yandex set: `pg_yandex`, `pg_app::yandex`, `pg_desktop::yandex`
  and `pg_desktop::providers` (which warns about Yandex images, `crates/desktop/src/providers.rs:139-159`). A test sends a
  record from each target and checks that none is forwarded.
- **Text.** Events and breadcrumbs carry no free text (8, O6). The only text is a panic's `&'static str` message. A Yandex
  transport string (`YandexError::Transport(String)`) is therefore never in a report, whatever the record's target.
- **Fields.** Allow-listed fields take enum or constant values only (9.1). A Yandex value that is not one of them is dropped.

A source check is **not** used for Yandex. Selecting files by name over-selects: `crates/desktop/src/lib.rs` mentions Yandex but
warns under the target `pg_desktop`, which is not dropped. The three routes above are enforced by the layer and its tests. A
dump is the one route they do not cover (9.5).

### 9.5 Minidumps

A minidump is process memory, and it has structure the redactor never sees. It contains the **module list**: the full path of
`gallery.exe` and of every loaded DLL, and each module's PDB path. If the app or a DLL lives under the user's profile, that path
is in every dump, whatever the memory holds. It also contains any string the process held in its stacks and in the memory the
chosen dump type keeps. The design cannot filter a dump after the fact. The controls are:

- **Dump type.** The handler writes the smallest dump that still has the stacks, the module list and the thread list. Phase 5
  measures what each choice contains (stacks only, normal, or with some memory), and the choice is recorded here (O4). A dump
  with full heap memory is not used.
- **Consent.** Dumps are uploaded only at On, after the dialog has said so (7).
- **Local.** Dumps stay under `<home>/crash/` and are deleted after a successful upload, on *Don't send*, or when they fall out of
  the newest 20.
- **R3 scope.** R3 (no sensitive data) covers the event JSON and is tested there. For dumps, R3 is replaced by the disclosure
  above.

Residual risk, stated: a user who chooses Send sends those paths, and any path in memory, to their own server. The dialog
discloses this; it is not hidden from the user.

## 10. Panics

- **Listeners.** `pg-log`'s `on_panic` changes from a single `OnceLock<fn(&str, &str)>` (`crates/log/src/pipeline/panic.rs`) to a
  registration list, `Mutex<Vec<fn(&PanicReport)>>`, written once at start. `PanicReport` holds `message`, `location` (file,
  line, column), `backtrace`, and `static_payload: bool`. The flag is set from the payload's type inside the hook.
  `payload_text` today folds a `&str` and a `String` payload into the same text (`panic.rs:55-63`), so the change returns the
  type with the text.
- **Listeners today.** `pg_report::on_panic` and `panic_log::show_box` (the error box, skipped when caught). The report listener
  is registered first. `show_box` is modal, so it would hold the report back if it ran first.
- **Flush.** `pg_report`'s panic listener sends the panic to the forwarder on the **priority** channel (`try_send`, reserved
  capacity). It waits **only** when the panic is not caught. The wait ends when the forwarder acknowledges that the event was
  **sent**, or after 1 second, whichever is first. The forwarder captures and then calls `flush(1 s)` before it acknowledges, so
  the acknowledgement means "sent, or 1 s elapsed", not "queued". A caught panic never waits (R7). An unrecovered panic may
  abort (the `extern "C"` case, `panic.rs`), so this wait is what lets the event leave before the process ends. If even the
  priority channel is full, the panic is counted and not waited for.
- **What a panic event carries.** Its location (`target` and `line`; the hook's file is dropped at the listener), its panic
  type, and its message **only when the payload is a `&'static str`**. A formatted payload (a `String`, which is what
  `format!`-built messages produce) is sent without its text; the location and type identify it. A bare name in
  `expect(&format!("bad header in {name}"))` would otherwise reach the event.
- **One source for "caught".** Today there are two flags: `pg_jobs::panics::catch` sets `CAUGHT`
  (`crates/jobs/src/panics.rs:22-32`), and `panic_log::recovered` sets its own thread-local `RECOVERING`
  (`crates/desktop/src/panic_log.rs:18-26`). The GPU path uses the second: `crates/desktop/src/gpu_device.rs:37` runs
  `recovered(ffi::make_gpu_device)` on a thread joined at startup (`crates/desktop/src/lib.rs:131`, `:191`). Two steps remove the
  split:
  - `gpu_device` calls `catch` through `pg_app`'s re-export, `pg_app::catch_panic`, because desktop does not depend on
    `pg-jobs` (`crates/desktop/Cargo.toml:19-20`);
  - `RECOVERING` is deleted, and `panic_log::show_box` reads `pg_jobs::panics::caught()` through `pg_app::panic_caught`, which
    already exists.

  Then one flag is set by every recovered panic. The GPU thread does not flush, and startup does not wait on it.
- **Listeners read the flag themselves.** `pg-log`'s normal dependencies do not include `pg-jobs`; it appears only under
  `[dev-dependencies]` (`crates/log/Cargo.toml:37`). So `PanicReport` carries no `caught` field. The listeners, which run on the
  panicking thread, call `pg_jobs::panics::caught()` themselves, and `pg-report` depends on `pg-jobs` for that.
- **Hook discipline.** The hook must not panic and must not emit `tracing` events (`panic.rs` already says so). The listeners do
  not log; they hand the item to the forwarder and return.

## 11. Native crashes

### 11.1 Mechanism

- **Out of process.** The crash handler runs in a child process started from `gallery.exe` itself:
  `gallery.exe --report-crash-server <socket-name> --home <home>`. The child is a minidump server (`minidumper`'s `Server`,
  whose `run` is a blocking loop that returns once the shutdown flag is set). The parent registers an exception handler
  (`crash-handler`'s `CrashHandler::attach`), which connects to the child with `minidumper`'s `Client` and asks it to write a
  dump when an exception occurs. Because another process writes the dump, it works after heap corruption, stack overflow and
  access violations in Qt or libjpeg, where an in-process writer may not run.
- **One binary.** No third executable, and no change to `just deploy`'s file list. The child is the same `gallery.exe`, started
  with a hidden argument. The socket name and the home folder are passed as separate `Command` arguments (argv, never a shell
  string), so a path with spaces or non-ASCII characters is safe. `pg_desktop::run` checks for the argument as its first
  statement (13, step 0), so the child starts no log, watchdog, audio or window. The dispatch lives in `pg-desktop`, not in
  `gallery`'s `main.rs`, because `gallery` depends only on `pg-desktop` and `pg-platform` (`crates/gallery/Cargo.toml:20-22`),
  and the crash server needs `pg-report`.
- **Lifetime.** The parent holds the child's stdin pipe open for the life of the parent. A watchdog thread in the child reads
  stdin to EOF and then sets the server's shutdown flag, so the child exits when the parent exits or crashes. This is not
  automatic. `minidumper`'s `Server::run` does not return when its client disconnects, and a child without the watchdog stayed
  alive after its parent exited (crash-path probe, 19). The child's stdout and stderr are null: an inherited console handle kept
  the parent's shell waiting until the child was killed.
- **Socket name.** `minidumper` on Windows emulates Unix domain sockets over Winsock. It does not use named pipes, and a socket
  path is limited to 108 bytes (API check, 15). The socket lives under `<home>\crash\`, so it stays inside the app's home
  (`crates/README.md:316`). Its name is short and unique per run (a random suffix).
- **Length check.** A home path too long for the 108-byte limit means no crash capture for that run. The start checks the
  length **before** the child starts, writes a warn record, and does not start the child. The probe's 141-byte socket path failed
  only at bind, with `specified path is too long`, after the child was already running, and its parent gave up after 5 s.
- **Startup.** `pg_report::start` starts the child before `app::open`, when consent is not Off. The child is started, and its
  handshake awaited, on a background thread with a 2-second bound, so the window never waits for it (R4). If the handshake fails,
  the run goes on without native-crash capture, with a warn record. Crashes before `start` are not captured (13).

### 11.2 Dump files and upload

- **Location.** `<home>/crash/<start>-<pid>.dmp`, with a sidecar `<start>-<pid>.json` holding the release, the run file's name
  (no folder), the OS version, and the dump type. The parent sends this metadata to the child when it connects, and the child
  holds it from the handshake. The child writes the sidecar at the moment of the dump. A parent that has already died cannot
  write it, which is why the child, not the parent, writes it.
- **Upload.** At a start with consent On, each pending dump is sent as a Sentry minidump event: an SDK envelope with the minidump
  attachment, to the `minidump` endpoint of the DSN. `sentry-types` has `AttachmentType::Minidump`, which creates an error event
  and is symbolicated. `Envelope::filter` (`sentry-types/src/protocol/envelope.rs`) removes every attachment from an envelope
  that has no event item. So the dump travels with its event, in one envelope. Phase 5 decides between the SDK's envelope and a
  direct POST to the `minidump` endpoint, whichever its check supports. On success the dump and its sidecar are deleted. On
  failure they stay, and the next start retries. The sidecar keeps an `attempts` count, and a dump is retried at a start only
  while `attempts` is below 3.
- **Retention.** The newest 20 dumps are kept (R6), the same rule as the run files.
- **Symbols.** A dump is symbolicated against the PDB with the same debug id (14).

### 11.3 Fallback

If phase 5's checks show that the Rust path cannot give a usable dump on this toolchain (the crash handler does not fire in the
static Qt build, or the dumps are unreadable), the fallback is `sentry-native` with its crashpad backend, reached through a C++
shim in `crates/desktop/cpp`. It needs a third binary, `crashpad_handler.exe`, in `just deploy`, pinned by version and SHA-256 in
the Justfile, and a C build under the static Qt toolchain. The events path (5) is the same either way; only the crash mechanism
changes.

## 12. Qt

- **Handler.** `qInstallMessageHandler` is installed in C++ (`crates/desktop/cpp`), once, before the engine loads. It keeps the
  previous handler and calls it after forwarding, so stderr output is unchanged.
- **Mapping.** `QtDebugMsg` → `debug`, `QtInfoMsg` → `info`, `QtWarningMsg` → `warn`, `QtCriticalMsg` → `error`, `QtFatalMsg` →
  `error` (the process then aborts). The category comes from `QMessageLogContext::category`. The file and line from the context,
  when present, are reduced by 9.2.
- **Release context: verified for the app's C++; partly verified for Qt's libraries.**
  - `qlogging.h` in the kit (`C:/Qt/6.12.1/msvc2022_64`, lines 151-157) defines `QT_NO_MESSAGELOGCONTEXT` whenever `QT_NO_DEBUG`
    is defined.
  - The app's C++ is compiled by `cxx-qt-build` at the pinned rev `dea8556` (`Cargo.toml:169`). Its `setup_cc_builder`
    (`crates/cxx-qt-build/src/lib.rs:768-775` in that checkout) defines `QT_NO_DEBUG` for every build that is not a debug build. So
    a release `gallery.exe` carries no file or line on `qDebug`/`qWarning` calls from the app's C++.
  - Qt's own library messages depend on how the kit's libraries were built. The kit's CMake and qmake consumer settings define
    `QT_NO_DEBUG` for non-debug configurations (`lib/cmake/Qt6Core/Qt6CoreConfigExtras.cmake:15`,
    `mkspecs/features/qt.prf:18`). That suggests the release libraries were built the same way. The DLLs have not been checked,
    so this part is **unverified** (19).
  - The design does not depend on the open part. Where a message has no context, the handler reports the category alone as its
    callsite. The dedupe fingerprint for such a message is its level and category, not its text, so numbers in the text do not
    defeat dedupe. The fingerprint is never sent; it groups repeats on this machine only. The phase 4 test records which case the
    kit gives.
- **Forwarding.** The handler calls the Rust function `pg_report::qt_message` through the desktop's cxx bridge. That function emits
  a `tracing` event on the target `pg_desktop::qt`, so the run file and the Sentry layer see it through the same path as every
  other record.
- **Reentrancy.** A thread-local guard. While the handler is forwarding, a Qt message that the forwarding itself causes (a log from
  inside tracing) is passed to the previous handler only. Without this, a loop is possible.
- **Threads.** Qt may call the handler from any thread. The Rust side is thread-safe (tracing's dispatch is). The handler must not
  call any Qt API.
- **Fatal messages.** `QtFatalMsg` makes Qt abort after the handler returns, so the handler does a bounded handoff to the forwarder
  (1 second) before it returns, on the priority channel. Without the handoff the event is lost.
- **QML errors.** An uncaught QML or JavaScript error is a Qt warning with a file URL and line. The URL is reduced by 9.2 (the
  install folder becomes `<install>`), and the message text by 9.2 and 9.3.

## 13. Startup and shutdown

Order in `pg_desktop::run` (`crates/desktop/src/lib.rs`: audio at line 98, log install at 101, `Config::from_env` at 121):

0. **Child dispatch,** the first statement. If the process was started with `--report-crash-server`, it runs the minidump server and
   returns, with no log, watchdog, audio or window started.
1. `pg_log::pipeline::install` with the report layer, which is inert until `start`.
2. The Qt message handler, installed before the QML engine loads. It may run before the configuration, so its records go to the
   pre-start ring.
3. `Config::from_env`.
4. `pg_report::start`. Consent is needed here, before `app::open` creates the `PrefStore` (`app::open` opens it at
   `crates/app/src/app.rs:132`). It is read from `<home>/report-consent.json` by `pg-report`'s own reader (7), not from
   `gallery.json`, so the preferences store's corrupt-file handling cannot change it. An unreadable or corrupt consent file gives
   **Off**: nothing sent, no dumps, and a notice on the window says why. `start` then starts the client if On, starts the crash
   child if not Off, drains the pre-start ring, and schedules the pending-dump step.
5. `app::open`, the window, and the startup offer dialog after the window is up.

The layer is given to `pg-log` through an install slot. That slot takes one optional layer today (`install_with_stderr<L>`,
`crates/log/src/pipeline/install.rs:111`), which the driver's console layer uses. The install takes a list of boxed layers instead:
`gallery` passes the report layer, and `pg-driver` passes its console layer. This is a change to `pg-log` (phase 1).

**Shutdown.** `LogRun::drop` ends the log's run and calls `pg_report::shutdown`. That sends the forwarder a shutdown message and
waits up to 2 seconds for its acknowledgement; the forwarder then calls `Client::flush`. The UI thread never calls the client
(R4). After the bounded wait, the parent closes the crash child's stdin, and the child exits on EOF (11.1). The SDK has no root-level
flush; the call is `Client::flush(Option<Duration>) -> bool` (API check, 15).

Not covered: a crash in steps 1 to 3 (no crash handler yet), and a crash in the crash child itself. Both are logged to the run file's
fallback, as now.

## 14. Build, symbols and release identity

- **Remapped paths.** Release builds remap the source root, the Cargo home, the rustup home, the Qt kit and the user profile, so
  the binary and the PDB carry no user name and no machine-specific paths. Three cautions:
  - `RUSTFLAGS` set in the Justfile replaces any rustflags in `.cargo/config.toml` rather than adding to them. That config has `[env]`
    entries (`CC`, `CXX`, the MSVC `INCLUDE` and `LIB`) and may have rustflags too. The recipe must carry every flag the config
    has, or the build changes silently. The recipe reads the config and fails if it cannot match them.
  - `--remap-path-prefix` covers Rust only. The C and C++ objects (cxx-qt's generated C++, `crates/desktop/cpp`, and the static Qt
    libraries' objects) need MSVC's `/d1trimfile` for the cl.exe compiles, set through `CFLAGS` and `CXXFLAGS`, which the `cc` crate
    reads. Whether those reach the PDB is a phase 7 check.
  - `.cargo/config.toml` is untracked and holds this machine's paths, so nothing in it is committed. The remap lives in the Justfile.
- **Debug identity.** `build.rs` emits `PG_GIT_SHA` and `PG_GIT_DIRTY`. The release string is built from them.
- **PDB.** `just deploy release pdb` copies Qt's PDBs next to the exe (`Justfile:70-72`), not `gallery.pdb`. The upload recipe,
  `sentry-upload`, takes `target/release/gallery.pdb` directly, so it does not depend on what deploy copies. It runs
  `sentry-cli debug-files upload` with `SENTRY_URL=https://sentry.techtorres.uk`, `SENTRY_ORG=sentry`, `SENTRY_PROJECT=gallery`, and
  a token with `project:releases` only. The admin token is not used for uploads. The `sentry-cli` version is pinned in the Justfile,
  like the other tools. The recipe runs by hand after a release, not in `just build`.
- **Qt symbols.** Whether the static Qt build keeps Qt's symbols in the PDB is a phase 7 check. If it does not, Qt frames show
  without names, and that is accepted.
- **Release registration.** `sentry-cli releases new` and `set-commits` (with the sha) run from the same recipe, so the server links
  the release to its commit.

## 15. Dependencies and supply chain

New crates, each pinned in `Cargo.lock` and each checked with `just deny`:

- **`sentry`** (the Rust SDK), version 0.49.6, with `default-features = false`. Its defaults are `transport` (native-tls plus
  `reqwest`), `debug-images` and `backtrace`. The design turns the defaults off, enables `ureq` with native-tls, and turns
  `debug-images` and `backtrace` back on deliberately, because 9.2 depends on backtrace frames. The `tracing` and `panic`
  integrations are not enabled; the layer and the panic listener are ours.
- **`crash-handler` 0.8.1 and `minidumper` 0.11.0**, for 11. Both are MIT OR Apache-2.0 and support Windows, and the EmbarkStudios
  `minidumper-test` example runs the pair on Windows. Neither declares a `rust-version`. The pair compiles together on Rust 1.89.0
  (19).
- **The `sentry` MSRV.** `sentry` 0.49.6 declares 1.89, which equals this repository's MSRV. A later `sentry` that raises it forces an
  MSRV change, and that is the trigger to revisit the pin.
- **Transitive tree.** With `default-features = false`, `sentry`'s `ureq`, `native-tls`, `backtrace` and `debug-images` features
  add `ureq`, `native-tls`, `der`, `webpki-root-certs`, `sentry-backtrace`, `sentry-debug-images` and `findshlibs`. `reqwest` and
  `rustls` are not added. The licences are MIT, MIT OR Apache-2.0 or Apache-2.0 OR MIT, except `webpki-root-certs`
  (CDLA-Permissive-2.0, which the existing per-crate exception covers). No licence is GPL, LGPL, MPL or custom. Two crates declare
  slash-form strings, `plain` (via `goblin`) and `range-map`; `cargo deny` 0.22.1 accepts them (19, O7). The highest
  `rust-version` in the tree is 1.89 (`uuid`), equal to the repository's.
- **Unmaintained crates in the new tree.** Last released in 2023 or earlier: `findshlibs` (2021, via `sentry-debug-images`),
  `hex` (2021), `utf-8` (2021, via `ureq`), `debugid` (2022), `range-map` (2022), `plain` (2017, via `goblin`) and `smart-default`
  (2023). They are not a deny failure by themselves, and they are stable. They are open decision O7.

**`deny.toml` wrappers.** `deny.toml` bans a crate except under named wrapper crates, and the lists are strict. The design needs,
in the same commit as its first code:

- `ureq`: `wrappers = ["pg-yandex", "sentry"]`. `cargo-deny` checks a wrapper list against the **direct** dependents of the banned
  crate, and `sentry`'s `ureq` transport depends on `ureq` directly. Without `sentry` on the list, `cargo deny` fails; with it, the
  bans, licences and sources checks pass (19). `pg-report` is not listed, because it depends on `sentry`, not on `ureq`.
  The comment on the line must explain the second parent. `crates/README.md:75` ("the only HTTP client") changes accordingly, and so
  do the logging and layering rules at `crates/README.md:196` and the crate list at `:203-210`.
- `tracing-subscriber`: unchanged, `wrappers = ["pg-span", "pg-log", "pg-testkit"]`. The layer is in `pg-log`, and `pg-report` does not
  use the crate.
- `sentry`, `crash-handler`, `minidumper`: no ban today. Each gets a `wrappers` entry if phase 5 shows it is reached only from
  `pg-report`.

**Status of the `ureq` change:** it was applied to the working tree and passed `cargo deny check bans` on 2026-12-04. At the time of this
rewrite the working-tree `deny.toml` matches HEAD again, with `wrappers = ["pg-yandex"]`, so the change must be reapplied in phase 1.

**TLS.** The point of native-tls on the `ureq` transport is one TLS stack for the app: Schannel, as `ureq` and Qt already use. The
alternative, `reqwest`, adds rustls, tokio and a CA bundle, and its `webpki-root-certs` path would need the existing exception list to
grow. That is rejected (O5). If phase 5 shows the `sentry` crate cannot use native-tls without `reqwest`, the decision is taken again in
section 22, not made silently.

**Other crates.** `tracing-subscriber`, `proptest` and `crossbeam-channel` are already in the workspace (`Cargo.toml:62`, `:45`, `:23`).

## 16. Server

Done (phase 0). The remaining server work is decided here, and each item is checked through the API before a release rather than
assumed.

- **IP scrubbing. Done 2026-12-04.** `scrubIPAddresses` was `false` on `gallery` and `gallery-scratch`, read through the API. It is now
  `true` on both (PUT, then read back as `true`).
- **Upload limit. Checked 2026-12-04.** Synthetic uploads to the `gallery-scratch` minidump endpoint, of 1, 5, 20 and 100 MB, each
  reached the application and were refused with `400 invalid minidump`, not a proxy 413. The proxy therefore accepts at least 100 MB.
  The design's dumps are far smaller than that, so no dump-size measurement gates this.
- **Symbolication. Checked 2026-12-04, partly.** A minimal valid minidump (32-byte header, no streams) was accepted with `200` and
  became an event on `gallery-scratch`. Its processing record shows `native_symbolicator_failed: "The system information stream was not
  found"`, which only symbolicator produces. So symbolicator runs and processes minidumps. What is not checked is that a real dump
  symbolicates against an uploaded PDB. That needs a real dump, which is the crash path's own test (phase 6).
- **Probe artefact.** The probes created one event on `gallery-scratch` (id `2c660c56-12b5-40c6-9eb5-3cf0cc02f71d`, type `minidump`,
  with an `<unknown>` issue). It is a test artefact. It is left in place and can be deleted on request.
- **Data scrubber.** The server's `dataScrubber` is on (its default) with no `sensitiveFields` or `safeFields`. The design relies on the
  client-side redactor, not on the server's scrubber, so the server's scrubber is a second layer, not the first.
- **Rate limit.** The server's default for the `gallery` project, reviewed after the first week of use.
- **Inbound filters.** None needed; the redactor is the filter.
- **Retention.** The server's default. Events contain no personal data by design (9), so retention is a disk question, not a privacy one.
- **Alerts.** One alert for a new issue in `gallery` production, to the owner. None for `gallery-scratch`.
- **Users and access.** The photo-gallery team's members are the people who read reports. Superuser access to the org is read from the
  organisation endpoint (`allowSuperuserAccess`). The consent text's "Learn more" link states that the operator of the server can read
  reports.

## 17. Testing

Each requirement has a check.

- **R1 (no network without consent).** An integration test runs the app's startup path with `PG_SENTRY_DSN` pointing at a loopback fake
  Sentry server that counts requests. With consent Unset and Off, after a deliberate error, a warning, a panic and a Qt warning, the
  count is zero. With On, the count is at least one.
- **R2 (dedupe).** The first occurrence is sent at once. Repeats are counted, and one summary event carries the count when the run ends.
  The test sends the same error 100 times and expects one event at once plus one summary with `count = 99`. A second test sends 300
  distinct callsites and expects the table to hold 256, the overflow to be counted, and the overflow counter to appear in the next
  summary.
- **R3 (no sensitive data).** A proptest generates random Windows paths, UNC paths, file URLs, URLs with queries, and user names. It
  inserts them in panic messages, the SDK's own strings and backtrace frames, and asserts that the redacted output contains none of the
  generated basenames, query values or the user name. The proptest draws its cases from the rule in 9.2, and a fixed corpus covers the
  known shapes (a drive path with spaces, a path with `\\?\`, a path in a QML `file:///`).
- **R3 byte search.** A serialised event, and a serialised dump's sidecar, is searched for drive prefixes, UNC prefixes, `file:` URLs,
  the user name, and every generated basename. Any hit fails. This is the check that 9.2 relies on.
- **R3 source sweep.** A source-scan lint under `tools/`, in the style of `tools/boundaries.py`, lists every `warn!`, `error!`, `panic!` and
  `expect` call under `crates/`. It fails a site whose format arguments name a path-like variable (`path`, `file`, `dir`, `folder`, `url`,
  or `error` on an `io::Error`), unless the site carries a reviewed marker: a one-line comment with a reason. This is a heuristic gate,
  not a proof.
- **R4 (no UI-thread wait).** A unit test blocks the SDK transport and measures the layer's hand-off to the channel: it returns in under
  1 ms, and drops with a counter when the channel is full. The panic test blocks the transport and asserts that the 1 s bound holds for
  an unrecovered panic, and that a caught panic (`pg_jobs::panics::catch`) does not wait at all. The crash child's handshake test blocks
  the child and asserts that the window's start is not delayed beyond the 2 s bound. The shutdown test blocks the forwarder and asserts
  that `shutdown` returns within 2 s, with the lost flush counted.
- **R5 (run file unchanged).** The existing `pg-log` tests stay green. A new test asserts that the run file holds an error record whatever
  the consent state.
- **R6 (dump bounds).** A test writes 25 dumps and asserts that 20 remain, newest kept.
- **R7 (flush).** Covered with R4.
- **R8 (no client without a DSN, or with `PG_SENTRY=0`).** A test builds the layer with no DSN, and another with `PG_SENTRY=0`, and
  asserts that neither constructs a client. The crash-child half (no child starts) needs the child, so it runs in phase 5. A third test
  asserts that, in a build without `report-dev`, setting `PG_SENTRY_DSN` constructs nothing, because the variable is not read.
- **R9 (identity).** A test asserts the release string and the environment on a captured event. It runs in phase 7, when the sha exists.
- **R10 (consent file).** Four checks on `report-consent.json`: a missing file reads as Unset; a corrupt file reads as Off and is left in
  place (its bytes unchanged after start); an unreadable file reads as Off; and a round trip keeps On, Off and `offered`. A fifth check: a
  `gallery.json` that the preferences store moves aside (`prefs.rs:180-186`) does not change the consent value.
- **Native crash (phase 6).** A test-only trigger forces an access violation. It is gated by the cargo feature `report-test-crash`, which is
  off in every release recipe and which the test enables explicitly. It is not gated by `debug_assertions`: the static-Qt release build under
  test is a release build, so that gate would be absent from exactly the build under test. The check: a dump is written under a scratch
  home, the sidecar is correct, and on a start with consent On the dump is uploaded to `gallery-scratch`. The test records the dump's size,
  and the dump type is chosen in phase 5.
- **Off during a crash (phase 6).** A test sets Off in a running session, forces a crash, and asserts that no dump is written.
- **Fatal Qt messages.** A test checks that a fatal message produces its event at the fake server when the process runs with consent On,
  and that the event leaves before the abort.
- **Qt (phase 4).** A `qmltest` case (offscreen, `QT_QPA_PLATFORM=offscreen`) emits a QML warning. It checks the run file, and the fake
  server when consent is On, with the file URL reduced.
- **Startup offer (phase 3).** The offer is tested with a fixture dump file, since real dumps first appear in phases 5 and 6.
- **Real data.** Every run uses a scratch home (`PG_HOME`, `PG_CATALOG_DIR`, `PG_PREFS`) with a synthetic library, never the real catalog
  on `D:/PhotoGallery`.
- **Checks.** `just check`, `just deny` and `just test-qt` run at implementation, not from this plan.

## 18. Failure modes

| Failure | Effect | Handling |
|---------|--------|----------|
| Server down or slow | Events queue in the SDK (bounded), then drop | The run file has the record. The UI does not wait (R4). |
| TLS error | Events drop; one warn record in the run file | No retry storm: the SDK backs off. |
| DSN absent | No client | R8. |
| Crash child fails to start, or the home path is too long for the socket | No native crash capture this run | Warn record; panics still captured. |
| Dump unreadable on the server | Event with no stack | The sidecar keeps the release and run name, so the report is still traceable. |
| Qt handler re-enters | Guard passes to the previous handler | 12. |
| Disk full at `<home>/crash/` | Dump write fails | The child logs a warn record; no retry loop. |
| Child outlives the parent | The stdin watchdog ends it | 11.1. Verified by the probe for a normal exit and a forced crash only. |
| User deletes `report-consent.json` | Back to Unset (the offer returns for pending dumps) | R10. |
| `report-consent.json` corrupt or unreadable | Off; the file is left in place; a notice says why | R10. Pending dumps are kept too; only an explicit *Don't send* deletes them. |
| Two windows open | Two children, two dump sets | Each dump's name carries its pid. |

## 19. Validation status and review record

### 19.1 What is checked

| Claim | Method | Result |
|-------|--------|--------|
| The feature set resolves and compiles; no `reqwest` or `rustls` in the graph | Scratch workspace with the repo's `Cargo.lock`; `cargo tree` | Verified 2026-12-04 |
| Every API name and signature the design uses exists | Probe crate that calls each name | Verified after three corrections: `make_crash_event` is unsafe and takes a closure; minidumper errors are `minidumper::Error`; `Client::flush` takes `Option<Duration>` |
| The crate pair compiles on Rust 1.89.0 (the repository's floor) | `cargo +1.89.0 check` on the probe and its graph | Verified |
| `cargo deny` bans, licences and sources pass with `sentry` on the `ureq` wrapper list | `cargo deny` 0.22.1 on the scratch workspace; `cargo deny check bans` on the repo | Verified 2026-12-04: without `sentry` the bans check fails; with it, the check passes. The repo's file no longer has the change (15). |
| Slash-form licence strings (`plain`, `range-map`) pass | `cargo deny` licence check | Verified |
| A forced access violation writes a minidump (`MDMP` header) | Crash probe, debug build | Verified: parent exit `0xC0000005`, dump 30,697 bytes |
| The child exits when the parent exits | Crash probe with the stdin watchdog | Verified. Without the watchdog the child stayed alive |
| A socket path past 108 bytes fails at bind | Crash probe, 141-byte path | Verified: `specified path is too long` |
| The path rule (9.2) leaks no separator, `file:` or listed extension | Python simulation, 50,000 random strings and the reviewers' examples | Verified against the rule, not product code. One accepted leak: a bare name with a space keeps its first word. |
| Crash-capture Qt context in the app's C++ | Reading `cxx-qt-build` source and the kit's `qlogging.h` | Verified for the app's code |
| IP scrubbing, upload limit, symbolicator | API read and writes; synthetic minidumps on `gallery-scratch` | Verified (16) |

### 19.2 What is not checked

| Item | Why not yet | Phase |
|------|-------------|-------|
| Dump contents (threads, modules) and dump type (O4) | Only the MDMP header was inspected; the probe dump is from a debug build without a PDB | 5 |
| Symbolication of a real dump against an uploaded PDB | Needs a real dump and a release build | 7 |
| Upload of a real dump; the Off-disables-dumps rule | Needs the crash child in the app | 6 |
| Qt DLLs' release macros (`QT_NO_DEBUG`) | Not checked in the kit's binaries | 4 |
| `just check` and `just deny` on the full workspace | Needs the phase 1 code | 1 |
| The static Qt build | Long and not run; avoided by project rule | 4 and 7 |
| Remap flags reaching the PDB and the C and C++ objects | Needs a release build | 7 |

### 19.3 Review record

Three adversarial reviews read the design and the cited code, and tried to break it. A fourth reviewer's path-rule examples and a
dependency check followed. Each finding below was checked against the file before it was accepted. Its full wording is in git
history at `727347db`. "Open" means the finding is still to be settled by a check in the phase named.

| ID | Finding (short) | Resolution |
|----|-----------------|------------|
| P1 | Dumps carry the install and profile paths in the module list; R3 did not cover them | 9.5; R3 scoped to event JSON; dialog discloses |
| P2 | The SDK adds its own strings (server name, contexts, module and frame paths) | 9.2 item 2b; byte search in 17 |
| P3 | A layer-level max-level hint does not filter other layers' events | Per-layer filter, 8 |
| P4 | `pg_desktop::providers` warns about Yandex errors and was missing from the target list | Added to the dropped set, 9.4 |
| P5 | Path shape stops at a space; bare names unmatched; catalog values unruled | 9.2; no breadcrumb text (O6) |
| P6 | Two "caught" flags; `RECOVERING` covers the GPU thread | One flag, 10 |
| P7 | Capture ran under the panicking thread's locks | Forwarder thread behind a bounded channel, 8 |
| P8 | The dedupe ring evicted; messages with numbers never dedupe | Fingerprint is callsite and level; 256 entries with counted overflow, 8 |
| P9 | The test button sent while Unset | Enabled only at On, one fixed event, 7 |
| P10 | Child dispatch ran after audio and the log install; the handshake had no timeout | 13 step 0; handshake on a background thread, 11.1 |
| P11 | `QtFatalMsg` aborts after the handler returns | Bounded handoff, 12 |
| P12 | IP addresses are a server setting, not an SDK property | 6 and 16 |
| P13 | A dead parent cannot write the sidecar | The child writes it, 11.2 |
| P14 | The kill switch conflicted with D1 and D6; R8 named a runtime variable | Three gates, 6; R8, 17 |
| P15 | Shutdown can exceed the 2 s; `install` took one layer | 2 s bound on the forwarder's flush; install takes a list, 8 and 13 |
| P16 | Default features off conflicts with keeping backtraces | `backtrace` and `debug-images` enabled on purpose, 15 |
| B1 | `deny.toml` wrapper lists were incomplete | Both lists updated in one commit, 15 |
| B2 | Off did not stop dump writing in the same session | Child told to stop on Off, 7 |
| B3 | Removing `recovered` regressed the GPU path | Same fix as P6, 10 |
| B4 | Consent was read before `PrefStore` existed | Pre-open read of the consent file, 13 step 4 |
| B5 | Phase order: R9 needs the sha; the Qt test needs the handler | R9 in phase 7; Qt test in phase 4, 20 |
| B6 | Test-hook gate was `debug_assertions`, absent from the release build under test | Cargo feature `report-test-crash`, 17 |
| B7 | `remap-path-prefix` does not reach C and C++; `RUSTFLAGS` replaces the config's flags | `/d1trimfile`; recipe reads the config, 14 |
| B8 | `deploy pdb` copies Qt's PDBs, not `gallery.pdb`; `sentry-cli` unpinned | Upload reads `gallery.pdb`; version pinned, 14 |
| B9 | Environment registry, `.env.example` and layer-file entries missing | Listed in 6 with checks |
| B10 | `deny` rules and `sentry` defaults not checked against a real crate | Checked; the `ureq` wrapper is required (15, 19.1) |
| B11 | `minidumper` Windows support, MSRV, `flush` name, `attach` safety | Answered from docs and source; built in 19.1 |
| B12 | Server: symbolicator and the proxy's upload limit unverified | 16; symbolication of a real dump open (phase 7) |
| B13 | Minor cited facts | Corrected in 4 |
| S1 | An unrecovered panic may not leave: the ack meant "captured", and the 2 s flush did not match the 1 s wait | The ack means "sent, or 1 s elapsed"; priority channel, 8 and 10 |
| S2 | A formatted panic message bypassed redaction | Only a `&'static str` payload is sent, 10 |
| S3 | An overflowed callsite sent on every repeat | Overflow only counts, 8 |
| S4 | Queued items and the summary were sent after Off | Consent re-checked; Off drops the client and queue, 7 |
| S5 | A corrupt `gallery.json` moved aside turned Off into Unset | Own consent file and reader; corrupt means Off, 7 and 13 |
| S6 | R8 was false when `PG_SENTRY_DSN` was set in a build with no DSN | Variable read only in `report-dev`, 6 |
| S7 | The Yandex rule selected files by type and missed `providers.rs`; dumps carry Yandex locals | Three routes, 9.4; dumps disclosed, 9.5 |
| S8 | Tests needed later phases; a decision gated a phase 1 test | Tests moved to the phase that can run them, 20 |
| S9 | Path rules were undefined for dotted folders, slashes, `\\?\UNC\` and stems | Rule defined and simulated, 9.2 |
| S10 | The Qt callsite was defined two ways | Verified from the kit header, 12 |
| S11 | The sweep was described as a runtime test and as a source scan | Source scan under `tools/`, 9.3 and 17 |
| S12 | D1 wording; the offered state had no field; the child's home and pipe; the Qt unwind rule; the forwarder's death | Each has a stated rule, 7, 8, 11.1, 12 |
| S13 | Reviewer facts that were wrong: `pg-jobs` in `pg-log` is a dev-dependency; `providers.rs` does import Yandex types; `Justfile` sets no `RUSTFLAGS` today | Corrected in the text |
| T1 | Path rule leaks: a root's substitution kept the folders after it; `\\?\UNC\` was stripped before matching; `see foo\bar`; `IMG.JPG` | Roots extend start tokens only; whole runs replaced; `\\?\` is a start token; extensions matched case-insensitively, 9.2 |
| T2 | `static_payload` could not be set from `PanicReport` | Flag added and set from the payload type, 10 |
| T3 | Breadcrumb text still listed as sent | Removed, 9 and O6 |
| T4 | R10 and the deletion row described a superseded design | R10 tests the consent file; table row, 17 and 18 |
| T5 | "Spike" wording in live text | Removed; checks are phase 5 and 6 items (owner's decision: no spike) |
| T6 | The Yandex source check over-selected and was unscheduled | Dropped; three routes instead, 9.4 |
| T7 | Child dispatch in `gallery` was impossible: it depends only on `pg-desktop` and `pg-platform` | Dispatch is the first statement of `pg_desktop::run`, 13 |
| T8 | `sentry` must be in the `ureq` wrapper list | 15 |
| T9 | The summary overclaimed (file names; the runtime DSN without `report-dev`) | 1 and 6 state the actual rule |
| T10 | A single `offered` boolean cannot re-offer a new dump | `offered` is the list of shown dump names, 7 |
| T11 | The fingerprint table said it evicted; it never does | Counts overflow, 8 |
| T12 | Coverage gaps in R8, R6, fatal Qt and the Off rules | Each in the test or phase lists, 17 and 20 |
| T13 | Qt release context: the app's translation units not known to define `QT_NO_DEBUG` | Design no longer depends on it; phase 4 records the case, 12 |
| T14 | The sweep covered `warn!` and `error!` but not `panic!` and `expect` | All four, 9.3 and 17 |
| T15 | `panic_log.rs` citation; a path example; phase 5 and 7 exits | Citation corrected, 4 |
| A1 | No root-level `sentry::flush`; the name is `Client::flush` | 8 and 13 |
| A2 | `CrashHandler::attach` is safe; `make_crash_event` and `CrashEvent` are unsafe | 5, 11 and 15 |
| A3 | The `ureq` feature has no TLS of its own; `native-tls` comes with the default `transport`, which also selects `reqwest` | Features listed by name, a default build is rejected, 8 and 15 |
| A4 | `minidumper` on Windows is socket emulation, not named pipes; 108-byte limit | "Socket" throughout, 11.1 |
| A5 | `Envelope::filter` drops attachments without an event; the attachment type was unconfirmed | `AttachmentType::Minidump` exists; the dump travels with its event, 11.2 |
| A6 | Both crash crates are MIT OR Apache-2.0 and Windows-capable; `sentry` declares 1.89 | Confirmed; the MSRV is a trigger, 15 |
| U1 | Events carried file names; R3 and section 1 said none did | Events carry `target` and `line` only, 8 and 9.2 |
| U2 | Bare names matched only at the end of a token | Replaced wherever they sit, 9.2 item 2a |
| U3 | Off deleted pending dumps; a corrupt file reads as Off and the dumps must be kept | Off keeps the dumps; only *Don't send* deletes them, 7 |
| U4 | The crash socket was in the temp folder, outside the home | Socket under `<home>\crash\`; length check before the child starts, 11.1 |
| U5 | The layer used `tracing_subscriber`, which only three crates may use | Layer in `pg-log`; `ReportSink` in `pg-report`, 5, 8 and 15 |
| U6 | `gpu_device` calling `pg_jobs::panics::catch` added a forbidden edge | `pg_app::catch_panic` re-export, 10 |
| U7 | Phase exits tested a crash child that arrives in phase 5 | Off-crash checks in phase 6; the feature build in phase 1, 17 and 20 |
| U8 | URL item kept the host, but item 2 replaces the whole URL first | A URL is replaced whole, 9.2 |
| U9 | The Qt fingerprint hashed the text | Fingerprint is level and category, 12 |
| U10 | The retry bound of 3 had no stored count | `attempts` in the sidecar, 11.2 |
| U11 | The shutdown flush ran on the UI thread; the 2 s bound had no test | Shutdown messages the forwarder; test in 17, 13 |
| U12 | Extra `tracing_subscriber` use; site counts disagreed; R4 cited the wrong section; listener order unstated | Phase 2 names 50 of 122 sites; R4 cites 11.1; report listener first, 10 |
| U13 | Citations `main.rs:6` (forbid is line 4) and `lib.rs:190` (join is 191) | Corrected, 4 and 10 |
| U14 | The `option_env!` DSN read was not covered by the registry rule | The one read outside `env.rs`, declared in `build.rs`, 6 |
| U15 | Phase 1 tests R1 and R2 needed consent state from phase 3 | Consent is a constructor argument in phase 1, 20 |

**Still open after the reviews.** Symbolication of a real dump and the Qt DLL macros are not settled by review. They need the build checks listed in 19.2.

## 20. Phases

Each phase has exit criteria. A phase does not start until the one before it passes.

- **Phase 0 (done).** Server: team `photo-gallery`, projects `gallery` (id 9) and `gallery-scratch` (id 10), and their DSNs. IP
  scrubbing set (16).
- **Phase 1. Pipeline without network.** The `pg-report` skeleton; the `pg-log` changes (the layer slot, the multi-listener panic
  callback with `PanicReport`); the `pg-jobs` flag change (10); the `deny.toml` wrappers (15), reapplied; the env registry and layer-file
  entries (6); the layer in `pg-log` and `pg-report`'s `ReportSink`, the ring, the dedupe, the redactor and its proptest; and the `sentry`
  feature set (8), checked by `cargo deny`. Consent is a constructor argument in this phase; its file comes in phase 3.
  Tests in this phase: R1 for panic, error and warn records only (Qt messages are phase 4); R2; R3 for event JSON; R4 for the layer and the
  panic path (not the crash child, which is phase 6); R5; and R8's no-client half, including the `report-dev` rule. All run against the fake
  server. R9 is **not** in this phase. *Exit:* those tests pass, and `just check` and `just deny` pass.
- **Phase 2. Call-site audit.** Change the 50 of the 122 `warn!`/`error!` sites that interpolate an `io::Error` or a path (9.3). Add the
  source sweep. *Exit:* the sweep passes.
- **Phase 3. Consent and UI.** The consent file with its reader and atomic writes (7); the startup offer and its `offered` list; the settings
  toggle and test button; Fluent strings. *Exit:* R1 through the real UI path (offscreen), and R10 (missing, corrupt and unreadable consent
  files, including the corrupt-`gallery.json` case). The Off rules are tested here too: the queue is dropped on Off, and no event is sent
  after Off. The child's disable message and the no-dump-after-Off check belong to phase 6.
- **Phase 4. Qt.** The message handler, mapping, reentrancy guard, the release-context rule (12), QML URL reduction, and the fatal-message
  handoff. *Exit:* the Qt test, R1 for Qt messages, and the fatal-message test (a fatal Qt message is sent before the abort; R7's Qt part).
- **Phase 5. Crash mechanism, implemented and checked directly.** There is no separate spike; the owner ruled one out. The Rust
  out-of-process path (11.1) is implemented in `pg-report`. Its first steps are the checks a spike would have made: the crate APIs
  (checked against docs and source, and by the probe), the unsafe call site (`#[expect(unsafe_code)]`), the MSRV, the licences
  (`just deny`), the child's `Command` argv, and the child's exit on parent death (the probe's watchdog). If a check fails, the fallback
  (11.3) replaces this phase's mechanism, and the phase is repeated for it. *Exit:* the child starts, connects and shuts down cleanly in a
  test, and a dump request writes a file. The R8 crash-child half runs here too. The phase also records the mechanism (D3) and the dump
  type (O4) in this document, with the build evidence.
- **Phase 6. Crash path.** Retention; upload at start; the dialog's dump text (9.5); the child's disable message; the handshake's 2-second
  bound (R4). *Exit:* the native-crash test passes against `gallery-scratch` (a forced access violation in a `report-test-crash` build
  writes a dump that is uploaded); the handshake test passes; the Off-during-crash test passes; and R6 passes (25 dumps written, 20 remain,
  newest kept).
- **Phase 7. Build and symbols.** `build.rs` sha, remap flags (Rust and C/C++), the `sentry-upload` recipe, release registration, and the
  R9 test. *Exit:* a release build's event symbolicates against its uploaded PDB on `gallery-scratch`; R9 passes; and the remap check passes:
  no `D:\` build path appears in the release binary's strings.
- **Phase 8. Production.** `PG_SENTRY_DSN` compiled into the release build for `gallery`; the alert rule (16). *Exit:* one real crash from a
  test machine appears in `gallery` production with its release.

## 21. Rollout and rollback

- **Rollout.** Phase 8 is the first build that reports, and it reports only to users who choose On. Before that, releases are built with no
  DSN.
- **Rollback.** A build with no DSN reports nothing (R8). A user who sets the switch to Off stops immediately. A bad redaction found after
  release is fixed in a new build, and the affected events are removed on the server by release.

## 22. Open decisions

Only O4 is open, and it blocks no phase before 5. D3's mechanism is the Rust path, implemented in phase 5, with the fallback (11.3) if its checks fail. RM52 of `ROADMAP.md` holds the decisions of 2026-12-24, and where
this plan's text differs from it, RM52 wins: reports and dumps are always sent, without consent, dialog or setting (D1, O1 and O2 fall away); the `sentry` crate with its `minidump` feature, which starts a second copy of the program, with the app's own
`Transport` that stores each report before it sends it; a module of the app's own, called by Windows' error reporting, for the ends that the crate never hears of; an inbox entry in place of the startup dialog; and dumps also in a
build without a DSN.

| ID | Question | Status and recommendation |
|----|----------|---------------------------|
| O1 | Write dumps while Unset, for an offer on the next start? | **Decided 2026-12-24: yes** (RM52). They stay on the computer until the user says yes, and are deleted after 90 days too. |
| O2 | Keep a pre-start ring of 32? | **Decided 2026-12-24: yes** (RM52). An error takes the place of a warning, the first errors are kept, and the rest are counted. |
| O3 | Test report button? | **Decided 2026-12-24: yes** (RM52). It says whether the server accepted the report, or why not. |
| O4 | Dump type | **Open, phase 5.** Smallest dump that keeps stacks, modules and threads, since the module list is needed for symbolication. Chosen in phase 5 and recorded here; not measured before then. |
| O5 | Transport if the `sentry` crate cannot use native-tls without `reqwest` | **Decided: no `reqwest`.** The app's TLS stack is Schannel. A second stack would add rustls, tokio and a CA bundle. The question is gone with the `sentry` crate (RM52): the app sends with the `ureq` it already has. |
| O6 | Breadcrumb text | **Decided: no breadcrumb text is sent.** A breadcrumb carries its target, level, callsite and allow-listed fields, as an event does. 50 of the 122 `warn!`/`error!` sites interpolate a path-like, file-id or error value (by a name heuristic, `git grep`, 2026-12-04). Redacting the text would leave the residual in place, so the text is dropped. The run file keeps it. |
| O7 | Dependency policy for the new tree: two slash-form licence strings (`plain`, `range-map`) and the crates last released in 2023 or before (15) | **Decided 2026-12-24: accept** (RM52), for the smaller tree with `sentry-types`: about 30 new crates on Windows, six of them that old (`plain`, `hex`, `debugid`, `range-map`, `smart-default`, `scopeguard`). None had an open advisory in the RustSec database of 2026-12-11. They are pinned, `just deny` also runs once a week, and a notice brings the question back to the owner. |

## 23. Glossary

- **Breadcrumb.** A warn record kept with the next event, not sent alone.
- **Dedupe table.** A fixed table of 256 fingerprints per run; a repeat becomes a count.
- **Minidump.** The process's state at a crash, written by a separate process here.
- **Pre-start ring.** A fixed-size buffer of allow-listed records held until the report layer starts.
- **Redactor.** The function in section 9 that removes paths, URLs and names from any string before it leaves.
- **Stdin watchdog.** The child's thread that reads its stdin to EOF and then stops the crash server, so the child ends with its parent.
