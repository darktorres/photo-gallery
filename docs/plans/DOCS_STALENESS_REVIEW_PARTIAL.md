<!-- markdownlint-disable MD038 -->

# docs-staleness-review wf_047952dc-15d (killed) — recovered results

> Record: content as of commit `45f3beba`, 2026-12-18.

Source: subagents/workflows/wf_047952dc-15d/journal.jsonl (40 completed agents). Run aborted after 134 agents; cross-doc phase never ran.

## TEST_SET.md 1-51

agent ac50cfabf623713c7

**Summary:** The file is mostly current: the paths, the make_subset/viewer behaviour, the label counts (which add up to about 9.3k) and the venv's torch 2.15 + CUDA 13.4 (pyproject cu134) all check out. The stale or conflicting parts are the "full set, not run yet" status, the drive size (22 TB against a 24 TB drive), the image-format and video counts that differ from the 2026-11-17 snapshot in IMPORT_READS_PLAN, and the "(bug)" heading on a fix that has landed. (2026-12-18: the two owner items, lines 39 and 45, were applied; the summary items above were not validated and remain open.)

- evidence: eval/viewer.py:381-391: class Server sets allow_reuse_address = False and SO_EXCLUSIVEADDRUSE in server_bind. eval/viewer.py:396-407: --port defaults to 8765 and the viewer tries the next 20 ports on OSError.

## README.md 1-77

agent a478886ca33fd677f

**Summary:** docker/README.md is mostly current, but parts of tools/linux.py have moved on. The checks now run with seccomp unconfined, the HEAD export is a shallow clone rather than a `git archive`, and the image is rebuilt on every command. The doc also misses the Node pins, the test volumes (pg-test-volume and pg-ram-volume), PG_LINUX_CACHE and the linux-driver OUT mount, and it wrongly says the repository's `target` folder is not touched.

**Owner decisions:** line 19 applied 2026-12-18 (WSL reason dropped). Still pending, as code changes needing approval: the same phrase at `Justfile:279` and `tools/linux.py:15` and `:480`.

## MODELS.md 1-318

agent adb08139524f4cee3

**Summary:** The figures are internally consistent: every GPU-hours value matches its img/s, and the referenced code (accel.SSCDExport, CALIB_IMAGES = 512, models.SSCD and GeM, the evaluate.py outputs, compute_dihedral) is still there. A few pieces are stale. There is a dangling "Bugs found" reference, the transformers version is out of date, and the cosine column contradicts its own header. The second-model "Suggested B/16 in the first pass" framing has been superseded by PLAN §9 decisions 2 and 6. There are also small arithmetic and ordering errors.

**Owner decisions:** all three applied 2026-12-18 (lines 26, 259 and 3). The summary items above were not validated and remain open.

## VERIFIER.md 1-497

agent ae998f97dd026c634

**Summary:** Most of the record is still accurate: the code constants, flags and defaults it cites (MIN_WORK_SIDE 512, CANVAS_SIDE 512, REVERSE_COLOR_GAIN 2, MIRROR_SKIP_INLIERS 200, --max-noise 0.06, --strong-inliers 0, --workers 8, --loaders 4, --disk-runtime trt, --rotations, shortcut 22/0.95, the 0.0005 speck floor) match the tree, and the commits it cites exist. The problems are cross-references and locations: two "at the end of this file" pointers, a missing "Pending" section, "synthetic retrieval test below", the option defaults and the LANCZOS resize now living in verify_common.py, the dangling U-028 ID, the untracked profile_verify, an ambiguous "HEAD", the "newest first" ordering claim, a stale rotations status, and one inconsistent SIFT baseline count.

**Owner decisions:** the L494 finding and both owner items were applied 2026-12-18 (TensorRT DISK baseline of 7 recorded; overlap noted as not recorded; the old folder spelling noted at the top of the file). Nothing left in this section except the summary.

## 1bb039084.md 1-393

agent a1ee1d9f038c35056

**Summary:** Moderately stale. As a record of the 1bb0390 profile it still holds, but many current-code pointers were already stale at its 3ee33730 header or became stale after it. pending_in and its ATTACH were deleted, the job round moved to lane.rs, ThumbHash and PDQ left Analyzer::analyze, the vendored fast_image_resize path is gone, matches_reference_crate was renamed, the 81-folder comment was fixed, and facets became one statement. Two of the five candidate changes no longer apply.

**Owner decisions:** applied 2026-12-18 (lines 300, 27 and 185). The border-guard figure is marked for a re-measure at HEAD, which has not been run.

## BACKGROUND_JOB_AUDIT_FIXES.md 1-201

agent aff40856ea387a888

**Summary:** The open items are still mostly open in the code: crop's index lookups and Class::Other, D8, the driver's discarded sweep outcome, the typed-error test, and the partial-pairing, malformed-row and two-halves tests. But almost every line cite has drifted and several test paths have moved. Some claims are now wrong: the cache-store test does assert RoundFailed is absent, the 15 s drive probe and the single removals job are gone, a placeholders pass test and a merge differential test exist, and the Schema section's claim that leases, roots and scans are unchanged is false.

**Owner decisions:** closed 2026-12-18 without a doc edit. Commit `384640ff` rewrote this doc to Open, Limits and Decisions, and the passages these five items cite are gone. The code answers are recorded in the validation: `merge_oracle` at `thumbs/src/pending.rs:1195` and its test at `:1231`; the route_scans harness at `coordinator.rs:3178` and the test at `:3402`; the D8 split in `d15f5da3`; the timer list is superseded by the code's constants. The goal 6 wording is also gone.

## CODEBASE_REVIEW_VALIDATION.md 1-28

agent ac7d1049153c7b836

**Summary:** I read all 28 lines. The page is moderately stale. RV-0529 is the worst row: the 2026-12-03 files/links split renamed and moved its triggers, and the code now prunes `files_log`, which contradicts the "never pruned" decision. The Record header no longer matches the content, which was edited in five later commits. Several Evidence and Reason cells read as current but describe code from before the fixes. The other rows' Still-to-do items (baseline re-records, eval rerun, web routes) are still undone in the tree.

- L25 [stale-commit-or-date] The commits that wrote the 2026-11-29 dates on this page (e8b2db6e at 2026-11-28 19:10 -0300, and 8054bcc3 at 2026-11-28 19:31 -0300) both carry a 2026-11-28 date. So "Decided 2026-11-29" here, and "Checked 2026-11-29" in RV-0532, postdate the commits that recorded them.
  - quote: `Decided 2026-11-29`
  - evidence: `git log -S "2026-11-29" -- docs/plans/CODEBASE_REVIEW_VALIDATION.md` gives 8054bcc3 and e8b2db6e. `git log --format='%h %ad'` for both shows 2026-11-28 19:10 and 19:31 -0300 (22:10 and 22:31 UTC).

**Owner decisions:**

- {"line":25,"question":"Now that `files_log` is pruned (LOG_KEEP / LOG_PRUNED_TO, `log_horizon`), does the 'never pruned' decision in WEB_CLIENT_TECH_DECISIONS.md:121, and the open device-retention question it raises, get retired?","context":"WEB_CLIENT_TECH_DECISIONS.md:121 still says \"`files_log`, which is never pruned (decided 2026-11-29; the device-retention question it raises is open)\". The code (lifecycle.rs:546-559) and BOUNDED_MEMORY_PLAN 3.7 (Built) prune the log. Whether RV-0529's Needs should record the new rule, or the pruning reverses a decision the owner still holds, is the owner's call."}
- {"line":23,"question":"Has a CI run since 2026-11-28 answered the restored-target question for RV-0019, and if so, can the probe step and this row be closed?","context":"The row says \"the next CI run shows which\". ci.yml has changed since then (601fbbf4, 1aa9ab10, 1b1c59bf, bc398c77, b49d37ba), so CI has run, but the step comment at ci.yml:168-173 still cites only run 46033174556 (2026-11-27). The end condition is non-zero counts with the Tests step no longer compiling dev-dependencies. That can only be checked in the CI logs, which this read-only review could not read. Since 1aa9ab10 split the desktop app into area crates, the probe's `pg_desktop` rlib name may also no longer match a crate."}

## BOUNDED_MEMORY_PLAN.md 1182-1759

agent a124242b974f3a58f

**Summary:** Lines 1182-1759 are mostly out of date where they describe the code as it is "today". Much of 3.1 (frames, pooled offers, in-listing stops, the relist argument), and parts of 3.2, 3.3, 3.4, 4.3, 4.4, 4.6 and 6.5, are built, but the doc still calls the old behaviour current. Many code references have also drifted: renamed files and functions (desktop/src/library.rs, file_by_path, folders.match_key, child_job), names that never existed (visit_folder, walk_key), out-of-date removal.rs/baseline.sql line numbers, and a 3.8 allowlist regex and D10 wording that the links-missing rule has replaced. The forward-looking 3.9 and Phase 5 design text mostly checks out.

**Owner decisions:** applied 2026-12-18 to the doc: removal_files_of accepted as built (1334); the durability of the seen sets is cited to §3.9 (1384); the drain stop's gap is recorded in row 3.5.2 (1356). Held for your approval as code changes: deleting `scan/src/order.rs` (1257; the doc already keeps folder_key, file_key and SortedSink open until 1380 is settled), and wiring the quit stop into `drain_pair_outbox`.

## CLIPPY_LEDGER.md 1-379

agent a2c93a259fb3baa90

**Summary:** The phase tables are still accurate: no Phase 5-14 lint has been enabled, and the decided and not-started statuses match Cargo.toml. The Current configuration and Phase 7 sections are stale. They show the old lint.py steps, the clippy.toml bans without its disallowed-methods list, a vendor/ directory that no longer holds crates, and unsafe-crate counts from before the desktop split and pg-sqlite. Phase 13's model clippy.toml plan now contradicts the tree, and a few internal counts and cross-references are wrong.

**Owner decisions:** L306 applied 2026-12-18: the Phase 13 row is superseded by the root `clippy.toml`, and the `std::fs` ban is dropped. L202 stays open (the layout is the owner's choice). 2026-12-18 premise correction: the row at `:203` describes `self_named_module_files`; "foo/mod.rs to foo.rs" describes `mod_module_files`, so adopting `foo.rs` means tracking that lint.

## CATALOG_SIZE_PLAN.md 1-524

agent af2987449671470d4

**Summary:** The doc is heavily stale. Its Status (2026-11-26) and the 2026-11-25 re-base predate the links split (ae11be8c), the frozen baseline with migrations (schema v4), the phased rebuild, the paged Upgrade Keys step, content_gen, and the deletion of `pending_for`. Many names it gives as current (`files_mn`, `files_fm`, `file_by_path`, `core::register`, `copy_tables`, `folders.match_key`, `analysis_borders_due`) have moved or are gone, and the Record header predates the doc's own 2026-12-07 edit.

**Owner decisions:** applied 2026-12-18: a Status table now sits at the top of CATALOG_SIZE_PLAN (name order and collision rule as Not built; step 8 as Not built, with the cited files still naming `files_changed`); G3 re-measure moved to Verification step 4. The ~200 MiB target stays the owner's priority call.

## BOUNDED_MEMORY_PLAN.md 1-612

agent ae845959beff87827

**Summary:** Lines 1–612 are substantially stale. The record header predates three later edits of the doc, and 42 commits since 4f6db808 moved almost every line citation in the Status table. Several claims are now wrong: the §1.2 schema rule (the baseline is frozen and migrations exist), recompute_keys_all as production code (now test-only), seven write tags (now eight), removal_files_of as unbuilt, 'not run since fe136ad9' for lint, the deleted ADAPTIVE_READERS_PLAN link, recent_errors (the function is recent_write_errors), and the identity set in the §2 scan bounds (removed 2026-12-08).

**Owner decisions:** applied 2026-12-18 (lines 159 and 36; NTFS_MFT 1.13 updated). Line 214 needed no change: row 3.4.4 already states the paged target and the one-transaction current state.

## BOUNDED_MEMORY_PLAN.md 1760-2359

agent a55ab0a98e7ffe0fb

**Summary:** Lines 1760-2359 are moderately stale. The Phase 7 text predates the 2026-12-05 desktop crate split, so its desktop paths are wrong. It still lists as future work things that are already built: files_log with its triggers, log_horizon, prune_files_log and the duplicate-status stamps (7.1), and moving the saved views and add_folder off the GUI thread (D33). Several code facts have drifted: Entry is 80 B, `pending` is keyed by LinkId, to_i32 and folders.match_key are gone, FOLDER_COUNTS now reads links, and the walk loop moved to walk.rs/frames.rs. Sections 5-8 are mostly accurate.

**Owner decisions:** applied 2026-12-18: Q-W1 and Q-W2 are closed as built (batch.rs:40, prober.rs:33); Q-S2 is closed as built, with the deviation recorded in Q-D; `add_folder` keeps its dedicated thread (only `remove_folder` moves); WheelListView stays, and only GalleryGrid moves to WindowView (plan line 1772 corrected).

## BOUNDED_MEMORY_PLAN.md 613-1181

agent ae36379db7954a8c2

**Summary:** Lines 613-1181 have drifted a lot. 2d4cdcc0 froze the baseline at version 1 and added a migration chain before any release, which contradicts D1, 2.1's heading and D36. Several 'today' descriptions are out of date: D24's constraint list, files.order_key, files_present/files_order/files_mn, the unpark trigger, the rebuild function names, the Patience loop and Control's methods. D3 and D4 name the wrong crates and roles, the codec's worst case is 43 + 2·units, not 27, one link (ADAPTIVE_READERS_PLAN.md) is broken, the 2.7 desktop file paths moved in the crate split, and several cited baseline.sql line numbers are off. Three claims are false outright: the tree reading folders.present, the import total adding failed_retryable, and the compile-option test pinning TEMP_STORE.

**Owner decisions:** applied 2026-12-18: the D21 finding (new row 1.1.5, not built), D21 still wanted (note at D21), the name_key home (`links`, with the 2.1.25, Key-step and REINDEX text corrected), and the import total (`failed_retryable` not added). Held for your approval: the LARGE_TABLES guard, which is not built; the code-side build is a change, not a doc edit.

## CONSISTENCY_PROGRAM_PLAN.md 1-56

agent acc468c8ed9d35157

**Summary:** The doc is substantially stale. Most of its code citations have moved since its 9d167729 record header: the desktop crate split, the CLI's removal, the move of eval to uv, and the codebase-review fixes. Several open items have landed or become moot: P-004's pin move, TL-007's push, DOC-072's figures, the Phase 5 comment, the ExifTool timeout and respawn tests, and a later cargo-deny pass. The open items that remain still need most of their line numbers and paths corrected.

**Owner decisions:** applied 2026-12-18: D-061 is open only for mapping versus refusal (recommended: refuse); the shot reference is checked against HEAD before any re-record; DOC-072 is closed with its scope corrected. The f4bbb48419 mention is in this review file's own entry, not in the plan, so it is dropped here.

## DATABASE.md 1-474

agent a32376e1a4be39d28

**Summary:** The vendor and benchmark research is intact, but much of the catalog description is stale. It predates the size plan (order_key and files_order dropped, 79 GB estimate obsolete), the CLI's removal (`gallery` is the app), the removal of the in-memory PDQ index, and the first-import work built after the record commit (FAST_FIRST_IMPORT_PLAN is built, not planned). Several counts and one section reference are also wrong.

**Owner decisions:** applied 2026-12-18: the size basis is §9 bench A (a floor, 22.8 GB at 70M); the folder tree reads `folders.present` (the premise was already true; facets still open); the RocksDB-versus-sharded choice is on hold until the server/client split.

## EXIFTOOL_RUST_REWRITE_DESIGN.md 1-497

agent a4db053f7a5f35911

**Summary:** Mostly current. The dumped and counted figures match meta.json, census.txt and ExifTool 13.64's source, and the Record header and status still hold. Six issues are stale or wrong: exiftool-rs has since moved to ExifTool 13.66 upstream; the System-group line range is short; the module sizes are non-blank lines, not lines; the name counts disagree by 2; \"six fields\" does not match pg-metadata's four-field result; and the consumer note leaves out photo-gallery's other writers (pg-metadata's orientation patch and Perl ExifTool through pg-exiftool).

**Owner decisions:**

**Owner decisions:** applied 2026-12-18: the reference stays 13.64, with exiftool-rs `23687c9` as the stand-in's re-base point; the phase-5 question about retiring pg-exiftool is recorded as open in Consumers. The 13.66 move stays a separate re-dump step.

## GPU_BATCHED_ENCODER_PLAN.md 1-114

agent a57d18bf876df9aeb

**Summary:** The plan's text and its record header are current with the harness: eval/jpeg-encoder has not changed since 7bdfde57. Several sections are still stale. The status says nothing is committed, the status date is old, and the doc names a cpu_reference.cpp that does not exist. The Interface and Pipeline sections differ from the code as built: there is no stride field, chroma is set per context, coefficients are stored in natural order, and stuffing positions come from per-word counts. The code reference for the thumbnail chroma points at the wrong file.

**Owner decisions:** applied 2026-12-18: the harness half of the location question is closed (integration stays open); thumbnails stay 4:2:0 (the "only 4:4:4 encode" wording is corrected to `Chroma::Full`); the Pipeline and Interface text stays as the original design, with the Status as the record of deviations.

## README.md 1-564

agent acfb9653fc0d39968

**Summary:** Quite stale. The text predates several landed changes: the desktop split into seven crates, the new pg-sqlite and pg-testrng crates, the CLI being replaced by pg-driver, the removal of pg_app::reexport, run_each and Purpose::code, and the move of the scratch folders to scratch_library. The dependency, wrapper and old-path tables, the rebuild description and several tooling notes no longer match the tree.

- L6 [missing-path] The list leaves out the workspace crates `sqlite` (pg-sqlite) and `testrng` (pg-testrng), and also the six desktop area crates (see the separate finding on line 125).
  - quote: `` Every directory under `crates/` is one package, named `pg-<directory>`. From the bottom up: ``
  - evidence: `git ls-files crates` shows crates/sqlite and crates/testrng. tools/crate-layers.txt has `sqlite:` (a leaf: "The SQLite calls the safe rusqlite API lacks"), `testrng:` ("The tests' generator") and `catalog: dbfile model platform query span spill sqlite`.

**Owner decisions:** applied 2026-12-18: the "above 1" refusal wording is replaced by the meta-mark rule, and the schema is noted at version 7 (the validator's "version 4" was stale). The pg-sqlite and pg-testrng bullets are added. Still open: whether pre-reset catalogs (the code tests use pre-v18) need a note; and where the six desktop area crates sit in the bottom-up list, and whether it follows `tools/crate-layers.txt` exactly (render→jobs already breaks the order). The second is a doc-structure decision.

## FONT_FALLBACK_PLAN.md 1-271

agent ae9fb83789dc73cb6

**Summary:** The plan is still unimplemented: there is no qtbase fork, no vendor/README Qt section, no tools/qt/ and no --shared mode, and the app-side facts hold (Theme.symbolFamily and emojiFamily, the split HUD and toast emoji, "Views ▾"). Its Qt environment has gone stale since the app moved to Qt 6.12.1 the day after it was written. The 6.12.0 kit and source paths no longer exist, the line numbers are 6.12.0's, and the fork base is v6.12.0. There are also smaller errors: the wrong parent hash for 48754c84, a wrong QtBuildInternalsExtra.cmake path, the log category for 'Populate family', and bug links on the test JIRA host.

**Owner decisions:**

- {"line":98,"question":"Should Phase 0 prototype on v6.12.0 (reinstall the 6.12.0 kit and source, so the measurement at 02eb7133 matches that commit's Qt pin) or on v6.12.1 (the app's current Qt, the only kit and source installed)?","context":"Step 1 checks out v6.12.0, step 3 copies C:/Qt/6.12.0/msvc2022_64, and step 4 measures the app at 02eb7133, whose Justfile pins qt_version 6.12.0 and which still has PG_TRACE (removed in 094bc085 on 2026-11-30 in favour of the run file's `startup` event). Since a5f48b78 the app pins 6.12.1. The 6.12.0 kit is now only Qt Mcp leftovers with no Qt6Gui.dll, and its source is gone. A 6.12.1 prototype would need the app measured at a commit built for 6.12.1, with stage times read from the `startup` event, not PG_TRACE=1."}

## FIRST_IMPORT_FOLLOWUPS_PLAN.md 518-937

agent a228fb452726c5691

**Summary:** Lines 518-937 are largely current: none of the code they cite has changed since 856bea70 (only the driver and log crates changed after it), and the figures, file:line citations, constants and cross-plan references check out. There are seven issues. The substantive ones: D13's \"Prepare builds them\" ignores R6's continuation exception; D8 says \"the third INSERT trigger\" though there are four; V3's list of crates that 856bea70 changed omits app, bench and driver; and V6 misstates log retention. Three smaller ones are a misattribution and two ambiguous references.

- L575 [wrong-behavior] Today's code no longer always builds owed indexes in Prepare. Since R6 (in 856bea70, the very build this plan rests on), Prepare leaves them owed when a requested walk will continue the first import, and that walk takes them over and keeps them set aside. That is exactly the stopped E: import's case: this plan itself says its next start keeps both indexes aside and builds them at the walk's end (line 713). D4 now applies only when no continuation will take them over.
  - quote: `When a walk is stopped or crashes before its set-aside indexes are built, today's rule (D4, decided 2026-12-09) builds them in Prepare, before the catalog opens.`
  - evidence: crates/catalog/src/open.rs:367-378 (`if owed && !crate::deferred_ddl::left_to_a_continuation(&conn, rules)?` before `build_orphaned`); crates/catalog/src/deferred_ddl.rs:284-305 ("`prepare` then leaves them owed (R6) ... Otherwise `prepare` makes them (D4)"); crates/scan/src/run.rs:228-233; 856bea70 commit message: "R6: ... Prepare leaves owed builds to a walk continuing a first import."

**Owner decisions:**

- {"line":575,"question":"Should D13 be reframed now that R6 already keeps a stopped first import's owed builds out of Prepare? The question that remains is the case where no continuation takes them over, for example C6's quit during the end-of-walk builds.","context":"open.rs:367-378 and deferred_ddl.rs:284-305 skip Prepare's build when `left_to_a_continuation` holds. run.rs:244-252 stamps `finish_scan` only after `build_set_aside`, so a quit during a complete walk's builds may also leave the scan unfinished and the request pending. In that case today's code would hand the builds to a full re-walk rather than make Prepare wait. The case D13 argues about (\"the next start would wait for them\") may therefore not arise as stated. Which premise D13 should rest on is the owner's call."}

## GPU_BATCH_FEASIBILITY.md 1-161

agent a09e6c21868ae51b2

**Summary:** Moderately stale. The verdicts and the measured figures it cites still match JPEG_DECODERS.md, and no GPU decoder is in the app. But several facts are wrong or out of date: the viewer's thread count (6, not t12), the analyze.rs anchor, the fast_image_resize pin (moved 2026-11-23), jpeggpu described as 'our fork', the colour-stage behaviour and the 'until the colour stage is added' line, the encoder's 'we will write one' status, 'decision 3' where the licence is decision 4, the docs/gpu.md history, and an open verification (parajpeg serialization) that the pinned 8e2c53a already settles.

**Owner decisions:**

- {"line":159,"question":"Should the open verification about the parajpeg CUDA 'never run on hardware' note be dropped?","context":"The note was never in this repository (no history for docs/gpu.md). JPEG_DECODERS.md:63, :563 and :637 record measured CUDA timings and identical pixels for parajpeg's CUDA backend at f45081d, which in practice settles the conflict for the eval. Whether that settles it for this plan is the owner's call."}
- {"line":15,"question":"Should decision 3 (DCT scaling stays; a GPU decoder's lack of scaling is an unpriced cost for the hashing decode) be priced, or is it left open?","context":"The code still DCT-scales the hashing decode (analyze.rs:217, MinSize::Sides(512, 320)). The recommended pipeline (lines 141-148) decodes nvJPEG at full size for every file, and JPEG_DECODERS.md:383 notes 'nvJPEG can only scale in its hardware backend' (not on the RTX 2060). The plan has no item tracking this cost."}
- {"line":5,"question":"Should this doc keep 'Status: evaluation, 2026-11-17' and stay a plan, or be moved or marked as a record now that it carries a Record header?","context":"It carries a '> Record:' header (added by e8b2db6e for record docs) but lives in docs/plans with an evaluation status and open verifications. No decoder option is implemented (no nvjpeg/jpeggpu/CUDA decode in crates/), and the encoder exists only as eval/jpeg-encoder."}

## DECODE_ONCE_PLAN.md 1-651

agent a8cf87593ab7cc0a7

**Summary:** Lines 1-651 are a record whose header no longer matches its content: commit 8da3ca44 edited the doc on 2026-12-02, after the commit the header names. Many of the inline "Superseded" notes that describe today's code are now wrong. They give the wrong round order, still name a `Hashing` type that has been removed, call the gate borders-only, say the 3.1 hash definitions are unchanged, cite migration 15, say "schema version 1 with no migrations" and say DUPS_VERSION is registered. Several Phase 2 parts were never built and have no status note (2.8 counts, 2.10 thread priorities, the viewer N guard removal). Most desktop paths moved to the desktop-* and wording crates.

**Owner decisions:**

- {"line":207,"question":"Are the not-built parts of the 2026-11-13 decision still wanted: the `ui-no-border-here` and `ui-borders-not-checked` popups and the grid's `Borders::Pending` state? Or are they dropped, so the doc should say so?","context":"Only `ui-nothing-to-crop` exists (ui.ftl:103). `git grep` finds neither string and no `Pending` variant. `borders_due` now lives on `files` (baseline.sql:378), so the planned `a.borders_due` column 16 no longer applies. The 2.4-2.7 note lists the built strings without saying the others were dropped."}
- {"line":256,"question":"Is section 2.8 (feature counts in the Library panel's checkboxes, the CountsCell and Change::Counts) dropped, or still planned?","context":"Nothing of 2.8 exists, and the shipped labels have no count (`ui-detect-borders = Detect borders in the background`). The Phase 3 counts in 3.9 and 3.10 build on it. The wording of the status note depends on this choice."}
- {"line":304,"question":"Is 2.10 (GUI thread and render thread at AboveNormal) dropped, or still planned?","context":"`Priority` is now Normal and BelowNormal only (priority.rs:8-13), after STORAGE_AND_CLEANUPS B3 removed Idle. `AboveNormal` and `raise_render_threads` were never added. The section is written as if it will happen."}
- {"line":371,"question":"Should the viewer N guard still be removed, as decided on 2026-11-13, so that N and its button work on any still?","context":"keys.rs:261 still requires `shown.has_borders`, the test at keys.rs:592 expects None, and RatingBar.qml:127 still has `visible: bar.hasBorders`. The doc says the guard \"is removed\"."}
- {"line":1,"question":"Should this plan get a Status table (or an explicit 'abandoned/superseded' status) per phase, or does it stay a pure record?","context":"The inline notes show Phase 2 built in part and Phase 3 replaced by the Hashes and Pairing passes. Parts of Phase 4 exist (`files_log` and `meta.log_horizon` in baseline.sql:1185, `prune_log` in lifecycle.rs). The Phase 5 single-decode merge has not landed (separate Thumbs, Placeholders, Hashes and Borders decodes). Nothing in lines 1-651 says which phases are done, dropped or open."}

## DECODE_ONCE_PLAN.md 652-1313

agent aa0921440b2bc0f4b

**Summary:** Lines 652-1313 are badly out of date. Much of Phase 4 has since landed in a different form: files_log keyed by link and carried across rebuilds, the log_horizon prune, and the hash_runs mate stamps. The files/links split, the paged Upgrade, the desktop crate split, the CLI's removal, the pg-perf removal and the move to uv invalidate many "today" claims, paths and symbols. Several Phase 6 steps also still depend on the superseded 3.4 version bump.

**Owner decisions:**

- {"line":902,"question":"Should Phase 4's delta, id index, `removed` list and merge be re-keyed from `FileId` to `LinkId`, and its change query read `max(links.changed, files.changed)`?","context":"Since ae11be8c a grid row is a link (Entry.link, Grid::position_of(LinkId)), `files_log` logs link ids, and the baseline comment says an entry's change number is the greater of its link's and its file's (baseline.sql:389-390). The plan still keys everything by FileId and reads only files.changed."}
- {"line":833,"question":"With the version recomputes now running as the paged Upgrade's steps (upgrade.rs) and their stamps suppressed by `counts.bulk`, where should `view_epoch` be bumped: when `begin_marks` moves a mark, at each step's end, or not at all, relying on the Upgrade gate?","context":"4.1 and 4.5 assume one transaction per bulk rewrite (set_taken_zone, set_import_version, set_borders_version, set_dups_version). Those setters are all #[cfg(test)] now (lifecycle.rs:180-537), and production runs batched steps keyed by meta.upgrade_* (upgrade.rs:1-23)."}
- {"line":735,"question":"Keep 4.4's rule that no writer may use `INSERT OR REPLACE` into `analysis`, plus the test that fails on it, or accept the built design, which handles REPLACE with BEFORE INSERT triggers?","context":"The production AnalysisWriter uses `INSERT OR REPLACE INTO analysis` (writers.rs:1033), and baseline.sql adds hash_runs_analysis_replace_file/_pixel and counts_analysis_replaced BEFORE INSERT triggers to account for the replaced row. 4.4's premise and its 4.12 test conflict with this."}
- {"line":810,"question":"Should the 4.4 pair triggers (`pdq_pairs_added`, `_removed`, `_moved`) be built as written, or are pair stamps left to BOUNDED_MEMORY_PLAN's `pdq_near` (5.0) as the baseline comment says?","context":"baseline.sql:1211 says \"The pairs (PDQ) are not stamped here: their stamps come with pdq_near (5.0)\". The hash-mate half of 4.4 is already built as hash_runs_status_up/down."}
- {"line":841,"question":"Adopt the built `files_log` design (carried across rebuilds, pruned by `prune_files_log` to LOG_PRUNED_TO, horizon = newest deleted seq) as Phase 4's, and drop 4.3/4.5's TRANSIENT log, rebuild horizon reset and count-based prune?","context":"The built pieces (baseline.sql:406-414, rebuild.rs:971-973, lifecycle.rs:546-634) cover what 4.3 and 4.5 planned, with different rules. lifecycle.rs:557-558 notes the grid's log reader (\"7.1\") is not built yet, so the delta reader in 4.6 is still open."}

## FAST_FIRST_IMPORT_PLAN.md 1-828

agent a62dc943a769b211d

**Summary:** This doc is substantially stale. Its Record header names 02bbdc55 (actually 2026-12-08), yet it records work from 16 later commits through 856bea70. Most code line citations are right at 02bbdc55 but have moved at HEAD. Several Steps and Status entries contradict R6 as built: rows 4, 5 and R6, step 4, and step 5's 'a preempted walk builds'. It also contains internal contradictions, such as the Later-imports and WAL sections against the step-3 and W results, and it misses the 2026-12-10 E: run.

**Owner decisions:**

- {"line":47,"question":"Should row R5 (the pipelined writer) be marked withdrawn, as FIRST_IMPORT_FOLLOWUPS_PLAN proposes, or stay 'Not started, judged after R4'?","context":"FIRST_IMPORT_FOLLOWUPS_PLAN.md (W1 discussion, line ~230) says '`FAST_FIRST_IMPORT_PLAN.md` R5 is withdrawn with it (V1 records it)', because the walk's thread is the writer in that plan's design. That plan is 'Nothing here is started', so the withdrawal is a proposal until the user decides."}
- {"line":800,"question":"Should D4 (owed builds in Prepare), D7 (widen D2 instead of a resume frontier) and D8 (INSERT triggers per batch) be marked reopened or narrowed here?","context":"FIRST_IMPORT_FOLLOWUPS_PLAN.md opens D13 'where owed index builds run (reopens FAST_FIRST_IMPORT_PLAN.md D4)', offers options that reopen D7 (lines ~491-507), and narrows D8 ('D8 (FAST_FIRST_IMPORT_PLAN.md), narrowed: two aggregate triggers stand down during the batch's flush', W9). Code has half-answered D4 already: R6 makes Prepare leave owed rows to a continuing walk."}
- {"line":39,"question":"For rows 6 and 7: give each row a scope and close it with pointers, or do the remaining work?","context":"FIRST_IMPORT_FOLLOWUPS_PLAN.md row V2 says rows 6 and 7 are 'Not started' while R1-R3 and R6 are built. It proposes that row 6's tracing be that plan's O rows and V5, and row 7's verification its V3. Row 6's tracing spans (`scan.defer`, `scan.index`) already exist; LOGGING.md and the other plan docs were never updated."}
- {"line":3,"question":"Re-stamp the Record header at HEAD and re-check every line citation, or keep the 02bbdc55 citations and label them historical?","context":"Most code citations in Context, the index table, Steps and the V1 sections are correct at 02bbdc55 and have moved at HEAD. The Status rows and M6 refer to 41071774 and 856bea70. A single re-stamp means re-checking a few hundred line numbers."}

## IMAGE_QUALITY_PLAN.md 1-187

agent a877efc8f16820f20

**Summary:** The plan's status (Not started) is still accurate. But its pipeline assumptions are stale: the import no longer decodes, so there is no single pixel pass or import decode to reuse. The 'baseline edit' rule for new columns was replaced by migrations in 2d4cdcc0. The JPEG-quality reader it needs already exists in pg_codec::encode but is attributed to exiftool/metadata. The PDQ groups it builds phase 4 on do not exist (only pairs).

**Owner decisions:**

- {"line":99,"question":"Which pass should compute and own the quality measures: the Borders pass (it already has a full-size stored decode), or a new Quality pass with its own due flag, toggle and round position?","context":"The plan assumes one import-time pixel pass, which no longer exists. Today the only full-size stored decode is Analyzer::find_borders in the Borders pass. That pass is skipped while border detection is off (DECODE_ONCE_PLAN 2.9 note: round Crops, Cuts, Scans, Import, Thumbs, Hashes, Pairing, Borders). So putting the measures there ties them to the borders toggle."}
- {"line":105,"question":"How should a development catalog get measured again: through a dedicated due flag (like files.borders_due), by Catalog::mark_pending, or by making the catalog again? And should the measures get their own QUALITY_VERSION in pg_model::versions?","context":"The plan says mark_pending, but that re-runs only the header-only import. versions.rs says a development build's analyses are deleted and made again by hand. The answer depends on the pass chosen above."}
- {"line":133,"question":"Where should the Python prototype live: tools/, as the plan says and as the removed tools/borders.py did, or eval/, where the repo's eval Python, its venv (venv-eval) and its test recipe (just test-eval) are?","context":"tools/README.md says its scripts are standard-library Python unless a row says otherwise. eval/README.md says 'Python is used only here' for evaluation work. A numpy/FFT prototype run against a labelled set fits either location, but the plan names only tools/."}
- {"line":159,"question":"Should phase 4 be built on stored pairs now, or wait for the PLAN.md M3 duplicate groups (multicut over verified edges)?","context":"Measure 10 and phase 4 assume PDQ groups, which do not exist. BOUNDED_MEMORY_PLAN 6.x names this phase as a consumer of the future grouping. Open question 3 (whether phase 4 is wanted at all) is still unanswered."}

## HEADLESS_SESSION_PLAN.md 1-192

agent a7b42a772121fe067

**Summary:** The plan shipped (dce78ba0, 360f5968, 310eb178). Its 'as built' notes cover the names and `--until-idle` but nothing else, so many design claims are wrong as built: the writer flag is on StartConfig, `run_until_quiescent` and default homes don't exist, and the pass names differ. The Part C link is broken, the '(planned)' test labels are wrong, and the perf/PG_PERF_LOG text was removed from the code after the record header's commit. PROFILING.md still carries a CLI recipe that phase A2 was meant to rewrite.

**Owner decisions:**

- {"line":1,"question":"Should this plan get a Status table recording phases A1 and A2 as done (dce78ba0, with follow-ups 360f5968 and 310eb178), or be closed and deleted the way the adaptive readers plan was (89bd8f23)?","context":"The doc has no status section. Only the naming note ('added when it shipped') says it shipped, so the Context, Decisions and Removal sections read in the present tense as if the CLI still existed. Memory rule feedback_status_in_plan says a plan's status is its own Status table."}
- {"line":170,"quote":"This phase waits until the `compare_shots` catalog diff passes.","question":"Was the per-table row-count catalog diff between the old `gallery` sequence and the `pg-driver` runs ever recorded? If so, where are the counts? If not, should the plan record it as skipped?","context":"dce78ba0 landed A1 and A2 in one commit. Its message and 310eb178's ('shots --self pass') do not mention the catalog diff or the 'Record those counts once, from the old binary' step (line 177). The shipped compare_shots sequence also differs from the plan (it adds hashes, pairing and placeholders), so a diff against the old sequence would not be like-for-like."}
- {"line":131,"question":"Is the two-lanes-against-one-lane catalog comparison still wanted, or does the one-lane test `two_roots_on_one_volume_are_scanned_and_imported_together` replace it?","context":"The plan's replacement for the `--serial` test compares two lanes against one. What shipped tests only two roots on one volume. crates/library/tests/lanes.rs exists and was named as an option."}

## FIRST_IMPORT_FOLLOWUPS_PLAN.md 1-517

agent a31835b1ddb409894

**Summary:** Lines 1-517 are largely current. Almost every code citation checks out at HEAD, because the only code changed since 856bea70 is the three V5 driver files. The stale items: the \"Nothing here is started\" status and V5's missing commit (V5 was committed in 96717839), wrong or inconsistent line numbers into crates/log/src/pipeline/trace.rs (O6, O12, O13) and \"V5's working tree\" in O2, V3's incomplete list of the crates 856bea70 changed, and a few small wording or value errors (W2's WHEN and 5.3 s, C13's error.rs path, L10, G1, R2).

**Owner decisions:**

- {"line":18,"question":"From here on, should the citations into the driver's V5 files (crates/log/src/pipeline/trace.rs and reports.rs) be at 856bea70 or at 96717839?","context":"The intro says those files are cited after 856bea70. O2 gives both commits, O13 uses 856bea70's lines, O6 and O12 cite lines that match neither commit, and reports.rs:153 (O2's Next) is HEAD's. One convention makes all the fixes consistent."}

## GUI_THREAD_PLAN.md 1-431

agent ac6e4b4c6b7c202eb

**Summary:** Lines 1-431 are heavily stale. The status and record header predate the point lane, StartReads and in-memory views (3ee33730), the FIFO write gate and begin_marks (8689275a), and the desktop split into area crates (1aa9ab10). Most code cites in Design, Opening and Startup point at moved files or removed behaviour: the thumbcache attach, anyhow errors, the set_mark pre-read, process::exit, Runner::folder_removed, the statement cache that is already raised, and the bounded thumbcache lock.

**Owner decisions:**

- {"line":124,"question":"The point lane, StartReads and the in-memory saved views were built in 3ee33730, outside Parts 1 to 6. Should the plan record them as built, and decide which Part's remaining work they replace? In particular: is Part 3's point lane now 'extend crates/app/src/point.rs' (switching its Role::Pool writable connection to a read connection), and is StartReads in App the 'slot beside the app' that the Startup section describes?","context":"crates/app/src/point.rs (Role::Pool, :118); crates/app/src/app.rs:42-51 and :199-207 (StartReads, read on the point lane while app::open still runs on the main thread before Qt); crates/app/src/views.rs. The Startup section (lines 370-382) still describes a worker that reads the start state, and Components (line 124) describes the point lane as new."}
- {"line":129,"question":"Read connections: the plan opens every non-writer connection with PRAGMA query_only = ON. The code now has a Role per connection and opens read roles with SQLITE_OPEN_READ_ONLY (Role::writes()). Should the plan adopt the Role mechanism (read-only open flags) instead of query_only, or keep query_only for roles that are writable today (Pool, Inbox, Lane)?","context":"crates/catalog/src/role.rs:86-90 (writes() is false for Grid, Watch, ThumbReader, RootsReader); crates/catalog/src/open.rs:106-107 (READ_ONLY flags for read roles); crates/catalog/src/core.rs:236-246 (Reader connections are READ_ONLY). This is BOUNDED_MEMORY_PLAN D3."}
- {"line":91,"question":"One writer versus the FIFO write gate: the catalog now orders in-process writes at a per-file ticket gate (BOUNDED_MEMORY_PLAN 1.4.1, built), with a thread-local Patience that carries a stop flag and a deadline. Does the writer thread replace the gate and Patience, sit on top of them, or should the plan be reshaped around them? How do Patience's `Arc<AtomicBool>` stop and the gate's 5 s give-up relate to the plan's Stop type and its 4 s grace?","context":"crates/catalog/src/transaction.rs:42-90 (Patience, wait_for_writers, keep_waiting), :94-208 (GATES, take_turn, gate_patient, the 1 s yield). Lines 91-93 and 152-229 of the plan do not mention either."}
- {"line":102,"question":"Command thread versus the existing window-writes worker: the GUI's catalog edits (ratings, turns, marks, views, roots, session) already run off the Qt thread, in order, on one thread (crates/desktop-core/src/worker.rs). Does the plan's command thread replace this worker, or grow out of it (adding coalescing, acks and the pending set)?","context":"crates/desktop-core/src/worker.rs:1-6 (since 809183c9, 2026-11-18); its callers are gallery/edits.rs, shell.rs, desktop-library/src/library.rs and desktop-shared/src/settings.rs. The plan never mentions it."}
- {"line":207,"question":"The job's write stop: the plan adds a quit flag to Control that only Runner::stop sets. The job is now a coordinator plus per-drive lanes and crop, removal and upgrade services, each with a Service whose quit only the stop sets (Lanes::stop calls service.quit() on each). Is each Service's quit (through Waker::quitting) the stop the job's writes should carry, instead of a new flag on Control?","context":"crates/library/src/coordinator.rs:765-790 (stop: root.request_stop, then service.quit() for each service and lane); crates/jobs/src/service.rs:172 (quitting) and :227 (quit); crates/jobs/src/control.rs:155-156 and :351-366 (root_stop and per-lane stop)."}

## IMPORT_READS_PLAN.md 1-123

agent a7a3d4c9fcc664245

**Summary:** The plan is badly stale. Step 1's tooling is gone: the gallery CLI with --catalog-dir, --readers, --slots and --buffer-mb, plus pg-perf and PG_PERF_LOG. Step 2's premises have been overtaken: the byte budget and serialized read_the_rest are gone, and per-drive adaptive readers and drive-kind detection exist. About 20 line references have moved or point to deleted files, including crates/edit/src/rewrite, the proptest pin removed in 22940ebc, and video's Unopened, now Error::Unreadable. The core open items have not landed: gather_check error counting, probe_check, the WebP/BMP gathers and the HDD read rule.

**Owner decisions:**

- {"line":49,"question":"Is Step 2's 'If M1 shows NVMe read-bound' branch (one deeper default, `Options::header_reads`, sweep 8/16/32/64) still wanted? Or has it been replaced by the per-drive adaptive tuner and the 2026-11-28 SSD sweep?","context":"Readers are now `Readers::Auto` per lane, up to MAX_READERS = 16 (71d9b1f2, 89bd8f23). IO.md:8-22 records 8 beating 4 on NVMe and SATA, with the tuner's solid-drive start (4) below the best count. The branch's premises (`--slots`, `--buffer-mb`, the byte budget, a fixed default) are gone. Its 32/64 depths go beyond what the tuner allows."}
- {"line":51,"question":"Should the HDD read rule (read small files whole on a seek-penalty drive) key on the lane's drive kind, which is already known per pass? Or should it stay per file by volume as written? And should 'unknown' keep meaning 'no seek penalty', unlike the tuner, which treats it conservatively?","context":"pg_platform::drive now gives Kind per physical drive, and each lane (one drive) binds its tuner to it (library/src/tuning.rs, inner.rs:149-151). A pass on a lane reads only that drive's volumes, so the 'per file by its volume ... no per-pass Options change' design may be unnecessary. The tuner starts Kind::Unknown at one reader (tuner.rs:283), which is the opposite default from the plan's."}
- {"line":41,"question":"Are M1/M2 still to be run as specified now that the CLI and PG_PERF_LOG are gone? And should Step 1 be rewritten around `pg-driver run`, `--pin-readers` and the run log?","context":"The adaptive-readers plan was closed with 'its open items (the HDD runs and the threshold measurements) are dropped' (89bd8f23). M2 is an HDD run of the same kind, so it is unclear whether it is also dropped or still owed here."}
- {"line":89,"question":"Is the WebP gather's third outcome ('read whole now', `Gathered | Whole | Fallback`) still needed?","context":"The motivation, avoiding the serialized `read_the_rest`, was removed by 71d9b1f2 and 14856c5f. A gather that returns None now falls back to an unserialized whole read (pipeline.rs:2740-2750), so the existing `Option` may be enough."}

## IMAGE_SIZE_PLAN.md 1-284

agent a632722d9ab236a6a

**Summary:** The plan has not been implemented: there is no crates/model/src/dimensions.rs, and Entry still has width/height u32. The design and the cross-plan statuses it cites still hold (VALUE_PROVENANCE Phases 1/4/5, QT_SENTINEL_SWEEP not started, BOUNDED_MEMORY 7.9, SECURITY_HARDENING item 8). Its code anchors are badly stale after 262 commits since the recorded 62546504: the desktop crate split (1aa9ab10) moved items.rs, yandex.rs, viewport.rs, the bridges and the QML into desktop-gallery and desktop-search, Entry grew to 80 bytes, nearly every line number has drifted, and a few references were wrong from the start (inbox.rs builds InboxEntry; Analysis is built as a literal in 3 files, not 5).

**Owner decisions:**

- {"line":3,"question":"Should the plan be re-anchored now, or kept as a design record and re-anchored only when implementation starts? It also has no Status table: should one be added saying 'not started'?","context":"Nothing in the plan has landed: there is no crates/model/src/dimensions.rs, Entry still has width/height u32, and there is no ROLE_SIZED or viewedSized. Since 62546504 the tree has moved by 262 commits. The plan's own rule is that line numbers are 'compiler-led' beyond the inventory, so whether to refresh every reference is the owner's call."}
- {"line":161,"question":"Section E and the Order of work assume one pg-desktop crate. After the split into pg-desktop-core/-gallery/-search/-shared, which crate should own the new `sized` roles and properties (gallery for itemSized/viewedSized, search for the Yandex counterpart)? Should qt_int's home (now pg_desktop_core::rows) be named in the plan?","context":"1aa9ab10 split the desktop app. The Yandex bridge, gallery bridge, viewport and QML now sit in separate crates with their own cxx-qt builds, so the plan's single 'pg-desktop' step now spans several crates."}

## LINT_TOOLS.md 1-62

agent ace009c6245e2bbe1

**Summary:** The doc is substantially stale. The 'Already in just lint' table is out of date: it omits about ten lint.py steps, still lists cargo deny (moved out 2026-11-19), and says missing_docs is off when it is on. It also gives the wrong ruff pin location and pins the toolchain to nightly-2026-11-06 instead of 11-26. The cargo-hack rationale is outdated, and the record header predates later edits. The installed-tool and decision sections are mostly still accurate.

**Owner decisions:**

- {"line":61,"question":"Is open decision 2 (enable clippy's pedantic or nursery groups, and which lints to allow) still open, or has CLIPPY_LEDGER.md replaced it by choosing lints one by one?","context":"The workspace already enables several pedantic lints individually (cast_lossless, cast_possible_truncation, cast_sign_loss, cast_possible_wrap, cast_precision_loss; Cargo.toml:113-121). docs/plans/CLIPPY_LEDGER.md Phases 5-14 decide lints one at a time, several marked 'decided'. Lines 53-54 and decision 2 could point to that ledger, or be dropped as superseded."}
- {"line":60,"question":"Should decision 1 still group cargo-hack with typos, now that check_feature_coverage.py makes sure every feature is compiled once?","context":"cargo-hack's priority (High) rested on dhat-heap and specta never being compiled, which is no longer true (tools/lint.py:23-44, tools/check_feature_coverage.py). What is left is the feature-combination (powerset) coverage. Its priority may need re-rating."}
- {"line":33,"quote":"Not yet checked with `cargo msrv verify`.","question":"Has `cargo msrv verify` been run against rust-version 1.89?","context":"A 1.89.0 toolchain is installed under ~/.rustup/toolchains (1.89.0-x86_64-pc-windows-msvc), which suggests an MSRV check may have been tried. No commit records one, and this read-only review could not confirm a run. Cargo.toml:9 asks for verification when the toolchain changes, and it changed in a5f48b78."}

## LIBRARY_FEATURES_PLAN.md 1-532

agent a23316e8c57e5e5c3

**Summary:** Lines 1-532 are mostly current as design text, with a few problems. §3.5 (culling flags) was built on 2026-12-05 as the verdict and fix mark, so the 'nothing is in the code' status and §3.5's decisions and storage are out of date. The note in §4.5 that there are 'no migrations yet / TO_2' is out of date: the catalog is at schema version 4. Several open checks (FTS5 in the fork, how the scanner treats sidecars) can now be answered from the tree. Five cross-references point to §12 where §16 is meant.

**Owner decisions:**

- {"line":101,"question":"Now that §3.5 is built as the verdict and fix mark, should it be cut to a pointer to VERDICT_FIX_PLAN.md (and moved to §2, 'Already planned elsewhere'), and should 'culling flags (§3.5)' come out of the §15 order of work?","context":"VERDICT_FIX_PLAN.md says it 'Supersedes the none/pick/reject proposal in LIBRARY_FEATURES_PLAN.md §3.5', and OPEN_ITEMS marks it Resolved (2026-12-05). §15 (line 1033) still lists culling flags as work to do. One open point from the build affects this plan's §9.2 and §13.2 per-user data: `replace` drops verdicts and fixes on a same-name reuse (OPEN_ITEMS).","line_end_hint":""}
- {"line":129,"question":"Should hidden items (§3.7) build on the reject hide that already exists (`Query.hide_rejected`, the hidden count, 'show rejected too'), or stay a separate per-file flag with its own 'show hidden' toggle?","context":"The verdict build added a hide-by-default rule in the query layer (`condition_without` in crates/query/src/lib.rs, `hides_rejected()`), with known exceptions such as folder-tree counts staying totals. §3.7 proposes a second, independent hidden flag that would need the same plumbing.","line_end_hint":""}
- {"line":145,"question":"Should §4.1's text search use the `names.sqlite` FTS5 trigram index that BOUNDED_MEMORY_PLAN 7.16 plans for the name filter, or have a separate index over paths, tags, captions and camera fields?","context":"Both need FTS5, which is not compiled in today (the fork's photo-gallery-defaults feature leaves it out). Building one index or two affects the catalog size (CATALOG_SIZE_PLAN) and the 70M memory rule.","line_end_hint":""}

## GUI_THREAD_PLAN.md 432-1076

agent a0fca1559a400a67b

**Summary:** Lines 432-1076 are heavily stale. The 2026-12-05 split moved most desktop paths into area crates. The CLI is gone. The point lane, the R10 type moves, the begin_scan root check and the lease check are already built. Off-GUI window writes, the staged batched removal, per-volume job lanes and constant-cost preparation marks have overturned many "today" statements the design rests on.

**Owner decisions:**

- {"line":547,"question":"Should R4 still keep the image key and aspect on the stored layer, showing a pending turn as a mark only? Today's code shows the press at once by putting it in `pending_turns` before the write.","context":"R4 says a key that ran ahead of the catalog would cache unturned pixels under the turned key. Today `rotate` (crates/desktop-gallery/src/gallery/edits.rs:24-46) adds the press to `pending_turns` before the write, re-plans the rows for an odd turn, and `turn_done` takes it back on a refusal, with a press counter (`turns_queued`) against double counting. Either the plan reverts this behaviour or R4 is rewritten around it."}
- {"line":649,"question":"Now that removal is staged and batched (`begin_removal`, hide, delete in SWEEP_BATCH batches), should the removal command be only `begin_removal`, with the rest as job-class writes? And does this close the Open item \"whether one writer makes it safe to split the removal into shorter transactions\"?","context":"crates/catalog/src/removal.rs:1-20 already splits the removal into idempotent steps with a marker. R7, the transaction-length table and the Open entry still assume one 2-3.6 s `remove_root` transaction."}
- {"line":714,"question":"How do the job's per-volume lanes, the coordinator's crop thread, the removal job and the Upgrade steps map onto the writer's job class? One FIFO for all of them, or ordering per lane?","context":"The plan was written for one job thread with one connection kept between rounds. crates/library/src/coordinator.rs now runs several lanes in parallel, plus a crop thread and a removal job. Each is a separate in-process writer that the one writer would serialize."}
- {"line":601,"question":"Should Part 1 build on or replace the existing in-process write gate (a per-file arrival-order ticket line in front of every write transaction, with `Patience` stops)?","context":"crates/catalog/src/transaction.rs:92-201 (added 8689275a, 2026-12-01) already queues this process's writers in arrival order before the SQLite lock, and abandons a waiter after BUSY_TIMEOUT or a stop. R5's \"inside the process the writer is alone\" and the writer's stop and grace design overlap with it."}
- {"line":323,"question":"Should the command thread be the existing `window-writes` worker (crates/desktop-core/src/worker.rs), or a new pg_app thread? And is the \"GUI's writes, until Part 4\" interim still needed, now that the window no longer waits on its writes?","context":"The window already runs ratings, turns, marks, verdicts, fix marks, views, the session and prefs on one ordered worker thread, delivering results back with pump::deliver. Part 1's interim (lines 732-745) assumes the GUI thread waits for each reply."}
- {"line":937,"question":"Should details stay on the listing lane (the Reader's `Kind::Details`, newest request replaces the waiting one), as the code now does, or move to the FIFO point lane as Components and Part 3 say?","context":"crates/app/src/reader.rs:39-57 and :396 add Details and Entries kinds to the Reader, and the gallery reads details through `session().details` (bridges/gallery_state.rs). The plan puts details and entry on the point lane, which never drops a request."}

## LIBRARY_FEATURES_PLAN.md 533-1059

agent aa995f3ab7f42d1e0

**Summary:** Lines 533-1059 are moderately stale. The 2026-12-05 desktop split moved clipboard.cpp and keymap.rs. Since the record commit, migrations (v2 to v4), verdicts (which replace §3.5) and a rebuild that no longer uses pg-dbfile's replace have landed. Three §16 open questions (FTS5, sidecar extensions, HEIC) can now be answered from code, and a few cross-references are wrong (the MOUNT_POINTS_PLAN sync-folder claim, the §8.1 CSV reference, the removed-folder reason in §10.8).

**Owner decisions:**

- {"line":1047,"question":"Should §4.1 text search turn FTS5 back on (through `LIBSQLITE3_FLAGS` or a change to the fork), or use another index, given that the fork leaves FTS5 out on purpose for a security reason?","context":"The pinned fork's `photo-gallery-defaults` build omits FTS5 because \"a crafted catalog file reaches the FTS5 code even with `trusted_schema` off\" (fork libsqlite3-sys/build.rs:344-346, rev 6f5c6dab). That is a deliberate security choice. §16 and §4.1 treat FTS5 as an open fact to check, but it is now a design choice the owner has to make."}
- {"line":749,"question":"Should the §10.4 free-space guard build on pg-spill's reservation model (claims with headroom by priority, refused before work starts), or be a separate estimate per job?","context":"crates/spill (added 2026-12-01) already reserves scratch-disk space per owner and refuses a claim before work starts (crates/spill/src/error.rs:9-24, claim.rs). That covers part of what §10.4 proposes. §10.4's pause-and-resume and its 5%/5 GB margin differ from pg-spill's refusal and its per-priority headroom."}
- {"line":1033,"question":"Should §3.5 (culling flags) be marked built and superseded by VERDICT_FIX_PLAN.md, and should its open decisions (keys, XMP:Rating -1, hidden by default) be removed?","context":"VERDICT_FIX_PLAN.md:30 says it supersedes §3.5. Verdicts are built (f1474f86, 26450fa8; rejects hidden by default via `Query.hide_rejected`). The doc's header (line 5, outside this range) still says \"Nothing here is in the code yet\"."}

## IMPORT_TRACING_PLAN.md 1-679

agent afdc8dc2307a8fb5e

**Summary:** The Status table's paths and test names are mostly current: every named test exists, and the Built states hold. The exceptions are C1's moved thread-hooks file, C14's wrong evidence files, and the Linux-check and validation notes, which predate 07cdf443 and 856bea70. The §7 contract is stale where F19-F21 and the Linux sampler changed it (Unit::Listing, unit_paused/paused_ms, link_units writing a pair, no Linux attach), and Q4 contradicts the built folder unit. The record header understates how much of the doc postdates a0b17b53.

**Owner decisions:**

- {"line":66,"question":"Is F13 (correlation id) still 'Built', given that a file cannot yet be followed from its listing to its thumbnail as Q4 intended? Or should it be reopened, or point to FIRST_IMPORT_FOLLOWUPS_PLAN O6/O12/O15?","context":"The scan tags its per-file records (`scan.file`, walk.rs:1685) with the folder's unit, not an Identity unit. Identity appears only in the link pair written by flush_staged (writers.rs:243-248, 313-318), so `--unit file:N` finds only the link pair. F13's evidence is a reader test on synthetic records. FIRST_IMPORT_FOLLOWUPS_PLAN O12 says so and proposes the fix (O6, O15)."}
- {"line":231,"question":"Should §2-§4 (written in the present tense: 'never logged', 'untimed', 'Lost today') get a note that every gap and defect they list was closed by a Built row, or stay as an unmarked record pinned to a0b17b53?","context":"Every F, C and D row is Built, and the code now has most of the proposed names (scan.relist, scan.teardown, cursor.build, catalog.tx.gate/busy, mark_missing.read/write, drive.probe, coord.route, ui.lag_ms, scan.config). The file:line references are correct at a0b17b53 but have drifted at HEAD (e.g. walk.rs relist 1139→1913, INLINE_ENTRIES 82→118; `AHEAD` is now `AHEAD_ENTRIES`, pool.rs:66)."}
- {"line":51,"question":"Should this plan's Status point to FIRST_IMPORT_FOLLOWUPS_PLAN's observability rows (O1, O2, O5, O6, O12, O15, O25, G1) as the open follow-ups that amend F2, F4, F7, F10, F12, F13, F17, F19, Q1, Q4 and §7.1?","context":"afd26f42 (2026-12-10) added FIRST_IMPORT_FOLLOWUPS_PLAN.md, whose O-rows say they change this plan's items and contract ('IMPORT_TRACING_PLAN.md F12, §7.1 and LOGGING.md first'; O6 says '§7.1's Unit list and link_units are stale'). This plan does not mention them, and every row's Next here is '—' or the Linux check."}

## IMPORT_FAILURES_PLAN.md 1-635

agent a0e4761e4ff4b49e3

**Summary:** Heavily stale. Item 5 itself (io_attempts, the retry policy, the cap, the observer) is still unbuilt, so its open status holds. But much of what the plan builds on has changed, some of it before the 3ee33730 record date. AUDIT and BM 4.6 have landed, and the AUDIT plan has been rewritten. Already in the code: the typed read class (ReadFailed / Class::Read), video's Unopened replaced, Import leaving unreadable files pending with unreadable/complete counts, and cursor worklists. The thumbcache pending_sql/pending_in is deleted, and so are Budget, PG_PERF_LOG, the CLI, retry_errors and serial_drives. The schema is at v4 (migration files v2-v4). Nearly every line cite has drifted.

**Owner decisions:**

- {"line":73,"question":"D-A has to be redesigned now that the thumbcache `pending_sql` is gone. Should due files enter `pg_thumbs::pending::work`'s merge or walk (e.g. via `thumb_failures_among` or a new catalog read beside `thumb_candidates`), or should `first_failed`/`fold` stay as the retry mechanism?","context":"BM 4.6 built the paged walk and id-order merge. BOUNDED_MEMORY_PLAN.md:1662-1665 still says IMPORT_FAILURES D-A replaces `fold` with a `thumb_due` union branch that 4.6 pages, but the union target no longer exists."}
- {"line":79,"question":"Should item 5's spacing use the existing `pg_platform::backoff::Backoff` (\"one policy for every retry\") instead of a new `pg_model::retry` module? And should the new class enum avoid colliding with `pg_jobs::failure::Class`?","context":"crates/platform/src/backoff.rs:1-3 already centralises the volume-offline retry delays. The plan's `pg_model::retry::Class` (Content/Transient/Offline/NotFound) would sit beside `pg_jobs::failure::Class` (Panic/Read/Data/Other)."}
- {"line":223,"question":"Is the `Offline` class (300 s timed retries) still wanted, given VOLUME_OFFLINE's event-driven rule (\"no polling ... every consumer that re-checks mount state on a timer\")? Or should offline-volume files wait on the mount table's drive events instead?","context":"docs/plans/VOLUME_OFFLINE_PLAN.md:191; the coordinator already retires and re-plans lanes on drive events, and writeback parks offline jobs on their folder (catalog/src/queue/park.rs)."}
- {"line":224,"question":"With no background rescans (AUDIT goal 4), what ends a `NotFound` row's 60 s cycle? Should NotFound become terminal after N tries, or wait for MFT change detection?","context":"Lines 417-418 and 579-580 assume rescans will mark the file missing. BACKGROUND_JOB_AUDIT_FIXES.md:37 says scans run only on add or user request."}
- {"line":359,"question":"Keep D-C's separate `FilePass::Duplicates` notice, or accept the code's current deliberate merge of the hashes' unreadable count into the Import notice?","context":"crates/library/src/passes.rs:427-430: \"The files that couldn't be read, of the import and of the hashes, are said as one count\"."}
- {"line":486,"question":"Is the E2 repair (a one-time convert step re-pending `analysis.error` rows that carry an offline or lock OS error) still wanted? Since 3ee33730 no new such rows are written, and nothing ships before the first release.","context":"crates/import/src/lib.rs:470-472 leaves read failures pending. Only catalogs imported before 2026-11-28 can hold such rows."}
- {"line":548,"question":"Import is already in the \"pending with no give-up\" state the 5.5 interim rule forbade, because an unreadable file is relisted every round. Is that acceptable until 5.4, or should the cap be prioritised?","context":"crates/import/src/lib.rs:472 (`Err(e) if e.is_read() => done.unreadable += 1`) has no attempt counter. Every round reopens the file."}

## GUI_THREAD_PLAN.md 1077-1650

agent a97872db92313d780

**Summary:** Lines 1077-1650 are substantially stale. The desktop crate split (1aa9ab10) broke most of the crate-less paths. The point lane, the window-writes worker, the log writer thread and the lock-free preferences store have done many Inventory targets. The shutdown section misdescribes today's lib.rs, app::stop/shutdown, the screenshot harness's exits (now exit(), not quit()) and the catalog close. The Open section's status lines ('Nothing in this plan is built', 'removal not designed', begin_scan refusal as future work) predate that code.

**Owner decisions:**

- {"line":1311,"question":"When the job outlived its stop, should the plan's writer still run TRUNCATE at close? Today's code drops the connections without merging in that case.","context":"Since 856bea70, Catalogs::close(job_running=true) skips the merge, so it no longer waits out the busy timeout on the job's readers (crates/app/src/catalogs.rs:76-101, app.rs:394-396). The plan's step 6 and the bound table still say the writer runs wal_checkpoint(TRUNCATE) and gives up after 5 s."}
- {"line":1224,"question":"Should the screenshot harness quit through the quit event again (so the close's decision and onClosing see it), or should the plan treat QCoreApplication::exit as a way out that skips the close and the flush?","context":"Since 1b361db7 the harness ends with QCoreApplication::exit everywhere (crates/desktop-shared/cpp/screenshot.cpp:176, :189, :215). The plan's 'A quit is requested' design, the table row 'a quit is requested (harness, ...)' and 'Other ways out' all assume a quit()."}
- {"line":1299,"question":"Is the window-writes worker (crates/desktop-core/src/worker.rs) the plan's command thread in embryo, to be extended with coalescing and acks, or does Part 1 replace it? And where does worker::stop(), which today runs first at lib.rs:290, sit among the shutdown's steps?","context":"Edits, saved views, the session and the preferences are already written in order on one 'window-writes' thread that is drained at exit. The plan's step 1 (the command thread) and the Inventory's 'today' columns do not mention it."}
- {"line":1082,"question":"Should Part 1's writer, with its edit/service/job classes, replace the in-process write gate pg-catalog now has, or build on it?","context":"crates/catalog/src/transaction.rs:97-102 (8689275a, 2026-12-01) makes a file-backed catalog's write transactions take FIFO turns at a per-file gate before the SQLite lock, with yields after 1 s. That orders writes inside the process in arrival order, without the plan's classes."}
- {"line":1341,"question":"Should the Inventory be rewritten to the current state, with done rows removed or marked, or kept as the 2026-11 snapshot with a dated note?","context":"Most rows in 'Catalog reads -> point lane', most in 'Catalog writes', and the Preferences, Logging, log panel, animation join, add-probe, rescan and turned-wake rows have changed or been done since the inventory was taken. The section's opening sentence ('Every site on the GUI thread today') no longer holds."}

## MERGE_PLAN.md 1-207

agent ac8c647d4009a5aa2

**Summary:** The design itself is still unbuilt, as the doc says: there is no pg-merge, stacks table or MergeDialog. But the code it leans on has moved. The schema is at v4 with three migrations, readers list links instead of files, Entry is 80 bytes rather than 56, the words live in pg-wording, the scan entry point is mis-named, and the Linux check now covers the desktop. The status line also points at the wrong section, so roughly a dozen concrete statements are stale.

**Owner decisions:**

- {"line":108,"question":"Files and links are now split, and the grid lists links: a hard-linked file is two entries. Should a stack still group files (stack_members.file_id, as planned), so every link of a member is hidden and every link of the root is shown? Or should it group links?","context":"ae11be8c split files and links. crates/model/src/grid.rs:20-22 says a list and a selection are keyed by link, while a rating, a turn or a write goes to the file. The plan's schema (§8) keys stacks by file_id and was written before the split."}
- {"line":115,"question":"Should stacked members be left out of the catalog's trigger-kept `counts` row (files/present totals read by the status and the work totals), or only out of the grid, facets and tree?","context":"crates/catalog/src/counts.rs (added in 8689275a, after the record commit) keeps a counts row with files and present totals that the status reads. §3 says counts must match what is shown, and §8 lists only three readers."}
- {"line":88,"question":"Should the merge refusal be an event notice, as planned, or a transient one (a toast and a log record only)? The notice model now has a transient lifecycle for feedback on what the user just did.","context":"crates/model/src/notice.rs module docs: Lifecycle has event, transient, state and ledger, where 'a transient is a toast and a log record only (feedback on what the user just did)'. The plan makes merged, refused and failed all events."}

## LANGUAGES.md 1-467

agent a7b660a9d3ea07e37

**Summary:** The doc is badly out of date. It describes the tree at 898b709 (2026-11-12): since then the seam moved to pg-wording (crates/wording, 8e96dbd4), the CLI and cli.ftl were removed (dce78ba0), and the desktop was split into area crates (1aa9ab10). Most paths, line numbers and counts in sections 3 to 5, the Inventory and the Sources are wrong, and several open items have since landed: the Words buttons, the caption, the log letters, the typed Yandex reasons, WTFPL's removal, the link fixes and words.count. The design decisions about the CLI and where the formatter lives need the owner's rethink.

**Owner decisions:**

- {"line":276,"question":"The user-facing CLI was removed (dce78ba0) and replaced by the unshipped developer tool pg-driver. Should the design drop every CLI element, or move any of them to pg-driver? The CLI elements are: the CLI `--locale` and its step-2 prefs read, `cli.ftl` and `Line`, the 'CLI stays English, help included' decision, the CLI's stderr as a user surface for `CacheStartedOver.detail`, and phase 3's CLI pseudo test.","context":"crates/gallery/src/main.rs:1-2 says the library's command line is gone; crates/driver/src/lib.rs:3 says pg-driver 'is not shipped'. The doc's 2026-11-14 decisions (3.5, 5.2, 5.5, phases 3 and 5) assume a shipped CLI."}
- {"line":311,"question":"Where should the locale-aware `Numbers` formatter and the `Locale` value live, now that pg-client is `no_std` and the seam is the std crate pg-wording? Should `words.count` and `group_digits` become that formatter?","context":"The decision says 'one formatter in pg-client'. The code already has one English-only formatter: `pg_wording::group_digits`, reached from QML through `words.count` (crates/desktop-shared/src/bridges/words_bridge.rs), and all `Qt.locale()` calls are gone. So the decided item is half-built, in a different crate."}
- {"line":18,"question":"Should pg-wording be added to the lint's wasm32 check (tools/lint.py:45 checks only pg-model and pg-client), since 5.8's web design relies on the words compiling to WASM?","context":"crates/wording/Cargo.toml says 'it builds for wasm32 with the client', but no lint or CI step checks that; the doc's claim that the seam is wasm32-checked rested on the seam being in pg-client."}
- {"line":335,"question":"The scanner's busy state is now a typed `ScanError::Busy { root, holder }`, but its Display is still English. Does it still reach a user surface, and if so, is phase 5's 'typed ScanBusy' item closed or only half done?","context":"crates/scan/src/error.rs:77-81 has the typed variant, and :157-158 has the English Display. The doc's RS-13 item predates this."}

## LIVE_SCAN_VIEW_PLAN.md 1-340

agent a465f85d67ce08186

**Summary:** The plan is still accurate in substance: none of its 15 steps has landed, and the desktop, client, QML and browse citations still match HEAD. Its catalog and scan side is out of date, though. About 20 line citations in walk.rs, writers.rs, pair.rs, seen_count.rs, run.rs, tx.rs, scan/tests.rs and BOUNDED_MEMORY_PLAN.md moved after e052e396. The plan also never mentions the settled-at-write first-import mechanism (77b557b0, 856bea70), which changes its Context claim and the design of step 2.

**Owner decisions:**

- {"line":90,"question":"Should step 2 (settle_batch) build on the `seen_count::Settling` mechanism that landed, or stay a separate per-batch pass? Should it apply to first imports at all?","context":"First imports, and the new folders of a continued first import, are already settled at write time inside FLUSH_FILES (writers.rs:166-172, `Settling::All` / `Settling::NewFolders`), with equivalence tests `a_settled_first_walk_ends_as_the_one_the_pairing_decides` and `a_continued_first_import_ends_as_the_one_the_pairing_decides` (pair.rs:2639, :2777). FAST_FIRST_IMPORT_PLAN.md:625 and :722 say steps 2 and 3 have nothing to hide on a first import (\"rescans as planned\"). The plan's step 2 text and its Verification (lines 299-300) don't take this into account. The owner must decide whether settle_batch is a further Settling rule, whether it skips settling walks, and whether its property test reuses the landed first-walk equivalence tests."}
