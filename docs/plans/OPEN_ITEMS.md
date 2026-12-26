# Open items

Small work that belongs to no stage of the [ROADMAP](../ROADMAP.md) and to no plan. An item leaves this file when it is done or refused.

## Needs code or a decision

**The window**

- **Size and position** are not kept between starts. To decide: what happens when the saved place is off the screen after a monitor was changed, and whether the state is one for each set of monitors. They are the window's own
  settings (roadmap stage 5).
- **A menu in the grid.** A verdict and a fix mark can be set with the mouse only in the viewer's rating bar (`RatingBar.qml`). To decide: whether the grid gets a menu on right click, and what is in it.
- **The status line** says nothing, or still "Scanning", while a scan is being paired, while a pass looks for its work, and while the thumbnail cache forgets replaced files. The run log records each of these stretches (`rebind.*`,
  `pending.*`), so a status row can follow them.
- **Choices about verdicts that the owner never confirmed.** Up and Down in the viewer, and a swipe, pick and reject, so one slip can reject a photo (Left, then the button's clear, takes it back). Left and Right walk through photos that were rejected
  while the viewer is open. The list is read again when the viewer closes after a rejection. "Cut borders" leaves out rejected photos. No key clears a verdict. A photo with two names counts twice in "rejected hidden".
- **Buttons:** Remove and "Discard removal" in the library panel are not red, unlike other actions that take something away. `flat: true` stands at eleven `KeyButton`s, which ignore it, and is removed.
- **Separators and signs.** `" · "` stands in `Hud.qml`, `TopBar.qml` and `SaveViewDialog.qml`, ▴/▾ in `FilterPanel.qml`, ⚠️ in `StatusBar.qml`, × in `ResultTile.qml`. To decide: whether they move into the texts, so that a language can change
  them.
- **`inbox.svg`** (`crates/desktop-shared/resources/icons/`) is used nowhere, since the button keeps its emoji bell. It is removed.
- **`showAsked`** in `GalleryPage.qml` is a function with a signal's name. It is renamed.
- **Comments** in `Viewer.qml` and `ImageLayers.qml` still say Lanczos. The resize is Magic Kernel Sharp.
- **Screen reader in the inbox.** `InboxPanel.qml` keeps the view's current row at -1, because the list applies changes late and a key press in between would act on the wrong entry. Each row says that it is selected. To decide, with a
  screen reader: whether that is enough.
- **The folder dialog's first folder.** A start folder that Windows' dialog refuses, such as one from the environment in another form, must leave the dialog without a start folder, not with an error (`crates/platform/src/picker.rs`). A path by volume
  (`\\?\Volume{GUID}\…`) is refused with its reason. Today the app turns one into a relative path. Three pieces of code decide what a full path is (`dirs.rs`, `native.rs`, `picker.rs`), and one is enough.
- **The words for a drive that is away** and for writes are partly in the code and not in `text.ftl`, so they can't be translated.
- **Large animations.** One whose frames take more than 128 MiB is decoded again in each loop (`FRAME_BUDGET` in `crates/render/src/player.rs`). To decide: whether that stays, since it is a limit for one animation and no memory cap of the app.

**Reverse image search**

- **How many similar pictures.** The search reads 5 pages of up to 55 pictures (`DEFAULT_MAX_SIMILAR_PAGES` in `crates/yandex/src/client.rs`). Yandex gives 27 pages, 1,423 different pictures for the one photo tried. To decide: a setting in pages or
  pictures, its default and its place.
- **The pause of up to 1.5 s** between requests can't be stopped, so a closed search goes on for that long (`pace` in the same file).

- **One failed download** of a result, such as a connection that broke, takes the picture out of the search for good (`crates/app/src/yandex/images.rs`; SEC-060). Failures that can pass are tried again a few times.
- **The check for a captcha** looks for a word anywhere in an answer, so a good page that mentions it counts as one (`is_captcha_page` in `crates/yandex/src/parse.rs`; SEC-051, 071). It is asked only where the request failed, or by the captcha page's own form.
- **Saving a result** makes an empty file under the final name first, which a crash leaves there (`crates/app/src/yandex/save.rs`; SEC-062, 063). It gets RM22's way of saving. An address with `%+1` in it is decoded wrongly (`parse.rs`; SEC-054).
- **The recorded sessions** used by tests (`crates/app/src/yandex/replay.rs`): a file that can't be read ends the results without an error (SEC-068), and an empty `--yandex-fixture=` reads from the working folder (SEC-070).

**Drives and the thumbnail cache**

- **On Linux** a drive that is mounted but missing under `/sys` counts as unplugged and not as unknown, so its folder isn't scanned (`crates/platform/src/drive.rs`; SEC-131). One drive can get two identities, by which of three sources answers, and its photos then get second entries without
  their ratings (`crates/platform/src/dir.rs`; SEC-132). **This one can lose ratings, so it comes first.** A link on a drive without a UUID can get the identity of the drive it leads to (SEC-004).
- **A cache made anew** after a crash gets the default limit and not the user's (SEC-023). Its daily check doesn't run while the time of the last one lies in the future, as after a wrong clock (SEC-025). Damaged copies (`.bad`), of up to the cache's whole size, are never deleted (SEC-027). All in
  `crates/thumbcache/src`.

**Options and screenshots,** used by tests only (`crates/desktop-shared/src/command_line.rs`, `screenshot.rs`, `controller.rs`)

- An option whose name is no valid text is ignored without an error (SEC-038). An empty `--screenshot=` writes into the working folder (SEC-118).
- A picture is written in place, over any file there (SEC-036, 115), an older one stays when no new one was made (SEC-116), and a failed save ends with 0 (SEC-117). A record whose write failed goes on after half a line (SEC-119).

**Code**

- **A handler that held the window for 823 ms** during the import of 2026-12-09, on `Library`. What it was isn't known. The log now names the call (`ui.dispatch_slow`), so the next one of that length answers it.
- **A window that never stops drawing.** With a photo selected two million rows down, something draws all the time, though nothing loads. With photo 200 selected it stops. The cause hasn't been looked for. The paged grid may end it, so it is tried again there first.
- **Two meanings of "pairing".** The one that recognises known photos after a scan is called `Pairing`, `PairingFailed` and `ScanStats::pairing` (`crates/catalog/src/pair.rs`), like the search for duplicates. It becomes `Rebind`, as in the logs. It is
  best done with stage 1's work on RM19.
- **One type for stopping.** `Catalog::cancel_when` takes a bare `Arc<AtomicBool>`, and so does the readers' pool. A `Cancel` type replaces it, best with stage 2's writer.
- **In the wrong crate:** `reencoded` in `pg-edit` belongs to `pg-codec`, and `extended_packets` in `pg-metadata` to `pg-container`.
- **Visible fields.** `HeldLease` and `MetaScratch` have `pub(crate)` fields. To decide for each: plain data with public fields, or private ones with functions.
- **`debug_assert`** that the list of open panels is never longer than the kinds of panels, as the design says (`crates/client/src/controller/panels.rs`).
- **Buffers cleared for nothing.** PNG, WebP and GIF pictures with transparency are decoded into zeroed memory (`crates/codec/src/codecs/convert.rs`). It can go where a decoder is shown to write every byte.
- **The edge reads of the border detector** go down columns of the full picture, one cache line for each pixel. Copying the strip once would avoid it. Its share is a guess of a few ms; it is measured first.
- **Smaller rows in the catalog,** weighed after the passes have run over E: and the sizes are measured again. A link's size and dates left empty where they equal the file's would save about 2 GB, and the triggers would read both. Placeholders without their own copy of size and dates would save about 1.3 GB, against the rule that every derived value says what it was
  made from.
- **The scan's look at earlier states** (`prior_states`) asks for each file by itself. Asking for a batch at once was planned and never measured, and neither was another memory allocator (mimalloc). Each is measured on the scan's bench, then built or refused.
- **Import first what is on the screen.** The import goes by the order of the drive's table. A new photo in the open folder could go before it, so that its shape is known at once. The list of open work (RM33) has room for an urgency.
- **Smaller reads in the import.** A video is opened with a buffer of 256 KB where its details need 64 to 140 KB (`IO_BUFFER` in `crates/video/src/ffi/io.rs`), and WebP and BMP files are read whole. Each saves under a second on an SSD for 190,000 files, so it is measured on a hard disk first.
- **`gather_check`** (`crates/import/examples`) stops at the first file that can't be read, where it should count it as a difference.
- **Qt reads the names of all fonts** at the first use of one (`populateFontDatabase`), 31% of the instructions while the window loads. Whether that can be put off is not known. It is apart from `FONT_FALLBACK_PLAN`.
- **Names and numbers around a picture's size:** 14 builders of test pictures take plain numbers (`pg_codec::fixtures`), and `store_borders` and the swap of sides at a turn stay plain SQL. To decide: how a photo looks in the grid whose size isn't known, and whether one that failed looks different from one that waits.
- **`scan.flush_staged`** is missing from the names in `docs/reference/LOGGING.md`.
- **Three run stages for the profiler:** a scan and a thumbnail pass mark no start and end (`crates/trace`), so SDE and Pin can't stop at them.
- **The program that reads the GPU settings** in C++ (`env_flag` in `crates/desktop-media/cpp/gpu_device.cpp`) is checked only for its spelling, not by a run.

**Tests**

- A photo turned while it is imported, with the turn written into the file. Today's test covers only the catalog.
- A folder is walked again after a lost lease through the lane's own wait of 5 s. Today's test puts the folder back itself.
- Two lanes: they work at the same time, they give the same catalog as one lane, a turned file wakes only its own, and after a stop the thumbnails go on only where they were unfinished.
- **Two tests that fail now and then:** `a_file_that_doesnt_decode_is_recorded_and_one_unread_is_not` (thumbnails; the failed file is sometimes listed again) and `the_close_gives_up_after_its_deadline` (inbox; it measures a window of 3 s).
- Whether the job says that it is quiet while a lane waits after a failed round, though work is left (`quiescent` in `crates/library/src/runner.rs`).
- **A drive that comes or goes:** the lists and the message of "Reveal" get new words, a change that alters nothing emits no `dataChanged`, the drives are read again when the window is activated, nothing of it runs on the window's thread, and a change between the
  start and the first round is seen. The parts are tested, their wiring is not.
- **Verdicts:** the viewer reads the list again once after a rejection, also when Escape comes before the write has run, which can miss it today; the photo last seen stays selected; the popup and the info line show a verdict and a fix mark; a stored session with an
  unknown verdict falls back.
- The selection in the inbox and in the log stays on its entry when the list changes or is shortened (`notices.rs`, `log_model.rs`).
- On Linux: the stack sampler (`a_linux_sample_climbs_a_whole_chain_of_calls`), and two drives that are clones and share a UUID.
- `GridCellFade::test_qt_still_keeps_an_opacity_near_1` fails at a scale of 2.
- The labels of "All folders" and the row of the drives' own files in `tst_folder_tree.qml`.
- The query plan with hidden rows, on a small catalog and without `ANALYZE`, which the app never runs.
- The time limits of a download in the reverse image search, against a local server.
- ExifTool whose pipe breaks.
- The Yandex panel in the reference screenshots.
- `crates/library/tests/video.rs` tests the decoder and belongs to `crates/video`. `crates/dbfile/tests/live.rs` and `crates/video/src/lib.rs` have small helpers of their own for a scratch folder, and `video.rs` its own search for FFmpeg; both belong to `pg-testkit`.

**Tools**

- **To decide:** `typos` and `cargo-hack` in `just lint`, or by hand; how often `cargo miri` runs on the crates with `unsafe` code; whether `just perf` gets a limit in callgrind itself, or its budgets are enough.
- **`cargo msrv verify`** has not confirmed the `rust-version` in `Cargo.toml`.
- **Versions of the apt packages** in `docker/` and in `tools/profiling/ci_setup.py` are not pinned. A snapshot date would do it.
- **Two recipes in `docs/reference/PROFILING.md`** (heap profile, pairing) start `gallery.exe` with `import` or `pair`, which it no longer knows. The heap profiler is built into `gallery.exe` only, so either `pg-driver` gets it too or the recipes
  go through the window.
- **`docker/check.py`** names a function `missing_tool` in its description that does not exist.
- **Two texts for one error:** `eval/jpeg-decoders/timing.py` and `nvjpeg_dll.py` word a CUDA error differently.
- **CI's step "Restored target"** (`.github/workflows/ci.yml`, RV-0019) asks why a restored build folder is empty. The next run answers it, and then the step goes.
- **`docs/probes/win_probe.ps1`** empties any folder it is given as `-Dir` (SEC-164). It gets a marker file, as `tools/profiling/pairing/probe.py` has, or is deleted. **First of these.**
- **The setup and build scripts** (`tools/setup_ffmpeg.py`, `install_exiftool.py`, `build_static_ffmpeg.py`, `build_static_qt.py`, `build_jpeg_turbo.py`):
  - the old build is deleted before the new one is in place or has been checked, so a failure leaves none, half of one, or an unchecked one (SEC-141, 145, 147, 148, 154, 155). The new one is made beside it, checked, and swapped in;
  - manifests are written in place (SEC-156), and two runs at once share folders (SEC-151, 161);
  - `install_exiftool.py` deletes any `lib` under the folder it is given (SEC-146) and reads its download whole, with no limit of time (SEC-144);
  - a path with special characters reaches `cmd.exe` or `sh` (SEC-160), also from the `Justfile`, which doesn't quote Qt's folder (SEC-143). An archive whose names hold a backslash fails on Linux after the old build is gone (SEC-150). Another installed version of an MSYS2 package only warns (SEC-158).
- **`crates/video/build.rs`:** a relative `FFMPEG_DIR` is stored as it is (SEC-136), and so is the build computer's own folder (SEC-138). FFmpeg's version isn't compared with the one Qt expects (SEC-139). DLLs are copied over the old ones in place (SEC-140). At a start each DLL is taken from the first
  folder that has it, so they can come from two builds (`crates/video/src/ffi/load.rs`; SEC-135).
- **The pairing probe** (`tools/profiling/pairing/probe.py`): the number of photos marked isn't compared with the number asked for (SEC-166); a run that is killed leaves the processor's boost off (SEC-170); the catalog is copied without its log (SEC-171); and two runs use the same folder (SEC-172).
- **The test programs in `eval/`** write their results without checking that it worked: `png-decoders` (SEC-183), `jpeg-decoders` (SEC-184), `jpeg-encoder` (SEC-185), and the call graph tool (SEC-186). `bench_thumbs.py` writes only at the end (SEC-179). `evaluate.py` and `bench_hdd.py` write in place. Two pictures with one
  name overwrite each other's result, and sizes are taken from the file's header (`png-decoders`; SEC-180, 187). A probe of the pairs leaves its copy of a catalog behind when it fails (`crates/catalog/examples/pairs_write_probe.rs`; SEC-189).
- **The paper behind the resize.** `crates/codec/src/kernel.rs` cites Costella 2021 (equations 27 and 33 to 35) for its numbers. An excerpt goes to `docs/research/papers/`, and the numbers are checked against it.

## Needs a run

**Speed**

- **The baseline** (`docs/perf/baseline.json`) is older than the present schema and passes. First the bench catalogs are made again (`tools/profiling/bench_data.py`, `--replace`), then `just perf` and `just perf --budgets` run. In the last run
  `tree.all` was 15% lower without a known reason. A miss is looked into, not baselined away. The bench catalog has no verdicts, so the cost of hiding rejected photos isn't measured either.
- **What no bench covers:** the thumbnail pass and the import as the app runs them, the resize as it is now, a PNG, a WebP, a JPEG of 12 megapixels and one decoded at a reduced scale.
- **`box_columns`** in PDQ: its share of `analyze` after the change to columns. `NIGHTLY_AND_BUILD_FLAGS_PLAN` waits for it.
- **Two drives at once,** E: and D: against one after the other: both disks busy, thumbnails for D: while E: imports, the memory of two lanes, and the time against one lane.
- **The number of files read at once.** The tuner's limits are provisional (`TunerConfig` in `crates/jobs/src/tuner.rs`). An SSD starts at 4 where 8 was best, and hard disks were not measured.
- **The start:** what a kept result of the GPU check saves, and why Qt makes a Direct3D 9 object with the window (0.55 billion instructions). The time to the first frame on a quiet computer, and on the user's catalog the time of the tree, of the list's total and
  hidden count, and of the count of the lanes' totals.
- **Where the large tests run,** with catalogs of 10 and 100 million made-up photos: a computer of its own for CI, or a local disk. The room is checked first.
- **The scan's wall time** with `tools/profiling/scan_timing.py`, on Windows and Linux, and whether SDE gives the same counts twice.
- **Memory:** the buffers that `fast_image_resize` keeps after a very large picture; thumbnails made on demand and the viewer's reads, which no profile covers.
- **Video:** the time to seek with several threads, and whether skipping filters before the wanted frame is worth it. Many workers may start too many threads.
- **`mmap` for reading the thumbnail cache** on Windows, while `incremental_vacuum` shortens the file.
- **Reading cold originals** and scrolling on a real display. No run has timed either.

**Other**

- **Yandex, live:** whether its page shows all 18 other sizes of a photo or about 5; and the browser name the app sends (Chrome 108) before it is changed.
- **On the computer with the GPU:** `test_encoder.exe`, the memory counts of the PNG decoders, `colour_check`, the JPEG decoders at the fork's present commit (`docs/reference/JPEG_DECODERS.md` has the figures of an older one), and the callgrind benches
  of `eval/jpeg-decoders`.
- **CI on `main`** after the next push: that no test was skipped on Windows or in the container, and that `eval/jpeg-decoders` builds.
- **The reference screenshots** against the present window. `tools/compare_shots.py` refuses a reference made with other fixtures; then they are recorded anew. The preparing screen and the failed opening have no reference yet (`--opening=preparing`, `--opening=failed`).
- **On Linux:** the parts of the start that differ (the question to PipeWire in a child process, `qt_env.rs`), and the tests of the layer that reads ahead and of the shared state (`crates/sqlite`), with the Linux checks.

## Needs a person

- **The inbox** with the keyboard alone, and how soon a failed file's link appears while a pass runs (about 2 s).
- **The bell** in the dark theme and in the height of the status bar.
- **The row of the drives' own files** in the folder tree: its count, its click, and the label at the top.
- **Verdicts on the screen:** the ★ and the signs in the grid, the rating bar in a narrow window, the length of the hint line, and the letter keys on another keyboard layout.
- **The start in a real window:** the preparing screen, a failed opening with "Try again", closing while it opens, a second start that brings the first window to the front, a start with a drive that sleeps, and one with a graphics driver that hangs.
- **`gallery.exe --screenshot --wait=1`** ends with 0, and with 1 where no window can open.
- **In the running app:** a folder added during a round is scanned; quitting during a long video hash is quick; quitting during a removal finishes it at the next start; photos turned during a rescan don't stop it.
- **The mark of a drive that is away,** in the grid at two sizes and in the viewer, while a virtual disk is attached and detached. It needs a window: without one Windows reports no drives. The app refuses a library folder on a virtual disk, so a real drive serves
  for the grid.
- **Folders without a lane:** their rows and words on the screen (`msg-unlaned-*` in `crates/wording/locales/en/text.ftl`), such as "Waiting for its drive to answer (42 s)".
- **With a disk that has no serial number:** whether the identity of its partition table is read (D-L29 of [LANES](../reference/LANES.md)), and is the same after it was unplugged.
- **With a mapped network share:** that it is refused.
- **With Windows' "Controlled folder access" on:** that photos are still read.
- **Sharpening.** The resize sharpens a little. A sample of the library's pictures, with and without it, at the sizes in use, tells whether that stays.
