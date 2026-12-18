<!-- markdownlint-disable MD038 -->

# docs-staleness-review wf_047952dc-15d (killed) — recovered results

> Record: content as of commit `45f3beba`, 2026-12-18.

Source: subagents/workflows/wf_047952dc-15d/journal.jsonl (40 completed agents). Run aborted after 134 agents; cross-doc phase never ran.

## TEST_SET.md 1-51

agent ac50cfabf623713c7

**Summary:** The file is mostly current: the paths, the make_subset/viewer behaviour, the label counts (which add up to about 9.3k) and the venv's torch 2.15 + CUDA 13.4 (pyproject cu134) all check out. The stale or conflicting parts are the "full set, not run yet" status, the drive size (22 TB against a 24 TB drive), the image-format and video counts that differ from the 2026-11-17 snapshot in IMPORT_READS_PLAN, and the "(bug)" heading on a fix that has landed.

- evidence: eval/viewer.py:381-391: class Server sets allow_reuse_address = False and SO_EXCLUSIVEADDRUSE in server_bind. eval/viewer.py:396-407: --port defaults to 8765 and the viewer tries the next 20 ports on OSError.

**Owner decisions:**

- {"line":39,"question":"Was the 090 → 679 split also applied on D:? The doc still says \"D: after the k-NN run\", and the full k-NN run has not happened.","context":"VERIFIER.md:203 says dups2/090 was split (090 + 679). VERIFIER.md:36-38 reports \"697 of 698\" duplicates, which the subset runs give, and the subset is built from D:\\PhotoGallery\\datasets\\pinterest (eval/make_subset.py, eval/common.py:55-58). So D: may already hold 679. VERIFIER.md:41 says the full k-NN run is still not run. Reading D: would settle it, and that was out of scope here. If D: is split, the wording should be \"E: and D: done\". If not, the pending note stays and the subset's 698-pair figures need a caveat."}
- {"line":45,"quote":"Finding it needs a full-set run.","question":"Should the search for the nine missing partners use the full-set embeddings that already exist, or does it still wait for the full k-NN verify, which is on hold?","context":"Full-set SSCD embeddings exist in D:\\PhotoGallery\\eval (OPEN_ITEMS.md:44-45) and in eval_ann (TIER2_ANN_BAKEOFF_PLAN.md:20-22). A nearest-neighbour lookup of the 9 single-file folders against them may be enough without a full verify run. OPEN_ITEMS.md:44-47 asks the owner to confirm whether full-set runs are on hold. OPEN_ITEMS.md:46 also wrongly says this doc no longer has the \"full set, not run yet\" wording: line 5 still has it."}

## README.md 1-77

agent a478886ca33fd677f

**Summary:** docker/README.md is mostly current, but parts of tools/linux.py have moved on. The checks now run with seccomp unconfined, the HEAD export is a shallow clone rather than a `git archive`, and the image is rebuilt on every command. The doc also misses the Node pins, the test volumes (pg-test-volume and pg-ram-volume), PG_LINUX_CACHE and the linux-driver OUT mount, and it wrongly says the repository's `target` folder is not touched.

**Owner decisions:**

- {"line":19,"question":"Should the linux-driver row keep presenting WSL as where the binary runs, now that the doc (line 77) and REFACTOR_DESIGN.md say WSL is retired?","context":"Line 19 says the headless pg-driver is \"a binary to run elsewhere (WSL only runs binaries)\", and the Justfile (line 277) and the tools/linux.py docstring also name WSL. Line 77 and docs/reference/REFACTOR_DESIGN.md:20 say WSL is retired (62b4540). The two fit if WSL is retired only for builds and checks and still used to run binaries. If WSL is retired outright, the linux-driver wording, and probably the recipe's purpose, needs restating."}

## MODELS.md 1-318

agent adb08139524f4cee3

**Summary:** The figures are internally consistent: every GPU-hours value matches its img/s, and the referenced code (accel.SSCDExport, CALIB_IMAGES = 512, models.SSCD and GeM, the evaluate.py outputs, compute_dihedral) is still there. A few pieces are stale. There is a dangling "Bugs found" reference, the transformers version is out of date, and the cosine column contradicts its own header. The second-model "Suggested B/16 in the first pass" framing has been superseded by PLAN §9 decisions 2 and 6. There are also small arithmetic and ordering errors.

**Owner decisions:**

- {"line":26,"question":"Should the record keep the old misspelled folder name `similiar_but_not_dups`, or add a note that the folder is now `similar_but_not_dups`?","context":"eval/common.py:144 now has NEGATIVES_DIR = \"similar_but_not_dups\", and docs/eval/TEST_SET.md:33 uses the new spelling. Commit c21619b4 says \"Records (MODELS.md, VERIFIER.md) keep the name they were run with\", so the old spelling here is deliberate. Someone looking for the folder on disk will not find it under that name."}
- {"line":259,"quote":"","question":"The NaFlex conclusion says the B/16 fixed vs B/16 NaFlex vs So400m NaFlex choice \"can only be measured here\" with a text-query test, but PLAN §9 decision 2 records So400m/16 NaFlex as chosen on 2026-10-30. Should MODELS.md record that choice, and should it say the text-query test has not been run?","context":"docs/plans/PLAN.md:416-423 (decided, then reopened on runtime precision). docs/plans/OPEN_ITEMS.md:22 (\"The small text-query test (../eval/MODELS.md, NaFlex section) has not been run\"). No NaFlex, So400m-precision or ONNX Runtime optimizer script is committed under eval/ (git grep -i naflex -- eval/ finds nothing), so the NaFlex and So400m sections cannot be reproduced from the tree."}
- {"line":3,"question":"Should the record say that the eval loaders now read pinned weights, which may not be the weight revisions the DINOv2, CLIP and SigLIP figures were measured with?","context":"After the record commit, e8b2db6e and 8054bcc3 changed eval/models.py (`_timm`, `_open_clip`) and eval/bench_semantic.py to load verified pinned copies through eval/weights.py. The e8b2db6e message says: \"the eval has not been rerun, and the newest commits may not be the ones behind the reported figures.\" The doc's content is unchanged since 3ee33730, apart from the header itself."}

## VERIFIER.md 1-497

agent ae998f97dd026c634

**Summary:** Most of the record is still accurate: the code constants, flags and defaults it cites (MIN_WORK_SIDE 512, CANVAS_SIDE 512, REVERSE_COLOR_GAIN 2, MIRROR_SKIP_INLIERS 200, --max-noise 0.06, --strong-inliers 0, --workers 8, --loaders 4, --disk-runtime trt, --rotations, shortcut 22/0.95, the 0.0005 speck floor) match the tree, and the commits it cites exist. The problems are cross-references and locations: two "at the end of this file" pointers, a missing "Pending" section, "synthetic retrieval test below", the option defaults and the LANCZOS resize now living in verify_common.py, the dangling U-028 ID, the untracked profile_verify, an ambiguous "HEAD", the "newest first" ordering claim, a stale rotations status, and one inconsistent SIFT baseline count.

- L494 [contradiction] Within this section the default DISK (TensorRT) gives 7 cross-group false matches (lines 438 and 487), not 5; 5 is the torch-DISK figure. The arithmetic also fails: 9 matches with 3 new ones means 6 are shared with DISK, which is impossible if DISK had only 5.
  - quote: `cross-group 9 false matches (5 with DISK; 3 new ones are weak, 37–73   inliers)`
  - evidence: docs/eval/VERIFIER.md:438 "Cross-group false matches | 5 / 4,632 | 7" (torch vs TensorRT DISK); :487 "the cross-group set with 45° retries has the same 7 matches"; :496 compares SIFT's time against DISK's TensorRT 177 s.

**Owner decisions:**

- {"line":494,"question":"Which DISK baseline was the SIFT cross-group run compared against: torch DISK (5) or TensorRT DISK (7)? And how many of SIFT's 9 false matches are new?","context":"The doc says '9 false matches (5 with DISK; 3 new ones)', which does not add up against either baseline. Only the raw run outputs in D:\\PhotoGallery can settle it, and this review could not read them."}
- {"line":135,"quote_context":"","question":"Should the record keep the old folder spelling `similiar_but_not_dups` (lines 135 and 417), or note the rename to `similar_but_not_dups`?","context":"c21619b4 renamed NEGATIVES_DIR to similar_but_not_dups (eval/common.py:144) and says that records keep the name they were run with. Not flagged as a finding, because the owner chose this on purpose. A one-line note would stop readers from searching for the old name."}

## 1bb039084.md 1-393

agent a1ee1d9f038c35056

**Summary:** Moderately stale. As a record of the 1bb0390 profile it still holds, but many current-code pointers were already stale at its 3ee33730 header or became stale after it. pending_in and its ATTACH were deleted, the job round moved to lane.rs, ThumbHash and PDQ left Analyzer::analyze, the vendored fast_image_resize path is gone, matches_reference_crate was renamed, the 81-folder comment was fixed, and facets became one statement. Two of the five candidate changes no longer apply.

**Owner decisions:**

- {"line":300,"question":"Should the 'Candidate code changes' table be pruned to the candidates that still apply to current code (the PDQ row pass in pdq.rs's box_1d, the border guard, list_grid prepare_cached), with the removed-code rows (pending_in cache, Analyzer ThumbHash Resizer) dropped or marked moot?","context":"The doc is a 1bb0390 snapshot, but this table presents current file locations. Two rows point at code removed before the record date (3ee33730 deleted pending_in; 5fcff8bb moved ThumbHash out of the Analyzer). box_1d still uses take/skip iterator adapters (pdq.rs:148-164), so the PDQ candidate is still open."}
- {"line":27,"question":"Is the border-guard measurement (−18.2 M Ir) worth re-running on the current single-statement facets before anyone acts on it?","context":"facets.rs now evaluates each border_class! inside CASE WHEN within one grouped scan (border_counts). baseline.json's facets.all is 47.3 M at 914c44c, against 93.26 M here. The premise that EXISTS runs in a value context may no longer hold."}
- {"line":185,"question":"Should the per_file::analyze_jpeg section say that the bench of the same name now measures a header-only analysis, so its Ir split (decode, PDQ, resize, ThumbHash) maps to the Hashes and Placeholders passes rather than to this bench?","context":"crates/bench/benches/ir/linux.rs:50-54 still benches Analyzer::analyze, which since 5fcff8bb does no decode or hashing (analyze.rs:1-3, 186-206). A reader comparing bench names would otherwise misread the numbers."}

## BACKGROUND_JOB_AUDIT_FIXES.md 1-201

agent aff40856ea387a888

**Summary:** The open items are still mostly open in the code: crop's index lookups and Class::Other, D8, the driver's discarded sweep outcome, the typed-error test, and the partial-pairing, malformed-row and two-halves tests. But almost every line cite has drifted and several test paths have moved. Some claims are now wrong: the cache-store test does assert RoundFailed is absent, the 15 s drive probe and the single removals job are gone, a placeholders pass test and a merge differential test exist, and the Schema section's claim that leases, roots and scans are unchanged is false.

**Owner decisions:**

- {"line":161,"question":"Goal 6 ('No schema change') is now far from met, since the schema was heavily reworked by the bounded-memory, links and volume work. Should the goal be dropped, reworded as 'no schema change from this plan's fixes', or kept?","context":"The Schema section left this to the owner when only files_log had been added. Since then the leases, roots, scans and folder-failure tables changed too, along with migrations v2-v4 (crates/catalog/src/baseline.sql, schema.rs)."}
- {"line":125,"question":"Does the differential test against `merge_oracle` (thumbs/src/pending.rs:1166) close the item 'Write that test against the pending list it replaced, or drop the claim'? Or is a check against the old `ThumbCache::pending` list still wanted?","context":"The oracle reimplements the merge inside the test. The replaced list (`ThumbCache::pending`) no longer exists, so a test against it cannot be written as worded."}
- {"line":73,"question":"Should the open `route_scans` item be written with the coordinator's `Job` harness (coordinator.rs:2669), which now spawns lanes? Or is it covered enough by `a_re_pushed_scan_asks_for_no_probe_and_is_routed_when_its_root_returns`?","context":"The Built note said the test was not added because it needs a spawned lane. The volume-offline step 6 tests (36eab3f4) added such a harness, but none of its tests takes a request after its root's add."}
- {"line":149,"question":"f8fa1291 left this record's stale lines 'as recorded' and added a pointer under the header. Should line 149's timer list be corrected in place, or kept as recorded with only the pointer?","context":"The pointer names the 15 s place TTL and the writer's recheck. The body at line 149 still lists '15 s drive probes', and the coordinator now has timers the list leaves out (UPGRADE_RECHECK)."}
- {"line":120,"question":"D8 is unchanged: the code still calls `forget(file_id)`, not `forget_height`, on a value error. Which is intended?","context":"crates/thumbcache/src/lib.rs:290-310; `forget_height` exists at :445. The doc asks the owner to decide, and the code has not answered it."}

## CODEBASE_REVIEW_VALIDATION.md 1-28

agent ac7d1049153c7b836

**Summary:** I read all 28 lines. The page is moderately stale. RV-0529 is the worst row: the 2026-12-03 files/links split renamed and moved its triggers, and the code now prunes `files_log`, which contradicts the "never pruned" decision. The Record header no longer matches the content, which was edited in five later commits. Several Evidence and Reason cells read as current but describe code from before the fixes. The other rows' Still-to-do items (baseline re-records, eval rerun, web routes) are still undone in the tree.

- L25 [stale-commit-or-date] The commits that wrote the 2026-11-29 dates on this page (e8b2db6e at 2026-11-28 19:10 -0300, and 8054bcc3 at 2026-11-28 19:31 -0300) both carry a 2026-11-28 date. So "Decided 2026-11-29" here, and "Checked 2026-11-29" in RV-0532, postdate the commits that recorded them.
  - quote: `Decided 2026-11-29`
  - evidence: `git log -S "2026-11-29" -- docs/plans/CODEBASE_REVIEW_VALIDATION.md` gives 8054bcc3 and e8b2db6e. `git log --format='%h %ad'` for both shows 2026-11-28 19:10 and 19:31 -0300 (22:10 and 22:31 UTC).

**Owner decisions:**

- {"line":25,"question":"Does the bulk epoch stay rejected (\"The bulk epoch is not added: a rebuild already changes `catalog_id`\"), or does the bounded-memory plan's `view_epoch` (7.1.4, not built) now cover it?","context":"docs/plans/BOUNDED_MEMORY_PLAN.md:124, :153, :288-292 and :1040 still plan a `view_epoch` seed and its bump at the end of a rebuild, as part of 7.1 Paged ChangeFeed (`files_log`, `view_epoch`). This page says no bulk epoch is added. One of the two docs needs to change. The code has neither: baseline.sql seeds `log_horizon` and `thumb_epoch` but no `view_epoch`."}
- {"line":25,"question":"Now that `files_log` is pruned (LOG_KEEP / LOG_PRUNED_TO, `log_horizon`), does the 'never pruned' decision in WEB_CLIENT_TECH_DECISIONS.md:121, and the open device-retention question it raises, get retired?","context":"WEB_CLIENT_TECH_DECISIONS.md:121 still says \"`files_log`, which is never pruned (decided 2026-11-29; the device-retention question it raises is open)\". The code (lifecycle.rs:546-559) and BOUNDED_MEMORY_PLAN 3.7 (Built) prune the log. Whether RV-0529's Needs should record the new rule, or the pruning reverses a decision the owner still holds, is the owner's call."}
- {"line":23,"question":"Has a CI run since 2026-11-28 answered the restored-target question for RV-0019, and if so, can the probe step and this row be closed?","context":"The row says \"the next CI run shows which\". ci.yml has changed since then (601fbbf4, 1aa9ab10, 1b1c59bf, bc398c77, b49d37ba), so CI has run, but the step comment at ci.yml:168-173 still cites only run 46033174556 (2026-11-27). The end condition is non-zero counts with the Tests step no longer compiling dev-dependencies. That can only be checked in the CI logs, which this read-only review could not read. Since 1aa9ab10 split the desktop app into area crates, the probe's `pg_desktop` rlib name may also no longer match a crate."}

## BOUNDED_MEMORY_PLAN.md 1182-1759

agent a124242b974f3a58f

**Summary:** Lines 1182-1759 are mostly out of date where they describe the code as it is "today". Much of 3.1 (frames, pooled offers, in-listing stops, the relist argument), and parts of 3.2, 3.3, 3.4, 4.3, 4.4, 4.6 and 6.5, are built, but the doc still calls the old behaviour current. Many code references have also drifted: renamed files and functions (desktop/src/library.rs, file_by_path, folders.match_key, child_job), names that never existed (visit_folder, walk_key), out-of-date removal.rs/baseline.sql line numbers, and a 3.8 allowlist regex and D10 wording that the links-missing rule has replaced. The forward-looking 3.9 and Phase 5 design text mostly checks out.

**Owner decisions:**

- {"line":1257,"question":"Should order.rs (folder_key, file_key, SortedSink) be deleted now, as the 2026-12-07 decision says, or kept until 3.9?","context":"The plan says the walk keys and the sorted sink 'go (decided 2026-12-07)'. The code still keeps them, built and unwired under expect(dead_code), and their comments say 'the journal pass uses them' (crates/scan/src/order.rs:1-2, :17-23, :113-114). Status row 3.1.5 also cites SortedSink as built-but-unwired. One of the two has to change."}
- {"line":1356,"question":"Should drain_pair_outbox keep its built `&AtomicBool` stop, or move to the plan's `&dyn Fn() -> bool`? And should the library wire a real stop instead of the never-set flag it passes now?","context":"pair.rs:597 takes `&AtomicBool`. library/src/passes.rs:146-159 passes `AtomicBool::new(false)`, so the drain is never stoppable. Status row 3.5.2 records the signature deviation but not the unwired stop."}
- {"line":1334,"question":"Should removal_files_of stay as built (one statement over all the removals' key ranges), or become the plan's 'one count(*) per marker'?","context":"removal.rs:352-377 counts DISTINCT file_id across all the given removals in a single statement (D-7). The plan text (and status row 3.4.7, which says it 'runs one count(*) per marker') describe a different shape. Either accept the built form and close the item, or rewrite it per marker."}
- {"line":1384,"question":"Where do the durable seen sets for a resumed scan live, and when do the temp tables become regular tables keyed by scan: with 3.9's resume guards or earlier?","context":"D38 and 3.2 assume regular, scan-keyed seen sets and a durable pairing position (decided 2026-12-07). Today the sets, pair_cursor and pair_ambiguous are all TEMP tables of the lane's connection, emptied by begin_scan (roots.rs:278-286, :532-561). 3.2 leaves 'where the position is kept durably' to be specified with 3.9."}

## CLIPPY_LEDGER.md 1-379

agent a2c93a259fb3baa90

**Summary:** The phase tables are still accurate: no Phase 5-14 lint has been enabled, and the decided and not-started statuses match Cargo.toml. The Current configuration and Phase 7 sections are stale. They show the old lint.py steps, the clippy.toml bans without its disallowed-methods list, a vendor/ directory that no longer holds crates, and unsafe-crate counts from before the desktop split and pg-sqlite. Phase 13's model clippy.toml plan now contradicts the tree, and a few internal counts and cross-references are wrong.

- L306 [contradiction] The tree contradicts this plan. pg-model is `no_std` (unless its `specta` feature is on), so it has no `std::fs` or `SystemTime`. tools/test_ci_files.py asserts that crates/wording/clippy.toml is the only crate-level clippy.toml, so adding crates/model/clippy.toml would fail that test. The root clippy.toml already bans `SystemTime::now` workspace-wide through disallowed-methods.
  - quote: `Adopt at `deny` in `crates/model/clippy.toml`, banning `SystemTime::now` and `std::fs`, since the library docs describe `model` as pure and WASM-safe. That file replaces the root one, so the root's settings are repeated there`
  - evidence: crates/model/src/lib.rs:22-24 `#![cfg_attr(not(feature = "specta"), no_std)]`; tools/test_ci_files.py:336-341 `self.assertEqual(crate_clippy_names(REPO), ["wording"])` ('The model and the client are `no_std` and need no file'); clippy.toml disallowed-methods

**Owner decisions:**

- {"line":306,"question":"Should the Phase 13 `disallowed_methods` row be marked superseded or done, now that the root clippy.toml bans `SystemTime::now` (and more) workspace-wide and pg-model is `no_std`? Or do you still want a `std::fs` ban for pg-model's `specta` build, which is std and would need the crate-level file the ClippyFiles test now forbids?","context":"The row is 'decided: adopt' in crates/model/clippy.toml. The code went another way: the bans are at the root, wording has the one crate file, and test_ci_files.py asserts no other crate-level clippy.toml exists."}
- {"line":202,"quote":"","question":"Module-file layout: `self_named_module_files` (Phase 8, warn) and `mod_module_files` (Phase 5, deny) enforce opposite layouts. Which layout is the policy? The tree is mostly self-named files plus a few mod.rs files, e.g. crates/log/src/pipeline/mod.rs and test common/mod.rs.","context":"Whichever is chosen, the other lint moves to Phase 14 (not recommended)."}

## CATALOG_SIZE_PLAN.md 1-524

agent af2987449671470d4

**Summary:** The doc is heavily stale. Its Status (2026-11-26) and the 2026-11-25 re-base predate the links split (ae11be8c), the frozen baseline with migrations (schema v4), the phased rebuild, the paged Upgrade Keys step, content_gen, and the deletion of `pending_for`. Many names it gives as current (`files_mn`, `files_fm`, `file_by_path`, `core::register`, `copy_tables`, `folders.match_key`, `analysis_borders_due`) have moved or are gone, and the Record header predates the doc's own 2026-12-07 edit.

**Owner decisions:**

- {"line":131,"question":"Is the 2026-12-07 name order (equivalence key, then exact bytes, volume, file reference; not the row id) still to be built, and in which plan's Status is it tracked? Or should the doc return to today's (key, name key, link id) order?","context":"grid.rs:278 orders by `mf.key, path_name_key(l.name), l.id`, and Phase 2 (line 365) states the id tie-break. This plan has no Status table row for the change, so it is unclear whether it is owed or was dropped."}
- {"line":158,"question":"Where is the 2026-12-07 collision rule (a same-parent, same-name-key folder with a different directory identity is recorded, not merged) to be built and tracked?","context":"Today folders are UNIQUE(parent_id, name_key). The key recompute and the rebuild's copy:merge step merge folders that share a key (lifecycle.rs recompute oracle, rebuild/folders.rs merge_same_keys), and tree.rs:159-160 re-points a row to another directory's identity. No collision record exists in crates/catalog or crates/scan, and neither the MFT nor the bounded-memory plan lists it."}
- {"line":24,"question":"Should this plan get its own Status table (built, open, superseded), now that Phases 1 and 2 are committed and D7, D8's extension, content_gen and the step 2.5 paging have landed? The prose Status of 2026-11-26 is now mostly history.","context":"Still open per the doc: the Linux pass (step 7), the benchmarks (step 6) and the step 8 docs. The step 8 docs are confirmed still undone: SCAN_OPTIMIZATION_PLAN.md D1 still says 'keep it', WEB_CLIENT_DESIGN.md and DECODE_ONCE_PLAN.md still cite `files_changed`/`order_key`, and UROCISSA_COMPARISON.md still pages on `order_key`. The repo's convention is a Status table inside the plan."}
- {"line":1,"question":"Is the ~200 MiB target (title, G3's 192.7 MiB) still the goal after the links split added `links_name(folder_id, name)`, `links_file`, per-link size/mtime/created and `files_present_order`? Should G3 be re-measured on today's layout?","context":"Phase 2 removed `files_folder (folder_id, name)` to save 30 MiB, and `links_name` brings that shape back on `links`. Measurements cannot be redone in this review."}

## BOUNDED_MEMORY_PLAN.md 1-612

agent ae845959beff87827

**Summary:** Lines 1–612 are substantially stale. The record header predates three later edits of the doc, and 42 commits since 4f6db808 moved almost every line citation in the Status table. Several claims are now wrong: the §1.2 schema rule (the baseline is frozen and migrations exist), recompute_keys_all as production code (now test-only), seven write tags (now eight), removal_files_of as unbuilt, 'not run since fe136ad9' for lint, the deleted ADAPTIVE_READERS_PLAN link, recent_errors (the function is recent_write_errors), and the identity set in the §2 scan bounds (removed 2026-12-08).

**Owner decisions:**

- {"line":159,"question":"Is D1 (in-place baseline edits until the first release, and RebuildCarry for any other layout) superseded by 2d4cdcc0's frozen baseline? And does 2.3 stay 'Deferred' now that the migration chain is in use before release?","context":"2d4cdcc0 froze baseline.sql at version 1 and added three Sql migrations (v2–v4). An older catalog is now migrated in place. Row 2.3 still cites only 'RELEASED is empty (classify.rs:12)', which is still true. §1.2 (lines 410–413) and D1 (line 1067) still describe in-place baseline edits. The RebuildTable and Shadow step kinds are still unbuilt."}
- {"line":36,"question":"Pre-2.8 (MFT 1.13): does the 2026-12-07 approval recorded in VOLUME_OFFLINE_PLAN row 11.11 cover this windowed screenshot run? If so, both this row and MFT row 1.13 should drop 'needs your OK'.","context":"VOLUME_OFFLINE_PLAN.md:110 says 'Approved on 2026-12-07 (\"you can run windowed\"); not yet run'. NTFS_MFT_SCAN_PLAN.md:34 (1.13) and this row still say the windowed run needs approval."}
- {"line":214,"question":"Should row 3.4.4 still describe a discard as one transaction, now that removal_files_of has moved to key ranges? Or is a paged, resumable discard (root_removals.discard) still the chosen design?","context":"discard_removal (removal.rs:402–443) still reads the folder ids and files into Vecs and deletes in one durable transaction. Only removal_files_of was converted to key ranges (D-7, 00e13c0d), so the row's state stays Not built unless the design changed."}

## BOUNDED_MEMORY_PLAN.md 1760-2359

agent a55ab0a98e7ffe0fb

**Summary:** Lines 1760-2359 are moderately stale. The Phase 7 text predates the 2026-12-05 desktop crate split, so its desktop paths are wrong. It still lists as future work things that are already built: files_log with its triggers, log_horizon, prune_files_log and the duplicate-status stamps (7.1), and moving the saved views and add_folder off the GUI thread (D33). Several code facts have drifted: Entry is 80 B, `pending` is keyed by LinkId, to_i32 and folders.match_key are gone, FOLDER_COUNTS now reads links, and the walk loop moved to walk.rs/frames.rs. Sections 5-8 are mostly accurate.

**Owner decisions:**

- {"line":2220,"question":"Q-W1 and Q-W2 are already built with the recommended values: WAL_CEILING 512 MiB and PROBE_WAIT 5 s. Should they be closed as decided and moved out of the open questions?","context":"crates/catalog/src/batch.rs:39 `pub(crate) const WAL_CEILING: u64 = 512 * 1024 * 1024;` crates/writeback/src/prober.rs:34 `PROBE_WAIT: Duration = Duration::from_secs(5)`. §7 still lists both as open."}
- {"line":2222,"question":"Q-S2 (a) says the count is O(that root's unpaired rows). The built form reads every library-wide unpaired row (`files_unpaired ON files(id)`). Should Q-S2 be closed as built, or should the index be narrowed to per-root?","context":"Plan line 1280 already records the gap. crates/catalog/src/baseline.sql:514 `CREATE INDEX files_unpaired ON files(id) WHERE unpaired = 1`; crates/catalog/src/pair.rs:519-526."}
- {"line":1941,"question":"D33/7.15: `add_folder` now runs on its own 'add folder' thread, not the window-writes FIFO, and the saved views already use the FIFO. Should 7.15 still route `add_folder` through the FIFO with a commit-stamp ack, or accept the dedicated thread and leave only `remove_folder` to move?","context":"crates/desktop-library/src/library.rs:397-410 (add_path spawns a thread named \"add folder\", 5df4f7c4) and :464 (remove_folder_at on the window's thread); crates/desktop/src/shell.rs:547-575 (views on worker::run)."}
- {"line":1776,"question":"WheelListView.qml is also used by LogPanel.qml, InboxPanel.qml and LibraryPanel.qml. Should those panels move to WindowView too, or should WheelListView stay for non-grid lists, so that it is not deleted as line 1776 says?","context":"crates/desktop-library/qml/LogPanel.qml:327; crates/desktop-shared/qml/InboxPanel.qml:140, :318; crates/desktop-shared/qml/LibraryPanel.qml:71."}

## BOUNDED_MEMORY_PLAN.md 613-1181

agent ae36379db7954a8c2

**Summary:** Lines 613-1181 have drifted a lot. 2d4cdcc0 froze the baseline at version 1 and added a migration chain before any release, which contradicts D1, 2.1's heading and D36. Several 'today' descriptions are out of date: D24's constraint list, files.order_key, files_present/files_order/files_mn, the unpark trigger, the rebuild function names, the Patience loop and Control's methods. D3 and D4 name the wrong crates and roles, the codec's worst case is 43 + 2·units, not 27, one link (ADAPTIVE_READERS_PLAN.md) is broken, the 2.7 desktop file paths moved in the crate split, and several cited baseline.sql line numbers are off. Three claims are false outright: the tree reading folders.present, the import total adding failed_retryable, and the compile-option test pinning TEMP_STORE.

- L641 [status-stale] D21 has not been built, and no Status row tracks it, even though the decision index maps D21 to 1.1 and every 1.1 subrow is Built. Nothing sets SQLite's temp directory. `Owner::Sqlite` is used only in a spill test, and no catalog code opens a ScratchRoot for SQLite. So SQLite's temp files still go to the OS default temp folder.
  - quote: `` **D21. Temp dir.** `<catalog>.scratch/sqlite` (one ScratchRoot name), created first. On Windows it is aliased with `openable_folder` (in the data folder's `sqlite-aliases`, which `Layout` names); on Unix the path bytes go to `sqlite3_temp_directory`. ``
  - evidence: `git grep -n 'temp_directory\|SQLITE_TMPDIR\|Owner::Sqlite' crates` finds only crates/spill/src/owner.rs:30,44 and crates/spill/src/scratch.rs:213 (test); the only production ScratchRoot::open is crates/scan/src/frames.rs:508; plan line 478 ('D21 temp dir → 1.1'); Status rows 1.1.1-1.1.4 are all Built.

**Owner decisions:**

- {"line":1064,"question":"With the baseline frozen at version 1 and migrations v2 to v4 already shipping before any release, is 2.3's post-freeze machinery still triggered only by 'the first release makes RELEASED non-empty'? Do the guard test that refuses CREATE INDEX on LARGE_TABLES in migrations, and the large-table Step kinds, become due now?","context":"2d4cdcc0 froze the baseline because an in-place edit made every existing catalog rebuild (18 hours on the real catalog). D1 (line 1067) and §1.2 still say the schema is edited in place until the first release. Since then, three migrations have been added before any release, and RELEASED is still empty (classify.rs:12)."}
- {"line":904,"question":"Where does the stored name key live: a `name_key` column on `links`, indexed in place of `links_mn`'s `path_name_key(name)` expression, or on `files` as the plan says?","context":"Names are on `links` under the links model, and the expression index is `links_mn` (baseline.sql:487). The plan text still says `files.name_key` replacing `files_mn`. Status row 2.1.25 already asks this. The answer decides 2.5's Key step (line 1121) and `REINDEX links_mn` (upgrade.rs:571)."}
- {"line":641,"quote":"","question":"Is D21 (SQLite temp under `<catalog>.scratch/sqlite`, through ScratchRoot with the Sqlite owner) still wanted, or does `temp_store = FILE` in the OS temp folder settle 1.1?","context":"No code sets a temp directory. `Owner::Sqlite` is used only in a spill test. All 1.1 Status rows are Built, with no row for D21. Without D21, the scratch ledger's disk reservations do not cover SQLite's temp files."}
- {"line":1157,"question":"Should the import total add `counts.failed_retryable`, as the plan says, or are retryable failures already counted by `counts.pending`, so the plan text should drop the term?","context":"cursors.rs:956 uses `totals.pending` only. Status 2.6.5 says `failed_retryable` is 0 today because no retries exist."}

## CONSISTENCY_PROGRAM_PLAN.md 1-56

agent acc468c8ed9d35157

**Summary:** The doc is substantially stale. Most of its code citations have moved since its 9d167729 record header: the desktop crate split, the CLI's removal, the move of eval to uv, and the codebase-review fixes. Several open items have landed or become moot: P-004's pin move, TL-007's push, DOC-072's figures, the Phase 5 comment, the ExifTool timeout and respawn tests, and a later cargo-deny pass. The open items that remain still need most of their line numbers and paths corrected.

**Owner decisions:**

- {"line":22,"question":"Is D-061 still waiting on an owner decision, or did MOUNT_POINTS_PLAN's owner decisions 3, 6 and 9 settle it, leaving only the mapping-versus-refusal choice for volume paths in shell_form?","context":"docs/plans/MOUNT_POINTS_PLAN.md:22-33 records owner decisions on D-061 (6: the verbatim volume path is its own anchor; 9: form_of stays). Its work package 6 (:108) recommends refusing a volume form in shell_form and dropping the GetVolumePathNamesForVolumeNameW mapping, but \"the mapping stays in the plan, as the owner decided, until they say so\". Since 2026-12-03 the plan also says NTFS_MFT_SCAN_PLAN builds part of it differently. shell_form is still not in the code (git grep shell_form crates -> none). Lines 22 and 56 should name exactly which decision is still open."}
- {"line":39,"question":"Does the 10afeaf19e shot reference, recorded 2026-11-30 after Phase 10, count as the post-Phase-10 QML shots check, or must the working tree still be compared against f4bbb48419?","context":"tools/shots/reference/10afeaf19e was recorded from the committed tree (85282063). compare_shots.py uses the newest reference by default and refuses one whose fixture hashes differ, so f4bbb48419 may no longer be usable."}
- {"line":50,"question":"Should DOC-072 be closed, now that both cited figures were removed rather than given a source?","context":"94c4dec0 removed the ~3× HDD order figure and the 0.8 s pairs pass figure from crates/catalog/src/work.rs. The entry asks for a source \"for each remaining figure\", and none remains in it."}

## DATABASE.md 1-474

agent a32376e1a4be39d28

**Summary:** The vendor and benchmark research is intact, but much of the catalog description is stale. It predates the size plan (order_key and files_order dropped, 79 GB estimate obsolete), the CLI's removal (`gallery` is the app), the removal of the in-memory PDQ index, and the first-import work built after the record commit (FAST_FIRST_IMPORT_PLAN is built, not planned). Several counts and one section reference are also wrong.

**Owner decisions:**

- {"line":27,"question":"Which basis should the size-at-70M estimate use now: CATALOG_SIZE_PLAN's G3 copy (192.7 MiB for 715,152 files, before the files/links split), §9's synthetic bench A (~325 B per record, files and links only, no analysis), or a new measurement of the live catalog on today's schema?","context":"The 79 GB figure and its ~1,130 B per file predate the size plan and the files/links split. The live catalog could not be re-measured here (no reads of D:\\PhotoGallery allowed)."}
- {"line":201,"question":"Should the folder tree read the trigger-kept `folders.present` instead of `count(*) … GROUP BY folder_id` over `links`? That would make option 1 'counters kept in the transaction' done for unfiltered folder counts.","context":"`folders.present` is exact and kept by the `folders_present_*` triggers (baseline.sql:310), but browse/read/tree.rs:11-13 still scans `links_fm`. FIRST_IMPORT_FOLLOWUPS_PLAN W9 proposes batching those same triggers, so both use and cost are open."}
- {"line":304,"question":"Is 'choosing between RocksDB and sharded SQLite' still open, now that V2 (single-file SQLite with deferred indexes and settled writes) is built? Or should §8's RocksDB/sharded measurements be marked as on hold?","context":"FAST_FIRST_IMPORT_PLAN D1 chose V2 with W on 2026-12-09, and R4/R5 (per-batch trigger work, pipelined writer) are the next steps there. DATABASE.md §8 and the RocksDB study still frame the next decision as RocksDB against sharded SQLite."}

## EXIFTOOL_RUST_REWRITE_DESIGN.md 1-497

agent a4db053f7a5f35911

**Summary:** Mostly current. The dumped and counted figures match meta.json, census.txt and ExifTool 13.64's source, and the Record header and status still hold. Six issues are stale or wrong: exiftool-rs has since moved to ExifTool 13.66 upstream; the System-group line range is short; the module sizes are non-blank lines, not lines; the name counts disagree by 2; \"six fields\" does not match pg-metadata's four-field result; and the consumer note leaves out photo-gallery's other writers (pg-metadata's orientation patch and Perl ExifTool through pg-exiftool).

**Owner decisions:**

- {"line":10,"question":"Should the reference stay at Perl ExifTool 13.64, or move to 13.66? Upstream exiftool-rs now follows 13.66.","context":"The design, the committed dump (eval/exiftool-dump, meta.json exiftool_version 13.64) and the Justfile pin (exiftool_version := \"13.64\") all use 13.64. Upstream exiftool-rs ported 13.64 on 2026-12-06 and released v1.1.0 following 13.66 on 2026-12-07 (75097e3). Its stand-in role (line 406) depends on both sides matching. Either the reference and the dump are bumped to 13.66, or the stand-in is pinned to an exiftool-rs commit that ports 13.64 (for example 23687c9 or nearby). The local ExifTool clone (D:/GitHub/exiftool) has no 13.65 or 13.66 tags fetched."}
- {"line":463,"question":"Is replacing photo-gallery's Perl ExifTool driver (pg-exiftool, used by pg-writeback for rating, orientation and metadata-copy writes) part of the planned consumer adapter, and if so in which phase?","context":"The Consumers section plans only a read adapter in pg-metadata and keeps pg-codec's rewriters until phase 5. It does not mention that photo-gallery runs Perl ExifTool at run time for writes through crates/exiftool (pg-exiftool) from crates/writeback. Whether the engine's phase-5 writing is meant to retire that driver is a scope choice the doc does not record."}

## GPU_BATCHED_ENCODER_PLAN.md 1-114

agent a57d18bf876df9aeb

**Summary:** The plan's text and its record header are current with the harness: eval/jpeg-encoder has not changed since 7bdfde57. Several sections are still stale. The status says nothing is committed, the status date is old, and the doc names a cpu_reference.cpp that does not exist. The Interface and Pipeline sections differ from the code as built: there is no stride field, chroma is set per context, coefficients are stored in natural order, and stuffing positions come from per-word counts. The code reference for the thumbnail chroma points at the wrong file.

**Owner decisions:**

- {"line":98,"question":"Is the \"where the code lives\" question closed for the harness stage, and where in the app should the encoder go (crate, FFI binding) once it is integrated?","context":"The first half has happened: the standalone harness is in eval/jpeg-encoder/ (83fbd5cd). Nothing outside eval/ references `egpu_` or `encode_gpu`, so the app location is still undecided. Either the question is reworded to cover only integration, or it stays open."}
- {"line":99,"quote":"","question":"Do GPU-encoded thumbnails stay 4:2:0 only, or should the GPU path also offer 4:4:4 (as ImageReduce and the q95 Yandex transcode use)?","context":"The harness supports both modes per context. The app's thumbnail encoder (crates/render/src/maker.rs:178) is 4:2:0 at q85. The only 4:4:4 encode in the app is crates/render/src/transcode.rs (q95, not a thumbnail). The code does not settle the question."}
- {"line":37,"question":"Should the Pipeline and Interface sections be rewritten to describe the code as built (7 stages, natural-order coefficients, per-word stuffing counts, no stride, per-context chroma, internal sub-batching), or kept as the original plan with every deviation listed in Status?","context":"The plan now disagrees with encode_gpu.cu and encode_gpu.h in several places, but the Status section lists only the dummy-block deviation. Either fix works; which one depends on whether this doc is a historical plan or the current design reference."}

## README.md 1-564

agent acfb9653fc0d39968

**Summary:** Quite stale. The text predates several landed changes: the desktop split into seven crates, the new pg-sqlite and pg-testrng crates, the CLI being replaced by pg-driver, the removal of pg_app::reexport, run_each and Purpose::code, and the move of the scratch folders to scratch_library. The dependency, wrapper and old-path tables, the rebuild description and several tooling notes no longer match the tree.

- L6 [missing-path] The list leaves out the workspace crates `sqlite` (pg-sqlite) and `testrng` (pg-testrng), and also the six desktop area crates (see the separate finding on line 125).
  - quote: `` Every directory under `crates/` is one package, named `pg-<directory>`. From the bottom up: ``
  - evidence: `git ls-files crates` shows crates/sqlite and crates/testrng. tools/crate-layers.txt has `sqlite:` (a leaf: "The SQLite calls the safe rusqlite API lacks"), `testrng:` ("The tests' generator") and `catalog: dbfile model platform query span spill sqlite`.
- L344 [contradiction] The schema is now at version 4 through migrations v2 to v4, so a catalog at version 2, 3 or 4 is this build's or is migrated, not refused. Only a version above this build's (`CATALOG_SCHEMA_VERSION` = 4) is refused, as line 328 says.
  - quote: `Development catalogs from before this reset (any version above 1) are refused.`
  - evidence: crates/model/src/versions.rs:62 `CATALOG_SCHEMA_VERSION: i64 = 4`; crates/catalog/src/migrations/v2_placeholder_marks.sql, v3_deferred_ddl.sql, v4_link_triggers_unsorted.sql.

**Owner decisions:**

- {"line":344,"question":"Should the paragraph on development catalogs \"from before this reset\" be dropped, now that the schema has real migrations (v2..v4)? Or should it be reworded to say which pre-reset catalogs are still refused, and how?","context":"CATALOG_SCHEMA_VERSION is 4 and catalogs at 2..4 are valid. The old wording, \"any version above 1 are refused\", contradicts that. Whether pre-reset catalogs, which had higher numbers (the code tests use pre-v18), still need a note is the owner's call."}
- {"line":6,"question":"Where should the six desktop area crates and pg-sqlite and pg-testrng sit in the bottom-up crate list? Should the list follow tools/crate-layers.txt's order exactly, since render→jobs already breaks the current order?","context":"Line 194 promises that dependencies only point up the list, and tools/crate-layers.txt is the checked source of that order. Mirroring it, or pointing to it instead of keeping a second order, is a doc-structure decision."}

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

- L159 [wrong-value] Same issue as line 118: the note was never in this repository, so 'no longer in the repository' is inaccurate.
  - quote: `- The parajpeg CUDA "never run on hardware" note, which is no longer in the repository, against the timings in `JPEG_DECODERS.md`.`
  - evidence: `git log --all -- docs/gpu.md` is empty.

**Owner decisions:**

- {"line":159,"question":"Should the open verification about the parajpeg CUDA 'never run on hardware' note be dropped?","context":"The note was never in this repository (no history for docs/gpu.md). JPEG_DECODERS.md:63, :563 and :637 record measured CUDA timings and identical pixels for parajpeg's CUDA backend at f45081d, which in practice settles the conflict for the eval. Whether that settles it for this plan is the owner's call."}
- {"line":15,"question":"Should decision 3 (DCT scaling stays; a GPU decoder's lack of scaling is an unpriced cost for the hashing decode) be priced, or is it left open?","context":"The code still DCT-scales the hashing decode (analyze.rs:217, MinSize::Sides(512, 320)). The recommended pipeline (lines 141-148) decodes nvJPEG at full size for every file, and JPEG_DECODERS.md:383 notes 'nvJPEG can only scale in its hardware backend' (not on the RTX 2060). The plan has no item tracking this cost."}
- {"line":5,"question":"Should this doc keep 'Status: evaluation, 2026-11-17' and stay a plan, or be moved or marked as a record now that it carries a Record header?","context":"It carries a '> Record:' header (added by e8b2db6e for record docs) but lives in docs/plans with an evaluation status and open verifications. No decoder option is implemented (no nvjpeg/jpeggpu/CUDA decode in crates/), and the encoder exists only as eval/jpeg-encoder."}

## DECODE_ONCE_PLAN.md 1-651

agent a8cf87593ab7cc0a7

**Summary:** Lines 1-651 are a record whose header no longer matches its content: commit 8da3ca44 edited the doc on 2026-12-02, after the commit the header names. Many of the inline "Superseded" notes that describe today's code are now wrong. They give the wrong round order, still name a `Hashing` type that has been removed, call the gate borders-only, say the 3.1 hash definitions are unchanged, cite migration 15, say "schema version 1 with no migrations" and say DUPS_VERSION is registered. Several Phase 2 parts were never built and have no status note (2.8 counts, 2.10 thread priorities, the viewer N guard removal). Most desktop paths moved to the desktop-* and wording crates.

- L256 [status-stale] Section 2.8 was never built and has no Superseded note, unlike the sections around it. Its premises have also changed: `borders_due` is a column of `files`, not `analysis`; `ledger::Counts` is now `pg_model::inbox::InboxCounts`; app/src/reexport.rs is gone; the borders checkbox shows no count.
  - quote: ``FeatureCounts` (new, in `pg-catalog` beside `status()`, `lookup.rs:174`).`
  - evidence: `git grep FeatureCounts\|CountsCell\|feature_counts\|bordersUnchecked` has no matches in crates/. baseline.sql:378 has `borders_due` in `files`, and the index is `files_borders_due` (:509). crates/catalog/src/ledger.rs:100 `use pg_model::inbox::InboxCounts as Counts`. ui.ftl:93 `ui-detect-borders = Detect borders in the background` (no count).
- L371 [status-stale] The guard was not removed. Viewer N still needs a file with borders, the test still expects None for a plain still, and the N button is still hidden without borders.
  - quote: `The viewer N guard is removed (`keys.rs:138`, decided 2026-11-13).`
  - evidence: crates/client/src/keys.rs:261 `Key::Letter('N') if shown.has_borders && mods.plain() => Viewer::MarkBorder`. keys.rs:592 `assert_eq!(viewer(Key::Letter('N'), NONE, STILL), None)`. crates/desktop-shared/qml/RatingBar.qml:127 `visible: bar.hasBorders`.

**Owner decisions:**

- {"line":207,"question":"Are the not-built parts of the 2026-11-13 decision still wanted: the `ui-no-border-here` and `ui-borders-not-checked` popups and the grid's `Borders::Pending` state? Or are they dropped, so the doc should say so?","context":"Only `ui-nothing-to-crop` exists (ui.ftl:103). `git grep` finds neither string and no `Pending` variant. `borders_due` now lives on `files` (baseline.sql:378), so the planned `a.borders_due` column 16 no longer applies. The 2.4-2.7 note lists the built strings without saying the others were dropped."}
- {"line":256,"question":"Is section 2.8 (feature counts in the Library panel's checkboxes, the CountsCell and Change::Counts) dropped, or still planned?","context":"Nothing of 2.8 exists, and the shipped labels have no count (`ui-detect-borders = Detect borders in the background`). The Phase 3 counts in 3.9 and 3.10 build on it. The wording of the status note depends on this choice."}
- {"line":304,"question":"Is 2.10 (GUI thread and render thread at AboveNormal) dropped, or still planned?","context":"`Priority` is now Normal and BelowNormal only (priority.rs:8-13), after STORAGE_AND_CLEANUPS B3 removed Idle. `AboveNormal` and `raise_render_threads` were never added. The section is written as if it will happen."}
- {"line":371,"question":"Should the viewer N guard still be removed, as decided on 2026-11-13, so that N and its button work on any still?","context":"keys.rs:261 still requires `shown.has_borders`, the test at keys.rs:592 expects None, and RatingBar.qml:127 still has `visible: bar.hasBorders`. The doc says the guard \"is removed\"."}
- {"line":1,"question":"Should this plan get a Status table (or an explicit 'abandoned/superseded' status) per phase, or does it stay a pure record?","context":"The inline notes show Phase 2 built in part and Phase 3 replaced by the Hashes and Pairing passes. Parts of Phase 4 exist (`files_log` and `meta.log_horizon` in baseline.sql:1185, `prune_log` in lifecycle.rs). The Phase 5 single-decode merge has not landed (separate Thumbs, Placeholders, Hashes and Borders decodes). Nothing in lines 1-651 says which phases are done, dropped or open."}

## DECODE_ONCE_PLAN.md 652-1313

agent aa0921440b2bc0f4b

**Summary:** Lines 652-1313 are badly out of date. Much of Phase 4 has since landed in a different form: files_log keyed by link and carried across rebuilds, the log_horizon prune, and the hash_runs mate stamps. The files/links split, the paged Upgrade, the desktop crate split, the CLI's removal, the pg-perf removal and the move to uv invalidate many "today" claims, paths and symbols. Several Phase 6 steps also still depend on the superseded 3.4 version bump.

- L833 [wrong-behavior] `set_mark` now treats a missing key as another value and sets it. It and the version setters (`set_import_version`, `set_borders_version`, `set_thumbs_version`, `set_taken_zone`) are `#[cfg(test)]`. Production recomputes run as the paged Upgrade's steps (`upgrade.rs`). `set_dups_version` does not exist (PAIRING_VERSION is the duplicates mark).
  - quote: ``set_mark` errors on a missing key (`lifecycle.rs:98-112`), which is why TO_11 seeds it. `set_thumbs_version` (`lifecycle.rs:151`)`
  - evidence: crates/catalog/src/lifecycle.rs:197-210 (#[cfg(test)] fn set_mark; "A mark that is not there … is set"); :180, :480, :523, :536 all #[cfg(test)]; crates/catalog/src/upgrade.rs:1-8; crates/model/src/versions.rs:34 PAIRING_VERSION
- L841 [status-stale] Pruning is built, but differently. It is `Catalog::prune_files_log` in lifecycle.rs, and there is no log.rs or CLI. `LOG_KEEP` is the 1,000,000 threshold and `LOG_PRUNED_TO` is 512,000. Pages are `SWEEP_BATCH` (1000). The log is never counted whole (D-9): two seeks from the newest end decide. Each page moves the horizon to the newest seq it deleted.
  - quote: `**Pruning** runs at the end of each Scans pass and each CLI scan (`crates/catalog/src/log.rs`, new module). The constants: `LOG_PRUNE_ABOVE` = 1,000,000, `LOG_KEEP` = 512,000, `LOG_PRUNE_PAGE` = 10,000`
  - evidence: crates/catalog/src/lifecycle.rs:546-634 (LOG_KEEP = 1_000_000, LOG_PRUNED_TO = 512_000, prune_log); types.rs:144 SWEEP_BATCH = 1000; crates/library/src/passes.rs:219 calls prune_files_log after a complete walk; commit 8689275a; crates/catalog/src/log.rs absent
- L902 [wrong-behavior] Grid entries are per link now. `Entry.link` is a `LinkId`, `position_of` takes a `LinkId`, and `files_log` logs link ids. A file with two present links has two entries, so an index and removals keyed by `FileId` cannot identify a row. The Grid cites have moved as well.
  - quote: `It gains an id index, `HashMap<FileId, usize>`, and it stores the stamp it last applied. `position_of` (`grid.rs:168`) becomes an index lookup.`
  - evidence: crates/client/src/grid.rs:272 pub fn position_of(&self, link: LinkId); Grid at :187; arrive at :437 (held at :442); selection_after at :659; Plan::shape at :73; crates/catalog/src/browse/read/grid.rs:22 ("a file at each of its present links"); baseline.sql:410 files_log.link_id

**Owner decisions:**

- {"line":902,"question":"Should Phase 4's delta, id index, `removed` list and merge be re-keyed from `FileId` to `LinkId`, and its change query read `max(links.changed, files.changed)`?","context":"Since ae11be8c a grid row is a link (Entry.link, Grid::position_of(LinkId)), `files_log` logs link ids, and the baseline comment says an entry's change number is the greater of its link's and its file's (baseline.sql:389-390). The plan still keys everything by FileId and reads only files.changed."}
- {"line":833,"question":"With the version recomputes now running as the paged Upgrade's steps (upgrade.rs) and their stamps suppressed by `counts.bulk`, where should `view_epoch` be bumped: when `begin_marks` moves a mark, at each step's end, or not at all, relying on the Upgrade gate?","context":"4.1 and 4.5 assume one transaction per bulk rewrite (set_taken_zone, set_import_version, set_borders_version, set_dups_version). Those setters are all #[cfg(test)] now (lifecycle.rs:180-537), and production runs batched steps keyed by meta.upgrade_* (upgrade.rs:1-23)."}
- {"line":735,"question":"Keep 4.4's rule that no writer may use `INSERT OR REPLACE` into `analysis`, plus the test that fails on it, or accept the built design, which handles REPLACE with BEFORE INSERT triggers?","context":"The production AnalysisWriter uses `INSERT OR REPLACE INTO analysis` (writers.rs:1033), and baseline.sql adds hash_runs_analysis_replace_file/_pixel and counts_analysis_replaced BEFORE INSERT triggers to account for the replaced row. 4.4's premise and its 4.12 test conflict with this."}
- {"line":810,"question":"Should the 4.4 pair triggers (`pdq_pairs_added`, `_removed`, `_moved`) be built as written, or are pair stamps left to BOUNDED_MEMORY_PLAN's `pdq_near` (5.0) as the baseline comment says?","context":"baseline.sql:1211 says \"The pairs (PDQ) are not stamped here: their stamps come with pdq_near (5.0)\". The hash-mate half of 4.4 is already built as hash_runs_status_up/down."}
- {"line":841,"question":"Adopt the built `files_log` design (carried across rebuilds, pruned by `prune_files_log` to LOG_PRUNED_TO, horizon = newest deleted seq) as Phase 4's, and drop 4.3/4.5's TRANSIENT log, rebuild horizon reset and count-based prune?","context":"The built pieces (baseline.sql:406-414, rebuild.rs:971-973, lifecycle.rs:546-634) cover what 4.3 and 4.5 planned, with different rules. lifecycle.rs:557-558 notes the grid's log reader (\"7.1\") is not built yet, so the delta reader in 4.6 is still open."}

## FAST_FIRST_IMPORT_PLAN.md 1-828

agent a62dc943a769b211d

**Summary:** This doc is substantially stale. Its Record header names 02bbdc55 (actually 2026-12-08), yet it records work from 16 later commits through 856bea70. Most code line citations are right at 02bbdc55 but have moved at HEAD. Several Steps and Status entries contradict R6 as built: rows 4, 5 and R6, step 4, and step 5's 'a preempted walk builds'. It also contains internal contradictions, such as the Later-imports and WAL sections against the step-3 and W results, and it misses the 2026-12-10 E: run.

- L3 [stale-commit-or-date] The header says the content is as of 02bbdc55, dated 2026-12-09. Both parts are wrong. 02bbdc55 is dated 2026-12-08 21:18 -0300. The doc was last changed in 856bea70 (2026-12-10). It records work from 16 later commits (d1dd589e through 856bea70), including rows P, W, 1-5, T-N and R1-R6, and runs measured on 2026-12-10. The code those rows describe did not exist at 02bbdc55.
  - quote: `> Record: content as of commit `02bbdc55`, 2026-12-09.`
  - evidence: `git log -1 --date=iso 02bbdc55` gives 2026-12-08 21:18:54. `git log --oneline -- docs/plans/FAST_FIRST_IMPORT_PLAN.md` puts 856bea70 last. `git log 02bbdc55..HEAD` lists eed7b881, d1dd589e, 77b557b0, 34674adb, 1f962907, 5ea618f9, 856bea70 and others. `deferred_ddl.rs` and `first_walk_continues` do not exist at 02bbdc55.
- L39 [status-stale] Step 6's tracing half is built: the spans `scan.defer` and `scan.index` exist, and `scan.batch_flush` was split so the catalog's flush is `scan.flush_staged`. The docs half has not been done: LOGGING.md names none of these steps, and LIVE_SCAN_VIEW_PLAN step 2 and DATABASE.md §9 do not record settled first imports.
  - quote: `| 6 | Tracing and docs | Not started | — | — |`
  - evidence: deferred.rs:46 (`"scan.defer"`), deferred_ddl.rs:159 (`"scan.index"`), tx.rs:23 (`scan.flush_staged`). `git grep 'scan\.(index|defer|flush|batch_)' -- docs/reference/LOGGING.md` returns nothing.

**Owner decisions:**

- {"line":47,"question":"Should row R5 (the pipelined writer) be marked withdrawn, as FIRST_IMPORT_FOLLOWUPS_PLAN proposes, or stay 'Not started, judged after R4'?","context":"FIRST_IMPORT_FOLLOWUPS_PLAN.md (W1 discussion, line ~230) says '`FAST_FIRST_IMPORT_PLAN.md` R5 is withdrawn with it (V1 records it)', because the walk's thread is the writer in that plan's design. That plan is 'Nothing here is started', so the withdrawal is a proposal until the user decides."}
- {"line":800,"question":"Should D4 (owed builds in Prepare), D7 (widen D2 instead of a resume frontier) and D8 (INSERT triggers per batch) be marked reopened or narrowed here?","context":"FIRST_IMPORT_FOLLOWUPS_PLAN.md opens D13 'where owed index builds run (reopens FAST_FIRST_IMPORT_PLAN.md D4)', offers options that reopen D7 (lines ~491-507), and narrows D8 ('D8 (FAST_FIRST_IMPORT_PLAN.md), narrowed: two aggregate triggers stand down during the batch's flush', W9). Code has half-answered D4 already: R6 makes Prepare leave owed rows to a continuing walk."}
- {"line":39,"question":"For rows 6 and 7: give each row a scope and close it with pointers, or do the remaining work?","context":"FIRST_IMPORT_FOLLOWUPS_PLAN.md row V2 says rows 6 and 7 are 'Not started' while R1-R3 and R6 are built. It proposes that row 6's tracing be that plan's O rows and V5, and row 7's verification its V3. Row 6's tracing spans (`scan.defer`, `scan.index`) already exist; LOGGING.md and the other plan docs were never updated."}
- {"line":3,"question":"Re-stamp the Record header at HEAD and re-check every line citation, or keep the 02bbdc55 citations and label them historical?","context":"Most code citations in Context, the index table, Steps and the V1 sections are correct at 02bbdc55 and have moved at HEAD. The Status rows and M6 refer to 41071774 and 856bea70. A single re-stamp means re-checking a few hundred line numbers."}

## IMAGE_QUALITY_PLAN.md 1-187

agent a877efc8f16820f20

**Summary:** The plan's status (Not started) is still accurate. But its pipeline assumptions are stale: the import no longer decodes, so there is no single pixel pass or import decode to reuse. The 'baseline edit' rule for new columns was replaced by migrations in 2d4cdcc0. The JPEG-quality reader it needs already exists in pg_codec::encode but is attributed to exiftool/metadata. The PDQ groups it builds phase 4 on do not exist (only pairs).

- L99 [wrong-behavior] No single pixel pass exists. The pixel facts are written by separate passes: Hashes (pixel_hash and PDQ, from a 512x320-minimum upright decode), Placeholders and Borders (full-size stored decode). ImageFacts is the header-only import's, not a pixel fact.
  - quote: `written by the same pixel pass that writes the other pixel facts`
  - evidence: crates/analysis/src/analyze.rs:1-3 and :165-279. crates/model/src/analysis.rs:98-99 ('Its duplicate hashes are the Hashes pass's ... not the import's') and :108-109 ('The Hashes pass makes them (pg_import::hashes); the import does not').
- L105 [wrong-behavior] Catalog::mark_pending marks files due for the import again (files.pending). The import is header-only, so marking files pending does not by itself re-run a full-size pixel measure. The borders pass, for example, is driven by its own flag (files.borders_due). versions.rs says a development build's analyses are 'deleted and made again by hand'.
  - quote: `Existing images of a development catalog are re-analyzed by asking for   it (`Catalog::mark_pending` over every file, or a catalog made again), not by a changed version.`
  - evidence: crates/catalog/src/work.rs:889-892 ('Make these files due for the import again (files.pending) ... after a fix to what the import reads'). crates/borders/src/lib.rs:1-2 (the borders pass runs on 'every file after a new detector (files.borders_due)'). versions.rs:10-11.

**Owner decisions:**

- {"line":99,"question":"Which pass should compute and own the quality measures: the Borders pass (it already has a full-size stored decode), or a new Quality pass with its own due flag, toggle and round position?","context":"The plan assumes one import-time pixel pass, which no longer exists. Today the only full-size stored decode is Analyzer::find_borders in the Borders pass. That pass is skipped while border detection is off (DECODE_ONCE_PLAN 2.9 note: round Crops, Cuts, Scans, Import, Thumbs, Hashes, Pairing, Borders). So putting the measures there ties them to the borders toggle."}
- {"line":105,"question":"How should a development catalog get measured again: through a dedicated due flag (like files.borders_due), by Catalog::mark_pending, or by making the catalog again? And should the measures get their own QUALITY_VERSION in pg_model::versions?","context":"The plan says mark_pending, but that re-runs only the header-only import. versions.rs says a development build's analyses are deleted and made again by hand. The answer depends on the pass chosen above."}
- {"line":133,"question":"Where should the Python prototype live: tools/, as the plan says and as the removed tools/borders.py did, or eval/, where the repo's eval Python, its venv (venv-eval) and its test recipe (just test-eval) are?","context":"tools/README.md says its scripts are standard-library Python unless a row says otherwise. eval/README.md says 'Python is used only here' for evaluation work. A numpy/FFT prototype run against a labelled set fits either location, but the plan names only tools/."}
- {"line":159,"question":"Should phase 4 be built on stored pairs now, or wait for the PLAN.md M3 duplicate groups (multicut over verified edges)?","context":"Measure 10 and phase 4 assume PDQ groups, which do not exist. BOUNDED_MEMORY_PLAN 6.x names this phase as a consumer of the future grouping. Open question 3 (whether phase 4 is wanted at all) is still unanswered."}

## HEADLESS_SESSION_PLAN.md 1-192

agent a7b42a772121fe067

**Summary:** The plan shipped (dce78ba0, 360f5968, 310eb178). Its 'as built' notes cover the names and `--until-idle` but nothing else, so many design claims are wrong as built: the writer flag is on StartConfig, `run_until_quiescent` and default homes don't exist, and the pass names differ. The Part C link is broken, the '(planned)' test labels are wrong, and the perf/PG_PERF_LOG text was removed from the code after the record header's commit. PROFILING.md still carries a CLI recipe that phase A2 was meant to rewrite.

- L131 [status-stale] What shipped is a one-lane test, `two_roots_on_one_volume_are_scanned_and_imported_together`: two roots on one volume are both scanned and imported. It does not compare two lanes against one lane, so the comparison is still unwritten. The doc does not mention the test that does exist.
  - quote: `**`two_roots_scan_import_and_thumbs_agree_with_and_without_serial`** (planned) becomes a test that two roots on two lanes give the same catalog as the same roots in one lane.`
  - evidence: crates/driver/tests/headless.rs:215-233 (dce78ba0) only asserts files == 4, analyzed == 4 and roots == 2 on one volume.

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

- L3 [stale-commit-or-date] The header vouches for code anchors that have since moved. There are 262 commits from 62546504 to HEAD, including the desktop crate split and the catalog Entry/link rework. Most file:line references in the plan no longer point at the code they describe.
  - quote: `> Record: content as of commit `62546504`, 2026-11-29.`
  - evidence: git log --oneline 62546504..HEAD | wc -l -> 262; 1aa9ab10 (2026-12-05) 'Split the desktop app into area crates'; crates/model/src/grid.rs:76 now asserts size 80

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

- L1047 [status-stale] The question can now be answered, and the answer is no. The workspace builds rusqlite with the `photo-gallery-defaults` feature, and the pinned fork's build script leaves FTS5 out when that feature is on.
  - quote: `**Full-text search:** whether the rusqlite fork's bundled SQLite has FTS5. The fork is not in `vendor/`, so its features could not be read   from this checkout (§4.1).`
  - evidence: Cargo.toml:50 enables `bundled` and `photo-gallery-defaults`; Cargo.toml:175 pins darktorres/rusqlite rev 6f5c6dab. In the fork at that rev, libsqlite3-sys/build.rs:344-353 says: "FTS5 is not compiled into this feature's build: nothing in the photo gallery uses it yet, and a crafted catalog file reaches the FTS5 code even with `trusted_schema` off. A build that needs it (the names index) adds `-DSQLITE_ENABLE_FTS5` through `LIBSQLITE3_FLAGS`." Only the non-photo-gallery branch adds -DSQLITE_ENABLE_FTS5. vendor/README.md:93-106 describes the fork.
- L1033 [status-stale] Culling flags are built. The verdict (none, reject, maybe, pick) and fix-mark work replaced §3.5 on 2026-12-05, with rejects hidden by default. The order of work still lists them as work to do.
  - quote: `culling flags (§3.5)`
  - evidence: crates/catalog/src/baseline.sql:101-110 (`verdicts`, `fixes` tables); f1474f86 "Verdict plan step 2: keep verdicts and fix marks in the catalog"; 26450fa8 "Verdicts in the rating bar"; `Query.hide_rejected` in crates/catalog/src/browse/read/grid.rs:212. docs/plans/VERDICT_FIX_PLAN.md:30 says it "Supersedes the none/pick/reject proposal in docs/plans/LIBRARY_FEATURES_PLAN.md §3.5".

**Owner decisions:**

- {"line":1047,"question":"Should §4.1 text search turn FTS5 back on (through `LIBSQLITE3_FLAGS` or a change to the fork), or use another index, given that the fork leaves FTS5 out on purpose for a security reason?","context":"The pinned fork's `photo-gallery-defaults` build omits FTS5 because \"a crafted catalog file reaches the FTS5 code even with `trusted_schema` off\" (fork libsqlite3-sys/build.rs:344-346, rev 6f5c6dab). That is a deliberate security choice. §16 and §4.1 treat FTS5 as an open fact to check, but it is now a design choice the owner has to make."}
- {"line":749,"question":"Should the §10.4 free-space guard build on pg-spill's reservation model (claims with headroom by priority, refused before work starts), or be a separate estimate per job?","context":"crates/spill (added 2026-12-01) already reserves scratch-disk space per owner and refuses a claim before work starts (crates/spill/src/error.rs:9-24, claim.rs). That covers part of what §10.4 proposes. §10.4's pause-and-resume and its 5%/5 GB margin differ from pg-spill's refusal and its per-priority headroom."}
- {"line":1033,"question":"Should §3.5 (culling flags) be marked built and superseded by VERDICT_FIX_PLAN.md, and should its open decisions (keys, XMP:Rating -1, hidden by default) be removed?","context":"VERDICT_FIX_PLAN.md:30 says it supersedes §3.5. Verdicts are built (f1474f86, 26450fa8; rejects hidden by default via `Query.hide_rejected`). The doc's header (line 5, outside this range) still says \"Nothing here is in the code yet\"."}

## IMPORT_TRACING_PLAN.md 1-679

agent afdc8dc2307a8fb5e

**Summary:** The Status table's paths and test names are mostly current: every named test exists, and the Built states hold. The exceptions are C1's moved thread-hooks file, C14's wrong evidence files, and the Linux-check and validation notes, which predate 07cdf443 and 856bea70. The §7 contract is stale where F19-F21 and the Linux sampler changed it (Unit::Listing, unit_paused/paused_ms, link_units writing a pair, no Linux attach), and Q4 contradicts the built folder unit. The record header understates how much of the doc postdates a0b17b53.

- L26 [status-stale] Part of the Linux check did run after this was written. Commit 07cdf443 reports that its cargo-deny and module-cycle steps were run and their faults fixed. Only the Linux tests (e.g. `a_linux_sample_climbs_a_whole_chain_of_calls`) are still owed, as far as git history shows.
  - quote: `The Linux check has not run: it is every row's remaining Next`
  - evidence: 07cdf443 'Log: services run in resident spans; the Linux check's deny and cycles pass' (body: 'cargo-deny (the Linux check): ...', 'Module cycles ...'). No later commit reports the Linux tests.

**Owner decisions:**

- {"line":66,"question":"Is F13 (correlation id) still 'Built', given that a file cannot yet be followed from its listing to its thumbnail as Q4 intended? Or should it be reopened, or point to FIRST_IMPORT_FOLLOWUPS_PLAN O6/O12/O15?","context":"The scan tags its per-file records (`scan.file`, walk.rs:1685) with the folder's unit, not an Identity unit. Identity appears only in the link pair written by flush_staged (writers.rs:243-248, 313-318), so `--unit file:N` finds only the link pair. F13's evidence is a reader test on synthetic records. FIRST_IMPORT_FOLLOWUPS_PLAN O12 says so and proposes the fix (O6, O15)."}
- {"line":231,"question":"Should §2-§4 (written in the present tense: 'never logged', 'untimed', 'Lost today') get a note that every gap and defect they list was closed by a Built row, or stay as an unmarked record pinned to a0b17b53?","context":"Every F, C and D row is Built, and the code now has most of the proposed names (scan.relist, scan.teardown, cursor.build, catalog.tx.gate/busy, mark_missing.read/write, drive.probe, coord.route, ui.lag_ms, scan.config). The file:line references are correct at a0b17b53 but have drifted at HEAD (e.g. walk.rs relist 1139→1913, INLINE_ENTRIES 82→118; `AHEAD` is now `AHEAD_ENTRIES`, pool.rs:66)."}
- {"line":51,"question":"Should this plan's Status point to FIRST_IMPORT_FOLLOWUPS_PLAN's observability rows (O1, O2, O5, O6, O12, O15, O25, G1) as the open follow-ups that amend F2, F4, F7, F10, F12, F13, F17, F19, Q1, Q4 and §7.1?","context":"afd26f42 (2026-12-10) added FIRST_IMPORT_FOLLOWUPS_PLAN.md, whose O-rows say they change this plan's items and contract ('IMPORT_TRACING_PLAN.md F12, §7.1 and LOGGING.md first'; O6 says '§7.1's Unit list and link_units are stale'). This plan does not mention them, and every row's Next here is '—' or the Linux check."}
- {"line":26,"question":"Does the partial Linux check of 07cdf443 (deny and module cycles) count, and which rows still owe the Linux test run?","context":"F10 and F15 name the Linux check explicitly. Line 26 says it is every row's remaining Next. The commit history shows deny and cycles fixed and passing, but no Linux test run."}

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

- L276 [missing-path] The CLI and crates/cli/src/args.rs no longer exist, so the CLI half of step 1 has nothing to apply to. The desktop parser is at crates/desktop-shared/src/command_line.rs:285-286.
  - quote: `` An explicit `--locale=<tag>` on the desktop and the CLI. ... The CLI has no locale option and no `set_pseudo` call today (its flags are in `crates/cli/src/args.rs`). It resolves its folders through `cli.layout()` (`args.rs:25-26`) but never reads `gallery.json`, so the CLI needs its own `--locale` ``
  - evidence: dce78ba0 removed crates/cli; crates/gallery/src/main.rs:1-2.
- L311 [status-stale] There is now a single count formatter: `pg_wording::group_digits` (crates/wording/src/lib.rs:390-400), which the QML reaches through `words.count` ('the one formatter every count on screen goes through'), and no `Qt.locale()` call remains. It is in pg-wording, not pg-client, and it is English-only (fixed comma). The CLI `{:.2}` no longer exists. The info line's formats are at lib.rs:296-298.
  - quote: `There is no single formatter. QML uses the OS locale through `Qt.locale()` (seven calls on six lines), Rust uses fixed separators (3.3), and Fluent's `NUMBER()` does not localise in 0.16. The proposal is one formatter in `pg-client`, `Numbers`... Both sides then use the formatter: `group_digits` (`text.rs:264-279`), the info line (`text.rs:218-223`), the CLI's `{:.2}` (`cli/lib.rs:95-96`), and the QML sites`
  - evidence: crates/desktop-shared/src/bridges/words_bridge.rs count doc; crates/desktop-shared/src/words.rs:33-35; crates/wording/src/lib.rs:390-400; no Qt.locale in the QML.
- L335 [status-stale] The notice lines have moved (CacheStartedOver at :796-803 with its 'for the log' doc comment at :797-802, CacheDisabled at :805-808). The CLI stderr surface no longer exists. The scanner's busy state is now typed (`ScanError::Busy { root, holder }`, crates/scan/src/error.rs:77-81, from `pg_catalog::Error::ScanBusy`), although its Display at :157-158 is still English. The `Damage` Display is at judge.rs:45-53. The Yandex details are already typed (see line 108).
  - quote: ``CacheStartedOver.detail` (`notice.rs:444-448`) and `CacheDisabled.error` (`notice.rs:450-452`, from `app.rs:74`), which carry `pg_dbfile`'s `Damage` display (`judge.rs:46-53`) ... The CLI prints `CacheStartedOver.detail` on its stderr (`crates/cli/src/report.rs:36-41`), and the user runs the CLI, so that stderr is a user surface (decided 2026-11-14). The doc comment at `crates/model/src/notice.rs:443-447` ... the scanner's `Display` becomes a typed `ScanBusy { root, holder }` (RS-13).`
  - evidence: crates/model/src/notice.rs:796-808; crates/scan/src/error.rs:77, 157; crates/dbfile/src/judge.rs:45; crates/cli removed.

**Owner decisions:**

- {"line":276,"question":"The user-facing CLI was removed (dce78ba0) and replaced by the unshipped developer tool pg-driver. Should the design drop every CLI element, or move any of them to pg-driver? The CLI elements are: the CLI `--locale` and its step-2 prefs read, `cli.ftl` and `Line`, the 'CLI stays English, help included' decision, the CLI's stderr as a user surface for `CacheStartedOver.detail`, and phase 3's CLI pseudo test.","context":"crates/gallery/src/main.rs:1-2 says the library's command line is gone; crates/driver/src/lib.rs:3 says pg-driver 'is not shipped'. The doc's 2026-11-14 decisions (3.5, 5.2, 5.5, phases 3 and 5) assume a shipped CLI."}
- {"line":311,"question":"Where should the locale-aware `Numbers` formatter and the `Locale` value live, now that pg-client is `no_std` and the seam is the std crate pg-wording? Should `words.count` and `group_digits` become that formatter?","context":"The decision says 'one formatter in pg-client'. The code already has one English-only formatter: `pg_wording::group_digits`, reached from QML through `words.count` (crates/desktop-shared/src/bridges/words_bridge.rs), and all `Qt.locale()` calls are gone. So the decided item is half-built, in a different crate."}
- {"line":18,"question":"Should pg-wording be added to the lint's wasm32 check (tools/lint.py:45 checks only pg-model and pg-client), since 5.8's web design relies on the words compiling to WASM?","context":"crates/wording/Cargo.toml says 'it builds for wasm32 with the client', but no lint or CI step checks that; the doc's claim that the seam is wasm32-checked rested on the seam being in pg-client."}
- {"line":335,"question":"The scanner's busy state is now a typed `ScanError::Busy { root, holder }`, but its Display is still English. Does it still reach a user surface, and if so, is phase 5's 'typed ScanBusy' item closed or only half done?","context":"crates/scan/src/error.rs:77-81 has the typed variant, and :157-158 has the English Display. The doc's RS-13 item predates this."}

## LIVE_SCAN_VIEW_PLAN.md 1-340

agent a465f85d67ce08186

**Summary:** The plan is still accurate in substance: none of its 15 steps has landed, and the desktop, client, QML and browse citations still match HEAD. Its catalog and scan side is out of date, though. About 20 line citations in walk.rs, writers.rs, pair.rs, seen_count.rs, run.rs, tx.rs, scan/tests.rs and BOUNDED_MEMORY_PLAN.md moved after e052e396. The plan also never mentions the settled-at-write first-import mechanism (77b557b0, 856bea70), which changes its Context claim and the design of step 2.

**Owner decisions:**

- {"line":106,"question":"When settle_batch clears a row, should its temp.scan_seen mark become 0 (as the plan says, `UPDATE temp.scan_seen SET unpaired = 0`) or SETTLED (2), as the settled first-import writes use? And how should settle_batch interact with a settling walk's `unsettle` on a displace?","context":"Since 77b557b0, a mark of 2 (`seen_count::SETTLED`) means \"a new row this walk wrote settled\". `writers::unsettle` (writers.rs:298-309) makes exactly those rows unpaired again when a displace happens. A mark of 0 means a known file. If settle_batch writes 0, a later displace will not un-settle the rows it cleared. If it writes 2, they will be un-settled and handed back to the end pairing. The plan was written before this mark existed, so it doesn't choose."}
- {"line":90,"question":"Should step 2 (settle_batch) build on the `seen_count::Settling` mechanism that landed, or stay a separate per-batch pass? Should it apply to first imports at all?","context":"First imports, and the new folders of a continued first import, are already settled at write time inside FLUSH_FILES (writers.rs:166-172, `Settling::All` / `Settling::NewFolders`), with equivalence tests `a_settled_first_walk_ends_as_the_one_the_pairing_decides` and `a_continued_first_import_ends_as_the_one_the_pairing_decides` (pair.rs:2639, :2777). FAST_FIRST_IMPORT_PLAN.md:625 and :722 say steps 2 and 3 have nothing to hide on a first import (\"rescans as planned\"). The plan's step 2 text and its Verification (lines 299-300) don't take this into account. The owner must decide whether settle_batch is a further Settling rule, whether it skips settling walks, and whether its property test reuses the landed first-walk equivalence tests."}
