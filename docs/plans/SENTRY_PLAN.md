# Error reports: errors, panics and crashes of the app

> Record: content as of commit `26a39a84`, 2026-12-25.

The app's programs send their errors, panics and crash dumps to the owner's Sentry server. RM52 of the [roadmap](../ROADMAP.md) has the decisions: always, without a question or a setting; stored on disk before it is sent; dumps by the `sentry` crate's second copy of the program, and by a module of the app's own for the ends that this never hears of. This plan has what is built, in which order, and the rule of what may leave the computer. The phase numbers are cited there.

## Status

| Phase | What | When | State |
|---|---|---|---|
| 0 | The server: a team, the projects `gallery` and `gallery-scratch` | | Done. It drops IP addresses, takes dumps up to 100 MB at least, and reads them |
| 1 | The pipeline, tried against a stand-in for the server | Alongside | Not begun |
| 2 | The messages in the code are gone through | Alongside | Not begun |
| 4 | Qt's messages | Alongside | Not begun |
| 7 | Which build it was, and names for its addresses | Alongside; a real dump in stage 5 | Not begun |
| 5, 6 | Crashes | Stage 5 | Not begun. Tried with nine kinds of crash |
| 8 | The address in the release build | Stage 5 | Not begun |

Phases 1, 2, 4 and 7 are built before stage 5 begins.

**To settle in phase 5:** what a dump must hold at least, so that the server can name the functions: the stacks, the list of modules and the list of threads.

## What may leave the computer

This is what the design depends on most. Everything that isn't allowed is dropped, not cleaned.

- **An error** goes with its place in the code (`target`, line, level) and the fields below, and never with its text. The text stays in the run's log on the computer.
- **A warning** goes only as a note with the next error, in the same form. At most 50.
- **A panic** goes with its place, its kind, and its text only if that is a fixed one from the code (`&'static str`). One that was put together while running is dropped.
- **Qt's messages** go with their category, and with their place in the code if Qt gives one.
- **Fields:** `kind`, `class`, `phase`, `stage`, `pass`, `outcome`, `code`, `attempt`, `count`, `duration_ms`, `status`, `reason`, `part`, and only if the value is a number, true or false, or one of the names in the app's own list.
- **About the run:** version and commit, Windows' version, the language. No number for the computer or the user.
- **Only the app's own records:** the target begins with `pg_`. What a library logs is dropped, and so is everything of the reverse image search and of the image provider.
- **Dumps** can't be cleaned. RM52 says what they can hold.

**A second net** goes over every text that is sent, also those that the library adds:

- A piece without spaces that holds `\` or `/`, or begins with a drive letter, `\\` or `file:`, is replaced to the end of the text, to a quotation mark, `<`, `>`, `|`, a new line or two spaces. It becomes `<path>`, with its ending only if that is one of a fixed list. A single quotation mark ends nothing, since folders are called `O'Brien`.
- A name with one of the listed endings, anywhere, becomes `<file>.jpg`.
- The Windows user's name becomes `<user>`.
- The library's own name of the computer, paths of source files in the stack, and modules outside the program's folder are removed.
- The net leaves the first word of a file name with spaces. That is accepted, since such a text can only be a fixed one from the code.

## Phase 1. The pipeline

- **`crates/report`** (`pg-report`) holds the filter, the store on disk and the sending. `pg-log` doesn't depend on it.
- **`pg-log`** keeps the one subscriber. It gets a layer that passes warnings and errors, filtered by its own level, to a trait which `pg-report` implements. Today it takes one extra layer (`install_with_stderr`); it then takes several.
- **Panics.** `on_panic` takes one listener and gives it two texts. It then takes several, the report's first since the message box waits for the user, and gives the place, the text and whether that was fixed. Whether a panic was caught is kept twice today (`crates/jobs/src/panics.rs`, and `RECOVERING` in `crates/desktop-core/src/panic_log.rs`); the first stays.
- **Threads.** The thread that logs only filters and hands over, without waiting. A thread of its own does the rest. Panics have a small queue for themselves, so that a storm of warnings can't push them out.
- **The end of a program** waits at most 1 s after a panic that nobody catches, and at most 2 s at the close. The window's thread waits for nothing else.
- **Before the start** has read its settings, up to 32 records wait. An error takes the place of a warning, the first errors are kept, the rest are counted.
- **Many alike.** The same place in the code is sent once in a run, and the repeats are counted in one report at its end. The table has 256 places; what comes after it is full is only counted.
- **Sending** by the `ureq` with Windows' own encryption that the app has, in place of the library's (RM52). `deny.toml` then allows `ureq` in this crate too. The `sentry` crate is taken with its default features off.
- **The address** is built in from `PG_SENTRY_DSN` (`.env`). A build without one sends nothing. Only a build with the feature `report-dev` also reads it while running, for `gallery-scratch`. The new variable is registered in `crates/env`, with a line in `.env.example`.

**Tests,** against a stand-in on this computer:

- 100 equal errors give one report and one count of 99; 300 different places fill the table, and the rest is counted;
- made-up paths, network paths, web addresses, names of files and users in every place that can hold a text: no byte of them is in what is sent;
- a sending that hangs delays no thread that logs, and the two limits of time hold;
- the run's log is the same with and without reports;
- a record of each target of the image search is dropped;
- a build without an address opens no connection.

## Phase 2. The messages in the code

The messages of warnings and errors in `crates` (about 200) are gone through. One that puts a path or an error of the system into its text gets a field with the error's kind besides, so that the report says something too. The text in the log stays.

A check under `tools` then fails for a new `warn!`, `error!`, `panic!` or `expect` whose arguments are named like a path or a file, unless a marked line says why. It finds what is obvious and proves nothing.

## Phase 4. Qt's messages

- A handler (`qInstallMessageHandler`) is set before the window's code loads. It passes on to the one before it, so nothing changes in what is printed.
- Warnings become warnings, critical and fatal messages errors, under the target `pg_desktop::qt`. An uncaught error in QML is a warning of Qt's with a place.
- A message that the handling itself causes only goes to the earlier handler. The handler calls no Qt function, and no panic may leave it.
- After a fatal message Qt ends the program, so the handler waits up to 1 s for the report.
- In a release build the app's C++ messages have no file and line, since `QT_NO_DEBUG` is set. Whether Qt's own have, is looked up. Without a place, the category stands for it.

**Tests:** a QML warning without a window, in the log and at the stand-in; a fatal message is sent before the end.

## Phase 7. Which build it was

- **The release's name** is `gallery@<version>+<commit>`, with a mark if the tree was changed. A build script finds it out.
- **No folder of this computer** stands in the program or its debug file: `--remap-path-prefix` for Rust, `/d1trimfile` for C and C++. A `RUSTFLAGS` set in the `Justfile` replaces the one in `.cargo/config.toml`, so the recipe carries both and fails if it can't.
- **A recipe of its own** sends `gallery.pdb` and the other programs' to the server after a release, with a fixed version of `sentry-cli` and a key that may only do that. It also tells the server the release and its commit.
- **Checks:** the names in a real dump are found with the debug file that was sent; no build folder is among the texts of the release program. If Qt's own functions stay without names in the static build, that is accepted.

## Phases 5, 6 and 8. Crashes, and the start

With stage 5, by RM52, for each program:

- the library's second copy of the program, which must start before anything else in `main`, without log, sound or window;
- the app's module for hard ends, its registry entry and its removal;
- the store with its limits, the sending at the next start, and the matching of two dumps of one crash;
- the inbox entry, and "Send a test report".

**Tests:** RM52's points in the roadmap's stage 5. A crash is forced by a feature for tests that no release recipe turns on.

**The start:** the address is compiled into the release build; the server sends one mail for each new problem; one real crash from a test computer arrives with its release. A mistake in the filter that is found later is fixed in a new build, and the reports of that release are deleted on the server.

## Libraries

About 30 new ones on Windows, six of them last released in 2023 or before (`plain`, `hex`, `debugid`, `range-map`, `smart-default`, `scopeguard`). None had an open warning on 2026-12-11. `cargo deny` accepted licences, sources and bans in a trial. `sentry` 0.49 needs Rust 1.89, as this repository does.
